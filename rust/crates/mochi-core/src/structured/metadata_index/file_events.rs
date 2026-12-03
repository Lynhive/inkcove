//! 将文件监听器的变更批次原子应用到元数据索引，不向外暴露中间链接状态。

use crate::paths::is_link_or_junction;
use crate::paths::path_components_key as path_components;
use crate::paths::path_is_within;
use crate::paths::same_path;

use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use crate::note_parser::{self, MAX_INDEXABLE_FILE_SIZE};
use crate::watcher::{WatchChangeType, WatchEvent};
use anyhow::{Context, Result};
use rusqlite::TransactionBehavior;

use super::{
    extension_of, mtime_millis, remove_note_in, resolve_links_in, strip_unc_prefix,
    MetadataIndexService,
};

impl MetadataIndexService {
    /// Merges watcher events retained after an indexing failure with the next batch.
    ///
    /// The retry list represents the net pending index mutation, not an audit log. In
    /// particular, if a rename destination is itself renamed or removed before the failed
    /// batch can be applied, keep the original source removal but stop requiring the obsolete
    /// intermediate destination to be readable. Repeated changes to the same path are folded
    /// so a long-lived transient failure does not retain every watcher tick.
    pub fn merge_file_events_for_retry(retry: &mut Vec<WatchEvent>, incoming: &[WatchEvent]) {
        for event in incoming {
            merge_retry_event(retry, event.clone());
        }
    }

    /// Applies one coalesced watcher batch in one SQLite transaction, then resolves links once
    /// against the final tree. `WatchEvent::path` is the destination for rename events.
    pub fn apply_file_events(&self, events: &[WatchEvent]) -> Result<usize> {
        if events.is_empty() {
            return Ok(0);
        }

        let mut upserts = Vec::new();
        let mut removals = Vec::new();
        let mut removal_roots = Vec::new();
        let mut subtree_roots = Vec::new();
        let mut required_reads = Vec::new();

        for event in events {
            match event.kind {
                WatchChangeType::Add | WatchChangeType::Change => {
                    // Keep explicit paths, including hidden `.note.md.sub` children. Directory
                    // discovery applies the usual hidden/ignored-directory exclusions below.
                    upserts.push(event.path.clone());
                    let resolved = self.resolve_query_path(&event.path);
                    if note_parser::indexable_extensions()
                        .contains(extension_of(&resolved).as_str())
                        && self.is_inside_workspace(&resolved)
                    {
                        // Watcher batches are retried. Unlike a best-effort full index, a
                        // transiently unreadable changed file must fail the transaction so its
                        // old indexed contents remain available until the next event batch.
                        required_reads.push(event.path.clone());
                    }
                }
                WatchChangeType::Unlink => {
                    // AI file tools may only know that a path disappeared, not whether it was a
                    // file or a directory. Exact and descendant matching are both safe here.
                    removals.push(event.path.clone());
                    removal_roots.push(event.path.clone());
                }
                WatchChangeType::AddDir => subtree_roots.push((event.path.clone(), true)),
                WatchChangeType::UnlinkDir => removal_roots.push(event.path.clone()),
                WatchChangeType::Rename => {
                    if let Some(old_path) = &event.old_path {
                        removals.push(old_path.clone());
                        removal_roots.push(old_path.clone());
                    }
                    upserts.push(event.path.clone());
                    let metadata = std::fs::symlink_metadata(&event.path).with_context(|| {
                        format!("重命名目标暂不可访问: {}", event.path.display())
                    })?;
                    if metadata.file_type().is_dir() && !is_link_or_junction(&metadata) {
                        subtree_roots.push((event.path.clone(), true));
                    } else if note_parser::indexable_extensions()
                        .contains(extension_of(&event.path).as_str())
                    {
                        required_reads.push(event.path.clone());
                    }
                }
                WatchChangeType::RenameDir => {
                    if let Some(old_path) = &event.old_path {
                        removal_roots.push(old_path.clone());
                    }
                    subtree_roots.push((event.path.clone(), true));
                }
            }
        }

        for (root, require_reads) in subtree_roots {
            let Some(root) = discoverable_directory_root(&self.workspace_path, &root)? else {
                continue;
            };
            let mut discovered = Vec::new();
            walk_indexable_files(&self.workspace_path, &root, &mut discovered, None)?;
            if require_reads {
                required_reads.extend(discovered.iter().cloned());
            }
            upserts.extend(discovered);
        }

        apply_index_mutations(self, upserts, removals, removal_roots, required_reads)
    }
}

