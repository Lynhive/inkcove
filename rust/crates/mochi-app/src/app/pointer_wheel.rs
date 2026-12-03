//! 分派鼠标滚轮输入并更新对应区域的滚动状态。
use super::*;

const WHEEL_DELTA_PER_NOTCH: f32 = 120.0;
const WHEEL_ROWS_PER_NOTCH: f32 = 3.0;
const WHEEL_SCROLL_STEP: f32 = theme::SCROLL_STEP;

fn wheel_notches(delta: i16) -> f32 {
    f32::from(delta) / WHEEL_DELTA_PER_NOTCH
}

fn wheel_pixels(delta: i16) -> f32 {
    wheel_notches(delta) * WHEEL_SCROLL_STEP
}

fn outline_scroll_after_wheel(
    scroll: usize,
    max_scroll: usize,
    delta: i16,
    remainder: &mut f32,
) -> usize {
    let max_scroll = max_scroll.min(isize::MAX as usize);
    let requested_scroll = scroll;
    let scroll = requested_scroll.min(max_scroll);
    if scroll != requested_scroll {
        // A stale row position can happen after the outline or viewport shrinks.
        *remainder = 0.0;
    }
    let rows = -wheel_notches(delta) * WHEEL_ROWS_PER_NOTCH;
    if rows == 0.0 {
        return scroll;
    }

    // A reversal should respond to the new gesture instead of first consuming
    // a fractional remainder from the previous direction.
    if *remainder != 0.0 && remainder.signum() != rows.signum() {
        *remainder = 0.0;
    }

    // Discard outward input at either edge, including sub-row touchpad deltas.
    if (scroll == 0 && rows < 0.0) || (scroll == max_scroll && rows > 0.0) {
        *remainder = 0.0;
        return scroll;
    }

    let total = *remainder + rows;
    let whole_rows = total.trunc() as isize;
    let desired = (scroll as isize).saturating_add(whole_rows);
    let max_scroll = max_scroll as isize;
    let next = desired.clamp(0, max_scroll) as usize;
    if desired < 0 || desired > max_scroll {
        *remainder = 0.0;
    } else {
        *remainder = total - whole_rows as f32;
        if (next == 0 && *remainder < 0.0) || (next == max_scroll as usize && *remainder > 0.0) {
            *remainder = 0.0;
        }
    }
    next
}

impl App {
    pub(super) fn scroll_settings_surface(&mut self, x: f32, y: f32, step: f32) {
        if self.overlays.settings_overlay.is_some() && !self.settings_overlay_rect().contains(x, y)
        {
            return;
        }
        if self.prefs.nav_layout.scroll_area.contains(x, y) {
            self.prefs.nav_scroll =
                (self.prefs.nav_scroll - step).clamp(0.0, self.prefs.nav_layout.max_scroll());
            return;
        }
        if self
            .settings_tab()
            .is_some_and(|(tab, section)| Self::is_provider_settings(&tab, &section))
        {
            self.prefs.providers.scroll = (self.prefs.providers.scroll - step)
                .clamp(0.0, self.prefs.provider_layout.max_scroll());
        } else if self
            .settings_tab()
            .is_some_and(|(tab, _)| Self::is_cloud_settings(&tab))
        {
            self.cloud_sync_scroll(step);
        } else {
            self.prefs.scroll =
                (self.prefs.scroll - step).clamp(0.0, self.prefs.content_layout.max_scroll());
            self.sync_settings_section();
        }
    }

    /// 滚轮事件分发。目标面板按鼠标指针所在区域判定，与当前键盘焦点无关，
    /// 避免指针悬停在侧栏时误滚动正文。
    pub fn on_wheel(&mut self, x: f32, y: f32, delta: i16) {
        if let Some(details) = self.status_bar.details.as_mut() {
            details.scroll(self.renderer.viewport(), wheel_pixels(delta));
            return;
        }
        if self.toast_overlay_blocks_pointer(x, y) {
            return;
        }
        let previous = self.ai_route_pointer(x, y);
        self.on_wheel_current_surface(x, y, delta);
        self.ai_activate_surface(previous);
    }

