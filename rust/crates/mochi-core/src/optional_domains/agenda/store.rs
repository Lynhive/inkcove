//! 落盘：`<工作区>/agenda/agenda.json`（整份数据，原子替换）+ `agenda/log.jsonl`（操作日志）。
//!
//! 所有「读 → 改 → 写」都在进程级可重入锁里完成，UI、定时器、AI 工具、桌面卡片
//! 同时写也不会互相覆盖。

use std::cell::Cell;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use super::change::ChangeSet;
use super::compatibility::{self, AgendaSnapshot};
use super::legacy;
use super::model::{AgendaData, DATA_VERSION};
use super::occurrences;
use super::ops::{Clock, Editor};

pub const DIR_NAME: &str = "agenda";
const DATA_FILE: &str = "agenda.json";
const LOG_FILE: &str = "log.jsonl";

static WRITE_LOCK: Mutex<()> = Mutex::new(());

thread_local! {
    static LOCK_HELD: Cell<bool> = const { Cell::new(false) };
}

/// 串行化本进程内所有日程待办写入。按线程可重入。
pub fn with_write_lock<R>(f: impl FnOnce() -> R) -> R {
    if LOCK_HELD.with(Cell::get) {
        return f();
    }
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    struct Release;
    impl Drop for Release {
        fn drop(&mut self) {
            LOCK_HELD.with(|held| held.set(false));
        }
    }
    LOCK_HELD.with(|held| held.set(true));
    let _release = Release;
    f()
}

/// 谁发起的修改，写进日志。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    User,
    Ai,
    Card,
    System,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Self::User => mochi_i18n::text("core.agenda.source.user"),
            Self::Ai => mochi_i18n::text("core.agenda.source.ai"),
            Self::Card => mochi_i18n::text("core.agenda.source.card"),
            Self::System => mochi_i18n::text("core.agenda.source.system"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogEntry {
    pub at: String,
    pub source: Source,
    pub lines: Vec<String>,
}

/// 文件指纹，用来判断磁盘上的数据是否被别处改过。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stamp {
    pub modified: Option<SystemTime>,
    pub len: u64,
}

#[derive(Debug, Clone)]
pub struct AgendaStore {
    workspace: PathBuf,
}

impl AgendaStore {
    pub fn new(workspace: impl AsRef<Path>) -> Self {
        Self {
            workspace: workspace.as_ref().to_path_buf(),
        }
    }

    pub fn workspace(&self) -> &Path {
        &self.workspace
    }

    pub fn dir(&self) -> PathBuf {
        self.workspace.join(DIR_NAME)
    }

    pub fn data_path(&self) -> PathBuf {
        self.dir().join(DATA_FILE)
    }

    fn log_path(&self) -> PathBuf {
        self.dir().join(LOG_FILE)
    }

    pub fn stamp(&self) -> Stamp {
        std::fs::metadata(self.data_path())
            .map(|m| Stamp {
                modified: m.modified().ok(),
                len: m.len(),
            })
            .unwrap_or_default()
    }

    /// 读取数据。第一次使用时若存在旧版日程文件则迁移过来。
    pub fn load(&self) -> Result<AgendaData> {
        with_write_lock(|| {
            let snapshot = self.load_snapshot_locked()?;
            snapshot.compatibility.require_supported()?;
            Ok(snapshot.data)
        })
    }

    /// 为界面读取兼容快照。遇到新版字段或枚举时只展示可理解的记录，
    /// 保留其余原始记录并进入只读模式，绝不执行迁移、实例化或回写。
    /// 正常消费者必须使用 `load()`，不能将只读投影交给自动处理流程。
    pub fn load_for_display(&self) -> Result<AgendaSnapshot> {
        with_write_lock(|| self.load_snapshot_locked())
    }

    fn read_existing(&self) -> Result<Option<Vec<u8>>> {
        let path = self.data_path();
        match std::fs::read(&path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => {
                Err(error).with_context(|| format!("读取日程待办失败: {}", path.display()))
            }
        }
    }

    fn load_snapshot_locked(&self) -> Result<AgendaSnapshot> {
        let path = self.data_path();
        if let Some(bytes) = self.read_existing()? {
            let mut snapshot = compatibility::decode(&bytes)
                .with_context(|| format!("读取日程待办数据失败: {}", path.display()))?;
            if snapshot.compatibility.is_read_only() {
                return Ok(snapshot);
            }
            let before = snapshot.data.clone();
            let clock = Clock::system();
            occurrences::reconcile(&mut snapshot.data, clock.today(), &clock.utc)?;
            if snapshot.data != before {
                self.save(&snapshot.data)?;
            }
            return Ok(snapshot);
        }
        let legacy_dir = self.workspace.join(crate::paths::SCHEDULE_DIR_NAME);
        if legacy::has_legacy(&legacy_dir) {
            let mut data = legacy::migrate(&legacy_dir);
            let clock = Clock::system();
            occurrences::reconcile(&mut data, clock.today(), &clock.utc)?;
            self.save(&data)?;
            self.append_log(Source::System, vec!["从旧版日程迁移数据".into()]);
            return Ok(data.into());
        }
        Ok(AgendaData::default().into())
    }

