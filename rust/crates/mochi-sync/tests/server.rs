//! 对接真实 Go 同步服务端二进制的端到端集成测试。
//!
//! 服务端由 `sync-server/` 通过 `go build` 构建（或由环境变量 `INKCOVE_SYNC_SERVER_BIN` 指定）。
//! 若环境未安装 Go 且未提供预编译二进制，测试将打印提示并跳过，确保无 Go 环境下 `cargo test` 仍可正常通过。
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use anyhow::Result;
use mochi_sync::account::{self, Account, SecretStore};
use mochi_sync::engine::{self, Options, Report, RollbackDetected};
use mochi_sync::paths::RelPath;
use mochi_sync::protocol::Client;
use mochi_sync::state::State;
use zeroize::Zeroizing;

struct Plain;

impl SecretStore for Plain {
    fn protect(&self, plain: &[u8]) -> Result<Vec<u8>> {
        Ok(plain.iter().map(|b| b ^ 0x5a).collect())
    }
    fn unprotect(&self, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        Ok(Zeroizing::new(sealed.iter().map(|b| b ^ 0x5a).collect()))
    }
}

struct ServerBinary {
    path: PathBuf,
    _directory: Option<tempfile::TempDir>,
}

fn server_binary() -> Option<Arc<ServerBinary>> {
    // Reuse a live build, while letting its last server remove the executable after exit.
    static BINARY: Mutex<(bool, Weak<ServerBinary>)> = Mutex::new((false, Weak::new()));
    let mut cache = BINARY.lock().unwrap();
    if cache.0 {
        return None;
    }
    if let Some(binary) = cache.1.upgrade() {
        return Some(binary);
    }
    if let Ok(path) =
        std::env::var("INKCOVE_SYNC_SERVER_BIN").or_else(|_| std::env::var("MOCHI_SYNC_SERVER_BIN"))
    {
        assert!(
            Path::new(&path).is_file(),
            "configured sync server does not exist: {path}"
        );
        let binary = Arc::new(ServerBinary {
            path: PathBuf::from(path),
            _directory: None,
        });
        cache.1 = Arc::downgrade(&binary);
        return Some(binary);
    }
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .map(|parent| parent.join("sync-server"))
        .find(|path| path.join("go.mod").is_file())
        .expect("cannot locate sync-server/go.mod above the sync crate");
    let directory = tempfile::Builder::new()
        .prefix("inkcove-sync-server-test-")
        .tempdir()
        .unwrap();
    let out = directory.path().join(format!(
        "inkcove-sync-server{}",
        std::env::consts::EXE_SUFFIX
    ));
    let mut candidates = vec![PathBuf::from("go")];
    if cfg!(windows) {
        candidates.push(PathBuf::from(r"C:\Program Files\Go\bin\go.exe"));
    }
    let Some(go) = candidates.into_iter().find(|go| {
        Command::new(go)
            .arg("version")
            .output()
            .is_ok_and(|output| output.status.success())
    }) else {
        cache.0 = true;
        return None;
    };
    let command = ["inkcove-sync-server", "mochi-sync-server"]
        .into_iter()
        .find(|name| source.join("cmd").join(name).is_dir())
        .expect("sync-server source is missing its command");
    let status = Command::new(go)
        .args(["build", "-o"])
        .arg(&out)
        .arg(format!("./cmd/{command}"))
        .current_dir(&source)
        .env("CGO_ENABLED", "0")
        .status()
        .expect("cannot start the installed Go toolchain");
    assert!(
        status.success(),
        "cannot build the sync-server integration fixture"
    );
    let binary = Arc::new(ServerBinary {
        path: out,
        _directory: Some(directory),
    });
    cache.1 = Arc::downgrade(&binary);
    Some(binary)
}

