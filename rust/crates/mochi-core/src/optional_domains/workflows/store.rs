//! 使用 SQLite 持久化工作流、运行记录和文件夹数据。
use super::*;
use notify::{RecursiveMode, Watcher};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Condvar, Mutex, MutexGuard, OnceLock, Weak,
};
use std::time::Duration;
mod folders;
pub use folders::WorkflowFolder;
mod batch;
pub use batch::WorkflowOperation;

pub(super) type UiNotifier = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone)]
pub struct Store {
    connection: Arc<Mutex<Connection>>,
    work_signal: Arc<WorkSignal>,
    workspace_root: PathBuf,
    trust_file: PathBuf,
}

#[derive(Default)]
struct WorkSignal {
    generation: Mutex<u64>,
    changed: Condvar,
    ui_notifier: Mutex<Option<(u64, UiNotifier)>>,
}

impl WorkSignal {
    fn generation(&self) -> u64 {
        *self
            .generation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn notify(&self) {
        let mut generation = self
            .generation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *generation = generation.wrapping_add(1);
        self.changed.notify_all();
    }

    fn wait(&self, observed: u64, timeout: Option<Duration>) {
        let generation = self
            .generation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *generation != observed {
            return;
        }
        if let Some(timeout) = timeout {
            let _ = self
                .changed
                .wait_timeout_while(generation, timeout, |current| *current == observed);
        } else {
            drop(
                self.changed
                    .wait_while(generation, |current| *current == observed),
            );
        }
    }

    fn set_ui_notifier(&self, id: u64, notify: UiNotifier) {
        if let Ok(mut current) = self.ui_notifier.lock() {
            *current = Some((id, notify));
        }
    }

    fn clear_ui_notifier(&self, id: u64) {
        if let Ok(mut current) = self.ui_notifier.lock() {
            if current
                .as_ref()
                .is_some_and(|(current_id, _)| *current_id == id)
            {
                *current = None;
            }
        }
    }

    fn notify_ui(&self) {
        let notify = self
            .ui_notifier
            .lock()
            .ok()
            .and_then(|current| current.as_ref().map(|(_, notify)| notify.clone()));
        if let Some(notify) = notify {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| notify()));
        }
    }
}