    pub fn save(&self, data: &AgendaData) -> Result<()> {
        with_write_lock(|| self.save_locked(data))
    }

    fn save_locked(&self, data: &AgendaData) -> Result<()> {
        if data.compatibility_read_only {
            bail!("日程兼容预览仅供查看，不能保存或覆盖原始数据");
        }
        if data.version != DATA_VERSION {
            bail!(
                "日程待办数据版本 {} 无法由此版本安全写入（支持版本 {}）",
                data.version,
                DATA_VERSION
            );
        }
        let bytes = format!("{}\n", serde_json::to_string_pretty(data)?).into_bytes();
        let path = self.data_path();
        // Always reread disk, even for direct saves: a preview can be stale, and
        // another app may have replaced the file with a future schema meanwhile.
        if let Some(existing) = self.read_existing()? {
            let snapshot = compatibility::decode(&existing)
                .with_context(|| format!("拒绝覆盖日程待办数据: {}", path.display()))?;
            snapshot.compatibility.require_supported()?;
            if existing == bytes {
                return Ok(());
            }
            if snapshot.data.version < data.version {
                self.backup_before_migration(snapshot.data.version, &existing)?;
            }
        }
        atomic_write(&path, &bytes)
    }

    /// Keep the exact pre-migration bytes once. A conflicting or unwritable
    /// backup aborts the migration; an earlier backup is never overwritten.
    fn backup_before_migration(&self, version: u32, original: &[u8]) -> Result<()> {
        let backup = self.dir().join(format!("agenda.v{version}.backup.json"));
        let verify = || -> Result<()> {
            let previous = std::fs::read(&backup)
                .with_context(|| format!("读取迁移备份失败: {}", backup.display()))?;
            if previous != original {
                bail!("迁移备份已存在且内容不同，已停止写入: {}", backup.display());
            }
            Ok(())
        };
        if backup.try_exists()? {
            return verify();
        }
        match crate::fs_atomic::write_new_atomic(&backup, original) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => verify(),
            Err(error) => {
                Err(error).with_context(|| format!("迁移前发布备份失败: {}", backup.display()))
            }
        }
    }

    /// 在锁内读取最新数据、执行修改、写回，返回修改结果和变更集。
    /// 闭包出错时什么都不写。
    pub fn mutate<R>(
        &self,
        source: Source,
        f: impl FnOnce(&mut Editor<'_>) -> Result<R>,
    ) -> Result<(R, ChangeSet)> {
        with_write_lock(|| {
            let before = self.load()?;
            let mut after = before.clone();
            let result = {
                let mut editor = Editor::new(&mut after, Clock::system());
                f(&mut editor)?
            };
            let change = ChangeSet::diff(&before, &after);
            if !change.is_empty() {
                self.save(&after)?;
                self.append_log(source, change.describe(&before, &after));
            }
            Ok((result, change))
        })
    }

    /// 应用一组变更（撤销、重做、批准的 AI 提案）。`strict` 时核对冲突。
    pub fn apply(&self, source: Source, change: &ChangeSet, strict: bool) -> Result<AgendaData> {
        with_write_lock(|| {
            let before = self.load()?;
            let mut after = before.clone();
            change.apply(&mut after, strict)?;
            self.save(&after)?;
            self.append_log(source, change.describe(&before, &after));
            Ok(after)
        })
    }

    fn append_log(&self, source: Source, lines: Vec<String>) {
        let lines: Vec<String> = lines.into_iter().filter(|l| !l.is_empty()).collect();
        if lines.is_empty() {
            return;
        }
        let entry = LogEntry {
            at: crate::jstime::now(),
            source,
            lines,
        };
        let Ok(json) = serde_json::to_string(&entry) else {
            return;
        };
        let path = self.log_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        // 日志超过 2 MB 时只保留后半部分。
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > 2 * 1024 * 1024) {
            if let Ok(text) = std::fs::read_to_string(&path) {
                let lines: Vec<&str> = text.lines().collect();
                let keep = lines[lines.len() / 2..].join("\n");
                let _ = atomic_write(&path, format!("{keep}\n").as_bytes());
            }
        }
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
        {
            let _ = writeln!(file, "{json}");
        }
    }

    /// 最近的操作日志，新的在前。
    pub fn history(&self, limit: usize) -> Vec<LogEntry> {
        let Ok(text) = std::fs::read_to_string(self.log_path()) else {
            return Vec::new();
        };
        text.lines()
            .rev()
            .filter_map(|line| serde_json::from_str::<LogEntry>(line).ok())
            .take(limit)
            .collect()
    }
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    crate::fs_atomic::write_atomic(path, bytes)
        .with_context(|| format!("替换文件失败: {}", path.display()))
}