struct Server {
    child: Child,
    url: String,
    data: tempfile::TempDir,
    token: String,
    _binary: Arc<ServerBinary>,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Server {
    fn start() -> Option<Self> {
        let Some(binary) = server_binary() else {
            eprintln!("skipping: Go toolchain or INKCOVE_SYNC_SERVER_BIN not available");
            return None;
        };
        let data = tempfile::tempdir().unwrap();
        let output = Command::new(&binary.path)
            .args(["admin", "create-account", "--name", "test", "--data"])
            .arg(data.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8(output.stdout).unwrap();
        let token = stdout
            .lines()
            .find(|l| l.starts_with("enrollment token"))
            .and_then(|l| l.split_whitespace().last())
            .unwrap()
            .to_owned();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let child = Command::new(&binary.path)
            .args([
                "serve",
                "--allow-plain-http",
                "--log-level",
                "error",
                "--listen",
            ])
            .arg(format!("127.0.0.1:{port}"))
            .arg("--data")
            .arg(data.path())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let url = format!("http://127.0.0.1:{port}");
        let client = Client::new(&url).unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        while client.info().is_err() {
            assert!(Instant::now() < deadline, "server did not start");
            std::thread::sleep(Duration::from_millis(100));
        }
        Some(Self {
            child,
            url,
            data,
            token,
            _binary: binary,
        })
    }
}

struct Device {
    state: State,
    account: Account,
    excluded: Vec<RelPath>,
    root: tempfile::TempDir,
}

impl Device {
    fn enroll(server: &Server, token: &str, name: &str) -> Self {
        let root = tempfile::tempdir().unwrap();
        let mut state = State::open(root.path()).unwrap();
        let account = account::enroll(&mut state, &Plain, &server.url, token, name).unwrap();
        Self {
            root,
            state,
            account,
            excluded: Vec::new(),
        }
    }

    /// The first device: enrolls and creates the vault. Returns the recovery words.
    fn first(server: &Server) -> (Self, String) {
        let mut device = Self::enroll(server, &server.token, "Laptop");
        let client = device.account.client().unwrap();
        let words = account::create_vault(&device.account, &client, &mut device.state).unwrap();
        (device, words.to_string())
    }

    /// Another device of the same account, joined with the recovery key.
    fn join(&self, server: &Server, name: &str, secret: &str) -> Self {
        let client = self.account.client().unwrap();
        let (token, _) = client.issue_token(600).unwrap();
        let mut device = Self::enroll(server, &token, name);
        let client = device.account.client().unwrap();
        account::join(&device.account, &client, &mut device.state, secret).unwrap();
        device
    }

    fn try_sync(&mut self) -> Result<Report> {
        let client = self.account.client()?;
        let vault = account::vault_id(&self.state)?.unwrap();
        let keyring = account::keyring(&self.account, &client, &vault)?.unwrap();
        let limits = client.info()?.limits;
        let options = Options {
            device_id: self.account.device_id.clone(),
            device_name: self.account.device_name.clone(),
            max_file_bytes: 64 << 20,
            excluded: self.excluded.clone(),
            quiet_period: Duration::ZERO,
        };
        let cancel = AtomicBool::new(false);
        let run = engine::Run {
            root: self.root.path(),
            client: &client,
            vault,
            keyring: &keyring,
            limits: &limits,
            options: &options,
            cancel: &cancel,
        };
        engine::run(&run, &mut self.state, &mut |_| {})
    }

    fn sync(&mut self) -> Report {
        self.try_sync().unwrap()
    }

    fn write(&self, path: &str, content: &[u8]) {
        let disk = self.root.path().join(path);
        std::fs::create_dir_all(disk.parent().unwrap()).unwrap();
        std::fs::write(disk, content).unwrap();
    }

    fn read(&self, path: &str) -> Option<Vec<u8>> {
        std::fs::read(self.root.path().join(path)).ok()
    }

    /// Every synced file (excluding `.mochi`) as path → content.
    fn tree(&self) -> std::collections::BTreeMap<String, Vec<u8>> {
        fn walk(root: &Path, dir: &Path, out: &mut std::collections::BTreeMap<String, Vec<u8>>) {
            for item in std::fs::read_dir(dir).unwrap().flatten() {
                let path = item.path();
                let rel = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                if rel == ".mochi" {
                    continue;
                }
                if path.is_dir() {
                    out.insert(format!("{rel}/"), Vec::new());
                    walk(root, &path, out);
                } else {
                    out.insert(rel, std::fs::read(&path).unwrap());
                }
            }
        }
        let mut out = Default::default();
        walk(self.root.path(), self.root.path(), &mut out);
        out
    }
}

fn pseudo_random(len: usize, seed: u64) -> Vec<u8> {
    let mut state = seed;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 24) as u8
        })
        .collect()
}

