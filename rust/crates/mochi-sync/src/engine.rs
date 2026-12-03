//! 单次同步执行流水线：拉取 → 应用远端变更 → 推送本地变更
//! （`DESIGN.md` §4.4 及 §5 冲突处理规则）。
//!
//! 本模块严格维持的数据安全不变量：
//!
//! - 仅当本地文件当前指纹仍与引擎扫描时一致，才允许替换或删除该文件；
//!   替换或删除前先将旧内容移入 `.mochi/sync/trash/`（保留 30 天）。
//! - 文本笔记优先基于公共基线执行纯文本三路无重叠合并；当存在交叠或二进制冲突时保留双方版本：
//!   远端版本写入原路径，本地版本另存为冲突副本并作为普通新文件上传。
//! - 任一端存在编辑时，编辑均优先于删除。
//! - 目录排除规则或单文件体积超限均不会映射为远端删除操作。
//! - 远端路径均由校验通过的名称逐段重建，不会越出工作区根目录或进入 `.mochi/`。
#[path = "engine_apply.rs"]
mod apply;

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, Result};

use crate::chunker::{self, ChunkId};
use crate::crypto;
use crate::fs_id;
use crate::keys::{Keyring, VaultId};
use crate::merge;
use crate::objects::{self, Envelope, FileId, Kind, RevisionData, REVISION_FORMAT};
use crate::paths::{self, RelPath};
use crate::protocol::{api_code, ApiError, Cancelled, Client, Limits, NetworkError};
use crate::state::{Entry, Fingerprint, Remote, State};
use crate::trash;

/// Prefix of files the engine writes before an atomic rename.
pub const TEMP_PREFIX: &str = ".~mochi-sync-";
const MAX_NOTES: usize = 50;
const DOWNLOAD_WINDOW: usize = 64;
const MAX_ROUNDS: usize = 4;

pub struct Options {
    pub device_id: String,
    /// Used in conflict-copy names.
    pub device_name: String,
    pub max_file_bytes: u64,
    /// Workspace-relative folders and files this device does not sync.
    pub excluded: Vec<RelPath>,
    /// Files modified more recently than this are uploaded on a later run.
    pub quiet_period: Duration,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub pulled: usize,
    pub downloaded: usize,
    pub uploaded: usize,
    pub removed_local: usize,
    pub conflicts: usize,
    /// Local changes postponed to a later run (file busy or recently modified).
    pub deferred: usize,
    /// Remote changes not applied yet (path in use, file busy, ...).
    pub pending_remote: usize,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Pulling,
    Applying,
    Uploading,
    Committing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub phase: Phase,
    pub done: usize,
    pub total: usize,
}

/// The server's change feed is behind this device's checkpoint, which means
/// the server was restored from an older backup or is misbehaving. Syncing
/// stops instead of moving backwards.
#[derive(Debug, Clone, Copy)]
pub struct RollbackDetected;

impl std::fmt::Display for RollbackDetected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "the server is behind this device (it may have been restored from a backup); \
             sync stopped to avoid going backwards",
        )
    }
}

impl std::error::Error for RollbackDetected {}

/// Everything a run needs besides the state database.
pub struct Run<'a> {
    pub root: &'a Path,
    pub client: &'a Client,
    pub vault: VaultId,
    pub keyring: &'a Keyring,
    pub limits: &'a Limits,
    pub options: &'a Options,
    pub cancel: &'a AtomicBool,
}

/// Runs one complete sync. Safe to interrupt at any point: every step is
/// recorded transactionally and every remote operation is idempotent.
pub fn run(ctx: &Run, state: &mut State, progress: &mut dyn FnMut(Progress)) -> Result<Report> {
    let mut session = Session {
        ctx,
        vault_hex: ctx.vault.hex(),
        state,
        progress,
        report: Report::default(),
        trash_dir: None,
        merged_ready: HashSet::new(),
    };
    trash::prune_trash(ctx.root);
    for _ in 0..MAX_ROUNDS {
        session.pull()?;
        session.apply_remote()?;
        let plan = session.collect_local()?;
        if plan.items.is_empty() {
            session.apply_path_relocations(plan.relocations, None)?;
            break;
        }
        let pushed = session.push(plan.items)?;
        if pushed == Pushed::Done {
            session.apply_path_relocations(plan.relocations, None)?;
            break;
        }
        session.apply_path_relocations(plan.relocations, Some(session.state.entries()?))?;
    }
    session.report.pending_remote = session.state.remotes()?.len();
    Ok(session.report)
}

