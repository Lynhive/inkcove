//! 云同步后台线程：每个打开的工作区一个线程。
//!
//! UI 只发送命令并读取状态快照，从不等待网络；工作线程从不触碰 UI 状态。
//! 同步引擎、协议和密钥管理都在 `mochi-sync` 中，这里只负责调度、偏好设置
//! 和把错误翻译成界面文案。
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};
use mochi_core::sync_appdata;
use mochi_sync::account::{self, Account, SecretStore};
use mochi_sync::engine::{self, Progress, RollbackDetected};
use mochi_sync::paths::RelPath;
use mochi_sync::protocol::{ApiError, Cancelled, NetworkError};
use mochi_sync::state::{Conflict, RunLock, State};
use zeroize::Zeroizing;

pub const DEFAULT_INTERVAL_MINUTES: u32 = 5;
pub const DEFAULT_MAX_FILE_MIB: u64 = 100;
pub const MAX_FILE_MIB: u64 = 4096;
const QUIET_PERIOD: Duration = Duration::from_secs(30);
const FIRST_RUN_DELAY: Duration = Duration::from_secs(5);
const LOCK_RETRY: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prefs {
    pub interval_minutes: u32,
    pub max_file_mib: u64,
    /// 本机不同步的工作区相对路径（文件夹或文件）。
    pub excluded: Vec<String>,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            interval_minutes: DEFAULT_INTERVAL_MINUTES,
            max_file_mib: DEFAULT_MAX_FILE_MIB,
            excluded: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Loading,
    /// 另一个墨池窗口正在同步这个工作区。
    Locked,
    NotConnected,
    /// 已注册设备，但还没有保险库密钥。
    NeedsVault,
    Ready,
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    Connecting,
    CreatingVault,
    Joining,
    Syncing,
    Working,
}