fn merge_retry_event(events: &mut Vec<WatchEvent>, event: WatchEvent) {
    match event.kind {
        WatchChangeType::Rename | WatchChangeType::RenameDir => {
            let Some(from) = event.old_path.clone() else {
                push_retry_update(events, event);
                return;
            };

            // A later move of a failed move's destination supersedes the intermediate
            // destination. Preserve the first source so the eventual transaction removes the
            // path that is still present in the index. Keep an explicit deletion for the
            // intermediate destination too: it may have replaced a note that was indexed before
            // the first rename was observed.
            if let Some(index) = events.iter().rposition(|pending| {
                is_rename(pending.kind)
                    && same_path(&pending.path, &from)
                    && pending.old_path.is_some()
            }) {
                let previous = events[index].clone();
                let source = previous.old_path.clone().expect("checked above");
                let intermediate = previous.path.clone();
                let was_dir = previous.kind == WatchChangeType::RenameDir;
                let is_dir = event.kind == WatchChangeType::RenameDir;
                let mut merged = Vec::with_capacity(events.len() + 2);
                for (pending_index, pending) in events.iter().enumerate() {
                    if pending_index == index {
                        merged.push(WatchEvent::new(
                            WatchChangeType::Unlink,
                            intermediate.clone(),
                        ));
                        if was_dir && !is_dir {
                            // The original source was a directory but the final object is a file.
                            merged.push(WatchEvent::new(WatchChangeType::Unlink, source.clone()));
                            merged.push(event.clone());
                        } else {
                            merged.push(WatchEvent::renamed(
                                source.clone(),
                                event.path.clone(),
                                is_dir,
                            ));
                        }
                    } else if let Some(pending) =
                        event_after_intermediate_rename(pending, &intermediate)
                    {
                        merged.push(pending);
                    }
                }
                *events = merged;
                return;
            }

            // A move within a pending directory rename is represented by its final subtree
            // scan. A move out of that subtree must remain so the external destination is
            // indexed; its old path is harmless because the parent rename removes the source
            // subtree as a whole.
            if events.iter().any(|pending| {
                pending.kind == WatchChangeType::RenameDir
                    && crate::paths::path_is_within(&pending.path, &from)
                    && crate::paths::path_is_within(&pending.path, &event.path)
            }) {
                return;
            }

            // A fresh directory rename subsumes changes already made inside its old tree.
            // Keep moves that left the tree; convert moves into it to a source deletion because
            // the final subtree scan will index their destination.
            if event.kind == WatchChangeType::RenameDir {
                *events = events
                    .iter()
                    .filter_map(|pending| event_after_intermediate_rename(pending, &from))
                    .collect();
            }

            // A repeated notification for the same original source only needs its latest
            // destination. This also keeps case-only Windows spellings in the newest event.
            if let Some(index) = events.iter().rposition(|pending| {
                is_rename(pending.kind)
                    && pending
                        .old_path
                        .as_deref()
                        .is_some_and(|old| same_path(old, &from))
            }) {
                let previous = events[index].clone();
                let source = previous.old_path.clone().expect("checked above");
                let previous_destination = previous.path.clone();
                let mut merged = Vec::with_capacity(events.len() + 1);
                for (pending_index, pending) in events.iter().enumerate() {
                    if pending_index == index {
                        merged.push(WatchEvent::new(
                            WatchChangeType::Unlink,
                            previous_destination.clone(),
                        ));
                        merged.push(WatchEvent::renamed(
                            source.clone(),
                            event.path.clone(),
                            event.kind == WatchChangeType::RenameDir,
                        ));
                    } else if let Some(pending) =
                        event_after_intermediate_rename(pending, &previous_destination)
                    {
                        merged.push(pending);
                    }
                }
                *events = merged;
                return;
            }

            events.push(event);
        }
        WatchChangeType::Unlink | WatchChangeType::UnlinkDir => {
            if events.iter().any(|pending| {
                pending.kind == WatchChangeType::RenameDir
                    && !same_path(&event.path, &pending.path)
                    && crate::paths::path_is_within(&pending.path, &event.path)
            }) {
                // Deleting a child of a pending moved directory is visible to its final walk.
                return;
            }
            *events = events
                .iter()
                .filter_map(|pending| event_after_tree_deletion(pending, &event.path))
                .collect();
            push_retry_update(events, event);
        }
        WatchChangeType::Add | WatchChangeType::Change | WatchChangeType::AddDir => {
            if events.iter().any(|pending| {
                pending.kind == WatchChangeType::RenameDir
                    && crate::paths::path_is_within(&pending.path, &event.path)
            }) || events
                .iter()
                .any(|pending| is_rename(pending.kind) && same_path(&pending.path, &event.path))
            {
                // The final rename upsert already indexes this path (or its whole subtree).
                return;
            }
            push_retry_update(events, event);
        }
    }
}

/// Keeps only events that survive replacing or moving an intermediate tree. A move into the
/// final tree becomes a source deletion; the final directory scan indexes its destination.
fn event_after_intermediate_rename(event: &WatchEvent, intermediate: &Path) -> Option<WatchEvent> {
    if !crate::paths::path_is_within(intermediate, &event.path) {
        return Some(event.clone());
    }
    if let Some(old) = event.old_path.as_deref() {
        let old_under = crate::paths::path_is_within(intermediate, old);
        if old_under {
            return None;
        }
        // The final directory scan (or final file rename) indexes this destination. Keep only
        // its old source deletion.
        return Some(WatchEvent::new(WatchChangeType::Unlink, old.to_path_buf()));
    }
    None
}

