//! 处理字符输入，并将 UTF-16 输入转换为文本编辑事件。
use super::*;

impl App {
    /// 普通字符输入（`WM_CHAR`）。
    ///
    /// 控制字符要挡掉：退格、Tab、Esc 都会以 `WM_CHAR` 再来一遍，
    /// 不挡的话文本里会混进 `\u{8}` 这类看不见的字节。
    pub fn on_char(&mut self, ch: char) -> bool {
        if !ch.is_control() {
            let _ = self.promote_mindmap_direct_input();
        }
        if !self.input_character_allowed() {
            return true;
        }
        let target = self.input_text_target();
        if self.focus == Focus::Main && self.stream_preview_active() {
            return true;
        }
        match target {
            TextTarget::Blocked => return true,
            TextTarget::BaseDateTime => {
                return self
                    .active_base_state_mut()
                    .is_some_and(|state| state.date_time_char(ch));
            }
            TextTarget::DesktopManager => {
                if let Some(panel) = self.desktop.panel.as_mut() {
                    panel.char(ch);
                }
                self.desktop_sync_live_preview();
                return true;
            }
            TextTarget::ObjectPicker => {
                return self
                    .overlays
                    .object_picker
                    .as_mut()
                    .is_some_and(|dialog| dialog.state.char(ch));
            }
            TextTarget::Menu => {
                let changed = self
                    .overlays
                    .menu
                    .as_mut()
                    .and_then(Menu::search_mut)
                    .is_some_and(|search| search.char(ch));
                if changed {
                    if let Some(menu) = self.overlays.menu.as_mut() {
                        menu.search_changed();
                    }
                }
                return changed;
            }
            TextTarget::Dialog => {
                let changed = self
                    .overlays
                    .dialog
                    .as_mut()
                    .and_then(|dialog| dialog.focused_field_mut())
                    .is_some_and(|field| field.char(ch));
                if changed {
                    if let Some(dialog) = self.overlays.dialog.as_mut() {
                        dialog.error.clear();
                    }
                }
                return changed;
            }
            TextTarget::MappedFolder => {
                let changed = self
                    .focused_field_for_target_mut(target, self.focus)
                    .is_some_and(|field| field.char(ch));
                if changed {
                    if let Some(dialog) = self.overlays.mapped_folder.as_mut() {
                        dialog.error.clear();
                    }
                }
                return changed;
            }
            TextTarget::Focused | TextTarget::Document => {}
        }
        if target == TextTarget::Focused && self.focus == Focus::Main {
            return false;
        }
        match self.focus {
            Focus::CanvasText => {
                let changed = self.focused_field_mut().is_some_and(|field| field.char(ch));
                if changed {
                    self.canvas_text_changed();
                }
                changed
            }
            Focus::Workflow => {
                if self.workflows.view.searching {
                    self.workflows.view.scroll = 0.;
                    self.workflows.view.search.char(ch)
                } else {
                    self.workflows.view.editor != Some(crate::ui::workflows::Editor::Result)
                        && self.workflows.view.field.char(ch)
                }
            }
            Focus::DocumentTitle => self
                .title_editing
                .as_mut()
                .is_some_and(|e| e.field.char(ch)),
            Focus::PropertyChip => self.on_property_chip_char(ch),
            Focus::CodeTitle => self
                .code_title_editing
                .as_mut()
                .is_some_and(|e| e.field.char(ch)),
            Focus::Math => self.math_editing.as_mut().is_some_and(|e| e.field.char(ch)),
            Focus::NavNewLibrary => {
                if let Some(c) = self.nav.creating.as_mut() {
                    if c.field.char(ch) {
                        c.error.clear();
                        return true;
                    }
                }
                false
            }
            Focus::SidebarSearch => {
                if self.side.search.char(ch) {
                    self.side.scroll = 0.0;
                    return true;
                }
                false
            }
            Focus::SidebarEditor => {
                if let Some(e) = self.side.editing.as_mut() {
                    if e.field.char(ch) {
                        e.error.clear();
                        return true;
                    }
                }
                false
            }
            Focus::Dialog => {
                if let Some(f) = self
                    .overlays
                    .dialog
                    .as_mut()
                    .and_then(|d| d.focused_field_mut())
                {
                    if f.char(ch) {
                        if let Some(d) = self.overlays.dialog.as_mut() {
                            d.error.clear();
                        }
                        return true;
                    }
                }
                false
            }
            Focus::Search => {
                let Some(s) = self.overlays.search.as_mut() else {
                    return false;
                };
                if s.query.char(ch) {
                    self.search_changed();
                    return true;
                }
                false
            }
            Focus::SettingsField => self
                .prefs
                .editing
                .as_mut()
                .map(|e| e.field.char(ch))
                .unwrap_or(false),
            Focus::SettingsSearch => {
                let changed = self.prefs.search.char(ch);
                if changed {
                    self.prefs.scroll = 0.0;
                }
                changed
            }
            Focus::VersionMessage => self.panels.version.message.char(ch),
            Focus::CommentCompose => self
                .panels
                .comments
                .pending
                .as_mut()
                .map(|p| p.field.char(ch))
                .unwrap_or(false),
            Focus::AiInput => {
                let single = ch.to_string();
                if self
                    .ai
                    .panel
                    .input
                    .buffer
                    .try_wrap_selection_with_delimiter(&single, false)
                {
                    self.update_ai_composer_popup();
                    return true;
                }
                let changed = self.ai.panel.input.char(ch);
                if changed {
                    self.update_ai_composer_popup();
                }
                changed
            }
            Focus::AiMemoryQuery => {
                let changed = self.memory_page.query.char(ch);
                if changed {
                    self.memory_page.scroll = 0.0;
                    self.refresh_ai_memory_page();
                }
                changed
            }
            Focus::AiMemoryTitle => self
                .memory_page
                .editor
                .as_mut()
                .is_some_and(|e| e.title.char(ch)),
            Focus::AiMemoryEdit => {
                if let Some(ed) = self.memory_page.editor.as_mut() {
                    let changed = ed.content.char(ch);
                    if changed {
                        ed.content.sync_multiline_scroll(ed.content_rect);
                    }
                    changed
                } else {
                    let rect = self
                        .ai
                        .layout
                        .rect_of(assistant::Hit::MemoryEditInput)
                        .unwrap_or_default();
                    self.ai.panel.memory_editing.as_mut().is_some_and(|(_, f)| {
                        let changed = f.char(ch);
                        if changed && !rect.is_empty() {
                            f.sync_multiline_scroll(rect);
                        }
                        changed
                    })
                }
            }
            Focus::AiMessageQuery => {
                let changed = self.ai.panel.search_query.char(ch);
                if changed {
                    self.ai_search_changed();
                }
                changed
            }
            Focus::ScheduleForm | Focus::ScheduleQuick | Focus::ScheduleQuery => {
                self.agenda_char(ch)
            }
            Focus::AiSessionQuery => {
                let changed = self.ai.workspace.query.char(ch);
                self.ai.workspace.scroll = 0.0;
                changed
            }
            Focus::ProviderField => self
                .prefs
                .providers
                .form
                .as_mut()
                .is_some_and(|f| f.fields[f.focus].char(ch)),
            Focus::CloudSyncField => self.cloud_sync_char(ch),
            Focus::PluginField => self.plugin_field_char(ch),
            Focus::TableCell => {
                let mut cleared_multi = false;
                let handled = self.table_editing.as_mut().is_some_and(|e| {
                    if ch.is_control() {
                        return false;
                    }
                    let single = ch.to_string();
                    if e.multi_range.is_some() {
                        e.multi_range = None;
                        e.multi_rects.clear();
                        e.field.buffer.select_all();
                        crate::ui::rich::insert(&mut e.field.buffer, &single);
                        cleared_multi = true;
                        return true;
                    }
                    if e.field
                        .buffer
                        .try_wrap_selection_with_delimiter(&single, false)
                    {
                        return true;
                    }
                    crate::ui::rich::insert(&mut e.field.buffer, &single);
                    true
                });
                if cleared_multi {
                    self.invalidate_main();
                }
                handled
            }
            Focus::BaseCell => {
                let rect = self.base_inline_input_rect().unwrap_or_default();
                self.active_base_inline_field_mut().is_some_and(|f| {
                    let changed = f.char(ch);
                    if changed && !rect.is_empty() {
                        f.sync_multiline_scroll(rect);
                    }
                    changed
                })
            }
            Focus::BaseDetailBody => self.base_detail_body_char(ch),
            Focus::MindMapNode => {
                let rect = self.mindmap_inline_input_rect().unwrap_or_default();
                let changed = self.active_mindmap_inline_field_mut().is_some_and(|f| {
                    let changed = f.char(ch);
                    if changed && !rect.is_empty() {
                        f.sync_multiline_scroll(rect);
                    }
                    changed
                });
                if changed {
                    self.invalidate_main();
                }
                changed
            }
            Focus::InboxQuick => self.views.inbox.quick.char(ch),
            Focus::InboxEdit => self
                .views
                .inbox
                .editing
                .as_mut()
                .map(|(_, f)| f.char(ch))
                .unwrap_or(false),
            Focus::MarketplaceQuery => self.marketplace_query_char(ch),
            Focus::RecentQuery => {
                if self.views.recent.query.char(ch) {
                    self.views.recent.scroll = 0.0;
                    return true;
                }
                false
            }
            Focus::FindQuery => {
                let edited = self
                    .find
                    .as_mut()
                    .map(|f| f.query.char(ch))
                    .unwrap_or(false);
                if edited {
                    self.find_query_changed();
                }
                edited
            }
            Focus::FindReplacement => self
                .find
                .as_mut()
                .map(|f| f.replacement.char(ch))
                .unwrap_or(false),
            Focus::Command => {
                let Some(c) = self.overlays.command.as_mut() else {
                    return false;
                };
                if c.query.char(ch) {
                    c.query_changed();
                    self.sync_quick_open_prefix();
                    return true;
                }
                false
            }
            Focus::AgentSource => self.agent.source_editor.as_mut().is_some_and(|editor| {
                let changed = editor.field.char(ch);
                editor.dirty |= changed;
                changed
            }),
            Focus::PeerInput => {
                let changed = self.peers.composer.char(ch);
                if changed {
                    self.peers.last_composer_edit_at = Some(std::time::Instant::now());
                }
                changed
            }
            Focus::PeerSearch => {
                let changed = self.peers.search.char(ch);
                if changed {
                    self.peers.sidebar_scroll = 0.0;
                }
                changed
            }
            Focus::PeerConfigField(99) => self.peers.sticker_search.char(ch),
            Focus::PeerConfigField(slot) => self
                .peers
                .config_form
                .as_mut()
                .and_then(|f| f.fields.get_mut(slot))
                .is_some_and(|f| f.char(ch)),
            Focus::Main => {
                let content = self.content();
                if content != MainContent::Source && content != MainContent::Document {
                    return false;
                }
                // 渲染视图：没点进去之前敲字不算（TipTap 打开文件后也不自动聚焦）
                if content == MainContent::Document && !self.editor_engaged {
                    return false;
                }
                // Enter 已在 WM_KEYDOWN / on_edit_key 中处理；Windows 仍可能随后投递
                // 一个 WM_CHAR('\r')，这里若再接受会把普通换行重复插入一次。
                if ch.is_control() && ch != '\n' && ch != '\t' {
                    return false;
                }
                let open_slash_menu = ch == '/'
                    && self.overlays.slash_trigger.is_none()
                    && self.slash_menu_enabled()
                    && content == MainContent::Document
                    && self
                        .shell
                        .active()
                        .and_then(|tab| tab.buffer())
                        .is_some_and(|buffer| {
                            !buffer.has_selection()
                                && super::slash_menu::should_trigger_slash(
                                    buffer.text(),
                                    buffer.cursor(),
                                )
                        });
                let text = if ch == '\r' {
                    "\n".to_owned()
                } else {
                    ch.to_string()
                };
                let is_newline = ch == '\r' || ch == '\n';
                let needs_code_or_math_check = !is_newline
                    && crate::ui::editor::delimiter_depends_on_code_or_math(&text)
                    && self
                        .shell
                        .active()
                        .and_then(|tab| tab.buffer())
                        .is_some_and(|buffer| buffer.has_selection());
                let in_code_or_math = if needs_code_or_math_check {
                    self.active_cursor_in_code_or_math()
                } else {
                    false
                };
                if let Some(buffer) = self.shell.active_buffer_mut() {
                    if !is_newline
                        && buffer.try_wrap_selection_with_delimiter(&text, in_code_or_math)
                    {
                        if content == MainContent::Document {
                            self.after_doc_edit(true);
                        } else {
                            self.after_edit(true);
                        }
                        return true;
                    }
                    let completed_code = if content == MainContent::Document && is_newline {
                        crate::app::editor_blocks::complete_code_fence_on_newline(buffer)
                            || crate::app::editor_blocks::complete_inline_code_on_newline(buffer)
                    } else {
                        false
                    };
                    if !completed_code
                        && content == MainContent::Document
                        && !crate::ui::editor_preferences::current().live_line_source
                    {
                        self.doc.insert(buffer, &text);
                    } else if !completed_code {
                        buffer.insert(&text);
                    }
                }
                if content == MainContent::Document {
                    self.after_doc_edit(true);
                    if open_slash_menu {
                        let _ = self.open_slash_insert_menu();
                    } else if self.overlays.slash_trigger.is_some() {
                        self.sync_slash_menu_from_buffer();
                    }
                } else {
                    self.after_edit(true);
                }
                true
            }
        }
    }

    pub fn on_utf16_char(&mut self, unit: u16) -> bool {
        self.sync_input_scopes();
        if (0xd800..=0xdbff).contains(&unit) {
            let _ = self.promote_mindmap_direct_input();
            if !self.input_character_allowed() {
                self.high_surrogate = None;
                return true;
            }
            self.high_surrogate = Some((unit, self.current_input_owner()));
            return true;
        }
        let high = self.high_surrogate.take();
        if (0xdc00..=0xdfff).contains(&unit) {
            if let Some((high, owner)) = high {
                if owner == self.current_input_owner() {
                    if let Some(ch) = char::from_u32(
                        0x10000 + ((u32::from(high) - 0xd800) << 10) + (u32::from(unit) - 0xdc00),
                    ) {
                        return self.on_char(ch);
                    }
                }
            }
            return false;
        }
        char::from_u32(u32::from(unit)).is_some_and(|ch| self.on_char(ch))
    }
}