struct LocalPlan {
    items: Vec<PushItem>,
    /// Child entries whose ancestor folder moved without changing `(parent_id, name)`.
    /// Applied only once their ancestor folder's path change has settled.
    relocations: Vec<Entry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LocalItem {
    pub kind: Kind,
    pub fp: Fingerprint,
    pub fs_id: Option<String>,
}

#[derive(Default)]
pub(super) struct Scan {
    pub items: BTreeMap<String, LocalItem>,
    /// Present on disk but not syncable right now (too large, link, unreadable).
    pub skipped: HashSet<String>,
}

pub(super) struct Content {
    chunks: Vec<ChunkId>,
    size: u64,
    digest: String,
}

pub(super) enum LocalState {
    /// This device has no local copy (never materialized, excluded or deleted in base).
    NotHere,
    Unchanged(Option<Fingerprint>),
    Modified(Option<Content>, Option<Fingerprint>),
    Deleted,
    /// Exists but cannot be examined or touched right now.
    Busy,
    /// Inside a folder this device no longer syncs: left as it is on disk.
    Excluded,
}

pub(super) enum Wanted {
    At(RelPath),
    /// Excluded on this device or over the size limit.
    Unwanted,
    /// Parent unknown, cycle, or a forbidden location; retried on a later run.
    Unplaceable,
}

pub(super) enum Room {
    Free,
    /// An untracked local item is identical; claim it.
    Adopt(Option<Fingerprint>),
    /// Another synced file holds the name and keeps it.
    Taken,
    /// Retry on a later run.
    Wait,
}

#[derive(Debug, PartialEq, Eq)]
enum Pushed {
    Done,
    Retry,
}

struct PushItem {
    file_id: FileId,
    parent_rev: Option<[u8; 32]>,
    data: RevisionData,
    path: Option<String>,
    fingerprint: Option<Fingerprint>,
    fs_id: Option<String>,
    source: Option<PathBuf>,
    order: (u8, usize),
}

pub(super) struct Session<'a, 'b> {
    pub(super) ctx: &'b Run<'a>,
    pub(super) vault_hex: String,
    pub(super) state: &'b mut State,
    pub(super) progress: &'b mut dyn FnMut(Progress),
    pub(super) report: Report,
    pub(super) trash_dir: Option<PathBuf>,
    pub(super) merged_ready: HashSet<FileId>,
}

impl Session<'_, '_> {
    pub(super) fn check(&self) -> Result<()> {
        if self.ctx.cancel.load(Ordering::Relaxed) {
            return Err(Cancelled.into());
        }
        Ok(())
    }

    pub(super) fn note(&mut self, text: String) {
        if self.report.notes.len() < MAX_NOTES && !self.report.notes.contains(&text) {
            self.report.notes.push(text);
        }
    }

    pub(super) fn excluded(&self, path: &RelPath) -> bool {
        self.ctx
            .options
            .excluded
            .iter()
            .any(|e| path.starts_with(e))
    }

    pub(super) fn disk(&self, path: &RelPath) -> PathBuf {
        path.to_disk(self.ctx.root)
    }

    pub(super) fn record_base_from_disk(
        &self,
        file_id: FileId,
        rev: &[u8; 32],
        path: &RelPath,
        kind: Kind,
        deleted: bool,
    ) {
        if deleted || kind != Kind::File {
            let _ = self.state.remove_base(file_id);
            return;
        }
        let disk = self.disk(path);
        let Ok(meta) = fs::symlink_metadata(&disk) else {
            return;
        };
        if meta.len() > merge::MAX_TEXT_MERGE_BYTES as u64 {
            let _ = self.state.remove_base(file_id);
            return;
        }
        if let Ok(bytes) = fs::read(&disk) {
            if merge::is_text_merge_candidate(&path.as_string(), &bytes) {
                let _ = self.state.put_base(file_id, rev, &bytes);
            } else {
                let _ = self.state.remove_base(file_id);
            }
        }
    }

    // ---------------------------------------------------------------- pull

    fn pull(&mut self) -> Result<()> {
        let mut since = self.state.checkpoint()?;
        loop {
            self.check()?;
            let feed = match self.ctx.client.changes(
                &self.vault_hex,
                since,
                self.ctx.limits.max_page_changes,
            ) {
                Ok(feed) => feed,
                Err(error) if api_code(&error) == Some("checkpoint_ahead") => {
                    return Err(RollbackDetected.into())
                }
                Err(error) => return Err(error),
            };
            let mut page = Vec::with_capacity(feed.changes.len());
            for change in &feed.changes {
                let data =
                    objects::open_revision(self.ctx.keyring, &self.ctx.vault, &change.envelope)
                        .with_context(|| {
                            format!("revision {} could not be verified", change.seq)
                        })?;
                page.push(Remote {
                    file_id: data.file_id,
                    rev: change.envelope.rev_id,
                    data,
                    seq: change.seq,
                });
            }
            self.report.pulled += self.state.store_page(&page, feed.next)?;
            (self.progress)(Progress {
                phase: Phase::Pulling,
                done: feed.next as usize,
                total: feed.next as usize,
            });
            since = feed.next;
            if !feed.more {
                return Ok(());
            }
        }
    }

    // ---------------------------------------------------------------- scan

