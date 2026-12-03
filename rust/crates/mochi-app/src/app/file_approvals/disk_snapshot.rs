//! 用于文件审批冲突检测的稳定文件与目录快照。
use std::path::Path;

pub(super) fn approval_disk_snapshot(path: &Path) -> std::result::Result<Option<Vec<u8>>, String> {
    if !path.exists() {
        return Ok(None);
    }
    if !path.is_dir() {
        return std::fs::read(path).map(Some).map_err(|error| {
            mochi_i18n::message(
                "app.file_approval.read_target_failed",
                &[("error", error.to_string())],
            )
        });
    }

    fn visit(
        root: &Path,
        directory: &Path,
        hasher: &mut std::collections::hash_map::DefaultHasher,
    ) -> std::result::Result<(), String> {
        use std::hash::Hash;

        let mut entries = std::fs::read_dir(directory)
            .map_err(|error| {
                mochi_i18n::message(
                    "app.file_approval.read_directory_failed",
                    &[
                        ("path", directory.display().to_string()),
                        ("error", error.to_string()),
                    ],
                )
            })?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|error| {
                mochi_i18n::message(
                    "app.file_approval.list_directory_failed",
                    &[
                        ("path", directory.display().to_string()),
                        ("error", error.to_string()),
                    ],
                )
            })?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            let relative = path.strip_prefix(root).unwrap_or(path.as_path());
            mochi_core::paths::forward_slash_path(relative).hash(hasher);
            let metadata = std::fs::symlink_metadata(&path).map_err(|error| {
                mochi_i18n::message(
                    "app.file_approval.read_item_failed",
                    &[
                        ("path", path.display().to_string()),
                        ("error", error.to_string()),
                    ],
                )
            })?;
            metadata.len().hash(hasher);
            metadata.permissions().readonly().hash(hasher);
            metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|duration| duration.as_nanos())
                .hash(hasher);
            let kind = metadata.file_type();
            if kind.is_symlink() {
                2_u8.hash(hasher);
                std::fs::read_link(&path)
                    .map_err(|error| {
                        mochi_i18n::message(
                            "app.file_approval.read_link_failed",
                            &[
                                ("path", path.display().to_string()),
                                ("error", error.to_string()),
                            ],
                        )
                    })?
                    .hash(hasher);
            } else if kind.is_dir() {
                1_u8.hash(hasher);
                visit(root, &path, hasher)?;
            } else if kind.is_file() {
                0_u8.hash(hasher);
                std::fs::read(&path)
                    .map_err(|error| {
                        mochi_i18n::message(
                            "app.file_approval.read_file_failed",
                            &[
                                ("path", path.display().to_string()),
                                ("error", error.to_string()),
                            ],
                        )
                    })?
                    .hash(hasher);
            } else {
                3_u8.hash(hasher);
            }
        }
        Ok(())
    }

    use std::hash::Hasher;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    visit(path, path, &mut hasher)?;
    Ok(Some(hasher.finish().to_le_bytes().to_vec()))
}
