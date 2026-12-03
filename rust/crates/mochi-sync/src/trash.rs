//! 同步隔离回收站管理（`.mochi/sync/trash/`）。
//!
//! 远端更新或删除本地文件前，旧版本先移入回收站并保留 30 天，支持在界面中浏览与还原。
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{bail, ensure, Context, Result};

use crate::crypto;
use crate::paths::{self, RelPath};
use crate::state;

pub const TRASH_DAYS: i64 = 30;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashItem {
    /// Relative identifier inside `.mochi/sync/trash/` (`<batch>/<workspace_rel>`).
    pub id: String,
    pub original_path: String,
    pub deleted_at: String,
    pub size: u64,
}

fn trash_root(workspace: &Path) -> PathBuf {
    state::state_dir(workspace).join("trash")
}

fn ensure_batch_dir(workspace: &Path, trash_dir: &mut Option<PathBuf>) -> PathBuf {
    match trash_dir {
        Some(dir) => dir.clone(),
        None => {
            let name = format!(
                "{}-{}",
                chrono::Local::now().format("%Y%m%d-%H%M%S"),
                crypto::hex(&crypto::random_bytes::<3>())
            );
            let dir = trash_root(workspace).join(name);
            *trash_dir = Some(dir.clone());
            dir
        }
    }
}

/// Moves an existing workspace file into the sync trash.
pub fn move_to_trash(
    workspace: &Path,
    trash_dir: &mut Option<PathBuf>,
    disk_path: &Path,
    rel_path: &RelPath,
) -> Result<PathBuf> {
    let dir = ensure_batch_dir(workspace, trash_dir);
    let target = rel_path.to_disk(&dir);
    fs::create_dir_all(target.parent().context("invalid trash path")?)?;
    fs::rename(disk_path, &target)
        .with_context(|| format!("cannot move {} to the sync trash", rel_path.as_string()))?;
    Ok(target)
}

/// Saves pre-replacement bytes (e.g. before applying a 3-way merge) into the sync trash.
pub fn save_bytes_to_trash(
    workspace: &Path,
    trash_dir: &mut Option<PathBuf>,
    rel_path: &RelPath,
    bytes: &[u8],
) -> Result<PathBuf> {
    let dir = ensure_batch_dir(workspace, trash_dir);
    let target = rel_path.to_disk(&dir);
    fs::create_dir_all(target.parent().context("invalid trash path")?)?;
    let mut file = fs::File::create(&target)
        .with_context(|| format!("cannot copy {} to the sync trash", rel_path.as_string()))?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(target)
}

pub fn prune_trash(workspace: &Path) {
    let dir = trash_root(workspace);
    let Ok(read) = fs::read_dir(&dir) else {
        return;
    };
    let cutoff = (chrono::Local::now() - chrono::Duration::days(TRASH_DAYS))
        .format("%Y%m%d")
        .to_string();
    for item in read.flatten() {
        let name = item.file_name().to_string_lossy().into_owned();
        let date = name.get(..8).unwrap_or_default();
        if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) && date < cutoff.as_str() {
            let _ = fs::remove_dir_all(item.path());
        }
    }
}

fn format_batch_time(batch: &str) -> String {
    // Batch names start with YYYYMMDD-HHMMSS.
    if batch.len() >= 15
        && batch.as_bytes()[8] == b'-'
        && batch.as_bytes()[..8].iter().all(|b| b.is_ascii_digit())
        && batch.as_bytes()[9..15].iter().all(|b| b.is_ascii_digit())
    {
        return format!(
            "{}-{}-{} {}:{}:{}",
            &batch[0..4],
            &batch[4..6],
            &batch[6..8],
            &batch[9..11],
            &batch[11..13],
            &batch[13..15]
        );
    }
    batch.to_owned()
}

