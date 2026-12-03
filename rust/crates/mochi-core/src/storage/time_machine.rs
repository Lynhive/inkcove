//! 四合一时光机统一时间线：融合独立恢复快照、Git 提交、AI 修改前备份与云同步冲突/回收站。

use crate::paths::strip_verbatim_prefix as strip_verbatim;
use crate::paths::{self, to_forward_slashes};

use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{ensure, Context, Result};
use chrono::{Local, NaiveDateTime, TimeZone};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};

use crate::document_backup::DocumentBackupService;
use crate::git::GitService;
use crate::recovery::{RecoveryReason, RecoveryService, RecoverySettings};

const MAX_TRASH_FILE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_READ_TEXT_BYTES: u64 = 32 * 1024 * 1024;
const TRASH_RETENTION_DAYS: i64 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TimelineSource {
    Recovery,
    Git,
    AiBackup,
    ConflictTrash,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TimelineFilter {
    #[default]
    All,
    Recovery,
    Git,
    AiBackup,
    ConflictTrash,
}

impl TimelineFilter {
    pub fn matches(self, source: TimelineSource) -> bool {
        match self {
            Self::All => true,
            Self::Recovery => source == TimelineSource::Recovery,
            Self::Git => source == TimelineSource::Git,
            Self::AiBackup => source == TimelineSource::AiBackup,
            Self::ConflictTrash => source == TimelineSource::ConflictTrash,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryLocator {
    Recovery {
        id: i64,
    },
    Git {
        oid: String,
        rel_path: String,
    },
    AiBackup {
        id: String,
    },
    ConflictCopy {
        conflict_id: Option<i64>,
        copy_path: PathBuf,
    },
    TrashFile {
        trash_path: PathBuf,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimelineEntry {
    pub uid: String,
    pub source: TimelineSource,
    pub badge: String,
    pub title: String,
    pub subtitle: String,
    pub target_path: PathBuf,
    pub rel_path: String,
    pub timestamp_ms: i64,
    pub bytes: Option<u64>,
    pub is_key_node: bool,
    pub locator: EntryLocator,
}

/// 删除工作区内文件或文件夹前，将不大于 32 MiB 的常规文件归档至 `<workspace>/.mochi/trash/<batch>/<rel>`，
/// 并顺带清理超过 30 天的历史批次。
pub fn archive_to_workspace_trash(workspace: &Path, target: &Path) -> Result<Option<PathBuf>> {
    let Ok(ws_canon) = workspace.canonicalize() else {
        return Ok(None);
    };
    let Ok(meta) = fs::symlink_metadata(target) else {
        return Ok(None);
    };
    if !ws_canon.is_dir() || meta.file_type().is_symlink() {
        return Ok(None);
    }
    let Ok(target_canon) = target.canonicalize() else {
        return Ok(None);
    };
    let Ok(rel) = target_canon.strip_prefix(&ws_canon) else {
        return Ok(None);
    };
    if rel.as_os_str().is_empty() || is_internal_rel_path(rel) {
        return Ok(None);
    }

    let trash_root = ws_canon.join(".mochi").join("trash");
    fs::create_dir_all(&trash_root)?;
    prune_old_trash_batches(&trash_root);

    let batch_dir = trash_root.join(format!(
        "{}-{}",
        Local::now().format("%Y%m%d-%H%M%S"),
        paths::random_base36(6)
    ));

    if meta.is_file() {
        if meta.len() > MAX_TRASH_FILE_BYTES {
            return Ok(None);
        }
        let dest = batch_dir.join(rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(&target_canon, &dest)?;
        return Ok(Some(strip_verbatim(dest)));
    }
    if meta.is_dir() {
        let mut copied = 0usize;
        archive_dir_recursive(&ws_canon, &target_canon, &batch_dir, &mut copied)?;
        if copied > 0 {
            return Ok(Some(strip_verbatim(batch_dir.join(rel))));
        }
    }
    Ok(None)
}

fn archive_dir_recursive(
    ws_canon: &Path,
    dir: &Path,
    batch_dir: &Path,
    copied: &mut usize,
) -> Result<()> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let Ok(rel) = path.strip_prefix(ws_canon) else {
            continue;
        };
        if is_internal_rel_path(rel) {
            continue;
        }
        if meta.is_dir() {
            archive_dir_recursive(ws_canon, &path, batch_dir, copied)?;
        } else if meta.is_file() && meta.len() <= MAX_TRASH_FILE_BYTES {
            let dest = batch_dir.join(rel);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)?;
            }
            if fs::copy(&path, &dest).is_ok() {
                *copied += 1;
            }
        }
    }
    Ok(())
}

fn prune_old_trash_batches(trash_root: &Path) {
    let cutoff = (Local::now() - chrono::Duration::days(TRASH_RETENTION_DAYS))
        .format("%Y%m%d")
        .to_string();
    let Ok(entries) = fs::read_dir(trash_root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink()) {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name
                .get(..8)
                .is_some_and(|p| p.bytes().all(|b| b.is_ascii_digit()) && p < cutoff.as_str())
            {
                let _ = fs::remove_dir_all(&path);
            }
        }
    }
}

/// 聚合四类历史来源并按时间戳降序合并返回。
pub fn load_timeline(
    workspace: Option<&Path>,
    active_doc: Option<&Path>,
    workspace_scope: bool,
    recovery_settings: RecoverySettings,
    git_enabled: bool,
    hidden_uids: &HashSet<String>,
    limit: usize,
) -> Result<Vec<TimelineEntry>> {
    let _ = recovery_settings;
    if limit == 0 {
        return Ok(Vec::new());
    }

    let ws_opt = workspace
        .map(|w| strip_verbatim(w.canonicalize().unwrap_or_else(|_| w.to_path_buf())))
        .or_else(|| active_doc.and_then(infer_workspace_from_path));
    let doc_clean = active_doc.map(|d| resolve_clean_path(d, ws_opt.as_deref()));

    let Some(ws) = ws_opt.as_deref() else {
        return Ok(Vec::new());
    };

    let mut entries = Vec::new();
    collect_recovery_entries(
        ws,
        doc_clean.as_deref(),
        workspace_scope,
        limit,
        &mut entries,
    );
    if git_enabled {
        collect_git_entries(
            ws,
            doc_clean.as_deref(),
            workspace_scope,
            limit,
            &mut entries,
        );
    }
    collect_ai_backup_entries(
        ws,
        doc_clean.as_deref(),
        workspace_scope,
        limit,
        &mut entries,
    );
    collect_conflict_and_trash_entries(
        ws,
        doc_clean.as_deref(),
        workspace_scope,
        limit,
        &mut entries,
    );

    entries.retain(|e| !hidden_uids.contains(&e.uid));
    entries.sort_by(|a, b| {
        b.timestamp_ms
            .cmp(&a.timestamp_ms)
            .then_with(|| a.uid.cmp(&b.uid))
    });
    entries.truncate(limit);
    Ok(entries)
}

/// 读取任意时间线条目对应的 UTF-8 历史文本。
pub fn read_entry_text(
    workspace: Option<&Path>,
    recovery_settings: RecoverySettings,
    entry: &TimelineEntry,
) -> Result<String> {
    let _ = recovery_settings;
    match &entry.locator {
        EntryLocator::Recovery { id } => {
            let ws = require_workspace(workspace, &entry.target_path)?;
            RecoveryService::new(&ws)?.read_text(*id)
        }
        EntryLocator::Git { oid, rel_path } => {
            let ws = require_workspace(workspace, &entry.target_path)?;
            ensure!(
                !rel_path.trim().is_empty(),
                "该 Git 提交没有关联具体文档路径"
            );
            let svc = GitService::new(&ws);
            match svc.file_at_commit(oid, rel_path) {
                Ok(text) => Ok(text),
                Err(err) => {
                    let repo = git2::Repository::open(paths::git_dir(&ws))?;
                    let commit = repo.find_commit(git2::Oid::from_str(oid)?)?;
                    if commit.tree()?.get_path(Path::new(rel_path)).is_err() {
                        Ok(String::new())
                    } else {
                        Err(err)
                    }
                }
            }
        }
        EntryLocator::AiBackup { id } => {
            let ws = require_workspace(workspace, &entry.target_path)?;
            Ok(DocumentBackupService::new(&ws)?.read_text_by_id(id)?.1)
        }
        EntryLocator::ConflictCopy { copy_path, .. } => read_bounded_utf8_file(copy_path),
        EntryLocator::TrashFile { trash_path } => read_bounded_utf8_file(trash_path),
    }
}

/// 删除单条时间线记录（`Git` 提交返回 `Ok(false)`，由调用方软隐藏）。
pub fn delete_entry(
    workspace: Option<&Path>,
    recovery_settings: RecoverySettings,
    entry: &TimelineEntry,
) -> Result<bool> {
    let _ = recovery_settings;
    match &entry.locator {
        EntryLocator::Recovery { id } => {
            let ws = require_workspace(workspace, &entry.target_path)?;
            if !ws.join(".mochi").join("recovery.sqlite3").is_file() {
                return Ok(false);
            }
            RecoveryService::new(&ws)?.remove(*id)
        }
        EntryLocator::AiBackup { id } => {
            let ws = require_workspace(workspace, &entry.target_path)?;
            DocumentBackupService::new(&ws)?.remove_by_id(id)
        }
        EntryLocator::TrashFile { trash_path } => {
            if let Ok(ws) = require_workspace(workspace, &entry.target_path) {
                let trash_clean = resolve_clean_path(trash_path, Some(&ws));
                ensure!(
                    paths::path_is_within(&ws.join(".mochi").join("trash"), &trash_clean)
                        || paths::path_is_within(
                            &ws.join(".mochi").join("sync").join("trash"),
                            &trash_clean
                        ),
                    "拒绝删除回收站目录之外的文件"
                );
            }
            match fs::remove_file(trash_path) {
                Ok(()) => {
                    prune_empty_trash_parents(trash_path);
                    Ok(true)
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
                Err(err) => Err(err.into()),
            }
        }
        EntryLocator::ConflictCopy {
            conflict_id,
            copy_path,
        } => {
            let mut removed = match fs::remove_file(copy_path) {
                Ok(()) => true,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
                Err(err) => return Err(err.into()),
            };
            if let Some(cid) = conflict_id {
                if let Ok(ws) = require_workspace(workspace, &entry.target_path) {
                    let sync_db = ws.join(".mochi").join("sync").join("state.sqlite3");
                    if sync_db.is_file() {
                        if let Ok(conn) = Connection::open(&sync_db) {
                            let _ = conn.busy_timeout(Duration::from_secs(2));
                            removed |= conn
                                .execute("DELETE FROM conflicts WHERE id = ?1", [cid])
                                .is_ok_and(|n| n > 0);
                        }
                    }
                }
            }
            Ok(removed)
        }
        EntryLocator::Git { .. } => Ok(false),
    }
}

fn collect_recovery_entries(
    ws: &Path,
    active_doc: Option<&Path>,
    workspace_scope: bool,
    limit: usize,
    out: &mut Vec<TimelineEntry>,
) {
    if !ws.join(".mochi").join("recovery.sqlite3").is_file() {
        return;
    }
    let Ok(svc) = RecoveryService::new(ws) else {
        return;
    };
    let Ok(snapshots) = (match (workspace_scope, active_doc) {
        (false, Some(doc)) => svc.history(doc, limit),
        _ => svc.list_all(limit),
    }) else {
        return;
    };

    for snap in snapshots {
        let target_path = svc
            .resolve_snapshot_path(&snap.path)
            .map(strip_verbatim)
            .unwrap_or_else(|| ws.join(&snap.path));
        let rel_path = compute_rel_display(ws, &target_path, &snap.path);
        let is_key_node = matches!(
            snap.reason,
            RecoveryReason::Manual | RecoveryReason::BeforeRestore | RecoveryReason::SaveFailed
        );
        out.push(TimelineEntry {
            uid: format!("rec:{}", snap.id),
            source: TimelineSource::Recovery,
            badge: snap.reason.label().to_owned(),
            title: file_label(&rel_path),
            subtitle: format!("{rel_path} · {}", format_size(snap.bytes)),
            target_path,
            rel_path,
            timestamp_ms: snap.timestamp_ms,
            bytes: Some(snap.bytes),
            is_key_node,
            locator: EntryLocator::Recovery { id: snap.id },
        });
    }
}

fn collect_git_entries(
    ws: &Path,
    active_doc: Option<&Path>,
    workspace_scope: bool,
    limit: usize,
    out: &mut Vec<TimelineEntry>,
) {
    let git_dir = paths::git_dir(ws);
    if !git_dir.is_dir() {
        return;
    }
    let svc = GitService::new(ws);
    if !svc.is_valid() {
        return;
    }

    let badge = mochi_i18n::text("core.time_machine.git").to_owned();
    let doc_rel = active_doc.and_then(|doc| rel_within_workspace(ws, doc));

    if !workspace_scope {
        let Some(rel) = doc_rel else {
            return;
        };
        let Ok(commits) = svc.get_history_filtered(limit, Some(&rel), None) else {
            return;
        };
        let target_path = ws.join(Path::new(&rel));
        for c in commits {
            let headline = c
                .message
                .lines()
                .next()
                .unwrap_or(&c.short_oid)
                .trim()
                .to_owned();
            let subtitle = if c.author_name.is_empty() {
                format!("{} · {rel}", c.short_oid)
            } else {
                format!("{} · {} · {rel}", c.short_oid, c.author_name)
            };
            out.push(TimelineEntry {
                uid: format!("git:{}:{rel}", c.oid),
                source: TimelineSource::Git,
                badge: badge.clone(),
                title: headline,
                subtitle,
                target_path: target_path.clone(),
                rel_path: rel.clone(),
                timestamp_ms: c.timestamp_ms,
                bytes: None,
                is_key_node: c.is_key_node,
                locator: EntryLocator::Git {
                    oid: c.oid,
                    rel_path: rel.clone(),
                },
            });
        }
        return;
    }

    let Ok(commits) = svc.get_history(limit) else {
        return;
    };
    let repo = git2::Repository::open(&git_dir).ok();
    for c in commits {
        let rel = repo
            .as_ref()
            .and_then(|r| first_changed_path_in_commit(r, &c.oid, doc_rel.as_deref()))
            .or_else(|| doc_rel.clone())
            .unwrap_or_default();
        let target_path = if rel.is_empty() {
            ws.to_path_buf()
        } else {
            ws.join(&rel)
        };
        let headline = c
            .message
            .lines()
            .next()
            .unwrap_or(&c.short_oid)
            .trim()
            .to_owned();
        let subtitle = if rel.is_empty() {
            c.short_oid.clone()
        } else {
            format!("{} · {rel}", c.short_oid)
        };
        out.push(TimelineEntry {
            uid: format!("git:{}", c.oid),
            source: TimelineSource::Git,
            badge: badge.clone(),
            title: headline,
            subtitle,
            target_path,
            rel_path: rel.clone(),
            timestamp_ms: c.timestamp_ms,
            bytes: None,
            is_key_node: c.is_key_node,
            locator: EntryLocator::Git {
                oid: c.oid,
                rel_path: rel,
            },
        });
    }
}

fn first_changed_path_in_commit(
    repo: &git2::Repository,
    oid_str: &str,
    preferred_rel: Option<&str>,
) -> Option<String> {
    let commit = repo.find_commit(git2::Oid::from_str(oid_str).ok()?).ok()?;
    let tree = commit.tree().ok()?;
    let parent_tree = (commit.parent_count() > 0)
        .then(|| commit.parent(0).ok().and_then(|p| p.tree().ok()))
        .flatten();
    let diff = repo
        .diff_tree_to_tree(parent_tree.as_ref(), Some(&tree), None)
        .ok()?;

    let mut first = None;
    for delta in diff.deltas() {
        let Some(p) = delta.new_file().path().or_else(|| delta.old_file().path()) else {
            continue;
        };
        let rel = to_forward_slashes(&p.to_string_lossy());
        if rel.is_empty() || rel.starts_with(".mochi/") {
            continue;
        }
        if preferred_rel.is_some_and(|pref| rel_eq(&rel, pref)) {
            return Some(rel);
        }
        if first.is_none() {
            first = Some(rel);
        }
    }
    first
}

fn collect_ai_backup_entries(
    ws: &Path,
    active_doc: Option<&Path>,
    workspace_scope: bool,
    limit: usize,
    out: &mut Vec<TimelineEntry>,
) {
    if !ws.join(".mochi").join("document-backups").is_dir() {
        return;
    }
    let Ok(svc) = DocumentBackupService::new(ws) else {
        return;
    };
    let Ok(backups) = (match (workspace_scope, active_doc) {
        (false, Some(doc)) => svc.list_for_rel_or_path(doc),
        _ => svc.list_all(limit),
    }) else {
        return;
    };

    let badge = mochi_i18n::text("core.time_machine.ai_backup").to_owned();
    for b in backups {
        let rel_path = to_forward_slashes(&b.path);
        let target_path = ws.join(Path::new(&rel_path));
        out.push(TimelineEntry {
            uid: format!("ai:{}", b.id),
            source: TimelineSource::AiBackup,
            badge: badge.clone(),
            title: file_label(&rel_path),
            subtitle: format!("{rel_path} · {}", format_size(b.bytes)),
            target_path,
            rel_path,
            timestamp_ms: i64::try_from(b.timestamp_ms).unwrap_or(i64::MAX),
            bytes: Some(b.bytes),
            is_key_node: true,
            locator: EntryLocator::AiBackup { id: b.id },
        });
    }
}

fn collect_conflict_and_trash_entries(
    ws: &Path,
    active_doc: Option<&Path>,
    workspace_scope: bool,
    limit: usize,
    out: &mut Vec<TimelineEntry>,
) {
    let mut seen_copies: HashSet<String> = HashSet::new();

    // 4a) 云同步状态库 conflicts 表
    let sync_db = ws.join(".mochi").join("sync").join("state.sqlite3");
    if sync_db.is_file() {
        if let Ok(conn) = Connection::open_with_flags(
            &sync_db,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        ) {
            let _ = conn.busy_timeout(Duration::from_secs(2));
            let sql_limit = i64::try_from(limit).unwrap_or(i64::MAX);
            if let Ok(mut stmt) = conn.prepare(
                "SELECT id, created_ms, path, copy_path, reason FROM conflicts
                 ORDER BY created_ms DESC, id DESC LIMIT ?1",
            ) {
                if let Ok(rows) = stmt.query_map([sql_limit], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                    ))
                }) {
                    let badge = mochi_i18n::text("core.time_machine.sync_conflict").to_owned();
                    for (id, created_ms, orig_rel, copy_rel, reason) in rows.flatten() {
                        if has_parent_dir_component(Path::new(&copy_rel))
                            || has_parent_dir_component(Path::new(&orig_rel))
                        {
                            continue;
                        }
                        let copy_abs = strip_verbatim(ws.join(&copy_rel));
                        if !copy_abs.is_file() {
                            continue;
                        }
                        seen_copies.insert(path_dedup_key(&copy_abs));
                        let target_path = strip_verbatim(ws.join(&orig_rel));
                        if !workspace_scope
                            && active_doc.is_some_and(|doc| {
                                !paths::paths_equal(&target_path, doc)
                                    && !paths::paths_equal(&copy_abs, doc)
                            })
                        {
                            continue;
                        }
                        let rel_path = to_forward_slashes(&orig_rel);
                        let copy_name = copy_abs
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| to_forward_slashes(&copy_rel));
                        let subtitle = if reason.trim().is_empty() {
                            rel_path.clone()
                        } else {
                            format!("{rel_path} · {reason}")
                        };
                        out.push(TimelineEntry {
                            uid: format!("conflict:{id}"),
                            source: TimelineSource::ConflictTrash,
                            badge: badge.clone(),
                            title: copy_name,
                            subtitle,
                            target_path,
                            rel_path,
                            timestamp_ms: created_ms,
                            bytes: fs::metadata(&copy_abs).ok().map(|m| m.len()),
                            is_key_node: true,
                            locator: EntryLocator::ConflictCopy {
                                conflict_id: Some(id),
                                copy_path: copy_abs,
                            },
                        });
                    }
                }
            }
        }
    }

    // 4b) 同级冲突文件扫描
    if workspace_scope || active_doc.is_none() {
        scan_conflict_files_in_dir(ws, ws, true, None, &mut seen_copies, out);
    } else if let Some(doc) = active_doc {
        if let Some(parent) = doc
            .parent()
            .filter(|p| p.is_dir() && paths::path_is_within(ws, p))
        {
            scan_conflict_files_in_dir(ws, parent, false, Some(doc), &mut seen_copies, out);
        }
    }

    // 4c) 云同步回收站与工作区本地回收站
    let sync_trash = ws.join(".mochi").join("sync").join("trash");
    if sync_trash.is_dir() {
        scan_trash_batches(
            ws,
            &sync_trash,
            "sync",
            mochi_i18n::text("core.time_machine.sync_trash"),
            active_doc,
            workspace_scope,
            out,
        );
    }
    let ws_trash = ws.join(".mochi").join("trash");
    if ws_trash.is_dir() {
        scan_trash_batches(
            ws,
            &ws_trash,
            "ws",
            mochi_i18n::text("core.time_machine.workspace_trash"),
            active_doc,
            workspace_scope,
            out,
        );
    }
}

