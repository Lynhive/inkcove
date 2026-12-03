//! 后台写操作先存提案。operation 保留未知字段和键序；inbox.json 写入尾换行。

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{Context, Result};
use serde_json::{Map, Value};

#[cfg(test)]
use crate::fs_atomic::replace_file as atomic_replace;
use crate::json2;

pub const INBOX_REL_PATH: &str = ".mochi/ai-agent/inbox.json";
pub const INBOX_HISTORY_REL_PATH: &str = ".mochi/ai-agent/inbox-history.jsonl";
const CLAIM_LEASE_MS: i64 = 2 * 60 * 1000;
const FILE_LOCK_STALE_AFTER: std::time::Duration = std::time::Duration::from_secs(30);
const FILE_LOCK_WAIT: std::time::Duration = std::time::Duration::from_millis(500);
const ARCHIVE_AFTER_INBOX_BYTES: u64 = 2 * 1024 * 1024;
const ARCHIVE_AFTER_PROCESSED_ENTRIES: usize = 128;
const KEEP_RECENT_PROCESSED_ENTRIES: usize = 32;

type InboxLock = Arc<Mutex<()>>;

/// 收件箱也会被原生应用的多个部分临时创建的服务值写入。因此把闸门
/// 放在 `AgentInboxService` 之外至关重要：只挂在服务上的闸门，仍会
/// 让两个实例互相丢掉对方的「读改写」更新。
static INBOX_LOCKS: OnceLock<Mutex<HashMap<PathBuf, InboxLock>>> = OnceLock::new();

fn inbox_locks() -> &'static Mutex<HashMap<PathBuf, InboxLock>> {
    INBOX_LOCKS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn normalize_lock_path(path: PathBuf) -> PathBuf {
    PathBuf::from(crate::paths::component_key(
        crate::paths::strip_verbatim_prefix(&path).as_os_str(),
    ))
}

/// 为进程级锁表构造稳定键，且不要求收件箱文件已经存在。
/// 同时对已存在的父目录执行 canonicalize，使相对路径与绝对路径
/// 映射到同一把锁。
fn lock_path(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut existing = absolute.clone();
    let mut suffix = Vec::<OsString>::new();
    let canonical = loop {
        match fs::canonicalize(&existing) {
            Ok(canonical) => break canonical,
            Err(_) => {
                let Some(name) = existing.file_name() else {
                    break existing;
                };
                suffix.push(name.to_owned());
                if !existing.pop() {
                    break existing;
                }
            }
        }
    };

    let mut canonical = canonical;
    for name in suffix.iter().rev() {
        canonical.push(name);
    }
    normalize_lock_path(canonical)
}