pub fn list_trash(workspace: &Path, limit: usize) -> Result<Vec<TrashItem>> {
    let root = trash_root(workspace);
    let Ok(read) = fs::read_dir(&root) else {
        return Ok(Vec::new());
    };
    let mut batches: Vec<String> = read
        .flatten()
        .filter_map(|e| {
            let meta = fs::symlink_metadata(e.path()).ok()?;
            if !meta.is_dir() {
                return None;
            }
            let name = e.file_name().to_str()?.to_owned();
            paths::validate_name(&name).ok()?;
            Some(name)
        })
        .collect();
    batches.sort_by(|a, b| b.cmp(a));

    let mut out = Vec::new();
    for batch in batches {
        if out.len() >= limit {
            break;
        }
        let batch_dir = root.join(&batch);
        let deleted_at = format_batch_time(&batch);
        let mut stack = vec![(batch_dir, RelPath::root())];
        while let Some((dir, rel)) = stack.pop() {
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            let mut items: Vec<_> = entries.flatten().collect();
            items.sort_by_key(|e| e.file_name());
            for entry in items {
                let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                let Ok(child_rel) = rel.join(&name) else {
                    continue;
                };
                let Ok(meta) = fs::symlink_metadata(entry.path()) else {
                    continue;
                };
                if meta.file_type().is_symlink() {
                    continue;
                }
                if meta.is_dir() {
                    stack.push((entry.path(), child_rel));
                } else if meta.is_file() {
                    let original_path = child_rel.as_string();
                    out.push(TrashItem {
                        id: format!("{batch}/{original_path}"),
                        original_path,
                        deleted_at: deleted_at.clone(),
                        size: meta.len(),
                    });
                    if out.len() >= limit {
                        return Ok(out);
                    }
                }
            }
        }
    }
    Ok(out)
}

fn parse_trash_id(item_id: &str) -> Result<(String, RelPath)> {
    let (batch, rest) = item_id
        .split_once('/')
        .context("invalid trash item identifier")?;
    let batch = paths::validate_name(batch)?;
    let rel = RelPath::parse(rest)?;
    ensure!(
        !rel.components().is_empty() && !rel.is_internal(),
        "invalid trash target path"
    );
    Ok((batch, rel))
}

fn free_restore_path(workspace: &Path, desired: &RelPath) -> Result<RelPath> {
    if fs::symlink_metadata(desired.to_disk(workspace)).is_err() {
        return Ok(desired.clone());
    }
    let name = desired.name().context("invalid restore target")?;
    let (stem, ext) = match name.rfind('.') {
        Some(dot) if dot > 0 => name.split_at(dot),
        _ => (name, ""),
    };
    let parent = desired.parent().unwrap_or_else(RelPath::root);
    for n in 1..1000 {
        let suffix = if n == 1 {
            "restored".to_owned()
        } else {
            format!("restored {n}")
        };
        let candidate = parent.join(&format!("{stem} ({suffix}){ext}"))?;
        if fs::symlink_metadata(candidate.to_disk(workspace)).is_err() {
            return Ok(candidate);
        }
    }
    bail!("no free restore path for {}", desired.as_string())
}

/// Restores one trashed file back into `workspace` (picking a `(restored)` suffix
/// if the original path is currently occupied).
pub fn restore_trash(workspace: &Path, item_id: &str) -> Result<RelPath> {
    let (batch, rel) = parse_trash_id(item_id)?;
    let root = trash_root(workspace);
    let batch_dir = root.join(&batch);
    let src = rel.to_disk(&batch_dir);
    let meta = fs::symlink_metadata(&src).context("trash item does not exist")?;
    ensure!(meta.is_file(), "trash item is not a regular file");

    let dest_rel = free_restore_path(workspace, &rel)?;
    let dest = dest_rel.to_disk(workspace);
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::rename(&src, &dest).with_context(|| format!("cannot restore {}", dest_rel.as_string()))?;

    // Remove empty intermediate folders inside the trash batch.
    let mut cursor = src.parent();
    while let Some(dir) = cursor {
        if dir == root || fs::remove_dir(dir).is_err() {
            break;
        }
        cursor = dir.parent();
    }
    Ok(dest_rel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trash_lists_and_restores_safely_without_overwriting() {
        let dir = tempfile::tempdir().unwrap();
        let rel = RelPath::parse("notes/hello.md").unwrap();
        let disk = rel.to_disk(dir.path());
        fs::create_dir_all(disk.parent().unwrap()).unwrap();
        fs::write(&disk, b"old version").unwrap();

        let mut batch = None;
        move_to_trash(dir.path(), &mut batch, &disk, &rel).unwrap();
        assert!(!disk.exists());

        let items = list_trash(dir.path(), 20).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].original_path, "notes/hello.md");
        assert_eq!(items[0].size, 11);

        // If the original path is now occupied, restore picks a non-destructive suffix.
        fs::write(&disk, b"newer version").unwrap();
        let restored = restore_trash(dir.path(), &items[0].id).unwrap();
        assert_eq!(restored.as_string(), "notes/hello (restored).md");
        assert_eq!(fs::read(&disk).unwrap(), b"newer version");
        assert_eq!(
            fs::read(restored.to_disk(dir.path())).unwrap(),
            b"old version"
        );
        assert!(list_trash(dir.path(), 20).unwrap().is_empty());

        // Path traversal is rejected.
        assert!(restore_trash(dir.path(), "../outside/secret.txt").is_err());
        assert!(restore_trash(dir.path(), "batch/../secret.txt").is_err());
    }
}
