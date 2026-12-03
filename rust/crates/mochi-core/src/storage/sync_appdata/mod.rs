//! `.mochi/` 下应用数据的跨设备云同步。
//!
//! 同步引擎（`mochi-sync`）本身不同步 `.mochi/` 目录，因为其中包含设备本地索引、缓存与密钥；
//! 但部分子数据（AI 会话及所属项目、模板与收藏）需要在多设备间共享。客户端在每次引擎运行前后调用
//! [`reconcile`]，将受管应用文件与同步镜像目录（[`MIRROR_DIR`]）保持一致；并对引擎报告的每项冲突调用
//! [`merge_conflict`]，按已知结构化格式合并双方版本，避免残留冲突副本。
//!
//! 与同步引擎一致的数据安全规则：
//! - 仅当对端发生修改而本端未改，或经三路合并融合双方变更时才更新本地文件；被替换或移除的本地文件会先移入
//!   `.mochi/sync/appdata/trash/`（保留 30 天）。
//! - 镜像目录缺失不会视为「全部删除」，而是重置账本并按首次同步合并两端数据。
//! - 基于最近一次同步版本执行三路合并：单端删除且另一端未改的记录保持删除；两端同时修改同一记录时以较新的
//!   `updated_at` 为准，且编辑优先于删除。

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

/// Workspace-relative folder that carries application data through the sync engine.
pub const MIRROR_DIR: &str = ".mochi-appdata";
const FORMAT: u64 = 1;
const STATE_DIR: &str = ".mochi/sync/appdata";
const TRASH_DAYS: u64 = 30;
/// Files larger than this are mirrored but never parsed for merging.
const MAX_MERGE_BYTES: u64 = 16 * 1024 * 1024;

/// Local application data and where it is mirrored. Paths are workspace-relative.
const MAPPINGS: &[(&str, &str)] = &[
    (".mochi/ai-sessions", "ai-sessions"),
    (".mochi/templates", "templates"),
    (".mochi/favorites.json", "favorites.json"),
];

/// Result of one reconcile pass.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// Local changes copied into the mirror (to be uploaded by the engine).
    pub exported: usize,
    /// Mirror changes applied to local application data.
    pub imported: usize,
    /// Files whose two changed versions were merged.
    pub merged: usize,
    /// Both sides changed a file that cannot be merged: the mirror version was kept and the
    /// local one saved next to it as a conflict copy.
    pub kept_both: usize,
}

impl Outcome {
    pub fn changed(&self) -> bool {
        self.exported + self.imported + self.merged + self.kept_both > 0
    }
}

fn state_dir(root: &Path) -> PathBuf {
    root.join(STATE_DIR)
}

fn ledger_path(root: &Path) -> PathBuf {
    state_dir(root).join("ledger.json")
}

/// Last version both local data and the mirror agreed on (base for [reconcile]).
fn base_path(root: &Path, mirror_rel: &str) -> PathBuf {
    state_dir(root).join("base").join(mirror_rel)
}

/// Last version known to be on the server for a workspace-relative path (base for
/// [merge_conflict]); recorded by the client through [remember_synced].
fn synced_path(root: &Path, workspace_rel: &str) -> PathBuf {
    disk(&state_dir(root).join("synced"), workspace_rel)
}

fn hash(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn read(path: &Path) -> Option<Vec<u8>> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    fs::read(path).ok()
}

/// Writes atomically (temporary file + rename) and creates parent folders.
fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    crate::fs_atomic::write_atomic(path, bytes)
        .with_context(|| format!("cannot replace {}", path.display()))
}

/// Moves a local file into the appdata trash before it is replaced or removed.
fn keep_in_trash(root: &Path, local_rel: &str, bytes: &[u8]) {
    let stamp = crate::jstime::system_time_millis_u128(SystemTime::now()).unwrap_or_default();
    let target = state_dir(root)
        .join("trash")
        .join(stamp.to_string())
        .join(local_rel.trim_start_matches(".mochi/"));
    let _ = write(&target, bytes);
}