fn scan_conflict_files_in_dir(
    ws: &Path,
    dir: &Path,
    recursive: bool,
    filter_doc: Option<&Path>,
    seen: &mut HashSet<String>,
    out: &mut Vec<TimelineEntry>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = strip_verbatim(entry.path());
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            if recursive {
                let n = entry.file_name();
                let s = n.to_string_lossy();
                if !s.eq_ignore_ascii_case(".mochi") && !s.eq_ignore_ascii_case(".git") {
                    scan_conflict_files_in_dir(ws, &path, true, filter_doc, seen, out);
                }
            }
            continue;
        }
        if !meta.is_file() {
            continue;
        }
        let file_name = entry.file_name().to_string_lossy().into_owned();
        let Some((orig_name, is_sync_style)) = parse_conflict_filename(&file_name) else {
            continue;
        };
        if !seen.insert(path_dedup_key(&path)) {
            continue;
        }
        let target_path = path
            .parent()
            .map_or_else(|| path.clone(), |p| p.join(&orig_name));
        if filter_doc.is_some_and(|doc| {
            !paths::paths_equal(&target_path, doc) && !paths::paths_equal(&path, doc)
        }) {
            continue;
        }
        let rel_path = rel_within_workspace(ws, &target_path).unwrap_or(orig_name);
        let copy_rel = rel_within_workspace(ws, &path).unwrap_or_else(|| file_name.clone());
        let badge = mochi_i18n::text(if is_sync_style {
            "core.time_machine.sync_conflict"
        } else {
            "core.time_machine.local_conflict"
        })
        .to_owned();
        out.push(TimelineEntry {
            uid: format!("conflict-file:{copy_rel}"),
            source: TimelineSource::ConflictTrash,
            badge,
            title: file_name,
            subtitle: rel_path.clone(),
            target_path,
            rel_path,
            timestamp_ms: meta.modified().ok().map_or(0, system_time_ms),
            bytes: Some(meta.len()),
            is_key_node: true,
            locator: EntryLocator::ConflictCopy {
                conflict_id: None,
                copy_path: path,
            },
        });
    }
}

