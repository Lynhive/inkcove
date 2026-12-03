//! 独立 AI 页面与侧栏助手拥有各自的会话控制器，指针临时路由不改变键盘目标。
use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Surface {
    Page,
    #[default]
    Companion,
}

#[cfg(test)]
mod tests {
    use super::*;
    use mochi_core::ai::session::{AiConversation, AiStoredMessage};

    fn prepare_both(app: &mut App) {
        // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let root = app.settings.file_path().parent().unwrap().to_path_buf();
        app.shell.open_workspace(&root, || {}).unwrap();
        app.state.view = WorkspaceView::MochiAi;
        app.state.ai_panel_open = true;
        app.state.right_panel = RightPanel::Assistant;
        for (surface, id, draft) in [
            (Surface::Page, "page-session", "页面草稿"),
            (Surface::Companion, "side-session", "侧栏草稿"),
        ] {
            app.ai_focus_surface(surface);
            app.ai.panel.active = Some(AiConversation {
                id: id.into(),
                title: id.into(),
                messages: vec![AiStoredMessage::new(
                    "assistant",
                    &"独立的长回复\n\n".repeat(80),
                )],
                ..Default::default()
            });
            app.ai.panel.input.set_text(draft);
            app.ai.panel.scroll = 0.0;
            app.ai.panel.stick_to_bottom = false;
        }
        app.renderer.prepare_snapshot(1600, 900, 96.0).unwrap();
        app.paint(HWND::default()).unwrap();
    }

    #[test]
    fn composer_pointer_selection_stays_on_its_surface_and_samples_mouse_up() {
        for mode in ["page", "sidebar", "float"] {
            let fixture = crate::test_support::SettingsFixture::new();
            let mut app = App::with_settings(fixture.service()).unwrap();
            prepare_both(&mut app);
            let surface = if mode == "page" {
                Surface::Page
            } else {
                Surface::Companion
            };
            app.ai_focus_surface(surface);
            if mode == "float" {
                app.toggle_ai_float();
            }
            let draft = "alpha beta\ngamma delta";
            app.ai.panel.input.set_text(draft);
            app.ai.panel.input.buffer.set_cursor(0, false);
            app.paint(HWND::default()).unwrap();
            let input = app.ai.layout.rect_of(assistant::Hit::Input).unwrap();
            let start = app.ai.panel.input.multiline_caret(input);
            app.on_click(start.left, (start.top + start.bottom) * 0.5);
            assert_eq!(
                app.drag.map(|d| d.target),
                Some(DragTarget::AiInputSelect),
                "{mode}"
            );
            // 越出输入框并进入另一表面也必须保留最初的控制器与选区锚点。
            app.on_mouse_move(1590.0, 899.0);
            assert_eq!(app.ai_current_surface(), surface);
            assert_eq!(app.ai.panel.input.buffer.selection(), (0, draft.len()));
            app.end_drag_at(start.left, (start.top + start.bottom) * 0.5);
            assert!(
                !app.ai.panel.input.buffer.has_selection(),
                "mouse-up must sample final position"
            );
            assert!(app.drag.is_none());

            app.on_click(start.left, (start.top + start.bottom) * 0.5);
            app.end_drag_at(input.right + 20.0, input.bottom + 20.0);
            assert_eq!(app.ai.panel.input.buffer.selection(), (0, draft.len()));
            app.ai.panel.input.buffer.set_cursor(2, false);
            let word = app.ai.panel.input.multiline_caret(input);
            app.on_double_click(word.left, (word.top + word.bottom) * 0.5);
            assert_eq!(app.ai.panel.input.buffer.selection(), (0, 5), "{mode}");
            assert!(app.drag.is_none());
        }
    }