/// Pause long enough that a rewrite gets a new modification time on every
/// file system the tests run on.
fn tick() {
    std::thread::sleep(Duration::from_millis(20));
}

#[test]
fn two_devices_converge_through_create_edit_rename_and_delete() {
    let Some(server) = Server::start() else {
        return;
    };
    let (mut a, words) = Device::first(&server);
    a.write("笔记/plan.md", b"# Plan\n");
    a.write("笔记/深层/notes.txt", b"nested");
    a.write("big.bin", &pseudo_random(700_000, 1));
    a.write("empty.txt", b"");
    std::fs::create_dir_all(a.root.path().join("empty folder")).unwrap();
    let report = a.sync();
    assert_eq!(report.uploaded, 7, "{report:?}");

    let mut b = a.join(&server, "Desktop", &words);
    b.sync();
    assert_eq!(a.tree(), b.tree());

    // Edit, rename and delete on different devices.
    tick();
    a.write("笔记/plan.md", b"# Plan\n\n- ship sync\n");
    std::fs::rename(
        b.root.path().join("笔记/深层/notes.txt"),
        b.root.path().join("笔记/renamed.txt"),
    )
    .unwrap();
    std::fs::remove_file(b.root.path().join("empty.txt")).unwrap();
    a.sync();
    b.sync();
    a.sync();
    assert_eq!(a.tree(), b.tree());
    assert_eq!(a.read("笔记/renamed.txt").unwrap(), b"nested");
    assert!(a.read("empty.txt").is_none());
    assert_eq!(b.read("笔记/plan.md").unwrap(), b"# Plan\n\n- ship sync\n");

    // Nothing left to do: a further run transfers nothing.
    let quiet = a.sync();
    assert_eq!(
        (quiet.uploaded, quiet.downloaded, quiet.pending_remote),
        (0, 0, 0),
        "{quiet:?}"
    );
}

#[test]
fn concurrent_edits_keep_both_versions() {
    let Some(server) = Server::start() else {
        return;
    };
    let (mut a, words) = Device::first(&server);
    a.write("doc.md", b"base");
    a.sync();
    let mut b = a.join(&server, "Desktop", &words);
    b.sync();

    tick();
    a.write("doc.md", b"edited on A");
    b.write("doc.md", b"edited on B, longer");
    a.sync();
    let report = b.sync();
    assert_eq!(report.conflicts, 1, "{report:?}");
    a.sync();
    assert_eq!(a.tree(), b.tree());
    let tree = a.tree();
    assert_eq!(tree["doc.md"], b"edited on A");
    let copies: Vec<_> = tree
        .iter()
        .filter(|(k, _)| k.contains("(conflict"))
        .collect();
    assert_eq!(copies.len(), 1, "{tree:?}");
    assert_eq!(copies[0].1, b"edited on B, longer");
    assert_eq!(b.state.conflicts(10).unwrap().len(), 1);
}

#[test]
fn identical_edits_are_not_conflicts() {
    let Some(server) = Server::start() else {
        return;
    };
    let (mut a, words) = Device::first(&server);
    a.write("doc.md", b"base");
    a.sync();
    let mut b = a.join(&server, "Desktop", &words);
    b.sync();
    tick();
    a.write("doc.md", b"same edit");
    b.write("doc.md", b"same edit");
    a.sync();
    let report = b.sync();
    assert_eq!(report.conflicts, 0);
    assert_eq!(a.tree(), b.tree());
}

#[test]
fn an_edit_wins_over_a_deletion_on_either_side() {
    let Some(server) = Server::start() else {
        return;
    };
    let (mut a, words) = Device::first(&server);
    a.write("x.md", b"x");
    a.write("y.md", b"y");
    a.sync();
    let mut b = a.join(&server, "Desktop", &words);
    b.sync();

    tick();
    // A deletes x, B edits it. B deletes y, A edits it.
    std::fs::remove_file(a.root.path().join("x.md")).unwrap();
    b.write("x.md", b"x edited");
    std::fs::remove_file(b.root.path().join("y.md")).unwrap();
    a.write("y.md", b"y edited");
    a.sync();
    b.sync();
    a.sync();
    assert_eq!(a.tree(), b.tree());
    assert_eq!(a.read("x.md").unwrap(), b"x edited");
    assert_eq!(b.read("y.md").unwrap(), b"y edited");
}

