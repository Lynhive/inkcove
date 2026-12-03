//! 展示保存冲突，并提供冲突内容的复制操作。
use super::*;
impl App {
    pub(super) fn show_save_conflict(&mut self, path: PathBuf) {
        self.overlays.dialog = Some(Dialog {
            title: mochi_i18n::text("app.save_conflict.title").into(),
            description: mochi_i18n::text("app.save_conflict.description").into(),
            field: None,
            fields: Vec::new(),
            active_field: 0,
            error: String::new(),
            note: Some(mochi_i18n::text("app.save_conflict.options_note").into()),
            buttons: vec![
                DialogButton {
                    label: mochi_i18n::text("app.common.cancel").into(),
                    kind: ButtonKind::Ghost,
                    action: DialogAction::Dismiss,
                },
                DialogButton {
                    label: mochi_i18n::text("app.save_conflict.use_disk").into(),
                    kind: ButtonKind::Ghost,
                    action: DialogAction::ConflictReload(path.clone()),
                },
                DialogButton {
                    label: mochi_i18n::text("app.save_conflict.use_local").into(),
                    kind: ButtonKind::Danger,
                    action: DialogAction::ConflictOverwrite(path.clone()),
                },
                DialogButton {
                    label: mochi_i18n::text("app.save_conflict.save_copy").into(),
                    kind: ButtonKind::Primary,
                    action: DialogAction::ConflictCopy(path),
                },
            ],
            dismiss: DialogAction::Dismiss,
            hover: None,
        });
        self.focus = Focus::Dialog;
    }
    pub(super) fn conflict_copy(&mut self, path: &Path) {
        let Some(content) = self
            .shell
            .preferred_tab_index_for_path(path)
            .and_then(|index| self.shell.tabs().get(index))
            .and_then(|t| match &t.kind {
                TabKind::Viewer {
                    content: viewer::Content::MindMap(state),
                    ..
                } => state.serialized().ok(),
                TabKind::Viewer {
                    content: viewer::Content::Base(state),
                    ..
                } => mochi_core::base::serialize_base_document(&state.document).ok(),
                _ => t.buffer().map(|b| b.text().to_owned()),
            })
        else {
            return;
        };
        let name = conflict_copy_filename(path);
        let Some(target) = platform::save_file(HWND(self.hwnd_raw as *mut _), &name) else {
            return;
        };
        if mochi_core::paths::paths_equal(&target, path) {
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::text("app.save_conflict.choose_different_filename"),
            );
            return;
        }
        match mochi_core::files::FileService::new().write_file_safe(&target, &content) {
            Ok(()) => {
                let pending_close = self.tabs.close_after_conflict.take();
                self.close_dialog();
                self.shell.forget_tabs_under(path);
                if pending_close.is_none() {
                    self.shell.open_file(path);
                }
                self.shell.open_file(&target);
                self.remember_split_active();
                self.invalidate_main();
                self.sync_state();
                self.set_local_status(mochi_i18n::text("app.save_conflict.copy_saved"));
            }
            Err(error) => self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::message(
                    "app.save_conflict.copy_failed",
                    &[("error", error.to_string())],
                ),
            ),
        }
    }

    /// 交互入口关闭单个标签（`×` / `Ctrl+W` / 中键 / 右键菜单）：
    /// 若脏标签因外部磁盘冲突无法自动存盘，聚焦该标签并弹出四选一冲突处理弹窗，而非静默失灵。
    pub(super) fn close_tab_with_conflict_ui(&mut self, index: usize) -> bool {
        if index >= self.shell.tabs().len() {
            return false;
        }
        let tab_id = self.shell.tabs()[index].id;
        let tab_path = self.shell.tabs()[index].path().map(Path::to_path_buf);
        if self.shell.try_close_tab(index) {
            return true;
        }
        self.state.view = WorkspaceView::Editor;
        self.shell.select_tab(index);
        if let Some(path) = tab_path {
            if self.shell.has_disk_conflict(&path) {
                self.show_save_conflict(path);
                self.tabs.close_after_conflict = Some(tab_id);
                self.invalidate_main();
                self.sync_state();
                return false;
            }
        }
        self.show_global_error_in(
            crate::ui::notifications::Category::Document,
            self.shell.status().to_owned(),
        );
        self.invalidate_main();
        self.sync_state();
        false
    }

    pub(super) fn complete_pending_conflict_tab_close(&mut self, tab_id: Option<u64>) {
        let Some(id) = tab_id else {
            return;
        };
        if self.workspace_panes_visible() {
            let panes: Vec<_> = self
                .split
                .layout
                .pane_ids()
                .into_iter()
                .filter(|&p| {
                    self.split
                        .layout
                        .pane(p)
                        .is_some_and(|lp| lp.tabs().contains(&id))
                })
                .collect();
            for pane in panes {
                let _ = self.close_workspace_tab(pane, id);
            }
        } else if let Some(idx) = self.shell.tab_index_by_id(id) {
            let _ = self.shell.try_close_tab(idx);
            self.remember_split_active();
        }
    }

    /// 窗口退出（`WM_CLOSE`）保存脏标签失败时，若存在外部修改冲突，自动聚焦冲突标签并弹出解决对话框。
    pub(super) fn surface_first_dirty_conflict_on_close(&mut self) -> bool {
        let conflict = self.shell.tabs().iter().enumerate().find_map(|(idx, tab)| {
            if !tab.dirty() {
                return None;
            }
            let path = tab.path()?;
            self.shell
                .has_disk_conflict(path)
                .then(|| (idx, tab.id, path.to_path_buf()))
        });
        let Some((idx, tab_id, path)) = conflict else {
            return false;
        };
        self.state.view = WorkspaceView::Editor;
        if self.workspace_panes_visible() {
            if let Some(pane) = self.split.layout.pane_ids().into_iter().find(|&p| {
                self.split
                    .layout
                    .pane(p)
                    .is_some_and(|lp| lp.tabs().contains(&tab_id))
            }) {
                self.focus_workspace_pane(pane);
                self.select_workspace_tab(pane, tab_id);
            }
        } else {
            self.shell.select_tab(idx);
        }
        self.show_save_conflict(path);
        self.invalidate_main();
        self.sync_state();
        true
    }
}