    #[test]
    fn both_surfaces_keep_sessions_drafts_scroll_and_keyboard_focus_independent() {
        let fixture = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(fixture.service()).unwrap();
        prepare_both(&mut app);
        let chrome = app.build_chrome();
        assert!(chrome.tree.rect(chrome.right_sidebar).width() > 0.0);
        let page = app.ai_surfaces.page.as_ref().unwrap().1.clone();
        let side = app.ai_surfaces.companion.as_ref().unwrap().1.clone();
        assert!(page.messages_rect.right <= side.messages_rect.left);
        let input = page.rect_of(assistant::Hit::Input).unwrap();
        let side_input = side.rect_of(assistant::Hit::Input).unwrap();
        for input in [input, side_input] {
            assert_eq!(
                app.cursor_for(input.left + 16.0, input.top + 12.0),
                Some(windows::Win32::UI::WindowsAndMessaging::IDC_IBEAM)
            );
        }
        assert_eq!(app.ai_current_surface(), Surface::Companion);
        app.on_click(input.left + 16.0, input.top + 12.0);
        app.end_drag();
        assert_eq!(app.ai_current_surface(), Surface::Page);
        assert_eq!(app.focus, Focus::AiInput);
        assert_eq!(app.ai.panel.active.as_ref().unwrap().id, "page-session");
        assert_eq!(app.ai.panel.input.text(), "页面草稿");
        assert!(app.on_char('甲'));
        let page_draft = app.ai.panel.input.text().to_owned();
        let point = (
            side.messages_rect.left + 20.0,
            side.messages_rect.top + 20.0,
        );
        app.on_mouse_move(point.0, point.1);
        app.on_wheel(point.0, point.1, -120);
        assert_eq!(app.ai_current_surface(), Surface::Page);
        assert_eq!(app.ai_surfaces.focused, Surface::Page);
        assert_eq!(app.ai.panel.input.text(), page_draft);
        assert_eq!(app.ai.panel.scroll, 0.0);
        app.ai_activate_surface(Surface::Companion);
        assert_eq!(app.ai.panel.active.as_ref().unwrap().id, "side-session");
        assert_eq!(app.ai.panel.input.text(), "侧栏草稿");
        assert_eq!(app.ai.panel.scroll, theme::SCROLL_STEP);
        app.ai_activate_surface(Surface::Page);
        app.paint(HWND::default()).unwrap();
        assert_eq!(app.ai.panel.scroll, 0.0);
        assert_eq!(app.ai.panel.input.text(), page_draft);
        let side_input = app
            .ai_surfaces
            .companion
            .as_ref()
            .unwrap()
            .1
            .rect_of(assistant::Hit::Input)
            .unwrap();
        app.on_click(side_input.left + 16.0, side_input.top + 12.0);
        assert_eq!(app.ai_current_surface(), Surface::Companion);
        assert_eq!(app.ai.panel.input.text(), "侧栏草稿");
    }

    #[test]
    fn right_click_composer_paste_menu_keeps_the_clicked_ai_surface() {
        let fixture = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(fixture.service()).unwrap();
        prepare_both(&mut app);

        for (surface, session_id) in [
            (Surface::Page, "page-session"),
            (Surface::Companion, "side-session"),
        ] {
            app.overlays.menu = None;
            app.ai_focus_surface(surface);
            app.focus = Focus::Main;
            let input = app.ai.layout.rect_of(assistant::Hit::Input).unwrap();
            app.on_right_click(
                (input.left + input.right) * 0.5,
                (input.top + input.bottom) * 0.5,
            );

            assert_eq!(app.ai_current_surface(), surface);
            assert_eq!(app.ai_surfaces.focused, surface);
            assert_eq!(app.ai.panel.active.as_ref().unwrap().id, session_id);
            assert_eq!(app.focus, Focus::AiInput);
            let actions = app
                .overlays
                .menu
                .as_ref()
                .unwrap()
                .items
                .iter()
                .map(|item| item.action.clone())
                .collect::<Vec<_>>();
            for action in [
                MenuAction::EditorCopy,
                MenuAction::EditorCut,
                MenuAction::EditorPaste,
                MenuAction::EditorPastePlain,
            ] {
                assert!(actions.contains(&action), "{surface:?}: missing {action:?}");
            }
        }
    }

    #[test]
    fn closing_companion_preserves_ai_page_and_its_session() {
        let fixture = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(fixture.service()).unwrap();
        prepare_both(&mut app);
        let close = app
            .ai_surfaces
            .companion
            .as_ref()
            .unwrap()
            .1
            .rect_of(assistant::Hit::Close)
            .unwrap();
        app.on_click(close.left + 2.0, close.top + 2.0);
        assert_eq!(app.state.view, WorkspaceView::MochiAi);
        assert!(!app.state.ai_panel_open);
        assert_eq!(app.ai_current_surface(), Surface::Page);
        assert_eq!(app.ai.panel.active.as_ref().unwrap().id, "page-session");
        app.toggle_ai_panel();
        assert!(app.state.ai_panel_open);
        assert_eq!(app.ai_current_surface(), Surface::Companion);
        assert_eq!(app.ai.panel.active.as_ref().unwrap().id, "side-session");
    }

