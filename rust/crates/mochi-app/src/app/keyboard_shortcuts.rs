//! 识别应用快捷键，并分派对应的页面和面板操作。
use super::*;

impl App {
    /// Repeated native keydowns are suppressed only when the initial F8 press
    /// belongs to the assistant, leaving IME and modal input alone.
    pub fn should_suppress_voice_key_repeat(&mut self) -> bool {
        if self.focus != Focus::AiInput || self.has_modal_input_scope() {
            return false;
        }
        let previous_surface = self.ai_current_surface();
        let keyboard_surface = self.ai_surfaces.focused;
        self.ai_activate_surface(keyboard_surface);
        let composing = self.ai.panel.input.buffer.composition().is_some();
        self.ai_activate_surface(previous_surface);
        !composing
    }

    /// Compatibility entry; native input uses one scope traversal per keydown.
    pub fn on_accelerator(
        &mut self,
        hwnd: HWND,
        key: u16,
        shift: bool,
        ctrl: bool,
        alt: bool,
    ) -> bool {
        self.dispatch_key_action(hwnd, key, shift, ctrl, alt)
    }

    pub(super) fn window_accelerator(
        &mut self,
        hwnd: HWND,
        key: u16,
        shift: bool,
        ctrl: bool,
        alt: bool,
    ) -> bool {
        use crate::ui::shortcuts::{Chord, Mapping};
        let input = Chord {
            key,
            ctrl,
            alt,
            shift,
        };
        // F8 is a composer-only voice action. Pointer routing can temporarily
        // activate the other assistant controller, so dispatch against the
        // keyboard-focused surface and restore the previous controller. Modal
        // scopes stop before reaching this window-level handler.
        if input.key == 0x77
            && !input.ctrl
            && !input.alt
            && !input.shift
            && self.focus == Focus::AiInput
        {
            let previous_surface = self.ai_current_surface();
            let keyboard_surface = self.ai_surfaces.focused;
            self.ai_activate_surface(keyboard_surface);
            let composing = self.ai.panel.input.buffer.composition().is_some();
            if !composing {
                self.toggle_voice_from_command();
            }
            self.ai_activate_surface(previous_surface);
            return !composing;
        }
        let effective = match crate::ui::shortcuts::translate(input) {
            Mapping::Original(c) => c,
            Mapping::Suppressed => return true,
            Mapping::Unchanged => input,
        };
        let handled = if effective
            == (Chord {
                key: 32,
                ctrl: true,
                alt: false,
                shift: true,
            }) {
            self.show_capture();
            true
        } else if effective.alt
            && !effective.ctrl
            && !effective.shift
            && matches!(effective.key, 0x25 | 0x27)
        {
            self.navigate_tab(if effective.key == 0x25 {
                NavigationDirection::Back
            } else {
                NavigationDirection::Forward
            })
        } else if effective.alt {
            self.on_alt_shortcut(effective.key, effective.shift, effective.ctrl)
        } else {
            self.on_shortcut(hwnd, effective.key, effective.shift, effective.ctrl)
        };
        // 插件快捷键只补充墨池未占用的组合，不能覆盖内置快捷键。
        let handled = handled
            || self.plugin_keybinding(
                effective.key,
                effective.ctrl,
                effective.shift,
                effective.alt,
            );
        self.suppress_alt_char = alt && handled;
        handled
    }

    /// 日程页主区（不在输入框里）拥有 Ctrl+Z / Ctrl+Y。
    fn schedule_page_focused(&self) -> bool {
        self.focus == Focus::Main
            && self.overlays.dialog.is_none()
            && self.state.view == WorkspaceView::Schedule
            && self.content() == MainContent::Standalone(WorkspaceView::Schedule)
    }

    pub fn take_suppressed_alt_char(&mut self) -> bool {
        std::mem::take(&mut self.suppress_alt_char)
    }