fn parse_conflict_filename(file_name: &str) -> Option<(String, bool)> {
    let path = Path::new(file_name);
    let stem = path.file_stem()?.to_str()?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{e}"))
        .unwrap_or_default();

    if let Some(idx) = stem.find(" (conflict ") {
        if stem.ends_with(')') && idx > 0 {
            return Some((format!("{}{ext}", &stem[..idx]), true));
        }
    }
    if let Some(idx) = stem.find("-本地副本") {
        if idx > 0 {
            let tail = stem[idx + "-本地副本".len()..].trim();
            let ok = tail.is_empty()
                || (tail.starts_with('(')
                    && tail.ends_with(')')
                    && tail[1..tail.len() - 1].bytes().all(|b| b.is_ascii_digit()));
            if ok {
                return Some((format!("{}{ext}", &stem[..idx]), false));
            }
        }
    }
    None
}

struct TrashBatchCtx<'a> {
    ws: &'a Path,
    batch_root: &'a Path,
    batch_name: &'a str,
    batch_ts: Option<i64>,
    kind_tag: &'a str,
    badge: &'a str,
    active_doc: Option<&'a Path>,
    workspace_scope: bool,
}

fn scan_trash_batches(
    ws: &Path,
    trash_root: &Path,
    kind_tag: &str,
    badge: &str,
    active_doc: Option<&Path>,
    workspace_scope: bool,
    out: &mut Vec<TimelineEntry>,
) {
    let Ok(batches) = fs::read_dir(trash_root) else {
        return;
    };
    for batch_entry in batches.flatten() {
        let batch_path = strip_verbatim(batch_entry.path());
        if !fs::symlink_metadata(&batch_path)
            .is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
        {
            continue;
        }
        let batch_name = batch_entry.file_name().to_string_lossy().into_owned();
        let ctx = TrashBatchCtx {
            ws,
            batch_root: &batch_path,
            batch_name: &batch_name,
            batch_ts: parse_batch_timestamp_ms(&batch_name),
            kind_tag,
            badge,
            active_doc,
            workspace_scope,
        };
        scan_trash_batch_files(&ctx, &batch_path, out);
    }
}

