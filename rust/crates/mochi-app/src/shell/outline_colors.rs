//! 打开旧文档时先迁移颜色元数据；只有无正式块转换记录时才清除颜色标记。
use super::*;
use mochi_core::sidecars;
use std::collections::BTreeMap;

pub(super) fn refresh_anchors(path: &Path, source: &str) -> Result<()> {
    let path = path.to_string_lossy();
    let mut colors = sidecars::load_outline_colors(&path)?.headings;
    if colors.is_empty() {
        return Ok(());
    }
    let parsed = crate::ui::document::parse_ranged(source);
    for resolved in crate::ui::heading_colors::resolve(source, &parsed, &colors) {
        colors[resolved.index].anchor = resolved.anchor;
    }
    sidecars::save_outline_colors(&path, colors)?;
    Ok(())
}

impl Shell {
    pub(super) fn migrate_outline_color_source(&mut self, path: &Path, source: String) -> String {
        let Some(root) = self
            .workspace
            .as_ref()
            .map(|workspace| workspace.root.clone())
        else {
            return source;
        };
        match migrate(&root, path, &source) {
            Ok(Some(updated)) => {
                if let Some(workspace) = &self.workspace {
                    workspace.git.mark_write(path.to_path_buf());
                }
                updated
            }
            Ok(None) => source,
            Err(error) => {
                self.status = mochi_i18n::message(
                    "app.outline.colors_save_failed",
                    &[("error", error.to_string())],
                );
                source
            }
        }
    }
}

fn migrate(root: &Path, path: &Path, source: &str) -> Result<Option<String>> {
    if !path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("mc"))
        || !source.contains(mochi_blocks::model::BLOCK_MARKER_PREFIX)
    {
        return Ok(None);
    }
    // Only migrate documents owned by this workspace's legacy color registry.
    if !path.canonicalize()?.starts_with(root.canonicalize()?) {
        return Ok(None);
    }
    let legacy_path = mochi_core::paths::mochi_dir(root).join("outline-colors.json");
    let bytes = match std::fs::read(&legacy_path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let legacy: BTreeMap<String, u32> = serde_json::from_slice(&bytes)?;
    let Some(migration) = crate::ui::heading_colors::migrate(source, &legacy)? else {
        return Ok(None);
    };
    let path_text = path.to_string_lossy();
    let mut colors = sidecars::load_outline_colors(&path_text)?.headings;
    let parsed = crate::ui::document::parse_ranged(&migration.source);
    let existing = crate::ui::heading_colors::resolve(&migration.source, &parsed, &colors);
    for color in migration.colors {
        let resolved = crate::ui::heading_colors::resolve(
            &migration.source,
            &parsed,
            std::slice::from_ref(&color),
        );
        if resolved
            .first()
            .is_some_and(|entry| existing.iter().any(|old| old.start == entry.start))
        {
            continue;
        }
        colors.push(color);
    }
    // A failed metadata commit leaves every source byte untouched. Retain the
    // legacy registry so unopened documents can migrate independently.
    sidecars::save_outline_colors(&path_text, colors)?;
    if mochi_core::document_blocks::conversion_backup_path(path).try_exists()? {
        // An explicit block conversion is evidence of another purpose for IDs.
        return Ok(None);
    }
    mochi_core::document_backup::DocumentBackupService::new(root)?.replace(
        path,
        source,
        &migration.source,
    )?;
    Ok(Some(migration.source))
}

#[cfg(test)]
mod tests {
    use super::*;
    const ID: &str = "block_00000000-0000-4000-8000-000000000001";

    struct Temp {
        path: PathBuf,
        _directory: tempfile::TempDir,
    }
    impl Temp {
        fn new() -> Self {
            let root_dir = tempfile::tempdir().unwrap();
            let root = root_dir.path().to_path_buf();
            Self {
                path: root,
                _directory: root_dir,
            }
        }
        fn prepare(&self) -> (PathBuf, String) {
            let path = self.path.join("中文.mc");
            let source = format!("<!-- mochi:block {ID} -->\r\n## 标题😀\r\n\r\n正文 **保留**\r\n");
            std::fs::write(&path, &source).unwrap();
            let registry = mochi_core::paths::mochi_dir(&self.path).join("outline-colors.json");
            std::fs::create_dir_all(registry.parent().unwrap()).unwrap();
            std::fs::write(
                registry,
                serde_json::to_vec(&BTreeMap::from([(ID, 0x2878c7u32)])).unwrap(),
            )
            .unwrap();
            (path, source)
        }
    }
    #[test]
    fn opening_migrates_colors_before_exposing_a_clean_buffer_and_keeps_recovery() {
        let temp = Temp::new();
        let (path, source) = temp.prepare();
        let mut shell = Shell::new();
        shell.attach_test_workspace(&temp.path).unwrap();
        assert!(shell.open_file(&path));
        let cleaned = "## 标题😀\r\n\r\n正文 **保留**\r\n";
        assert_eq!(std::fs::read_to_string(&path).unwrap(), cleaned);
        assert_eq!(shell.active_buffer().unwrap().text(), cleaned);
        assert!(!shell.active_buffer().unwrap().dirty());
        let colors = sidecars::load_outline_colors(&path.to_string_lossy()).unwrap();
        assert_eq!(colors.headings.len(), 1);
        assert_eq!(colors.headings[0].color, 0x2878c7);
        assert_eq!(colors.headings[0].anchor.block_text, "标题😀");
        let backups = mochi_core::document_backup::DocumentBackupService::new(&temp.path).unwrap();
        let history = backups.list(&path).unwrap();
        assert_eq!(history.len(), 1);
        assert!(migrate(&temp.path, &path, cleaned).unwrap().is_none());
        assert_eq!(
            sidecars::load_outline_colors(&path.to_string_lossy()).unwrap(),
            colors
        );
        assert!(source.contains(ID));
    }

    #[test]
    fn formal_block_conversion_retains_source_ids_and_color_metadata() {
        let temp = Temp::new();
        let (path, source) = temp.prepare();
        let backup = mochi_core::document_blocks::conversion_backup_path(&path);
        std::fs::write(&backup, "## 标题😀\r\n").unwrap();
        assert!(migrate(&temp.path, &path, &source).unwrap().is_none());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
        assert_eq!(std::fs::read_to_string(backup).unwrap(), "## 标题😀\r\n");
        assert_eq!(
            sidecars::load_outline_colors(&path.to_string_lossy())
                .unwrap()
                .headings
                .len(),
            1
        );
    }

    #[test]
    fn failed_metadata_commit_preserves_source_and_corrupt_metadata() {
        let temp = Temp::new();
        let (path, source) = temp.prepare();
        let sidecar = PathBuf::from(sidecars::outline_color_sidecar_path(
            &path.to_string_lossy(),
        ));
        std::fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
        std::fs::write(&sidecar, "{broken").unwrap();
        assert!(migrate(&temp.path, &path, &source).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
        assert_eq!(std::fs::read_to_string(sidecar).unwrap(), "{broken");
    }

    #[test]
    fn migration_never_overwrites_a_changed_source() {
        let temp = Temp::new();
        let (path, source) = temp.prepare();
        std::fs::write(&path, "# 外部修改\n").unwrap();
        assert!(migrate(&temp.path, &path, &source).is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "# 外部修改\n");
    }
}
