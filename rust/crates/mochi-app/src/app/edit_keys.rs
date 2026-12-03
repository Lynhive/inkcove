//! 根据按键处理编辑器输入和编辑命令。
use super::*;

impl App {
    /// Compatibility entry for tests and programmatic key input.
    pub fn on_edit_key(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        self.dispatch_key_action(HWND(self.hwnd_raw as *mut _), key, shift, ctrl, false)
    }

    pub(super) fn edit_focused_key(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN};
        if key == VK_ESCAPE.0 && self.cancel_document_pointer_edit() {
            return true;
        }
        if self.focus == Focus::Main && key == VK_ESCAPE.0 && self.close_time_machine_diff() {
            return true;
        }
        if self.focus == Focus::Main && key == VK_ESCAPE.0 && self.cancel_editor_image_drag() {
            return true;
        }
        if self.focus == Focus::Main && key == VK_ESCAPE.0 && self.cancel_editor_craft_mode() {
            return true;
        }
        if self.focus == Focus::PropertyChip {
            return self.on_property_chip_key(key, shift, ctrl);
        }
        if self.focus == Focus::Main && key == VK_ESCAPE.0 {
            if let Some(viewer::Content::Base(state)) = self.viewer_content_mut() {
                if state.close_popup() {
                    return true;
                }
            }
        }
        if self.focus == Focus::DocumentTitle {
            let Some(edit) = self.title_editing.as_mut() else {
                return false;
            };
            if ctrl && (key == 0x5a || key == 0x59) {
                if key == 0x59 || shift {
                    edit.field.buffer.redo();
                } else {
                    edit.field.buffer.undo();
                }
                return true;
            }
            return match edit.field.key(key, shift, ctrl) {
                FieldKey::Submit => {
                    self.commit_title();
                    true
                }
                FieldKey::Cancel => {
                    self.title_editing = None;
                    self.focus = Focus::Main;
                    true
                }
                FieldKey::Edited => true,
                FieldKey::Ignored => false,
            };
        }
        if self.focus == Focus::Main && self.editor_ai.ghost.is_some() {
            if key == 9 && !ctrl && !shift {
                return self.accept_prediction(0);
            }
            if key == VK_ESCAPE.0 {
                self.editor_ai.invalidate();
                return true;
            }
        }
        if self.focus == Focus::Main
            && self.overlays.dialog.is_none()
            && matches!(self.viewer_tab(), Some((_, viewer::Content::Pdf(_))))
        {
            if (key == 0x2e || key == 0x08)
                && crate::ui::settings_values::boolean("editorLayout.annotationsVisible", true)
            {
                self.pdf_delete_selected();
                return true;
            }
            if key == VK_ESCAPE.0 {
                if let Some(viewer::Content::Pdf(s)) = self.viewer_content_mut() {
                    s.annotations.draft = None;
                    s.annotations.selected = None;
                    s.annotations.tool = pdf_annotations::Tool::Select;
                }
                self.drag = None;
                return true;
            }
        }
        match self.focus {
            Focus::PropertyChip => self.on_property_chip_key(key, shift, ctrl),
            Focus::CanvasText => self.canvas_key(key, shift, ctrl),
            Focus::Workflow => self.workflows_key(key, shift, ctrl),
            Focus::AgentSource => {
                let Some(editor) = self.agent.source_editor.as_mut() else {
                    self.focus = Focus::Main;
                    return false;
                };
                match editor.field.multiline_key(editor.area, key, shift, ctrl) {
                    FieldKey::Submit => {
                        if ctrl {
                            self.save_agent_source();
                        }
                        true
                    }
                    FieldKey::Cancel => {
                        self.agent.source_editor = None;
                        self.focus = Focus::Main;
                        true
                    }
                    FieldKey::Edited => {
                        editor.dirty = true;
                        true
                    }
                    FieldKey::Ignored => false,
                }
            }
            Focus::InboxQuick => self.inbox_quick_key(key, shift, ctrl),
            Focus::InboxEdit => {
                let rect = self
                    .views
                    .inbox_layout
                    .rect_of(views::inbox::Hit::EditField)
                    .unwrap_or_default();
                let Some((_, f)) = self.views.inbox.editing.as_mut() else {
                    self.focus = Focus::Main;
                    return false;
                };
                match f.multiline_key(rect, key, shift, ctrl) {
                    // textarea 里回车是换行；Ctrl+Enter 保存
                    FieldKey::Submit => {
                        if ctrl {
                            self.save_inbox_edit();
                        }
                        true
                    }
                    FieldKey::Cancel => {
                        self.views.inbox.editing = None;
                        self.focus = Focus::Main;
                        true
                    }
                    FieldKey::Edited => true,
                    FieldKey::Ignored => false,
                }
            }
            Focus::MarketplaceQuery => self.marketplace_query_key(key, shift, ctrl),
            Focus::RecentQuery => match self.views.recent.query.key(key, shift, ctrl) {
                FieldKey::Cancel => {
                    self.views.recent.query.clear();
                    self.focus = Focus::Main;
                    true
                }
                FieldKey::Submit => true,
                FieldKey::Edited => {
                    self.views.recent.scroll = 0.0;
                    true
                }
                FieldKey::Ignored => false,
            },
            Focus::ScheduleForm | Focus::ScheduleQuick | Focus::ScheduleQuery => {
                self.agenda_field_key(key, shift, ctrl)
            }
            Focus::PeerInput | Focus::PeerSearch | Focus::PeerConfigField(_) => {
                self.on_peers_key(key, shift, ctrl)
            }
            Focus::AiSessionQuery => !matches!(
                self.ai.workspace.query.key(key, shift, ctrl),
                FieldKey::Ignored
            ),
            Focus::AiMessageQuery => match self.ai.panel.search_query.key(key, shift, ctrl) {
                FieldKey::Submit => {
                    self.ai_search_next(if shift { -1 } else { 1 });
                    true
                }
                FieldKey::Cancel => {
                    self.ai_close_search();
                    true
                }
                FieldKey::Edited => {
                    self.ai_search_changed();
                    true
                }
                FieldKey::Ignored => false,
            },
            Focus::CloudSyncField => self.cloud_sync_key(key, shift, ctrl),
            Focus::PluginField => self.plugin_field_key(key, shift, ctrl),
            Focus::ProviderField => {
                if key == 9 {
                    if let Some(f) = self.prefs.providers.form.as_mut() {
                        let visible_fields = f.visible_fields();
                        if visible_fields > 0 {
                            f.focus = (f.focus + if shift { visible_fields - 1 } else { 1 })
                                % visible_fields;
                        }
                    }
                    return true;
                }
                let result = self
                    .prefs
                    .providers
                    .form
                    .as_mut()
                    .map(|f| f.fields[f.focus].key(key, shift, ctrl));
                match result {
                    Some(FieldKey::Submit) => {
                        self.prefs.providers.status = match self.save_provider_form() {
                            Ok(()) => mochi_i18n::text("app.provider.saved").into(),
                            Err(error) => mochi_i18n::message(
                                "app.provider.action_failed",
                                &[("error", error.to_string())],
                            ),
                        };
                    }
                    Some(FieldKey::Cancel) => {
                        self.prefs.providers.form = None;
                        self.focus = Focus::Main;
                    }
                    _ => {}
                }
                !matches!(result, None | Some(FieldKey::Ignored))
            }
            Focus::TableCell => {
                if key == 27 {
                    self.table_editing = None;
                    self.focus = Focus::Main;
                    return true;
                }
                if key == 13 {
                    if self
                        .table_editing
                        .as_ref()
                        .is_some_and(|e| e.field.buffer.composition().is_some())
                    {
                        return true;
                    }
                    // Shift+Enter：在当前单元格内软换行（落盘自动编码为 `<br>`）
                    if shift && !ctrl {
                        if let Some(edit) = self.table_editing.as_mut() {
                            crate::ui::rich::insert(&mut edit.field.buffer, "\n");
                        }
                        return true;
                    }
                    // Ctrl+Enter：显式跳出整张表格并在表下方插入新段落
                    if ctrl {
                        self.enter_after_table_cell();
                        return true;
                    }
                    // 普通 Enter：移至下一行同一列；末行有内容时续建新行，空末行再按 Enter 跳出表格
                    self.advance_table_cell_row_on_enter();
                    return true;
                }
                if key == 9 {
                    self.advance_table_cell_on_tab(shift);
                    return true;
                }
                self.table_editing
                    .as_mut()
                    .is_some_and(|e| e.key(key, shift, ctrl))
            }
            Focus::BaseCell => self.base_focused_cell_key(key, shift, ctrl),
            Focus::BaseDetailBody => self.base_detail_body_key(key, shift, ctrl),
            Focus::MindMapNode => self.mindmap_focused_node_key(key, shift, ctrl),
            Focus::CodeTitle => self.code_title_key(key, shift, ctrl),
            Focus::Math => self.math_key(key, shift, ctrl),
            Focus::DocumentTitle => false,
            Focus::AiInput => {
                if !ctrl && self.handle_ai_composer_popup_key(key) {
                    return true;
                }
                if key == 13 && !shift {
                    self.ai_send(HWND(self.hwnd_raw as *mut _));
                    return true;
                }
                let rect = self
                    .ai
                    .layout
                    .rect_of(assistant::Hit::Input)
                    .unwrap_or_default();
                match self.ai.panel.input.multiline_key(rect, key, shift, ctrl) {
                    FieldKey::Submit => {
                        // Enter 发送；单行框忽略 Shift+Enter
                        if !shift {
                            let hwnd = HWND(self.hwnd_raw as *mut _);
                            self.ai_send(hwnd);
                        }
                        true
                    }
                    FieldKey::Cancel => {
                        if self.ai.panel.is_streaming() {
                            self.ai_cancel();
                        } else {
                            self.focus = Focus::Main;
                        }
                        true
                    }
                    FieldKey::Edited => {
                        self.update_ai_composer_popup();
                        true
                    }
                    FieldKey::Ignored => false,
                }
            }
            Focus::AiMemoryQuery => match self.memory_page.query.key(key, shift, ctrl) {
                FieldKey::Cancel => {
                    self.memory_page.query.clear();
                    self.refresh_ai_memory_page();
                    self.focus = Focus::Main;
                    true
                }
                FieldKey::Submit => true,
                FieldKey::Edited => {
                    self.memory_page.scroll = 0.0;
                    self.refresh_ai_memory_page();
                    true
                }
                FieldKey::Ignored => false,
            },
            Focus::AiMemoryTitle => {
                if key == 9 {
                    self.focus = Focus::AiMemoryEdit;
                    return true;
                }
                let result = self
                    .memory_page
                    .editor
                    .as_mut()
                    .map(|e| e.title.key(key, shift, ctrl));
                match result {
                    Some(FieldKey::Submit) => {
                        self.focus = Focus::AiMemoryEdit;
                        true
                    }
                    Some(FieldKey::Cancel) => {
                        self.cancel_ai_memory_page_editor();
                        true
                    }
                    Some(FieldKey::Edited) => true,
                    _ => false,
                }
            }
            Focus::AiMemoryEdit => {
                if let Some(editor) = self.memory_page.editor.as_mut() {
                    if key == 27 {
                        self.cancel_ai_memory_page_editor();
                        return true;
                    }
                    if key == 13 && ctrl {
                        self.save_ai_memory_page_editor();
                        return true;
                    }
                    if key == 13 {
                        editor.content.buffer.insert("\n");
                        editor.content.sync_multiline_scroll(editor.content_rect);
                        return true;
                    }
                    let rect = editor.content_rect;
                    return !matches!(
                        editor.content.multiline_key(rect, key, shift, ctrl),
                        FieldKey::Ignored
                    );
                }
                let rect = self
                    .ai
                    .layout
                    .rect_of(assistant::Hit::MemoryEditInput)
                    .unwrap_or_default();
                if let Some((_, field)) = self.ai.panel.memory_editing.as_mut() {
                    if key == 27 {
                        self.cancel_ai_memory_edit();
                        return true;
                    }
                    if key == 13 && !shift {
                        self.save_edit_ai_memory();
                        return true;
                    }
                    if key == 13 && shift {
                        field.buffer.insert("\n");
                        if !rect.is_empty() {
                            field.sync_multiline_scroll(rect);
                        }
                        return true;
                    }
                    return !matches!(
                        field.multiline_key(rect, key, shift, ctrl),
                        FieldKey::Ignored
                    );
                }
                false
            }
            Focus::VersionMessage => match self.panels.version.message.key(key, shift, ctrl) {
                // textarea 里回车是换行；单行框里当作「无事」，Esc 失焦
                FieldKey::Submit => true,
                FieldKey::Cancel => {
                    self.focus = Focus::Main;
                    true
                }
                FieldKey::Edited => true,
                FieldKey::Ignored => false,
            },
            Focus::CommentCompose => {
                let Some(p) = self.panels.comments.pending.as_mut() else {
                    self.focus = Focus::Main;
                    return false;
                };
                let rect = self
                    .panels
                    .comments_layout
                    .rect_of(comments::Hit::ComposeField)
                    .unwrap_or_default();
                match p.field.multiline_key(rect, key, shift, ctrl) {
                    // Ctrl+Enter 发送；单独回车在多行框里是换行，这里忽略
                    FieldKey::Submit => {
                        if ctrl {
                            self.submit_comment();
                        }
                        true
                    }
                    FieldKey::Cancel => {
                        self.panels.comments.pending = None;
                        self.focus = Focus::Main;
                        true
                    }
                    FieldKey::Edited => true,
                    FieldKey::Ignored => false,
                }
            }
            Focus::SettingsField => {
                if self.adjust_numeric_setting(key, shift, ctrl) {
                    return true;
                }
                let Some(e) = self.prefs.editing.as_mut() else {
                    self.focus = Focus::Main;
                    return false;
                };
                match e.field.key(key, shift, ctrl) {
                    FieldKey::Submit => {
                        self.commit_settings_field();
                        true
                    }
                    FieldKey::Cancel => {
                        self.prefs.editing = None;
                        self.focus = Focus::Main;
                        true
                    }
                    FieldKey::Edited => true,
                    FieldKey::Ignored => false,
                }
            }
            Focus::SettingsSearch => match self.prefs.search.key(key, shift, ctrl) {
                FieldKey::Cancel | FieldKey::Submit => {
                    self.focus = Focus::Main;
                    true
                }
                FieldKey::Edited => {
                    self.prefs.scroll = 0.0;
                    true
                }
                FieldKey::Ignored => false,
            },
            Focus::Search => {
                use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_UP};
                let Some(s) = self.overlays.search.as_mut() else {
                    self.focus = Focus::Main;
                    return false;
                };
                if key == VK_DOWN.0 || key == VK_UP.0 {
                    s.move_selection(if key == VK_DOWN.0 { 1 } else { -1 });
                    return true;
                }
                let before = s.query.text().to_owned();
                match s.query.key(key, shift, ctrl) {
                    FieldKey::Submit => {
                        self.open_selected_search_row();
                        true
                    }
                    FieldKey::Cancel => {
                        self.close_search();
                        true
                    }
                    FieldKey::Edited => {
                        if s.query.text() != before {
                            self.search_changed();
                        }
                        true
                    }
                    FieldKey::Ignored => false,
                }
            }
            // Dialogs own independent scopes and never route through a parent field.
            Focus::Dialog => false,
            Focus::SidebarSearch => match self.side.search.key(key, shift, ctrl) {
                FieldKey::Cancel => {
                    self.side.search.clear();
                    self.focus = Focus::Main;
                    true
                }
                FieldKey::Submit => true,
                FieldKey::Edited => {
                    self.side.scroll = 0.0;
                    true
                }
                FieldKey::Ignored => false,
            },
            Focus::SidebarEditor => {
                let Some(e) = self.side.editing.as_mut() else {
                    self.focus = Focus::Main;
                    return false;
                };
                match e.field.key(key, shift, ctrl) {
                    FieldKey::Submit => {
                        self.confirm_sidebar_edit();
                        true
                    }
                    FieldKey::Cancel => {
                        self.side.editing = None;
                        self.focus = Focus::Main;
                        true
                    }
                    FieldKey::Edited => true,
                    FieldKey::Ignored => false,
                }
            }
            Focus::NavNewLibrary => {
                let Some(c) = self.nav.creating.as_mut() else {
                    self.focus = Focus::Main;
                    return false;
                };
                match c.field.key(key, shift, ctrl) {
                    FieldKey::Submit => {
                        self.confirm_new_library();
                        true
                    }
                    FieldKey::Cancel => {
                        self.nav.creating = None;
                        self.focus = Focus::Main;
                        true
                    }
                    FieldKey::Edited => true,
                    FieldKey::Ignored => false,
                }
            }
            Focus::FindQuery | Focus::FindReplacement => self.on_find_key(key, shift, ctrl),
            Focus::Command => self.on_command_key(key, shift, ctrl),
            Focus::Main => {
                if self.base_main_cursor_key(key, shift, ctrl) {
                    return true;
                }
                let content = self.content();
                if content == MainContent::Standalone(WorkspaceView::Schedule) && !ctrl {
                    return self.schedule_key(key, shift);
                }
                if content == MainContent::Home && !ctrl {
                    match key {
                        0x09 => return self.home.navigate(self.editor_area, shift),
                        0x0D | 0x20 => {
                            if let Some(action) = self.home.focused_action() {
                                self.run_home_action(action);
                                return true;
                            }
                        }
                        0x1B => return self.home.clear_keyboard_focus(),
                        _ => {}
                    }
                }
                if content == MainContent::Document {
                    if !ctrl && self.handle_inline_diff_key(key as u32) {
                        return true;
                    }
                    if !self.editor_engaged {
                        return false;
                    }
                    // Enter 的编辑操作只在 keydown 执行；随后排队的 WM_CHAR
                    // 控制字符会被字符入口忽略，避免重复插入换行。
                    if key == VK_RETURN.0 && !ctrl {
                        if let Some(buffer) = self.shell.active_buffer_mut() {
                            if crate::app::editor_blocks::complete_code_fence_on_newline(buffer)
                                || crate::app::editor_blocks::complete_inline_code_on_newline(
                                    buffer,
                                )
                            {
                                self.after_doc_edit(true);
                                return true;
                            }
                        }
                    }
                    let Some(buffer) = self.shell.active_buffer_mut() else {
                        return false;
                    };
                    let outcome = self.doc.handle_key(buffer, key, shift, ctrl);
                    if outcome.handled {
                        if outcome.text_changed {
                            self.after_doc_edit(!outcome.keep_desired);
                        } else {
                            self.editor_ai.invalidate();
                            self.editor_ai.timer = None;
                            self.after_doc_selection_change(!outcome.keep_desired);
                        }
                    }
                    return outcome.handled;
                }
                if content != MainContent::Source {
                    return false;
                }
                // `source` 和 `shell` 是两个互不相干的字段，同时借用是合法的
                let Some(buffer) = self.shell.active_buffer_mut() else {
                    return false;
                };
                let outcome = self.source.handle_key(buffer, key, shift, ctrl);
                if outcome.handled {
                    if outcome.text_changed {
                        self.after_edit(!outcome.keep_desired);
                    } else {
                        self.editor_ai.invalidate();
                        self.editor_ai.timer = None;
                        self.after_source_selection_change(!outcome.keep_desired);
                    }
                }
                outcome.handled
            }
        }
    }
}

#[cfg(test)]
mod codex_provider_focus_tests {
    use super::*;

    #[test]
    fn provider_tab_navigation_skips_hidden_codex_api_key_field() {
        let parent_dir = tempfile::tempdir().unwrap();
        let parent = parent_dir.path().to_path_buf();
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            parent.join("settings.json"),
        ))))
        .unwrap();
        let mut form = crate::ui::providers::Form::new(mochi_core::ai::models::AiProvider {
            protocol: crate::ui::providers::CODEX_PROTOCOL.into(),
            ..Default::default()
        });
        form.focus = 2;
        app.prefs.providers.form = Some(form);
        app.focus = Focus::ProviderField;

        assert!(app.edit_focused_key(9, false, false));
        assert_eq!(app.prefs.providers.form.as_ref().unwrap().focus, 0);
        assert!(app.edit_focused_key(9, true, false));
        assert_eq!(app.prefs.providers.form.as_ref().unwrap().focus, 2);
        assert_eq!(
            app.prefs.providers.form.as_ref().unwrap().visible_fields(),
            3
        );

        drop(app);
    }
}
