//! 管理输入焦点、输入法组合输入和光标位置。
use super::*;

impl App {
    /// 当前拿着键盘焦点的输入框（不是主区时）。IME 三个入口都走它分派。
    pub(super) fn focused_field_mut(&mut self) -> Option<&mut TextField> {
        self.sync_input_scopes();
        let target = self.input_text_target();
        self.focused_field_for_target_mut(target, self.focus)
    }

    /// 返回指定文本作用域与焦点拥有的字段；失效时不回退到父作用域。
    pub(super) fn focused_field_for_target_mut(
        &mut self,
        target: TextTarget,
        focus: Focus,
    ) -> Option<&mut TextField> {
        if target == TextTarget::Focused
            && self.sched.view.is_read_only()
            && matches!(focus, Focus::ScheduleQuick | Focus::ScheduleForm)
        {
            return None;
        }
        match target {
            TextTarget::DesktopManager => self
                .desktop
                .panel
                .as_mut()
                .and_then(|panel| panel.focused_field_mut()),
            TextTarget::ObjectPicker => self
                .overlays
                .object_picker
                .as_mut()
                .map(|dialog| &mut dialog.state.query),
            TextTarget::Menu => self.overlays.menu.as_mut().and_then(Menu::search_mut),
            TextTarget::MappedFolder => {
                self.overlays
                    .mapped_folder
                    .as_mut()
                    .map(|dialog| match dialog.active {
                        mapped_folder::Field::Name => &mut dialog.name,
                        mapped_folder::Field::Include => &mut dialog.include,
                        mapped_folder::Field::Exclude => &mut dialog.exclude,
                    })
            }
            TextTarget::Dialog => self
                .overlays
                .dialog
                .as_mut()
                .and_then(|dialog| dialog.focused_field_mut()),
            TextTarget::Focused => match focus {
                Focus::CanvasText => match self.shell.active_mut().map(|tab| &mut tab.kind) {
                    Some(TabKind::Viewer {
                        content: viewer::Content::Canvas(state),
                        ..
                    }) => state.editor.as_mut().map(|edit| &mut edit.field),
                    _ => None,
                },
                Focus::Workflow => {
                    if self.workflows.view.searching {
                        Some(&mut self.workflows.view.search)
                    } else {
                        (self.workflows.view.editor != Some(crate::ui::workflows::Editor::Result))
                            .then_some(&mut self.workflows.view.field)
                    }
                }
                Focus::DocumentTitle => self.title_editing.as_mut().map(|e| &mut e.field),
                Focus::PropertyChip => self.craft.props_field_mut(),
                Focus::CodeTitle => self.code_title_editing.as_mut().map(|e| &mut e.field),
                Focus::Math => self.math_editing.as_mut().map(|e| &mut e.field),
                Focus::NavNewLibrary => self.nav.creating.as_mut().map(|c| &mut c.field),
                Focus::SidebarSearch => Some(&mut self.side.search),
                Focus::SidebarEditor => self.side.editing.as_mut().map(|e| &mut e.field),
                Focus::Dialog => None,
                Focus::Search => self.overlays.search.as_mut().map(|s| &mut s.query),
                Focus::SettingsField => self.prefs.editing.as_mut().map(|e| &mut e.field),
                Focus::SettingsSearch => Some(&mut self.prefs.search),
                Focus::VersionMessage => Some(&mut self.panels.version.message),
                Focus::CommentCompose => {
                    self.panels.comments.pending.as_mut().map(|p| &mut p.field)
                }
                Focus::AiInput => Some(&mut self.ai.panel.input),
                Focus::AiMemoryQuery => Some(&mut self.memory_page.query),
                Focus::AiMemoryTitle => self.memory_page.editor.as_mut().map(|e| &mut e.title),
                Focus::AiMemoryEdit => self
                    .memory_page
                    .editor
                    .as_mut()
                    .map(|e| &mut e.content)
                    .or_else(|| self.ai.panel.memory_editing.as_mut().map(|(_, f)| f)),
                Focus::AiMessageQuery => Some(&mut self.ai.panel.search_query),
                Focus::ScheduleQuick => Some(&mut self.sched.view.quick),
                Focus::ScheduleQuery => Some(&mut self.sched.view.query),
                Focus::ScheduleForm => {
                    let panel = self.sched.view.panel.as_mut()?;
                    panel.field_mut(panel.focus?)
                }
                Focus::AiSessionQuery => Some(&mut self.ai.workspace.query),
                Focus::ProviderField => self
                    .prefs
                    .providers
                    .form
                    .as_mut()
                    .map(|f| &mut f.fields[f.focus]),
                Focus::CloudSyncField => self.cloud_sync_field_mut(),
                Focus::PluginField => self.plugin_field_mut(),
                Focus::TableCell => self.table_editing.as_mut().map(|e| &mut e.field),
                Focus::BaseCell => self.active_base_inline_field_mut(),
                Focus::BaseDetailBody => self.active_base_detail_body_field_mut(),
                Focus::MindMapNode => self.active_mindmap_inline_field_mut(),
                Focus::InboxQuick => Some(&mut self.views.inbox.quick),
                Focus::InboxEdit => self.views.inbox.editing.as_mut().map(|(_, f)| f),
                Focus::MarketplaceQuery => Some(&mut self.marketplace.view.query),
                Focus::RecentQuery => Some(&mut self.views.recent.query),
                Focus::FindQuery => self.find.as_mut().map(|f| &mut f.query),
                Focus::FindReplacement => self.find.as_mut().map(|f| &mut f.replacement),
                Focus::Command => self.overlays.command.as_mut().map(|c| &mut c.query),
                Focus::AgentSource => self.agent.source_editor.as_mut().map(|e| &mut e.field),
                Focus::PeerInput => Some(&mut self.peers.composer),
                Focus::PeerSearch => Some(&mut self.peers.search),
                Focus::PeerConfigField(99) => Some(&mut self.peers.sticker_search),
                Focus::PeerConfigField(slot) => self
                    .peers
                    .config_form
                    .as_mut()
                    .and_then(|f| f.fields.get_mut(slot)),
                Focus::Main => None,
            },
            TextTarget::BaseDateTime => None,
            TextTarget::Document | TextTarget::Blocked => None,
        }
    }