/// Keeps events unaffected by deletion of a root. Moves out remain; moves into the deleted
/// tree become source removals because the destination cannot be indexed.
fn event_after_tree_deletion(event: &WatchEvent, root: &Path) -> Option<WatchEvent> {
    if !crate::paths::path_is_within(root, &event.path) {
        return Some(event.clone());
    }
    if let Some(old) = event.old_path.as_deref() {
        if !crate::paths::path_is_within(root, old) {
            return Some(WatchEvent::new(WatchChangeType::Unlink, old.to_path_buf()));
        }
    }
    None
}

fn push_retry_update(events: &mut Vec<WatchEvent>, event: WatchEvent) {
    if event.kind == WatchChangeType::AddDir
        && events.iter().any(|pending| {
            pending.kind == WatchChangeType::AddDir && same_path(&pending.path, &event.path)
        })
    {
        return;
    }
    if matches!(event.kind, WatchChangeType::Add | WatchChangeType::Change) {
        if let Some(index) = events.iter().rposition(|pending| {
            matches!(pending.kind, WatchChangeType::Add | WatchChangeType::Change)
                && same_path(&pending.path, &event.path)
        }) {
            events[index] = event;
            return;
        }
    }
    if matches!(
        event.kind,
        WatchChangeType::Unlink | WatchChangeType::UnlinkDir
    ) && events.iter().any(|pending| {
        matches!(
            pending.kind,
            WatchChangeType::Unlink | WatchChangeType::UnlinkDir
        ) && same_path(&pending.path, &event.path)
    }) {
        return;
    }
    events.push(event);
}

fn is_rename(kind: WatchChangeType) -> bool {
    matches!(kind, WatchChangeType::Rename | WatchChangeType::RenameDir)
}

/// Shared transaction path for `index_files` and watcher batches. Explicit removals are resolved
/// against stored paths so deleted/canonical paths and Windows case-only renames work together.
pub(super) fn apply_index_mutations(
    service: &MetadataIndexService,
    upserts: Vec<PathBuf>,
    removals: Vec<PathBuf>,
    removal_roots: Vec<PathBuf>,
    required_reads: Vec<PathBuf>,
) -> Result<usize> {
    let upserts: Vec<PathBuf> = upserts
        .into_iter()
        .map(|path| service.resolve_query_path(&path))
        .filter(|path| {
            note_parser::indexable_extensions().contains(extension_of(path).as_str())
                && service.is_inside_workspace(path)
        })
        .collect();
    let removals: Vec<PathBuf> = removals
        .iter()
        .map(|path| nearest_canonical_path(&service.workspace_path, path))
        .filter(|path| path_is_within(&service.workspace_path, path))
        .collect();
    let removal_roots: Vec<PathBuf> = removal_roots
        .iter()
        .map(|path| nearest_canonical_path(&service.workspace_path, path))
        .filter(|path| path_is_within(&service.workspace_path, path))
        .collect();
    let required_keys: HashSet<Vec<OsString>> = required_reads
        .iter()
        .map(|path| path_components(&service.resolve_query_path(path)))
        .collect();

    // Fail before opening the mutation transaction if a rename destination cannot be read.
    for path in &required_reads {
        preflight_required_read(service, path)?;
    }

    if upserts.is_empty()
        && removals.is_empty()
        && removal_roots.is_empty()
        && required_reads.is_empty()
    {
        return Ok(0);
    }

    let mut slot = service.lock();
    let conn = slot.as_mut().context("索引未打开：先调用 open()")?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut changed = 0usize;
    let mut removed_paths = HashSet::new();

    if !removals.is_empty() || !removal_roots.is_empty() {
        let indexed_paths = {
            let mut stmt = tx.prepare("SELECT path FROM notes")?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            rows.collect::<std::result::Result<Vec<_>, _>>()?
        };
        let exact_keys: HashSet<Vec<OsString>> =
            removals.iter().map(|path| path_components(path)).collect();
        let root_keys: Vec<Vec<OsString>> = removal_roots
            .iter()
            .map(|path| path_components(path))
            .collect();

        for stored_path in indexed_paths {
            // Stored paths were canonicalized on write. Match lexically so a large index never
            // triggers filesystem calls while holding the database lock.
            let components = path_components(Path::new(&stored_path));
            let explicitly_removed = exact_keys.contains(&components);
            let under_removed_root = root_keys.iter().any(|root| components.starts_with(root));
            if (explicitly_removed || under_removed_root)
                && removed_paths.insert(stored_path.clone())
            {
                changed += usize::from(remove_note_in(&tx, Path::new(&stored_path))?);
            }
        }
    }

    let mut seen = HashSet::new();
    for file_path in upserts {
        if !seen.insert(file_path.to_string_lossy().to_lowercase()) {
            continue;
        }
        let meta = match std::fs::metadata(&file_path) {
            Ok(meta) => meta,
            Err(error) if required_keys.contains(&path_components(&file_path)) => {
                return Err(error)
                    .with_context(|| format!("文件事件目标暂不可访问: {}", file_path.display()));
            }
            Err(error) => {
                if error.kind() == std::io::ErrorKind::NotFound {
                    changed += usize::from(remove_note_in(&tx, &file_path)?);
                }
                continue;
            }
        };
        if meta.len() > MAX_INDEXABLE_FILE_SIZE {
            changed += usize::from(remove_note_in(&tx, &file_path)?);
            continue;
        }
        // A transient read error must not erase a previously indexed note.
        let content = match std::fs::read_to_string(&file_path) {
            Ok(content) => content,
            Err(error) if required_keys.contains(&path_components(&file_path)) => {
                return Err(error).with_context(|| {
                    format!("无法读取文件事件目标索引文件: {}", file_path.display())
                });
            }
            Err(_) => continue,
        };
        service.write_note(
            &tx,
            &file_path,
            &content,
            meta.len() as i64,
            mtime_millis(&meta),
        )?;
        changed += 1;
    }

    if changed > 0 {
        resolve_links_in(&tx)?;
    }
    tx.commit()?;
    Ok(changed)
}