    pub fn on_shortcut(&mut self, hwnd: HWND, key: u16, shift: bool, ctrl: bool) -> bool {
        if self.overlays.image_preview.is_some() {
            return true;
        }
        if ctrl && self.focus == Focus::TableCell {
            let format = match (key, shift) {
                (0x42, false) => Some(Format::Bold),
                (0x49, false) => Some(Format::Italic),
                (0x55, false) => Some(Format::Underline),
                (0x58, true) => Some(Format::Strike),
                _ => None,
            };
            if let (Some(format), Some(edit)) = (format, self.table_editing.as_mut()) {
                crate::ui::rich::apply_format(&mut edit.field.buffer, format);
                return true;
            }
        }
        if self.overlays.export_form.is_some() {
            return true;
        }
        use windows::Win32::UI::Input::KeyboardAndMouse::{VK_OEM_5, VK_TAB};
        if !ctrl {
            return false;
        }
        if self.code_title_editing.is_some()
            && !matches!(key, 0x41 | 0x43 | 0x56 | 0x58 | 0x5a | 0x59)
        {
            self.commit_code_title();
        }
        if self.title_editing.is_some()
            && !matches!(key, 0x41 | 0x43 | 0x56 | 0x58 | 0x5a | 0x59)
            && !self.commit_title()
        {
            return true;
        }
        if self.math_editing.is_some()
            && !matches!(key, 0x41 | 0x43 | 0x56 | 0x58 | 0x5a | 0x59)
            && !self.commit_math()
        {
            return true;
        }
        if self.table_editing.is_some()
            && !matches!(key, 0x41 | 0x43 | 0x56 | 0x58 | 0x5a | 0x59)
            && !self.commit_table_cell()
        {
            return true;
        }
        if key == 0x0d && self.insert_row_at_active_block(shift) {
            return true;
        }
        let k = key as u8 as char;
        match (k, shift) {
            ('N', true) => {
                self.open_new_window(None, self.state.view == WorkspaceView::MochiAi);
                true
            }
            ('C', true) if self.editing_file() => self.apply_last_color(false),
            (' ', false) if self.has_mochi_ai() => {
                self.start_inline_prediction(true);
                true
            }
            ('L', false) if self.editor_ai.ghost.is_some() => self.accept_prediction(1),
            ('K', false) if self.editor_ai.ghost.is_some() => self.accept_prediction(2),
            ('F', true) => {
                if self.overlays.search.is_some() {
                    self.close_search();
                } else {
                    self.open_search();
                }
                true
            }
            ('L', true) => {
                if let Some(descriptor) = app_settings::descriptor("appearance.themeMode") {
                    let next = if self.state.dark { "light" } else { "dark" };
                    self.app_settings
                        .write(descriptor, &SettingValue::Text(next.into()));
                    let _ = self.app_settings.flush();
                    self.apply_setting_side_effects("appearance.themeMode");
                    self.invalidate_main();
                }
                true
            }
            ('J', false)
                if self.has_mochi_ai()
                    && self.state.view == WorkspaceView::Schedule
                    && self.content() == MainContent::Standalone(WorkspaceView::Schedule)
                    && self.focus != Focus::AiInput =>
            {
                self.agenda_ai_plan();
                true
            }
            ('J', false) if self.has_mochi_ai() => {
                self.toggle_ai_panel();
                true
            }
            ('P', true) => {
                self.toggle_command(command::Mode::Commands);
                true
            }
            ('P', false) => {
                self.toggle_command(command::Mode::Files);
                true
            }
            ('S', false) => {
                let _ = self.commit_property_chip();
                self.save_active();
                true
            }
            ('W', false) => {
                if let Some(i) = self.shell.active_tab() {
                    if !self.shell.tabs()[i].pinned {
                        let _ = self.commit_property_chip();
                        self.deactivate_active_linked_base();
                        let path = self.active_file_path();
                        if self.close_tab_with_conflict_ui(i) {
                            if self.state.view == WorkspaceView::QuickNote
                                && self.active_file_path() != path
                            {
                                self.state.view = WorkspaceView::Editor;
                            }
                            self.remember_split_active();
                            self.invalidate_main();
                            self.sync_state();
                        }
                    }
                }
                true
            }
            ('N', false) => {
                if let Some(root) = self.shell.tree_root() {
                    self.open_create_dialog(root, false);
                }
                true
            }
            ('O', false) => {
                self.open_workspace_dialog(hwnd);
                true
            }
            ('E', true) => {
                self.toggle_source_mode();
                true
            }
            ('E', false) if self.editing_file() => {
                self.apply_format(Format::Code);
                true
            }
            ('X', true) if self.editing_file() => {
                self.apply_format(Format::Strike);
                true
            }
            ('B', true) if self.editing_file() => {
                self.apply_format(Format::CodeBlock);
                true
            }
            ('8', true) if self.editing_file() => {
                self.apply_format(Format::BulletList);
                true
            }
            ('9', true) if self.editing_file() => {
                self.apply_format(Format::OrderedList);
                true
            }
            ('7', true) if self.editing_file() => {
                self.apply_format(Format::TaskList);
                true
            }
            _ if key == 0xbe && shift && self.editing_file() => {
                self.apply_format(Format::Quote);
                true
            }
            // 编辑器快捷键：只在主编辑区有焦点且正在编辑文件时生效
            ('B', false) if self.editing_file() => {
                self.apply_format(Format::Bold);
                true
            }
            ('I', false) if self.editing_file() => {
                self.apply_format(Format::Italic);
                true
            }
            ('U', false) if self.editing_file() => {
                self.apply_format(Format::Underline);
                true
            }
            ('Z', false) if self.schedule_page_focused() => self.schedule_undo(),
            ('Z', true) | ('Y', false) if self.schedule_page_focused() => self.schedule_redo(),
            ('Z', false) if self.focus == Focus::Main && self.file_open() => {
                self.undo_redo(false);
                true
            }
            ('Z', true) | ('Y', false) if self.focus == Focus::Main && self.file_open() => {
                self.undo_redo(true);
                true
            }
            // 文档内查找 / 替换。表格文件没有正文 buffer，同样用查找条。
            ('F', false) if self.file_open() || self.base_viewer_open() => {
                if self.overlays.dialog.is_none()
                    && self.overlays.menu.is_none()
                    && self.overlays.search.is_none()
                    && self.overlays.command.is_none()
                {
                    self.open_find(false);
                }
                true
            }
            ('H', false) if self.file_open() => {
                self.open_find(true);
                true
            }
            // 剪贴板：编辑器与所有单行输入框共用
            ('C', false) => self.clipboard_copy(false),
            ('X', false) => self.clipboard_copy(true),
            ('V', false) => self.clipboard_paste(),
            ('V', true) => self.clipboard_paste_mode(true),
            _ if key == VK_TAB.0 => {
                let n = self.shell.tabs().len();
                if let (Some(i), true) = (self.shell.active_tab(), n > 0) {
                    let _ = self.commit_property_chip();
                    self.deactivate_active_linked_base();
                    let next = if shift { (i + n - 1) % n } else { (i + 1) % n };
                    self.shell.select_tab(next);
                    self.remember_split_active();
                    self.invalidate_main();
                    self.sync_state();
                }
                true
            }
            _ if key == VK_OEM_5.0 => {
                // Ctrl+\：显示/隐藏侧边栏
                self.state.sidebar_visible = !self.state.sidebar_visible;
                self.invalidate_main();
                true
            }
            _ => false,
        }
    }

    /// 切换 AI 面板：助手开着就关面板，否则打开助手。
    pub(super) fn toggle_ai_panel(&mut self) {
        if !self.has_mochi_ai() {
            self.notify_pack_required(mochi_core::official_packs::OfficialPackId::MochiAi);
            return;
        }
        self.ai_focus_surface(ai_surfaces::Surface::Companion);
        if self.ai.float.take().is_some() {
            self.invalidate_main();
            return;
        }
        if self.state.ai_panel_open && self.state.right_panel == RightPanel::Assistant {
            self.state.ai_panel_open = false;
        } else {
            self.state.ai_panel_open = true;
            self.set_right_panel(RightPanel::Assistant);
        }
        self.invalidate_main();
    }
}