    pub(super) fn scan(&mut self) -> Result<Scan> {
        let mut scan = Scan::default();
        let mut stack = vec![RelPath::root()];
        while let Some(dir) = stack.pop() {
            self.check()?;
            let read = match fs::read_dir(self.disk(&dir)) {
                Ok(read) => read,
                Err(error) if dir.components().is_empty() => {
                    return Err(error).context("cannot read the workspace folder")
                }
                Err(_) => {
                    scan.skipped.insert(dir.as_string());
                    continue;
                }
            };
            for item in read.flatten() {
                let os_name = item.file_name();
                let Some(name) = os_name.to_str() else {
                    self.note(format!(
                        "skipped a name that is not valid Unicode in {}",
                        dir.as_string()
                    ));
                    continue;
                };
                if is_transient(name) {
                    continue;
                }
                let path = match dir.join(name) {
                    Ok(path) if path.name() == Some(name) => path,
                    _ => {
                        self.note(format!(
                            "skipped “{}”: the name is not portable",
                            dir.join_lossy(name)
                        ));
                        continue;
                    }
                };
                if path.is_internal() || self.excluded(&path) {
                    continue;
                }
                let key = path.as_string();
                let item_path = item.path();
                let Ok(meta) = fs::symlink_metadata(&item_path) else {
                    scan.skipped.insert(key);
                    continue;
                };
                if meta.file_type().is_symlink() {
                    self.note(format!("skipped link “{key}”"));
                    scan.skipped.insert(key);
                } else if meta.is_dir() {
                    scan.items.insert(
                        key,
                        LocalItem {
                            kind: Kind::Folder,
                            fp: Fingerprint::default(),
                            fs_id: fs_id::file_id_of(&item_path),
                        },
                    );
                    stack.push(path);
                } else if meta.is_file() {
                    if meta.len() > self.ctx.options.max_file_bytes {
                        self.note(format!("skipped “{key}”: larger than the size limit"));
                        scan.skipped.insert(key);
                    } else {
                        scan.items.insert(
                            key,
                            LocalItem {
                                kind: Kind::File,
                                fp: fingerprint(&meta),
                                fs_id: fs_id::file_id_of(&item_path),
                            },
                        );
                    }
                } else {
                    scan.skipped.insert(key);
                }
            }
        }
        Ok(scan)
    }

    fn hash_file(&self, path: &Path) -> Result<Content> {
        let file =
            fs::File::open(path).with_context(|| format!("cannot read {}", path.display()))?;
        let mut chunks = Vec::new();
        let mut size = 0u64;
        for chunk in chunker::split_reader(file) {
            self.check()?;
            let chunk = chunk?;
            size += chunk.len() as u64;
            chunks.push(chunker::chunk_id(self.ctx.keyring, &chunk));
            anyhow::ensure!(
                chunks.len() <= objects::MAX_CHUNKS_PER_FILE,
                "file is too large to sync"
            );
        }
        let digest = crypto::hex(&objects::content_digest(self.ctx.keyring, &chunks));
        Ok(Content {
            chunks,
            size,
            digest,
        })
    }

    /// Hashes a file and confirms it did not change while being read.
    pub(super) fn hash_stable(
        &self,
        path: &Path,
        expected: Fingerprint,
    ) -> Result<Option<Content>> {
        let content = match self.hash_file(path) {
            Ok(content) => content,
            Err(error) if error.is::<Cancelled>() => return Err(error),
            Err(_) => return Ok(None),
        };
        let now = fs::symlink_metadata(path).map(|m| fingerprint(&m)).ok();
        Ok((now == Some(expected) && content.size == expected.size).then_some(content))
    }

    pub(super) fn classify_at(
        &mut self,
        entry: &Entry,
        disk_path: Option<&str>,
        scan: &Scan,
    ) -> Result<LocalState> {
        let Some(path) = disk_path else {
            return Ok(LocalState::NotHere);
        };
        let Ok(rel) = RelPath::parse(path) else {
            return Ok(LocalState::Busy);
        };
        if self.excluded(&rel) {
            return Ok(LocalState::Excluded);
        }
        if scan.skipped.contains(path) {
            return Ok(LocalState::Busy);
        }
        let Some(item) = scan.items.get(path) else {
            return Ok(LocalState::Deleted);
        };
        if item.kind != entry.data.kind {
            return Ok(LocalState::Deleted);
        }
        if entry.data.kind == Kind::Folder {
            return Ok(if entry.data.deleted {
                LocalState::Modified(None, None)
            } else {
                LocalState::Unchanged(None)
            });
        }
        if entry.fingerprint == Some(item.fp) && !entry.data.deleted {
            return Ok(LocalState::Unchanged(Some(item.fp)));
        }
        let Some(content) = self.hash_stable(&self.disk(&rel), item.fp)? else {
            return Ok(LocalState::Busy);
        };
        if content.digest == entry.data.digest && !entry.data.deleted {
            if Some(path) == entry.path.as_deref() {
                // Touched but identical: remember the new fingerprint to skip hashing next time.
                let mut updated = entry.clone();
                updated.fingerprint = Some(item.fp);
                updated.fs_id = item.fs_id.clone();
                self.state.put_entry(&updated)?;
            }
            return Ok(LocalState::Unchanged(Some(item.fp)));
        }
        Ok(LocalState::Modified(Some(content), Some(item.fp)))
    }

    pub(super) fn wanted(
        &self,
        tree: &HashMap<FileId, RevisionData>,
        data: &RevisionData,
    ) -> Wanted {
        let Some(path) = resolve(tree, data.file_id) else {
            return Wanted::Unplaceable;
        };
        if path.is_internal() || path.components().is_empty() {
            return Wanted::Unplaceable;
        }
        if self.excluded(&path)
            || (data.kind == Kind::File && data.size > self.ctx.options.max_file_bytes)
        {
            return Wanted::Unwanted;
        }
        Wanted::At(path)
    }

    // -------------------------------------------------------- local -> remote