fn conflict_copy_filename(path: &Path) -> String {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let suffix = mochi_i18n::text("app.save_conflict.local_copy_suffix");
    match path.extension().filter(|ext| !ext.is_empty()) {
        Some(ext) => format!("{stem}-{suffix}.{}", ext.to_string_lossy()),
        None => format!("{stem}-{suffix}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirty_tab_disk_conflict_opens_resolution_dialog_on_ctrl_w_and_window_close_and_completes_close(
    ) {
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        {
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))))
            .unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();
            let note_a = root.join("conflict_a.md");
            let note_b = root.join("clean_b.md");
            std::fs::write(&note_a, "初始内容\n").unwrap();
            std::fs::write(&note_b, "另一篇\n").unwrap();

            assert!(app.shell.open_file(&note_a));
            app.shell
                .active_buffer_mut()
                .unwrap()
                .insert("本地未保存改动\n");
            assert!(app.shell.open_file(&note_b));
            app.state.view = WorkspaceView::Editor;
            app.sync_state();

            // 外部进程修改了磁盘上的 conflict_a.md，制造真实保存冲突
            std::fs::write(&note_a, "外部云同步写入的新版本\n").unwrap();

            // 1. 尝试关闭窗口 (`prepare_close`)：不应静默无弹窗，而应切到冲突标签并弹出 4 按钮冲突处理框
            assert!(!app.prepare_close());
            assert_eq!(app.active_file_path().as_deref(), Some(note_a.as_path()));
            assert_eq!(app.focus, Focus::Dialog);
            assert_eq!(
                app.overlays.dialog.as_ref().map(|d| d.buttons.len()),
                Some(4)
            );
            app.run_dialog_action(DialogAction::Dismiss);
            assert!(app.overlays.dialog.is_none());

            // 2. 按 `Ctrl+W` 关闭该冲突脏标签：弹出冲突框，选择「覆盖保存」后保存并关闭该标签。
            app.on_shortcut(HWND::default(), b'W' as u16, false, true);
            assert_eq!(app.focus, Focus::Dialog);
            assert!(app.tabs.close_after_conflict.is_some());
            app.run_dialog_action(DialogAction::ConflictOverwrite(note_a.clone()));
            assert!(app.overlays.dialog.is_none());
            assert_eq!(app.shell.tabs().len(), 1);
            assert_eq!(app.active_file_path().as_deref(), Some(note_b.as_path()));
            assert!(std::fs::read_to_string(&note_a)
                .unwrap()
                .contains("本地未保存改动"));
        }
    }

    #[test]
    fn conflict_copy_filename_omits_trailing_dot_for_extensionless_files() {
        let suffix = mochi_i18n::text("app.save_conflict.local_copy_suffix");
        assert_eq!(
            conflict_copy_filename(Path::new("notes/README")),
            format!("README-{suffix}")
        );
        assert_eq!(
            conflict_copy_filename(Path::new("notes/doc.md")),
            format!("doc-{suffix}.md")
        );
    }
}