fn work_signal(path: &Path) -> Arc<WorkSignal> {
    static SIGNALS: OnceLock<Mutex<HashMap<PathBuf, Weak<WorkSignal>>>> = OnceLock::new();

    let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let mut signals = SIGNALS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(signal) = signals.get(&path).and_then(Weak::upgrade) {
        return signal;
    }

    signals.retain(|_, signal| signal.strong_count() > 0);
    let signal = Arc::new(WorkSignal::default());
    signals.insert(path, Arc::downgrade(&signal));
    signal
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunSummary {
    pub id: String,
    pub workflow_id: String,
    pub status: String,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    pub source: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorkflowSummary {
    pub id: String,
    pub name: String,
    pub description: String,
    pub node_count: usize,
    pub revision: i64,
    pub approved: bool,
    pub enabled: bool,
    pub updated_at: i64,
    #[serde(default)]
    pub folder_id: Option<String>,
}
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
impl Store {
    pub fn open(root: &Path) -> Result<Self> {
        Self::open_with_trust_file(root, trust::default_trust_file())
    }
    pub fn open_with_trust_file(root: &Path, trust_file: PathBuf) -> Result<Self> {
        let dir = root.join(".mochi/workflows");
        std::fs::create_dir_all(&dir).map_err(err)?;
        let path = dir.join("workflows.sqlite3");
        let db = Connection::open(&path).map_err(err)?;
        db.busy_timeout(Duration::from_secs(3)).map_err(err)?;
        db.execute_batch("PRAGMA journal_mode=WAL;
            CREATE TABLE IF NOT EXISTS workflows(id TEXT PRIMARY KEY, definition TEXT NOT NULL, revision INTEGER NOT NULL,
                approved_hash TEXT, enabled INTEGER NOT NULL DEFAULT 0, updated_at INTEGER NOT NULL);
            CREATE INDEX IF NOT EXISTS enabled_workflow_schedule ON workflows(updated_at DESC) WHERE enabled=1;
            CREATE TABLE IF NOT EXISTS runs(id TEXT PRIMARY KEY, workflow_id TEXT NOT NULL, status TEXT NOT NULL,
                source TEXT NOT NULL, started_at INTEGER NOT NULL, finished_at INTEGER, heartbeat INTEGER NOT NULL,
                cancel INTEGER NOT NULL DEFAULT 0, payload TEXT NOT NULL);
            CREATE UNIQUE INDEX IF NOT EXISTS one_active_flow ON runs(workflow_id) WHERE status IN ('queued','running');
            CREATE INDEX IF NOT EXISTS queued_run_order ON runs(started_at) WHERE status='queued';
            CREATE INDEX IF NOT EXISTS stale_running_heartbeat ON runs(heartbeat) WHERE status='running';
            CREATE INDEX IF NOT EXISTS run_history ON runs(workflow_id,started_at DESC);
            CREATE TABLE IF NOT EXISTS slots(workflow_id TEXT PRIMARY KEY, slot TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS notices(id TEXT PRIMARY KEY, title TEXT NOT NULL, message TEXT NOT NULL, consumed INTEGER NOT NULL DEFAULT 0);
            CREATE INDEX IF NOT EXISTS pending_notice_order ON notices(id) WHERE consumed=0;
            CREATE TABLE IF NOT EXISTS editor_draft(id INTEGER PRIMARY KEY CHECK(id=1),payload TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS dirty_editors(owner INTEGER PRIMARY KEY,heartbeat INTEGER NOT NULL,paths TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS workflow_folders(id TEXT PRIMARY KEY, name TEXT NOT NULL UNIQUE);
            CREATE TABLE IF NOT EXISTS workflow_locations(workflow_id TEXT PRIMARY KEY, folder_id TEXT NOT NULL);")
        .map_err(err)?;
        Ok(Self {
            connection: Arc::new(Mutex::new(db)),
            work_signal: work_signal(&path),
            workspace_root: trust::canonical_workspace(root),
            trust_file,
        })
    }
    fn is_approved(&self, definition: &Workflow, approved_hash: Option<&str>) -> bool {
        let current_hash = fingerprint(definition);
        if trust::has_script_nodes(definition) {
            approved_hash == Some(current_hash.as_str())
                && trust::is_trusted(
                    &self.trust_file,
                    &self.workspace_root,
                    &definition.id,
                    &current_hash,
                )
        } else {
            match approved_hash {
                Some(hash) => hash == current_hash,
                None => true,
            }
        }
    }
    pub fn is_definition_trusted(&self, workflow_id: &str, definition: &Workflow) -> bool {
        if !trust::has_script_nodes(definition) {
            return true;
        }
        let current_hash = fingerprint(definition);
        trust::is_trusted(
            &self.trust_file,
            &self.workspace_root,
            workflow_id,
            &current_hash,
        )
    }
    fn db(&self) -> Result<MutexGuard<'_, Connection>> {
        self.connection.lock().map_err(err)
    }
    pub(super) fn work_generation(&self) -> u64 {
        self.work_signal.generation()
    }
    pub(super) fn wait_for_work(&self, observed: u64, timeout: Option<Duration>) {
        self.work_signal.wait(observed, timeout);
    }
    pub(super) fn wake_worker(&self) {
        self.work_signal.notify();
    }
    /// Native directory events include WAL commits from other processes. Ignore reads
    /// and shared-memory locking so observing an idle database cannot wake itself.
    pub(super) fn watch_changes(&self) -> Result<(notify::RecommendedWatcher, Arc<AtomicBool>)> {
        let directory = self.workspace_root.join(".mochi/workflows");
        let trust_file = self.trust_file.clone();
        let signal = Arc::downgrade(&self.work_signal);
        let failed = Arc::new(AtomicBool::new(false));
        let callback_failed = failed.clone();
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                let changed = match event {
                    Ok(event) => {
                        !event.kind.is_access()
                            && (event.need_rescan()
                                || event.paths.iter().any(|path| {
                                    path == &trust_file
                                        || path.file_name().is_some_and(|name| {
                                            name == "workflows.sqlite3"
                                                || name == "workflows.sqlite3-wal"
                                        })
                                }))
                    }
                    Err(_) => {
                        callback_failed.store(true, Ordering::Release);
                        true
                    }
                };
                if changed {
                    if let Some(signal) = signal.upgrade() {
                        signal.notify();
                    }
                }
            })
            .map_err(err)?;
        watcher
            .watch(&directory, RecursiveMode::NonRecursive)
            .map_err(err)?;
        if let Some(parent) = self
            .trust_file
            .parent()
            .filter(|parent| parent.is_dir() && *parent != directory)
        {
            watcher
                .watch(parent, RecursiveMode::NonRecursive)
                .map_err(err)?;
        }
        Ok((watcher, failed))
    }
    pub(super) fn set_ui_notifier(&self, id: u64, notify: UiNotifier) {
        self.work_signal.set_ui_notifier(id, notify);
    }
    pub(super) fn clear_ui_notifier(&self, id: u64) {
        self.work_signal.clear_ui_notifier(id);
    }
    pub(super) fn data_version(&self) -> Result<i64> {
        self.db()?
            .query_row("PRAGMA data_version", [], |row| row.get(0))
            .map_err(err)
    }
    pub(super) fn has_unconsumed_notices(&self) -> Result<bool> {
        self.db()?
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM notices WHERE consumed=0)",
                [],
                |row| row.get(0),
            )
            .map_err(err)
    }
    pub fn list(&self) -> Result<Vec<SavedWorkflow>> {
        let db = self.db()?;
        let mut stmt=db.prepare("SELECT definition,revision,approved_hash,enabled,updated_at FROM workflows ORDER BY updated_at DESC").map_err(err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, bool>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            })
            .map_err(err)?;
        rows.map(|r| {
            let (text, revision, hash, enabled, updated_at) = r.map_err(err)?;
            let definition: Workflow = serde_json::from_str(&text).map_err(err)?;
            let approved = self.is_approved(&definition, hash.as_deref());
            Ok(SavedWorkflow {
                definition,
                revision,
                approved,
                enabled: enabled && approved,
                updated_at,
            })
        })
        .collect()
    }
    pub fn get(&self, id: &str) -> Result<SavedWorkflow> {
        let db = self.db()?;
        self.get_in(&db, id)
    }
    fn get_in(&self, db: &Connection, id: &str) -> Result<SavedWorkflow> {
        let (text, revision, hash, enabled, updated_at): (String, i64, Option<String>, bool, i64) =
            db.query_row(
                "SELECT definition,revision,approved_hash,enabled,updated_at FROM workflows WHERE id=?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .map_err(err)?;
        let definition: Workflow = serde_json::from_str(&text).map_err(err)?;
        let approved = self.is_approved(&definition, hash.as_deref());
        Ok(SavedWorkflow {
            definition,
            revision,
            approved,
            enabled: enabled && approved,
            updated_at,
        })
    }
    pub fn summaries(&self) -> Result<Vec<WorkflowSummary>> {
        let db = self.db()?;
        let mut stmt = db
            .prepare("SELECT id,definition,revision,approved_hash,enabled,updated_at,(SELECT folder_id FROM workflow_locations WHERE workflow_id=workflows.id) FROM workflows ORDER BY updated_at DESC")
            .map_err(err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, bool>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, Option<String>>(6)?,
                ))
            })
            .map_err(err)?;
        rows.map(|r| {
            let (id, text, revision, hash, enabled, updated_at, folder_id) = r.map_err(err)?;
            let definition: Workflow = serde_json::from_str(&text).map_err(err)?;
            let approved = self.is_approved(&definition, hash.as_deref());
            Ok(WorkflowSummary {
                id,
                name: definition.name,
                description: definition.description,
                node_count: definition.nodes.len(),
                revision,
                approved,
                enabled: enabled && approved,
                updated_at,
                folder_id,
            })
        })
        .collect()
    }
    pub(super) fn enabled_definitions(&self) -> Result<Vec<Workflow>> {
        let db = self.db()?;
        let mut stmt = db
            .prepare("SELECT definition,approved_hash FROM workflows WHERE enabled=1 ORDER BY updated_at DESC")
            .map_err(err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
            })
            .map_err(err)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(err)?;
        let mut out = Vec::new();
        for (text, hash) in rows {
            let definition: Workflow = serde_json::from_str(&text).map_err(err)?;
            if self.is_approved(&definition, hash.as_deref()) {
                out.push(definition);
            }
        }
        Ok(out)
    }

    pub fn save(&self, flow: &Workflow, expected: Option<i64>) -> Result<SavedWorkflow> {
        self.save_with_trust(flow, expected, true)
    }
    fn save_with_trust(
        &self,
        flow: &Workflow,
        expected: Option<i64>,
        trust_scripts: bool,
    ) -> Result<SavedWorkflow> {
        let mut db = self.db()?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        let hash = self.save_in(&tx, flow, expected, trust_scripts)?;
        tx.commit().map_err(err)?;
        drop(db);
        if trust_scripts && trust::has_script_nodes(flow) {
            trust::trust(&self.trust_file, &self.workspace_root, &flow.id, &hash)?;
        }
        self.work_signal.notify();
        self.get(&flow.id)
    }
    fn save_in(
        &self,
        tx: &Connection,
        flow: &Workflow,
        expected: Option<i64>,
        trust_scripts: bool,
    ) -> Result<String> {
        validate(flow)?;
        let old: Option<(i64, String)> = tx
            .query_row(
                "SELECT revision,definition FROM workflows WHERE id=?",
                [&flow.id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(err)?;
        if old.as_ref().map(|o| o.0) != expected {
            return Err("工作流已被其他编辑者修改，请重新加载后保存".into());
        }
        if old.is_none()
            && tx
                .query_row("SELECT count(*) FROM workflows", [], |r| r.get::<_, i64>(0))
                .map_err(err)?
                >= 200
        {
            return Err("工作流数量已达 200".into());
        }
        let rev = expected.unwrap_or(0) + 1;
        let hash = fingerprint(flow);
        let stored_hash: Option<&str> = if trust_scripts || !trust::has_script_nodes(flow) {
            Some(hash.as_str())
        } else {
            None
        };
        let trigger_changed = old
            .as_ref()
            .and_then(|o| serde_json::from_str::<Workflow>(&o.1).ok())
            .is_some_and(|previous| previous.trigger != flow.trigger);
        tx.execute("INSERT INTO workflows(id,definition,revision,approved_hash,enabled,updated_at) VALUES (?1,?2,?3,?5,0,?4)
            ON CONFLICT(id) DO UPDATE SET definition=excluded.definition,revision=excluded.revision,updated_at=excluded.updated_at,
            approved_hash=excluded.approved_hash, enabled=CASE WHEN ?6 THEN 0 ELSE enabled END",
            params![flow.id,serde_json::to_string(flow).map_err(err)?,rev,now(),stored_hash,matches!(flow.trigger, Trigger::Manual)]).map_err(err)?;
        if trigger_changed {
            tx.execute("DELETE FROM slots WHERE workflow_id=?", [&flow.id])
                .map_err(err)?;
        }
        Ok(hash)
    }
    pub fn import(&self, text: &str) -> Result<SavedWorkflow> {
        if text.len() > 524288 {
            return Err("导入 JSON 超过 512 KiB".into());
        }
        let mut flow: Workflow = serde_json::from_str(text).map_err(err)?;
        flow.id = new_id("flow");
        let trust_scripts = !trust::has_script_nodes(&flow);
        self.save_with_trust(&flow, None, trust_scripts)
    }
    /// 在本机批准当前版本的工作流（含脚本节点本机信任）并更新定时启用状态。
    pub fn approve(&self, id: &str, revision: i64, enabled: bool) -> Result<()> {
        self.approve_and_schedule(id, revision, enabled, true)
    }
    pub fn set_schedule(&self, id: &str, revision: i64, enabled: bool) -> Result<()> {
        self.approve_and_schedule(id, revision, enabled, enabled)
    }
    fn approve_and_schedule(
        &self,
        id: &str,
        revision: i64,
        enabled: bool,
        grant_trust: bool,
    ) -> Result<()> {
        let saved = self.get(id)?;
        let enabled = enabled && !matches!(saved.definition.trigger, Trigger::Manual);
        if saved.revision != revision {
            return Err("工作流已修改，请重新检查".into());
        }
        validate(&saved.definition)?;
        if enabled {
            validation::validate_input(&saved.definition.defaults, &saved.definition.input_schema)?;
        }
        let hash = fingerprint(&saved.definition);
        let changed = if grant_trust {
            self.db()?
                .execute(
                    "UPDATE workflows SET approved_hash=?,enabled=? WHERE id=? AND revision=?",
                    params![hash, enabled, id, revision],
                )
                .map_err(err)?
        } else {
            self.db()?
                .execute(
                    "UPDATE workflows SET enabled=? WHERE id=? AND revision=?",
                    params![enabled, id, revision],
                )
                .map_err(err)?
        };
        if changed != 1 {
            return Err("工作流已修改，请重新检查".into());
        }
        if grant_trust && trust::has_script_nodes(&saved.definition) {
            trust::trust(&self.trust_file, &self.workspace_root, id, &hash)?;
        }
        self.work_signal.notify();
        Ok(())
    }
    pub fn pause(&self, id: &str) -> Result<()> {
        self.db()?
            .execute("UPDATE workflows SET enabled=0 WHERE id=?", [id])
            .map_err(err)?;
        self.work_signal.notify();
        Ok(())
    }
    pub fn set_dirty_paths(&self, paths: &[PathBuf]) -> Result<()> {
        let db = self.db()?;
        if paths.is_empty() {
            db.execute(
                "DELETE FROM dirty_editors WHERE owner=?",
                [std::process::id()],
            )
            .map_err(err)?;
        } else {
            db.execute("INSERT INTO dirty_editors VALUES(?,?,?) ON CONFLICT(owner) DO UPDATE SET heartbeat=excluded.heartbeat,paths=excluded.paths",params![std::process::id(),now(),serde_json::to_string(paths).map_err(err)?]).map_err(err)?;
        }
        Ok(())
    }
    pub fn dirty_paths(&self) -> Result<Vec<PathBuf>> {
        let db = self.db()?;
        let mut stmt = db
            .prepare("SELECT paths FROM dirty_editors WHERE heartbeat>?")
            .map_err(err)?;
        let rows = stmt
            .query_map([now() - 120_000], |r| r.get::<_, String>(0))
            .map_err(err)?;
        let mut paths = Vec::new();
        for row in rows {
            paths.extend(serde_json::from_str::<Vec<PathBuf>>(&row.map_err(err)?).map_err(err)?);
        }
        Ok(paths)
    }
    pub fn save_editor_draft(&self, value: Option<&Value>) -> Result<()> {
        let db = self.db()?;
        if let Some(value) = value {
            let text = value.to_string();
            if text.len() > 2 * 1024 * 1024 {
                return Err("编辑草稿超过 2 MiB".into());
            }
            db.execute("INSERT INTO editor_draft VALUES(1,?) ON CONFLICT(id) DO UPDATE SET payload=excluded.payload",[text]).map_err(err)?;
        } else {
            db.execute("DELETE FROM editor_draft", []).map_err(err)?;
        }
        Ok(())
    }
    pub fn editor_draft(&self) -> Result<Option<Value>> {
        let text: Option<String> = self
            .db()?
            .query_row("SELECT payload FROM editor_draft WHERE id=1", [], |r| {
                r.get(0)
            })
            .optional()
            .map_err(err)?;
        text.map(|s| serde_json::from_str(&s).map_err(err))
            .transpose()
    }
    pub fn delete(&self, id: &str, revision: i64) -> Result<()> {
        let mut db = self.db()?;
        let tx = db.transaction().map_err(err)?;
        let changed=tx.execute("DELETE FROM workflows WHERE id=? AND revision=? AND NOT EXISTS(SELECT 1 FROM runs WHERE workflow_id=? AND status IN ('queued','running'))",params![id,revision,id]).map_err(err)?;
        if changed != 1 {
            return Err("工作流已修改或仍在运行，无法删除".into());
        }
        tx.execute("DELETE FROM workflow_locations WHERE workflow_id=?", [id])
            .map_err(err)?;
        tx.commit().map_err(err)?;
        drop(db);
        trust::revoke(&self.trust_file, &self.workspace_root, id);
        self.work_signal.notify();
        Ok(())
    }
    pub fn enqueue(
        &self,
        id: &str,
        input: Value,
        source: &str,
        slot: Option<&str>,
    ) -> Result<Option<Run>> {
        self.recover_stale()?;
        let saved = self.get(id)?;
        if !saved.approved {
            return Err("工作流包含未在本机批准的脚本节点，请先审核并批准后再运行".into());
        }
        if slot.is_some() && !saved.enabled {
            return Err("定时运行已暂停".into());
        }
        let mut merged = saved.definition.defaults.clone();
        for (k, v) in input.as_object().ok_or("运行输入必须为 JSON 对象")? {
            merged[k] = v.clone();
        }
        validation::validate_input(&merged, &saved.definition.input_schema)?;
        if merged.to_string().len() > 1_048_576 {
            return Err("运行输入超过 1 MiB".into());
        }
        let run = Run {
            id: new_id("run"),
            workflow_id: id.into(),
            source: source.into(),
            status: "queued".into(),
            started_at: now(),
            finished_at: None,
            input: merged,
            output: Value::Null,
            error: None,
            nodes: saved
                .definition
                .nodes
                .iter()
                .map(|n| (n.id.clone(), NodeRun::default()))
                .collect(),
            definition: saved.definition,
        };
        let mut db = self.db()?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        let current: Option<(i64, bool)> = tx
            .query_row(
                "SELECT revision,enabled FROM workflows WHERE id=?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(err)?;
        if !current
            .is_some_and(|(rev, enabled)| rev == saved.revision && (slot.is_none() || enabled))
        {
            return Err("工作流版本或定时状态已变化，请重试".into());
        }
        if let Some(slot) = slot {
            let old: Option<String> = tx
                .query_row("SELECT slot FROM slots WHERE workflow_id=?", [id], |r| {
                    r.get(0)
                })
                .optional()
                .map_err(err)?;
            if old.as_deref() == Some(slot) {
                return Ok(None);
            }
        }
        if tx
            .query_row(
                "SELECT count(*) FROM runs WHERE workflow_id=? AND status IN ('queued','running')",
                [id],
                |r| r.get::<_, i64>(0),
            )
            .map_err(err)?
            > 0
        {
            return Ok(None);
        }
        tx.execute("INSERT INTO runs(id,workflow_id,status,source,started_at,heartbeat,payload) VALUES(?,?,'queued',?,?,?,?)",params![run.id,id,source,run.started_at,now(),serde_json::to_string(&run).map_err(err)?]).map_err(err)?;
        if let Some(slot) = slot {
            tx.execute("INSERT INTO slots VALUES(?,?) ON CONFLICT(workflow_id) DO UPDATE SET slot=excluded.slot",params![id,slot]).map_err(err)?;
        }
        tx.commit().map_err(err)?;
        drop(db);
        self.work_signal.notify();
        Ok(Some(run))
    }
    pub fn claim(&self) -> Result<Option<Run>> {
        let mut db = self.db()?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        let row: Option<(String, String)> = tx
            .query_row(
                "SELECT id,payload FROM runs WHERE status='queued' ORDER BY started_at LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(err)?;
        let Some((id, payload)) = row else {
            return Ok(None);
        };
        let mut run: Run = serde_json::from_str(&payload).map_err(err)?;
        run.status = "running".into();
        tx.execute(
            "UPDATE runs SET status='running',heartbeat=?,payload=? WHERE id=?",
            params![now(), serde_json::to_string(&run).map_err(err)?, id],
        )
        .map_err(err)?;
        tx.commit().map_err(err)?;
        drop(db);
        self.work_signal.notify();
        Ok(Some(run))
    }
    pub fn save_run(&self, run: &Run) -> Result<()> {
        let text = serde_json::to_string(run).map_err(err)?;
        if text.len() > 8 * 1024 * 1024 {
            return Err("运行记录超过 8 MiB，请拆分批次".into());
        }
        let db = self.db()?;
        db.execute(
            "UPDATE runs SET status=?,finished_at=?,heartbeat=?,payload=? WHERE id=?",
            params![run.status, run.finished_at, now(), text, run.id],
        )
        .map_err(err)?;
        if run.finished_at.is_some() {
            db.execute("DELETE FROM runs WHERE workflow_id=?1 AND status NOT IN ('queued','running') AND id NOT IN (SELECT id FROM runs WHERE workflow_id=?1 ORDER BY started_at DESC LIMIT 50)",[&run.workflow_id]).map_err(err)?;
        }
        drop(db);
        self.work_signal.notify();
        Ok(())
    }
    /// 在 `after`（finished_at）之后结束的运行，按结束时间排序。
    pub fn finished_after(&self, after: i64) -> Result<Vec<RunSummary>> {
        let db = self.db()?;
        let mut stmt = db
            .prepare("SELECT id,workflow_id,status,started_at,finished_at,source FROM runs WHERE finished_at > ? ORDER BY finished_at LIMIT 50")
            .map_err(err)?;
        let rows = stmt
            .query_map([after], |r| {
                Ok(RunSummary {
                    id: r.get(0)?,
                    workflow_id: r.get(1)?,
                    status: r.get(2)?,
                    started_at: r.get(3)?,
                    finished_at: r.get(4)?,
                    source: r.get(5)?,
                })
            })
            .map_err(err)?
            .map(|r| r.map_err(err))
            .collect();
        rows
    }
    pub fn history(&self, id: &str) -> Result<Vec<RunSummary>> {
        let db = self.db()?;
        let mut stmt=db.prepare("SELECT id,workflow_id,status,started_at,finished_at,source FROM runs WHERE workflow_id=? ORDER BY started_at DESC LIMIT 50").map_err(err)?;
        let rows = stmt
            .query_map([id], |r| {
                Ok(RunSummary {
                    id: r.get(0)?,
                    workflow_id: r.get(1)?,
                    status: r.get(2)?,
                    started_at: r.get(3)?,
                    finished_at: r.get(4)?,
                    source: r.get(5)?,
                })
            })
            .map_err(err)?
            .map(|r| r.map_err(err))
            .collect();
        rows
    }
    pub fn run(&self, id: &str) -> Result<Run> {
        let s: String = self
            .db()?
            .query_row("SELECT payload FROM runs WHERE id=?", [id], |r| r.get(0))
            .map_err(err)?;
        serde_json::from_str(&s).map_err(err)
    }
    pub fn cancel(&self, id: &str) -> Result<()> {
        self.db()?
            .execute(
                "UPDATE runs SET cancel=1 WHERE id=? AND status IN ('queued','running')",
                [id],
            )
            .map_err(err)?;
        Ok(())
    }
    pub fn cancelled(&self, id: &str) -> bool {
        self.db()
            .and_then(|db| {
                db.query_row("SELECT cancel FROM runs WHERE id=?", [id], |r| {
                    r.get::<_, bool>(0)
                })
                .map_err(err)
            })
            .unwrap_or(true)
    }
    pub fn heartbeat(&self, id: &str) -> Result<()> {
        self.db()?
            .execute(
                "UPDATE runs SET heartbeat=? WHERE id=? AND status='running'",
                params![now(), id],
            )
            .map_err(err)?;
        Ok(())
    }
    pub fn recover_stale(&self) -> Result<()> {
        let db = self.db()?;
        let mut stmt = db
            .prepare("SELECT payload FROM runs WHERE status='running' AND heartbeat<?")
            .map_err(err)?;
        let rows: Vec<String> = stmt
            .query_map([now() - 120_000], |r| r.get(0))
            .map_err(err)?
            .collect::<std::result::Result<_, _>>()
            .map_err(err)?;
        drop(stmt);
        drop(db);
        for text in rows {
            let mut r: Run = serde_json::from_str(&text).map_err(err)?;
            r.status = "interrupted".into();
            r.finished_at = Some(now());
            r.error = Some("执行进程中断；副作用节点不会自动重放".into());
            for n in r.nodes.values_mut().filter(|n| n.status == "running") {
                n.status = "interrupted".into();
                n.finished_at = r.finished_at;
            }
            self.save_run(&r)?;
        }
        Ok(())
    }
    pub(super) fn next_stale_at(&self) -> Result<Option<i64>> {
        let heartbeat: Option<i64> = self
            .db()?
            .query_row(
                "SELECT MIN(heartbeat) FROM runs WHERE status='running'",
                [],
                |row| row.get(0),
            )
            .map_err(err)?;
        Ok(heartbeat.map(|at| at.saturating_add(120_001)))
    }
    pub fn notify(&self, id: &str, title: &str, message: &str) -> Result<()> {
        let inserted = {
            self.db()?
                .execute(
                    "INSERT OR IGNORE INTO notices(id,title,message) VALUES(?,?,?)",
                    params![id, title, message],
                )
                .map_err(err)?
        };
        if inserted > 0 {
            self.work_signal.notify();
            self.work_signal.notify_ui();
        }
        Ok(())
    }
    pub fn take_notices(&self) -> Result<Vec<(String, String)>> {
        let mut db = self.db()?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        let rows = {
            let mut stmt = tx
                .prepare(
                    "SELECT id,title,message FROM notices WHERE consumed=0 ORDER BY id LIMIT 50",
                )
                .map_err(err)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })
                .map_err(err)?
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(err)?;
            rows
        };
        for (id, _, _) in &rows {
            tx.execute("DELETE FROM notices WHERE id=? AND consumed=0", [id])
                .map_err(err)?;
        }
        tx.commit().map_err(err)?;
        Ok(rows
            .into_iter()
            .map(|(_, title, message)| (title, message))
            .collect())
    }
}