fn prune_trash(root: &Path) {
    let Ok(entries) = fs::read_dir(state_dir(root).join("trash")) else {
        return;
    };
    let cutoff = SystemTime::now() - Duration::from_secs(TRASH_DAYS * 24 * 3600);
    for entry in entries.flatten() {
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|modified| modified < cutoff);
        if old {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// Files under `rel` (a file or folder), as paths relative to `rel`. Transient names, links
/// and the engine's temporary files are skipped.
fn list_files(base: &Path) -> Vec<String> {
    let Ok(meta) = fs::symlink_metadata(base) else {
        return Vec::new();
    };
    if meta.is_file() {
        return vec![String::new()];
    }
    let mut out = Vec::new();
    let mut stack = vec![(base.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with(".~") || name.ends_with(".tmp") {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(entry.path()) else {
                continue;
            };
            let rel = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            if meta.is_dir() {
                stack.push((entry.path(), rel));
            } else if meta.is_file() {
                out.push(rel);
            }
        }
    }
    out
}

fn join_rel(base: &str, rest: &str) -> String {
    if rest.is_empty() {
        base.to_owned()
    } else {
        format!("{base}/{rest}")
    }
}

fn disk(root: &Path, rel: &str) -> PathBuf {
    rel.split('/')
        .fold(root.to_path_buf(), |path, part| path.join(part))
}

#[derive(Default)]
struct Ledger {
    /// Mirror-relative path → hash of the content both sides agreed on.
    files: BTreeMap<String, String>,
}

impl Ledger {
    fn load(root: &Path) -> Self {
        let files = fs::read(ledger_path(root))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .and_then(|value| value.get("files").cloned())
            .and_then(|files| serde_json::from_value(files).ok())
            .unwrap_or_default();
        Self { files }
    }

    fn save(&self, root: &Path) -> Result<()> {
        write(
            &ledger_path(root),
            serde_json::to_string_pretty(&json!({"format": FORMAT, "files": self.files}))?
                .as_bytes(),
        )
    }
}

/// Brings the mirror folder and local application data into step. Call it before and after
/// every engine run.
pub fn reconcile(root: &Path) -> Result<Outcome> {
    prune_trash(root);
    let mirror_root = root.join(MIRROR_DIR);
    let mut ledger = Ledger::load(root);
    // A mirror that disappeared (removed by hand, excluded on this device) is not a deletion.
    let manifest = mirror_root.join("manifest.json");
    if !manifest.is_file() {
        ledger.files.clear();
        write(
            &manifest,
            serde_json::to_string_pretty(&json!({"format": FORMAT}))?.as_bytes(),
        )?;
    }

    let mut outcome = Outcome::default();
    for (local_base, mirror_base) in MAPPINGS {
        let mut items = BTreeSet::new();
        items.extend(list_files(&disk(root, local_base)));
        items.extend(list_files(&mirror_root.join(mirror_base)));
        let ledger_prefix = format!("{mirror_base}/");
        items.extend(ledger.files.keys().filter_map(|key| {
            if key == mirror_base {
                Some(String::new())
            } else {
                key.strip_prefix(&ledger_prefix).map(str::to_owned)
            }
        }));
        for rest in items {
            let local_rel = join_rel(local_base, &rest);
            let mirror_rel = join_rel(mirror_base, &rest);
            reconcile_one(root, &local_rel, &mirror_rel, &mut ledger, &mut outcome)
                .with_context(|| format!("cannot sync {local_rel}"))?;
        }
    }
    ledger.save(root)?;
    Ok(outcome)
}

fn reconcile_one(
    root: &Path,
    local_rel: &str,
    mirror_rel: &str,
    ledger: &mut Ledger,
    outcome: &mut Outcome,
) -> Result<()> {
    let local_path = disk(root, local_rel);
    let mirror_path = root.join(MIRROR_DIR).join(mirror_rel);
    let local = read(&local_path);
    let mirror = read(&mirror_path);
    let (l, m) = (local.as_deref().map(hash), mirror.as_deref().map(hash));
    let b = ledger.files.get(mirror_rel).cloned();

    let settle = |ledger: &mut Ledger, agreed: Option<&[u8]>| match agreed {
        Some(bytes) => {
            ledger.files.insert(mirror_rel.to_owned(), hash(bytes));
            if mergeable(mirror_rel) {
                let bp = base_path(root, mirror_rel);
                if read(&bp).as_deref() != Some(bytes) {
                    let _ = write(&bp, bytes);
                }
            }
        }
        None => {
            ledger.files.remove(mirror_rel);
            let _ = fs::remove_file(base_path(root, mirror_rel));
        }
    };

    if l == m {
        settle(ledger, local.as_deref());
        return Ok(());
    }
    let local_changed = b.is_none() || l != b;
    let mirror_changed = b.is_none() || m != b;

    if b.is_some() && !local_changed {
        // Only the mirror changed: apply it here.
        if let Some(old) = &local {
            keep_in_trash(root, local_rel, old);
        }
        match &mirror {
            Some(bytes) => write(&local_path, bytes)?,
            None => {
                let _ = fs::remove_file(&local_path);
            }
        }
        outcome.imported += 1;
        settle(ledger, mirror.as_deref());
        return Ok(());
    }
    if b.is_some() && !mirror_changed {
        // Only this device changed: publish it.
        match &local {
            Some(bytes) => {
                write(&mirror_path, bytes)?;
                // Keep the source's modification time so the engine's quiet period reflects
                // when the user last changed it, not when it was copied.
                if let Ok(modified) = fs::metadata(&local_path).and_then(|m| m.modified()) {
                    let _ = fs::File::options()
                        .write(true)
                        .open(&mirror_path)
                        .and_then(|f| f.set_modified(modified));
                }
            }
            None => {
                let _ = fs::remove_file(&mirror_path);
            }
        }
        outcome.exported += 1;
        settle(ledger, local.as_deref());
        return Ok(());
    }

    // Both sides changed (or first sync with different content on each side).
    let merged = match (&local, &mirror) {
        (Some(only), None) | (None, Some(only)) => only.clone(), // edit beats delete
        (Some(local_bytes), Some(mirror_bytes)) => {
            let base = read(&base_path(root, mirror_rel));
            match merge_bytes(mirror_rel, base.as_deref(), local_bytes, mirror_bytes) {
                Some(merged) => {
                    outcome.merged += 1;
                    merged
                }
                None => {
                    // Not mergeable: the mirror (already shared) keeps the name; this device's
                    // version is published next to it so nothing is lost.
                    let copy = conflict_sibling(&mirror_path);
                    write(&copy, local_bytes)?;
                    outcome.kept_both += 1;
                    mirror_bytes.clone()
                }
            }
        }
        (None, None) => {
            settle(ledger, None);
            return Ok(());
        }
    };
    if local.as_deref() != Some(&merged[..]) {
        if let Some(old) = &local {
            keep_in_trash(root, local_rel, old);
        }
        write(&local_path, &merged)?;
        outcome.imported += 1;
    }
    if mirror.as_deref() != Some(&merged[..]) {
        write(&mirror_path, &merged)?;
        outcome.exported += 1;
    }
    settle(ledger, Some(&merged));
    Ok(())
}

/// "name (conflict 2026-10-19 2301).ext" next to [path], first free name.
fn conflict_sibling(path: &Path) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let label = chrono::Local::now().format("%Y-%m-%d %H%M");
    let parent = path.parent().map(Path::to_path_buf).unwrap_or_default();
    for n in 1..1000 {
        let suffix = if n == 1 {
            String::new()
        } else {
            format!(" {n}")
        };
        let candidate = parent.join(format!("{stem} (conflict {label}{suffix}){ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    parent.join(format!(
        "{stem} (conflict {}){ext}",
        crate::paths::random_base36(6)
    ))
}

// ------------------------------------------------------------------------------- merging

mod mcb;

#[derive(Clone, Copy)]
enum Format {
    /// `agenda/agenda.json`: records with `id` / `updated_at` in named collections.
    Agenda,
    /// `.mochi/ai-sessions/index.json`: session metadata and projects.
    AiIndex,
    /// `.mochi/ai-sessions/sessions/<id>.json`: one conversation.
    AiConversation,
    /// `.mochi/favorites.json`: an ordered list of paths.
    Favorites,
    /// Any `*.mcb` multi-dimensional base table document.
    McbBase,
}

fn format_of(rel: &str) -> Option<Format> {
    match rel {
        "agenda/agenda.json" => Some(Format::Agenda),
        "ai-sessions/index.json" => Some(Format::AiIndex),
        "favorites.json" => Some(Format::Favorites),
        _ if rel.starts_with("ai-sessions/sessions/")
            && rel.ends_with(".json")
            && !rel[21..].contains('/') =>
        {
            Some(Format::AiConversation)
        }
        _ if mcb::is_mcb_path(rel) => Some(Format::McbBase),
        _ => None,
    }
}

fn mergeable(rel: &str) -> bool {
    format_of(rel).is_some()
}

/// Whether the engine conflict or synced snapshot for a workspace-relative path is handled
/// here: the agenda file, any `.mcb` base table, or a mergeable file inside the mirror.
pub fn is_mergeable_path(workspace_rel: &str) -> bool {
    workspace_rel == "agenda/agenda.json"
        || (!workspace_rel.starts_with(".mochi/") && mcb::is_mcb_path(workspace_rel))
        || workspace_rel
            .strip_prefix(MIRROR_DIR)
            .and_then(|rest| rest.strip_prefix('/'))
            .is_some_and(mergeable)
}

fn merge_bytes(rel: &str, base: Option<&[u8]>, local: &[u8], remote: &[u8]) -> Option<Vec<u8>> {
    let format = format_of(rel)?;
    if local.len() as u64 > MAX_MERGE_BYTES || remote.len() as u64 > MAX_MERGE_BYTES {
        return None;
    }
    if matches!(format, Format::McbBase) {
        return mcb::merge_mcb_bytes(base, local, remote);
    }
    let parse = |bytes: &[u8]| {
        serde_json::from_slice::<Value>(bytes)
            .ok()
            .filter(Value::is_object)
    };
    let local = parse(local)?;
    let remote = parse(remote)?;
    let base = base.and_then(parse);
    let merged = match format {
        Format::Agenda => merge_agenda(base.as_ref(), &local, &remote),
        Format::AiIndex => merge_ai_index(base.as_ref(), &local, &remote),
        Format::AiConversation => merge_conversation(base.as_ref(), &local, &remote),
        Format::Favorites => merge_favorites(base.as_ref(), &local, &remote),
        Format::McbBase => unreachable!(),
    };
    let mut text = serde_json::to_string_pretty(&merged).ok()?;
    if matches!(format, Format::Agenda | Format::Favorites) {
        text.push('\n');
    }
    Some(text.into_bytes())
}

const MAX_FUTURE_SKEW_SECS: i64 = 10 * 60;
const EPOCH_MS_THRESHOLD: i64 = 1_000_000_000_000;

fn now_ms() -> i64 {
    crate::jstime::system_time_millis(SystemTime::now()).unwrap_or(0)
}

fn is_implausibly_future_ms(ms: i64) -> bool {
    ms >= EPOCH_MS_THRESHOLD && ms > now_ms() + MAX_FUTURE_SKEW_SECS * 1000
}

fn clamp_ms_now(ms: i64) -> i64 {
    if is_implausibly_future_ms(ms) {
        now_ms()
    } else {
        ms
    }
}

pub(super) fn is_implausibly_future_iso(raw: &str) -> bool {
    let b = raw.as_bytes();
    let looks_iso_date = b.len() >= 10
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[4] == b'-'
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[7] == b'-'
        && b[8..10].iter().all(u8::is_ascii_digit);
    if !looks_iso_date {
        return false;
    }
    if let Some(dt) = crate::jstime::try_parse(raw) {
        return dt.with_timezone(&chrono::Utc)
            > chrono::Utc::now() + chrono::Duration::seconds(MAX_FUTURE_SKEW_SECS);
    }
    let limit = (chrono::Local::now() + chrono::Duration::seconds(MAX_FUTURE_SKEW_SECS))
        .format("%Y-%m-%dT%H:%M:%S")
        .to_string();
    let normalized: String = raw
        .char_indices()
        .map(|(i, c)| if i == 10 && c == ' ' { 'T' } else { c })
        .collect();
    let prefix_len = limit.len().min(normalized.len());
    normalized.as_str() > &limit[..prefix_len]
}

pub(super) fn clamp_iso_now(raw: &str) -> String {
    if !is_implausibly_future_iso(raw) {
        return raw.to_owned();
    }
    if crate::jstime::try_parse(raw).is_some() {
        return chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    }
    let use_space = raw.as_bytes().get(10) == Some(&b' ');
    let fmt = if use_space {
        "%Y-%m-%d %H:%M:%S"
    } else {
        "%Y-%m-%dT%H:%M:%S"
    };
    let now_str = chrono::Local::now().format(fmt).to_string();
    let target_len = raw.len().clamp(10, now_str.len());
    now_str[..target_len].to_owned()
}

fn record_is_future(record: &Value, key: &str) -> bool {
    match record.get(key) {
        Some(Value::String(s)) => is_implausibly_future_iso(s),
        Some(Value::Number(n)) => n.as_i64().is_some_and(is_implausibly_future_ms),
        _ => false,
    }
}

fn heal_record_time(record: &Value, key: &str) -> Value {
    if !record_is_future(record, key) {
        return record.clone();
    }
    let mut cloned = record.clone();
    if let Some(obj) = cloned.as_object_mut() {
        match obj.get(key).cloned() {
            Some(Value::String(s)) => {
                obj.insert(key.to_owned(), Value::String(clamp_iso_now(&s)));
            }
            Some(Value::Number(n)) => {
                if let Some(ms) = n.as_i64() {
                    obj.insert(key.to_owned(), json!(clamp_ms_now(ms)));
                }
            }
            _ => {}
        }
    }
    cloned
}

fn time_of(record: &Value, key: &str) -> String {
    match record.get(key) {
        Some(Value::String(text)) => text.clone(),
        // Millisecond timestamps, padded so they compare as text.
        Some(Value::Number(number)) => format!("{:020}", number.as_i64().unwrap_or(0)),
        _ => String::new(),
    }
}

/// Three-way merge of an array of records keyed by `id_key`. Order follows the remote array,
/// then records only this device has.
fn merge_records(
    base: Option<&Value>,
    local: Option<&Value>,
    remote: Option<&Value>,
    id_key: &str,
    time_key: &str,
) -> Value {
    let index = |value: Option<&Value>| -> (Vec<String>, HashMap<String, Value>) {
        let mut order = Vec::new();
        let mut map = HashMap::new();
        for record in value.and_then(Value::as_array).into_iter().flatten() {
            let Some(id) = record.get(id_key).and_then(Value::as_str) else {
                continue;
            };
            if map.insert(id.to_owned(), record.clone()).is_none() {
                order.push(id.to_owned());
            }
        }
        (order, map)
    };
    let has_base = base.is_some();
    let (_, base_map) = index(base);
    let (local_order, local) = index(local);
    let (remote_order, remote) = index(remote);
    let mut order = remote_order;
    order.extend(
        local_order
            .into_iter()
            .filter(|id| !remote.contains_key(id)),
    );
    let mut out = Vec::new();
    for id in order {
        let (b, l, r) = (base_map.get(&id), local.get(&id), remote.get(&id));
        let chosen: Option<Value> = if l == r {
            l.cloned()
        } else if has_base && b == l {
            r.cloned()
        } else if has_base && b == r {
            l.cloned()
        } else {
            match (l, r) {
                (Some(l), Some(r)) => {
                    let lt = time_of(l, time_key);
                    let rt = time_of(r, time_key);
                    let lf = record_is_future(l, time_key);
                    let rf = record_is_future(r, time_key);
                    let picked = if lf && !rf && !rt.is_empty() {
                        r
                    } else if (rf && !lf && !lt.is_empty()) || lt > rt {
                        l
                    } else {
                        r
                    };
                    Some(heal_record_time(picked, time_key))
                }
                // Edited on one side, deleted on the other — or a new record without a base.
                (Some(only), None) | (None, Some(only)) => {
                    if has_base && b.is_some() && b == Some(only) {
                        None
                    } else {
                        Some(only.clone())
                    }
                }
                (None, None) => None,
            }
        };
        if let Some(record) = chosen {
            out.push(record);
        }
    }
    Value::Array(out)
}

/// Fields other than the merged collections: take the side that changed, else the remote.
fn merge_scalars(
    base: Option<&Value>,
    local: &Value,
    remote: &Value,
    skip: &[&str],
) -> Map<String, Value> {
    let mut out = remote.as_object().cloned().unwrap_or_default();
    for (key, value) in local.as_object().into_iter().flatten() {
        if skip.contains(&key.as_str()) {
            continue;
        }
        let base_value = base.and_then(|b| b.get(key));
        let remote_value = remote.get(key);
        if remote_value.is_none()
            || (base.is_some() && base_value == remote_value && Some(value) != base_value)
        {
            out.insert(key.clone(), value.clone());
        }
    }
    out
}

const AGENDA_COLLECTIONS: &[&str] = &[
    "wishes", "goals", "tasks", "entries", "routines", "projects",
];

fn merge_agenda(base: Option<&Value>, local: &Value, remote: &Value) -> Value {
    let mut out = merge_scalars(
        base,
        local,
        remote,
        &[AGENDA_COLLECTIONS, &["occurrence_backlog", "version"]].concat(),
    );
    for collection in AGENDA_COLLECTIONS {
        out.insert(
            (*collection).into(),
            merge_records(
                base.map(|b| b.get(*collection).unwrap_or(&Value::Null)),
                local.get(*collection),
                remote.get(*collection),
                "id",
                "updated_at",
            ),
        );
    }
    // Backlog entries have no id: keep the union, deduplicated.
    let mut backlog: Vec<Value> = Vec::new();
    for value in [
        remote.get("occurrence_backlog"),
        local.get("occurrence_backlog"),
    ]
    .into_iter()
    .flatten()
    {
        for item in value.as_array().into_iter().flatten() {
            if !backlog.contains(item) {
                backlog.push(item.clone());
            }
        }
    }
    if !backlog.is_empty() {
        out.insert("occurrence_backlog".into(), Value::Array(backlog));
    }
    let version = [local.get("version"), remote.get("version")]
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
        .max();
    if let Some(version) = version {
        out.insert("version".into(), json!(version));
    }
    Value::Object(out)
}

fn merge_ai_index(base: Option<&Value>, local: &Value, remote: &Value) -> Value {
    let mut out = merge_scalars(base, local, remote, &["sessions", "projects"]);
    for (key, time) in [("sessions", "updatedAt"), ("projects", "updatedAt")] {
        out.insert(
            key.into(),
            merge_records(
                base.map(|b| b.get(key).unwrap_or(&Value::Null)),
                local.get(key),
                remote.get(key),
                "id",
                time,
            ),
        );
    }
    Value::Object(out)
}

/// Identity of a message for merging: its id when present, else role + time + content.
fn message_key(message: &Value) -> String {
    if let Some(id) = message.get("id").and_then(Value::as_str) {
        return format!("id:{id}");
    }
    format!(
        "{}|{}|{}",
        message.get("role").and_then(Value::as_str).unwrap_or(""),
        message
            .get("timestamp")
            .and_then(Value::as_i64)
            .unwrap_or(0),
        hash(
            message
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or("")
                .as_bytes()
        )
    )
}

/// Conversations mostly grow at the end. Messages present in the base keep the remote
/// version; messages added on either side are interleaved by time; messages deleted on one
/// side (and unchanged on the other) stay deleted.
fn merge_conversation(base: Option<&Value>, local: &Value, remote: &Value) -> Value {
    let messages = |value: Option<&Value>| {
        value
            .and_then(|v| v.get("messages"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let (base_messages, local_messages, remote_messages) = (
        messages(base),
        messages(Some(local)),
        messages(Some(remote)),
    );
    let base_keys: BTreeSet<String> = base_messages.iter().map(message_key).collect();
    let local_keys: BTreeSet<String> = local_messages.iter().map(message_key).collect();
    let remote_keys: BTreeSet<String> = remote_messages.iter().map(message_key).collect();
    let mut merged: Vec<Value> = Vec::new();
    let mut seen = BTreeSet::new();
    for message in &remote_messages {
        let key = message_key(message);
        // Deleted on this device since the last sync, untouched remotely.
        if base.is_some() && base_keys.contains(&key) && !local_keys.contains(&key) {
            continue;
        }
        if seen.insert(key) {
            merged.push(message.clone());
        }
    }
    for message in &local_messages {
        let key = message_key(message);
        if seen.contains(&key)
            || (base.is_some() && base_keys.contains(&key) && !remote_keys.contains(&key))
        {
            continue;
        }
        seen.insert(key);
        let at = message
            .get("timestamp")
            .and_then(Value::as_i64)
            .unwrap_or(i64::MAX);
        let position = merged
            .iter()
            .rposition(|m| m.get("timestamp").and_then(Value::as_i64).unwrap_or(0) <= at)
            .map_or(0, |i| i + 1);
        merged.insert(position, message.clone());
    }
    let mut out = merge_scalars(base, local, remote, &["messages", "updatedAt"]);
    out.insert("messages".into(), Value::Array(merged));
    let updated = [local.get("updatedAt"), remote.get("updatedAt")]
        .into_iter()
        .flatten()
        .filter_map(Value::as_i64)
        .map(clamp_ms_now)
        .max();
    if let Some(updated) = updated {
        out.insert("updatedAt".into(), json!(updated));
    }
    Value::Object(out)
}

fn merge_favorites(base: Option<&Value>, local: &Value, remote: &Value) -> Value {
    let paths = |value: Option<&Value>| -> Vec<String> {
        value
            .and_then(|v| v.get("paths"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|p| p.as_str().map(str::to_owned))
            .collect()
    };
    let (base_paths, local_paths, remote_paths) =
        (paths(base), paths(Some(local)), paths(Some(remote)));
    let has_base = base.is_some();
    let removed = |path: &String, other: &[String]| {
        has_base && base_paths.contains(path) && !other.contains(path)
    };
    let mut out: Vec<String> = Vec::new();
    for path in remote_paths.iter().chain(local_paths.iter()) {
        if out.contains(path) || removed(path, &local_paths) || removed(path, &remote_paths) {
            continue;
        }
        out.push(path.clone());
    }
    let mut merged = merge_scalars(base, local, remote, &["paths"]);
    merged.insert("paths".into(), json!(out));
    Value::Object(merged)
}

// ------------------------------------------------------------------------- engine conflicts

/// 合并同步引擎为 `path` 报告的冲突（冲突副本位于 `copy`，均为 `/` 分隔的工作区相对路径）。
/// 若两份版本已合并写入 `path` 并移除副本则返回 `Ok(true)`；否则返回 `Ok(false)` 并保留双份文件。
pub fn merge_conflict(root: &Path, path: &str, copy: &str) -> Result<bool> {
    if !is_mergeable_path(path) {
        return Ok(false);
    }
    let mirror_sub = path
        .strip_prefix(MIRROR_DIR)
        .and_then(|rest| rest.strip_prefix('/'));
    let rel = mirror_sub.unwrap_or(path);
    let (path_disk, copy_disk) = (disk(root, path), disk(root, copy));
    let (Some(remote), Some(local)) = (read(&path_disk), read(&copy_disk)) else {
        return Ok(false);
    };
    let base = read(&synced_path(root, path))
        .or_else(|| mirror_sub.and_then(|mrel| read(&base_path(root, mrel))));
    let Some(merged) = merge_bytes(rel, base.as_deref(), &local, &remote) else {
        return Ok(false);
    };
    // The agenda store may be writing right now; merge under its lock.
    let commit = || -> Result<()> {
        anyhow::ensure!(
            read(&path_disk).as_deref() == Some(&remote[..]),
            "changed while merging"
        );
        write(&path_disk, &merged)?;
        keep_in_trash(root, copy, &local);
        fs::remove_file(&copy_disk).with_context(|| format!("cannot remove {copy}"))?;
        Ok(())
    };
    if rel == "agenda/agenda.json" {
        crate::agenda::with_write_lock(commit)?
    } else {
        commit()?
    }
    Ok(true)
}

/// Records the current content of each workspace-relative path as the version on the
/// server. Call it after an engine run only for paths whose file on disk still matches the
/// engine's last synced revision; [merge_conflict] then merges against it.
pub fn remember_synced<'a>(root: &Path, paths: impl IntoIterator<Item = &'a str>) {
    for path in paths {
        if !is_mergeable_path(path) {
            continue;
        }
        let Some(bytes) = read(&disk(root, path)) else {
            continue;
        };
        let sp = synced_path(root, path);
        if let Some(mrel) = path
            .strip_prefix(MIRROR_DIR)
            .and_then(|rest| rest.strip_prefix('/'))
        {
            if read(&base_path(root, mrel)).as_deref() == Some(bytes.as_slice()) {
                let _ = fs::remove_file(&sp);
                continue;
            }
        }
        if read(&sp).as_deref() != Some(bytes.as_slice()) {
            let _ = write(&sp, &bytes);
        }
    }
}

#[cfg(test)]
mod tests;
