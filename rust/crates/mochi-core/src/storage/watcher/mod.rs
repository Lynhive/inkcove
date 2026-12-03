//! 文件系统变更先在后台工作线程完成归并消抖，再分发给上层消费者。

use crate::paths::path_key as normalize_key;

mod reconcile;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use notify::{RecursiveMode, Watcher};

use self::reconcile::{RawMessage, Reconciler};

/// 写入稳定等待（chokidar `awaitWriteFinish.stabilityThreshold`）。
pub const STABILITY_DELAY: Duration = Duration::from_millis(500);
/// 合并窗口（`main.ts` 的 120ms flush 周期）。
pub const COALESCE_WINDOW: Duration = Duration::from_millis(120);
const RAW_BATCH_QUIET: Duration = STABILITY_DELAY;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WatchChangeType {
    Add,
    Change,
    Unlink,
    AddDir,
    UnlinkDir,
    Rename,
    RenameDir,
}

impl WatchChangeType {
    fn is_dir_event(self) -> bool {
        matches!(self, Self::AddDir | Self::UnlinkDir | Self::RenameDir)
    }

    fn is_rename(self) -> bool {
        matches!(self, Self::Rename | Self::RenameDir)
    }
}

/// 合并后的变更事件（路径为绝对路径；重命名时 `path` 是目标）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchEvent {
    pub kind: WatchChangeType,
    pub path: PathBuf,
    pub old_path: Option<PathBuf>,
}

impl WatchEvent {
    pub fn new(kind: WatchChangeType, path: impl Into<PathBuf>) -> Self {
        Self {
            kind,
            path: path.into(),
            old_path: None,
        }
    }

    pub fn renamed(from: impl Into<PathBuf>, to: impl Into<PathBuf>, is_dir: bool) -> Self {
        Self {
            kind: if is_dir {
                WatchChangeType::RenameDir
            } else {
                WatchChangeType::Rename
            },
            path: to.into(),
            old_path: Some(from.into()),
        }
    }
}

/// Lexically normalize a path without consulting the filesystem.
pub use reconcile::normalize_path;

/// 去抖 + 合并的纯逻辑。不碰文件系统、不碰线程，时间全部由调用方喂进来。
pub struct EventPipeline {
    stability_delay: Duration,
    coalesce_window: Duration,
    /// 路径（大小写归一）→ (稳定截止时间, 最新事件)
    stability: HashMap<String, (Instant, WatchEvent)>,
    pending: Vec<WatchEvent>,
    coalesce_deadline: Option<Instant>,
}

impl EventPipeline {
    pub fn new(stability_delay: Duration, coalesce_window: Duration) -> Self {
        Self {
            stability_delay,
            coalesce_window,
            stability: HashMap::new(),
            pending: Vec::new(),
            coalesce_deadline: None,
        }
    }

    /// 收到一个已对账的语义事件。目录和重命名事件立即入队；文件写入走稳定等待。
    pub fn push(&mut self, now: Instant, event: WatchEvent) {
        // The reconciliation worker has already waited for a quiet raw batch. In this mode,
        // keep its semantic order intact (notably child deletes before a parent directory
        // rename); the public nonzero-stability pipeline retains its legacy debounce behavior.
        if self.stability_delay.is_zero() {
            self.enqueue(now, event);
            return;
        }
        if event.kind.is_rename() {
            for path in [event.old_path.as_deref(), Some(event.path.as_path())]
                .into_iter()
                .flatten()
            {
                self.stability.remove(&normalize_key(path));
            }
            self.enqueue(now, event);
            return;
        }
        if event.kind.is_dir_event() {
            self.enqueue(now, event);
            return;
        }
        let key = normalize_key(&event.path);
        self.stability
            .insert(key, (now + self.stability_delay, event));
    }

    fn enqueue(&mut self, now: Instant, event: WatchEvent) {
        self.pending.push(event);
        if self.coalesce_deadline.is_none() {
            self.coalesce_deadline = Some(now + self.coalesce_window);
        }
    }