fn scan_trash_batch_files(ctx: &TrashBatchCtx<'_>, dir: &Path, out: &mut Vec<TimelineEntry>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = strip_verbatim(entry.path());
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            scan_trash_batch_files(ctx, &path, out);
            continue;
        }
        if !meta.is_file() {
            continue;
        }
        let Ok(rel_in_batch) = path.strip_prefix(ctx.batch_root) else {
            continue;
        };
        if rel_in_batch.as_os_str().is_empty() || has_parent_dir_component(rel_in_batch) {
            continue;
        }
        let rel_path = to_forward_slashes(&rel_in_batch.to_string_lossy());
        let target_path = ctx.ws.join(rel_in_batch);
        if !ctx.workspace_scope
            && !ctx
                .active_doc
                .is_some_and(|doc| paths::paths_equal(&target_path, doc))
        {
            continue;
        }
        let timestamp_ms = ctx
            .batch_ts
            .or_else(|| meta.modified().ok().map(system_time_ms))
            .unwrap_or(0);
        out.push(TimelineEntry {
            uid: format!("trash:{}:{}/{rel_path}", ctx.kind_tag, ctx.batch_name),
            source: TimelineSource::ConflictTrash,
            badge: ctx.badge.to_owned(),
            title: file_label(&rel_path),
            subtitle: format!("{rel_path} · {}", format_size(meta.len())),
            target_path,
            rel_path,
            timestamp_ms,
            bytes: Some(meta.len()),
            is_key_node: true,
            locator: EntryLocator::TrashFile { trash_path: path },
        });
    }
}