    /// 主区是否接收输入法/键盘的编辑输入。
    pub(super) fn main_accepts_input(&self) -> bool {
        match self.content() {
            MainContent::Source => true,
            MainContent::Document => {
                self.active_doc_lens() == crate::ui::doc_lens::DocLens::Manuscript
                    && self.editor_engaged
            }
            _ => false,
        }
    }

    pub fn on_ime_composition(&mut self, text: &str, cursor: usize) {
        if !self.ime_input_allowed() {
            return;
        }
        let target = self.input_text_target();
        if target == TextTarget::Blocked {
            return;
        }
        if target == TextTarget::DesktopManager {
            let Some(panel) = self.desktop.panel.as_mut() else {
                return;
            };
            if let Some(f) = panel.focused_field_mut() {
                f.buffer.set_composition(text, cursor);
            }
            return;
        }
        if target == TextTarget::ObjectPicker
            || target == TextTarget::Menu
            || target == TextTarget::Dialog
            || target == TextTarget::MappedFolder
            || target == TextTarget::Focused
        {
            if target == TextTarget::Focused && self.focus == Focus::TableCell {
                let mut cleared_multi = false;
                if let Some(e) = self.table_editing.as_mut() {
                    if e.multi_range.is_some() {
                        e.multi_range = None;
                        e.multi_rects.clear();
                        e.field.buffer.select_all();
                        cleared_multi = true;
                    }
                    crate::ui::rich::compose(&mut e.field.buffer, text, cursor);
                }
                if cleared_multi {
                    self.invalidate_main();
                }
                return;
            }
            if let Some(f) = self.focused_field_for_target_mut(target, self.focus) {
                f.buffer.set_composition(text, cursor);
            }
            if self.focus == Focus::PropertyChip {
                self.sync_doc_props_editing();
                self.invalidate_main();
            } else if self.focus == Focus::MindMapNode {
                self.invalidate_main();
            }
            return;
        }
        if target != TextTarget::Document || !self.main_accepts_input() {
            return;
        }
        let rich = self.content() == MainContent::Document
            && !crate::ui::editor_preferences::current().live_line_source;
        if let Some(buffer) = self.shell.active_buffer_mut() {
            if rich {
                crate::ui::rich::compose(buffer, text, cursor);
            } else {
                buffer.set_composition(text, cursor);
            }
        }
        self.after_edit(true);
    }

