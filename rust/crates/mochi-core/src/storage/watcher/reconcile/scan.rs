pub(super) use crate::paths::is_link_or_junction;
pub(super) use crate::paths::path_is_within;
pub(super) use crate::paths::path_key;

use super::*;

pub(super) fn scan_path(watched_root: &Path, scan_root: &Path) -> anyhow::Result<ScanResult> {
    let mut result = ScanResult::default();
    if path_key(watched_root) == path_key(scan_root) {
        let metadata = fs::symlink_metadata(scan_root)?;
        if is_link_or_junction(&metadata) || !metadata.is_dir() {
            anyhow::bail!(
                "watch root must be a real directory: {}",
                scan_root.display()
            );
        }
        match fs::read_dir(scan_root) {
            Ok(children) => {
                for child in children {
                    match child {
                        Ok(child) => scan_entry(watched_root, &child.path(), &mut result),
                        Err(_) => result.incomplete.push(scan_root.to_path_buf()),
                    }
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    } else {
        scan_entry(watched_root, scan_root, &mut result);
    }
    Ok(result)
}

pub(super) fn scan_entry(watched_root: &Path, path: &Path, result: &mut ScanResult) {
    if !path_is_within(watched_root, path) || is_ignored(watched_root, path) {
        return;
    }
    match has_link_or_junction_ancestor(watched_root, path) {
        Ok(true) => return,
        Ok(false) => {}
        Err(_) => {
            result.incomplete.push(path.to_path_buf());
            return;
        }
    }
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(_) => {
            result.incomplete.push(path.to_path_buf());
            return;
        }
    };
    if is_link_or_junction(&metadata) {
        return;
    }
    let entry = InventoryEntry::read(path, &metadata);
    let key = path_key(path);
    result.entries.insert(key, entry.clone());
    if !metadata.is_dir() {
        return;
    }
    match fs::read_dir(path) {
        Ok(children) => {
            for child in children {
                match child {
                    Ok(child) => scan_entry(watched_root, &child.path(), result),
                    Err(_) => result.incomplete.push(path.to_path_buf()),
                }
            }
        }
        Err(_) => result.incomplete.push(path.to_path_buf()),
    }
}

/// Ignore paths that are hidden, generated, or temporary. Subdocument storage directories
/// (`.<parent>.sub`) are visible workspace content even though their names begin with a dot.
pub fn is_ignored(watched_root: &Path, full_path: &Path) -> bool {
    let full = normalize_path(full_path);
    let root = normalize_path(watched_root);
    let components = full.components().collect::<Vec<_>>();
    let root_components = root.components().collect::<Vec<_>>();
    let relative = if component_prefix_eq(&root_components, &components) {
        &components[root_components.len()..]
    } else {
        &components[..]
    };
    relative.iter().any(|component| {
        let name = component.as_os_str().to_string_lossy();
        let lower = name.to_lowercase();
        let subdocument_dir = lower.starts_with('.') && lower.ends_with(".sub");
        let temporary = is_temporary_name(&lower);
        let explicitly_ignored = crate::files::ignored_dirs()
            .iter()
            .any(|ignored| name.eq_ignore_ascii_case(ignored));
        temporary || explicitly_ignored || (name.starts_with('.') && !subdocument_dir)
    })
}

pub(super) fn is_visible(root: &Path, path: &Path) -> bool {
    path_is_within(root, path) && !is_ignored(root, path)
}

pub(super) fn identities_confirm_move(
    old: Option<FileIdentity>,
    new: Option<FileIdentity>,
    confirmed_pair: bool,
) -> bool {
    match (old, new) {
        (Some(old), Some(new)) => old == new,
        _ => confirmed_pair,
    }
}

pub(super) fn is_temporary_name(name: &str) -> bool {
    name.starts_with("~$")
        || name.starts_with(".#")
        || [
            ".tmp",
            ".temp",
            ".swp",
            ".swo",
            ".part",
            ".crdownload",
            ".bak",
        ]
        .iter()
        .any(|suffix| name.ends_with(suffix))
        || name.ends_with('~')
}

pub(super) fn component_prefix_eq(root: &[Component<'_>], path: &[Component<'_>]) -> bool {
    root.len() <= path.len()
        && root
            .iter()
            .zip(path)
            .all(|(left, right)| crate::paths::path_component_eq(*left, *right))
}

pub(super) fn has_link_or_junction_ancestor(root: &Path, path: &Path) -> std::io::Result<bool> {
    let mut ancestor = path.parent();
    while let Some(current) = ancestor {
        if path_key(current) == path_key(root) {
            break;
        }
        match fs::symlink_metadata(current) {
            Ok(metadata) if is_link_or_junction(&metadata) => return Ok(true),
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        }
        ancestor = current.parent();
    }
    Ok(false)
}

pub(super) fn same_spelling(a: &Path, b: &Path) -> bool {
    crate::paths::normalize_lexical_path(a) == crate::paths::normalize_lexical_path(b)
}

pub(super) fn rebase_path(from_root: &Path, to_root: &Path, path: &Path) -> Option<PathBuf> {
    let relative = path.strip_prefix(from_root).ok()?;
    Some(normalize_path(&to_root.join(relative)))
}

/// Collapse `.` and `..` components while preserving roots, drive prefixes, and UNC prefixes.
pub fn normalize_path(path: &Path) -> PathBuf {
    let normalized = crate::paths::normalize_lexical_path(path);
    if normalized.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        normalized
    }
}