pub(super) fn collect_indexable_files(root: &Path, cancelled: &AtomicBool) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    walk_indexable_files(root, root, &mut files, Some(cancelled))?;
    Ok(files)
}

fn walk_indexable_files(
    workspace: &Path,
    dir: &Path,
    out: &mut Vec<PathBuf>,
    cancelled: Option<&AtomicBool>,
) -> Result<()> {
    super::check_index_cancellation(cancelled)?;
    let entries =
        std::fs::read_dir(dir).with_context(|| format!("无法读取监视目录: {}", dir.display()))?;
    for entry in entries {
        super::check_index_cancellation(cancelled)?;
        let entry = entry.with_context(|| format!("无法读取目录条目: {}", dir.display()))?;
        let path = entry.path();
        let metadata = std::fs::symlink_metadata(&path)
            .with_context(|| format!("无法检查监视路径: {}", path.display()))?;
        if is_link_or_junction(&metadata) {
            continue;
        }
        if is_ignored_directory(workspace, &path, &metadata) {
            continue;
        }
        if metadata.file_type().is_dir() {
            walk_indexable_files(workspace, &path, out, cancelled)?;
        } else if metadata.file_type().is_file()
            && note_parser::indexable_extensions().contains(extension_of(&path).as_str())
        {
            out.push(path);
        }
    }
    Ok(())
}

fn discoverable_directory_root(workspace: &Path, path: &Path) -> Result<Option<PathBuf>> {
    let absolute = absolute_lexical_path(workspace, path);
    let workspace_components = path_components(workspace);
    let components = path_components(&absolute);
    if !components.starts_with(&workspace_components) {
        return Ok(None);
    }

    let relative_components = &components[workspace_components.len()..];
    if relative_components.is_empty() {
        return Ok(None);
    }
    let root_metadata = std::fs::symlink_metadata(&absolute)
        .with_context(|| format!("重命名目录暂不可访问: {}", absolute.display()))?;
    if is_link_or_junction(&root_metadata) {
        return Ok(None);
    }
    if is_ignored_directory(workspace, &absolute, &root_metadata) {
        return Ok(None);
    }

    let mut current = absolute.as_path();
    loop {
        let metadata = std::fs::symlink_metadata(current)
            .with_context(|| format!("重命名目录暂不可访问: {}", current.display()))?;
        if is_link_or_junction(&metadata) {
            return Ok(None);
        }
        if !metadata.file_type().is_dir() {
            anyhow::bail!("重命名目录路径不是目录: {}", current.display());
        }
        if path_components(current) == workspace_components {
            break;
        }
        let Some(parent) = current.parent() else {
            return Ok(None);
        };
        current = parent;
    }

    let canonical = absolute
        .canonicalize()
        .with_context(|| format!("重命名目录暂不可访问: {}", absolute.display()))?;
    let canonical = strip_unc_prefix(canonical);
    if path_is_within(workspace, &canonical) {
        Ok(Some(canonical))
    } else {
        Ok(None)
    }
}

fn preflight_required_read(service: &MetadataIndexService, path: &Path) -> Result<()> {
    let resolved = service.resolve_query_path(path);
    anyhow::ensure!(
        service.is_inside_workspace(&resolved),
        "文件事件目标在工作区外: {}",
        resolved.display()
    );
    let metadata = std::fs::metadata(&resolved)
        .with_context(|| format!("文件事件目标暂不可访问: {}", resolved.display()))?;
    if metadata.len() > MAX_INDEXABLE_FILE_SIZE {
        return Ok(());
    }
    std::fs::read_to_string(&resolved)
        .with_context(|| format!("无法读取文件事件目标索引文件: {}", resolved.display()))?;
    Ok(())
}

