use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::Path;

use anyhow::{anyhow, Context, Result};

use crate::chunker::{self, ChunkId};
use crate::crypto;
use crate::fs_id;
use crate::merge;
use crate::objects::{FileId, Kind, RevisionData};
use crate::paths::{self, RelPath};
use crate::state::{Entry, Fingerprint, Remote};
use crate::trash;

use super::{
    collision_eq, fingerprint, is_fatal, now_ms, resolve, LocalState, Phase, Progress, Room, Scan,
    Session, Wanted, DOWNLOAD_WINDOW, TEMP_PREFIX,
};

struct Apply {
    entries: HashMap<FileId, Entry>,
    tree: HashMap<FileId, RevisionData>,
    pending: HashSet<FileId>,
    /// Collision key of a local path -> file holding it.
    claims: HashMap<String, FileId>,
    /// Entries whose local path moved/renamed on disk (matched by unique OS file identity).
    relocated: HashMap<FileId, RelPath>,
}

impl Apply {
    fn claim_of(&self, path: &RelPath) -> Option<FileId> {
        self.claims
            .get(&paths::collision_key(&path.as_string()))
            .copied()
    }
}

impl Session<'_, '_> {
    pub(super) fn apply_remote(&mut self) -> Result<()> {
        let mut remotes = self.state.remotes()?;
        let entries: HashMap<FileId, Entry> = self
            .state
            .entries()?
            .into_iter()
            .map(|e| (e.file_id, e))
            .collect();
        let mut tree: HashMap<FileId, RevisionData> = entries
            .iter()
            .map(|(id, e)| (*id, e.data.clone()))
            .collect();
        for remote in &remotes {
            tree.insert(remote.file_id, remote.data.clone());
        }
        // Known files without a local copy that this device wants again
        // (folder included again, size limit raised, parent arrived).
        let queued: HashSet<FileId> = remotes.iter().map(|r| r.file_id).collect();
        for entry in entries.values() {
            if entry.path.is_none()
                && !entry.data.deleted
                && !queued.contains(&entry.file_id)
                && matches!(self.wanted(&tree, &entry.data), Wanted::At(_))
            {
                remotes.push(Remote {
                    file_id: entry.file_id,
                    rev: entry.rev,
                    data: entry.data.clone(),
                    seq: 0,
                });
            }
        }
        if remotes.is_empty() {
            return Ok(());
        }
        let scan = self.scan()?;
        let mut claims: HashMap<String, FileId> = entries
            .values()
            .filter_map(|e| Some((paths::collision_key(e.path.as_ref()?), e.file_id)))
            .collect();
        let relocated = detect_local_relocations(&entries, &scan, &mut claims);
        let mut apply = Apply {
            entries,
            pending: remotes.iter().map(|r| r.file_id).collect(),
            tree,
            claims,
            relocated,
        };
        // Parents before children; deletions last, deepest first.
        let mut ordered: Vec<(bool, usize, Remote)> = remotes
            .into_iter()
            .map(|r| {
                let depth = resolve(&apply.tree, r.file_id)
                    .map(|p| p.components().len())
                    .unwrap_or(usize::MAX / 2);
                (r.data.deleted, depth, r)
            })
            .collect();
        ordered.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then(if a.0 { b.1.cmp(&a.1) } else { a.1.cmp(&b.1) })
        });
        let total = ordered.len();
        for (index, (_, _, remote)) in ordered.into_iter().enumerate() {
            self.check()?;
            match self.apply_one(&remote, &scan, &mut apply) {
                Ok(true) => {
                    apply.pending.remove(&remote.file_id);
                }
                Ok(false) => {}
                Err(error) if is_fatal(&error) => return Err(error),
                Err(error) => {
                    let name = resolve(&apply.tree, remote.file_id)
                        .map(|p| p.as_string())
                        .unwrap_or_else(|| remote.data.name.clone());
                    self.note(format!("could not update “{name}”: {error:#}"));
                }
            }
            (self.progress)(Progress {
                phase: Phase::Applying,
                done: index + 1,
                total,
            });
        }
        Ok(())
    }

    /// Applies one remote revision. Returns whether it is now the base.
    fn apply_one(&mut self, remote: &Remote, scan: &Scan, apply: &mut Apply) -> Result<bool> {
        let mut entry = apply.entries.get(&remote.file_id).cloned();
        let relocated = apply.relocated.get(&remote.file_id).cloned();
        let local_moved = relocated.is_some();
        let remote_moved = entry.as_ref().is_some_and(|e| {
            remote.data.parent_id != e.data.parent_id || remote.data.name != e.data.name
        });
        let effective_path = relocated
            .as_ref()
            .map(RelPath::as_string)
            .or_else(|| entry.as_ref().and_then(|e| e.path.clone()));
        let local = match &entry {
            Some(e) => self.classify_at(e, effective_path.as_deref(), scan)?,
            None => LocalState::NotHere,
        };
        let mut reuse: Option<std::path::PathBuf> = None;
        let mut prefetched: Option<Vec<u8>> = None;
        match local {
            LocalState::Busy => return Ok(false),
            LocalState::Excluded => {
                // Stop tracking the local copy; it is never modified or deleted.
                self.settle_applied(apply, remote, None, None, None)?;
                return Ok(true);
            }
            _ => {}
        }
        let local = if let LocalState::Modified(content, fp) = local {
            let e = entry.as_ref().expect("modified implies an entry").clone();
            let path = relocated.clone().unwrap_or_else(|| {
                RelPath::parse(e.path.as_deref().expect("modified implies a path"))
                    .expect("classified local path is valid")
            });
            if remote.data.deleted {
                // Edit beats delete: keep the local copy; the next push resurrects it.
                self.settle_applied(
                    apply,
                    remote,
                    Some(path.as_string()),
                    e.fingerprint,
                    e.fs_id.clone(),
                )?;
                return Ok(true);
            }
            if remote.data.kind == Kind::File
                && content
                    .as_ref()
                    .is_some_and(|c| c.digest == remote.data.digest)
            {
                // Both sides made the same edit.
                let mut adopted = e.clone();
                adopted.data = remote.data.clone();
                adopted.path = Some(path.as_string());
                entry = Some(adopted);
                LocalState::Unchanged(fp)
            } else if remote.data.kind == e.data.kind && remote.data.digest == e.data.digest {
                // Remote only renamed or moved it: move the edited file along and
                // keep it marked as modified so the push uploads the edit.
                return match self.wanted(&apply.tree, &remote.data) {
                    Wanted::Unplaceable => Ok(false),
                    Wanted::Unwanted => {
                        self.conflict_copy(
                            &path,
                            "moved out of the synced folders on another device while edited here",
                        )?;
                        self.settle_applied(apply, remote, None, None, None)?;
                        Ok(true)
                    }
                    Wanted::At(dest) => {
                        let dest = if local_moved && !remote_moved {
                            path.clone()
                        } else {
                            dest
                        };
                        let Some(dest) = self.move_local(&path, dest, remote, apply)? else {
                            return Ok(false);
                        };
                        let fs_id = fs_id::file_id_of(&self.disk(&dest));
                        self.settle_applied(
                            apply,
                            remote,
                            Some(dest.as_string()),
                            e.fingerprint,
                            fs_id,
                        )?;
                        Ok(true)
                    }
                };
            } else if let Some(merged_done) = self.try_three_way_merge(
                &e,
                &path,
                local_moved && !remote_moved,
                fp,
                remote,
                apply,
                &mut prefetched,
            )? {
                return Ok(merged_done);
            } else {
                // Both edited with overlapping or non-mergeable changes:
                // remote version takes the path, local version is kept beside it.
                let copy = self.conflict_copy(&path, "edited on this device and another device")?;
                reuse = Some(self.disk(&copy));
                if let Some(e) = entry.as_mut() {
                    e.path = None;
                }
                apply
                    .claims
                    .remove(&paths::collision_key(&path.as_string()));
                LocalState::NotHere
            }
        } else {
            local
        };
        match local {
            LocalState::Busy | LocalState::Excluded | LocalState::Modified(..) => Ok(false),
            LocalState::NotHere | LocalState::Deleted => {
                if remote.data.deleted {
                    self.settle_applied(apply, remote, None, None, None)?;
                    return Ok(true);
                }
                match self.wanted(&apply.tree, &remote.data) {
                    Wanted::Unplaceable => Ok(false),
                    Wanted::Unwanted => {
                        self.settle_applied(apply, remote, None, None, None)?;
                        Ok(true)
                    }
                    Wanted::At(dest) => {
                        let Some((placed, fp)) = self.materialize(
                            remote,
                            dest,
                            reuse.as_deref(),
                            prefetched.as_deref(),
                            apply,
                        )?
                        else {
                            return Ok(false);
                        };
                        if matches!(local, LocalState::Deleted)
                            && entry.as_ref().is_some_and(|e| !e.data.deleted)
                        {
                            self.note(format!(
                                "restored “{}”: it was changed on another device after being deleted here",
                                placed.as_string()
                            ));
                        }
                        let disk = self.disk(&placed);
                        let fs_id = fs_id::file_id_of(&disk);
                        self.settle_applied(apply, remote, Some(placed.as_string()), fp, fs_id)?;
                        self.record_base_from_disk(
                            remote.file_id,
                            &remote.rev,
                            &placed,
                            remote.data.kind,
                            remote.data.deleted,
                        );
                        Ok(true)
                    }
                }
            }
            LocalState::Unchanged(fp) => {
                let e = entry.expect("unchanged implies an entry");
                let path = relocated.unwrap_or_else(|| {
                    RelPath::parse(e.path.as_deref().expect("unchanged implies a path"))
                        .expect("classified local path is valid")
                });
                if remote.data.deleted {
                    let kept = self.remove_local(&path, e.data.kind, fp)?;
                    let path_opt = kept.then(|| path.as_string());
                    let fs_id = kept.then(|| fs_id::file_id_of(&self.disk(&path))).flatten();
                    self.settle_applied(apply, remote, path_opt, None, fs_id)?;
                    return Ok(true);
                }
                match self.wanted(&apply.tree, &remote.data) {
                    Wanted::Unplaceable => Ok(false),
                    Wanted::Unwanted => {
                        let kept = self.remove_local(&path, e.data.kind, fp)?;
                        let path_opt = kept.then(|| path.as_string());
                        let fs_id = kept.then(|| fs_id::file_id_of(&self.disk(&path))).flatten();
                        self.settle_applied(apply, remote, path_opt, None, fs_id)?;
                        Ok(true)
                    }
                    Wanted::At(dest) => {
                        let dest = if local_moved && !remote_moved {
                            path.clone()
                        } else {
                            dest
                        };
                        let same_content = remote.data.kind == e.data.kind
                            && (remote.data.kind == Kind::Folder
                                || remote.data.digest == e.data.digest);
                        if same_content {
                            let Some(dest) = self.move_local(&path, dest, remote, apply)? else {
                                return Ok(false);
                            };
                            let disk = self.disk(&dest);
                            let fp = if remote.data.kind == Kind::File {
                                fs::symlink_metadata(&disk).ok().map(|m| fingerprint(&m))
                            } else {
                                None
                            };
                            let fs_id = fs_id::file_id_of(&disk);
                            self.settle_applied(apply, remote, Some(dest.as_string()), fp, fs_id)?;
                            self.record_base_from_disk(
                                remote.file_id,
                                &remote.rev,
                                &dest,
                                remote.data.kind,
                                remote.data.deleted,
                            );
                            return Ok(true);
                        }
                        if remote.data.kind != e.data.kind {
                            // A file became a folder or the reverse: keep the old item aside.
                            self.remove_local(&path, e.data.kind, fp)?;
                            apply
                                .claims
                                .remove(&paths::collision_key(&path.as_string()));
                            let Some((placed, fp)) =
                                self.materialize(remote, dest, None, None, apply)?
                            else {
                                return Ok(false);
                            };
                            let fs_id = fs_id::file_id_of(&self.disk(&placed));
                            self.settle_applied(
                                apply,
                                remote,
                                Some(placed.as_string()),
                                fp,
                                fs_id,
                            )?;
                            self.record_base_from_disk(
                                remote.file_id,
                                &remote.rev,
                                &placed,
                                remote.data.kind,
                                remote.data.deleted,
                            );
                            return Ok(true);
                        }
                        // New content for an unchanged local file.
                        let old_disk = self.disk(&path);
                        if collision_eq(&dest, &path) {
                            let Some(fp) = fp else { return Ok(false) };
                            let new_fp = self.write_file(
                                &remote.data,
                                &dest,
                                Some(&old_disk),
                                None,
                                Some(fp),
                            )?;
                            let fs_id = fs_id::file_id_of(&self.disk(&dest));
                            self.settle_applied(
                                apply,
                                remote,
                                Some(dest.as_string()),
                                Some(new_fp),
                                fs_id,
                            )?;
                            self.record_base_from_disk(
                                remote.file_id,
                                &remote.rev,
                                &dest,
                                remote.data.kind,
                                remote.data.deleted,
                            );
                            return Ok(true);
                        }
                        let Some((placed, new_fp)) =
                            self.materialize(remote, dest, Some(&old_disk), None, apply)?
                        else {
                            return Ok(false);
                        };
                        self.remove_local(&path, Kind::File, fp)?;
                        let fs_id = fs_id::file_id_of(&self.disk(&placed));
                        self.settle_applied(
                            apply,
                            remote,
                            Some(placed.as_string()),
                            new_fp,
                            fs_id,
                        )?;
                        self.record_base_from_disk(
                            remote.file_id,
                            &remote.rev,
                            &placed,
                            remote.data.kind,
                            remote.data.deleted,
                        );
                        Ok(true)
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn try_three_way_merge(
        &mut self,
        entry: &Entry,
        local_path: &RelPath,
        preserve_local_path: bool,
        local_fp: Option<Fingerprint>,
        remote: &Remote,
        apply: &mut Apply,
        prefetched_out: &mut Option<Vec<u8>>,
    ) -> Result<Option<bool>> {
        if entry.data.kind != Kind::File
            || remote.data.kind != Kind::File
            || entry.data.size > merge::MAX_TEXT_MERGE_BYTES as u64
            || remote.data.size > merge::MAX_TEXT_MERGE_BYTES as u64
        {
            return Ok(None);
        }
        let Some(fp) = local_fp else {
            return Ok(None);
        };
        let Some(base_raw) = self.state.get_base(entry.file_id, &entry.rev)? else {
            return Ok(None);
        };
        if !merge::is_text_merge_candidate(&local_path.as_string(), &base_raw) {
            return Ok(None);
        }
        let local_disk = self.disk(local_path);
        let Ok(local_raw) = fs::read(&local_disk) else {
            return Ok(None);
        };
        let current_fp = fs::symlink_metadata(&local_disk)
            .ok()
            .map(|m| fingerprint(&m));
        if current_fp != Some(fp) {
            return Ok(Some(false));
        }
        if !merge::is_text_merge_candidate(&local_path.as_string(), &local_raw) {
            return Ok(None);
        }
        let dest = if preserve_local_path {
            local_path.clone()
        } else {
            match self.wanted(&apply.tree, &remote.data) {
                Wanted::Unplaceable => return Ok(Some(false)),
                Wanted::Unwanted => return Ok(None),
                Wanted::At(dest) => dest,
            }
        };
        let remote_raw = self.fetch_file_bytes(&remote.data, Some(&local_disk))?;
        let can_merge_remote = merge::is_text_merge_candidate(&dest.as_string(), &remote_raw);
        let merged_text = if can_merge_remote {
            let (Ok(b), Ok(l), Ok(r)) = (
                std::str::from_utf8(&base_raw),
                std::str::from_utf8(&local_raw),
                std::str::from_utf8(&remote_raw),
            ) else {
                *prefetched_out = Some(remote_raw);
                return Ok(None);
            };
            merge::merge_text_three_way(b, l, r)
        } else {
            None
        };
        let Some(merged_text) = merged_text else {
            *prefetched_out = Some(remote_raw);
            return Ok(None);
        };

        let placed = if collision_eq(&dest, local_path) {
            dest
        } else {
            match self.make_room(&dest, remote, apply)? {
                Room::Wait => return Ok(Some(false)),
                Room::Adopt(_) | Room::Free => dest,
                Room::Taken => self.unique_sibling(&dest)?,
            }
        };

        // TOCTOU check before writing over the local file.
        if fs::symlink_metadata(&local_disk)
            .ok()
            .map(|m| fingerprint(&m))
            != Some(fp)
        {
            return Ok(Some(false));
        }
        trash::save_bytes_to_trash(self.ctx.root, &mut self.trash_dir, local_path, &local_raw)?;
        let placed_disk = self.disk(&placed);
        write_atomic_bytes(&placed_disk, merged_text.as_bytes())?;
        if !collision_eq(&placed, local_path) {
            let _ = fs::remove_file(&local_disk);
        }

        // Record the remote plaintext under `remote.rev` so `bases` remains faithful to `entry.rev`,
        // while leaving `fingerprint: None` so `collect_local` immediately commits the merged file.
        let _ = self
            .state
            .put_base(remote.file_id, &remote.rev, &remote_raw);
        let fs_id = fs_id::file_id_of(&placed_disk);
        self.settle_applied(apply, remote, Some(placed.as_string()), None, fs_id)?;
        self.merged_ready.insert(remote.file_id);
        self.report.downloaded += 1;
        Ok(Some(true))
    }

    /// Records `remote` as the base of its file, with the given local path.
    fn settle_applied(
        &mut self,
        apply: &mut Apply,
        remote: &Remote,
        path: Option<String>,
        fingerprint: Option<Fingerprint>,
        fs_id: Option<String>,
    ) -> Result<()> {
        let entry = Entry {
            file_id: remote.file_id,
            rev: remote.rev,
            data: remote.data.clone(),
            path,
            fingerprint,
            fs_id,
        };
        apply.claims.retain(|_, id| *id != remote.file_id);
        if let Some(path) = &entry.path {
            apply
                .claims
                .insert(paths::collision_key(path), remote.file_id);
        }
        self.state.settle(std::slice::from_ref(&entry))?;
        apply.entries.insert(remote.file_id, entry);
        Ok(())
    }

    /// Makes `dest` available for `file_id`.
    fn make_room(&mut self, dest: &RelPath, remote: &Remote, apply: &mut Apply) -> Result<Room> {
        let disk = self.disk(dest);
        let Ok(meta) = fs::symlink_metadata(&disk) else {
            return Ok(match apply.claim_of(dest) {
                // Claimed by a file whose local copy is gone: its own update decides.
                Some(other) if other != remote.file_id && apply.pending.contains(&other) => {
                    Room::Wait
                }
                _ => Room::Free,
            });
        };
        match apply.claim_of(dest) {
            Some(other) if other == remote.file_id => Ok(Room::Free),
            Some(other) => {
                if apply.pending.contains(&other) {
                    return Ok(Room::Wait);
                }
                // Two synced files want the same name. The lower file id keeps it
                // on every device, so all devices converge on the same outcome.
                if remote.file_id.0 < other.0 {
                    let Some(entry) = apply.entries.get(&other).cloned() else {
                        return Ok(Room::Wait);
                    };
                    let Some(path) = entry.path.as_deref().and_then(|p| RelPath::parse(p).ok())
                    else {
                        return Ok(Room::Wait);
                    };
                    let alternative = self.unique_sibling(&path)?;
                    fs::rename(self.disk(&path), self.disk(&alternative))
                        .with_context(|| format!("cannot rename {}", path.as_string()))?;
                    let mut moved = entry;
                    moved.path = Some(alternative.as_string());
                    moved.fs_id = fs_id::file_id_of(&self.disk(&alternative));
                    apply.claims.retain(|_, id| *id != other);
                    apply
                        .claims
                        .insert(paths::collision_key(&alternative.as_string()), other);
                    self.state.put_entry(&moved)?;
                    apply.entries.insert(other, moved);
                    self.note(format!(
                        "renamed “{}” to “{}” because another device created a file with the same name",
                        path.as_string(),
                        alternative.as_string()
                    ));
                    Ok(Room::Free)
                } else {
                    Ok(Room::Taken)
                }
            }
            None => {
                // An untracked local item already sits there.
                if meta.file_type().is_symlink() {
                    return Ok(Room::Wait);
                }
                if meta.is_dir() && remote.data.kind == Kind::Folder {
                    return Ok(Room::Adopt(None));
                }
                if meta.is_file() && remote.data.kind == Kind::File {
                    let fp = fingerprint(&meta);
                    if let Some(content) = self.hash_stable(&disk, fp)? {
                        if content.digest == remote.data.digest {
                            return Ok(Room::Adopt(Some(fp)));
                        }
                        self.conflict_copy(dest, "created on this device and another device")?;
                        return Ok(Room::Free);
                    }
                    return Ok(Room::Wait);
                }
                Ok(Room::Taken)
            }
        }
    }

    /// Creates a remote folder or file locally at `dest` (or a free sibling
    /// name if `dest` belongs to another file). Returns where it was placed.
    fn materialize(
        &mut self,
        remote: &Remote,
        dest: RelPath,
        reuse: Option<&Path>,
        prefetched: Option<&[u8]>,
        apply: &mut Apply,
    ) -> Result<Option<(RelPath, Option<Fingerprint>)>> {
        let dest = match self.make_room(&dest, remote, apply)? {
            Room::Wait => return Ok(None),
            Room::Adopt(fp) => return Ok(Some((dest, fp))),
            Room::Free => dest,
            // This file loses the name; the next push commits its new name.
            Room::Taken => self.unique_sibling(&dest)?,
        };
        if remote.data.kind == Kind::Folder {
            fs::create_dir_all(self.disk(&dest))
                .with_context(|| format!("cannot create folder {}", dest.as_string()))?;
            return Ok(Some((dest, None)));
        }
        let fp = self.write_file(&remote.data, &dest, reuse, prefetched, None)?;
        Ok(Some((dest, Some(fp))))
    }

    /// Moves an unchanged local item to the path the remote revision names.
    fn move_local(
        &mut self,
        from: &RelPath,
        dest: RelPath,
        remote: &Remote,
        apply: &mut Apply,
    ) -> Result<Option<RelPath>> {
        if from == &dest {
            return Ok(Some(dest));
        }
        let dest = if collision_eq(from, &dest) {
            match fs::symlink_metadata(self.disk(&dest)) {
                Ok(_) => {
                    let source_id = fs_id::file_id_of(&self.disk(from));
                    if source_id.is_some() && source_id == fs_id::file_id_of(&self.disk(&dest)) {
                        dest
                    } else {
                        // A case-insensitive claim can hide a distinct file on a
                        // case-sensitive volume. Keep it and move beside it.
                        self.unique_sibling(&dest)?
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => dest,
                Err(error) => return Err(error).context("cannot inspect the move destination"),
            }
        } else {
            match self.make_room(&dest, remote, apply)? {
                Room::Wait => return Ok(None),
                Room::Free => dest,
                Room::Adopt(_) | Room::Taken => self.unique_sibling(&dest)?,
            }
        };
        if let Some(parent) = self.disk(&dest).parent() {
            fs::create_dir_all(parent)?;
        }
        fs::rename(self.disk(from), self.disk(&dest))
            .with_context(|| format!("cannot move {} to {}", from.as_string(), dest.as_string()))?;
        Ok(Some(dest))
    }

    /// Removes an unchanged local item after a remote deletion. Files go to the
    /// sync trash; folders are removed only when empty. Returns `true` if the
    /// item was kept (a non-empty folder), which the next push resurrects.
    fn remove_local(
        &mut self,
        path: &RelPath,
        kind: Kind,
        fp: Option<Fingerprint>,
    ) -> Result<bool> {
        let disk = self.disk(path);
        if kind == Kind::Folder {
            return match fs::remove_dir(&disk) {
                Ok(()) => {
                    self.report.removed_local += 1;
                    Ok(false)
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
                Err(_) => Ok(true),
            };
        }
        let current = fs::symlink_metadata(&disk).ok().map(|m| fingerprint(&m));
        if current.is_none() {
            return Ok(false);
        }
        anyhow::ensure!(
            current == fp,
            "{} changed while syncing; it will be checked again",
            path.as_string()
        );
        trash::move_to_trash(self.ctx.root, &mut self.trash_dir, &disk, path)?;
        self.report.removed_local += 1;
        Ok(false)
    }

    fn fetch_file_bytes(&self, data: &RevisionData, reuse: Option<&Path>) -> Result<Vec<u8>> {
        let ids = data.chunk_ids()?;
        let needed: HashSet<ChunkId> = ids.iter().copied().collect();
        let local = reuse
            .map(|path| self.local_chunks(path, &needed))
            .unwrap_or_default();
        let mut out = Vec::with_capacity(data.size as usize);
        for window in ids.chunks(DOWNLOAD_WINDOW) {
            self.check()?;
            let missing: Vec<ChunkId> = window
                .iter()
                .filter(|id| !local.contains_key(*id))
                .copied()
                .collect::<HashSet<_>>()
                .into_iter()
                .collect();
            let fetched = self.fetch_chunks(&missing)?;
            for id in window {
                let bytes = local
                    .get(id)
                    .or_else(|| fetched.get(id))
                    .ok_or_else(|| anyhow!("a chunk of {} is missing", data.name))?;
                out.extend_from_slice(bytes);
            }
        }
        anyhow::ensure!(
            out.len() as u64 == data.size,
            "downloaded file has the wrong size"
        );
        Ok(out)
    }

    /// Downloads a file revision to `dest` through a temporary file. If
    /// `replace` is set, the existing file must still have that fingerprint;
    /// it is moved to the trash first. `reuse` is a local file whose matching
    /// chunks are used instead of downloading them (delta transfer).
    fn write_file(
        &mut self,
        data: &RevisionData,
        dest: &RelPath,
        reuse: Option<&Path>,
        prefetched: Option<&[u8]>,
        replace: Option<Fingerprint>,
    ) -> Result<Fingerprint> {
        let disk = self.disk(dest);
        let parent = disk.parent().context("invalid destination")?.to_path_buf();
        fs::create_dir_all(&parent)
            .with_context(|| format!("cannot create folder for {}", dest.as_string()))?;
        let mut staged = mochi_platform::fs_atomic::StagedFile::with_prefix(&disk, TEMP_PREFIX)?;
        {
            let out = staged.file_mut();
            if let Some(bytes) = prefetched {
                anyhow::ensure!(
                    bytes.len() as u64 == data.size,
                    "downloaded file has the wrong size"
                );
                out.write_all(bytes)?;
            } else {
                let ids = data.chunk_ids()?;
                let needed: HashSet<ChunkId> = ids.iter().copied().collect();
                let local = reuse
                    .map(|path| self.local_chunks(path, &needed))
                    .unwrap_or_default();
                let mut size = 0u64;
                for window in ids.chunks(DOWNLOAD_WINDOW) {
                    self.check()?;
                    let missing: Vec<ChunkId> = window
                        .iter()
                        .filter(|id| !local.contains_key(*id))
                        .copied()
                        .collect::<HashSet<_>>()
                        .into_iter()
                        .collect();
                    let fetched = self.fetch_chunks(&missing)?;
                    for id in window {
                        let bytes = local
                            .get(id)
                            .or_else(|| fetched.get(id))
                            .ok_or_else(|| anyhow!("a chunk of {} is missing", dest.as_string()))?;
                        out.write_all(bytes)?;
                        size += bytes.len() as u64;
                    }
                }
                anyhow::ensure!(size == data.size, "downloaded file has the wrong size");
            }
            out.sync_all()?;
        }
        let mut trashed = None;
        if let Some(expected) = replace {
            let current = fs::symlink_metadata(&disk).ok().map(|m| fingerprint(&m));
            if current != Some(expected) {
                anyhow::bail!(
                    "{} changed while syncing; it will be checked again",
                    dest.as_string()
                );
            }
            trashed = Some(trash::move_to_trash(
                self.ctx.root,
                &mut self.trash_dir,
                &disk,
                dest,
            )?);
        }
        if let Err(error) = staged.commit_new(&disk) {
            if let Some(trashed) = trashed {
                // A newly created destination belongs to another writer.
                // Restore only when the destination is still absent.
                if mochi_platform::fs_atomic::publish_new_file(&trashed, &disk).is_ok() {
                    #[cfg(not(windows))]
                    let _ = fs::remove_file(trashed);
                }
            }
            return Err(error).with_context(|| format!("cannot write {}", dest.as_string()));
        }
        self.report.downloaded += 1;
        Ok(fingerprint(&fs::symlink_metadata(&disk)?))
    }

    fn local_chunks(&self, path: &Path, needed: &HashSet<ChunkId>) -> HashMap<ChunkId, Vec<u8>> {
        let mut out = HashMap::new();
        let Ok(file) = fs::File::open(path) else {
            return out;
        };
        for chunk in chunker::split_reader(file) {
            let Ok(chunk) = chunk else {
                break;
            };
            let id = chunker::chunk_id(self.ctx.keyring, &chunk);
            if needed.contains(&id) {
                out.insert(id, chunk);
            }
        }
        out
    }

    fn fetch_chunks(&self, ids: &[ChunkId]) -> Result<HashMap<ChunkId, Vec<u8>>> {
        let mut out = HashMap::new();
        let mut queue: Vec<ChunkId> = ids.to_vec();
        while !queue.is_empty() {
            self.check()?;
            let batch: Vec<ChunkId> = queue
                .iter()
                .take(self.ctx.limits.max_batch_ids.max(1))
                .copied()
                .collect();
            let records = self.ctx.client.fetch_chunks(&self.vault_hex, &batch)?;
            anyhow::ensure!(!records.is_empty(), "the server returned no chunks");
            for (id, blob) in records {
                let blob = blob.ok_or_else(|| {
                    anyhow!("chunk {} is missing on the server", &crypto::hex(&id)[..12])
                })?;
                let plain = chunker::decode(self.ctx.keyring, &self.ctx.vault, &id, &blob)?;
                out.insert(id, plain);
            }
            queue.retain(|id| !out.contains_key(id));
        }
        Ok(out)
    }

    /// Renames a local file to "name (conflict <device> <time>).ext" and logs it.
    fn conflict_copy(&mut self, path: &RelPath, reason: &str) -> Result<RelPath> {
        let device: String = self
            .ctx
            .options
            .device_name
            .chars()
            .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
            .take(32)
            .collect();
        let device = device.trim();
        let label = format!(
            "conflict {}{}",
            if device.is_empty() {
                String::new()
            } else {
                format!("{device} ")
            },
            chrono::Local::now().format("%Y-%m-%d %H%M")
        );
        let copy = self.sibling_with_label(path, &label)?;
        fs::rename(self.disk(path), self.disk(&copy))
            .with_context(|| format!("cannot keep a conflict copy of {}", path.as_string()))?;
        self.state
            .add_conflict(now_ms(), &path.as_string(), &copy.as_string(), reason)?;
        self.report.conflicts += 1;
        Ok(copy)
    }

    /// "name (2).ext", "name (3).ext", ... -- the first one free on disk.
    fn unique_sibling(&self, path: &RelPath) -> Result<RelPath> {
        for n in 2..1000 {
            let candidate = super::with_label(path, &n.to_string())?;
            if fs::symlink_metadata(self.disk(&candidate)).is_err() {
                return Ok(candidate);
            }
        }
        anyhow::bail!("no free name for {}", path.as_string())
    }

    fn sibling_with_label(&self, path: &RelPath, label: &str) -> Result<RelPath> {
        let first = super::with_label(path, label)?;
        if fs::symlink_metadata(self.disk(&first)).is_err() {
            return Ok(first);
        }
        for n in 2..1000 {
            let candidate = super::with_label(path, &format!("{label} {n}"))?;
            if fs::symlink_metadata(self.disk(&candidate)).is_err() {
                return Ok(candidate);
            }
        }
        anyhow::bail!("no free name for {}", path.as_string())
    }
}

fn write_atomic_bytes(disk: &Path, bytes: &[u8]) -> Result<()> {
    let mut staged = mochi_platform::fs_atomic::StagedFile::with_prefix(disk, TEMP_PREFIX)?;
    staged.file_mut().write_all(bytes)?;
    staged
        .commit(disk)
        .with_context(|| format!("cannot replace {}", disk.display()))
}

fn detect_local_relocations(
    entries: &HashMap<FileId, Entry>,
    scan: &Scan,
    claims: &mut HashMap<String, FileId>,
) -> HashMap<FileId, RelPath> {
    let mut present_paths: HashSet<&str> = HashSet::new();
    for entry in entries.values() {
        if entry.data.deleted {
            continue;
        }
        if let Some(path) = entry.path.as_deref() {
            if scan
                .items
                .get(path)
                .is_some_and(|item| item.kind == entry.data.kind)
            {
                present_paths.insert(path);
            }
        }
    }

    let mut missing_counts: HashMap<(bool, &str), usize> = HashMap::new();
    let mut missing_map: HashMap<(bool, &str), &Entry> = HashMap::new();
    for entry in entries.values() {
        if entry.data.deleted {
            continue;
        }
        let Some(path) = entry.path.as_deref() else {
            continue;
        };
        if present_paths.contains(path) || scan.skipped.contains(path) {
            continue;
        }
        let Some(fs_id) = entry.fs_id.as_deref() else {
            continue;
        };
        let key = (entry.data.kind == Kind::Folder, fs_id);
        *missing_counts.entry(key).or_default() += 1;
        missing_map.insert(key, entry);
    }

    let mut scan_counts: HashMap<(bool, &str), usize> = HashMap::new();
    let mut scan_map: HashMap<(bool, &str), &str> = HashMap::new();
    for (path, item) in &scan.items {
        if present_paths.contains(path.as_str()) {
            continue;
        }
        let Some(fs_id) = item.fs_id.as_deref() else {
            continue;
        };
        let key = (item.kind == Kind::Folder, fs_id);
        *scan_counts.entry(key).or_default() += 1;
        scan_map.insert(key, path.as_str());
    }

    let mut relocated = HashMap::new();
    for (key, entry) in missing_map {
        if missing_counts.get(&key) != Some(&1) || scan_counts.get(&key) != Some(&1) {
            continue;
        }
        let Some(&new_path) = scan_map.get(&key) else {
            continue;
        };
        let Ok(rel) = RelPath::parse(new_path) else {
            continue;
        };
        claims.retain(|_, id| *id != entry.file_id);
        claims.insert(paths::collision_key(new_path), entry.file_id);
        relocated.insert(entry.file_id, rel);
    }
    relocated
}