    #[test]
    fn background_iteration_restores_controller_and_focus() {
        let fixture = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(fixture.service()).unwrap();
        app.ai_focus_surface(Surface::Page);
        app.focus = Focus::AiInput;
        app.ai.panel.input.set_text("保留键盘目标");
        app.ai_for_each_surface(|app| {
            app.focus = Focus::Main;
            app.ai_surfaces.focused = Surface::Companion;
            app.ai.panel.scroll += 12.0;
        });
        assert_eq!(app.ai_current_surface(), Surface::Page);
        assert_eq!(app.ai_surfaces.focused, Surface::Page);
        assert_eq!(app.focus, Focus::AiInput);
        assert_eq!(app.ai.panel.input.text(), "保留键盘目标");
        assert_eq!(app.ai.panel.scroll, 12.0);
    }

    #[test]
    fn send_to_assistant_actions_keep_context_and_typing_on_companion() {
        let fixture = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(fixture.service()).unwrap();
        prepare_both(&mut app);
        let root = app.shell.workspace().unwrap().root.clone();
        let path = root.join("selected.md");
        std::fs::write(&path, "选中的文档内容").unwrap();
        assert!(app.shell.open_file(&path));
        app.shell.active_buffer_mut().unwrap().select_all();
        app.ai_focus_surface(Surface::Page);
        app.ai.panel.pending_files.push(path.clone());
        let page_draft = app.ai.panel.input.text().to_owned();
        for action in [
            MenuAction::SelectionToAssistant,
            MenuAction::FileToAssistant(path.clone()),
            MenuAction::BaseCellToAssistant(
                path.clone(),
                crate::ui::base_view::AiCellContext {
                    title: "表格记录".into(),
                    content: "字段：单元格内容".into(),
                },
            ),
        ] {
            let is_file = matches!(&action, MenuAction::FileToAssistant(_));
            app.ai_focus_surface(Surface::Companion);
            app.ai.panel.input.set_text("侧栏原有草稿");
            app.ai.panel.pending_files.clear();
            app.ai.panel.pending_selections.clear();
            app.ai_focus_surface(Surface::Page);
            app.run_menu_action(action);
            assert_eq!(app.ai_current_surface(), Surface::Companion);
            assert_eq!(app.ai_surfaces.focused, Surface::Companion);
            assert_eq!(app.focus, Focus::AiInput);
            assert_eq!(app.ai.panel.input.text(), "侧栏原有草稿");
            if is_file {
                assert_eq!(app.ai.panel.pending_files, vec![path.clone()]);
                assert!(app.ai.panel.pending_selections.is_empty());
            } else {
                assert_eq!(app.ai.panel.pending_selections.len(), 1);
                assert!(app.ai.panel.pending_files.is_empty());
            }
            assert!(app.on_char('甲'));
            assert_eq!(app.ai.panel.input.text(), "侧栏原有草稿甲");
            assert!(app.ai.run.is_none());
            let page = app.ai_page_controller();
            assert_eq!(page.panel.input.text(), page_draft);
            assert!(page.panel.pending_selections.is_empty());
            assert_eq!(page.panel.pending_files, vec![path.clone()]);
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    pub(super) active: Surface,
    pub(super) focused: Surface,
    pub(super) inactive: Option<Box<AiState>>,
    page: Option<(Rect, assistant::Layout)>,
    companion: Option<(Rect, assistant::Layout)>,
    page_visible: bool,
    companion_visible: bool,
    // 显式控制台输入可改变键盘目标；普通后台任务仍保留用户焦点。
    console_focus: Option<(Surface, Focus)>,
}

impl App {
    pub(super) fn ai_current_surface(&self) -> Surface {
        self.ai_surfaces.active
    }

    pub(super) fn ai_activate_surface(&mut self, surface: Surface) {
        if self.ai_surfaces.active != surface {
            // 延迟创建的控制器也必须继承共享索引，不能让首次打开的侧栏为空。
            let sessions = &self.ai.panel.sessions;
            let projects = &self.ai.workspace.projects;
            let inactive = self.ai_surfaces.inactive.get_or_insert_with(|| {
                let mut state = AiState::default();
                state.panel.sessions = sessions.clone();
                state.workspace.projects = projects.clone();
                Box::new(state)
            });
            std::mem::swap(&mut self.ai, inactive.as_mut());
            self.ai_surfaces.active = surface;
        }
        // 多窗格的装载会移走 AI 页面布局；控制器仍使用它实际绘制的几何。
        let layout = match surface {
            Surface::Page => self.ai_surfaces.page.as_ref(),
            Surface::Companion => self.ai_surfaces.companion.as_ref(),
        };
        if let Some((_, layout)) = layout {
            self.ai.layout = layout.clone();
        }
        self.ai.panel.standalone = surface == Surface::Page;
    }

    /// 工作区初始化、后台结果和取消操作可以覆盖两个控制器，最后恢复原表面。
    pub(super) fn ai_for_each_surface(&mut self, mut action: impl FnMut(&mut Self)) {
        let previous = self.ai_current_surface();
        let focus = self.focus;
        let focused_surface = self.ai_surfaces.focused;
        if self.ai_surfaces.inactive.is_none() {
            action(self);
        } else {
            for surface in [Surface::Page, Surface::Companion] {
                self.ai_activate_surface(surface);
                action(self);
            }
        }
        self.ai_activate_surface(previous);
        self.focus = focus;
        self.ai_surfaces.focused = focused_surface;
        if let Some((surface, focus)) = self.ai_surfaces.console_focus.take() {
            self.ai_focus_surface(surface);
            self.focus = focus;
        }
    }

    pub(super) fn ai_remember_console_focus(&mut self) {
        self.ai_surfaces.console_focus = Some((self.ai_surfaces.focused, self.focus));
    }

    pub(super) fn ai_focus_surface(&mut self, surface: Surface) {
        if self.ai_current_surface() != surface {
            self.ai.panel.input.buffer.cancel_composition();
            self.ai.panel.search_query.buffer.cancel_composition();
        }
        self.ai_activate_surface(surface);
        self.ai_surfaces.focused = surface;
    }

    pub(super) fn ai_companion_float(&self) -> Option<AiFloat> {
        if self.ai_current_surface() == Surface::Companion {
            self.ai.float
        } else {
            self.ai_surfaces.inactive.as_ref().and_then(|ai| ai.float)
        }
    }

    pub(super) fn ai_page_controller(&self) -> &AiState {
        if self.ai_current_surface() == Surface::Page {
            &self.ai
        } else {
            self.ai_surfaces.inactive.as_deref().unwrap_or(&self.ai)
        }
    }

    pub(super) fn ai_page_controller_mut(&mut self) -> &mut AiState {
        if self.ai_current_surface() == Surface::Page || self.ai_surfaces.inactive.is_none() {
            &mut self.ai
        } else {
            self.ai_surfaces.inactive.as_deref_mut().unwrap()
        }
    }

    pub(super) fn ai_surface_at(&self, x: f32, y: f32) -> Option<Surface> {
        let companion = self.ai_companion_float().is_some()
            || self.state.ai_panel_open && self.state.right_panel == RightPanel::Assistant;
        if companion
            && self.ai_surfaces.companion_visible
            && self
                .ai_surfaces
                .companion
                .as_ref()
                .is_some_and(|(area, layout)| {
                    area.contains(x, y) || layout.popover.is_some_and(|r| r.contains(x, y))
                })
        {
            return Some(Surface::Companion);
        }
        if self.ai_surfaces.page_visible
            && self
                .ai_surfaces
                .page
                .as_ref()
                .is_some_and(|(area, layout)| {
                    area.contains(x, y) || layout.popover.is_some_and(|r| r.contains(x, y))
                })
        {
            return Some(Surface::Page);
        }
        if self.state.view == WorkspaceView::MochiAi && self.ai_surfaces.page_visible {
            let workspace = &self.ai_page_controller().workspace_side;
            if workspace.list.contains(x, y)
                || workspace.entries.iter().any(|(r, _)| r.contains(x, y))
            {
                return Some(Surface::Page);
            }
        }
        None
    }

    pub(super) fn ai_activate_session_surface(&mut self, sid: &str) {
        if self.ai.panel.active.as_ref().is_some_and(|c| c.id == sid) {
            return;
        }
        if self
            .ai_surfaces
            .inactive
            .as_ref()
            .and_then(|ai| ai.panel.active.as_ref())
            .is_some_and(|c| c.id == sid)
        {
            let other = match self.ai_current_surface() {
                Surface::Page => Surface::Companion,
                Surface::Companion => Surface::Page,
            };
            self.ai_focus_surface(other);
            return;
        }
        self.ai_activate_surface(self.ai_surfaces.focused);
    }

    pub(super) fn ai_route_pointer(&mut self, x: f32, y: f32) -> Surface {
        let previous = self.ai_current_surface();
        // 捕获后的拖选、输入选区、打开的弹出菜单和横向滚动继续属于开始操作的控制器。
        if self.drag.is_none()
            && !self.menu_input_active()
            && !self.ai.panel.horizontal.dragging()
            && !self.ai.panel.thinking_scroll.dragging()
            && !self.assistant_gear_scrollbar_dragging()
            && self
                .ai_companion_float()
                .is_none_or(|float| float.drag.is_none())
        {
            if let Some(surface) = self.ai_surface_at(x, y) {
                if surface != previous {
                    self.ai.panel.hover_message = None;
                    self.ai.panel.hover_hit = None;
                    self.ai.panel.hover_content = None;
                    self.ai.panel.hover_content_hit = false;
                }
                self.ai_activate_surface(surface);
            }
        }
        previous
    }

    pub(super) fn ai_begin_surface_frame(&mut self) -> Surface {
        // 未建立第二个控制器时，第一处打开的 UI 继承已有会话。
        if self.ai_surfaces.inactive.is_none() && self.state.view == WorkspaceView::MochiAi {
            self.ai_surfaces.active = Surface::Page;
            self.ai_surfaces.focused = Surface::Page;
        }
        let previous = self.ai_current_surface();
        self.ai_surfaces.page_visible = false;
        self.ai_surfaces.companion_visible = false;
        if self.state.view == WorkspaceView::MochiAi || self.ai_surfaces.inactive.is_some() {
            self.ai_activate_surface(Surface::Page);
        }
        previous
    }

    pub(super) fn paint_ai_surface(&mut self, surface: Surface, body: Rect, p: &Palette) {
        let previous = self.ai_current_surface();
        self.ai_activate_surface(surface);
        self.ai.panel.automatic_edits =
            crate::ui::settings_values::text("ai.editApplyMode", "approve") == "auto";
        self.ai.panel.question_answer_mode =
            crate::ui::settings_values::text("ai.mode", "agent") == "qa";
        self.sync_voice_enabled();
        self.ai.panel.provider_missing = ai_runtime::load_provider(&self.settings).is_none();
        let focused = self.ai_surfaces.focused == surface;
        self.ai.panel.search_focused = focused && self.focus == Focus::AiMessageQuery;
        self.ai.panel.memory_edit_focused =
            focused && self.focus == Focus::AiMemoryEdit && self.ai.panel.memory_editing.is_some();
        let prev_mem_scroll = self.ai.panel.memory_scroll;
        let prev_pop_scroll = self.ai.panel.composer_popup.scroll;
        let mut layout = assistant::layout(&self.ai.panel, body);
        let layout_used_scroll = if self.ai.panel.scroll > 1e20 {
            layout.max_scroll()
        } else {
            self.ai.panel.scroll
        };
        self.ai.panel.horizontal.sync(&layout);
        self.ai.panel.thinking_scroll.sync(&layout);
        self.ai.panel.scroll = self.ai.panel.scroll.min(layout.max_scroll());
        self.ai.panel.apply_locator(&layout);
        self.ai.panel.scroll = self.ai.panel.scroll.min(layout.max_scroll());
        self.ai.panel.memory_scroll = self
            .ai
            .panel
            .memory_scroll
            .clamp(0.0, layout.memory_drawer_max_scroll);
        self.ai.panel.composer_popup.scroll = self
            .ai
            .panel
            .composer_popup
            .scroll
            .clamp(0.0, layout.composer_popup_max_scroll);
        // `assistant::layout` 内部已将吸底哨兵 `f32::MAX` 直接投影到 `max_scroll()`，
        // 仅当实际滚动值仍与布局时不一致（如 locator 跳转或抽屉/弹层 clamp）才需二次重排。
        if layout_used_scroll != self.ai.panel.scroll
            || prev_mem_scroll != self.ai.panel.memory_scroll
            || prev_pop_scroll != self.ai.panel.composer_popup.scroll
        {
            layout = assistant::layout(&self.ai.panel, body);
        }
        self.ai.panel.gear_menu_state = layout.gear_actions.clone();
        if let Some(r) = layout.rect_of(assistant::Hit::SearchInput) {
            self.ai
                .panel
                .search_query
                .sync_singleline_scroll(r.width() - 138.0);
        }
        if self.ai.panel.memory_edit_focused {
            if let (Some(r), Some((_, field))) = (
                layout.rect_of(assistant::Hit::MemoryEditInput),
                self.ai.panel.memory_editing.as_mut(),
            ) {
                field.sync_multiline_scroll(r);
            }
        }
        let input_focused = focused && self.focus == Focus::AiInput;
        if input_focused {
            if let Some(r) = layout.rect_of(assistant::Hit::Input) {
                self.ai.panel.input.sync_multiline_scroll(r);
            }
        }
        assistant::paint(
            &mut self.list,
            body,
            &self.ai.panel,
            &layout,
            input_focused,
            p,
        );
        match surface {
            Surface::Page => {
                self.ai_surfaces.page = Some((body, layout.clone()));
                self.ai_surfaces.page_visible = true;
            }
            Surface::Companion => {
                self.ai_surfaces.companion = Some((body, layout.clone()));
                self.ai_surfaces.companion_visible = true;
            }
        }
        self.ai.layout = layout;
        self.ai_activate_surface(previous);
    }
}