fn shared_lock(path: &Path) -> InboxLock {
    let key = lock_path(path);
    let mut locks = inbox_locks()
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    locks
        .entry(key)
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

fn atomic_write_file(path: &Path, bytes: &[u8]) -> Result<()> {
    crate::fs_atomic::write_atomic(path, bytes)
        .with_context(|| format!("原子写入失败: {}", path.display()))
}

/// 用于收件箱变更的跨进程文件锁。`create_new` 提供原子获取语义；
/// 年龄守卫负责回收已终止进程遗留的锁文件。收件箱变更耗时较短，
/// 活跃锁的存活时间远低于过期阈值。
struct InboxFileLock {
    path: PathBuf,
    _file: File,
}

impl InboxFileLock {
    fn acquire(inbox: &Path) -> Result<Self> {
        let path = inbox.with_extension("json.lock");
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let deadline = std::time::Instant::now() + FILE_LOCK_WAIT;
        loop {
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut file) => {
                    writeln!(
                        file,
                        "pid={} acquiredAt={}",
                        std::process::id(),
                        crate::jstime::now_millis()
                    )?;
                    file.sync_all()?;
                    return Ok(Self { path, _file: file });
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    let stale = fs::metadata(&path)
                        .and_then(|metadata| metadata.modified())
                        .ok()
                        .and_then(|modified| modified.elapsed().ok())
                        .is_some_and(|age| age >= FILE_LOCK_STALE_AFTER);
                    if stale {
                        let _ = fs::remove_file(&path);
                        continue;
                    }
                    if std::time::Instant::now() >= deadline {
                        return Err(anyhow::anyhow!(
                            "收件箱正被另一个进程使用，请稍后重试: {}",
                            inbox.display()
                        ));
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(error) => {
                    return Err(error)
                        .with_context(|| format!("创建收件箱进程锁失败: {}", path.display()))
                }
            }
        }
    }
}

impl Drop for InboxFileLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// 一条待批准的操作。
#[derive(Debug, Clone, PartialEq)]
pub struct InboxEntry {
    fields: Map<String, Value>,
}

impl InboxEntry {
    pub fn from_value(v: &Value) -> Option<Self> {
        Some(Self {
            fields: v.as_object()?.clone(),
        })
    }

    pub fn to_value(&self) -> Value {
        Value::Object(self.fields.clone())
    }

    fn s(&self, key: &str) -> &str {
        self.fields
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
    }

    fn op(&self) -> Option<&Map<String, Value>> {
        self.fields.get("operation").and_then(Value::as_object)
    }

    fn op_s(&self, key: &str) -> &str {
        self.op()
            .and_then(|o| o.get(key))
            .and_then(Value::as_str)
            .unwrap_or_default()
    }

    pub fn id(&self) -> &str {
        self.s("id")
    }

    pub fn created_at(&self) -> i64 {
        self.fields
            .get("createdAt")
            .and_then(Value::as_i64)
            .unwrap_or(0)
    }

    pub fn task_name(&self) -> Option<&str> {
        self.fields.get("taskName").and_then(Value::as_str)
    }

    /// `write` | `overwrite` | `create-folder` | `delete-file` | `delete-folder` | `rename`
    pub fn kind(&self) -> &str {
        self.op_s("kind")
    }

    pub fn path(&self) -> &str {
        self.op_s("path")
    }

    pub fn new_path(&self) -> Option<&str> {
        self.op()
            .and_then(|o| o.get("newPath"))
            .and_then(Value::as_str)
    }

    pub fn title(&self) -> &str {
        self.op_s("title")
    }

    pub fn summary(&self) -> &str {
        self.op_s("summary")
    }

    pub fn content(&self) -> Option<&str> {
        self.op()
            .and_then(|o| o.get("content"))
            .and_then(Value::as_str)
    }
    pub fn previous_content(&self) -> Option<&str> {
        self.op()
            .and_then(|o| o.get("previousContent"))
            .and_then(Value::as_str)
    }

    pub fn status(&self) -> &str {
        self.op_s("status")
    }

    pub fn claim_token(&self) -> Option<&str> {
        self.op()
            .and_then(|operation| operation.get("approvalClaimToken").and_then(Value::as_str))
    }

    fn claimed_at(&self) -> Option<i64> {
        self.op()
            .and_then(|operation| operation.get("approvalClaimedAt"))
            .and_then(Value::as_i64)
    }

    pub fn is_pending(&self) -> bool {
        self.status() == "pending"
    }

    fn set_status(&mut self, status: &str, error: Option<&str>) {
        if let Some(op) = self
            .fields
            .get_mut("operation")
            .and_then(Value::as_object_mut)
        {
            op.insert("status".into(), Value::String(status.to_owned()));
            if status != "running" {
                op.remove("approvalClaimToken");
                op.remove("approvalClaimedAt");
            }
            match error {
                Some(e) => {
                    op.insert("error".into(), Value::String(e.to_owned()));
                }
                None => {
                    op.remove("error");
                }
            }
        }
    }

    fn set_claim(&mut self, token: &str, claimed_at: i64) {
        if let Some(operation) = self
            .fields
            .get_mut("operation")
            .and_then(Value::as_object_mut)
        {
            operation.insert("status".into(), Value::String("running".into()));
            operation.remove("error");
            operation.insert("approvalClaimToken".into(), Value::String(token.to_owned()));
            operation.insert("approvalClaimedAt".into(), Value::from(claimed_at));
        }
    }
}

fn is_stale_claim(entry: &InboxEntry, now: i64) -> bool {
    entry.status() == "running"
        && entry
            .claimed_at()
            .is_none_or(|claimed_at| now.saturating_sub(claimed_at) >= CLAIM_LEASE_MS)
}

fn is_processed(entry: &InboxEntry) -> bool {
    !matches!(entry.status(), "pending" | "running")
}

pub struct AgentInboxService {
    path: PathBuf,
    lock: InboxLock,
}

impl AgentInboxService {
    pub fn new(workspace_path: impl AsRef<Path>) -> Self {
        let path = workspace_path.as_ref().join(INBOX_REL_PATH);
        Self {
            lock: shared_lock(&path),
            path,
        }
    }

    fn with_lock<T>(&self, operation: impl FnOnce() -> Result<T>) -> Result<T> {
        let _guard = self.lock.lock().unwrap_or_else(|error| error.into_inner());
        let _file_guard = InboxFileLock::acquire(&self.path)?;
        operation()
    }

    /// 读取一份合法的收件箱用于变更。收件箱缺失是正常的空状态；
    /// 但存在却损坏就是错误：悄悄把损坏当成空，下一次变更就会
    /// 覆盖掉本可以抢救回来的用户数据。
    fn read_strict(&self) -> Result<Vec<InboxEntry>> {
        let raw = match fs::read_to_string(&self.path) {
            Ok(raw) => raw,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("读取收件箱失败: {}", self.path.display()))
            }
        };
        let value: Value = serde_json::from_str(&raw)
            .with_context(|| format!("收件箱 JSON 损坏: {}", self.path.display()))?;
        let entries = value
            .get("entries")
            .and_then(Value::as_array)
            .ok_or_else(|| anyhow::anyhow!("收件箱缺少有效的 entries 数组"))?;

        entries
            .iter()
            .enumerate()
            .map(|(index, value)| {
                let entry = InboxEntry::from_value(value)
                    .ok_or_else(|| anyhow::anyhow!("收件箱第 {} 条记录不是对象", index + 1))?;
                if !entry.fields.get("id").is_some_and(Value::is_string) {
                    return Err(anyhow::anyhow!(
                        "收件箱第 {} 条记录缺少有效的 id",
                        index + 1
                    ));
                }
                if !entry.fields.get("operation").is_some_and(Value::is_object) {
                    return Err(anyhow::anyhow!(
                        "收件箱第 {} 条记录缺少有效的 operation",
                        index + 1
                    ));
                }
                Ok(entry)
            })
            .collect()
    }

    /// 列表 API 用的尽力而为读取。列出收件箱属于诊断/只读操作，
    /// 为了与渲染端兼容，损坏或读不了的存储一律呈现为空列表。
    fn read(&self) -> Vec<InboxEntry> {
        let Ok(raw) = fs::read_to_string(&self.path) else {
            return Vec::new();
        };
        let Ok(v) = serde_json::from_str::<Value>(&raw) else {
            return Vec::new();
        };
        // 坏一条丢一条，不让整个收件箱失效（TS 是 Array.isArray 兜底 + 逐条用）
        v.get("entries")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(InboxEntry::from_value).collect())
            .unwrap_or_default()
    }

    fn history_path(&self) -> PathBuf {
        self.path.with_file_name("inbox-history.jsonl")
    }

    fn read_history(&self) -> Result<Vec<InboxEntry>> {
        self.read_history_with_valid_len()
            .map(|(entries, _)| entries)
    }

    fn read_history_with_valid_len(&self) -> Result<(Vec<InboxEntry>, u64)> {
        let path = self.history_path();
        let raw = match fs::read(&path) {
            Ok(raw) => raw,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok((Vec::new(), 0))
            }
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("读取收件箱历史失败: {}", path.display()))
            }
        };

        // 历史以追加式 JSONL 保存。忽略不完整的尾行：追加失败时，
        // inbox.json 仍保留原记录，下一次归档会先截掉这个尾行再重试。
        let complete_len = raw
            .iter()
            .rposition(|byte| *byte == b'\n')
            .map_or(0, |index| index + 1);
        let mut entries = Vec::new();
        for (index, line) in raw[..complete_len].split(|byte| *byte == b'\n').enumerate() {
            if line.is_empty() {
                continue;
            }
            let value: Value = serde_json::from_slice(line).with_context(|| {
                format!(
                    "收件箱历史第 {} 行 JSON 损坏: {}",
                    index + 1,
                    path.display()
                )
            })?;
            let entry = InboxEntry::from_value(&value).ok_or_else(|| {
                anyhow::anyhow!("收件箱历史第 {} 行不是对象: {}", index + 1, path.display())
            })?;
            if !entry.fields.get("id").is_some_and(Value::is_string)
                || !entry.fields.get("operation").is_some_and(Value::is_object)
            {
                return Err(anyhow::anyhow!(
                    "收件箱历史第 {} 行缺少有效的 id 或 operation: {}",
                    index + 1,
                    path.display()
                ));
            }
            entries.push(entry);
        }
        Ok((entries, complete_len as u64))
    }

    fn append_history(&self, entries: &[InboxEntry]) -> Result<()> {
        if entries.is_empty() {
            return Ok(());
        }

        // 在写入前校验已有历史，并跳过崩溃恢复时可能重复归档的相同版本。
        let (history, valid_len) = self.read_history_with_valid_len()?;
        let mut latest_by_id = HashMap::new();
        for entry in history {
            latest_by_id.insert(entry.id().to_owned(), entry);
        }
        let mut to_append = Vec::new();
        for entry in entries {
            if latest_by_id
                .get(entry.id())
                .is_none_or(|previous| previous != entry)
            {
                latest_by_id.insert(entry.id().to_owned(), entry.clone());
                to_append.push(entry);
            }
        }
        if to_append.is_empty() {
            return Ok(());
        }

        let path = self.history_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut output = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .with_context(|| format!("打开收件箱历史失败: {}", path.display()))?;

        // 上一次追加若在完整行前失败，收件箱仍保存原条目。按读取时验证过的
        // 换行边界截掉不完整尾行，避免逐字节回扫一个很大的提案。
        let length = output.metadata()?.len();
        if length < valid_len {
            return Err(anyhow::anyhow!(
                "收件箱历史在归档期间发生变化: {}",
                path.display()
            ));
        }
        if length > valid_len {
            output.set_len(valid_len)?;
        }
        output.seek(SeekFrom::End(0))?;
        for entry in to_append {
            let line = serde_json::to_vec(&entry.to_value())?;
            output.write_all(&line)?;
            output.write_all(b"\n")?;
        }
        output
            .sync_all()
            .with_context(|| format!("同步收件箱历史失败: {}", path.display()))?;
        Ok(())
    }

    fn rewrite_history(&self, entries: &[InboxEntry]) -> Result<()> {
        let mut contents = Vec::new();
        for entry in entries {
            contents.extend_from_slice(&serde_json::to_vec(&entry.to_value())?);
            contents.push(b'\n');
        }
        atomic_write_file(&self.history_path(), &contents)
    }

    fn write(&self, entries: &[InboxEntry]) -> Result<()> {
        self.write_with_archiving(entries, false).map(|_| ())
    }

    fn write_with_archiving(&self, entries: &[InboxEntry], archive_all: bool) -> Result<usize> {
        // 这条不变量要在写入边界和每个公开的读改写入口都守住，
        // 保护以后新加的变更方法不会一不小心把损坏文件变成空收件箱。
        self.read_strict()?;

        let processed_count = entries.iter().filter(|entry| is_processed(entry)).count();
        let inbox_bytes = fs::metadata(&self.path)
            .map(|metadata| metadata.len())
            .unwrap_or_default();
        let size_limit_exceeded = inbox_bytes > ARCHIVE_AFTER_INBOX_BYTES;
        let archive_count = if archive_all || size_limit_exceeded {
            processed_count
        } else if processed_count > ARCHIVE_AFTER_PROCESSED_ENTRIES {
            processed_count.saturating_sub(KEEP_RECENT_PROCESSED_ENTRIES)
        } else {
            0
        };
        let mut archived = Vec::with_capacity(archive_count);
        let mut active = Vec::with_capacity(entries.len().saturating_sub(archive_count));
        let mut processed_seen = 0;
        for entry in entries {
            if is_processed(entry) {
                processed_seen += 1;
                if processed_seen <= archive_count {
                    archived.push(entry.clone());
                    continue;
                }
            }
            active.push(entry.clone());
        }
        self.append_history(&archived)?;

        let mut file = Map::new();
        file.insert("version".into(), Value::from(1));
        file.insert(
            "entries".into(),
            Value::Array(active.iter().map(|e| e.to_value()).collect()),
        );
        let text = format!("{}\n", json2::serialize(&Value::Object(file))?);
        atomic_write_file(&self.path, text.as_bytes())
            .with_context(|| format!("原子写入收件箱失败: {}", self.path.display()))?;
        Ok(archived.len())
    }

    /// 追加一条提案（`addInboxEntry`）。`operation` 是 TS 形状的 `PendingFileOperation` 对象。
    /// id 形状 `inbox-<ms>-<6 位 base36>`，与 TS 一致。
    pub fn add(
        &self,
        operation: Value,
        task_id: Option<&str>,
        task_name: Option<&str>,
    ) -> Result<InboxEntry> {
        if !operation.is_object() {
            return Err(anyhow::anyhow!("收件箱 operation 必须是对象"));
        }
        let mut fields = Map::new();
        let now = crate::jstime::now_millis();
        fields.insert(
            "id".into(),
            Value::String(format!("inbox-{now}-{}", crate::paths::random_base36(6))),
        );
        fields.insert("createdAt".into(), Value::from(now));
        fields.insert(
            "taskId".into(),
            task_id
                .map(|s| Value::String(s.to_owned()))
                .unwrap_or(Value::Null),
        );
        fields.insert(
            "taskName".into(),
            task_name
                .map(|s| Value::String(s.to_owned()))
                .unwrap_or(Value::Null),
        );
        fields.insert("operation".into(), operation);
        let entry = InboxEntry { fields };
        self.with_lock(|| {
            let mut entries = self.read_strict()?;
            entries.push(entry.clone());
            self.write(&entries)?;
            Ok(entry)
        })
    }

    /// 追加一条（`addInboxEntry`）。调用方给完整的条目对象（`id/createdAt/taskId/taskName/operation`）。
    pub fn add_raw(&self, entry: &Value) -> Result<InboxEntry> {
        let entry =
            InboxEntry::from_value(entry).ok_or_else(|| anyhow::anyhow!("收件箱条目必须是对象"))?;
        if !entry.fields.get("id").is_some_and(Value::is_string)
            || !entry.fields.get("operation").is_some_and(Value::is_object)
        {
            return Err(anyhow::anyhow!("收件箱条目缺少有效的 id 或 operation"));
        }
        self.with_lock(|| {
            let mut entries = self.read_strict()?;
            entries.push(entry.clone());
            self.write(&entries)?;
            Ok(entry)
        })
    }

    /// 只列 pending 的（`listInboxEntries`）。
    pub fn list_pending(&self) -> Vec<InboxEntry> {
        let mut entries = self.read();
        if entries
            .iter()
            .any(|entry| is_stale_claim(entry, crate::jstime::now_millis()))
        {
            let _ = self.recover_stale_claims();
            entries = self.read();
        }
        entries.into_iter().filter(|e| e.is_pending()).collect()
    }

    /// 读取单条收件箱记录的当前持久状态。审批续步用它处理 UI 回调
    /// 先于 continuation 安装的竞态；读取失败或记录不存在时返回 None。
    pub fn find(&self, entry_id: &str) -> Option<InboxEntry> {
        let mut entries = self.read();
        if entries.iter().any(|entry| {
            entry.id() == entry_id && is_stale_claim(entry, crate::jstime::now_millis())
        }) {
            let _ = self.recover_stale_claims();
            entries = self.read();
        }
        entries
            .into_iter()
            .find(|entry| entry.id() == entry_id)
            .or_else(|| {
                self.read_history()
                    .ok()?
                    .into_iter()
                    .rev()
                    .find(|entry| entry.id() == entry_id)
            })
    }

    pub fn count_pending(&self) -> usize {
        self.list_pending().len()
    }

    /// 标记为已处理（`applied` / `rejected` / `error`）。
    pub fn resolve(&self, entry_id: &str, status: &str, error: Option<&str>) -> Result<()> {
        self.with_lock(|| {
            let mut entries = self.read_strict()?;
            if let Some(e) = entries.iter_mut().find(|e| e.id() == entry_id) {
                e.set_status(status, error);
                self.write(&entries)?;
            }
            Ok(())
        })
    }

    /// 用一次读改写周期处理一批收件箱条目的快照。
    ///
    /// UI 在把一组文档当作一个文件事务应用之后调用它。保留各条目
    /// 既保住了审计和会话身份，也避免几十次互相竞争、丢信息的
    /// `inbox.json` 重写。
    pub fn resolve_many(
        &self,
        entry_ids: &[String],
        status: &str,
        error: Option<&str>,
    ) -> Result<usize> {
        let wanted: HashSet<&str> = entry_ids.iter().map(String::as_str).collect();
        self.with_lock(|| {
            let mut entries = self.read_strict()?;
            if wanted.is_empty() {
                return Ok(0);
            }
            let mut resolved = 0;
            for entry in &mut entries {
                if wanted.contains(entry.id()) {
                    entry.set_status(status, error);
                    resolved += 1;
                }
            }
            if resolved > 0 {
                self.write(&entries)?;
            }
            Ok(resolved)
        })
    }

    /// 只有整组 ID 的状态都仍是预期值时才整体流转。
    /// 适合「不执行、只记账」的决策，比如记录一条校验错误
    /// 而不去覆盖一个已生效的 claim。
    pub fn resolve_many_if_status(
        &self,
        entry_ids: &[String],
        expected_status: &str,
        status: &str,
        error: Option<&str>,
    ) -> Result<usize> {
        let wanted: HashSet<&str> = entry_ids.iter().map(String::as_str).collect();
        self.with_lock(|| {
            let mut entries = self.read_strict()?;
            if wanted.is_empty() {
                return Ok(0);
            }
            let all_expected = wanted.iter().all(|id| {
                entries
                    .iter()
                    .any(|entry| entry.id() == *id && entry.status() == expected_status)
            });
            if !all_expected {
                return Ok(0);
            }
            let mut resolved = 0;
            for entry in &mut entries {
                if wanted.contains(entry.id()) {
                    entry.set_status(status, error);
                    resolved += 1;
                }
            }
            self.write(&entries)?;
            Ok(resolved)
        })
    }

    /// 把请求的全部 pending 条目作为一个事务领走。
    ///
    /// 返回的是领走时的快照（因此 `operation.status == "running"`）。
    /// 只要有一个请求的 ID 缺失或已不再是 pending，就返回空向量，
    /// 所有条目原样不动。重复的 ID 按一个请求算。
    pub fn claim_many_pending(&self, entry_ids: &[String]) -> Result<Vec<InboxEntry>> {
        let wanted: HashSet<&str> = entry_ids.iter().map(String::as_str).collect();
        self.with_lock(|| {
            let mut entries = self.read_strict()?;
            if wanted.is_empty() {
                return Ok(Vec::new());
            }

            let all_pending = wanted.iter().all(|id| {
                entries
                    .iter()
                    .any(|entry| entry.id() == *id && entry.is_pending())
            });
            if !all_pending {
                return Ok(Vec::new());
            }

            let claimed_at = crate::jstime::now_millis();
            let token = format!("claim-{claimed_at}-{}", crate::paths::random_base36(12));
            let mut claimed = Vec::with_capacity(wanted.len());
            for entry in &mut entries {
                if wanted.contains(entry.id()) {
                    entry.set_claim(&token, claimed_at);
                    claimed.push(entry.clone());
                }
            }
            self.write(&entries)?;
            Ok(claimed)
        })
    }

    /// 只需要「领了几条」的调用方用这个便捷形式。
    pub fn claim_many_pending_count(&self, entry_ids: &[String]) -> Result<usize> {
        self.claim_many_pending(entry_ids)
            .map(|entries| entries.len())
    }

    /// 把领走的条目落到最终状态。刻意做成 `resolve` 的别名：
    /// 旧调用方可以直接调用 resolve；新的认领工作线程则使用
    /// `claim`/`release` 这套生命周期词汇。
    pub fn release(&self, entry_id: &str, status: &str, error: Option<&str>) -> Result<()> {
        self.resolve(entry_id, status, error)
    }

    /// 对一组已同时接手的条目执行批量 release。
    pub fn release_many(
        &self,
        entry_ids: &[String],
        status: &str,
        error: Option<&str>,
    ) -> Result<usize> {
        self.resolve_many(entry_ids, status, error)
    }

    /// 只有当所有请求条目仍由给定令牌持有时，才允许完结或放弃 claim。
    /// 过期的工作线程不可能覆盖更新的审批决定。
    pub fn release_many_claimed(
        &self,
        entry_ids: &[String],
        claim_token: &str,
        status: &str,
        error: Option<&str>,
    ) -> Result<usize> {
        let wanted: HashSet<&str> = entry_ids.iter().map(String::as_str).collect();
        self.with_lock(|| {
            let mut entries = self.read_strict()?;
            if wanted.is_empty() {
                return Ok(0);
            }
            let all_owned = wanted.iter().all(|id| {
                entries.iter().any(|entry| {
                    entry.id() == *id
                        && entry.status() == "running"
                        && entry.claim_token() == Some(claim_token)
                })
            });
            if !all_owned {
                return Ok(0);
            }
            let mut resolved = 0;
            for entry in &mut entries {
                if wanted.contains(entry.id()) {
                    entry.set_status(status, error);
                    resolved += 1;
                }
            }
            self.write(&entries)?;
            Ok(resolved)
        })
    }

    /// 经过一小段租期后，把已终止进程遗留的 claim 归还给可见列表。
    /// 每次重试时，文件操作都会重新校验。
    pub fn recover_stale_claims(&self) -> Result<usize> {
        self.with_lock(|| {
            let mut entries = self.read_strict()?;
            let now = crate::jstime::now_millis();
            let mut recovered = 0;
            for entry in &mut entries {
                if is_stale_claim(entry, now) {
                    entry.set_status("pending", Some("上次审批执行中断，请重新确认"));
                    recovered += 1;
                }
            }
            if recovered > 0 {
                self.write(&entries)?;
            }
            Ok(recovered)
        })
    }

    pub fn remove(&self, entry_id: &str) -> Result<()> {
        self.with_lock(|| {
            let mut entries = self.read_strict()?;
            let before = entries.len();
            entries.retain(|e| e.id() != entry_id);
            if entries.len() != before {
                self.write(&entries)?;
            }

            let mut history = self.read_history()?;
            let history_before = history.len();
            history.retain(|entry| entry.id() != entry_id);
            if history.len() != history_before {
                self.rewrite_history(&history)?;
            }
            Ok(())
        })
    }

    /// 把所有已处理的条目归档到历史文件，返回归档条数。
    pub fn prune(&self) -> Result<usize> {
        self.with_lock(|| {
            let entries = self.read_strict()?;
            self.write_with_archiving(&entries, true)
        })
    }

    /// 当活动收件箱文件较大时，将已处理记录归档。小文件或缺失文件
    /// 在取得任何进程锁之前直接返回，供前台首次打开时做惰性整理。
    pub fn prune_if_large(&self) -> Result<usize> {
        let size = match fs::metadata(&self.path) {
            Ok(metadata) => metadata.len(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("读取收件箱文件信息失败: {}", self.path.display()))
            }
        };
        if size <= ARCHIVE_AFTER_INBOX_BYTES {
            return Ok(0);
        }

        self.with_lock(|| {
            let size = match fs::metadata(&self.path) {
                Ok(metadata) => metadata.len(),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
                Err(error) => {
                    return Err(error).with_context(|| {
                        format!("读取收件箱文件信息失败: {}", self.path.display())
                    })
                }
            };
            if size <= ARCHIVE_AFTER_INBOX_BYTES {
                return Ok(0);
            }

            let entries = self.read_strict()?;
            if !entries.iter().any(is_processed) {
                return Ok(0);
            }
            self.write_with_archiving(&entries, true)
        })
    }

    /// 真正执行一条已批准的操作（`applyPendingFileOperation` 的文件部分）。
    /// 返回一句话摘要，失败时返回错误文字。
    pub fn apply(&self, entry: &InboxEntry) -> Result<String, String> {
        let path = Path::new(entry.path());
        match entry.kind() {
            "write" | "overwrite" => {
                let content = entry.content().unwrap_or_default();
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
                }
                crate::files::FileService::new()
                    .write_file_safe(path, content)
                    .map_err(|e| e.to_string())?;
                Ok(format!("已写入 {}", entry.path()))
            }
            "create-folder" => {
                std::fs::create_dir_all(path).map_err(|e| e.to_string())?;
                Ok(format!("已创建文件夹 {}", entry.path()))
            }
            "delete-file" => {
                std::fs::remove_file(path).map_err(|e| e.to_string())?;
                Ok(format!("已删除 {}", entry.path()))
            }
            "delete-folder" => {
                std::fs::remove_dir_all(path).map_err(|e| e.to_string())?;
                Ok(format!("已删除文件夹 {}", entry.path()))
            }
            "rename" => {
                let to = entry.new_path().ok_or("rename 缺少 newPath")?;
                std::fs::rename(path, to).map_err(|e| e.to_string())?;
                Ok(format!("已重命名为 {to}"))
            }
            other => Err(format!("未知的操作类型 {other}")),
        }
    }
}

#[cfg(test)]
mod tests;