fn is_ignored_directory(workspace: &Path, path: &Path, metadata: &std::fs::Metadata) -> bool {
    if metadata.file_type().is_dir()
        && path
            .file_name()
            .is_some_and(|name| is_subdocument_dir_name(&name.to_string_lossy()))
    {
        return path
            .parent()
            .is_some_and(|parent| crate::watcher::is_ignored(workspace, parent));
    }
    crate::watcher::is_ignored(workspace, path)
}

fn is_subdocument_dir_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.starts_with('.') && lower.ends_with(".sub") && lower.len() > ".sub".len() + 1
}

fn nearest_canonical_path(workspace: &Path, path: &Path) -> PathBuf {
    let absolute = absolute_lexical_path(workspace, path);

    let mut ancestor = absolute.as_path();
    let mut suffix = Vec::<OsString>::new();
    loop {
        if let Ok(canonical) = ancestor.canonicalize() {
            let mut resolved = strip_unc_prefix(canonical);
            for part in suffix.iter().rev() {
                resolved.push(part);
            }
            return resolved.components().collect();
        }
        let Some(name) = ancestor.file_name() else {
            return absolute;
        };
        suffix.push(name.to_os_string());
        let Some(parent) = ancestor.parent() else {
            return absolute;
        };
        ancestor = parent;
    }
}