fn parse_batch_timestamp_ms(batch_name: &str) -> Option<i64> {
    let ndt = NaiveDateTime::parse_from_str(batch_name.get(..15)?, "%Y%m%d-%H%M%S").ok()?;
    Local
        .from_local_datetime(&ndt)
        .earliest()
        .map(|dt| dt.timestamp_millis())
        .or_else(|| Some(ndt.and_utc().timestamp_millis()))
}

fn prune_empty_trash_parents(trash_file: &Path) {
    let mut current = trash_file.parent();
    while let Some(dir) = current {
        let name = dir.file_name().map(|n| n.to_string_lossy().into_owned());
        if matches!(name.as_deref(), Some("trash" | ".mochi") | None)
            || fs::remove_dir(dir).is_err()
        {
            break;
        }
        current = dir.parent();
    }
}

fn read_bounded_utf8_file(path: &Path) -> Result<String> {
    let meta =
        fs::symlink_metadata(path).with_context(|| format!("历史副本不存在 {}", path.display()))?;
    ensure!(
        meta.is_file() && !meta.file_type().is_symlink() && meta.len() <= MAX_READ_TEXT_BYTES,
        "历史副本类型或大小超过限制"
    );
    fs::read_to_string(path).with_context(|| format!("读取历史文本失败 {}", path.display()))
}