    fn on_wheel_current_surface(&mut self, x: f32, y: f32, delta: i16) {
        self.clear_link_preview();
        if self.overlay_wheel(x, y, delta, wheel_pixels(delta)) {
            return;
        }
        if self.focus == Focus::BaseCell && !self.has_modal_input_scope() {
            if let Some(rect) = self
                .base_inline_input_rect()
                .filter(|rect| rect.contains(x, y))
            {
                if let Some(field) = self.active_base_inline_field_mut() {
                    field.scroll_multiline(rect, wheel_pixels(delta));
                }
                return;
            }
        }
        if self.focus == Focus::MindMapNode && !self.has_modal_input_scope() {
            if let Some(rect) = self
                .mindmap_inline_input_rect()
                .filter(|rect| rect.contains(x, y))
            {
                if let Some(field) = self.active_mindmap_inline_field_mut() {
                    field.scroll_multiline(rect, wheel_pixels(delta));
                }
                return;
            }
        }
        if self.focus == Focus::Math && !self.has_modal_input_scope() {
            if let Some(rect) = self.math_edit_rect().filter(|rect| rect.contains(x, y)) {
                if let Some(edit) = self.math_editing.as_mut() {
                    edit.field.scroll_multiline(rect, wheel_pixels(delta));
                }
                return;
            }
        }
        if self.overlays.dialog.is_none()
            && self.overlays.settings_overlay.is_none()
            && !self.has_modal_input_scope()
            && self.plugin_view_wheel(x, y, wheel_pixels(delta))
        {
            return;
        }
        if self.desktop_manager_captures_pointer(x, y) {
            self.desktop_manager_wheel(x, y, delta);
            return;
        }
        if self.has_time_machine_diff() && self.time_machine_diff_wheel(x, y, wheel_pixels(delta)) {
            return;
        }
        if self.ai_scroll_enabled()
            && self.ai.panel.composer_popup.is_open()
            && self
                .ai
                .layout
                .composer_popup_rect
                .is_some_and(|r| r.contains(x, y))
        {
            let max = self.ai.layout.composer_popup_max_scroll;
            self.ai.panel.composer_popup.scroll =
                (self.ai.panel.composer_popup.scroll.clamp(0.0, max) - wheel_pixels(delta))
                    .clamp(0.0, max);
            self.ai.panel.hover_hit = None;
            return;
        }
        if self.ai_scroll_enabled()
            && self.ai.panel.show_memory_drawer
            && self
                .ai
                .layout
                .memory_drawer_rect
                .is_some_and(|r| r.contains(x, y))
        {
            if self.focus == Focus::AiMemoryEdit {
                if let (Some(r), Some((_, field))) = (
                    self.ai
                        .layout
                        .rect_of(assistant::Hit::MemoryEditInput)
                        .filter(|r| r.contains(x, y)),
                    self.ai.panel.memory_editing.as_mut(),
                ) {
                    field.scroll_multiline(r, wheel_pixels(delta));
                    return;
                }
            }
            let max = self.ai.layout.memory_drawer_max_scroll;
            self.ai.panel.memory_scroll =
                (self.ai.panel.memory_scroll.clamp(0.0, max) - wheel_pixels(delta)).clamp(0.0, max);
            self.ai.panel.hover_hit = None;
            return;
        }
        if self.ai_scroll_enabled()
            && self.ai.panel.show_conversations
            && self.ai.layout.popover.is_some_and(|r| r.contains(x, y))
        {
            let max = self.ai.layout.conversations_max_scroll;
            self.ai.panel.conversations_scroll =
                (self.ai.panel.conversations_scroll.clamp(0.0, max) - wheel_pixels(delta))
                    .clamp(0.0, max);
            self.ai.panel.hover_hit = None;
            return;
        }
        if self.ai_vertical_wheel(x, y, delta) {
            return;
        }
        self.commit_code_title();
        if self.table_editing.is_some() && !self.commit_table_cell() {
            return;
        }
        if self.ai_scroll_enabled()
            && self
                .ai
                .float
                .is_some_and(|float| float.rect().contains(x, y))
        {
            if self.ai.layout.messages_rect.contains(x, y) {
                let max = self.ai.layout.max_scroll();
                let step = wheel_pixels(delta);
                let next = (self.ai.panel.scroll.min(max) - step).clamp(0.0, max);
                self.ai.panel.stick_to_bottom = next >= max - 1.0;
                self.ai.panel.scroll = next;
            }
            return;
        }
        let notches = wheel_notches(delta);
        // 设置标签只接管自己的正文和导航栏，不能吞掉右侧面板、
        // 库导航或其他分屏的滚轮；设置浮层则仍然阻止事件穿透。
        if self.overlays.settings_overlay.is_some()
            || (self.settings_tab().is_some()
                && (self.editor_area.contains(x, y)
                    || self.prefs.nav_layout.scroll_area.contains(x, y)))
        {
            self.scroll_settings_surface(x, y, wheel_pixels(delta));
            return;
        }
        if self.navigation_library_wheel(x, y, delta) {
            return;
        }
        if self.workflows_active() && self.workflows.view.area.contains(x, y) {
            self.workflows_wheel(x, y, delta);
            return;
        }
        if self.workspace_wheel(x, y, delta) {
            return;
        }
        let chrome = self.build_chrome();
        let tab_area = tab_bar::tabs_content_area(chrome.tree.rect(chrome.tab_bar));
        if !chrome.tree.is_hidden(chrome.tab_bar) && tab_area.contains(x, y) {
            self.tabs.scroll = (self.tabs.scroll - wheel_pixels(delta)).clamp(
                0.0,
                tab_bar::max_scroll_with_fixed_width(
                    tab_area,
                    &self.tab_projection(),
                    self.state.compact_tab_bar,
                    self.tab_fixed_width(),
                ),
            );
            return;
        }
        if self.base_detail_open() {
            if let Some(rect) = self.base_detail_body_rect().filter(|r| r.contains(x, y)) {
                if let Some(field) = self.active_base_detail_body_field_mut() {
                    field.scroll_multiline(rect, wheel_pixels(delta));
                }
                return;
            }
            let area = self.renderer.viewport();
            if let Some(state) = self.active_base_state_mut() {
                state.scroll(area, notches, false);
            }
            return;
        }
        if self.nav_layout.scroll_area.contains(x, y) {
            let max = self.nav_layout.max_scroll();
            self.nav.scroll = (self.nav.scroll - wheel_pixels(delta)).clamp(0.0, max);
            return;
        }
        // 右侧面板的列表
        let step = wheel_pixels(delta);
        if self.agent_config_section().is_some() && self.agent.nav_layout.body.contains(x, y) {
            self.agent.nav_scroll =
                (self.agent.nav_scroll - step).clamp(0.0, self.agent.nav_layout.max_scroll());
            return;
        }
        if self.agent_config_section().is_some() {
            if let Some(editor) = self.agent.source_editor.as_mut() {
                if editor.area.contains(x, y) {
                    editor.field.scroll_multiline(editor.area, step);
                    return;
                }
            }
        }
        if self.ai_memory_active() && self.memory_page.nav_layout.body.contains(x, y) {
            self.memory_page.nav_scroll = (self.memory_page.nav_scroll - step)
                .clamp(0.0, self.memory_page.nav_layout.max_scroll());
            return;
        }
        if self.ai_memory_active() {
            if let Some(editor) = self.memory_page.editor.as_mut() {
                if editor.content_rect.contains(x, y) {
                    editor.content.scroll_multiline(editor.content_rect, step);
                    return;
                }
            }
        }
        if (self.state.view != WorkspaceView::Schedule || !self.sched.view.write_mode)
            && self.state.right_panel == RightPanel::AgendaInspector
            && self.state.right_sidebar_visible()
            && self.panels.agenda_backlink_area.contains(x, y)
        {
            self.panels.agenda_backlink_scroll = (self.panels.agenda_backlink_scroll - step)
                .clamp(0.0, self.panels.agenda_backlink_max_scroll);
            return;
        }
        if (self.state.view != WorkspaceView::Schedule || !self.sched.view.write_mode)
            && self.state.right_panel == RightPanel::AgendaInspector
            && self.state.right_sidebar_visible()
            && self.panels.today_layout.list.contains(x, y)
        {
            self.panels.today_scroll =
                (self.panels.today_scroll - step).clamp(0.0, self.panels.today_layout.max_scroll);
            return;
        }
        if self.state.view == WorkspaceView::Schedule
            && self.sched.view.write_mode
            && self.state.right_panel == RightPanel::AgendaInspector
            && self.state.right_sidebar_visible()
            && self.sched.inspector_layout.panel_viewport.contains(x, y)
        {
            let max = self.sched.inspector_layout.max_panel_scroll();
            if let Some(panel) = self.sched.view.panel.as_mut() {
                panel.scroll = (panel.scroll - step).clamp(0.0, max);
            }
            return;
        }
        if self.outline.viewport.area.contains(x, y) {
            let max = outline::max_scroll(self.outline.viewport.area, self.active_outline_count());
            self.outline.viewport.scroll = outline_scroll_after_wheel(
                self.outline.viewport.scroll,
                max,
                delta,
                &mut self.outline.viewport.wheel_remainder,
            );
            return;
        }
        if self.state.view == WorkspaceView::Peers && self.on_peers_wheel(x, y, step) {
            return;
        }
        if self.state.view == WorkspaceView::MochiAi {
            let page = self.ai_page_controller_mut();
            if page.workspace_side.list.contains(x, y) {
                page.workspace.scroll =
                    (page.workspace.scroll - step).clamp(0.0, page.workspace_side.max_scroll());
                return;
            }
            if self
                .ai
                .layout
                .navigation_rect
                .is_some_and(|rect| rect.contains(x, y))
            {
                self.ai.panel.navigation_scroll = (self.ai.panel.navigation_scroll - step)
                    .clamp(0.0, self.ai.layout.navigation_max_scroll);
                return;
            }
            if self.ai.layout.messages_rect.contains(x, y) {
                let max = self.ai.layout.max_scroll();
                self.ai.panel.scroll = (self.ai.panel.scroll.min(max) - step).clamp(0.0, max);
                self.ai.panel.stick_to_bottom = self.ai.panel.scroll >= max - 1.0;
                return;
            }
        }
        let scrolled = match self.state.right_panel {
            RightPanel::Annotations
                if self.state.right_sidebar_visible()
                    && self.panels.annotation_layout.list.contains(x, y) =>
            {
                self.panels.annotation_scroll = (self.panels.annotation_scroll - step)
                    .clamp(0.0, self.panels.annotation_layout.max_scroll());
                true
            }
            RightPanel::Assistant
                if self.ai_scroll_enabled() && self.ai.layout.messages_rect.contains(x, y) =>
            {
                let max = self.ai.layout.max_scroll();
                let next = (self.ai.panel.scroll.min(max) - step).clamp(0.0, max);
                // 用户往上滚了就别再自动贴底；滚回底部又恢复
                self.ai.panel.stick_to_bottom = next >= max - 1.0;
                self.ai.panel.scroll = next;
                true
            }
            RightPanel::VersionHistory
                if self.state.right_sidebar_visible()
                    && self.panels.version_layout.list.contains(x, y) =>
            {
                let max = self.panels.version_layout.max_scroll();
                self.panels.version.scroll = (self.panels.version.scroll - step).clamp(0.0, max);
                true
            }
            RightPanel::Comments
                if self.state.right_sidebar_visible()
                    && self.panels.comments_layout.list.contains(x, y) =>
            {
                let max = self.panels.comments_layout.max_scroll();
                self.panels.comments.scroll = (self.panels.comments.scroll - step).clamp(0.0, max);
                true
            }
            RightPanel::DocumentMounts
                if self.state.right_sidebar_visible()
                    && self.panels.mounts_layout.list.contains(x, y) =>
            {
                let max = self.panels.mounts_layout.max_scroll();
                self.panels.mounts.scroll = (self.panels.mounts.scroll - step).clamp(0.0, max);
                true
            }
            RightPanel::Cards if self.state.right_sidebar_visible() => {
                self.desktop_sidebar_wheel(x, y, step)
            }
            RightPanel::AgentInbox
                if self.state.right_sidebar_visible()
                    && self.panels.inbox_layout.list.contains(x, y) =>
            {
                let max = self.panels.inbox_layout.max_scroll();
                self.panels.inbox.scroll = (self.panels.inbox.scroll - step).clamp(0.0, max);
                true
            }
            _ => false,
        };
        if scrolled {
            return;
        }
        if self.doc_lens_presentation_active() && self.on_presentation_wheel(x, y, delta) {
            return;
        }
        if !self.editor_area.contains(x, y) {
            if self.side.layout.content.contains(x, y) {
                // 一格滚轮 = 3 行，与资源管理器手感一致
                let step = wheel_pixels(delta);
                let max = self.side.layout.max_scroll();
                self.side.scroll = (self.side.scroll - step).clamp(0.0, max);
            }
            return;
        }

        // 一格 = 3 行正文高度
        let step = wheel_pixels(delta);
        let area = self.editor_area;
        match self.content() {
            MainContent::Home => self.home.scroll_by(area, step),
            MainContent::Document => {
                if self.doc_lens_mindmap_active() {
                    // SAFETY: GetKeyState 仅读取当前线程消息队列的虚拟键状态，无内存安全前提。
                    let ctrl = unsafe {
                        windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(
                            windows::Win32::UI::Input::KeyboardAndMouse::VK_CONTROL.0 as i32,
                        ) < 0
                    };
                    let horizontal = shift_down();
                    if let Some(state) = self.active_mindmap_state_mut() {
                        if ctrl {
                            state.zoom_at(area, x, y, 1.2_f64.powf(f64::from(notches)));
                        } else if horizontal {
                            state.pan_by(notches * 90.0, 0.0);
                        } else {
                            state.pan_by(0.0, notches * 90.0);
                        }
                        self.invalidate_main();
                    }
                    return;
                }
                if self.handle_inline_diff_wheel(x, y, step) {
                    return;
                }
                if self.doc.embeds.wheel(x, y, wheel_notches(delta)) {
                    return;
                }
                if self.on_linked_base_wheel(x, y, notches) {
                    return;
                }
                if shift_down()
                    && (self
                        .doc
                        .scroll_code(area, self.shell.active_scroll(), x, y, step)
                        || self
                            .doc
                            .scroll_table(area, self.shell.active_scroll(), x, y, step))
                {
                    return;
                }
                if !shift_down() && self.page_document_at_edge(step) {
                    return;
                }
                let next =
                    (self.shell.active_scroll() - step).clamp(0.0, self.doc.max_scroll(area));
                self.shell.set_active_scroll(next);
            }
            MainContent::Source => {
                let max = self.source.max_scroll(area);
                let next = (self.shell.active_scroll() - step).clamp(0.0, max);
                self.shell.set_active_scroll(next);
            }
            MainContent::Standalone(WorkspaceView::AgentConfig) => {
                let max = self.agent.layout.max_scroll();
                self.agent.scroll = (self.agent.scroll - step).clamp(0.0, max);
            }
            MainContent::Standalone(WorkspaceView::AiMemory) => {
                let max = self.memory_page.layout.max_scroll();
                self.memory_page.scroll = (self.memory_page.scroll - step).clamp(0.0, max);
            }
            MainContent::Special if self.viewer_tab().is_some() => {
                self.on_viewer_wheel(x, y, notches)
            }
            MainContent::Special => {
                if self
                    .settings_tab()
                    .is_some_and(|(tab, section)| Self::is_provider_settings(&tab, &section))
                {
                    self.prefs.providers.scroll = (self.prefs.providers.scroll - step)
                        .clamp(0.0, self.prefs.provider_layout.max_scroll());
                    return;
                }
                if self
                    .settings_tab()
                    .is_some_and(|(tab, _)| Self::is_cloud_settings(&tab))
                {
                    self.cloud_sync_scroll(step);
                    return;
                }
                let max = self.prefs.content_layout.max_scroll();
                self.prefs.scroll = (self.prefs.scroll - step).clamp(0.0, max);
            }
            MainContent::Standalone(WorkspaceView::Schedule) => self.agenda_wheel(x, y, step),
            MainContent::Standalone(WorkspaceView::Inbox) => {
                if self.focus == Focus::InboxEdit {
                    if let (Some(r), Some((_, f))) = (
                        self.views
                            .inbox_layout
                            .rect_of(views::inbox::Hit::EditField)
                            .filter(|r| r.contains(x, y)),
                        self.views.inbox.editing.as_mut(),
                    ) {
                        f.scroll_multiline(r, step);
                        return;
                    }
                }
                let max = self.views.inbox_layout.max_scroll();
                self.views.inbox.scroll = (self.views.inbox.scroll - step).clamp(0.0, max);
            }
            MainContent::Standalone(WorkspaceView::Recent) => {
                let max = self.views.recent_layout.max_scroll();
                self.views.recent.scroll = (self.views.recent.scroll - step).clamp(0.0, max);
            }
            MainContent::Standalone(WorkspaceView::Templates) => {
                let max = self.views.templates_layout.max_scroll;
                self.views.templates.scroll = (self.views.templates.scroll - step).clamp(0.0, max);
            }
            MainContent::Standalone(WorkspaceView::Marketplace) => {
                self.marketplace.view.scroll = (self.marketplace.view.scroll - step)
                    .clamp(0.0, self.marketplace.layout.max_scroll);
            }
            MainContent::Standalone(WorkspaceView::Graph) => {
                self.on_workspace_graph_wheel(x, y, notches, step);
            }
            // 没有可滚动内容的视图不处理滚轮。
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prepare_settings_tab(app: &mut App) {
        app.state.view = WorkspaceView::Editor;
        app.shell.open_special(
            TabKind::Settings {
                tab: "general".into(),
                section: "appearance".into(),
            },
            "设置",
        );
        app.editor_area = Rect::new(300.0, 100.0, 900.0, 700.0);
        app.prefs.content_layout.body = app.editor_area;
        app.prefs.content_layout.content_height = 2000.0;
        app.nav_layout.scroll_area = Rect::new(0.0, 100.0, 200.0, 700.0);
        app.nav_layout.content_height = 2000.0;
        app.state.ai_panel_open = true;
        app.state.right_panel = RightPanel::Assistant;
        app.ai.layout.messages_rect = Rect::new(950.0, 100.0, 1200.0, 700.0);
        app.ai.layout.content_height = 2000.0;
        app.ai.panel.scroll = 0.0;
    }

    #[test]
    fn settings_tab_wheel_stays_in_the_pointed_region() {
        let fixture = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(fixture.service()).unwrap();
        prepare_settings_tab(&mut app);
        app.on_wheel(100.0, 300.0, -120);
        assert_eq!(app.nav.scroll, wheel_pixels(120));
        assert_eq!(app.prefs.scroll, 0.0);
        app.on_wheel(1000.0, 300.0, -120);
        assert_eq!(app.ai.panel.scroll, wheel_pixels(120));
        assert_eq!(app.prefs.scroll, 0.0);
        app.on_wheel(500.0, 300.0, -30);
        assert_eq!(app.prefs.scroll, wheel_pixels(30));
        assert_eq!(app.nav.scroll, wheel_pixels(120));
        assert_eq!(app.ai.panel.scroll, wheel_pixels(120));
    }

    #[test]
    fn search_and_command_scroll_above_settings_without_moving_the_page() {
        let fixture = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(fixture.service()).unwrap();
        prepare_settings_tab(&mut app);
        app.overlays.search = Some(Default::default());
        app.overlays.search_layout.list = app.editor_area;
        app.overlays.search_layout.content_height = 2000.0;
        app.on_wheel(500.0, 300.0, -120);
        assert_eq!(
            app.overlays.search.as_ref().unwrap().scroll,
            wheel_pixels(120)
        );
        assert_eq!(app.prefs.scroll, 0.0);
        app.overlays.search = None;
        app.overlays.command = Some(command::State::new(command::Mode::Commands));
        app.overlays.command_layout.list = app.editor_area;
        app.overlays.command_layout.content_height = 2000.0;
        app.on_wheel(500.0, 300.0, -120);
        assert_eq!(
            app.overlays.command.as_ref().unwrap().scroll,
            wheel_pixels(120)
        );
        assert_eq!(app.prefs.scroll, 0.0);
        app.on_wheel(100.0, 300.0, -120);
        assert_eq!(app.nav.scroll, 0.0);
    }

    #[test]
    fn hidden_right_panel_does_not_consume_sidebar_wheel_at_stale_coordinates() {
        let fixture = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(fixture.service()).unwrap();
        let file = app.settings.file_path().parent().unwrap().join("wheel.md");
        app.shell
            .open_workspace(file.parent().unwrap(), || {})
            .unwrap();
        std::fs::write(&file, "# 滚动测试").unwrap();
        assert!(app.shell.open_file(&file));
        app.state.view = WorkspaceView::Editor;
        app.state.ai_panel_open = false;
        app.state.outline_in_ai_sidebar = false;
        app.state.agenda_panel_docked = false;
        let area = Rect::new(300.0, 100.0, 600.0, 700.0);
        app.side.layout.content = area;
        app.side.layout.content_height = 2000.0;
        app.panels.version_layout.list = area;
        app.panels.version_layout.content_height = 2000.0;
        app.state.right_panel = RightPanel::VersionHistory;
        app.on_wheel(400.0, 300.0, -120);
        assert_eq!(app.state.right_panel, RightPanel::VersionHistory);
        assert_eq!(app.panels.version.scroll, 0.0);
        assert_eq!(app.side.scroll, wheel_pixels(120));
    }

    #[test]
    fn outline_wheel_accumulates_fractional_deltas_into_three_rows_per_notch() {
        let mut scroll = 5;
        let mut remainder = 0.0;
        let positions = (0..4)
            .map(|_| {
                scroll = outline_scroll_after_wheel(scroll, 10, 30, &mut remainder);
                scroll
            })
            .collect::<Vec<_>>();

        assert_eq!(positions, [5, 4, 3, 2]);
        assert_eq!(remainder, 0.0);
    }

    #[test]
    fn outline_wheel_reversal_and_edges_discard_stale_fractional_rows() {
        let mut remainder = 0.0;
        assert_eq!(outline_scroll_after_wheel(5, 10, 30, &mut remainder), 5);
        assert_eq!(outline_scroll_after_wheel(5, 10, -20, &mut remainder), 5);
        assert_eq!(remainder, 0.5);
        assert_eq!(outline_scroll_after_wheel(5, 10, -20, &mut remainder), 6);

        remainder = 0.0;
        assert_eq!(outline_scroll_after_wheel(0, 10, 30, &mut remainder), 0);
        assert_eq!(remainder, 0.0);
        assert_eq!(outline_scroll_after_wheel(10, 10, -30, &mut remainder), 10);
        assert_eq!(remainder, 0.0);

        assert_eq!(outline_scroll_after_wheel(1, 10, 60, &mut remainder), 0);
        assert_eq!(remainder, 0.0);
    }

    #[test]
    fn wheel_pixel_step_is_shared_and_preserves_partial_deltas() {
        assert_eq!(wheel_pixels(120), theme::SCROLL_STEP);
        assert_eq!(wheel_pixels(30), theme::SCROLL_STEP / 4.0);
    }

    #[test]
    fn multiline_dialog_receives_wheel_even_when_notifications_are_open() {
        // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let fixture = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(fixture.service()).unwrap();
        app.renderer.prepare_snapshot(1280, 800, 96.0).unwrap();
        app.notifications
            .view
            .open(crate::ui::notifications::Mode::Popover);
        let long_text = (0..60).map(|i| format!("row {i}\n")).collect::<String>();
        app.overlays.dialog = Some(Dialog {
            title: "Edit".into(),
            description: String::new(),
            field: Some(TextField::new("").code_multiline().with_text(&long_text)),
            fields: Vec::new(),
            active_field: 0,
            error: String::new(),
            note: None,
            buttons: vec![],
            dismiss: DialogAction::Dismiss,
            hover: None,
        });
        let viewport = app.renderer.viewport();
        let rect = app
            .overlays
            .dialog
            .as_ref()
            .unwrap()
            .field_rect(viewport)
            .unwrap();
        app.overlays
            .dialog
            .as_mut()
            .unwrap()
            .field
            .as_mut()
            .unwrap()
            .buffer
            .set_cursor(0, false);
        app.paint(HWND::default()).unwrap();
        assert_eq!(
            app.overlays
                .dialog
                .as_ref()
                .unwrap()
                .field
                .as_ref()
                .unwrap()
                .multiline_scroll_offset(),
            0.0
        );
        app.on_wheel(rect.left + 20.0, rect.top + 20.0, -360);
        assert!(
            app.overlays
                .dialog
                .as_ref()
                .unwrap()
                .field
                .as_ref()
                .unwrap()
                .multiline_scroll_offset()
                > 0.0,
            "open multiline Dialog must scroll before notifications swallow wheel"
        );
    }
}
