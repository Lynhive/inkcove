//! 已确认文件系统重命名事件的词法路径映射。
//!
//! 重命名后的旧路径通常已不存在，因此路径映射不得对任一端点做磁盘 `canonicalize`；
//! 这里复用最近文件列表的路径组件辅助函数，保持 Windows 盘符、UNC、长路径前缀与大小写规则一致。

use super::*;

/// Remap an event path equal to or below `from` without consulting the disk.
pub(crate) fn remap_event_path(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    super::recent_files::remap_path_lexically(path, from, to)
}

pub(super) fn remap_path_through_events(
    path: &Path,
    remaps: &[(PathBuf, PathBuf)],
) -> Option<PathBuf> {
    let mut current = path.to_path_buf();
    let mut changed = false;
    for (from, to) in remaps {
        if let Some(next) = remap_event_path(&current, from, to) {
            changed |= next != current;
            current = next;
        }
    }
    changed.then_some(current)
}

pub(super) fn remap_path_set(paths: &mut HashSet<PathBuf>, remaps: &[(PathBuf, PathBuf)]) {
    if remaps.is_empty() {
        return;
    }
    *paths = paths
        .iter()
        .map(|path| remap_path_through_events(path, remaps).unwrap_or_else(|| path.clone()))
        .collect();
}

pub(super) fn remove_path_set_under(paths: &mut HashSet<PathBuf>, parent: &Path) {
    paths.retain(|path| remap_event_path(path, parent, parent).is_none());
}

pub(super) fn remap_path_order_map(
    orders: &mut HashMap<String, Vec<String>>,
    remaps: &[(PathBuf, PathBuf)],
) -> bool {
    let before = orders.clone();
    let mut next = HashMap::<String, Vec<String>>::new();
    for (folder, paths) in before.iter() {
        let folder = remap_path_through_events(Path::new(folder), remaps)
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|| folder.clone());
        let entry = next.entry(folder).or_default();
        for path in paths {
            let path = remap_path_through_events(Path::new(path), remaps)
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone());
            if !entry.contains(&path) {
                entry.push(path);
            }
        }
    }
    let changed = next != before;
    *orders = next;
    changed
}

pub(super) fn remove_path_order_map_under(
    orders: &mut HashMap<String, Vec<String>>,
    parent: &Path,
) -> bool {
    let before = orders.clone();
    orders.retain(|folder, _| remap_event_path(Path::new(folder), parent, parent).is_none());
    for paths in orders.values_mut() {
        paths.retain(|path| remap_event_path(Path::new(path), parent, parent).is_none());
    }
    *orders != before
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_remapping_is_lexical_and_observes_component_boundaries() {
        let from = Path::new("C:/workspace/notes");
        let to = Path::new("C:/workspace/archive");

        assert_eq!(
            remap_event_path(Path::new("C:/workspace/notes/old.md"), from, to),
            Some(PathBuf::from("C:/workspace/archive/old.md"))
        );
        assert_eq!(remap_event_path(from, from, to), Some(to.to_path_buf()));
        assert_eq!(
            remap_event_path(Path::new("C:/workspace/notes-old/a.md"), from, to),
            None,
            "sibling names must not match as a string prefix"
        );
    }

    #[cfg(windows)]
    #[test]
    fn event_remapping_handles_windows_case_and_verbatim_unc_paths() {
        assert_eq!(
            remap_event_path(
                Path::new(r"\\?\UNC\server\share\OLD\a.md"),
                Path::new(r"\\server\share\old"),
                Path::new(r"\\server\share\new")
            ),
            Some(PathBuf::from(r"\\server\share\new\a.md"))
        );
        assert_eq!(
            remap_event_path(
                Path::new(r"C:\WORKSPACE\NOTES\a.md"),
                Path::new(r"c:\workspace\notes"),
                Path::new(r"c:\workspace\archive")
            ),
            Some(PathBuf::from(r"c:\workspace\archive\a.md"))
        );
    }

    #[test]
    fn ordered_event_remapping_handles_a_path_renamed_twice() {
        let from = PathBuf::from("/workspace/a");
        let middle = PathBuf::from("/workspace/b");
        let to = PathBuf::from("/workspace/c");
        let remaps = vec![(from.clone(), middle.clone()), (middle, to.clone())];

        assert_eq!(
            remap_path_through_events(&from.join("child.md"), &remaps),
            Some(to.join("child.md"))
        );
    }
}
