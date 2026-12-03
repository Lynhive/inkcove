//! 处理 AI 对话区域的滚动、横向拖动和滚轮输入。
use super::*;
impl App {
    /// Handle nested AI scroll areas before the surrounding page can consume the wheel.
    pub(super) fn ai_vertical_wheel(&mut self, x: f32, y: f32, delta: i16) -> bool {
        if !self.ai_scroll_enabled() {
            return false;
        }
        let step = f32::from(delta) / 120.0 * theme::SCROLL_STEP;
        let max = self.ai.layout.max_scroll();
        let current_scroll = self.ai.panel.scroll.clamp(0.0, max);
        let input_rect = self
            .ai
            .layout
            .rect_of(assistant::Hit::Input)
            .filter(|r| r.contains(x, y));
        let in_nav = self
            .ai
            .layout
            .navigation_rect
            .is_some_and(|r| r.contains(x, y));
        let in_messages = self.ai.layout.messages_rect.contains(x, y);
        // 只要检测到在当前 AI 视图内的向上滚轮意图，无论落点在展开的思考框、内嵌组件、输入区还是留白处，
        // 立刻解除外层底部吸附并消解未夹紧的 f32::MAX 哨兵，防止流式输出把聊天窗猛拽回底部。
        if delta > 0
            && (in_messages || in_nav || input_rect.is_some() || self.ai_surface_at(x, y).is_some())
        {
            self.ai.panel.scroll = current_scroll;
            self.ai.panel.stick_to_bottom = false;
        }
        if let Some(rect) = input_rect {
            self.ai.panel.input.scroll_multiline(rect, step);
            return true;
        }
        if in_nav {
            self.ai.panel.navigation_scroll = (self.ai.panel.navigation_scroll - step)
                .clamp(0.0, self.ai.layout.navigation_max_scroll);
            return true;
        }
        if !in_messages {
            return false;
        }
        if self
            .ai
            .panel
            .thinking_scroll
            .wheel(&self.ai.layout, current_scroll, x, y, -step)
        {
            self.ai.panel.hover_message = None;
            self.ai.panel.hover_content = None;
            self.ai.panel.hover_content_hit = false;
            return true;
        }
        if shift_down() && self.on_horizontal_wheel(x, y, delta.saturating_neg()) {
            return true;
        }
        if self.ai.panel.embeds.wheel(x, y, f32::from(delta) / 120.0) {
            return true;
        }
        self.ai.panel.scroll = (current_scroll - step).clamp(0.0, max);
        self.ai.panel.stick_to_bottom = self.ai.panel.scroll >= max - 1.0;
        self.ai.panel.hover_message = None;
        self.ai.panel.hover_content = None;
        self.ai.panel.hover_content_hit = false;
        true
    }
    pub(super) fn ai_scroll_enabled(&self) -> bool {
        self.menu_overlay_unobstructed()
            && !self.base_detail_open()
            && self.overlays.dialog.is_none()
            && self.overlays.global_import.is_none()
            && self.overlays.object_picker.is_none()
            && self.overlays.settings_overlay.is_none()
            && self.overlays.export_form.is_none()
            && self.overlays.menu.is_none()
            && self.commands.review.is_none()
            && self.overlays.search.is_none()
            && self.overlays.command.is_none()
            && self.table_editing.is_none()
            && (self.state.view == WorkspaceView::MochiAi
                || self.ai.float.is_some()
                || (self.state.ai_panel_open && self.state.right_panel == RightPanel::Assistant))
    }
    pub fn on_horizontal_wheel(&mut self, x: f32, y: f32, delta: i16) -> bool {
        if self.toast_overlay_blocks_pointer(x, y) {
            return true;
        }
        let previous = self.ai_route_pointer(x, y);
        let used = self.on_horizontal_wheel_current_surface(x, y, delta);
        self.ai_activate_surface(previous);
        used
    }

