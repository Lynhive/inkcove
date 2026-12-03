//! 处理窗口关闭、尺寸变化、DPI 变化和初始大小。
use super::*;

impl App {
    pub fn prepare_close(&mut self) -> bool {
        if !self.console_jobs_ready_for_close() {
            return false;
        }
        if !self.desktop_flush_before_exit() {
            return false;
        }
        self.workflows_persist_draft();
        if !self.stop_commands_for_close() {
            return false;
        }
        self.finish_editor_image_drag();
        self.commit_code_title();
        if !self.commit_title() {
            return false;
        }
        if !self.commit_property_chip() {
            return false;
        }
        self.editor_ai.invalidate();
        if !self.commit_table_cell() {
            return false;
        }
        if !self.commit_active_base_inline_edit() {
            return false;
        }
        if !self.commit_active_mindmap_inline_edit() {
            return false;
        }
        if !self.commit_math() {
            return false;
        }
        if let Err(error) = self.shell.save_dirty_tabs() {
            if self.surface_first_dirty_conflict_on_close() {
                return false;
            }
            self.show_global_error_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::message(
                    "app.window.close_save_failed",
                    &[("error", error.to_string())],
                ),
            );
            return false;
        }
        self.sync_document_format_changes();
        self.persist_workspace_layout();
        self.shell.tree_view_timer_request(self.side.scroll);
        self.shell.persist_tree_view();
        let _ = self.shell.flush_git_history();
        self.ai_for_each_surface(|app| {
            app.ai_cancel();
            app.ai.memory_jobs.clear();
            app.ai.follow_up_jobs.clear();
            app.ai.title_jobs.clear();
        });
        self.save_notifications();
        if let Some(store) = &self.workflows.store {
            let _ = store.set_dirty_paths(&[]);
        }
        true
    }

    pub fn resize(&self, width: u32, height: u32) {
        self.renderer.resize(width, height);
    }

    /// 绘制、命中和输入法光标始终使用当前窗口的同一套 DIP 坐标。
    pub fn on_dpi_changed(&mut self, dpi_x: u32, dpi_y: u32) {
        self.renderer.set_window_dpi(dpi_x, dpi_y);
        self.doc.invalidate();
        self.source.invalidate();
        self.invalidate_workspace_panes();
    }

    /// 首帧的 DPI 调整只做一次。返回 true 表示这次该做。
    pub fn claim_initial_size(&mut self) -> bool {
        if self.initial_sized {
            return false;
        }
        self.initial_sized = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn prepare_close_commits_inline_edits_and_flushes_to_disk() {
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        std::fs::create_dir_all(root.join("知识库")).unwrap();

        // 1. Markdown note with inline math edit
        let note_path = root.join("知识库").join("close-inline.md");
        std::fs::write(&note_path, "公式 $x+1$ 结尾\n").unwrap();
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join(".settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        assert!(app.shell.open_file(&note_path));
        app.state.view = WorkspaceView::Editor;
        app.sync_state();

        let formula_start = "公式 ".len();
        let formula_end = formula_start + "$x+1$".len();
        app.begin_math_edit(formula_start..formula_end, "x+1", false);
        assert!(app.math_editing.is_some());
        app.math_editing.as_mut().unwrap().field.set_text("x^2+y^2");

        assert!(app.prepare_close());
        assert!(app.math_editing.is_none());
        let saved_note = std::fs::read_to_string(&note_path).unwrap();
        assert!(
            saved_note.contains("$x^2+y^2$"),
            "prepare_close must commit and persist active math inline edit: {saved_note}"
        );

        // 2. Mindmap node inline edit must also commit and persist on prepare_close
        let mm_path = app.shell.create_mindmap(&root, "close-map.mm").unwrap();
        assert!(app.shell.open_file(&mm_path));
        app.state.view = WorkspaceView::Editor;
        app.focus = Focus::Main;
        app.sync_state();
        assert!(app.mindmap_key(0x71, false, false));
        assert_eq!(app.focus, Focus::MindMapNode);
        app.active_mindmap_inline_field_mut()
            .unwrap()
            .set_text("新中心主题");

        assert!(app.prepare_close());
        assert!(app
            .active_mindmap_state()
            .is_some_and(|s| s.editing.is_none()));
        let saved_mm = std::fs::read_to_string(&mm_path).unwrap();
        assert!(
            saved_mm.contains("新中心主题"),
            "prepare_close must commit and persist active mindmap inline edit: {saved_mm}"
        );
    }
}