    /// 下一次需要被唤醒的时刻；`None` 表示完全空闲。
    pub fn next_deadline(&self) -> Option<Instant> {
        self.stability
            .values()
            .map(|(at, _)| *at)
            .chain(self.coalesce_deadline)
            .min()
    }

    /// 推进到 `now`。返回 `Some(batch)` 表示合并窗口到期、应当推送这批事件。
    pub fn tick(&mut self, now: Instant) -> Option<Vec<WatchEvent>> {
        let matured: Vec<String> = self
            .stability
            .iter()
            .filter(|(_, (at, _))| *at <= now)
            .map(|(k, _)| k.clone())
            .collect();
        for key in matured {
            if let Some((_, event)) = self.stability.remove(&key) {
                self.enqueue(now, event);
            }
        }

        match self.coalesce_deadline {
            Some(at) if at <= now => {
                self.coalesce_deadline = None;
                if self.pending.is_empty() {
                    None
                } else {
                    Some(std::mem::take(&mut self.pending))
                }
            }
            _ => None,
        }
    }
}

/// 忽略规则供 workspace walker 和 watcher 协调器共用。
pub use reconcile::is_ignored;

type EventSink = Arc<dyn Fn(Vec<WatchEvent>) + Send + Sync>;

pub struct WatcherService {
    watched_path: PathBuf,
    sink: Mutex<Option<EventSink>>,
    running: Mutex<Option<Running>>,
}

struct Running {
    stop: Sender<()>,
    raw_sender: Sender<RawMessage>,
    /// 持有 watcher 句柄；drop 即停止底层监听。
    _watcher: notify::RecommendedWatcher,
    worker: std::thread::JoinHandle<()>,
}

#[derive(Default)]
struct PendingRawBatch {
    messages: Vec<PendingRawMessage>,
    file_modifies: HashMap<String, PendingRawMessage>,
    quiet_deadline: Option<Instant>,
    all_quiet_deadline: Option<Instant>,
    global_check_deadline: Option<Instant>,
    next_file_check: Option<Instant>,
    next_sequence: u64,
}

struct PendingRawMessage {
    message: RawMessage,
    received_at: Instant,
    file_path: Option<PathBuf>,
    sequence: u64,
}

impl PendingRawBatch {
    fn push(&mut self, message: RawMessage, received_at: Instant) {
        let file_path = message.stable_file_modify_path();
        let sequence = self.next_sequence;
        self.next_sequence = self.next_sequence.wrapping_add(1);
        let pending = PendingRawMessage {
            message,
            received_at,
            file_path,
            sequence,
        };

        self.all_quiet_deadline = Some(received_at + RAW_BATCH_QUIET);
        if let Some(path) = &pending.file_path {
            let key = normalize_key(path);
            self.file_modifies.insert(key, pending);
            let deadline = received_at + RAW_BATCH_QUIET;
            self.next_file_check = Some(
                self.next_file_check
                    .map_or(deadline, |current| current.min(deadline)),
            );
        } else {
            push_raw_batch(&mut self.messages, pending);
            self.quiet_deadline = Some(received_at + RAW_BATCH_QUIET);
            self.global_check_deadline = self.quiet_deadline;
        }
    }

    fn next_deadline(&self) -> Option<Instant> {
        match (self.global_check_deadline, self.next_file_check) {
            (Some(global), Some(file)) => Some(global.min(file)),
            (Some(global), None) => Some(global),
            (None, Some(file)) => Some(file),
            (None, None) => None,
        }
    }

    fn is_ready(&self, now: Instant) -> bool {
        self.next_deadline().is_some_and(|at| at <= now)
    }