fn require_workspace(workspace: Option<&Path>, fallback_target: &Path) -> Result<PathBuf> {
    if let Some(ws) = workspace {
        return Ok(strip_verbatim(
            ws.canonicalize().unwrap_or_else(|_| ws.to_path_buf()),
        ));
    }
    infer_workspace_from_path(fallback_target)
        .ok_or_else(|| anyhow::anyhow!("当前未打开工作区，无法访问历史存储"))
}

fn infer_workspace_from_path(path: &Path) -> Option<PathBuf> {
    path.ancestors()
        .find(|a| a.join(".mochi").is_dir())
        .map(|a| strip_verbatim(a.canonicalize().unwrap_or_else(|_| a.to_path_buf())))
}

fn resolve_clean_path(path: &Path, ws: Option<&Path>) -> PathBuf {
    let candidate = if path.is_absolute() {
        path.to_path_buf()
    } else if let Some(ws) = ws {
        ws.join(path)
    } else {
        path.to_path_buf()
    };
    if let Ok(canon) = candidate.canonicalize() {
        return strip_verbatim(canon);
    }
    let (mut ancestor, mut missing) = (candidate.as_path(), Vec::new());
    while let (Some(name), Some(parent)) = (ancestor.file_name(), ancestor.parent()) {
        missing.push(name.to_os_string());
        ancestor = parent;
        if let Ok(canon_parent) = ancestor.canonicalize() {
            let mut rebuilt = strip_verbatim(canon_parent);
            for part in missing.into_iter().rev() {
                rebuilt.push(part);
            }
            return rebuilt;
        }
    }
    strip_verbatim(candidate)
}