#[test]
fn same_name_created_on_two_devices_keeps_both_and_converges() {
    let Some(server) = Server::start() else {
        return;
    };
    let (mut a, words) = Device::first(&server);
    a.sync();
    let mut b = a.join(&server, "Desktop", &words);
    b.sync();
    a.write("todo.md", b"from A");
    b.write("todo.md", b"from B");
    a.sync();
    b.sync();
    a.sync();
    b.sync();
    assert_eq!(a.tree(), b.tree());
    let tree = a.tree();
    let mut contents: Vec<_> = tree.values().cloned().collect();
    contents.sort();
    assert_eq!(
        contents,
        vec![b"from A".to_vec(), b"from B".to_vec()],
        "{tree:?}"
    );
}

#[test]
fn excluded_folders_are_never_deleted_remotely() {
    let Some(server) = Server::start() else {
        return;
    };
    let (mut a, words) = Device::first(&server);
    a.write("keep/a.md", b"a");
    a.write("other/b.md", b"b");
    a.sync();
    let mut b = a.join(&server, "Desktop", &words);
    b.excluded = vec![RelPath::parse("keep").unwrap()];
    b.sync();
    assert!(
        b.read("keep/a.md").is_none(),
        "excluded folder is not downloaded"
    );
    assert_eq!(b.read("other/b.md").unwrap(), b"b");
    b.write("other/c.md", b"c");
    b.sync();
    a.sync();
    assert_eq!(a.read("keep/a.md").unwrap(), b"a");
    assert_eq!(a.read("other/c.md").unwrap(), b"c");

    // Including it again downloads it.
    b.excluded.clear();
    b.sync();
    assert_eq!(a.tree(), b.tree());
}

#[test]
fn remote_deletions_go_to_the_sync_trash() {
    let Some(server) = Server::start() else {
        return;
    };
    let (mut a, words) = Device::first(&server);
    a.write("old.md", b"keep me somewhere");
    a.sync();
    let mut b = a.join(&server, "Desktop", &words);
    b.sync();
    std::fs::remove_file(a.root.path().join("old.md")).unwrap();
    a.sync();
    let report = b.sync();
    assert_eq!(report.removed_local, 1);
    assert!(b.read("old.md").is_none());
    let trash = b.root.path().join(".mochi/sync/trash");
    let kept: Vec<_> = walkdir(&trash);
    assert_eq!(kept.len(), 1);
    assert_eq!(std::fs::read(&kept[0]).unwrap(), b"keep me somewhere");
}

#[test]
fn large_edits_transfer_only_changed_chunks() {
    let Some(server) = Server::start() else {
        return;
    };
    let (mut a, words) = Device::first(&server);
    let mut data = pseudo_random(3 * 1024 * 1024, 9);
    a.write("video.bin", &data);
    a.sync();
    let mut b = a.join(&server, "Desktop", &words);
    b.sync();
    let blobs_before = walkdir(&server.data.path().join("blobs")).len();
    tick();
    data.splice(1_500_000..1_500_000, b"inserted".iter().copied());
    a.write("video.bin", &data);
    a.sync();
    let new_blobs = walkdir(&server.data.path().join("blobs")).len() - blobs_before;
    assert!(
        new_blobs <= 3,
        "only the edited region is uploaded, got {new_blobs} new chunks"
    );
    b.sync();
    assert_eq!(b.read("video.bin").unwrap(), data);
}