fn absolute_lexical_path(workspace: &Path, path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        workspace.join(path)
    };
    crate::watcher::normalize_path(&strip_unc_prefix(absolute))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::*;

    struct Fixture(crate::test_support::TempWorkspace);

    impl Fixture {
        fn new(tag: &str) -> Self {
            Self(crate::test_support::TempWorkspace::new(tag))
        }

        fn write(&self, relative: &str, content: &str) -> PathBuf {
            let path = self.0.join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(&path, content).unwrap();
            path
        }

        fn service(&self) -> MetadataIndexService {
            let service = MetadataIndexService::new(&self.0);
            service.open().unwrap();
            service
        }
    }

    fn event(kind: WatchChangeType, path: PathBuf) -> WatchEvent {
        WatchEvent::new(kind, path)
    }

    #[test]
    fn rename_moves_note_index_and_resolves_final_backlinks() {
        let fixture = Fixture::new("rename-note");
        let old = fixture.write("temporary.md", "old body");
        let source = fixture.write("source.md", "[[final]]");
        let service = fixture.service();
        service.run_full_index().unwrap();

        let new = fixture.0.join("final.md");
        fs::rename(&old, &new).unwrap();
        let renamed = WatchEvent::renamed(old.clone(), new.clone(), false);
        assert_eq!(service.apply_file_events(&[renamed]).unwrap(), 2);

        let paths: Vec<String> = service
            .list_indexed_files()
            .into_iter()
            .map(|candidate| candidate.rel_path)
            .collect();
        let mut sorted_paths = paths;
        sorted_paths.sort();
        assert_eq!(sorted_paths, ["final.md", "source.md"]);
        let backlinks = service.get_backlinks(&new).unwrap();
        assert_eq!(backlinks.len(), 1);
        assert_eq!(
            backlinks[0].source_path,
            strip_unc_prefix(source.canonicalize().unwrap())
        );
        let matches = service.find_fts_candidates(&["old".into()], 10).unwrap();
        assert_eq!(
            matches.len(),
            1,
            "the moved note still has its original body"
        );
        assert_eq!(matches[0].rel_path, "final.md");
    }

    #[test]
    fn rename_directory_removes_only_the_exact_old_prefix_and_indexes_new_tree() {
        let fixture = Fixture::new("rename-directory");
        fixture.write("notes/sub/one.md", "old subtree");
        fixture.write("notes-two/keep.md", "neighbor remains");
        let service = fixture.service();
        service.run_full_index().unwrap();

        let new_dir = fixture.0.join("archive");
        fs::rename(fixture.0.join("notes"), &new_dir).unwrap();
        let renamed = WatchEvent::renamed(fixture.0.join("notes"), new_dir.clone(), true);
        assert_eq!(service.apply_file_events(&[renamed]).unwrap(), 2);

        let paths: Vec<String> = service
            .list_indexed_files()
            .into_iter()
            .map(|candidate| candidate.rel_path)
            .collect();
        let mut sorted_paths = paths;
        sorted_paths.sort();
        assert_eq!(sorted_paths, ["archive/sub/one.md", "notes-two/keep.md"]);
    }

    #[test]
    fn rename_with_unknown_directory_kind_discovers_destination_tree() {
        let fixture = Fixture::new("rename-kind-fallback");
        fixture.write("before/nested/note.md", "moved subtree");
        let service = fixture.service();
        service.run_full_index().unwrap();
        let old_dir = fixture.0.join("before");
        let new_dir = fixture.0.join("after");
        fs::rename(&old_dir, &new_dir).unwrap();

        let renamed = WatchEvent::renamed(old_dir, new_dir, false);
        assert_eq!(service.apply_file_events(&[renamed]).unwrap(), 2);
        let paths = service.list_indexed_files();
        assert_eq!(paths.len(), 1);
        assert_eq!(paths[0].rel_path, "after/nested/note.md");
    }

    #[test]
    fn directory_delete_removes_indexed_descendants() {
        let fixture = Fixture::new("delete-directory");
        fixture.write("gone/one.md", "deleted");
        fixture.write("gone/deep/two.md", "deleted too");
        fixture.write("unknown-kind/deep/three.md", "deleted by path hint");
        fixture.write("keep.md", "survives");
        let service = fixture.service();
        service.run_full_index().unwrap();

        fs::remove_dir_all(fixture.0.join("gone")).unwrap();
        fs::remove_dir_all(fixture.0.join("unknown-kind")).unwrap();
        assert_eq!(
            service
                .apply_file_events(&[
                    event(WatchChangeType::UnlinkDir, fixture.0.join("gone")),
                    event(WatchChangeType::Unlink, fixture.0.join("unknown-kind")),
                ])
                .unwrap(),
            3
        );
        let paths: Vec<String> = service
            .list_indexed_files()
            .into_iter()
            .map(|candidate| candidate.rel_path)
            .collect();
        assert_eq!(paths, ["keep.md"]);
    }

    #[test]
    fn change_reindexes_atomic_replacement_and_updates_backlink_graph() {
        let fixture = Fixture::new("replacement");
        let target = fixture.write("target.md", "target body\n");
        let source = fixture.write("source.md", "no links yet\n");
        let service = fixture.service();
        service.run_full_index().unwrap();
        assert!(service.get_backlinks(&target).unwrap().is_empty());

        let replacement = fixture.0.join("replacement.tmp");
        fs::write(&replacement, "[[target]]\n").unwrap();
        fs::remove_file(&source).unwrap();
        fs::rename(&replacement, &source).unwrap();
        service
            .apply_file_events(&[event(WatchChangeType::Change, source.clone())])
            .unwrap();

        let backlinks = service.get_backlinks(&target).unwrap();
        assert_eq!(backlinks.len(), 1);
        assert_eq!(
            backlinks[0].source_path,
            strip_unc_prefix(source.canonicalize().unwrap())
        );
        assert_eq!(backlinks[0].source_title, "source");
    }

    #[test]
    fn rename_to_unindexable_suffix_clears_old_note() {
        let fixture = Fixture::new("suffix-change");
        let old = fixture.write("note.md", "indexed body");
        let service = fixture.service();
        service.run_full_index().unwrap();
        let new = fixture.0.join("note.png");
        fs::rename(&old, &new).unwrap();

        let renamed = WatchEvent::renamed(old.clone(), new.clone(), false);
        assert_eq!(service.apply_file_events(&[renamed]).unwrap(), 1);
        assert!(service.list_indexed_files().is_empty());
        assert!(service
            .find_fts_candidates(&["indexed".into()], 10)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn retry_composes_rename_chain_and_removes_intermediate_index_entry() {
        let fixture = Fixture::new("retry-rename-chain");
        let old = fixture.write("a.md", "moved note");
        let intermediate = fixture.write("b.md", "replaced note");
        let service = fixture.service();
        service.run_full_index().unwrap();

        let moved_content = fs::read_to_string(&old).unwrap();
        fs::remove_file(&intermediate).unwrap();
        fs::rename(&old, &intermediate).unwrap();
        let first = WatchEvent::renamed(old, intermediate.clone(), false);
        let mut retry = Vec::new();
        MetadataIndexService::merge_file_events_for_retry(&mut retry, &[first.clone()]);
        fs::remove_file(&intermediate).unwrap();
        assert!(service.apply_file_events(&retry).is_err());

        let final_path = fixture.0.join("c.md");
        fs::write(&final_path, moved_content).unwrap();
        MetadataIndexService::merge_file_events_for_retry(
            &mut retry,
            &[WatchEvent::renamed(intermediate.clone(), final_path, false)],
        );
        assert!(!retry.iter().any(|event| {
            matches!(
                event.kind,
                WatchChangeType::Rename | WatchChangeType::RenameDir
            ) && same_path(&event.path, &intermediate)
        }));
        service.apply_file_events(&retry).unwrap();

        let paths: Vec<String> = service
            .list_indexed_files()
            .into_iter()
            .map(|candidate| candidate.rel_path)
            .collect();
        assert_eq!(paths, ["c.md"]);
    }

    #[test]
    fn retry_removes_original_source_when_rename_destination_is_deleted() {
        let fixture = Fixture::new("retry-rename-delete");
        let old = fixture.write("old.md", "deleted note");
        let service = fixture.service();
        service.run_full_index().unwrap();
        let intermediate = fixture.0.join("intermediate.md");
        fs::rename(&old, &intermediate).unwrap();

        let mut retry = Vec::new();
        MetadataIndexService::merge_file_events_for_retry(
            &mut retry,
            &[WatchEvent::renamed(
                old.clone(),
                intermediate.clone(),
                false,
            )],
        );
        fs::remove_file(&intermediate).unwrap();
        assert!(service.apply_file_events(&retry).is_err());
        MetadataIndexService::merge_file_events_for_retry(
            &mut retry,
            &[event(WatchChangeType::Unlink, intermediate)],
        );
        service.apply_file_events(&retry).unwrap();
        assert!(service.list_indexed_files().is_empty());
    }

    #[test]
    fn retry_composes_directory_rename_chain_and_indexes_final_subtree() {
        let fixture = Fixture::new("retry-directory-chain");
        fixture.write("a/nested/note.md", "moved subtree");
        let service = fixture.service();
        service.run_full_index().unwrap();
        let a = fixture.0.join("a");
        let b = fixture.0.join("b");
        let c = fixture.0.join("c");
        fs::rename(&a, &b).unwrap();
        fs::rename(&b, &c).unwrap();

        let mut retry = Vec::new();
        MetadataIndexService::merge_file_events_for_retry(
            &mut retry,
            &[WatchEvent::renamed(a.clone(), b.clone(), true)],
        );
        assert!(service.apply_file_events(&retry).is_err());
        MetadataIndexService::merge_file_events_for_retry(
            &mut retry,
            &[WatchEvent::renamed(b, c, true)],
        );
        service.apply_file_events(&retry).unwrap();

        let paths: Vec<String> = service
            .list_indexed_files()
            .into_iter()
            .map(|candidate| candidate.rel_path)
            .collect();
        assert_eq!(paths, ["c/nested/note.md"]);
    }

    #[test]
    fn retry_directory_rename_followed_by_delete_removes_original_descendants() {
        let fixture = Fixture::new("retry-directory-delete");
        fixture.write("old/nested/note.md", "deleted subtree");
        let service = fixture.service();
        service.run_full_index().unwrap();
        let old = fixture.0.join("old");
        let intermediate = fixture.0.join("intermediate");
        fs::rename(&old, &intermediate).unwrap();

        let mut retry = Vec::new();
        MetadataIndexService::merge_file_events_for_retry(
            &mut retry,
            &[WatchEvent::renamed(old, intermediate.clone(), true)],
        );
        fs::remove_dir_all(&intermediate).unwrap();
        assert!(service.apply_file_events(&retry).is_err());
        MetadataIndexService::merge_file_events_for_retry(
            &mut retry,
            &[event(WatchChangeType::UnlinkDir, intermediate)],
        );
        service.apply_file_events(&retry).unwrap();
        assert!(service.list_indexed_files().is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn case_only_rename_replaces_the_stored_windows_path_spelling() {
        let fixture = Fixture::new("case-only-rename");
        let old = fixture.write("Note.md", "case-only body");
        let service = fixture.service();
        service.run_full_index().unwrap();
        let new = fixture.0.join("note.md");
        fs::rename(&old, &new).unwrap();

        let renamed = WatchEvent::renamed(old.clone(), new.clone(), false);
        service.apply_file_events(&[renamed]).unwrap();
        let paths = service.list_indexed_files();
        assert_eq!(paths.len(), 1);
        assert_eq!(paths[0].rel_path, "note.md");
    }

    #[test]
    fn explicit_hidden_subdocument_file_event_is_indexed() {
        let fixture = Fixture::new("hidden-subdocument");
        let child = fixture.write(".parent.md.sub/child.md", "child body");
        let service = fixture.service();
        assert_eq!(
            service
                .apply_file_events(&[event(WatchChangeType::Add, child.clone())])
                .unwrap(),
            1
        );
        assert_eq!(service.list_indexed_files().len(), 1);
    }

    #[test]
    fn directory_rename_discovers_hidden_subdocument_descendants() {
        let fixture = Fixture::new("rename-hidden-subdocument");
        let child = fixture.write("old/.parent.md.sub/child.md", "subdocument body");
        fixture.write("old/.ordinary-hidden/hidden.md", "must stay hidden");
        fixture.write("old/.mochi/ignored.md", "must stay ignored");
        let service = fixture.service();
        assert_eq!(service.run_full_index().unwrap(), 1);
        assert_eq!(
            service
                .apply_file_events(&[event(WatchChangeType::Add, child)])
                .unwrap(),
            1
        );

        let new_dir = fixture.0.join("new");
        fs::rename(fixture.0.join("old"), &new_dir).unwrap();
        let renamed = WatchEvent::renamed(fixture.0.join("old"), new_dir, true);
        assert_eq!(service.apply_file_events(&[renamed]).unwrap(), 2);
        let paths = service.list_indexed_files();
        assert_eq!(paths.len(), 1);
        assert_eq!(paths[0].rel_path, "new/.parent.md.sub/child.md");
        assert_eq!(service.run_full_index().unwrap(), 0);
        assert_eq!(
            service.list_indexed_files()[0].rel_path,
            "new/.parent.md.sub/child.md"
        );
    }

    #[test]
    fn extended_unc_path_normalization_keeps_the_network_root() {
        assert_eq!(
            strip_unc_prefix(PathBuf::from(r"\\?\UNC\server\share\folder")),
            PathBuf::from(r"\\server\share\folder")
        );
        assert_eq!(
            strip_unc_prefix(PathBuf::from(r"\\?\c:\folder")),
            PathBuf::from(r"c:\folder")
        );
    }

    #[test]
    fn rename_batch_rolls_back_source_removal_when_destination_write_fails() {
        let fixture = Fixture::new("rollback");
        let old = fixture.write("old.md", "preserved old body");
        let service = fixture.service();
        service.run_full_index().unwrap();
        let new = fixture.0.join("new.md");
        fs::rename(&old, &new).unwrap();
        {
            let slot = service.lock();
            slot.as_ref()
                .unwrap()
                .execute_batch("CREATE TEMP TRIGGER deny_note_insert BEFORE INSERT ON notes BEGIN SELECT RAISE(ABORT, 'synthetic write failure'); END;")
                .unwrap();
        }

        let renamed = WatchEvent::renamed(old.clone(), new.clone(), false);
        assert!(service.apply_file_events(&[renamed.clone()]).is_err());
        assert_eq!(service.list_indexed_files().len(), 1);
        assert!(service
            .find_fts_candidates(&["preserved".into()], 10)
            .unwrap()
            .iter()
            .any(|candidate| candidate.rel_path == "old.md"));

        {
            let slot = service.lock();
            slot.as_ref()
                .unwrap()
                .execute_batch("DROP TRIGGER deny_note_insert;")
                .unwrap();
        }
        assert_eq!(service.apply_file_events(&[renamed]).unwrap(), 2);
        assert_eq!(service.list_indexed_files().len(), 1);
        assert_eq!(service.list_indexed_files()[0].rel_path, "new.md");
    }

    #[cfg(windows)]
    #[test]
    fn locked_rename_destination_preserves_the_whole_batch_for_retry() {
        use std::os::windows::fs::OpenOptionsExt;

        let fixture = Fixture::new("locked-rename");
        let old = fixture.write("old.md", "old content");
        let victim = fixture.write("victim.md", "must remain until retry");
        let service = fixture.service();
        service.run_full_index().unwrap();
        let new = fixture.0.join("new.md");
        fs::rename(&old, &new).unwrap();
        let guard = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&new)
            .unwrap();
        let events = [
            WatchEvent::renamed(old.clone(), new.clone(), false),
            event(WatchChangeType::Unlink, victim.clone()),
        ];

        assert!(service.apply_file_events(&events).is_err());
        let before_retry: Vec<String> = service
            .list_indexed_files()
            .into_iter()
            .map(|candidate| candidate.rel_path)
            .collect();
        assert!(before_retry.contains(&"old.md".to_owned()));
        assert!(before_retry.contains(&"victim.md".to_owned()));

        drop(guard);
        service.apply_file_events(&events).unwrap();
        let after_retry: Vec<String> = service
            .list_indexed_files()
            .into_iter()
            .map(|candidate| candidate.rel_path)
            .collect();
        assert_eq!(after_retry, ["new.md"]);
    }

    #[cfg(windows)]
    #[test]
    fn locked_change_keeps_old_index_until_a_later_batch_can_read_it() {
        use std::os::windows::fs::OpenOptionsExt;

        let fixture = Fixture::new("locked-change");
        let path = fixture.write("note.md", "old indexed content");
        let service = fixture.service();
        service.run_full_index().unwrap();
        fs::write(&path, "new replacement content").unwrap();
        let guard = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        let changed = event(WatchChangeType::Change, path.clone());

        assert!(service.apply_file_events(&[changed.clone()]).is_err());
        assert!(service
            .find_fts_candidates(&["old".into()], 10)
            .unwrap()
            .iter()
            .any(|candidate| candidate.rel_path == "note.md"));
        assert!(service
            .find_fts_candidates(&["replacement".into()], 10)
            .unwrap()
            .is_empty());

        drop(guard);
        service.apply_file_events(&[changed]).unwrap();
        assert!(service
            .find_fts_candidates(&["old".into()], 10)
            .unwrap()
            .is_empty());
        assert!(service
            .find_fts_candidates(&["replacement".into()], 10)
            .unwrap()
            .iter()
            .any(|candidate| candidate.rel_path == "note.md"));
    }
}
