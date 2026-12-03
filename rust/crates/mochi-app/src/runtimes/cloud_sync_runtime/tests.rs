use super::*;

struct TempDir {
    path: PathBuf,
    _directory: tempfile::TempDir,
}

impl TempDir {
    fn new(_label: &str) -> Self {
        let path_dir = tempfile::tempdir().unwrap();
        let path = path_dir.path().to_path_buf();
        Self {
            path,
            _directory: path_dir,
        }
    }
}

struct Server {
    child: std::process::Child,
    url: String,
    token: String,
    _data: TempDir,
    _binary: tempfile::TempDir,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Builds and starts the Go server, or returns `None` when Go is unavailable.
fn server() -> Option<Server> {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../sync-server");
    let binary_dir = tempfile::tempdir().unwrap();
    let binary = binary_dir.path().join("inkcove-sync-server-app-test.exe");
    let built = ["go", r"C:\Program Files\Go\bin\go.exe"].iter().any(|go| {
        std::process::Command::new(go)
            .args(["build", "-o"])
            .arg(&binary)
            .arg("./cmd/inkcove-sync-server")
            .current_dir(&source)
            .env("CGO_ENABLED", "0")
            .status()
            .is_ok_and(|s| s.success())
    });
    if !built {
        eprintln!("skipping: Go toolchain not available");
        return None;
    }
    let data = TempDir::new("server");
    let output = std::process::Command::new(&binary)
        .args(["admin", "create-account", "--name", "app", "--data"])
        .arg(&data.path)
        .output()
        .unwrap();
    let token = String::from_utf8(output.stdout)
        .unwrap()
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
    let child = std::process::Command::new(&binary)
        .args([
            "serve",
            "--allow-plain-http",
            "--log-level",
            "error",
            "--listen",
        ])
        .arg(format!("127.0.0.1:{port}"))
        .arg("--data")
        .arg(&data.path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let url = format!("http://127.0.0.1:{port}");
    let client = mochi_sync::protocol::Client::new(&url).unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while client.info().is_err() {
        assert!(Instant::now() < deadline, "server did not start");
        std::thread::sleep(Duration::from_millis(100));
    }
    Some(Server {
        child,
        url,
        token,
        _data: data,
        _binary: binary_dir,
    })
}

fn wait_for(sync: &CloudSync, what: &str, done: impl Fn(&Snapshot) -> bool) -> Snapshot {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let snapshot = sync.snapshot();
        if done(&snapshot) {
            return snapshot;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}: stage {:?}, notice {:?}, error {:?}",
            snapshot.stage,
            snapshot.notice.as_ref().map(|n| n.text.clone()),
            snapshot.last_error
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn start(root: &Path) -> CloudSync {
    CloudSync::start_with(root.to_path_buf(), Arc::new(|| {}), Duration::ZERO)
}

fn sync_and_wait(sync: &CloudSync, what: &str) {
    let before = sync.snapshot().last_success_ms;
    // Make sure the next success has a different timestamp.
    std::thread::sleep(Duration::from_millis(5));
    sync.send(Command::SyncNow);
    wait_for(sync, what, |s| {
        s.last_success_ms != before && s.activity.is_none()
    });
}

#[test]
fn the_settings_flow_connects_two_devices_and_syncs_files() {
    let Some(server) = server() else { return };
    let laptop = TempDir::new("laptop");
    std::fs::create_dir_all(laptop.path.join("笔记")).unwrap();
    std::fs::write(laptop.path.join("笔记/计划.md"), "# 计划").unwrap();

    let a = start(&laptop.path);
    wait_for(&a, "first load", |s| s.stage == Stage::NotConnected);
    a.send(Command::Connect {
        url: server.url.clone(),
        token: Zeroizing::new(server.token.clone()),
        device_name: "Laptop".into(),
    });
    wait_for(&a, "enrollment", |s| s.stage == Stage::NeedsVault);
    a.send(Command::CreateVault);
    let words = wait_for(&a, "vault", |s| s.recovery_words.is_some())
        .recovery_words
        .unwrap();
    assert_eq!(words.split(' ').count(), 24);
    a.send(Command::DismissRecovery);
    wait_for(&a, "first sync", |s| {
        s.last_success_ms.is_some() && s.activity.is_none()
    });
    a.send(Command::IssueToken);
    let token = wait_for(&a, "token", |s| s.issued_token.is_some())
        .issued_token
        .unwrap();

    // A second window on the same workspace must not sync concurrently.
    let second_window = start(&laptop.path);
    wait_for(&second_window, "lock", |s| s.stage == Stage::Locked);
    drop(second_window);

    let desktop = TempDir::new("desktop");
    let b = start(&desktop.path);
    wait_for(&b, "first load", |s| s.stage == Stage::NotConnected);
    b.send(Command::Connect {
        url: server.url.clone(),
        token: Zeroizing::new(token),
        device_name: "Desktop".into(),
    });
    wait_for(&b, "enrollment", |s| {
        s.stage == Stage::NeedsVault && s.vaults_exist
    });
    b.send(Command::Join(Zeroizing::new("wrong passphrase!".into())));
    wait_for(&b, "rejected secret", |s| {
        s.notice.as_ref().is_some_and(|n| n.error)
    });
    b.send(Command::Join(words));
    wait_for(&b, "joined and synced", |s| {
        s.last_success_ms.is_some() && s.activity.is_none()
    });
    assert_eq!(
        std::fs::read_to_string(desktop.path.join("笔记/计划.md")).unwrap(),
        "# 计划"
    );

    // Excluding a folder on B never deletes it anywhere.
    b.send(Command::UpdatePrefs(Prefs {
        excluded: vec!["笔记".into()],
        ..Prefs::default()
    }));
    sync_and_wait(&b, "B sync after exclusion");
    std::fs::write(laptop.path.join("new.md"), "new").unwrap();
    sync_and_wait(&a, "A upload");
    sync_and_wait(&b, "B download");
    assert_eq!(
        std::fs::read_to_string(desktop.path.join("new.md")).unwrap(),
        "new"
    );
    sync_and_wait(&a, "A after B");
    assert!(laptop.path.join("笔记/计划.md").exists());

    b.send(Command::RefreshDevices);
    let devices = wait_for(&b, "devices", |s| s.devices.len() == 2).devices;
    assert_eq!(devices.iter().filter(|d| d.this_device).count(), 1);

    // Disconnecting signs B out but leaves its files alone.
    b.send(Command::Disconnect);
    wait_for(&b, "disconnect", |s| s.stage == Stage::NotConnected);
    assert!(desktop.path.join("new.md").exists());
}

#[test]
fn reinstalled_os_dpapi_failure_recovers_via_reset_local_binding() {
    let dir = TempDir::new("dpapi-reinstall");
    std::fs::create_dir_all(dir.path.join("笔记")).unwrap();
    std::fs::write(dir.path.join("笔记/重要手稿.md"), "# 完好无损").unwrap();

    {
        let state = State::open(&dir.path).unwrap();
        state.set("server_url", "https://sync.example.com").unwrap();
        state.set("device_id", "old-device-id").unwrap();
        state.set("device_name", "OldWindowsPC").unwrap();
        // Simulate DPAPI ciphertext sealed under a wiped C: Windows user master key.
        state
            .set(
                "device_secret",
                "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=",
            )
            .unwrap();
        state.set("excluded", r#"["drafts"]"#).unwrap();
    }

    let sync = start(&dir.path);
    let failed = wait_for(&sync, "dpapi failure detected", |s| {
        matches!(s.stage, Stage::Failed(_))
    });
    assert!(failed.can_reset_local);
    assert_eq!(failed.server_url, "https://sync.example.com");
    assert_eq!(failed.prefs.excluded, ["drafts"]);

    sync.send(Command::ResetLocalBinding);
    let reset = wait_for(&sync, "reset local binding", |s| {
        s.stage == Stage::NotConnected && s.activity.is_none()
    });
    assert!(!reset.can_reset_local);
    assert_eq!(reset.server_url, "https://sync.example.com");
    assert_eq!(reset.prefs.excluded, ["drafts"]);
    assert!(reset.notice.as_ref().is_some_and(|n| !n.error));
    assert_eq!(
        std::fs::read_to_string(dir.path.join("笔记/重要手稿.md")).unwrap(),
        "# 完好无损"
    );
}

#[test]
fn corrupt_state_backup_preserves_database_and_sidecars_before_reset() {
    let dir = TempDir::new("corrupt-state");
    let sync_dir = mochi_sync::state::state_dir(&dir.path);
    std::fs::create_dir_all(&sync_dir).unwrap();
    let originals = [
        ("state.sqlite3", b"damaged database".as_slice()),
        ("state.sqlite3-wal", b"original WAL".as_slice()),
        ("state.sqlite3-shm", b"original SHM".as_slice()),
    ];
    for (name, bytes) in originals {
        std::fs::write(sync_dir.join(name), bytes).unwrap();
    }
    std::fs::write(dir.path.join("notes.md"), "# Keep this").unwrap();

    backup_corrupt_state_db(&dir.path).unwrap();
    let backups: Vec<_> = std::fs::read_dir(&sync_dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(backups.len(), 3);
    for (name, bytes) in originals {
        assert!(!sync_dir.join(name).exists());
        let ending = name.strip_prefix("state").unwrap();
        let backup = backups
            .iter()
            .find(|path| {
                let name = path.file_name().unwrap().to_string_lossy();
                name.starts_with("state.corrupt-") && name.ends_with(ending)
            })
            .expect("missing sync state backup");
        assert_eq!(std::fs::read(backup).unwrap(), bytes);
    }
    let state = State::open(&dir.path).unwrap();
    assert_eq!(state.get("device_id").unwrap(), None);
    assert_eq!(
        std::fs::read_to_string(dir.path.join("notes.md")).unwrap(),
        "# Keep this"
    );
}

#[test]
fn corrupt_state_backup_refuses_unknown_paths_without_moving_database() {
    let dir = TempDir::new("blocked-state-backup");
    let sync_dir = mochi_sync::state::state_dir(&dir.path);
    std::fs::create_dir_all(sync_dir.join("state.sqlite3-wal")).unwrap();
    let database = sync_dir.join("state.sqlite3");
    std::fs::write(&database, b"damaged database").unwrap();
    assert!(backup_corrupt_state_db(&dir.path).is_err());
    assert_eq!(std::fs::read(database).unwrap(), b"damaged database");
    assert_eq!(std::fs::read_dir(sync_dir).unwrap().count(), 2);
}

#[test]
fn manual_sync_now_uploads_fresh_edits_without_waiting_for_quiet_period() {
    let Some(server) = server() else { return };
    let laptop = TempDir::new("quiet-laptop");
    let desktop = TempDir::new("quiet-desktop");
    std::fs::write(laptop.path.join("note.md"), "v1").unwrap();

    // 使用默认的 30 秒静默窗口启动同步客户端。
    let a = CloudSync::start_with(laptop.path.clone(), Arc::new(|| {}), QUIET_PERIOD);
    wait_for(&a, "a load", |s| s.stage == Stage::NotConnected);
    a.send(Command::Connect {
        url: server.url.clone(),
        token: Zeroizing::new(server.token.clone()),
        device_name: "Laptop".into(),
    });
    wait_for(&a, "a enrolled", |s| s.stage == Stage::NeedsVault);
    a.send(Command::CreateVault);
    let words = wait_for(&a, "a vault", |s| s.recovery_words.is_some())
        .recovery_words
        .unwrap();
    a.send(Command::DismissRecovery);
    // 写入新内容后立即手动触发 SyncNow：应跳过静默期直接上传（deferred == 0）。
    std::fs::write(laptop.path.join("note.md"), "刚按 Ctrl+S 的最新正文").unwrap();
    sync_and_wait(&a, "manual SyncNow after fresh edit");
    assert_eq!(a.snapshot().deferred, 0);

    a.send(Command::IssueToken);
    let token = wait_for(&a, "token", |s| s.issued_token.is_some())
        .issued_token
        .unwrap();

    let b = CloudSync::start_with(desktop.path.clone(), Arc::new(|| {}), QUIET_PERIOD);
    wait_for(&b, "b load", |s| s.stage == Stage::NotConnected);
    b.send(Command::Connect {
        url: server.url.clone(),
        token: Zeroizing::new(token),
        device_name: "Desktop".into(),
    });
    wait_for(&b, "b enrolled", |s| {
        s.stage == Stage::NeedsVault && s.vaults_exist
    });
    b.send(Command::Join(words));
    wait_for(&b, "b joined", |s| {
        s.last_success_ms.is_some() && s.activity.is_none()
    });
    assert_eq!(
        std::fs::read_to_string(desktop.path.join("note.md")).unwrap(),
        "刚按 Ctrl+S 的最新正文"
    );
}

#[test]
fn pairing_revocation_conflict_resolution_and_trash_restore_flow() {
    let Some(server) = server() else { return };
    let laptop = TempDir::new("rt-laptop");
    let desktop = TempDir::new("rt-desktop");
    std::fs::write(laptop.path.join("doc.md"), "base line").unwrap();

    let a = start(&laptop.path);
    wait_for(&a, "a load", |s| s.stage == Stage::NotConnected);
    a.send(Command::Connect {
        url: server.url.clone(),
        token: Zeroizing::new(server.token.clone()),
        device_name: "Laptop".into(),
    });
    wait_for(&a, "a enrolled", |s| s.stage == Stage::NeedsVault);
    a.send(Command::CreateVault);
    wait_for(&a, "a vault", |s| s.recovery_words.is_some());
    a.send(Command::DismissRecovery);
    wait_for(&a, "a initial sync", |s| {
        s.last_success_ms.is_some() && s.activity.is_none()
    });

    // Exclude `.mochi-appdata` attempts must be stripped cleanly.
    a.send(Command::UpdatePrefs(Prefs {
        excluded: vec![".mochi-appdata".into(), "private".into()],
        ..Prefs::default()
    }));
    let prefs_snap = wait_for(&a, "prefs updated", |s| {
        s.prefs.excluded == vec!["private".to_owned()]
    });
    assert_eq!(prefs_snap.prefs.excluded, ["private"]);

    // Enroll B and pair via 6-digit SAS instead of typing recovery words.
    a.send(Command::IssueToken);
    let token = wait_for(&a, "token", |s| s.issued_token.is_some())
        .issued_token
        .unwrap();
    let b = start(&desktop.path);
    wait_for(&b, "b load", |s| s.stage == Stage::NotConnected);
    b.send(Command::Connect {
        url: server.url.clone(),
        token: Zeroizing::new(token),
        device_name: "Desktop".into(),
    });
    wait_for(&b, "b enrolled", |s| {
        s.stage == Stage::NeedsVault && s.vaults_exist
    });
    b.send(Command::StartPairing);
    wait_for(&b, "outgoing pairing started", |s| {
        s.outgoing_pairing.is_some()
    });

    a.send(Command::RefreshDevices);
    let pairing_id = wait_for(&a, "incoming pairing visible", |s| {
        !s.incoming_pairings.is_empty()
    })
    .incoming_pairings[0]
        .id
        .clone();
    a.send(Command::ClaimPairing(pairing_id.clone()));
    let sas_a = wait_for(&a, "sas on approver", |s| {
        s.incoming_pairings
            .first()
            .and_then(|p| p.sas.as_ref())
            .is_some()
    })
    .incoming_pairings[0]
        .sas
        .clone()
        .unwrap();
    let sas_b = wait_for(&b, "sas on requester", |s| {
        s.outgoing_pairing
            .as_ref()
            .and_then(|p| p.sas.as_ref())
            .is_some()
    })
    .outgoing_pairing
    .unwrap()
    .sas
    .unwrap();
    assert_eq!(sas_a, sas_b);
    assert_eq!(sas_a.len(), 6);

    a.send(Command::ApprovePairing(pairing_id));
    wait_for(&b, "b paired and synced", |s| {
        s.stage == Stage::Ready && s.last_success_ms.is_some() && s.activity.is_none()
    });
    assert_eq!(
        std::fs::read_to_string(desktop.path.join("doc.md")).unwrap(),
        "base line"
    );

    // Create an overlapping binary-like / single-line conflict and resolve it via ResolveConflict.
    std::thread::sleep(Duration::from_millis(25));
    std::fs::write(laptop.path.join("doc.md"), "laptop line").unwrap();
    std::fs::write(desktop.path.join("doc.md"), "desktop line").unwrap();
    sync_and_wait(&a, "a uploads laptop line");
    sync_and_wait(&b, "b hits conflict");
    let conflict_id =
        wait_for(&b, "conflict recorded", |s| !s.conflicts.is_empty()).conflicts[0].id;
    let before_trash = b.snapshot().trash_items.len();

    b.send(Command::ResolveConflict {
        id: conflict_id,
        use_copy: true,
    });
    let resolved = wait_for(&b, "conflict resolved", |s| {
        s.conflicts.is_empty() && s.activity.is_none() && s.trash_items.len() > before_trash
    });
    assert_eq!(
        std::fs::read_to_string(desktop.path.join("doc.md")).unwrap(),
        "desktop line"
    );
    sync_and_wait(&a, "a receives resolved doc.md");
    assert_eq!(
        std::fs::read_to_string(laptop.path.join("doc.md")).unwrap(),
        "desktop line"
    );

    // Restore trashed pre-resolution version cleanly without overwriting doc.md.
    let trash_id = resolved.trash_items[0].id.clone();
    b.send(Command::RestoreTrash(trash_id));
    wait_for(&b, "trash restored", |s| {
        s.notice
            .as_ref()
            .is_some_and(|n| !n.error && n.text.contains("restored"))
            && s.activity.is_none()
    });
    assert_eq!(
        std::fs::read_to_string(desktop.path.join("doc (restored).md")).unwrap(),
        "laptop line"
    );

    // Revoking Desktop rotates vault epoch and rejects Desktop on its next sync.
    a.send(Command::RefreshDevices);
    let desktop_id = wait_for(&a, "devices listed", |s| s.devices.len() == 2)
        .devices
        .into_iter()
        .find(|d| !d.this_device)
        .unwrap()
        .id;
    a.send(Command::RevokeDevice(desktop_id));
    wait_for(&a, "desktop revoked and rotated", |s| {
        s.devices.len() == 1 && s.activity.is_none()
    });
    sync_and_wait(&a, "a stays synced after epoch rotation");
    b.send(Command::SyncNow);
    wait_for(&b, "b rejected as revoked", |s| {
        s.last_error.is_some() && s.activity.is_none()
    });
}