#[test]
fn join_with_passphrase_and_wrong_secrets_fail_cleanly() {
    let Some(server) = Server::start() else {
        return;
    };
    let (a, _) = Device::first(&server);
    let client = a.account.client().unwrap();
    let vault = account::vault_id(&a.state).unwrap().unwrap();
    let keyring = account::keyring(&a.account, &client, &vault)
        .unwrap()
        .unwrap();
    account::set_passphrase(&client, &vault, &keyring, "correct horse battery staple").unwrap();

    let (token, _) = client.issue_token(600).unwrap();
    let mut b = Device::enroll(&server, &token, "Phone");
    let b_client = b.account.client().unwrap();
    assert!(account::join(&b.account, &b_client, &mut b.state, "wrong passphrase!!").is_err());
    let other = mochi_sync::keys::RecoveryKey::generate().words();
    assert!(account::join(&b.account, &b_client, &mut b.state, &other).is_err());
    account::join(
        &b.account,
        &b_client,
        &mut b.state,
        "correct horse battery staple",
    )
    .unwrap();
    b.sync();
}

#[test]
fn a_server_rollback_stops_sync() {
    let Some(server) = Server::start() else {
        return;
    };
    let (mut a, _) = Device::first(&server);
    a.write("a.md", b"a");
    a.sync();
    a.state.set("checkpoint", "999").unwrap();
    let error = a.try_sync().unwrap_err();
    assert!(error.is::<RollbackDetected>(), "{error:#}");
}

#[test]
fn a_revoked_device_is_locked_out() {
    let Some(server) = Server::start() else {
        return;
    };
    let (mut a, words) = Device::first(&server);
    a.sync();
    let mut b = a.join(&server, "Desktop", &words);
    b.sync();
    a.account
        .client()
        .unwrap()
        .revoke_device(&b.account.device_id)
        .unwrap();
    let error = b.try_sync().unwrap_err();
    assert_eq!(
        mochi_sync::protocol::api_code(&error),
        Some("revoked"),
        "{error:#}"
    );
}