    fn apply_path_relocations(
        &self,
        relocations: Vec<Entry>,
        settled_entries: Option<Vec<Entry>>,
    ) -> Result<()> {
        if relocations.is_empty() {
            return Ok(());
        }
        let current_paths: Option<HashMap<FileId, Option<String>>> =
            settled_entries.map(|list| list.into_iter().map(|e| (e.file_id, e.path)).collect());
        for entry in relocations {
            if let Some(map) = &current_paths {
                // On retry (e.g. 409), only update child path if its parent folder settled at the new path.
                let parent_settled = entry.data.parent_id == FileId::ROOT
                    || map
                        .get(&entry.data.parent_id)
                        .and_then(|p| p.as_deref())
                        .zip(entry.path.as_deref().and_then(|p| p.rsplit_once('/')))
                        .is_some_and(|(parent_path, (child_parent, _))| {
                            parent_path == child_parent
                        });
                if !parent_settled {
                    continue;
                }
            }
            self.state.put_entry(&entry)?;
        }
        Ok(())
    }

    fn collect_local(&mut self) -> Result<LocalPlan> {
        let scan = self.scan()?;
        let entries: Vec<Entry> = {
            let mut list = self.state.entries()?;
            list.sort_by(|a, b| a.path.cmp(&b.path));
            list
        };
        let pending: HashSet<FileId> = self.state.remotes()?.iter().map(|r| r.file_id).collect();
        let claimed: HashSet<&str> = entries.iter().filter_map(|e| e.path.as_deref()).collect();

        // Build current folder map and classify missing/present entries.
        let mut folders: HashMap<String, FileId> = HashMap::new();
        let mut items = Vec::new();
        let mut relocations = Vec::new();
        let mut gone: HashMap<String, Vec<usize>> = HashMap::new();
        let mut file_tombstones: Vec<Option<&Entry>> = Vec::new();
        let mut folder_tombstones: Vec<Option<&Entry>> = Vec::new();
        let mut present_entries: Vec<(&Entry, &str, RelPath, &LocalItem)> = Vec::new();

        for e in &entries {
            if pending.contains(&e.file_id) {
                continue;
            }
            let Some(path) = &e.path else { continue };
            let Ok(rel) = RelPath::parse(path) else {
                continue;
            };
            if self.excluded(&rel) || scan.skipped.contains(path) {
                continue;
            }
            match scan.items.get(path) {
                Some(item) if item.kind == e.data.kind => {
                    if e.data.kind == Kind::Folder {
                        folders.insert(path.clone(), e.file_id);
                        if e.fs_id != item.fs_id {
                            let mut updated = e.clone();
                            updated.fs_id = item.fs_id.clone();
                            self.state.put_entry(&updated)?;
                        }
                    }
                    present_entries.push((e, path.as_str(), rel, item));
                }
                _ => {
                    if e.data.deleted {
                        continue;
                    }
                    if e.data.kind == Kind::Folder {
                        folder_tombstones.push(Some(e));
                    } else {
                        gone.entry(e.data.digest.clone())
                            .or_default()
                            .push(file_tombstones.len());
                        file_tombstones.push(Some(e));
                    }
                }
            }
        }

        // Index missing entries by unique OS fs_id for rename/move preservation.
        let folder_by_fs = unique_fs_map(&folder_tombstones);
        let file_by_fs = unique_fs_map(&file_tombstones);

        // Claim/discover folders shallowest-first so parents exist before children.
        let mut unclaimed_folders: Vec<(&str, &LocalItem)> = scan
            .items
            .iter()
            .filter(|(p, item)| item.kind == Kind::Folder && !claimed.contains(p.as_str()))
            .map(|(p, item)| (p.as_str(), item))
            .collect();
        unclaimed_folders.sort_by_key(|(p, _)| (p.split('/').count(), *p));

        let mut moved_folders: Vec<(RelPath, &Entry, Option<String>)> = Vec::new();
        let mut new_folders: Vec<(RelPath, FileId, Option<String>)> = Vec::new();
        for (path, item) in unclaimed_folders {
            let rel = RelPath::parse(path)?;
            if let Some(slot) = item
                .fs_id
                .as_deref()
                .and_then(|id| folder_by_fs.get(id).copied())
            {
                if let Some(e) = folder_tombstones[slot].take() {
                    folders.insert(path.to_owned(), e.file_id);
                    moved_folders.push((rel, e, item.fs_id.clone()));
                    continue;
                }
            }
            let id = FileId::random();
            folders.insert(path.to_owned(), id);
            new_folders.push((rel, id, item.fs_id.clone()));
        }

        // Emit updates for entries that stayed at their path.
        for (e, path, rel, item) in present_entries {
            let Some((parent_id, name)) = self.local_location(&rel, &folders) else {
                continue;
            };
            let moved = parent_id != e.data.parent_id || name != e.data.name || e.data.deleted;
            let mut content = None;
            if e.data.kind == Kind::File {
                if e.fingerprint != Some(item.fp) || e.data.deleted {
                    if !self.merged_ready.contains(&e.file_id) && self.too_recent(item.fp) {
                        self.report.deferred += 1;
                        continue;
                    }
                    let Some(hashed) = self.hash_stable(&self.disk(&rel), item.fp)? else {
                        self.report.deferred += 1;
                        continue;
                    };
                    if hashed.digest != e.data.digest || e.data.deleted {
                        content = Some(hashed);
                    } else {
                        let mut updated = e.clone();
                        updated.fingerprint = Some(item.fp);
                        updated.fs_id = item.fs_id.clone();
                        self.state.put_entry(&updated)?;
                        if e.fs_id.is_none() {
                            self.record_base_from_disk(
                                e.file_id,
                                &e.rev,
                                &rel,
                                Kind::File,
                                e.data.deleted,
                            );
                        }
                    }
                } else if e.fs_id != item.fs_id {
                    let was_none = e.fs_id.is_none();
                    let mut updated = e.clone();
                    updated.fs_id = item.fs_id.clone();
                    self.state.put_entry(&updated)?;
                    if was_none {
                        self.record_base_from_disk(
                            e.file_id,
                            &e.rev,
                            &rel,
                            Kind::File,
                            e.data.deleted,
                        );
                    }
                }
            }
            if content.is_none() && !moved {
                continue;
            }
            let data = self.revision(
                Some(&e.data),
                e.file_id,
                parent_id,
                name,
                e.data.kind,
                content.as_ref(),
                item.fp,
            );
            let fingerprint = (e.data.kind == Kind::File).then_some(item.fp);
            items.push(PushItem {
                file_id: e.file_id,
                parent_rev: Some(e.rev),
                source: content.as_ref().map(|_| self.disk(&rel)),
                data,
                path: Some(path.to_owned()),
                fingerprint,
                fs_id: item.fs_id.clone(),
                order: order_for(e.data.kind, &rel),
            });
        }

        // Emit folder moves (skipping child folders whose parent/name didn't change).
        for (rel, e, new_fs_id) in moved_folders {
            let Some((parent_id, name)) = self.local_location(&rel, &folders) else {
                continue;
            };
            if parent_id == e.data.parent_id && name == e.data.name {
                let mut updated = e.clone();
                updated.path = Some(rel.as_string());
                updated.fs_id = new_fs_id;
                relocations.push(updated);
                continue;
            }
            let data = self.revision(
                Some(&e.data),
                e.file_id,
                parent_id,
                name,
                Kind::Folder,
                None,
                Fingerprint::default(),
            );
            items.push(PushItem {
                file_id: e.file_id,
                parent_rev: Some(e.rev),
                data,
                path: Some(rel.as_string()),
                fingerprint: None,
                fs_id: new_fs_id,
                source: None,
                order: order_for(Kind::Folder, &rel),
            });
        }

        for (rel, id, fs_id) in new_folders {
            let Some((parent_id, name)) = self.local_location(&rel, &folders) else {
                continue;
            };
            let data = self.revision(
                None,
                id,
                parent_id,
                name,
                Kind::Folder,
                None,
                Fingerprint::default(),
            );
            items.push(PushItem {
                file_id: id,
                parent_rev: None,
                data,
                path: Some(rel.as_string()),
                fingerprint: None,
                fs_id,
                source: None,
                order: order_for(Kind::Folder, &rel),
            });
        }

        // Process unclaimed files: match disappeared entries by OS fs_id first, then by content digest.
        for (path, item) in &scan.items {
            if item.kind != Kind::File || claimed.contains(path.as_str()) {
                continue;
            }
            self.check()?;
            let rel = RelPath::parse(path)?;
            if let Some(slot) = item
                .fs_id
                .as_deref()
                .and_then(|id| file_by_fs.get(id).copied())
            {
                if let Some(e) = file_tombstones[slot].take() {
                    let Some((parent_id, name)) = self.local_location(&rel, &folders) else {
                        continue;
                    };
                    if e.fingerprint == Some(item.fp) {
                        if parent_id == e.data.parent_id && name == e.data.name {
                            // Only an ancestor folder was renamed: update local path once folder settles.
                            let mut updated = e.clone();
                            updated.path = Some(path.clone());
                            updated.fs_id = item.fs_id.clone();
                            relocations.push(updated);
                            continue;
                        }
                        let data = self.revision(
                            Some(&e.data),
                            e.file_id,
                            parent_id,
                            name,
                            Kind::File,
                            None,
                            item.fp,
                        );
                        items.push(PushItem {
                            file_id: e.file_id,
                            parent_rev: Some(e.rev),
                            data,
                            path: Some(path.clone()),
                            fingerprint: Some(item.fp),
                            fs_id: item.fs_id.clone(),
                            source: None,
                            order: order_for(Kind::File, &rel),
                        });
                        continue;
                    }
                    if !self.merged_ready.contains(&e.file_id) && self.too_recent(item.fp) {
                        self.report.deferred += 1;
                        continue;
                    }
                    let Some(content) = self.hash_stable(&self.disk(&rel), item.fp)? else {
                        self.report.deferred += 1;
                        continue;
                    };
                    let content_changed = content.digest != e.data.digest;
                    if !content_changed && parent_id == e.data.parent_id && name == e.data.name {
                        let mut updated = e.clone();
                        updated.path = Some(path.clone());
                        updated.fingerprint = Some(item.fp);
                        updated.fs_id = item.fs_id.clone();
                        relocations.push(updated);
                        continue;
                    }
                    let data = self.revision(
                        Some(&e.data),
                        e.file_id,
                        parent_id,
                        name,
                        Kind::File,
                        content_changed.then_some(&content),
                        item.fp,
                    );
                    items.push(PushItem {
                        file_id: e.file_id,
                        parent_rev: Some(e.rev),
                        data,
                        path: Some(path.clone()),
                        fingerprint: Some(item.fp),
                        fs_id: item.fs_id.clone(),
                        source: content_changed.then(|| self.disk(&rel)),
                        order: order_for(Kind::File, &rel),
                    });
                    continue;
                }
            }

            if self.too_recent(item.fp) {
                self.report.deferred += 1;
                continue;
            }
            let Some(content) = self.hash_stable(&self.disk(&rel), item.fp)? else {
                self.report.deferred += 1;
                continue;
            };
            let Some((parent_id, name)) = self.local_location(&rel, &folders) else {
                continue;
            };
            // Fallback for cross-FS moves: match content digest against remaining tombstones.
            let moved_from = gone
                .get_mut(&content.digest)
                .and_then(|slots| slots.pop())
                .and_then(|slot| file_tombstones[slot].take());
            let (file_id, parent_rev, base) = match moved_from {
                Some(e) => (e.file_id, Some(e.rev), Some(&e.data)),
                None => (FileId::random(), None, None),
            };
            let data = self.revision(
                base,
                file_id,
                parent_id,
                name,
                Kind::File,
                Some(&content),
                item.fp,
            );
            items.push(PushItem {
                file_id,
                parent_rev,
                data,
                path: Some(path.clone()),
                fingerprint: Some(item.fp),
                fs_id: item.fs_id.clone(),
                source: Some(self.disk(&rel)),
                order: order_for(Kind::File, &rel),
            });
        }

        for e in folder_tombstones
            .into_iter()
            .chain(file_tombstones)
            .flatten()
        {
            let mut data = e.data.clone();
            data.deleted = true;
            data.size = 0;
            data.digest.clear();
            data.chunks.clear();
            data.author_device = self.ctx.options.device_id.clone();
            data.created_ms = now_ms();
            let depth = e.path.as_deref().map(|p| p.split('/').count()).unwrap_or(0);
            items.push(PushItem {
                file_id: e.file_id,
                parent_rev: Some(e.rev),
                data,
                path: None,
                fingerprint: None,
                fs_id: None,
                source: None,
                order: (2, usize::MAX - depth),
            });
        }
        Ok(LocalPlan { items, relocations })
    }

