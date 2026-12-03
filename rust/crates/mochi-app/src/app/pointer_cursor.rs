//! 根据指针位置选择光标样式，并处理标题栏操作。
use super::*;

impl App {
    pub fn take_caption_action(&mut self) -> Option<CaptionAction> {
        self.caption_action.take()
    }

    /// 指针在拖动手柄上时换成左右箭头。不换的话用户根本看不出那里能拖。
    pub fn cursor_for(&mut self, x: f32, y: f32) -> Option<PCWSTR> {
        if let Some(cursor) = self.toast_overlay_cursor(x, y) {
            return Some(cursor);
        }
        let previous = self.ai_route_pointer(x, y);
        let cursor = self.cursor_for_current_surface(x, y);
        self.ai_activate_surface(previous);
        cursor
    }

    fn cursor_for_current_surface(&mut self, x: f32, y: f32) -> Option<PCWSTR> {
        if let Some(cursor) = self.overlay_cursor(x, y) {
            return Some(cursor);
        }
        if let Some(cursor) = self.inline_diff_cursor(x, y) {
            return Some(cursor);
        }
        if self.hovered_link(x, y).is_some() {
            return Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND);
        }
        let desktop_capture = self.desktop_manager_captures_pointer(x, y);
        let desktop_area = self.desktop_manager_area();
        if let Some(panel) = self.desktop.panel.as_ref().filter(|_| desktop_capture) {
            let layout = panel.layout(desktop_area);
            return Some(match layout.hit(x, y) {
                Some(
                    crate::ui::desktop_cards::Hit::CardName
                    | crate::ui::desktop_cards::Hit::PageName,
                ) => windows::Win32::UI::WindowsAndMessaging::IDC_IBEAM,
                Some(_) => windows::Win32::UI::WindowsAndMessaging::IDC_HAND,
                None => windows::Win32::UI::WindowsAndMessaging::IDC_ARROW,
            });
        }
        if let Some(cursor) = self.ai_float_cursor(x, y) {
            return Some(cursor);
        }
        if self.navigation_library_drag_active()
            || self.drag.is_some_and(|d| {
                matches!(
                    d.target,
                    DragTarget::WorkspaceGraphPan | DragTarget::EditorBlockMove
                )
            })
        {
            return Some(windows::Win32::UI::WindowsAndMessaging::IDC_SIZEALL);
        }
        if self
            .split
            .single_tab_drag
            .as_ref()
            .is_some_and(|d| d.active)
            || self.workspace_tab_drag_active()
        {
            return Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND);
        }
        if self.workflows_active() && self.workflows.view.area.contains(x, y) {
            if self.workflows.view.hit(x, y) == Some(crate::ui::workflows::Hit::Resize) {
                return Some(windows::Win32::UI::WindowsAndMessaging::IDC_SIZEWE);
            }
            return Some(if self.workflows.view.field_rect.contains(x, y) {
                windows::Win32::UI::WindowsAndMessaging::IDC_IBEAM
            } else if self.workflows.view.hit(x, y).is_some() {
                windows::Win32::UI::WindowsAndMessaging::IDC_HAND
            } else {
                windows::Win32::UI::WindowsAndMessaging::IDC_SIZEALL
            });
        }
        if self.hit_is_titlebar_button(x, y) {
            return Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND);
        }
        // 模态光标优先，避免被遮住的侧栏或 AI 输入框透出文本光标。
        if self.build_chrome().hit(x, y) == Some(NodeKey::Sidebar)
            && matches!(
                self.side.layout.hit(x, y),
                Some(SidebarHit::Editor | SidebarHit::Search)
            )
        {
            return Some(windows::Win32::UI::WindowsAndMessaging::IDC_IBEAM);
        }
        // 浮窗已在上面按自己的布局处理；这里与点击共用 assistant::Layout。
        if (self.state.ai_panel_open && self.state.right_panel == RightPanel::Assistant)
            || self.state.view == WorkspaceView::MochiAi
        {
            if self.ai.layout.hit(x, y) == Some(assistant::Hit::Messages) {
                if let Some(hand) = self.ai.panel.embeds.cursor_interactive(x, y) {
                    return Some(if hand {
                        windows::Win32::UI::WindowsAndMessaging::IDC_HAND
                    } else {
                        windows::Win32::UI::WindowsAndMessaging::IDC_ARROW
                    });
                }
            }
            if matches!(
                self.ai.layout.hit(x, y),
                Some(
                    assistant::Hit::Input
                        | assistant::Hit::SearchInput
                        | assistant::Hit::MemoryEditInput
                )
            ) {
                return Some(windows::Win32::UI::WindowsAndMessaging::IDC_IBEAM);
            }
            if self.ai.layout.hit(x, y) == Some(assistant::Hit::Messages)
                && (self
                    .ai
                    .layout
                    .message_hit(self.ai.panel.scroll, x, y)
                    .is_some()
                    || self
                        .ai
                        .layout
                        .content_at(self.ai.panel.scroll, x, y, false)
                        .is_some()
                    || self.ai.layout.link_at(self.ai.panel.scroll, x, y).is_some())
            {
                return Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND);
            }
            if matches!(
                self.ai.layout.hit(x, y),
                Some(
                    assistant::Hit::ScheduleChangeLocate(..)
                        | assistant::Hit::ScheduleChangesToggle(_)
                        | assistant::Hit::FollowUpQuestion(..)
                        | assistant::Hit::StarterPrompt(_)
                        | assistant::Hit::StarterPromptRefresh
                )
            ) {
                return Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND);
            }
        }
        if self.viewer_layout.body.contains(x, y) && self.canvas_input_active() {
            if let Some((_, viewer::Content::Canvas(state))) = self.viewer_tab() {
                use windows::Win32::UI::WindowsAndMessaging::{
                    IDC_ARROW, IDC_CROSS, IDC_IBEAM, IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENWSE,
                };
                let body = self.viewer_layout.body;
                return Some(
                    if self.viewer_layout.hit(x, y)
                        == Some(viewer::Hit::Canvas(canvas_view::Hit::Resize))
                    {
                        IDC_SIZENWSE
                    } else if let Some((_, corner, _)) = state.resize_corner_at(body, x, y) {
                        match corner {
                            canvas_view::ResizeCorner::TopLeft
                            | canvas_view::ResizeCorner::BottomRight => IDC_SIZENWSE,
                            canvas_view::ResizeCorner::TopRight
                            | canvas_view::ResizeCorner::BottomLeft => IDC_SIZENESW,
                        }
                    } else if state.port_at(body, x, y).is_some()
                        || state.connector_endpoint_at(body, x, y).is_some()
                    {
                        IDC_CROSS
                    } else if state.editor.is_some() || state.tool == canvas_view::Tool::Text {
                        IDC_IBEAM
                    } else {
                        match state.tool {
                            canvas_view::Tool::Pen
                            | canvas_view::Tool::Eraser
                            | canvas_view::Tool::Frame
                            | canvas_view::Tool::Connector => IDC_CROSS,
                            canvas_view::Tool::Hand => IDC_SIZEALL,
                            _ => IDC_ARROW,
                        }
                    },
                );
            }
        }
        if self.base_detail_open()
            && self.overlays.dialog.is_none()
            && self.overlays.menu.is_none()
            && self.overlays.search.is_none()
        {
            return None;
        }
        if self.scrollbar_hit(x, y) {
            return Some(windows::Win32::UI::WindowsAndMessaging::IDC_ARROW);
        }
        let feedback_chrome = self.build_chrome();
        if self.find.is_some() {
            if let Some(hit) = self.find_layout.hit(x, y) {
                return Some(match hit {
                    findbar::Hit::Query | findbar::Hit::Replacement => {
                        windows::Win32::UI::WindowsAndMessaging::IDC_IBEAM
                    }
                    _ if self.find_control_hit(x, y).is_some() => {
                        windows::Win32::UI::WindowsAndMessaging::IDC_HAND
                    }
                    _ => windows::Win32::UI::WindowsAndMessaging::IDC_ARROW,
                });
            }
        }
        let sidebar_action = feedback_chrome.hit(x, y) == Some(NodeKey::Sidebar)
            && self.side.layout.hit(x, y).is_some_and(|hit| {
                matches!(
                    hit,
                    SidebarHit::Title
                        | SidebarHit::Back
                        | SidebarHit::ExpandAll
                        | SidebarHit::Refresh
                        | SidebarHit::SearchClear
                        | SidebarHit::Row(_)
                        | SidebarHit::RowChevron(_)
                )
            });
        let ai_sidebar_action = self.state.view == WorkspaceView::MochiAi
            && feedback_chrome.hit(x, y) == Some(NodeKey::Sidebar)
            && self
                .ai
                .workspace_side
                .hit(x, y)
                .is_some_and(|hit| !matches!(hit, ai_workspace::Hit::Query));
        let in_source = self.shell.active().is_some_and(|t| t.source_mode());
        let lens_bar_action = self.supports_doc_lens()
            && self.toolbar_area.contains(x, y)
            && (((self.active_doc_lens() != crate::ui::doc_lens::DocLens::Manuscript
                || in_source)
                && self.current_doc_lens_more_rect().contains(x, y))
                || (self.doc_lens_presentation_active()
                    && self.current_deck_bar_layout().hit(x, y).is_some()));
        let toolbar_action = lens_bar_action
            || (self.content() == MainContent::Document
                && self.active_doc_lens() == crate::ui::doc_lens::DocLens::Manuscript
                && self.toolbar_area.contains(x, y)
                && self
                    .toolbar_layout()
                    .hit(x, y)
                    .is_some_and(|hit| self.toolbar_hit_enabled(hit)));
        if self.workspace_header_has_action(x, y)
            || sidebar_action
            || ai_sidebar_action
            || toolbar_action
            || feedback_chrome
                .toolbar_button_hit(&self.state, x, y)
                .is_some()
        {
            return Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND);
        }
        let navigation_row = (self.state.view == WorkspaceView::MochiAi
            && self
                .ai
                .layout
                .navigation_rect
                .is_some_and(|area| area.contains(x, y)))
            || (self.content() == MainContent::Document
                && self.outline.viewport.area.contains(x, y));
        if self.content() == MainContent::Document
            && (self.outline.viewport.toggle.contains(x, y)
                || self.document_chunk_action_at(x, y).is_some())
        {
            return Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND);
        }
        if navigation_row && self.window_hover_rect(x, y).is_some() {
            return Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND);
        }
        let tab_chrome = self.build_chrome();
        if !tab_chrome.tree.is_hidden(tab_chrome.tab_bar) {
            if let Some(direction) =
                tab_bar::navigation_hit(tab_chrome.tree.rect(tab_chrome.tab_bar), x, y)
            {
                let enabled = self.tab_navigation_enabled(match direction {
                    tab_bar::Navigation::Back => NavigationDirection::Back,
                    tab_bar::Navigation::Forward => NavigationDirection::Forward,
                });
                return Some(if enabled {
                    windows::Win32::UI::WindowsAndMessaging::IDC_HAND
                } else {
                    windows::Win32::UI::WindowsAndMessaging::IDC_ARROW
                });
            }
            if !self.tab_bar_action_blocked(x, y) {
                let area = tab_bar::tabs_content_area(tab_chrome.tree.rect(tab_chrome.tab_bar));
                if tab_bar::hit_scrolled_with_fixed_width(
                    area,
                    &self.tab_projection(),
                    self.state.compact_tab_bar,
                    self.tab_fixed_width(),
                    self.tabs.scroll,
                    x,
                    y,
                )
                .is_some()
                {
                    return Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND);
                }
            }
        }
        if self.content() == MainContent::Home && self.home.hit(self.editor_area, x, y).is_some() {
            return Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND);
        }
        if (self.state.view != WorkspaceView::Schedule || !self.sched.view.write_mode)
            && self.state.right_panel == RightPanel::AgendaInspector
            && self.state.right_sidebar_visible()
            && (self.panels.today_layout.hit(x, y).is_some()
                || self.agenda_backlink_hit(x, y).is_some())
        {
            return Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND);
        }
        let agenda_inspector_active = self.state.view == WorkspaceView::Schedule
            && self.sched.view.write_mode
            && self.state.right_panel == RightPanel::AgendaInspector
            && self.state.right_sidebar_visible()
            && self.sched.inspector_layout.panel_rect.contains(x, y);
        if agenda_inspector_active
            && matches!(
                self.sched.inspector_layout.hit(x, y),
                Some(crate::ui::agenda::Hit::Panel(
                    crate::ui::agenda::panel::Hit::Field(_)
                ))
            )
        {
            return Some(windows::Win32::UI::WindowsAndMessaging::IDC_IBEAM);
        }
        if self.has_time_machine_diff() && self.panels.version.diff_layout.area.contains(x, y) {
            return Some(if self.panels.version.diff_layout.hit(x, y).is_some() {
                windows::Win32::UI::WindowsAndMessaging::IDC_HAND
            } else {
                windows::Win32::UI::WindowsAndMessaging::IDC_ARROW
            });
        }
        if self.content() == MainContent::Welcome && self.welcome.hit(x, y).is_some() {
            return Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND);
        }
        let workspace_action = match self.state.view {
            WorkspaceView::Marketplace => {
                if self.marketplace.layout.hit(x, y) == Some(crate::ui::marketplace::Hit::Query) {
                    return Some(windows::Win32::UI::WindowsAndMessaging::IDC_IBEAM);
                }
                self.marketplace.layout.hit(x, y).is_some()
            }
            WorkspaceView::Templates => self
                .views
                .templates_layout
                .hit(x, y)
                .is_some_and(|h| h != crate::ui::templates::Hit::Blank),
            WorkspaceView::Inbox => {
                if matches!(
                    self.views.inbox_layout.hit(x, y),
                    Some(views::inbox::Hit::QuickInput | views::inbox::Hit::EditField)
                ) {
                    return Some(windows::Win32::UI::WindowsAndMessaging::IDC_IBEAM);
                }
                self.views
                    .inbox_layout
                    .hit(x, y)
                    .is_some_and(|h| h != views::inbox::Hit::Blank)
            }
            WorkspaceView::AgentConfig => {
                self.agent
                    .layout
                    .hit(x, y)
                    .is_some_and(|h| h != agent_config::Hit::Blank)
                    || self.agent.nav_layout.hit(x, y).is_some()
                    || self.agent.update_banner.contains(x, y)
            }
            WorkspaceView::AiMemory => {
                if matches!(
                    self.memory_page.layout.hit(x, y),
                    Some(
                        crate::ui::ai_memory::Hit::Query
                            | crate::ui::ai_memory::Hit::EditTitle
                            | crate::ui::ai_memory::Hit::EditContent
                    )
                ) {
                    return Some(windows::Win32::UI::WindowsAndMessaging::IDC_IBEAM);
                }
                self.memory_page
                    .layout
                    .hit(x, y)
                    .is_some_and(|h| h != crate::ui::ai_memory::Hit::Blank)
                    || self.memory_page.nav_layout.hit(x, y).is_some()
            }
            WorkspaceView::Schedule => self.agenda_hand_cursor(x, y),
            WorkspaceView::Graph => self.workspace_graph.hit_test(x, y).is_some(),
            _ => false,
        } || (agenda_inspector_active && self.agenda_hand_cursor(x, y));
        if workspace_action {
            return Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND);
        }
        if self.state.right_sidebar_visible()
            && self.state.right_panel == RightPanel::BaseCellEditor
        {
            let body = feedback_chrome
                .tree
                .rect(feedback_chrome.right_sidebar_body);
            if body.contains(x, y) {
                let (_, editor_rect, save_btn) = Self::base_right_editor_rects(body);
                if editor_rect.contains(x, y) {
                    return Some(windows::Win32::UI::WindowsAndMessaging::IDC_IBEAM);
                }
                if save_btn.contains(x, y) {
                    return Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND);
                }
            }
        }
        if !self.base_detail_open()
            && self.overlays.dialog.is_none()
            && self.overlays.menu.is_none()
            && self.overlays.search.is_none()
        {
            if let Some((_, viewer::Content::Base(state))) = self.viewer_tab() {
                if let Some(cursor) = Self::base_cursor_for_state(state, self.editor_area, x, y) {
                    return Some(cursor);
                }
            }
            if self.content() == MainContent::Document {
                if let Some(cursor) = self.linked_base_cursor(x, y) {
                    return Some(cursor);
                }
            }
        }
        if self.overlays.dialog.is_none()
            && self.overlays.menu.is_none()
            && self.overlays.search.is_none()
            && self.editor_area.contains(x, y)
        {
            if let Some(cursor) = self.mindmap_cursor(x, y) {
                return Some(cursor);
            }
        }
        if let Some(cursor) = self.editor_image_cursor(x, y) {
            return Some(cursor);
        }
        if self.content() == MainContent::Document
            && self
                .doc
                .table_column_handles(self.editor_area, self.shell.active_scroll())
                .iter()
                .any(|(_, _, r, _)| r.contains(x, y))
        {
            return Some(platform::CURSOR_RESIZE_HORIZONTAL);
        }
        if self.content() == MainContent::Document
            && (self.hover_table_quick_add(x, y) || self.hover_script_button_delete(x, y))
        {
            return Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND);
        }
        if self.content() == MainContent::Document
            && self.editor_area.contains(x, y)
            && self
                .doc
                .code_scrollbars(self.editor_area, self.shell.active_scroll())
                .iter()
                .any(|(_, track, _, _)| track.contains(x, y))
        {
            return Some(windows::Win32::UI::WindowsAndMessaging::IDC_ARROW);
        }
        if self.settings_tab().is_some()
            && self.prefs.nav_layout.hit(x, y) == Some(settings::NavHit::Scrollbar)
        {
            return Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND);
        }
        if self
            .drag
            .is_some_and(|drag| drag.target == DragTarget::SettingsNav)
        {
            return Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND);
        }
        if self.drag.is_some_and(|drag| {
            matches!(
                drag.target,
                DragTarget::Navigation
                    | DragTarget::Sidebar
                    | DragTarget::AiPanel
                    | DragTarget::EditorTable
                    | DragTarget::EditorCode
                    | DragTarget::EditorTableColumn
            )
        }) {
            return Some(platform::CURSOR_RESIZE_HORIZONTAL);
        }
        if let Some(cursor) = self.workspace_divider_cursor(x, y) {
            return Some(cursor);
        }
        // 原生编辑器直接接管文本输入，指针落在当前编辑器正文上时窗口要主动
        // 选用文本光标。`editor_area` 是扣掉工具栏/大纲后的矩形，点击处理
        // 用的也是它；边界保持一致，光标和命中测试才不会打架，包括点击仍能
        // 放置光标并进入编辑状态的空行。
        if self
            .math_edit_rect()
            .is_some_and(|rect| rect.contains(x, y))
        {
            return Some(windows::Win32::UI::WindowsAndMessaging::IDC_IBEAM);
        }
        if let Some(hit) = self.code_control_at(x, y) {
            return Some(if matches!(hit, code_blocks::Hit::Title(_)) {
                windows::Win32::UI::WindowsAndMessaging::IDC_IBEAM
            } else {
                windows::Win32::UI::WindowsAndMessaging::IDC_HAND
            });
        }
        if self.content() == MainContent::Document && self.editor_area.contains(x, y) {
            if let Some(lay) = self.properties_layout() {
                if let Some(r) = lay.active_input_rect.filter(|r| r.contains(x, y)) {
                    let _ = r;
                    return Some(windows::Win32::UI::WindowsAndMessaging::IDC_IBEAM);
                }
                if lay.hit(x, y).is_some() {
                    return Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND);
                }
            }
            if let Some(hand) = self.doc.embeds.cursor_interactive(x, y) {
                return Some(if hand {
                    windows::Win32::UI::WindowsAndMessaging::IDC_HAND
                } else {
                    windows::Win32::UI::WindowsAndMessaging::IDC_ARROW
                });
            }
            let scroll = self.shell.active_scroll();
            if self
                .doc
                .progress_at(self.editor_area, scroll, x, y)
                .is_some()
            {
                return Some(windows::Win32::UI::WindowsAndMessaging::IDC_SIZEWE);
            }
            if self.active_doc_lens() == crate::ui::doc_lens::DocLens::Manuscript
                && self
                    .doc
                    .block_handle(self.editor_area, scroll, x, y)
                    .is_some_and(|(rect, _, _)| rect.contains(x, y))
            {
                return Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND);
            }
            if self.craft.painter.is_some() {
                return Some(windows::Win32::UI::WindowsAndMessaging::IDC_CROSS);
            }
            if self
                .doc
                .task_checkbox_at(self.editor_area, scroll, x, y)
                .is_some()
                || self
                    .doc
                    .callout_fold_at(self.editor_area, scroll, x, y)
                    .is_some()
            {
                return Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND);
            }
        }
        if matches!(self.content(), MainContent::Document | MainContent::Source)
            && self.editor_area.contains(x, y)
        {
            return Some(windows::Win32::UI::WindowsAndMessaging::IDC_IBEAM);
        }
        if self.workspace_panes_visible() {
            let focused = self.split.layout.focused_pane;
            if let Some(pane) =
                self.split.panes.iter().find_map(|(&id, pane)| {
                    (id != focused && pane.area.contains(x, y)).then_some(pane)
                })
            {
                let has_buffer = pane
                    .tab
                    .and_then(|id| self.shell.tab_index_by_id(id))
                    .and_then(|i| self.shell.tabs()[i].buffer())
                    .is_some();
                if has_buffer {
                    if !pane.source_mode
                        && pane.doc.progress_at(pane.area, pane.scroll, x, y).is_some()
                    {
                        return Some(windows::Win32::UI::WindowsAndMessaging::IDC_SIZEWE);
                    }
                    if !pane.source_mode
                        && (pane
                            .doc
                            .task_checkbox_at(pane.area, pane.scroll, x, y)
                            .is_some()
                            || pane
                                .doc
                                .callout_fold_at(pane.area, pane.scroll, x, y)
                                .is_some())
                    {
                        return Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND);
                    }
                    return Some(windows::Win32::UI::WindowsAndMessaging::IDC_IBEAM);
                }
            }
        }
        let chrome = self.build_chrome();
        match chrome.hit(x, y) {
            Some(
                NodeKey::TitleBarBack
                | NodeKey::TitleBarThemeToggle
                | NodeKey::TitleBarAiToggle
                | NodeKey::TitleBarNotifications
                | NodeKey::TitleBarDesktop
                | NodeKey::TitleBarMarketplace
                | NodeKey::TitleBarTemplates
                | NodeKey::TitleBarAutomations
                | NodeKey::TitleBarNewWindow,
            ) => Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND),
            Some(NodeKey::NavigationResize)
            | Some(NodeKey::SidebarResize)
            | Some(NodeKey::RightSidebarResize) => Some(platform::CURSOR_RESIZE_HORIZONTAL),
            _ => None,
        }
    }
}