    fn take_ready(&mut self, now: Instant) -> Vec<RawMessage> {
        let has_full_rescan = self
            .messages
            .iter()
            .any(|pending| pending.message.is_full_rescan_notice());
        let mut global_path_keys = HashSet::new();
        let mut global_ancestor_keys = HashSet::new();
        if !has_full_rescan {
            for pending in &self.messages {
                for path in pending.message.paths() {
                    let normalized = normalize_path(&path);
                    global_path_keys.insert(normalize_key(&normalized));
                    for ancestor in normalized.ancestors().skip(1) {
                        global_ancestor_keys.insert(normalize_key(ancestor));
                    }
                }
            }
        }

        let related_files = self
            .file_modifies
            .iter()
            .filter(|(_, pending)| {
                has_full_rescan
                    || pending.file_path.as_deref().is_some_and(|path| {
                        let normalized = normalize_path(path);
                        global_ancestor_keys.contains(&normalize_key(&normalized))
                            || normalized
                                .ancestors()
                                .any(|ancestor| global_path_keys.contains(&normalize_key(ancestor)))
                    })
            })
            .map(|(key, _)| key.clone())
            .collect::<HashSet<_>>();

        let mut global_deadline = self.quiet_deadline;
        if has_full_rescan {
            global_deadline = global_deadline
                .map(|deadline| deadline.max(self.all_quiet_deadline.unwrap_or(deadline)));
        } else if let Some(deadline) = &mut global_deadline {
            for key in &related_files {
                if let Some(pending) = self.file_modifies.get(key) {
                    *deadline = (*deadline).max(pending.received_at + RAW_BATCH_QUIET);
                }
            }
        }

        let flush_global = global_deadline.is_some_and(|deadline| deadline <= now);
        let mut ready = Vec::new();
        if flush_global {
            ready.extend(std::mem::take(&mut self.messages));
        }

        let mut pending_files = HashMap::new();
        for (key, pending) in std::mem::take(&mut self.file_modifies) {
            let deadline = if related_files.contains(&key) {
                global_deadline.unwrap_or(pending.received_at + RAW_BATCH_QUIET)
            } else {
                pending.received_at + RAW_BATCH_QUIET
            };
            if deadline <= now {
                ready.push(pending);
            } else {
                pending_files.insert(key, pending);
            }
        }
        self.file_modifies = pending_files;
        ready.sort_by_key(|pending| pending.sequence);

        let has_global = !self.messages.is_empty();
        if has_global {
            self.global_check_deadline = global_deadline;
        } else {
            self.quiet_deadline = None;
            self.global_check_deadline = None;
            self.all_quiet_deadline = None;
        }
        self.next_file_check = self
            .file_modifies
            .iter()
            .map(|(key, pending)| {
                if related_files.contains(key) {
                    global_deadline.unwrap_or(pending.received_at + RAW_BATCH_QUIET)
                } else {
                    pending.received_at + RAW_BATCH_QUIET
                }
            })
            .min();

        ready.into_iter().map(|pending| pending.message).collect()
    }

    #[cfg(test)]
    fn take(&mut self) -> Vec<RawMessage> {
        let now = self.next_deadline().unwrap_or_else(Instant::now);
        self.take_ready(now)
    }
}

fn next_worker_deadline(
    raw_batch: &PendingRawBatch,
    pipeline: &EventPipeline,
    initialized: bool,
    retry_initialization_at: Instant,
) -> Option<Instant> {
    raw_batch
        .next_deadline()
        .filter(|_| initialized)
        .into_iter()
        .chain(pipeline.next_deadline())
        .chain((!initialized).then_some(retry_initialization_at))
        .min()
}

impl WatcherService {
    pub fn new(root_path: impl AsRef<Path>) -> Self {
        Self {
            watched_path: root_path.as_ref().to_path_buf(),
            sink: Mutex::new(None),
            running: Mutex::new(None),
        }
    }

    pub fn watched_path(&self) -> &Path {
        &self.watched_path
    }