#[test]
fn many_files_sync_in_batches() {
    let Some(server) = Server::start() else {
        return;
    };
    let (mut a, words) = Device::first(&server);
    for i in 0..1200 {
        a.write(
            &format!("bulk/{:02}/{i}.md", i % 30),
            format!("file {i}").as_bytes(),
        );
    }
    let report = a.sync();
    assert_eq!(report.uploaded, 1200 + 31);
    let mut b = a.join(&server, "Desktop", &words);
    b.sync();
    assert_eq!(a.tree(), b.tree());
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn trace(line: &str) {
    if std::env::var_os("MOCHI_SYNC_TRACE").is_some() {
        eprintln!("{line}");
    }
}

fn files_of(device: &Device) -> Vec<String> {
    device
        .tree()
        .into_keys()
        .filter(|k| !k.ends_with('/'))
        .collect()
}

/// Random edits on three devices with random sync order. Invariants: all
/// devices converge, and every local edit that had not been synced yet when
/// another device changed the same file survives (as the file or a conflict copy).
#[test]
fn random_multi_device_histories_converge_without_losing_edits() {
    for seed in [7u64, 1234, 99991, 5150, 31337] {
        let Some(server) = Server::start() else {
            return;
        };
        let (first, words) = Device::first(&server);
        let mut devices = vec![first];
        devices[0].sync();
        let second = devices[0].join(&server, "Desktop", &words);
        let third = devices[0].join(&server, "Phone", &words);
        devices.push(second);
        devices.push(third);
        let mut rng = Rng(seed);
        let folders = ["", "a/", "b/c/"];
        // Content written on each device since its last successful sync.
        let mut unsynced: Vec<Vec<String>> = vec![Vec::new(); 3];
        let mut counter = 0;
        for _step in 0..60 {
            let d = rng.below(3);
            let files = files_of(&devices[d]);
            match rng.below(6) {
                0 | 1 if !files.is_empty() => {
                    let path = &files[rng.below(files.len())];
                    counter += 1;
                    let content = format!("edit {counter} by {d}");
                    // Overwriting one's own unsynced edit legitimately discards it.
                    let old = String::from_utf8(devices[d].read(path).unwrap()).unwrap();
                    unsynced[d].retain(|c| *c != old);
                    trace(&format!("{d}: edit {path} -> {content}"));
                    tick();
                    devices[d].write(path, content.as_bytes());
                    unsynced[d].push(content);
                }
                2 if !files.is_empty() => {
                    let path = files[rng.below(files.len())].clone();
                    let content = String::from_utf8(devices[d].read(&path).unwrap()).unwrap();
                    std::fs::remove_file(devices[d].root.path().join(&path)).unwrap();
                    trace(&format!("{d}: delete {path} ({content})"));
                    unsynced[d].retain(|c| *c != content);
                }
                3 if !files.is_empty() => {
                    let path = files[rng.below(files.len())].clone();
                    counter += 1;
                    let target = format!("{}moved{counter}.md", folders[rng.below(3)]);
                    let disk = devices[d].root.path();
                    std::fs::create_dir_all(disk.join(&target).parent().unwrap()).unwrap();
                    std::fs::rename(disk.join(&path), disk.join(&target)).unwrap();
                    trace(&format!("{d}: rename {path} -> {target}"));
                }
                4 => {
                    let report = devices[d].sync();
                    trace(&format!("{d}: sync {report:?}"));
                    unsynced[d].clear();
                }
                _ => {
                    counter += 1;
                    let content = format!("new {counter} by {d}");
                    let path = format!("{}f{counter}.md", folders[rng.below(3)]);
                    trace(&format!("{d}: create {path} -> {content}"));
                    devices[d].write(&path, content.as_bytes());
                    unsynced[d].push(content);
                }
            }
        }
        for _ in 0..3 {
            for device in &mut devices {
                device.sync();
            }
        }
        let tree = devices[0].tree();
        for device in &devices[1..] {
            assert_eq!(device.tree(), tree, "seed {seed}: devices diverged");
        }
        let contents: std::collections::HashSet<String> = tree
            .values()
            .map(|c| String::from_utf8(c.clone()).unwrap())
            .collect();
        for (d, pending) in unsynced.iter().enumerate() {
            for content in pending {
                assert!(
                    contents.contains(content),
                    "seed {seed}: device {d} lost {content:?}"
                );
            }
        }
        let quiet = devices[0].sync();
        assert_eq!(
            (quiet.uploaded, quiet.pending_remote),
            (0, 0),
            "seed {seed}: {quiet:?}"
        );
    }
}

#[test]
fn three_way_markdown_merge_resolves_disjoint_edits_without_conflict_copies() {
    let Some(server) = Server::start() else {
        return;
    };
    let (mut a, words) = Device::first(&server);
    a.write(
        "notes/plan.md",
        b"# Title\n\nParagraph 1\n\nParagraph 2\n\n## Footer\nOld footer\n",
    );
    a.sync();
    let mut b = a.join(&server, "Desktop", &words);
    b.sync();

    tick();
    a.write(
        "notes/plan.md",
        b"# New Title\n\nParagraph 1\n\nParagraph 2\n\n## Footer\nOld footer\n",
    );
    b.write(
        "notes/plan.md",
        b"# Title\n\nParagraph 1\n\nParagraph 2\n\n## Footer\nNew footer\n",
    );

    a.sync();
    let b_report = b.sync();
    assert_eq!(b_report.conflicts, 0, "{b_report:?}");
    a.sync();

    assert_eq!(a.tree(), b.tree());
    assert!(b.state.conflicts(10).unwrap().is_empty());
    let expected = b"# New Title\n\nParagraph 1\n\nParagraph 2\n\n## Footer\nNew footer\n";
    assert_eq!(
        a.read("notes/plan.md").as_deref(),
        Some(expected.as_slice())
    );
    assert_eq!(
        b.read("notes/plan.md").as_deref(),
        Some(expected.as_slice())
    );
    let file_count = a.tree().keys().filter(|k| !k.ends_with('/')).count();
    assert_eq!(file_count, 1);

    // Pre-merge copy of B's local edits is preserved in sync trash and can be restored safely.
    let trash = mochi_sync::trash::list_trash(b.root.path(), 10).unwrap();
    assert!(!trash.is_empty());
    let restored = mochi_sync::trash::restore_trash(b.root.path(), &trash[0].id).unwrap();
    assert_eq!(restored.as_string(), "notes/plan (restored).md");
    assert_eq!(
        b.read("notes/plan (restored).md").as_deref(),
        Some(b"# Title\n\nParagraph 1\n\nParagraph 2\n\n## Footer\nNew footer\n".as_slice())
    );
}

#[test]
fn local_folder_rename_and_file_rename_with_edit_preserve_identity() {
    let Some(server) = Server::start() else {
        return;
    };
    let (mut a, words) = Device::first(&server);
    a.write("folder/one.md", b"alpha");
    a.write("folder/sub/two.md", b"beta");
    a.write("note.md", b"# v1\n\nParagraph\n\n## End\nv1\n");
    a.sync();
    let mut b = a.join(&server, "Desktop", &words);
    b.sync();

    let id_of = |device: &Device, path: &str| {
        device
            .state
            .entries()
            .unwrap()
            .into_iter()
            .find(|e| e.path.as_deref() == Some(path))
            .map(|e| e.file_id)
            .unwrap()
    };
    let one_id = id_of(&a, "folder/one.md");
    let two_id = id_of(&a, "folder/sub/two.md");
    let note_id = id_of(&a, "note.md");

    tick();
    std::fs::rename(a.root.path().join("folder"), a.root.path().join("archive")).unwrap();
    std::fs::rename(
        a.root.path().join("note.md"),
        a.root.path().join("renamed.md"),
    )
    .unwrap();
    a.write("renamed.md", b"# v1\n\nParagraph\n\n## End\nlocal edit\n");
    b.write("note.md", b"# v2\n\nParagraph\n\n## End\nv1\n");

    b.sync();
    let a_report = a.sync();
    assert_eq!(a_report.conflicts, 0, "{a_report:?}");
    b.sync();

    assert_eq!(a.tree(), b.tree());
    assert_eq!(id_of(&a, "archive/one.md"), one_id);
    assert_eq!(id_of(&a, "archive/sub/two.md"), two_id);
    assert_eq!(id_of(&a, "renamed.md"), note_id);
    assert!(a.read("note.md").is_none(), "moved file must not resurrect");
    assert_eq!(
        a.read("renamed.md").as_deref(),
        Some(b"# v2\n\nParagraph\n\n## End\nlocal edit\n".as_slice())
    );
}

#[test]
fn device_pairing_sas_unverified_exclusion_and_revocation_rotates_epoch() {
    let Some(server) = Server::start() else {
        return;
    };
    let (mut a, words) = Device::first(&server);
    a.write("epoch1.md", b"secret 1");
    a.sync();

    let a_client = a.account.client().unwrap();
    let vault = account::vault_id(&a.state).unwrap().unwrap();
    let kr = account::keyring(&a.account, &a_client, &vault)
        .unwrap()
        .unwrap();
    let passphrase = "correct horse battery staple";
    account::set_passphrase(&a_client, &vault, &kr, passphrase).unwrap();

    // Enroll device B via pairing and a rogue device that is never approved or joined.
    let (tok_b, _) = a_client.issue_token(600).unwrap();
    let mut b = Device::enroll(&server, &tok_b, "Phone");
    let b_client = b.account.client().unwrap();
    let (p_vault, pairing) = account::start_pairing(&b_client).unwrap();
    assert_eq!(p_vault, vault);

    let (tok_rogue, _) = a_client.issue_token(600).unwrap();
    let rogue = Device::enroll(&server, &tok_rogue, "Rogue");

    let (_, sas_a) = account::claim_pairing(&a.account, &a_client, &vault, &pairing.id).unwrap();
    assert_eq!(sas_a.len(), 6);
    assert!(sas_a.bytes().all(|c| c.is_ascii_digit()));
    let poll =
        account::poll_pairing(&b.account, &b_client, &mut b.state, &vault, &pairing.id).unwrap();
    assert_eq!(
        poll,
        account::PairingPoll::Waiting {
            sas: Some(sas_a.clone())
        }
    );

    account::approve_pairing(&a.account, &a_client, &vault, &pairing.id).unwrap();
    assert!(
        a_client
            .keyring(
                &vault.hex(),
                &account::device_slot(&rogue.account.device_id)
            )
            .unwrap()
            .is_none(),
        "unverified server device must never receive a wrapped keyring slot"
    );

    assert_eq!(
        account::poll_pairing(&b.account, &b_client, &mut b.state, &vault, &pairing.id).unwrap(),
        account::PairingPoll::Approved
    );
    b.sync();
    assert_eq!(b.read("epoch1.md").as_deref(), Some(b"secret 1".as_slice()));

    // Revoking B must rotate the keyring to epoch 2 while preserving recovery & passphrase access.
    assert!(
        account::revoke_and_rotate(&a.account, &a_client, Some(&vault), &b.account.device_id)
            .unwrap()
    );
    let kr_after = account::keyring(&a.account, &a_client, &vault)
        .unwrap()
        .unwrap();
    assert_eq!(kr_after.current_epoch(), 2);
    assert!(a_client
        .keyring(
            &vault.hex(),
            &account::device_slot(&rogue.account.device_id)
        )
        .unwrap()
        .is_none());
    let revoked_err = b.try_sync().unwrap_err();
    assert_eq!(
        mochi_sync::protocol::api_code(&revoked_err),
        Some("revoked")
    );

    a.write("epoch2.md", b"secret 2");
    a.sync();

    let mut c = a.join(&server, "Tablet", &words);
    c.sync();
    assert_eq!(c.read("epoch1.md").as_deref(), Some(b"secret 1".as_slice()));
    assert_eq!(c.read("epoch2.md").as_deref(), Some(b"secret 2".as_slice()));

    let mut d = a.join(&server, "WorkPC", passphrase);
    d.sync();
    assert_eq!(d.read("epoch1.md").as_deref(), Some(b"secret 1".as_slice()));
    assert_eq!(d.read("epoch2.md").as_deref(), Some(b"secret 2".as_slice()));
}

#[test]
fn selective_409_commit_subset_lands_clean_files_immediately() {
    let Some(server) = Server::start() else {
        return;
    };
    let (mut a, words) = Device::first(&server);
    a.write("conflict.md", b"base");
    a.write("clean1.md", b"c1");
    a.sync();
    let mut b = a.join(&server, "Desktop", &words);
    b.sync();

    tick();
    a.write("conflict.md", b"local");
    a.write("clean1.md", b"c1-updated");
    a.write("clean2.md", b"c2");
    b.write("conflict.md", b"remote");

    let client = a.account.client().unwrap();
    let vault = account::vault_id(&a.state).unwrap().unwrap();
    let keyring = account::keyring(&a.account, &client, &vault)
        .unwrap()
        .unwrap();
    let limits = client.info().unwrap().limits;
    let options = Options {
        device_id: a.account.device_id.clone(),
        device_name: a.account.device_name.clone(),
        max_file_bytes: 64 << 20,
        excluded: Vec::new(),
        quiet_period: Duration::ZERO,
    };
    let cancel = AtomicBool::new(false);
    let run = engine::Run {
        root: a.root.path(),
        client: &client,
        vault,
        keyring: &keyring,
        limits: &limits,
        options: &options,
        cancel: &cancel,
    };

    let mut pull_count = 0usize;
    let mut injected_conflict = false;
    let mut verified_subset_on_retry = false;
    let mut on_progress = |progress: engine::Progress| {
        if progress.phase == engine::Phase::Uploading && !injected_conflict {
            injected_conflict = true;
            // Commit B's edit right before A commits so A receives 409 on conflict.md only.
            b.sync();
        } else if progress.phase == engine::Phase::Pulling {
            pull_count += 1;
            if pull_count == 2 && !verified_subset_on_retry {
                verified_subset_on_retry = true;
                // clean1.md and clean2.md must already be committed on the server from round 1.
                b.sync();
                assert_eq!(
                    b.read("clean1.md").as_deref(),
                    Some(b"c1-updated".as_slice())
                );
                assert_eq!(b.read("clean2.md").as_deref(), Some(b"c2".as_slice()));
            }
        }
    };
    let report = engine::run(&run, &mut a.state, &mut on_progress).unwrap();
    assert!(injected_conflict);
    assert!(verified_subset_on_retry);
    assert!(report.uploaded >= 2, "{report:?}");

    a.sync();
    b.sync();
    a.sync();
    assert_eq!(a.tree(), b.tree());
}

fn walkdir(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(read) = std::fs::read_dir(dir) else {
        return out;
    };
    for item in read.flatten() {
        if item.path().is_dir() {
            out.extend(walkdir(&item.path()));
        } else {
            out.push(item.path());
        }
    }
    out
}
