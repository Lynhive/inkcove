//! 管理编辑中的复制、粘贴、字段变更以及撤销和重做。
use super::*;

#[derive(Default)]
pub(super) struct Autosave {
    pending: bool,
    request: Option<u32>,
}

impl Autosave {
    pub(super) fn pending(&self) -> bool {
        self.pending
    }

    fn schedule(&mut self, delay: u32) {
        self.pending = true;
        self.request = Some(delay);
    }

    pub(super) fn clear_pending(&mut self) {
        self.pending = false;
    }

    pub(super) fn take_timer_request(&mut self) -> Option<u32> {
        self.request.take()
    }
}

impl App {
    /// 主编辑区是否正在编辑一个文件（渲染视图或源码模式）。编辑器快捷键的前提。
    pub(super) fn editing_file(&self) -> bool {
        let content = self.content();
        self.focus == Focus::Main
            && self.input_text_target() == TextTarget::Document
            && (content == MainContent::Source
                || (content == MainContent::Document && self.editor_engaged))
            && self.shell.active().and_then(|t| t.buffer()).is_some()
    }

    /// Ctrl+C / Ctrl+X。没有选区时不动剪贴板（与浏览器一致），返回是否消费。
    pub(super) fn clipboard_copy(&mut self, cut: bool) -> bool {
        if self.input_text_target() == TextTarget::Blocked {
            return false;
        }
        if !matches!(
            self.input_text_target(),
            TextTarget::Document | TextTarget::Focused
        ) {
            return self.clipboard_copy_focused_field(cut);
        }
        if self.focus == Focus::Main
            && self.overlays.settings_overlay.is_none()
            && self.overlays.menu.is_none()
            && self.overlays.object_picker.is_none()
            && self.ai_copy_selection(cut)
        {
            return true;
        }
        if self.table_cell_clipboard_active()
            || self.editing_file()
                && self.content() == MainContent::Document
                && !crate::ui::editor_preferences::current().live_line_source
        {
            // SAFETY: 只读查询系统前台或活动窗口句柄，无悬垂指针风险。
            let owner = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow() };
            return self.clipboard_copy_formatted_with(cut, |plain, html| {
                platform::copy_payload(owner, plain, html)
            });
        }
        self.clipboard_copy_with(cut, platform::copy_to_clipboard)
    }

    pub(super) fn clipboard_copy_with(
        &mut self,
        cut: bool,
        write: impl FnOnce(&str) -> bool,
    ) -> bool {
        if !matches!(
            self.input_text_target(),
            TextTarget::Document | TextTarget::Focused
        ) {
            return self.clipboard_copy_focused_field_with(cut, write);
        }
        if self.table_cell_clipboard_active() {
            let Some(edit) = self.table_editing.as_mut() else {
                return false;
            };
            if !edit.field.buffer.has_selection() {
                return true;
            }
            if !write(&edit.selected_text()) {
                self.show_global_error_in(
                    crate::ui::notifications::Category::Document,
                    mochi_i18n::text("app.clipboard.copy_failed_preserved"),
                );
                return true;
            }
            if cut {
                crate::ui::rich::insert(&mut edit.field.buffer, "");
            }
            return true;
        }
        if self.editing_file() {
            let rich = self.content() == MainContent::Document
                && !crate::ui::editor_preferences::current().live_line_source;
            let Some(buffer) = self.shell.active_buffer_mut() else {
                return false;
            };
            if !buffer.has_selection() {
                return true;
            }
            let selected = if rich {
                self.doc.selected_text(buffer)
            } else {
                buffer.selected_text().to_owned()
            };
            if !write(&selected) {
                self.show_global_error_in(
                    crate::ui::notifications::Category::Document,
                    mochi_i18n::text("app.clipboard.copy_failed_preserved"),
                );
                return true;
            }
            if cut {
                if rich {
                    crate::ui::rich::insert(buffer, "");
                } else {
                    buffer.delete_backward();
                }
                self.after_edit(true);
            }
            return true;
        }
        let Some(field) = self.focused_field_mut() else {
            return false;
        };
        if !field.buffer.has_selection() {
            return true;
        }
        if !write(field.buffer.selected_text()) {
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::text("app.clipboard.copy_failed_preserved"),
            );
            return true;
        }
        if cut {
            field.buffer.delete_backward();
            self.after_field_edit();
        }
        true
    }

    /// Ctrl+V。
    pub(super) fn clipboard_paste(&mut self) -> bool {
        self.clipboard_paste_mode(false)
    }

    /// 单行输入框内容变了之后的联动（全局搜索去抖、查找条重算匹配）。
    pub(super) fn after_field_edit(&mut self) {
        match self.input_text_target() {
            TextTarget::Menu => {
                if let Some(menu) = self.overlays.menu.as_mut() {
                    menu.search_changed();
                }
            }
            TextTarget::ObjectPicker => {
                if let Some(dialog) = self.overlays.object_picker.as_mut() {
                    dialog.state.query_changed();
                }
            }
            TextTarget::Dialog => {
                if let Some(dialog) = self.overlays.dialog.as_mut() {
                    dialog.error.clear();
                }
            }
            TextTarget::MappedFolder => {
                if let Some(dialog) = self.overlays.mapped_folder.as_mut() {
                    dialog.error.clear();
                }
            }
            TextTarget::Focused => match self.focus {
                Focus::CanvasText => self.canvas_text_changed(),
                Focus::Search => self.search_changed(),
                Focus::FindQuery => self.find_query_changed(),
                Focus::AiInput => self.update_ai_composer_popup(),
                Focus::AiMessageQuery => self.ai_search_changed(),
                Focus::AiMemoryQuery => {
                    self.memory_page.scroll = 0.0;
                    self.refresh_ai_memory_page();
                }
                Focus::MarketplaceQuery => {
                    self.marketplace.view.page = 0;
                    self.marketplace.view.scroll = 0.0;
                }
                Focus::Command => {
                    if let Some(command) = self.overlays.command.as_mut() {
                        command.query_changed();
                    }
                }
                Focus::PropertyChip => {
                    self.sync_doc_props_editing();
                    self.invalidate_main();
                }
                Focus::BaseDetailBody => self.mark_active_base_detail_body_dirty_and_flush(),
                _ => {}
            },
            _ => {}
        }
    }

    pub(super) fn undo_redo(&mut self, redo: bool) {
        let Some(buffer) = self.shell.active_buffer_mut() else {
            return;
        };
        let changed = if redo { buffer.redo() } else { buffer.undo() };
        if changed {
            self.after_edit(true);
        }
    }

    /// 编辑之后挂自动保存定时器。`save.autoSaveEnabled` 关掉则不挂。
    pub(super) fn schedule_autosave(&mut self) {
        if self.autosave.pending() {
            return;
        }
        let enabled = app_settings::descriptor("save.autoSaveEnabled")
            .map(|d| matches!(self.app_settings.read(d), SettingValue::Bool(true)))
            .unwrap_or(true);
        if !enabled {
            return;
        }
        let delay = app_settings::descriptor("save.autoSaveDelay")
            .map(|d| match self.app_settings.read(d) {
                SettingValue::Number(n) => n,
                _ => 2000.0,
            })
            .unwrap_or(2000.0)
            .clamp(500.0, 60_000.0) as u32;
        self.autosave.schedule(delay);
    }

    /// 自动保存到点：把所有脏标签写盘。
    pub(super) fn on_autosave_timer(&mut self) {
        self.autosave.clear_pending();
        // 输入法组合和图片拖拽只保存最终结果；预览结束前重新挂定时器。
        if self.editor_image_drag_in_progress()
            || self
                .shell
                .active()
                .and_then(|t| t.buffer())
                .map(|b| b.composition().is_some())
                .unwrap_or(false)
        {
            self.schedule_autosave();
            return;
        }
        let activities = self.dirty_text_save_activities();
        if let Err(e) = self.shell.save_dirty_tabs() {
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::message("app.editor.autosave_failed", &[("error", e.to_string())]),
            );
            self.refresh_history_after_save(false);
            return;
        }
        self.record_text_save_activities(activities);
        self.sync_linked_bases_with_open_tabs();
        self.refresh_open_folder_bases();
        self.sync_state();
        self.refresh_history_after_save(true);
    }

    /// 渲染视图 ⇄ 源码编辑（Ctrl+Shift+E）。渲染视图本身已可编辑（`ui::live`），
    /// 需要查看文档头部或所有标记符时，切换到源码模式。
    pub fn toggle_source_mode(&mut self) {
        self.commit_property_chip();
        let _ = self.commit_active_mindmap_inline_edit();
        self.editor_ai.invalidate();
        if let Some((path, viewer::Content::Exam(s))) = self.viewer_tab() {
            let kind = TabKind::File {
                path: path.to_path_buf(),
                buffer: crate::ui::editor::TextBuffer::new(&s.raw),
                source_mode: true,
            };
            if let Some(tab) = self.shell.active_mut() {
                tab.kind = kind;
                tab.scroll = 0.0;
            }
            self.focus = Focus::Main;
            self.invalidate_main();
            return;
        }
        let exam_source=self.shell.active().is_some_and(|tab|matches!(&tab.kind,TabKind::File{path,source_mode:true,..}if path.extension().is_some_and(|ext|ext.eq_ignore_ascii_case("exam"))));
        if exam_source {
            if !self.save_active() {
                return;
            }
            if let Some(tab) = self.shell.active_mut() {
                if let TabKind::File { path, buffer, .. } = &tab.kind {
                    tab.kind = TabKind::Viewer {
                        path: path.clone(),
                        content: viewer::Content::Exam(exam_view::State::new(
                            buffer.text().to_owned(),
                        )),
                    };
                    tab.scroll = 0.0;
                }
            }
            self.invalidate_main();
            return;
        }
        if let Some(tab) = self.shell.active_mut() {
            if let TabKind::File { source_mode, .. } = &mut tab.kind {
                *source_mode = !*source_mode;
                tab.scroll = 0.0;
            }
        }
        self.invalidate_main();
    }

    pub fn save_active(&mut self) -> bool {
        self.finish_editor_image_drag();
        self.commit_code_title();
        if !self.commit_property_chip() {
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
        let activity = self.active_text_save_activity();
        let path = self.active_file_path();
        let saved = self.shell.save_active();
        if !saved {
            if let Some(path) = path {
                if self.shell.has_disk_conflict(&path) {
                    self.show_save_conflict(path);
                }
            }
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                self.shell.status().to_owned(),
            );
        }
        self.doc.invalidate();
        self.source.invalidate();
        self.invalidate_workspace_panes();
        self.status_bar.stats = None;
        if self.sync_document_format_changes() {
            self.sync_state();
        }
        if saved {
            if let Some(ws) = self.shell.workspace() {
                crate::app::retrieval_engine::invalidate_workspace_retrieval(&ws.root);
            }
            self.sync_linked_bases_with_open_tabs();
            self.refresh_open_folder_bases();
            self.record_text_save_activities(activity.into_iter().collect());
        }
        self.refresh_history_after_save(saved);
        saved
    }

    pub(super) fn refresh_history_after_save(&mut self, saved: bool) {
        let warning = self.shell.recovery_error();
        if !warning.is_empty() {
            if saved {
                self.show_global_error_in(
                    crate::ui::notifications::Category::Document,
                    mochi_i18n::message(
                        "app.editor.saved_recovery_warning",
                        &[("warning", warning)],
                    ),
                );
            } else {
                self.state.status_text.push_str(&mochi_i18n::message(
                    "app.editor.recovery_warning_suffix",
                    &[("warning", warning)],
                ));
            }
        }
        if self.state.ai_panel_open && self.state.right_panel == RightPanel::VersionHistory {
            self.refresh_right_panel();
        }
    }

    /// 编辑操作之后统一收尾：重排、必要时重设目标横坐标、把光标滚进视野。
    ///
    /// 须保持此执行顺序：目标横坐标需从重排后的新行中计算，避免删行后仍沿用旧行的 x 坐标。
    pub(super) fn after_edit(&mut self, reset_desired_x: bool) {
        self.status_bar.invalidate_word_count();
        self.invalidate_workspace_panes();
        if self.content() == MainContent::Document {
            self.after_doc_edit(reset_desired_x);
            return;
        }
        self.sync_inline_diff_with_active_buffer();
        if self
            .shell
            .active()
            .and_then(|t| t.buffer())
            .map(|b| b.dirty())
            .unwrap_or(false)
        {
            let _ = self.shell.promote_active_tab();
            self.schedule_autosave();
        }
        self.source.invalidate();
        self.after_source_selection_change(reset_desired_x);
    }

    pub(super) fn after_source_selection_change(&mut self, reset_desired_x: bool) {
        let area = self.editor_area;
        let Some(index) = self.shell.active_tab() else {
            return;
        };
        let Some(buffer) = self.shell.active().and_then(|t| t.buffer()) else {
            return;
        };
        self.source.ensure(area, index, buffer);

        if reset_desired_x {
            let cursor = buffer.cursor();
            self.source.sync_desired_x(cursor);
        }
        self.scroll_caret_into_view();
    }

    /// 渲染视图里编辑之后的收尾：按新内容与新光标重排（活动块可能变了），
    /// 重设目标横坐标，把光标滚进视野。
    pub(super) fn after_doc_edit(&mut self, reset_desired_x: bool) {
        self.status_bar.invalidate_word_count();
        self.schedule_prediction();
        self.invalidate_workspace_panes();
        self.sync_inline_diff_with_active_buffer();
        if self
            .shell
            .active()
            .and_then(|t| t.buffer())
            .map(|b| b.dirty())
            .unwrap_or(false)
        {
            let _ = self.shell.promote_active_tab();
            self.schedule_autosave();
        }
        // 内容修订号（以及输入法预览指纹）也能覆盖等长替换。保留旧几何供局部重排用。
        self.after_doc_selection_change(reset_desired_x);
        self.find_refresh_after_edit();
    }

    /// 仅移动光标/选区时复用正文几何；块源码模式跨块时仍由 ensure 更新布局。
    pub(super) fn after_doc_selection_change(&mut self, reset_desired_x: bool) {
        let area = self.editor_area;
        let tab = self.shell.active_tab();
        let Some(buffer) = self.shell.active().and_then(|t| t.buffer()) else {
            return;
        };
        // IME 组合中把组合串算进显示文本，光标位置也跟着
        let cursor = buffer.display_cursor();
        if buffer.composition().is_some() {
            let (shown, _) = buffer.display_text();
            self.doc.ensure(area, tab, Some(&shown), Some(cursor));
        } else {
            self.doc.ensure_buffer(area, tab, buffer, Some(cursor));
        }
        self.doc.reveal_code_caret(area, cursor);
        if reset_desired_x {
            self.doc.sync_desired_x(cursor);
        }
        // 把光标滚进视野
        if area.is_empty() {
            return;
        }
        let Some(tab_ref) = self.shell.active() else {
            return;
        };
        let Some(buffer) = tab_ref.buffer() else {
            return;
        };
        let Some(caret) = self.doc.caret_rect(area, buffer, tab_ref.scroll) else {
            return;
        };
        let mut scroll = tab_ref.scroll;
        if caret.top < area.top {
            scroll -= area.top - caret.top;
        } else if caret.bottom > area.bottom {
            scroll += caret.bottom - area.bottom;
        }
        let scroll = scroll.clamp(0.0, self.doc.max_scroll(area));
        if let Some(t) = self.shell.active_mut() {
            t.scroll = scroll;
        }
    }

    /// 光标跑出视口就把它滚回来。不做的话，往下打字光标会走到屏幕外，
    /// 用户只能一边打一边手动滚。
    pub(super) fn scroll_caret_into_view(&mut self) {
        let area = self.editor_area;
        if area.is_empty() {
            return;
        }
        let Some(tab) = self.shell.active() else {
            return;
        };
        let Some(buffer) = tab.buffer() else { return };
        let caret = self.source.caret_rect(area, buffer, tab.scroll);
        let mut scroll = tab.scroll;
        if caret.top < area.top {
            scroll -= area.top - caret.top;
        } else if caret.bottom > area.bottom {
            scroll += caret.bottom - area.bottom;
        }
        let scroll = scroll.clamp(0.0, self.source.max_scroll(area));
        if let Some(tab) = self.shell.active_mut() {
            tab.scroll = scroll;
        }
    }

    /// 主区内容变了（换标签、换库、切模式），两套排版一起失效。
    ///
    /// 令两套排版同时失效。切模式时当前活跃模式正处于切换过程，分开判断容易遗漏；
    /// 且重排本身为惰性执行，同时失效两套并无额外开销。
    pub(super) fn invalidate_main(&mut self) {
        self.commit_code_title();
        self.commit_math();
        if self.overlays.menu.as_ref().is_some_and(|menu| {
            menu.items
                .first()
                .is_some_and(|item| matches!(item.action, MenuAction::CodeLanguage(..)))
        }) {
            self.overlays.menu = None;
        }
        self.reset_scrollbars();
        self.editor_ai.invalidate();
        self.editor_ai.timer = None;
        self.doc.invalidate();
        self.source.invalidate();
        self.invalidate_workspace_panes();
        // 换了标签/视图：新内容先以渲染态示人，点进去再露源码
        self.editor_engaged = false;
    }
}