#[derive(Clone, Debug)]
pub struct DeviceRow {
    pub id: String,
    pub name: String,
    pub last_seen: i64,
    pub this_device: bool,
    pub fingerprint: String,
    pub verified: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutgoingPairing {
    pub id: String,
    pub vault_hex: String,
    pub sas: Option<String>,
    pub expires: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IncomingPairing {
    pub id: String,
    pub device_name: String,
    pub fingerprint: String,
    pub state: String,
    pub sas: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Notice {
    pub error: bool,
    pub text: String,
}

#[derive(Clone, Default)]
pub struct Snapshot {
    pub stage: Stage,
    /// `Stage::Failed` 时是否可在本机一键重置失效的同步绑定并重新连接。
    pub can_reset_local: bool,
    pub server_url: String,
    pub device_name: String,
    pub vaults_exist: bool,
    pub activity: Option<Activity>,
    pub progress: Option<Progress>,
    pub paused: bool,
    pub last_success_ms: Option<i64>,
    pub last_error: Option<String>,
    pub rollback: bool,
    pub pending_remote: usize,
    pub deferred: usize,
    pub notes: Vec<String>,
    pub conflicts: Vec<Conflict>,
    pub trash_items: Vec<mochi_sync::trash::TrashItem>,
    pub devices: Vec<DeviceRow>,
    pub outgoing_pairing: Option<OutgoingPairing>,
    pub incoming_pairings: Vec<IncomingPairing>,
    pub prefs: Prefs,
    /// 新生成的恢复密钥，只显示一次。
    pub recovery_words: Option<Zeroizing<String>>,
    pub issued_token: Option<String>,
    pub notice: Option<Notice>,
    pub next_run_ms: Option<i64>,
    /// Increments whenever the worker modifies workspace files (sync download, conflict resolve, trash restore).
    pub disk_revision: u64,
}

pub enum Command {
    Connect {
        url: String,
        token: Zeroizing<String>,
        device_name: String,
    },
    CreateVault,
    Join(Zeroizing<String>),
    StartPairing,
    CancelPairing,
    ClaimPairing(String),
    ApprovePairing(String),
    RejectPairing(String),
    SyncNow,
    SetPaused(bool),
    UpdatePrefs(Prefs),
    SetPassphrase(Zeroizing<String>),
    RemovePassphrase,
    RegenerateRecovery,
    DismissRecovery,
    RefreshDevices,
    RevokeDevice(String),
    IssueToken,
    DismissToken,
    Resync,
    DismissConflict(i64),
    ResolveConflict {
        id: i64,
        use_copy: bool,
    },
    RestoreTrash(String),
    Disconnect,
    /// 重装系统导致 DPAPI 设备密钥失效或本地状态损坏时，清除本机绑定并回到连接页（保留本地笔记与服务器地址）。
    ResetLocalBinding,
    Shutdown,
}

/// 指向某个工作区同步线程的句柄。丢弃时通知线程退出并中止正在进行的同步。
pub struct CloudSync {
    root: PathBuf,
    tx: Sender<Command>,
    snapshot: Arc<Mutex<Snapshot>>,
    cancel: Arc<AtomicBool>,
}

impl CloudSync {
    pub fn start(root: PathBuf, notify: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self::start_with(root, notify, QUIET_PERIOD)
    }

    /// `quiet` 是文件最后一次修改后、允许上传前要等待的时间。
    fn start_with(root: PathBuf, notify: Arc<dyn Fn() + Send + Sync>, quiet: Duration) -> Self {
        let (tx, rx) = channel();
        let snapshot = Arc::new(Mutex::new(Snapshot::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let worker = Worker {
            root: root.clone(),
            state: None,
            account: None,
            lock: None,
            snapshot: snapshot.clone(),
            notify,
            cancel: cancel.clone(),
            next_run: None,
            failures: 0,
            quiet,
        };
        let spawned = std::thread::Builder::new()
            .name("cloud-sync".into())
            .spawn(move || {
                let mut worker = worker;
                worker.init();
                loop {
                    let timeout = worker
                        .next_run
                        .map(|at| at.saturating_duration_since(Instant::now()))
                        .unwrap_or(Duration::from_secs(3600));
                    match rx.recv_timeout(timeout) {
                        Ok(Command::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
                        Ok(command) => {
                            worker.cancel.store(false, Ordering::Relaxed);
                            let outcome =
                                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                    worker.handle(command)
                                }));
                            if outcome.is_err() {
                                worker.fail_notice(mochi_i18n::text("cloud_sync.error.internal"));
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => {
                            if worker.next_run.is_some_and(|at| at <= Instant::now()) {
                                worker.cancel.store(false, Ordering::Relaxed);
                                let outcome =
                                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                        worker.scheduled()
                                    }));
                                if outcome.is_err() {
                                    worker.next_run = None;
                                    worker
                                        .fail_notice(mochi_i18n::text("cloud_sync.error.internal"));
                                }
                            }
                        }
                    }
                }
            });
        if spawned.is_err() {
            let mut s = snapshot.lock().unwrap_or_else(|e| e.into_inner());
            s.stage = Stage::Failed(mochi_i18n::text("cloud_sync.error.internal").into());
        }
        Self {
            root,
            tx,
            snapshot,
            cancel,
        }
    }

    /// 不启动线程、只显示给定快照的句柄（界面快照与预览用）。
    pub fn detached(root: PathBuf, snapshot: Snapshot) -> Self {
        let (tx, _) = channel();
        Self {
            root,
            tx,
            snapshot: Arc::new(Mutex::new(snapshot)),
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn snapshot(&self) -> Snapshot {
        self.snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// 直接修改快照中只与界面有关的字段（例如关闭提示），不经过工作线程排队。
    pub fn with_snapshot(&self, change: impl FnOnce(&mut Snapshot)) {
        change(&mut self.snapshot.lock().unwrap_or_else(|e| e.into_inner()));
    }

    pub fn send(&self, command: Command) {
        // 暂停、断开、重置绑定与退出指令必须能够立即打断正在进行的同步，无需排队等待。
        if matches!(
            command,
            Command::SetPaused(true)
                | Command::Disconnect
                | Command::ResetLocalBinding
                | Command::Shutdown
        ) {
            self.cancel.store(true, Ordering::Relaxed);
        }
        let _ = self.tx.send(command);
    }
}

impl Drop for CloudSync {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        let _ = self.tx.send(Command::Shutdown);
    }
}

/// Windows DPAPI（当前用户范围）保护设备私钥。
struct Dpapi;

impl SecretStore for Dpapi {
    fn protect(&self, plain: &[u8]) -> Result<Vec<u8>> {
        mochi_core::settings::protect_secret(plain)
    }
    fn unprotect(&self, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        mochi_core::settings::unprotect_secret(sealed).map(Zeroizing::new)
    }
}

pub fn default_device_name() -> String {
    std::env::var("COMPUTERNAME")
        .ok()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "Windows PC".into())
}

struct Worker {
    root: PathBuf,
    state: Option<State>,
    account: Option<Account>,
    lock: Option<RunLock>,
    snapshot: Arc<Mutex<Snapshot>>,
    notify: Arc<dyn Fn() + Send + Sync>,
    cancel: Arc<AtomicBool>,
    next_run: Option<Instant>,
    failures: u32,
    quiet: Duration,
}

impl Worker {
    fn update(&self, change: impl FnOnce(&mut Snapshot)) {
        {
            let mut snapshot = self.snapshot.lock().unwrap_or_else(|e| e.into_inner());
            change(&mut snapshot);
            snapshot.next_run_ms = self.next_run.map(|at| {
                now_ms() + at.saturating_duration_since(Instant::now()).as_millis() as i64
            });
        }
        (self.notify)();
    }

    fn fail_notice(&self, text: &str) {
        let text = text.to_owned();
        self.update(|s| {
            s.activity = None;
            s.progress = None;
            s.notice = Some(Notice { error: true, text });
        });
    }

    fn schedule(&mut self, after: Duration) {
        self.next_run = Some(Instant::now() + after);
    }

    fn init(&mut self) {
        if self.lock.is_none() {
            match RunLock::try_acquire(&self.root) {
                Ok(Some(lock)) => self.lock = Some(lock),
                Ok(None) => {
                    self.schedule(LOCK_RETRY);
                    self.update(|s| s.stage = Stage::Locked);
                    return;
                }
                Err(error) => {
                    let text = format!("{error:#}");
                    self.update(|s| s.stage = Stage::Failed(text));
                    return;
                }
            }
        }
        let state = match State::open(&self.root) {
            Ok(state) => state,
            Err(error) => {
                self.state = None;
                self.account = None;
                let text = format!("{error:#}");
                self.update(|s| {
                    s.stage = Stage::Failed(text);
                    s.can_reset_local = true;
                });
                return;
            }
        };
        let prefs = read_prefs(&state);
        let saved_url = state.get("server_url").ok().flatten().unwrap_or_default();
        let saved_device_name = state.get("device_name").ok().flatten().unwrap_or_default();
        let account = match account::load(&state, &Dpapi) {
            Ok(account) => account,
            Err(error) => {
                // 典型场景：知识库在 D 盘，重装 C 盘系统后本机 DPAPI 私钥无法解密。
                // 保留已打开的 State、原服务器地址与排除目录设置，允许用户一键重置本机绑定并输入恢复密钥重连。
                self.state = Some(state);
                self.account = None;
                self.next_run = None;
                let text = format!("{error:#}");
                self.update(|s| {
                    s.stage = Stage::Failed(text);
                    s.can_reset_local = true;
                    s.server_url = saved_url;
                    s.device_name = saved_device_name;
                    s.prefs = prefs;
                });
                return;
            }
        };
        let paused = state.get("paused").ok().flatten().as_deref() == Some("1");
        let last_success_ms = state.get_parsed("last_success_ms").ok().flatten();
        let conflicts = state.conflicts(50).unwrap_or_default();
        let trash_items = mochi_sync::trash::list_trash(&self.root, 50).unwrap_or_default();
        let has_vault = account::vault_id(&state).ok().flatten().is_some();
        let stage = match (&account, has_vault) {
            (None, _) => Stage::NotConnected,
            (Some(_), false) => Stage::NeedsVault,
            (Some(_), true) => Stage::Ready,
        };
        let server_url = account
            .as_ref()
            .map(|a| a.server_url.clone())
            .unwrap_or(saved_url);
        let device_name = account
            .as_ref()
            .map(|a| a.device_name.clone())
            .unwrap_or(saved_device_name);
        self.state = Some(state);
        self.account = account;
        self.next_run = None;
        if stage == Stage::Ready && !paused {
            self.schedule(FIRST_RUN_DELAY);
        }
        if stage == Stage::NeedsVault {
            self.refresh_vaults();
        }
        self.update(|s| {
            s.stage = stage;
            s.can_reset_local = false;
            s.server_url = server_url;
            s.device_name = device_name;
            s.prefs = prefs;
            s.paused = paused;
            s.last_success_ms = last_success_ms;
            s.conflicts = conflicts;
            s.trash_items = trash_items;
            s.outgoing_pairing = None;
            s.incoming_pairings.clear();
        });
    }

    fn scheduled(&mut self) {
        let (stage, outgoing) = {
            let s = self.snapshot.lock().unwrap_or_else(|e| e.into_inner());
            (s.stage.clone(), s.outgoing_pairing.clone())
        };
        match stage {
            Stage::Locked => self.init(),
            Stage::NeedsVault => {
                if let Some(op) = outgoing {
                    self.poll_outgoing_pairing(op);
                } else {
                    self.next_run = None;
                }
            }
            Stage::Ready => self.sync(false),
            _ => self.next_run = None,
        }
    }

    fn poll_outgoing_pairing(&mut self, op: OutgoingPairing) {
        if now_ms() / 1000 >= op.expires {
            self.next_run = None;
            self.update(|s| {
                s.outgoing_pairing = None;
                s.notice = Some(Notice {
                    error: true,
                    text: mochi_i18n::text("cloud_sync.error.pairing_expired").into(),
                });
            });
            return;
        }
        let Ok(vault) = mochi_sync::keys::VaultId::parse(&op.vault_hex) else {
            self.next_run = None;
            self.update(|s| s.outgoing_pairing = None);
            return;
        };
        let (Some(account), Some(state)) = (self.account.clone(), self.state.as_mut()) else {
            self.next_run = None;
            return;
        };
        let Ok(client) = account.client() else {
            self.schedule(Duration::from_secs(3));
            self.update(|_| {});
            return;
        };
        match account::poll_pairing(&account, &client, state, &vault, &op.id) {
            Ok(account::PairingPoll::Waiting { sas }) => {
                self.schedule(Duration::from_secs(2));
                self.update(|s| {
                    if let Some(cur) = &mut s.outgoing_pairing {
                        if cur.id == op.id {
                            cur.sas = sas;
                        }
                    }
                });
            }
            Ok(account::PairingPoll::Approved) => {
                self.next_run = None;
                self.update(|s| {
                    s.outgoing_pairing = None;
                    s.stage = Stage::Ready;
                    s.rollback = false;
                    s.notice = Some(Notice {
                        error: false,
                        text: mochi_i18n::text("cloud_sync.notice.joined").into(),
                    });
                });
                self.sync(true);
            }
            Ok(account::PairingPoll::Rejected) => {
                self.next_run = None;
                self.update(|s| {
                    s.outgoing_pairing = None;
                    s.notice = Some(Notice {
                        error: true,
                        text: mochi_i18n::text("cloud_sync.error.pairing_rejected").into(),
                    });
                });
            }
            Err(_) => {
                self.schedule(Duration::from_secs(3));
                self.update(|_| {});
            }
        }
    }

    fn refresh_vaults(&mut self) {
        let exists = self
            .account
            .as_ref()
            .and_then(|a| a.client().ok())
            .and_then(|c| c.vaults().ok())
            .is_some_and(|v| !v.is_empty());
        self.update(|s| s.vaults_exist = exists);
    }

    fn handle(&mut self, command: Command) {
        if self.lock.is_none() && !matches!(command, Command::Shutdown) {
            self.init();
            if self.lock.is_none() {
                return;
            }
        }
        let activity = match &command {
            Command::Connect { .. } => Some(Activity::Connecting),
            Command::CreateVault => Some(Activity::CreatingVault),
            Command::Join(_) => Some(Activity::Joining),
            Command::SetPassphrase(_)
            | Command::RemovePassphrase
            | Command::RegenerateRecovery
            | Command::RevokeDevice(_)
            | Command::IssueToken
            | Command::RefreshDevices
            | Command::StartPairing
            | Command::ClaimPairing(_)
            | Command::ApprovePairing(_)
            | Command::RejectPairing(_)
            | Command::ResolveConflict { .. }
            | Command::RestoreTrash(_)
            | Command::Disconnect
            | Command::ResetLocalBinding => Some(Activity::Working),
            _ => None,
        };
        if activity.is_some() {
            self.update(|s| {
                s.activity = activity;
                s.notice = None;
            });
        }
        let result = self.execute(command);
        self.update(|s| {
            if s.activity != Some(Activity::Syncing) {
                s.activity = None;
            }
        });
        match result {
            Ok(Some(text)) => self.update(|s| s.notice = Some(Notice { error: false, text })),
            Ok(None) => {}
            Err(error) => {
                let text = describe(&error);
                self.update(|s| s.notice = Some(Notice { error: true, text }));
            }
        }
    }

    fn state(&mut self) -> Result<&mut State> {
        self.state.as_mut().context("sync state is not available")
    }

    fn account(&self) -> Result<&Account> {
        self.account
            .as_ref()
            .ok_or_else(|| anyhow!(mochi_i18n::text("cloud_sync.error.not_connected")))
    }

    /// 执行命令；`Ok(Some(text))` 是要显示的成功提示。
    fn execute(&mut self, command: Command) -> Result<Option<String>> {
        match command {
            Command::Shutdown => Ok(None),
            Command::Connect {
                url,
                token,
                device_name,
            } => {
                let state = self.state()?;
                let account = account::enroll(state, &Dpapi, &url, &token, &device_name)?;
                let (server_url, name) = (account.server_url.clone(), account.device_name.clone());
                self.account = Some(account);
                self.refresh_vaults();
                self.update(|s| {
                    s.stage = Stage::NeedsVault;
                    s.server_url = server_url;
                    s.device_name = name;
                    s.last_success_ms = None;
                    s.conflicts.clear();
                });
                Ok(Some(mochi_i18n::text("cloud_sync.notice.connected").into()))
            }
            Command::CreateVault => {
                let account = self.account()?.clone();
                let client = account.client()?;
                let words = account::create_vault(&account, &client, self.state()?)?;
                self.update(|s| {
                    s.stage = Stage::Ready;
                    s.recovery_words = Some(words);
                    s.rollback = false;
                });
                Ok(None)
            }
            Command::Join(secret) => {
                let account = self.account()?.clone();
                let client = account.client()?;
                account::join(&account, &client, self.state()?, &secret)?;
                self.update(|s| {
                    s.outgoing_pairing = None;
                    s.stage = Stage::Ready;
                    s.rollback = false;
                });
                self.sync(true);
                Ok(Some(mochi_i18n::text("cloud_sync.notice.joined").into()))
            }
            Command::StartPairing => {
                let client = self.account()?.client()?;
                let (vault, info) = account::start_pairing(&client)?;
                self.schedule(Duration::from_secs(2));
                self.update(|s| {
                    s.outgoing_pairing = Some(OutgoingPairing {
                        id: info.id,
                        vault_hex: vault.hex(),
                        sas: None,
                        expires: info.expires,
                    });
                });
                Ok(None)
            }
            Command::CancelPairing => {
                let in_vault = self
                    .snapshot
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .stage
                    == Stage::NeedsVault;
                if in_vault {
                    self.next_run = None;
                }
                self.update(|s| s.outgoing_pairing = None);
                Ok(None)
            }
            Command::ClaimPairing(id) => {
                let account = self.account()?.clone();
                let (client, vault, _) = self.keyring()?;
                let _ = account::claim_pairing(&account, &client, &vault, &id)?;
                self.refresh_devices()?;
                Ok(None)
            }
            Command::ApprovePairing(id) => {
                let account = self.account()?.clone();
                let (client, vault, _) = self.keyring()?;
                account::approve_pairing(&account, &client, &vault, &id)?;
                self.refresh_devices()?;
                Ok(Some(
                    mochi_i18n::text("cloud_sync.notice.pairing_approved").into(),
                ))
            }
            Command::RejectPairing(id) => {
                let (client, vault, _) = self.keyring()?;
                account::reject_pairing(&client, &vault, &id)?;
                self.refresh_devices()?;
                Ok(None)
            }
            Command::SyncNow => {
                // 用户显式点击「立即同步」：跳过 30s 静默期防抖，立刻上传刚保存的笔记。
                self.sync(true);
                Ok(None)
            }
            Command::SetPaused(paused) => {
                self.state()?
                    .set("paused", if paused { "1" } else { "0" })?;
                if paused {
                    self.next_run = None;
                } else {
                    self.failures = 0;
                    self.schedule(Duration::ZERO);
                }
                self.update(|s| {
                    s.paused = paused;
                    s.activity = None;
                    s.progress = None;
                });
                Ok(None)
            }
            Command::UpdatePrefs(prefs) => {
                let prefs = Prefs {
                    interval_minutes: prefs.interval_minutes.clamp(1, 240),
                    max_file_mib: prefs.max_file_mib.clamp(1, MAX_FILE_MIB),
                    excluded: sanitize_excluded(prefs.excluded),
                };
                let state = self.state()?;
                state.set("interval_minutes", &prefs.interval_minutes.to_string())?;
                state.set("max_file_mib", &prefs.max_file_mib.to_string())?;
                state.set("excluded", &serde_json::to_string(&prefs.excluded)?)?;
                let ready = self
                    .snapshot
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .stage
                    == Stage::Ready;
                let paused = self
                    .snapshot
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .paused;
                if ready && !paused {
                    self.schedule(Duration::from_secs(2));
                }
                self.update(|s| s.prefs = prefs);
                Ok(None)
            }
            Command::SetPassphrase(passphrase) => {
                let (client, vault, keyring) = self.keyring()?;
                account::set_passphrase(&client, &vault, &keyring, &passphrase)?;
                Ok(Some(
                    mochi_i18n::text("cloud_sync.notice.passphrase_set").into(),
                ))
            }
            Command::RemovePassphrase => {
                let account = self.account()?.clone();
                let (client, vault, keyring) = self.keyring()?;
                account::remove_passphrase_and_sync_keyring(&account, &client, &vault, &keyring)?;
                Ok(Some(
                    mochi_i18n::text("cloud_sync.notice.passphrase_removed").into(),
                ))
            }
            Command::RegenerateRecovery => {
                let (client, vault, keyring) = self.keyring()?;
                let words = account::regenerate_recovery(&client, &vault, &keyring)?;
                self.update(|s| s.recovery_words = Some(words));
                Ok(None)
            }
            Command::DismissRecovery => {
                self.update(|s| s.recovery_words = None);
                let paused = self
                    .snapshot
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .paused;
                if !paused {
                    self.schedule(Duration::ZERO);
                }
                Ok(None)
            }
            Command::RefreshDevices => {
                self.refresh_devices()?;
                Ok(None)
            }
            Command::RevokeDevice(id) => {
                let account = self.account()?.clone();
                let client = account.client()?;
                let vault = self
                    .state
                    .as_ref()
                    .and_then(|s| account::vault_id(s).ok().flatten());
                let rotated = account::revoke_and_rotate(&account, &client, vault.as_ref(), &id)?;
                self.refresh_devices()?;
                let key = if rotated {
                    "cloud_sync.notice.device_revoked_rotated"
                } else {
                    "cloud_sync.notice.device_revoked"
                };
                Ok(Some(mochi_i18n::text(key).into()))
            }
            Command::IssueToken => {
                let (token, _) = self.account()?.client()?.issue_token(24 * 3600)?;
                self.update(|s| s.issued_token = Some(token));
                Ok(None)
            }
            Command::DismissToken => {
                self.update(|s| s.issued_token = None);
                Ok(None)
            }
            Command::Resync => {
                self.state()?.reset_progress()?;
                self.failures = 0;
                self.update(|s| {
                    s.rollback = false;
                    s.last_error = None;
                });
                self.sync(true);
                Ok(None)
            }
            Command::DismissConflict(id) => {
                let state = self.state()?;
                state.dismiss_conflict(id)?;
                let conflicts = state.conflicts(50)?;
                self.update(|s| s.conflicts = conflicts);
                Ok(None)
            }
            Command::ResolveConflict { id, use_copy } => {
                let root = self.root.clone();
                let Some(conflict) = self.state()?.conflict_by_id(id)? else {
                    let conflicts = self.state()?.conflicts(50)?;
                    self.update(|s| s.conflicts = conflicts);
                    return Ok(None);
                };
                let path_rel = RelPath::parse(&conflict.path)?;
                let copy_rel = RelPath::parse(&conflict.copy_path)?;
                let path_disk = path_rel.to_disk(&root);
                let copy_disk = copy_rel.to_disk(&root);
                let mut batch = None;
                if use_copy {
                    anyhow::ensure!(
                        copy_disk.is_file(),
                        "{}",
                        mochi_i18n::text("cloud_sync.conflicts.missing")
                    );
                    if path_disk.is_file() {
                        mochi_sync::trash::move_to_trash(&root, &mut batch, &path_disk, &path_rel)?;
                    }
                    if let Some(parent) = path_disk.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    std::fs::rename(&copy_disk, &path_disk)?;
                } else if copy_disk.is_file() {
                    mochi_sync::trash::move_to_trash(&root, &mut batch, &copy_disk, &copy_rel)?;
                }
                let state = self.state()?;
                state.dismiss_conflict(id)?;
                let conflicts = state.conflicts(50)?;
                let trash_items = mochi_sync::trash::list_trash(&root, 50).unwrap_or_default();
                let paused = self
                    .snapshot
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .paused;
                self.update(|s| {
                    s.conflicts = conflicts;
                    s.trash_items = trash_items;
                    s.disk_revision = s.disk_revision.wrapping_add(1);
                });
                if !paused {
                    self.sync(true);
                }
                Ok(Some(
                    mochi_i18n::text("cloud_sync.notice.conflict_resolved").into(),
                ))
            }
            Command::RestoreTrash(item_id) => {
                let restored = mochi_sync::trash::restore_trash(&self.root, &item_id)?;
                let trash_items = mochi_sync::trash::list_trash(&self.root, 50).unwrap_or_default();
                let (ready, paused) = {
                    let s = self.snapshot.lock().unwrap_or_else(|e| e.into_inner());
                    (s.stage == Stage::Ready, s.paused)
                };
                if ready && !paused {
                    self.schedule(Duration::from_secs(1));
                }
                self.update(|s| {
                    s.trash_items = trash_items;
                    s.disk_revision = s.disk_revision.wrapping_add(1);
                });
                Ok(Some(mochi_i18n::message(
                    "cloud_sync.notice.trash_restored",
                    &[("path", restored.as_string())],
                )))
            }
            Command::Disconnect => {
                let account = self.account.take();
                let result = account::disconnect(account.as_ref(), self.state()?);
                self.next_run = None;
                self.update(|s| {
                    let prefs = std::mem::take(&mut s.prefs);
                    *s = Snapshot {
                        stage: Stage::NotConnected,
                        prefs,
                        ..Snapshot::default()
                    };
                });
                result?;
                Ok(Some(
                    mochi_i18n::text("cloud_sync.notice.disconnected").into(),
                ))
            }
            Command::ResetLocalBinding => {
                self.account = None;
                self.next_run = None;
                self.failures = 0;
                let (saved_url, prefs) = if let Some(state) = self.state.as_mut() {
                    let url = state.get("server_url").ok().flatten().unwrap_or_default();
                    let prefs = read_prefs(state);
                    state.reset_all()?;
                    write_prefs(state, &prefs)?;
                    if !url.is_empty() {
                        let _ = state.set("server_url", &url);
                    }
                    (url, prefs)
                } else {
                    backup_corrupt_state_db(&self.root)?;
                    let state = State::open(&self.root)?;
                    let prefs = read_prefs(&state);
                    self.state = Some(state);
                    (String::new(), prefs)
                };
                self.update(|s| {
                    *s = Snapshot {
                        stage: Stage::NotConnected,
                        server_url: saved_url,
                        prefs,
                        ..Snapshot::default()
                    };
                });
                Ok(Some(
                    mochi_i18n::text("cloud_sync.notice.rebind_ready").into(),
                ))
            }
        }
    }

    fn keyring(
        &self,
    ) -> Result<(
        mochi_sync::protocol::Client,
        mochi_sync::keys::VaultId,
        mochi_sync::keys::Keyring,
    )> {
        let account = self.account()?;
        let client = account.client()?;
        let state = self.state.as_ref().context("sync state is not available")?;
        let vault = account::vault_id(state)?
            .ok_or_else(|| anyhow!(mochi_i18n::text("cloud_sync.error.no_vault")))?;
        let keyring = account::keyring(account, &client, &vault)?
            .ok_or_else(|| anyhow!(mochi_i18n::text("cloud_sync.error.no_access")))?;
        Ok((client, vault, keyring))
    }

    fn refresh_devices(&mut self) -> Result<()> {
        let account = self.account()?.clone();
        let client = account.client()?;
        let list = client.devices()?;
        let vault = self
            .state
            .as_ref()
            .and_then(|s| account::vault_id(s).ok().flatten());
        let keyring = vault
            .as_ref()
            .and_then(|v| account::keyring(&account, &client, v).ok().flatten());
        let rows = list
            .devices
            .into_iter()
            .filter(|d| !d.revoked)
            .map(|d| DeviceRow {
                this_device: d.id == list.self_id,
                verified: d.id == list.self_id
                    || !keyring.as_ref().is_some_and(|k| k.has_members())
                    || account::device_verified(keyring.as_ref(), vault.as_ref(), &d),
                fingerprint: account::key_fingerprint(&d.signing_key),
                id: d.id,
                name: d.name,
                last_seen: d.last_seen,
            })
            .collect();
        let incoming = vault
            .as_ref()
            .map(|v| refresh_incoming_pairings(&account, &client, v))
            .unwrap_or_default();
        self.update(|s| {
            s.devices = rows;
            s.incoming_pairings = incoming;
        });
        Ok(())
    }

    fn sync(&mut self, immediate: bool) {
        let (ready, paused, showing_words) = {
            let s = self.snapshot.lock().unwrap_or_else(|e| e.into_inner());
            (
                s.stage == Stage::Ready,
                s.paused,
                s.recovery_words.is_some(),
            )
        };
        if !ready || paused || showing_words {
            self.next_run = None;
            self.update(|_| {});
            return;
        }
        self.next_run = None;
        self.update(|s| {
            s.activity = Some(Activity::Syncing);
            s.progress = None;
        });
        let quiet_period = if immediate {
            Duration::ZERO
        } else {
            self.quiet
        };
        let result = self.sync_once(quiet_period);
        let interval = Duration::from_secs(
            u64::from(
                read_prefs(self.state.as_ref().expect("ready implies state")).interval_minutes,
            ) * 60,
        );
        match result {
            Ok(report) => {
                self.failures = 0;
                self.schedule(interval);
                let now = now_ms();
                let conflicts = self.state.as_ref().and_then(|s| {
                    let _ = s.set("last_success_ms", &now.to_string());
                    s.conflicts(50).ok()
                });
                let trash_items = mochi_sync::trash::list_trash(&self.root, 50).unwrap_or_default();
                let incoming = self.load_incoming_pairings();
                let disk_changed = report.downloaded + report.removed_local + report.conflicts > 0;
                self.update(|s| {
                    s.activity = None;
                    s.progress = None;
                    s.last_success_ms = Some(now);
                    s.last_error = None;
                    s.pending_remote = report.pending_remote;
                    s.deferred = report.deferred;
                    s.notes = report.notes;
                    s.trash_items = trash_items;
                    if let Some(incoming) = incoming {
                        s.incoming_pairings = incoming;
                    }
                    if disk_changed {
                        s.disk_revision = s.disk_revision.wrapping_add(1);
                    }
                    if let Some(conflicts) = conflicts {
                        s.conflicts = conflicts;
                    }
                });
            }
            Err(error) if error.is::<Cancelled>() => {
                self.update(|s| {
                    s.activity = None;
                    s.progress = None;
                });
            }
            Err(error) => {
                let rollback = error.is::<RollbackDetected>();
                let revoked = matches!(
                    error.downcast_ref::<ApiError>().map(|e| e.code.as_str()),
                    Some("revoked" | "unauthorized")
                );
                if rollback || revoked {
                    self.next_run = None;
                } else {
                    // 指数退避：30 秒起步，最长 30 分钟，带抖动。
                    self.failures = (self.failures + 1).min(8);
                    let base = 30u64 << (self.failures - 1);
                    let jitter =
                        u64::from(mochi_sync::crypto::random_bytes::<1>()[0]) % (base / 4 + 1);
                    self.schedule(
                        Duration::from_secs((base + jitter).min(30 * 60))
                            .min(interval.max(Duration::from_secs(30))),
                    );
                }
                let text = describe(&error);
                self.update(|s| {
                    s.activity = None;
                    s.progress = None;
                    s.rollback = rollback;
                    s.last_error = Some(text);
                });
            }
        }
    }

    fn sync_once(&mut self, quiet_period: Duration) -> Result<engine::Report> {
        let account = self.account()?.clone();
        let client = account.client()?.with_cancel(self.cancel.clone());
        let state = self.state.as_mut().context("sync state is not available")?;
        let vault = account::vault_id(state)?
            .ok_or_else(|| anyhow!(mochi_i18n::text("cloud_sync.error.no_vault")))?;
        let limits = client.info()?.limits;
        let keyring = account::keyring(&account, &client, &vault)?
            .ok_or_else(|| anyhow!(mochi_i18n::text("cloud_sync.error.no_access")))?;
        let prefs = read_prefs(state);
        let options = engine::Options {
            device_id: account.device_id.clone(),
            device_name: account.device_name.clone(),
            max_file_bytes: prefs.max_file_mib * 1024 * 1024,
            excluded: prefs
                .excluded
                .iter()
                .filter_map(|p| RelPath::parse(p).ok())
                .collect(),
            quiet_period,
        };
        let run = engine::Run {
            root: &self.root,
            client: &client,
            vault,
            keyring: &keyring,
            limits: &limits,
            options: &options,
            cancel: &self.cancel,
        };
        let snapshot = self.snapshot.clone();
        let notify = self.notify.clone();
        let mut last = Instant::now();
        let mut on_progress = |progress| {
            if last.elapsed() >= Duration::from_millis(200) {
                last = Instant::now();
                snapshot.lock().unwrap_or_else(|e| e.into_inner()).progress = Some(progress);
                notify();
            }
        };
        // Application data under .mochi (AI conversations, templates, favorites) travels
        // through the mirror folder; agenda and app-data conflicts are merged, not copied.
        // The phone runs the same sequence (mochi-android sync_mobile.rs).
        sync_appdata::reconcile(&self.root).context("cannot prepare application data")?;
        let report = engine::run(&run, state, &mut on_progress)?;
        let mut merged = false;
        for conflict in state.conflicts(200)? {
            if sync_appdata::merge_conflict(&self.root, &conflict.path, &conflict.copy_path)
                .unwrap_or(false)
            {
                state.dismiss_conflict(conflict.id)?;
                merged = true;
            }
        }
        let after = sync_appdata::reconcile(&self.root).context("cannot apply application data")?;
        remember_synced(&self.root, state)?;
        if !merged && after.exported == 0 {
            return Ok(report);
        }
        // Merged or newly exported data goes back up in the same sync when possible.
        let second = engine::run(&run, state, &mut on_progress)?;
        sync_appdata::reconcile(&self.root)?;
        remember_synced(&self.root, state)?;
        Ok(engine::Report {
            pulled: report.pulled + second.pulled,
            downloaded: report.downloaded + second.downloaded,
            uploaded: report.uploaded + second.uploaded,
            removed_local: report.removed_local + second.removed_local,
            conflicts: report.conflicts + second.conflicts,
            deferred: second.deferred,
            pending_remote: second.pending_remote,
            notes: [report.notes, second.notes].concat(),
        })
    }

    fn load_incoming_pairings(&self) -> Option<Vec<IncomingPairing>> {
        let account = self.account.as_ref()?;
        let state = self.state.as_ref()?;
        let vault = account::vault_id(state).ok().flatten()?;
        let client = account.client().ok()?;
        Some(refresh_incoming_pairings(account, &client, &vault))
    }
}

fn refresh_incoming_pairings(
    account: &Account,
    client: &mochi_sync::protocol::Client,
    vault: &mochi_sync::keys::VaultId,
) -> Vec<IncomingPairing> {
    let Ok(list) = client.list_pairings(&vault.hex()) else {
        return Vec::new();
    };
    list.into_iter()
        .filter(|p| {
            p.device.id != account.device_id
                && (p.state == "pending"
                    || (p.state == "claimed"
                        && p.approver
                            .as_ref()
                            .is_some_and(|a| a.id == account.device_id)))
        })
        .map(|p| {
            let sas = account::pairing_sas_for_approver(account, vault, &p);
            IncomingPairing {
                id: p.id,
                device_name: p.device.name,
                fingerprint: account::key_fingerprint(&p.device.signing_key),
                state: p.state,
                sas,
            }
        })
        .collect()
}

fn sanitize_excluded(excluded: Vec<String>) -> Vec<String> {
    excluded
        .into_iter()
        .filter(|p| {
            RelPath::parse(p).is_ok_and(|r| {
                !r.components().is_empty()
                    && r.components()
                        .first()
                        .is_none_or(|c| c != sync_appdata::MIRROR_DIR)
            })
        })
        .collect()
}

/// Snapshots mergeable files whose disk content is exactly the engine's synced revision, so
/// later conflicts on them merge three ways.
fn remember_synced(root: &Path, state: &State) -> Result<()> {
    let synced: Vec<String> = state
        .entries()?
        .into_iter()
        .filter(|entry| !entry.data.deleted)
        .filter_map(|entry| {
            let path = entry.path?;
            if !sync_appdata::is_mergeable_path(&path) {
                return None;
            }
            let disk = path
                .split('/')
                .fold(root.to_path_buf(), |disk, part| disk.join(part));
            let meta = std::fs::symlink_metadata(disk).ok()?;
            let mtime_ns = meta
                .modified()
                .ok()?
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?
                .as_nanos() as i64;
            (entry.fingerprint
                == Some(mochi_sync::state::Fingerprint {
                    size: meta.len(),
                    mtime_ns,
                }))
            .then_some(path)
        })
        .collect();
    sync_appdata::remember_synced(root, synced.iter().map(String::as_str));
    Ok(())
}

fn read_prefs(state: &State) -> Prefs {
    let defaults = Prefs::default();
    Prefs {
        interval_minutes: state
            .get_parsed("interval_minutes")
            .ok()
            .flatten()
            .unwrap_or(defaults.interval_minutes)
            .clamp(1, 240),
        max_file_mib: state
            .get_parsed("max_file_mib")
            .ok()
            .flatten()
            .unwrap_or(defaults.max_file_mib)
            .clamp(1, MAX_FILE_MIB),
        excluded: sanitize_excluded(
            state
                .get("excluded")
                .ok()
                .flatten()
                .and_then(|raw| serde_json::from_str(&raw).ok())
                .unwrap_or_default(),
        ),
    }
}

fn write_prefs(state: &State, prefs: &Prefs) -> Result<()> {
    state.set("interval_minutes", &prefs.interval_minutes.to_string())?;
    state.set("max_file_mib", &prefs.max_file_mib.to_string())?;
    state.set("excluded", &serde_json::to_string(&prefs.excluded)?)?;
    Ok(())
}

fn backup_corrupt_state_db(root: &Path) -> Result<()> {
    let dir = mochi_sync::state::state_dir(root);
    let stamp = format!("{}-{}", now_ms(), std::process::id());
    let mut pending = Vec::new();
    for suffix in ["", "-wal", "-shm"] {
        let src = dir.join(format!("state.sqlite3{suffix}"));
        match std::fs::symlink_metadata(&src) {
            Ok(meta) => anyhow::ensure!(
                meta.file_type().is_file(),
                "cannot back up a sync state path that is not a regular file: {}",
                src.display()
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error).context("cannot inspect the damaged sync state"),
        }
        let dst = dir.join(format!("state.corrupt-{stamp}.sqlite3{suffix}"));
        match std::fs::symlink_metadata(&dst) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error).context("cannot inspect the sync state backup"),
            Ok(_) => anyhow::bail!("sync state backup already exists: {}", dst.display()),
        }
        pending.push((src, dst));
    }
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (src, dst) in pending {
        if let Err(error) = std::fs::rename(&src, &dst) {
            let mut rollback_errors = Vec::new();
            for (original, backup) in moved.iter().rev() {
                if let Err(restore) = std::fs::rename(backup, original) {
                    rollback_errors.push(format!("{}: {restore}", backup.display()));
                }
            }
            return Err(error).with_context(|| {
                format!(
                    "cannot back up {}; sync state was not reset{}",
                    src.display(),
                    if rollback_errors.is_empty() {
                        String::new()
                    } else {
                        format!("; retained backups: {}", rollback_errors.join(", "))
                    }
                )
            });
        }
        moved.push((src, dst));
    }
    Ok(())
}

fn now_ms() -> i64 {
    mochi_core::jstime::system_time_millis(std::time::SystemTime::now()).unwrap_or(0)
}

/// 把同步错误翻译成界面文案。
pub fn describe(error: &anyhow::Error) -> String {
    if error.is::<Cancelled>() {
        return mochi_i18n::text("cloud_sync.error.cancelled").into();
    }
    if error.is::<RollbackDetected>() {
        return mochi_i18n::text("cloud_sync.error.rollback").into();
    }
    if error.is::<account::NoMatchingVault>() {
        return mochi_i18n::text("cloud_sync.error.no_matching_vault").into();
    }
    if let Some(network) = error.downcast_ref::<NetworkError>() {
        return mochi_i18n::message("cloud_sync.error.network", &[("detail", network.0.clone())]);
    }
    if let Some(api) = error.downcast_ref::<ApiError>() {
        let key = match api.code.as_str() {
            "revoked" => "cloud_sync.error.revoked",
            "unauthorized" => "cloud_sync.error.unauthorized",
            "invalid_token" => "cloud_sync.error.invalid_token",
            "quota_exceeded" => "cloud_sync.error.quota",
            "rate_limited" | "too_many" | "busy" => "cloud_sync.error.busy",
            "clock_skew" => "cloud_sync.error.clock",
            "corrupt_blob" => "cloud_sync.error.server_corrupt",
            _ => {
                return mochi_i18n::message(
                    "cloud_sync.error.server",
                    &[("code", api.code.clone()), ("detail", api.message.clone())],
                )
            }
        };
        return mochi_i18n::text(key).into();
    }
    format!("{error:#}")
}

#[cfg(test)]
mod tests;