    fn too_recent(&self, fp: Fingerprint) -> bool {
        let now = mochi_platform::time::unix_now_nanos_i64();
        now.saturating_sub(fp.mtime_ns) < self.ctx.options.quiet_period.as_nanos() as i64
    }

    fn local_location(
        &mut self,
        rel: &RelPath,
        folders: &HashMap<String, FileId>,
    ) -> Option<(FileId, String)> {
        let name = rel.name()?.to_owned();
        let parent = rel.parent()?;
        if parent.components().is_empty() {
            return Some((FileId::ROOT, name));
        }
        match folders.get(&parent.as_string()) {
            Some(id) => Some((*id, name)),
            None => {
                self.note(format!(
                    "skipped “{}”: its folder is not synced",
                    rel.as_string()
                ));
                None
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn revision(
        &self,
        base: Option<&RevisionData>,
        file_id: FileId,
        parent_id: FileId,
        name: String,
        kind: Kind,
        content: Option<&Content>,
        fp: Fingerprint,
    ) -> RevisionData {
        let (size, digest, chunks) = match (content, base) {
            (Some(c), _) => (
                c.size,
                c.digest.clone(),
                c.chunks.iter().map(|id| crypto::hex(id)).collect(),
            ),
            (None, Some(b)) if kind == Kind::File && !b.deleted => {
                (b.size, b.digest.clone(), b.chunks.clone())
            }
            _ => (0, String::new(), Vec::new()),
        };
        RevisionData {
            format: REVISION_FORMAT,
            file_id,
            parent_id,
            name,
            kind,
            deleted: false,
            size,
            digest,
            chunks,
            mtime_ms: fp.mtime_ns / 1_000_000,
            author_device: self.ctx.options.device_id.clone(),
            created_ms: now_ms(),
            extra: base.map(|b| b.extra.clone()).unwrap_or_default(),
        }
    }

    fn push(&mut self, mut items: Vec<PushItem>) -> Result<Pushed> {
        // 1. Upload chunks the vault does not have yet.
        let mut wanted: Vec<String> = items
            .iter()
            .filter(|i| i.source.is_some())
            .flat_map(|i| i.data.chunks.iter().cloned())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        wanted.sort();
        let mut missing: HashSet<String> = HashSet::new();
        for batch in wanted.chunks(self.ctx.limits.max_batch_ids.max(1)) {
            self.check()?;
            missing.extend(self.ctx.client.missing_chunks(&self.vault_hex, batch)?);
        }
        let total = missing.len();
        let mut pack: Vec<(ChunkId, Vec<u8>)> = Vec::new();
        let mut pack_bytes = 0usize;
        let mut dropped = HashSet::new();
        if !missing.is_empty() {
            for (index, item) in items.iter().enumerate() {
                let Some(source) = &item.source else { continue };
                if !item.data.chunks.iter().any(|c| missing.contains(c)) {
                    continue;
                }
                self.check()?;
                let file = match fs::File::open(source) {
                    Ok(file) => file,
                    Err(_) => {
                        dropped.insert(index);
                        continue;
                    }
                };
                let mut seen = Vec::with_capacity(item.data.chunks.len());
                for chunk in chunker::split_reader(file) {
                    self.check()?;
                    let Ok(chunk) = chunk else {
                        dropped.insert(index);
                        break;
                    };
                    let id = chunker::chunk_id(self.ctx.keyring, &chunk);
                    let hex = crypto::hex(&id);
                    let upload = missing.remove(&hex);
                    seen.push(hex);
                    if upload {
                        let (_, blob) = chunker::encode(self.ctx.keyring, &self.ctx.vault, &chunk)?;
                        if !pack.is_empty()
                            && (pack_bytes + blob.len() + 36
                                > self.ctx.limits.max_pack_bytes as usize
                                || pack.len() >= self.ctx.limits.max_batch_ids.max(1))
                        {
                            self.flush_pack(&mut pack, &mut pack_bytes, total, missing.len())?;
                        }
                        pack_bytes += blob.len() + 36;
                        pack.push((id, blob));
                    }
                }
                if seen != item.data.chunks {
                    // Changed since it was hashed: upload it on the next run.
                    dropped.insert(index);
                }
            }
            self.flush_pack(&mut pack, &mut pack_bytes, total, missing.len())?;
        }
        if !dropped.is_empty() {
            self.report.deferred += dropped.len();
            let mut index = 0;
            items.retain(|_| {
                index += 1;
                !dropped.contains(&(index - 1))
            });
        }

        // 2. Commit: folders first, then files, then deletions deepest first.
        items.sort_by_key(|i| i.order);
        let mut sealed = Vec::with_capacity(items.len());
        for item in items {
            let envelope = objects::seal_revision(
                self.ctx.keyring,
                &self.ctx.vault,
                item.parent_rev,
                &item.data,
            )?;
            if envelope.blob.len() as u64 > self.ctx.limits.max_revision_bytes
                || envelope.chunk_refs.len() > self.ctx.limits.max_chunk_refs
            {
                self.note(format!(
                    "skipped “{}”: too many chunks for one revision",
                    item.data.name
                ));
                continue;
            }
            sealed.push((item, envelope));
        }
        let total = sealed.len();
        let mut done = 0;
        let mut rest = sealed.as_slice();
        while !rest.is_empty() {
            self.check()?;
            let mut bytes = 0u64;
            let mut refs = 0usize;
            let mut count = 0usize;
            for (_, envelope) in rest {
                let size = envelope.blob.len() as u64 * 4 / 3
                    + envelope.chunk_refs.len() as u64 * 70
                    + 400;
                if count > 0
                    && (count >= self.ctx.limits.max_commit_entries
                        || bytes + size > self.ctx.limits.max_commit_bytes * 9 / 10
                        || refs + envelope.chunk_refs.len() > self.ctx.limits.max_chunk_refs)
                {
                    break;
                }
                bytes += size;
                refs += envelope.chunk_refs.len();
                count += 1;
            }
            let (batch, tail) = rest.split_at(count);
            rest = tail;
            let commit_id = crypto::hex(&crypto::random_bytes::<16>());
            let envelopes: Vec<_> = batch.iter().map(|(_, e)| e.clone()).collect();
            match self
                .ctx
                .client
                .commit(&self.vault_hex, &commit_id, &envelopes)
            {
                Ok(_) => {}
                Err(error) if api_code(&error) == Some("conflict") => {
                    self.commit_clean_subset(batch, &error);
                    return Ok(Pushed::Retry);
                }
                Err(error) if api_code(&error) == Some("missing_chunks") => {
                    return Ok(Pushed::Retry);
                }
                Err(error) => return Err(error),
            }
            self.settle_pushed_batch(batch)?;
            done += batch.len();
            (self.progress)(Progress {
                phase: Phase::Committing,
                done,
                total,
            });
        }
        Ok(Pushed::Done)
    }

    fn commit_clean_subset(&mut self, batch: &[(PushItem, Envelope)], error: &anyhow::Error) {
        let Some(api_err) = error.downcast_ref::<ApiError>() else {
            return;
        };
        let conflict_keys: HashSet<String> = api_err
            .conflicts()
            .into_iter()
            .map(|c| c.file_key)
            .collect();
        if conflict_keys.is_empty() {
            return;
        }
        let mut excluded: HashSet<FileId> = batch
            .iter()
            .filter(|(_, env)| conflict_keys.contains(&crypto::hex(&env.file_key)))
            .map(|(item, _)| item.file_id)
            .collect();
        for (item, _) in batch {
            if item.parent_rev.is_none() && excluded.contains(&item.data.parent_id) {
                excluded.insert(item.file_id);
            }
        }
        for (item, _) in batch.iter().rev() {
            if item.data.deleted && excluded.contains(&item.file_id) {
                excluded.insert(item.data.parent_id);
            }
        }
        let clean: Vec<&(PushItem, Envelope)> = batch
            .iter()
            .filter(|(item, _)| !excluded.contains(&item.file_id))
            .collect();
        if clean.is_empty() || clean.len() == batch.len() {
            return;
        }
        let commit_id = crypto::hex(&crypto::random_bytes::<16>());
        let envelopes: Vec<_> = clean.iter().map(|(_, env)| env.clone()).collect();
        if self
            .ctx
            .client
            .commit(&self.vault_hex, &commit_id, &envelopes)
            .is_ok()
        {
            let settled: Vec<Entry> = clean
                .iter()
                .map(|(item, env)| Entry {
                    file_id: item.file_id,
                    rev: env.rev_id,
                    data: item.data.clone(),
                    path: item.path.clone(),
                    fingerprint: item.fingerprint,
                    fs_id: item.fs_id.clone(),
                })
                .collect();
            if self.state.settle(&settled).is_ok() {
                self.report.uploaded += clean.len();
                for (item, env) in &clean {
                    if let Some(rel) = item.path.as_deref().and_then(|p| RelPath::parse(p).ok()) {
                        self.record_base_from_disk(
                            item.file_id,
                            &env.rev_id,
                            &rel,
                            item.data.kind,
                            item.data.deleted,
                        );
                    }
                    self.merged_ready.remove(&item.file_id);
                }
            }
        }
    }

    fn settle_pushed_batch(&mut self, batch: &[(PushItem, Envelope)]) -> Result<()> {
        let settled: Vec<Entry> = batch
            .iter()
            .map(|(item, envelope)| Entry {
                file_id: item.file_id,
                rev: envelope.rev_id,
                data: item.data.clone(),
                path: item.path.clone(),
                fingerprint: item.fingerprint,
                fs_id: item.fs_id.clone(),
            })
            .collect();
        self.state.settle(&settled)?;
        for (item, envelope) in batch {
            if let Some(rel) = item.path.as_deref().and_then(|p| RelPath::parse(p).ok()) {
                self.record_base_from_disk(
                    item.file_id,
                    &envelope.rev_id,
                    &rel,
                    item.data.kind,
                    item.data.deleted,
                );
            }
            self.merged_ready.remove(&item.file_id);
        }
        self.report.uploaded += batch.len();
        Ok(())
    }

    fn flush_pack(
        &mut self,
        pack: &mut Vec<(ChunkId, Vec<u8>)>,
        bytes: &mut usize,
        total: usize,
        remaining: usize,
    ) -> Result<()> {
        if pack.is_empty() {
            return Ok(());
        }
        self.ctx.client.upload_pack(&self.vault_hex, pack)?;
        pack.clear();
        *bytes = 0;
        (self.progress)(Progress {
            phase: Phase::Uploading,
            done: total - remaining,
            total,
        });
        Ok(())
    }
}

fn unique_fs_map(entries: &[Option<&Entry>]) -> HashMap<String, usize> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut slots: HashMap<String, usize> = HashMap::new();
    for (idx, maybe) in entries.iter().enumerate() {
        let Some(entry) = maybe else { continue };
        let Some(fs_id) = &entry.fs_id else { continue };
        *counts.entry(fs_id.clone()).or_default() += 1;
        slots.insert(fs_id.clone(), idx);
    }
    slots.retain(|k, _| counts.get(k) == Some(&1));
    slots
}

trait JoinLossy {
    fn join_lossy(&self, name: &str) -> String;
}

impl JoinLossy for RelPath {
    fn join_lossy(&self, name: &str) -> String {
        if self.components().is_empty() {
            name.to_owned()
        } else {
            format!("{}/{name}", self.as_string())
        }
    }
}

/// Errors that end the run instead of skipping one file.
pub(super) fn is_fatal(error: &anyhow::Error) -> bool {
    error.is::<Cancelled>() || error.is::<ApiError>() || error.is::<NetworkError>()
}

/// Rebuilds a workspace path from parent links, validating every name.
pub(super) fn resolve(tree: &HashMap<FileId, RevisionData>, id: FileId) -> Option<RelPath> {
    let mut names: Vec<&str> = Vec::new();
    let mut current = id;
    for _ in 0..=paths::MAX_DEPTH {
        if current == FileId::ROOT {
            let mut path = RelPath::root();
            for name in names.iter().rev() {
                path = path.join(name).ok()?;
            }
            return Some(path);
        }
        let data = tree.get(&current)?;
        if current != id && data.kind != Kind::Folder {
            return None;
        }
        names.push(data.name.as_str());
        current = data.parent_id;
    }
    None
}

pub(super) fn with_label(path: &RelPath, label: &str) -> Result<RelPath> {
    let name = path.name().context("cannot rename the workspace root")?;
    let (stem, ext) = match name.rfind('.') {
        Some(dot) if dot > 0 => name.split_at(dot),
        _ => (name, ""),
    };
    let parent = path.parent().unwrap_or_else(RelPath::root);
    parent.join(&format!("{stem} ({label}){ext}"))
}

pub(super) fn collision_eq(a: &RelPath, b: &RelPath) -> bool {
    paths::collision_key(&a.as_string()) == paths::collision_key(&b.as_string())
}

/// Commit order: folders before their contents, then files, then deletions
/// (deepest first, set by the caller).
fn order_for(kind: Kind, path: &RelPath) -> (u8, usize) {
    let depth = path.components().len();
    match kind {
        Kind::Folder => (0, depth),
        Kind::File => (1, depth),
    }
}

pub(super) fn fingerprint(meta: &fs::Metadata) -> Fingerprint {
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(mochi_platform::time::system_time_nanos_i64)
        .unwrap_or(0);
    Fingerprint {
        size: meta.len(),
        mtime_ns,
    }
}

pub(super) fn now_ms() -> i64 {
    mochi_platform::time::unix_now_millis_i64()
}

/// Temporary files of the engine and of Mochi's safe writes, and leftover backups.
pub fn is_transient(name: &str) -> bool {
    if name.starts_with(TEMP_PREFIX)
        || name.starts_with(mochi_platform::fs_atomic::STAGING_PREFIX)
        || name.ends_with(".backup")
    {
        return true;
    }
    // FileService::write_bytes_safe: "<name>.tmp-<pid>-<sequence>".
    name.rsplit_once(".tmp-").is_some_and(|(_, tail)| {
        let mut parts = tail.split('-');
        matches!(
            (parts.next(), parts.next(), parts.next()),
            (Some(a), Some(b), None)
                if !a.is_empty() && !b.is_empty()
                    && a.bytes().all(|c| c.is_ascii_digit())
                    && b.bytes().all(|c| c.is_ascii_digit())
        )
    })
}
