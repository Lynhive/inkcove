//! 文档格式迁移和外部移动共用路径更新，保留编辑器和面板中的引用。
use super::*;
use mochi_core::ai::document_mounts::{self, AiDocumentMount};

fn remapped_path(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    if let Some(next) = crate::shell::remap_event_path(path, from, to) {
        return Some(next);
    }
    let old_side = PathBuf::from(mochi_core::sub_documents::sidecar_path(
        &from.to_string_lossy(),
    ));
    let new_side = PathBuf::from(mochi_core::sub_documents::sidecar_path(
        &to.to_string_lossy(),
    ));
    // A plain external document rename does not necessarily move its sidecar.
    // Only follow a companion relocation that really occurred on disk.
    let case_only_move = cfg!(windows)
        && old_side != new_side
        && old_side
            .to_string_lossy()
            .eq_ignore_ascii_case(&new_side.to_string_lossy())
        && new_side.parent().is_some_and(|parent| {
            std::fs::read_dir(parent).is_ok_and(|entries| {
                entries
                    .flatten()
                    .any(|entry| Some(entry.file_name().as_os_str()) == new_side.file_name())
            })
        });
    if (!old_side.exists() || case_only_move) && new_side.exists() {
        return crate::shell::remap_event_path(path, &old_side, &new_side);
    }
    None
}

impl App {
    pub(super) fn sync_document_format_changes(&mut self) -> bool {
        let changes = self.shell.take_document_format_changes();
        if changes.is_empty() {
            return false;
        }
        let mut settings_changed = false;
        for (from, to) in changes {
            if let Some(edit) = self.title_editing.as_mut() {
                if let Some(next) = remapped_path(&edit.path, &from, &to) {
                    edit.path = next;
                }
            }
            if let Some(path) = self.panels.comments.source.as_mut() {
                if let Some(next) = remapped_path(path, &from, &to) {
                    *path = next;
                }
            }
            if let Some(path) = self.panels.version.source.as_mut() {
                if let Some(next) = remapped_path(path, &from, &to) {
                    *path = next;
                }
            }
            let icons = self
                .file_icons
                .iter()
                .filter_map(|(path, icon)| {
                    remapped_path(path, &from, &to).map(|next| (path.clone(), next, icon.clone()))
                })
                .collect::<Vec<_>>();
            for (old, next, icon) in icons {
                self.file_icons.remove(&old);
                self.settings
                    .remove(&format!("file.icon:{}", old.display()));
                self.settings
                    .set(&format!("file.icon:{}", next.display()), &icon);
                self.file_icons.insert(next, icon);
                settings_changed = true;
            }
            for path in &mut self.ai.panel.pending_files {
                if let Some(next) = remapped_path(path, &from, &to) {
                    *path = next;
                }
            }
            for value in &mut self.ai.panel.pending_selections {
                if let Some(next) = value
                    .get("path")
                    .and_then(serde_json::Value::as_str)
                    .and_then(|path| remapped_path(Path::new(path), &from, &to))
                {
                    value["path"] = mochi_core::paths::forward_slash_path(&next).into();
                }
            }
            if let Some(workspace) = self.shell.workspace() {
                let service = AiDocumentMountService::new(&workspace.root);
                let mut index = service.load();
                let mut changed = false;
                for mount in &mut index.mounts {
                    if let Some(next) = remapped_path(Path::new(mount.document_path()), &from, &to)
                    {
                        let path = mochi_core::paths::forward_slash_path(&next);
                        let mut fields = mount.fields().clone();
                        fields.insert(
                            "documentRelativePath".into(),
                            document_mounts::document_relative_path(
                                &workspace.root.to_string_lossy(),
                                &path,
                            )
                            .into(),
                        );
                        fields.insert("documentPath".into(), path.into());
                        *mount = AiDocumentMount::from_map(fields);
                        changed = true;
                    }
                }
                if changed {
                    if let Err(error) = service.save(index) {
                        self.ai.panel.error = format!("文档路径已变化，更新会话挂载失败：{error}");
                    }
                }
            }
        }
        self.remember_split_active();
        if settings_changed {
            let _ = self.settings.flush();
        }
        self.editor_ai.invalidate();
        self.refresh_right_panel();
        self.invalidate_main();
        true
    }
}