fn rel_within_workspace(ws: &Path, target: &Path) -> Option<String> {
    if !paths::path_is_within(ws, target) {
        return None;
    }
    let parts: Vec<String> = target
        .components()
        .skip(ws.components().count())
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn compute_rel_display(ws: &Path, target: &Path, fallback: &str) -> String {
    rel_within_workspace(ws, target).unwrap_or_else(|| to_forward_slashes(fallback))
}

fn is_internal_rel_path(rel: &Path) -> bool {
    rel.components().any(|c| match c {
        Component::Normal(n) => {
            let s = n.to_string_lossy();
            s.eq_ignore_ascii_case(".mochi") || s.eq_ignore_ascii_case(".git")
        }
        Component::ParentDir => true,
        _ => false,
    })
}

fn has_parent_dir_component(path: &Path) -> bool {
    path.components().any(|c| matches!(c, Component::ParentDir))
}

fn path_dedup_key(path: &Path) -> String {
    let s = to_forward_slashes(&path.to_string_lossy());
    #[cfg(windows)]
    {
        s.to_lowercase()
    }
    #[cfg(not(windows))]
    {
        s
    }
}

fn rel_eq(left: &str, right: &str) -> bool {
    #[cfg(windows)]
    {
        left.to_lowercase() == right.to_lowercase()
    }
    #[cfg(not(windows))]
    {
        left == right
    }
}

fn file_label(rel_path: &str) -> String {
    Path::new(rel_path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| rel_path.to_owned())
}

fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

fn system_time_ms(t: SystemTime) -> i64 {
    crate::jstime::system_time_millis_u128(t)
        .unwrap_or_default()
        .min(i64::MAX as u128) as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempWorkspace(crate::test_support::TempWorkspace);
    impl TempWorkspace {
        fn new(tag: &str) -> Self {
            Self(crate::test_support::TempWorkspace::tagged("mochi-tm", tag))
        }
    }

    #[test]
    fn timeline_merges_four_sources_reads_deleted_ai_backup_and_deletes_entries() {
        let temp = TempWorkspace::new("all4");
        let ws = &temp.0;
        let notes_dir = ws.join("notes");
        fs::create_dir_all(&notes_dir).unwrap();
        let doc = notes_dir.join("roadmap.md");

        fs::write(&doc, "# Roadmap v1 (git)\n").unwrap();
        let git = GitService::new(ws);
        git.ensure_repository().unwrap();
        git.mark_write(&doc);
        let _oid = git.commit("init roadmap", "feat").unwrap();

        let recovery = RecoveryService::new(ws).unwrap();
        let rec_snap = recovery
            .capture(&doc, "# Roadmap v2 (recovery)\n", RecoveryReason::Manual)
            .unwrap()
            .unwrap();

        fs::write(&doc, "# Roadmap v3 (before ai)\n").unwrap();
        let ai_svc = DocumentBackupService::new(ws).unwrap();
        let ai_snap = ai_svc
            .replace(
                &doc,
                "# Roadmap v3 (before ai)\n",
                "# Roadmap v4 (after ai)\n",
            )
            .unwrap()
            .unwrap();

        let sync_dir = ws.join(".mochi").join("sync");
        fs::create_dir_all(&sync_dir).unwrap();
        let conflict_copy = notes_dir.join("roadmap (conflict desktop 2026-11-15 1030).md");
        fs::write(&conflict_copy, "# Roadmap conflict from sync\n").unwrap();
        let local_copy = notes_dir.join("roadmap-本地副本.md");
        fs::write(&local_copy, "# Roadmap local save conflict\n").unwrap();

        let conn = Connection::open(sync_dir.join("state.sqlite3")).unwrap();
        conn.execute_batch(
            "CREATE TABLE conflicts(
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                created_ms INTEGER NOT NULL,
                path TEXT NOT NULL,
                copy_path TEXT NOT NULL,
                reason TEXT NOT NULL
            );",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO conflicts(created_ms, path, copy_path, reason) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![
                1_900_000_000_000i64,
                "notes/roadmap.md",
                "notes/roadmap (conflict desktop 2026-11-15 1030).md",
                "both modified"
            ],
        )
        .unwrap();
        drop(conn);

        let archived = archive_to_workspace_trash(ws, &doc).unwrap().unwrap();
        assert!(archived.is_file());
        fs::remove_file(&doc).unwrap();

        let hidden = HashSet::new();
        let timeline = load_timeline(
            Some(ws),
            Some(&doc),
            false,
            RecoverySettings::default(),
            true,
            &hidden,
            50,
        )
        .unwrap();

        assert!(timeline.iter().any(|e| e.source == TimelineSource::Git));
        assert!(timeline
            .iter()
            .any(|e| e.source == TimelineSource::Recovery));
        assert!(timeline
            .iter()
            .any(|e| e.source == TimelineSource::AiBackup));
        assert!(
            timeline
                .iter()
                .filter(|e| e.source == TimelineSource::ConflictTrash)
                .count()
                >= 3
        );

        for pair in timeline.windows(2) {
            assert!(pair[0].timestamp_ms >= pair[1].timestamp_ms);
        }

        let git_entry = timeline
            .iter()
            .find(|e| e.source == TimelineSource::Git)
            .unwrap();
        assert_eq!(
            read_entry_text(Some(ws), RecoverySettings::default(), git_entry).unwrap(),
            "# Roadmap v1 (git)\n"
        );
        let rec_entry = timeline
            .iter()
            .find(|e| matches!(e.locator, EntryLocator::Recovery { id } if id == rec_snap.id))
            .unwrap();
        assert_eq!(
            read_entry_text(Some(ws), RecoverySettings::default(), rec_entry).unwrap(),
            "# Roadmap v2 (recovery)\n"
        );
        let ai_entry = timeline
            .iter()
            .find(|e| matches!(&e.locator, EntryLocator::AiBackup { id } if id == &ai_snap.id))
            .unwrap();
        assert_eq!(
            read_entry_text(Some(ws), RecoverySettings::default(), ai_entry).unwrap(),
            "# Roadmap v3 (before ai)\n"
        );
        let trash_entry = timeline
            .iter()
            .find(|e| matches!(e.locator, EntryLocator::TrashFile { .. }))
            .unwrap();
        assert_eq!(
            read_entry_text(Some(ws), RecoverySettings::default(), trash_entry).unwrap(),
            "# Roadmap v4 (after ai)\n"
        );

        assert!(!delete_entry(Some(ws), RecoverySettings::default(), git_entry).unwrap());
        assert!(delete_entry(Some(ws), RecoverySettings::default(), rec_entry).unwrap());
        assert!(delete_entry(Some(ws), RecoverySettings::default(), ai_entry).unwrap());
        assert!(delete_entry(Some(ws), RecoverySettings::default(), trash_entry).unwrap());

        let sync_conflict = timeline
            .iter()
            .find(|e| {
                matches!(
                    e.locator,
                    EntryLocator::ConflictCopy {
                        conflict_id: Some(_),
                        ..
                    }
                )
            })
            .unwrap();
        assert!(delete_entry(Some(ws), RecoverySettings::default(), sync_conflict).unwrap());
        assert!(!conflict_copy.exists());
    }
}