    /// 合并窗口到期后触发（在监听线程上调用，不是 UI 线程）。
    pub fn on_events(&self, sink: impl Fn(Vec<WatchEvent>) + Send + Sync + 'static) {
        *self.sink.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(sink));
    }

    /// 将应用内文件操作作为提示送入和 OS 事件相同的对账队列。
    /// 不会在调用线程上执行磁盘扫描或调用事件 sink。
    pub fn reconcile_events(&self, events: &[WatchEvent]) -> bool {
        let sender = self
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|running| running.raw_sender.clone());
        let Some(sender) = sender else {
            return false;
        };
        if events.is_empty() {
            return true;
        }
        sender.send(RawMessage::hints(events.to_vec())).is_ok()
    }

    pub fn start(&self) -> Result<()> {
        let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        if running.is_some() {
            return Ok(());
        }

        let (raw_tx, raw_rx) = mpsc::channel::<RawMessage>();
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let root = self.watched_path.clone();

        let callback_tx = raw_tx.clone();
        let callback_root = root.clone();
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                // Keep each native event intact: paths are ordered and rename trackers pair
                // events that some backends report as separate From/To halves.
                if let Some(raw) = RawMessage::notify(&callback_root, event) {
                    let _ = callback_tx.send(raw);
                }
            })?;
        // Register before the worker's inventory scan. Events received during that scan stay
        // queued and are reconciled against the completed baseline afterwards.
        watcher.watch(&root, RecursiveMode::Recursive)?;

        let sink = self.sink.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let worker = std::thread::Builder::new()
            .name("mochi-watcher".into())
            .spawn(move || worker_loop(root, raw_rx, stop_rx, sink))?;

        *running = Some(Running {
            stop: stop_tx,
            raw_sender: raw_tx,
            _watcher: watcher,
            worker,
        });
        Ok(())
    }

    pub fn stop(&self) {
        let running = self
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(Running {
            stop,
            raw_sender,
            _watcher,
            worker,
        }) = running
        {
            let _ = stop.send(());
            drop(raw_sender);
            drop(_watcher);
            // join 之前先释放互斥锁与全部发送端；回调自己可能也会停掉 watcher，
            // 而回调不能 join 自己所在的线程。
            if worker.thread().id() != std::thread::current().id() {
                let _ = worker.join();
            }
        }
    }

    pub fn restart(&self) -> Result<()> {
        self.stop();
        self.start()
    }

    pub fn is_running(&self) -> bool {
        self.running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }
}

impl Drop for WatcherService {
    fn drop(&mut self) {
        self.stop();
    }
}

fn worker_loop(
    root: PathBuf,
    raw_rx: mpsc::Receiver<RawMessage>,
    stop_rx: mpsc::Receiver<()>,
    sink: Option<EventSink>,
) {
    let mut reconciler = Reconciler::new(root);
    let mut initialized = reconciler.initialize().is_ok();
    let mut retry_initialization_at = Instant::now() + Duration::from_millis(250);
    let mut pipeline = EventPipeline::new(Duration::ZERO, COALESCE_WINDOW);
    let mut raw_batch = PendingRawBatch::default();

    loop {
        if stop_rx.try_recv().is_ok() {
            break;
        }
        if !initialized && Instant::now() >= retry_initialization_at {
            initialized = reconciler.initialize().is_ok();
            retry_initialization_at = Instant::now() + Duration::from_millis(250);
        }

        let now = Instant::now();
        let next =
            next_worker_deadline(&raw_batch, &pipeline, initialized, retry_initialization_at);
        let received = match next {
            Some(at) => match raw_rx.recv_timeout(
                at.saturating_duration_since(now)
                    .min(Duration::from_millis(250)),
            ) {
                Ok(raw) => Some(raw),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            },
            // 没有待防抖或待重初始化的任务时，阻塞等待新事件。
            // stop() 会释放 watcher 与 raw_sender，使 recv() 立即以 Disconnected 退出。
            None => match raw_rx.recv() {
                Ok(raw) => Some(raw),
                Err(_) => break,
            },
        };
        if let Some(raw) = received {
            let received_at = Instant::now();
            raw_batch.push(raw, received_at);
        }

        if !initialized && Instant::now() >= retry_initialization_at {
            initialized = reconciler.initialize().is_ok();
            retry_initialization_at = Instant::now() + Duration::from_millis(250);
        }

        let now = Instant::now();
        if initialized && raw_batch.is_ready(now) {
            let batch = raw_batch.take_ready(now);
            for event in reconciler.reconcile(batch) {
                pipeline.push(now, event);
            }
        }

        if let Some(batch) = pipeline.tick(Instant::now()) {
            if let Some(sink) = &sink {
                sink(batch);
            }
        }
    }
}