    pub fn on_ime_commit(&mut self, text: &str) {
        if !self.ime_input_allowed() {
            return;
        }
        let target = self.input_text_target();
        if target == TextTarget::Blocked {
            return;
        }
        if target == TextTarget::DesktopManager {
            let Some(panel) = self.desktop.panel.as_mut() else {
                return;
            };
            if let Some(f) = panel.focused_field_mut() {
                f.buffer.commit_composition(text);
            }
            panel.commit_focused_field();
            return;
        }
        self.high_surrogate = None;
        if target == TextTarget::ObjectPicker
            || target == TextTarget::Menu
            || target == TextTarget::Dialog
            || target == TextTarget::MappedFolder
            || target == TextTarget::Focused
        {
            if text.is_empty() {
                self.on_ime_cancel();
                return;
            }
            if target == TextTarget::Focused && self.focus == Focus::TableCell {
                let mut cleared_multi = false;
                if let Some(e) = self.table_editing.as_mut() {
                    e.field.buffer.cancel_composition();
                    if e.multi_range.is_some() {
                        e.multi_range = None;
                        e.multi_rects.clear();
                        e.field.buffer.select_all();
                        crate::ui::rich::insert(&mut e.field.buffer, text);
                        cleared_multi = true;
                    } else if !e
                        .field
                        .buffer
                        .try_wrap_selection_with_delimiter(text, false)
                    {
                        crate::ui::rich::insert(&mut e.field.buffer, text);
                    }
                }
                if cleared_multi {
                    self.invalidate_main();
                }
                return;
            }
            let is_ai_input = self.focus == Focus::AiInput;
            if let Some(f) = self.focused_field_for_target_mut(target, self.focus) {
                f.buffer.cancel_composition();
                if !(is_ai_input && f.buffer.try_wrap_selection_with_delimiter(text, false)) {
                    f.buffer.commit_composition(text);
                }
            }
            if self.focus == Focus::PropertyChip {
                self.sync_doc_props_editing();
                self.invalidate_main();
            } else if self.focus == Focus::MindMapNode {
                self.invalidate_main();
            }
            self.after_field_edit();
            return;
        }
        if target != TextTarget::Document || !self.main_accepts_input() {
            return;
        }
        if text.is_empty() {
            self.on_ime_cancel();
            return;
        }
        let in_code_or_math = self.active_cursor_in_code_or_math();
        let rich = !in_code_or_math
            && self.content() == MainContent::Document
            && !crate::ui::editor_preferences::current().live_line_source;
        if let Some(buffer) = self.shell.active_buffer_mut() {
            buffer.cancel_composition();
            if !buffer.try_wrap_selection_with_delimiter(text, in_code_or_math) {
                if rich {
                    crate::ui::rich::insert(buffer, text);
                } else {
                    buffer.commit_composition(text);
                }
            }
        }
        self.after_edit(true);
        if self.overlays.slash_trigger.is_some() {
            self.sync_slash_menu_from_buffer();
        }
    }

    pub fn on_ime_cancel(&mut self) {
        let document_had_composition = self
            .shell
            .active()
            .and_then(|tab| tab.buffer())
            .is_some_and(|buffer| buffer.composition().is_some());
        self.reset_input_ownership();
        let document_has_composition = self
            .shell
            .active()
            .and_then(|tab| tab.buffer())
            .is_some_and(|buffer| buffer.composition().is_some());
        if document_had_composition && !document_has_composition {
            self.after_edit(true);
        } else if self.focus == Focus::PropertyChip {
            self.sync_doc_props_editing();
            self.invalidate_main();
        } else if self.focus == Focus::MindMapNode {
            self.invalidate_main();
        }
    }

    /// 渲染并裁剪后的光标矩形是输入法定位几何的唯一来源。
    pub fn caret_in_client(&self) -> Option<Rect> {
        self.list.caret_rect()
    }
}