    fn on_horizontal_wheel_current_surface(&mut self, x: f32, y: f32, delta: i16) -> bool {
        if self.overlays.global_import.is_some() {
            return true;
        }
        if self.desktop_manager_captures_pointer(x, y) {
            return true;
        }
        if self.notification_open() {
            return true;
        }
        if self.overlays.object_picker.is_some() || self.overlays.settings_overlay.is_some() {
            return true;
        }
        if !self.menu_overlay_unobstructed() {
            return false;
        }
        if self.workspace_horizontal_wheel(x, y, delta) {
            return true;
        }
        if self.state.view == WorkspaceView::Editor
            && self.overlays.dialog.is_none()
            && self.overlays.menu.is_none()
            && self.editor_area.contains(x, y)
        {
            let area = self.editor_area;
            if self.content() == MainContent::Document
                && self.table_editing.is_none()
                && self.overlays.export_form.is_none()
                && self.commands.review.is_none()
                && self.overlays.search.is_none()
                && self.overlays.command.is_none()
                && self.doc.scroll_code(
                    area,
                    self.shell.active_scroll(),
                    x,
                    y,
                    -f32::from(delta) / 120.0 * theme::SCROLL_STEP,
                )
            {
                return true;
            }
            if self.viewer_layout.body.contains(x, y) {
                if let Some(state) = self.active_mindmap_state_mut() {
                    state.pan_by(-f32::from(delta) / 120.0 * 90.0, 0.0);
                    self.invalidate_main();
                    return true;
                }
            }
            if self.viewer_layout.body.contains(x, y)
                && matches!(self.viewer_tab(), Some((_, viewer::Content::Canvas(_))))
            {
                self.canvas_scroll(-f32::from(delta) / 120.0, true);
                return true;
            }
            if let Some(viewer::Content::Base(state)) = self.viewer_content_mut() {
                state.scroll(area, -f32::from(delta) / 120.0, true);
                return true;
            }
        }
        if !self.ai_scroll_enabled() {
            return false;
        }
        if self
            .ai
            .layout
            .files_viewport
            .is_some_and(|r| r.contains(x, y))
        {
            self.ai.panel.files_scroll = (self
                .ai
                .panel
                .files_scroll
                .clamp(0.0, self.ai.layout.files_max_scroll)
                + f32::from(delta) / 120.0 * theme::SCROLL_STEP)
                .clamp(0.0, self.ai.layout.files_max_scroll);
            return true;
        }
        let used = self.ai.panel.horizontal.wheel(
            &self.ai.layout,
            self.ai.panel.scroll,
            x,
            y,
            f32::from(delta) / 120.0 * theme::SCROLL_STEP,
        );
        if used {
            self.ai.panel.hover_content = None;
            self.ai.panel.hover_content_hit = false;
        }
        used
    }
    pub(super) fn ai_scroll_click(&mut self, x: f32, y: f32) -> bool {
        if !self.ai_scroll_enabled() {
            return false;
        }
        let current_scroll = self.ai.panel.scroll.clamp(0.0, self.ai.layout.max_scroll());
        if self
            .ai
            .panel
            .thinking_scroll
            .click(&self.ai.layout, current_scroll, x, y)
        {
            self.ai.panel.scroll = current_scroll;
            self.ai.panel.stick_to_bottom = false;
            return true;
        }
        let used = self
            .ai
            .panel
            .horizontal
            .click(&self.ai.layout, current_scroll, x, y);
        if used {
            self.ai.panel.hover_content = None;
            self.ai.panel.hover_content_hit = false;
        }
        used
    }
    pub(super) fn ai_scroll_pointer(&mut self, x: f32, y: f32) -> bool {
        if !self.ai_scroll_enabled() {
            let thinking_changed = self.ai.panel.thinking_scroll.clear_hover();
            return self.ai.panel.horizontal.hover.take().is_some() || thinking_changed;
        }
        let current_scroll = self.ai.panel.scroll.clamp(0.0, self.ai.layout.max_scroll());
        if self.ai.panel.thinking_scroll.dragging() {
            return self
                .ai
                .panel
                .thinking_scroll
                .drag_to(&self.ai.layout, current_scroll, y);
        }
        if self.ai.panel.horizontal.dragging() {
            return self
                .ai
                .panel
                .horizontal
                .drag_to(&self.ai.layout, current_scroll, x);
        }
        let thinking_changed =
            self.ai
                .panel
                .thinking_scroll
                .pointer(&self.ai.layout, current_scroll, x, y);
        self.ai
            .panel
            .horizontal
            .pointer(&self.ai.layout, current_scroll, x, y)
            || thinking_changed
    }
    pub fn cancel_horizontal_drag(&mut self) -> bool {
        let had = self.ai.panel.horizontal.dragging() || self.ai.panel.thinking_scroll.dragging();
        self.ai.panel.horizontal.end_drag();
        self.ai.panel.thinking_scroll.end_drag();
        had
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ai_vertical_wheel_routes_messages_and_composer_without_focus_and_survives_layout() {
        for surface in ["sidebar", "page", "float"] {
            let fixture = crate::test_support::SettingsFixture::new();
            let mut app = App::with_settings(fixture.service()).unwrap();
            app.state.ai_panel_open = surface == "sidebar";
            app.state.right_panel = RightPanel::Assistant;
            app.state.view = if surface == "page" {
                WorkspaceView::MochiAi
            } else {
                WorkspaceView::Home
            };
            if surface == "float" {
                app.ai.float = Some(AiFloat {
                    x: 20.0,
                    y: 20.0,
                    w: 420.0,
                    h: 640.0,
                    drag: None,
                });
            }
            app.focus = Focus::Main;
            app.ai.panel.active = Some(AiConversation {
                id: "scroll-regression".into(),
                messages: vec![AiStoredMessage::new(
                    "assistant",
                    &"A long reply.\n\n".repeat(80),
                )],
                ..Default::default()
            });
            app.ai.panel.input.set_text(&"Draft line\n".repeat(60));
            let area = Rect::from_size(20.0, 20.0, 420.0, 640.0);
            app.ai.layout = assistant::layout(&app.ai.panel, area);
            let messages = app.ai.layout.messages_rect;
            assert!(app.ai.layout.max_scroll() > 0.0);
            app.on_wheel(messages.left + 20.0, messages.top + 20.0, -120);
            assert_eq!(app.ai.panel.scroll, theme::SCROLL_STEP, "{surface}");
            assert!(!app.ai.panel.stick_to_bottom);
            let input = app.ai.layout.rect_of(assistant::Hit::Input).unwrap();
            app.ai.panel.input.sync_multiline_scroll(input);
            app.focus = Focus::AiInput;
            app.on_wheel(input.left + 12.0, input.top + 12.0, i16::MAX);
            assert_eq!(
                app.ai.panel.input.multiline_scroll_offset(),
                0.0,
                "{surface}"
            );
            app.ai.panel.input.sync_multiline_scroll(input);
            assert_eq!(
                app.ai.panel.input.multiline_scroll_offset(),
                0.0,
                "manual wheel must survive repaint"
            );
            assert_eq!(
                app.ai.panel.scroll,
                theme::SCROLL_STEP,
                "composer must not scroll history"
            );
            app.on_wheel(messages.left + 20.0, messages.top + 20.0, i16::MIN);
            assert_eq!(app.ai.panel.scroll, app.ai.layout.max_scroll());
            assert!(app.ai.panel.stick_to_bottom);
        }
    }

    #[test]
    fn conversation_history_wheel_keeps_chat_position_and_clamps_at_edges() {
        let profile_dir = tempfile::tempdir().unwrap();
        let profile = profile_dir.path().join("fixture.json");
        let _cleanup = profile_dir;
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(profile)))).unwrap();
        app.state.ai_panel_open = true;
        app.state.right_panel = RightPanel::Assistant;
        app.ai.panel.show_conversations = true;
        app.ai.panel.scroll = 40.0;
        app.ai.panel.sessions = (0..25)
            .map(|i| mochi_core::ai::session::AiSessionMeta {
                id: format!("session-{i}"),
                ..Default::default()
            })
            .collect();
        app.ai.layout =
            assistant::layout(&app.ai.panel, Rect::from_size(780.0, 72.0, 420.0, 728.0));
        let viewport = app.ai.layout.conversations_viewport.unwrap();
        let point = (viewport.left + 10.0, viewport.top + 10.0);
        app.on_wheel(point.0, point.1, -120);
        assert_eq!(app.ai.panel.conversations_scroll, theme::SCROLL_STEP);
        assert_eq!(app.ai.panel.scroll, 40.0);
        app.on_wheel(point.0, point.1, i16::MIN);
        assert_eq!(
            app.ai.panel.conversations_scroll,
            app.ai.layout.conversations_max_scroll
        );
        app.on_wheel(point.0, point.1, i16::MAX);
        assert_eq!(app.ai.panel.conversations_scroll, 0.0);
    }

    #[test]
    fn modal_blocks_ai_composer_and_history_wheel() {
        let fixture = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(fixture.service()).unwrap();
        app.state.view = WorkspaceView::MochiAi;
        app.ai.panel.active = Some(AiConversation {
            id: "modal-scroll".into(),
            messages: vec![AiStoredMessage::new(
                "assistant",
                &"long reply\n\n".repeat(80),
            )],
            ..Default::default()
        });
        app.ai.layout = assistant::layout(&app.ai.panel, Rect::from_size(0.0, 0.0, 420.0, 640.0));
        let rect = app.ai.layout.messages_rect;
        app.overlays.dialog = Some(Dialog {
            title: "Modal".into(),
            description: String::new(),
            field: None,
            fields: Vec::new(),
            active_field: 0,
            error: String::new(),
            note: None,
            buttons: vec![],
            dismiss: DialogAction::Dismiss,
            hover: None,
        });
        assert!(!app.ai_scroll_enabled());
        app.on_wheel(rect.left + 20.0, rect.top + 20.0, -120);
        assert_eq!(app.ai.panel.scroll, 0.0);
    }
    #[test]
    fn horizontal_wheel_routes_only_visible_ai_and_does_not_move_vertical_scroll() {
        let profile_dir = tempfile::tempdir().unwrap();
        let profile = profile_dir.path().join("fixture.json");
        let _cleanup = profile_dir;
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(profile)))).unwrap();
        app.state.view = WorkspaceView::MochiAi;
        app.ai.panel.active = Some(AiConversation {
            id: "test".into(),
            messages: vec![mochi_core::ai::session::AiStoredMessage::new(
                "assistant",
                include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/tests/fixtures/ai-scroll-verification.md"
                )),
            )],
            ..Default::default()
        });
        app.ai.layout = assistant::layout(&app.ai.panel, Rect::from_size(0.0, 0.0, 420.0, 900.0));
        let r = app.ai.layout.messages[0].body.scroll_regions[0].clone();
        let o = app.ai.layout.body_origin(0, 0.0).unwrap();
        let point = (o.0 + r.viewport.left + 2.0, o.1 + r.viewport.top + 2.0);
        assert!(app.on_horizontal_wheel(point.0, point.1, 120));
        assert_eq!(app.ai.panel.scroll, 0.0);
        let offsets = app.ai.panel.horizontal.offsets(
            &app.ai.layout.session_id,
            &app.ai.layout.messages[0].scroll_key,
        );
        assert_eq!(r.offset(Some(&offsets)), theme::SCROLL_STEP);
        app.state.view = WorkspaceView::Home;
        assert!(!app.on_horizontal_wheel(point.0, point.1, 120));
        app.state.view = WorkspaceView::MochiAi;
        app.overlays.dialog = Some(Dialog {
            title: "Blocked".into(),
            description: String::new(),
            field: None,
            fields: Vec::new(),
            active_field: 0,
            error: String::new(),
            note: None,
            buttons: Vec::new(),
            dismiss: DialogAction::Dismiss,
            hover: None,
        });
        assert!(!app.on_horizontal_wheel(point.0, point.1, 120));
        assert_eq!(
            app.ai.panel.horizontal.offsets(
                &app.ai.layout.session_id,
                &app.ai.layout.messages[0].scroll_key
            ),
            offsets
        );
    }

    #[test]
    fn upward_wheel_inside_streaming_thinking_box_disengages_outer_stick_to_bottom() {
        use std::sync::mpsc::channel;

        let fixture = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(fixture.service()).unwrap();
        app.state.view = WorkspaceView::MochiAi;
        app.ai.panel.active = Some(AiConversation {
            id: "streaming-thinking-wheel".into(),
            messages: vec![
                AiStoredMessage::new("user", "请梳理架构并给出详细改动点"),
                AiStoredMessage::new("assistant", &"上文历史段落。\n\n".repeat(25)),
            ],
            ..Default::default()
        });

        let mut streaming = assistant::Streaming {
            started_at_ms: 100,
            ..Default::default()
        };
        streaming.append_reasoning(&"正在逐段推导思考过程……\n".repeat(60));
        streaming.append_content("首段流式正文。\n\n");
        app.ai.panel.streaming = Some(streaming);
        app.ai.panel.streaming_reasoning_expanded = true;
        app.ai.panel.stick_to_bottom = true;

        let area = Rect::from_size(0.0, 0.0, 460.0, 640.0);
        let initial = assistant::layout(&app.ai.panel, area);
        let initial_max = initial.max_scroll();
        assert!(initial_max > 0.0);
        app.ai.panel.scroll = initial_max;
        app.ai.layout = assistant::layout(&app.ai.panel, area);
        app.ai.panel.thinking_scroll.sync(&app.ai.layout);

        let process = app
            .ai
            .layout
            .messages
            .last()
            .and_then(|m| m.process_layout.as_ref())
            .expect("streaming reasoning must have bounded process_layout");
        assert!(process.bounded);
        let visible = process
            .screen_rect(&app.ai.layout, initial_max)
            .intersect(&app.ai.layout.messages_rect);
        assert!(
            !visible.is_empty(),
            "thinking box must be visible in viewport"
        );
        let before_inner_offset = process.offset;

        // Simulate WM_APP_AI setting scroll = f32::MAX right before WM_MOUSEWHEEL arrives.
        app.ai.panel.scroll = f32::MAX;
        app.on_wheel(
            visible.left + 16.0,
            (visible.top + visible.bottom) * 0.5,
            120,
        );

        assert!(
            !app.ai.panel.stick_to_bottom,
            "upward wheel inside thinking box must immediately disengage outer stick_to_bottom"
        );
        assert_eq!(app.ai.panel.scroll, initial_max);
        let after_wheel_layout = assistant::layout(&app.ai.panel, area);
        let after_inner_offset = after_wheel_layout
            .messages
            .last()
            .unwrap()
            .process_layout
            .as_ref()
            .unwrap()
            .offset;
        assert!(after_inner_offset < before_inner_offset);

        // Stream 30 more tokens via take_ai_events: chat must not get yanked to the new bottom.
        let (tx, rx) = channel();
        app.ai.run = Some(ai_runtime::RunHandle {
            rx,
            cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        });
        for i in 0..30 {
            tx.send(ai_runtime::RunEvent::Content(format!(
                "后续不断吐出的第 {i} 行内容。\n\n"
            )))
            .unwrap();
        }
        app.take_ai_events();
        app.ai.layout = assistant::layout(&app.ai.panel, area);
        let grown_max = app.ai.layout.max_scroll();
        assert!(grown_max > initial_max + 200.0);
        assert_eq!(
            app.ai.panel.scroll, initial_max,
            "streaming tokens must not yank chat back to bottom after user scrolled up"
        );
        assert!(app
            .ai
            .layout
            .rect_of(assistant::Hit::ScrollToBottom)
            .is_some());
    }
}