fn push_raw_batch(batch: &mut Vec<PendingRawMessage>, message: PendingRawMessage) {
    if message.message.is_full_rescan_notice()
        && batch
            .iter()
            .any(|existing| existing.message.is_full_rescan_notice())
    {
        return;
    }
    if let Some(key) = message.message.coalescing_key() {
        if let Some(index) = batch
            .iter()
            .position(|existing| existing.message.coalescing_key().as_deref() == Some(key.as_str()))
        {
            batch.remove(index);
        }
    }
    batch.push(message);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn fixture_root(label: &str) -> crate::test_support::TempWorkspace {
        crate::test_support::TempWorkspace::new(label)
    }

    fn pipeline() -> EventPipeline {
        EventPipeline::new(Duration::from_millis(500), Duration::from_millis(120))
    }

    fn raw_file_modify(root: &Path, path: &Path) -> RawMessage {
        use notify::event::ModifyKind;

        RawMessage::notify(
            root,
            Ok(
                notify::Event::new(notify::EventKind::Modify(ModifyKind::Any))
                    .add_path(path.to_path_buf()),
            ),
        )
        .expect("file modify is accepted")
    }

    fn raw_file_create(root: &Path, path: &Path) -> RawMessage {
        use notify::event::CreateKind;

        RawMessage::notify(
            root,
            Ok(
                notify::Event::new(notify::EventKind::Create(CreateKind::File))
                    .add_path(path.to_path_buf()),
            ),
        )
        .expect("file create is accepted")
    }

    #[test]
    fn dir_events_bypass_stability_wait() {
        let t0 = Instant::now();
        let mut p = pipeline();
        p.push(t0, WatchEvent::new(WatchChangeType::AddDir, "D:/ws/新建"));

        assert!(p.tick(t0).is_none(), "合并窗口还没到");
        let batch = p.tick(t0 + Duration::from_millis(120)).expect("应推送");
        assert_eq!(batch.len(), 1);
        assert_eq!(batch[0].kind, WatchChangeType::AddDir);
    }

    #[test]
    fn file_events_wait_for_write_stability() {
        let t0 = Instant::now();
        let mut p = pipeline();
        p.push(t0, WatchEvent::new(WatchChangeType::Change, "D:/ws/a.md"));

        assert!(p.tick(t0 + Duration::from_millis(400)).is_none());
        assert!(p.tick(t0 + Duration::from_millis(500)).is_none());
        let batch = p.tick(t0 + Duration::from_millis(620)).expect("应推送");
        assert_eq!(batch.len(), 1);
    }

    #[test]
    fn repeated_writes_reset_the_stability_timer() {
        let t0 = Instant::now();
        let mut p = pipeline();
        for i in 0..5 {
            p.push(
                t0 + Duration::from_millis(i * 200),
                WatchEvent::new(WatchChangeType::Change, "D:/ws/a.md"),
            );
            assert!(p.tick(t0 + Duration::from_millis(i * 200)).is_none());
        }
        assert!(p.tick(t0 + Duration::from_millis(1200)).is_none());
        assert!(p.tick(t0 + Duration::from_millis(1300)).is_none());
        let batch = p.tick(t0 + Duration::from_millis(1420)).expect("应推送");
        assert_eq!(batch.len(), 1, "连续写入应合并成一条: {batch:?}");
    }

    #[test]
    fn events_within_the_window_are_coalesced_into_one_batch() {
        let t0 = Instant::now();
        let mut p = pipeline();
        p.push(t0, WatchEvent::new(WatchChangeType::AddDir, "D:/ws/a"));
        p.push(
            t0 + Duration::from_millis(50),
            WatchEvent::new(WatchChangeType::AddDir, "D:/ws/b"),
        );

        let batch = p.tick(t0 + Duration::from_millis(120)).expect("应推送");
        assert_eq!(batch.len(), 2);
    }

    #[test]
    fn different_paths_keep_separate_stability_timers() {
        let t0 = Instant::now();
        let mut p = pipeline();
        p.push(t0, WatchEvent::new(WatchChangeType::Change, "D:/ws/a.md"));
        p.push(
            t0 + Duration::from_millis(300),
            WatchEvent::new(WatchChangeType::Change, "D:/ws/b.md"),
        );

        assert!(p.tick(t0 + Duration::from_millis(500)).is_none());
        let first = p.tick(t0 + Duration::from_millis(620)).expect("a 应先推送");
        assert!(first[0].path.ends_with("a.md"));

        assert!(p.tick(t0 + Duration::from_millis(800)).is_none());
        let second = p.tick(t0 + Duration::from_millis(950)).expect("b 应后推送");
        assert!(second[0].path.ends_with("b.md"));
    }

    #[test]
    fn empty_window_produces_no_batch() {
        let t0 = Instant::now();
        let mut p = pipeline();
        assert!(p.tick(t0 + Duration::from_secs(10)).is_none());
    }

    #[test]
    fn next_deadline_is_none_when_idle() {
        let p = pipeline();
        assert!(p.next_deadline().is_none());
    }

    #[test]
    fn next_deadline_tracks_the_earliest_pending_work() {
        let t0 = Instant::now();
        let mut p = pipeline();
        p.push(t0, WatchEvent::new(WatchChangeType::Change, "D:/ws/a.md"));
        let d = p.next_deadline().expect("应有截止时间");
        assert!(d >= t0 + Duration::from_millis(499) && d <= t0 + Duration::from_millis(501));
    }

    #[test]
    fn zero_stability_preserves_coordinator_order_for_directory_moves() {
        let t0 = Instant::now();
        let mut p = EventPipeline::new(Duration::ZERO, Duration::from_millis(120));
        p.push(t0, WatchEvent::new(WatchChangeType::Unlink, "D:/ws/A/x.md"));
        p.push(t0, WatchEvent::renamed("D:/ws/A", "D:/ws/B", true));

        let batch = p
            .tick(t0 + Duration::from_millis(120))
            .expect("should flush");
        assert_eq!(batch[0].kind, WatchChangeType::Unlink);
        assert_eq!(batch[1].kind, WatchChangeType::RenameDir);
    }

    #[test]
    fn raw_rename_halves_stay_buffered_until_the_full_stability_quiet_period() {
        use notify::event::{ModifyKind, RenameMode};

        let t0 = Instant::now();
        let root = PathBuf::from("D:/ws");
        let old = root.join("old.md");
        let new = root.join("new.md");
        let mut batch = PendingRawBatch::default();
        batch.push(
            RawMessage::notify(
                &root,
                Ok(
                    notify::Event::new(notify::EventKind::Modify(ModifyKind::Name(
                        RenameMode::From,
                    )))
                    .add_path(old)
                    .set_tracker(7),
                ),
            )
            .unwrap(),
            t0,
        );
        batch.push(
            RawMessage::notify(
                &root,
                Ok(
                    notify::Event::new(notify::EventKind::Modify(ModifyKind::Name(RenameMode::To)))
                        .add_path(new)
                        .set_tracker(7),
                ),
            )
            .unwrap(),
            t0 + Duration::from_millis(100),
        );

        assert!(!batch.is_ready(t0 + Duration::from_millis(160)));
        assert!(!batch.is_ready(t0 + Duration::from_millis(599)));
        assert!(batch.is_ready(t0 + Duration::from_millis(600)));
        assert_eq!(batch.take().len(), 2);
    }

    #[test]
    fn stable_file_modifies_flush_while_another_file_keeps_changing() {
        let root = fixture_root("independent-file-stability");
        let stable = root.join("stable.md");
        let active = root.join("active.md");
        let other = root.join("other.md");
        std::fs::write(&stable, "stable").unwrap();
        std::fs::write(&active, "active").unwrap();
        std::fs::write(&other, "other").unwrap();

        let t0 = Instant::now();
        let mut batch = PendingRawBatch::default();
        batch.push(raw_file_create(&root, &other), t0);
        batch.push(raw_file_modify(&root, &stable), t0);
        batch.push(raw_file_modify(&root, &active), t0);
        for i in 1..=10 {
            batch.push(
                raw_file_modify(&root, &active),
                t0 + Duration::from_millis(i * 100),
            );
        }

        assert_eq!(batch.next_deadline(), Some(t0 + Duration::from_millis(500)));
        let ready = batch.take_ready(t0 + Duration::from_millis(500));
        let keys = ready
            .iter()
            .filter_map(RawMessage::coalescing_key)
            .collect::<Vec<_>>();
        assert_eq!(ready.len(), 2);
        assert!(keys.iter().any(|key| key.ends_with("stable.md")));
        assert!(keys.iter().any(|key| key.ends_with("other.md")));
        assert!(!keys.iter().any(|key| key.ends_with("active.md")));

        assert_eq!(
            batch.next_deadline(),
            Some(t0 + Duration::from_millis(1500))
        );
        let ready = batch.take_ready(t0 + Duration::from_millis(1500));
        assert_eq!(ready.len(), 1);
        assert!(ready[0]
            .coalescing_key()
            .is_some_and(|key| key.ends_with("active.md")));
    }

    #[test]
    fn file_modify_stays_with_its_directory_rename_batch() {
        use notify::event::{ModifyKind, RenameMode};

        let root = fixture_root("rename-file-stability");
        let old_dir = root.join("old");
        let new_dir = root.join("new");
        let old_file = old_dir.join("note.md");
        let new_file = new_dir.join("note.md");
        std::fs::create_dir_all(&old_dir).unwrap();
        std::fs::write(&old_file, "content").unwrap();
        std::fs::rename(&old_dir, &new_dir).unwrap();

        let from = RawMessage::notify(
            &root,
            Ok(
                notify::Event::new(notify::EventKind::Modify(ModifyKind::Name(
                    RenameMode::From,
                )))
                .add_path(old_dir.clone())
                .set_tracker(7),
            ),
        )
        .unwrap();
        let to = RawMessage::notify(
            &root,
            Ok(
                notify::Event::new(notify::EventKind::Modify(ModifyKind::Name(RenameMode::To)))
                    .add_path(new_dir.clone())
                    .set_tracker(7),
            ),
        )
        .unwrap();

        let t0 = Instant::now();
        let mut batch = PendingRawBatch::default();
        batch.push(from, t0);
        batch.push(to, t0 + Duration::from_millis(100));
        batch.push(
            raw_file_modify(&root, &new_file),
            t0 + Duration::from_millis(200),
        );

        assert!(batch.take_ready(t0 + Duration::from_millis(600)).is_empty());
        let ready = batch.take_ready(t0 + Duration::from_millis(700));
        assert_eq!(ready.len(), 3);
        assert_eq!(ready[0].paths(), vec![old_dir]);
        assert_eq!(ready[1].paths(), vec![new_dir]);
        assert_eq!(ready[2].paths(), vec![new_file]);
    }

    #[test]
    fn initialization_retry_suppresses_expired_raw_batch_deadline() {
        let root = fixture_root("initialization-retry-deadline");
        let file = root.join("note.md");
        std::fs::write(&file, "content").unwrap();
        let t0 = Instant::now();
        let mut raw_batch = PendingRawBatch::default();
        raw_batch.push(raw_file_modify(&root, &file), t0);
        let pipeline = EventPipeline::new(Duration::ZERO, COALESCE_WINDOW);
        let retry_at = t0 + Duration::from_secs(1);

        assert_eq!(
            next_worker_deadline(&raw_batch, &pipeline, false, retry_at,),
            Some(retry_at)
        );
    }

    #[test]
    fn dot_dirs_and_build_dirs_are_ignored_except_subdocument_dirs() {
        let root = Path::new("D:/ws");
        assert!(is_ignored(root, Path::new("D:/ws/.mochi/index.db")));
        assert!(is_ignored(root, Path::new("D:/ws/.git/HEAD")));
        assert!(is_ignored(root, Path::new("D:/ws/node_modules/x/y.js")));
        assert!(is_ignored(root, Path::new("D:/ws/dist/out.js")));
        assert!(is_ignored(root, Path::new("D:/ws/.scratch.tmp")));
        assert!(is_ignored(root, Path::new("D:/ws/知识库/.hidden.md")));
        assert!(!is_ignored(
            root,
            Path::new("D:/ws/知识库/.note.sub/child.md")
        ));
        assert!(!is_ignored(root, Path::new("D:/ws/知识库/正常.md")));
        assert!(!is_ignored(root, Path::new("D:/ws/a.md")));
    }

    #[test]
    #[cfg(windows)]
    fn stability_key_is_case_insensitive() {
        let t0 = Instant::now();
        let mut p = pipeline();
        p.push(t0, WatchEvent::new(WatchChangeType::Change, "D:/ws/A.md"));
        p.push(t0, WatchEvent::new(WatchChangeType::Change, "D:/WS/a.md"));

        assert!(p.tick(t0 + Duration::from_millis(500)).is_none());
        let batch = p
            .tick(t0 + Duration::from_millis(620))
            .expect("should flush");
        assert_eq!(batch.len(), 1, "case variants should coalesce: {batch:?}");
    }

    #[test]
    fn rename_events_bypass_stability_and_cancel_stale_paths() {
        let t0 = Instant::now();
        let mut p = pipeline();
        p.push(t0, WatchEvent::new(WatchChangeType::Change, "D:/ws/old.md"));
        p.push(
            t0 + Duration::from_millis(50),
            WatchEvent::renamed("D:/ws/old.md", "D:/ws/new.md", false),
        );
        let batch = p
            .tick(t0 + Duration::from_millis(170))
            .expect("rename should be immediate after the coalesce window");
        assert_eq!(batch.len(), 1);
        assert_eq!(batch[0].kind, WatchChangeType::Rename);
        assert_eq!(
            batch[0].old_path.as_deref(),
            Some(Path::new("D:/ws/old.md"))
        );
        assert_eq!(batch[0].path, PathBuf::from("D:/ws/new.md"));
    }

    #[test]
    fn start_and_stop_are_idempotent() {
        let dir = fixture_root("start-stop");

        let svc = WatcherService::new(&dir);
        svc.start().unwrap();
        svc.start().unwrap();
        assert!(svc.is_running());
        svc.stop();
        svc.stop();
        assert!(!svc.is_running());
    }

    #[test]
    fn reconcile_events_requires_a_running_watcher_and_queues_hints() {
        let root = fixture_root("hints");
        let svc = WatcherService::new(&root);
        assert!(!svc.reconcile_events(&[WatchEvent::new(
            WatchChangeType::Change,
            root.join("note.md")
        )]));
        assert!(!svc.reconcile_events(&[]));
        svc.start().unwrap();
        assert!(svc.reconcile_events(&[]));
        assert!(svc.reconcile_events(&[WatchEvent::new(
            WatchChangeType::Change,
            root.join("note.md")
        )]));
        svc.stop();
    }

    #[test]
    fn stop_waits_for_an_inflight_callback_to_release_resources() {
        let root = fixture_root("join");
        let svc = Arc::new(WatcherService::new(&root));
        let (started_tx, started) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let wait = Mutex::new(wait);
        let finished = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mark = finished.clone();
        svc.on_events(move |_| {
            started_tx.send(()).unwrap();
            wait.lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
            mark.store(true, std::sync::atomic::Ordering::SeqCst);
        });
        svc.start().unwrap();
        std::fs::write(root.join("note.md"), "trigger").unwrap();
        started.recv_timeout(Duration::from_secs(5)).unwrap();
        let worker_svc = svc.clone();
        let (done_tx, done) = mpsc::channel();
        let stopper = std::thread::spawn(move || {
            worker_svc.stop();
            done_tx.send(()).unwrap();
        });
        let deadline = Instant::now() + Duration::from_secs(3);
        while svc.is_running() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(done.recv_timeout(Duration::from_millis(30)).is_err());
        release.send(()).unwrap();
        stopper.join().unwrap();
        assert!(finished.load(std::sync::atomic::Ordering::SeqCst));
        drop(svc);
    }
}
