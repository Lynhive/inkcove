//! 根据点击位置分派应用和文档区域的操作。
use super::*;

impl App {
    pub fn on_click(&mut self, x: f32, y: f32) {
        self.window_motion.pointer_pos = Some((x, y));
        let feedback = self.control_feedback_rect(x, y);
        let hovered = if self.toast_overlay_blocks_pointer(x, y) {
            None
        } else {
            self.window_hover_target(x, y)
        };
        self.window_motion.press_target(feedback.map(|rect| {
            hovered
                .filter(|target| target.rect() == rect)
                .unwrap_or(window_motion::HoverTarget::Other(rect))
        }));
        if self.toast_overlay_click(x, y) {
            return;
        }
        self.cancel_tab_close_press();
        self.split.single_tab_drag = None;
        // 键盘只发给最近点过的互动演示；点到别处就收回。
        // AI 面板的点击处理会在点到演示时重新聚焦。
        self.ai.panel.embeds.blur();
        self.doc.embeds.blur();
        if self.ai_scroll_enabled()
            && !self.notification_open()
            && self.automation.panel.is_none()
            && !self.agenda_read_popup_active()
        {
            if let Some(surface) = self.ai_surface_at(x, y) {
                self.ai_focus_surface(surface);
            }
        }
        self.sync_input_scopes();
        self.window_motion.keyboard = false;
        if self.overlay_click(x, y) {
            return;
        }
        if self.desktop_manager_captures_pointer(x, y) {
            self.desktop_manager_click(x, y);
            return;
        }
        if self.overlays.menu.is_none() && self.ai_float_click(x, y) {
            return;
        }
        if self.click_image_ocr_badge(x, y) {
            return;
        }
        if self.has_time_machine_diff() && self.time_machine_diff_click(x, y) {
            return;
        }
        if self.code_title_pointer(x, y, false) {
            return;
        }
        if self.content() == MainContent::Document
            && self.stream_preview_active()
            && self.editor_area.contains(x, y)
        {
            self.focus = Focus::Main;
            return;
        }
        if self.document_embed_click(x, y) {
            return;
        }
        if self.click_script_button(x, y, false) {
            return;
        }
        if self.base_detail_open() && self.overlays.menu.is_none() {
            let viewport = self.renderer.viewport();
            let hit = self
                .active_base_state()
                .and_then(|state| base_view::layout(state, viewport).hit(x, y));
            if let Some(hit) = hit {
                self.focus = Focus::Main;
                self.on_base_click(hit);
            }
            return;
        }
        if self.on_table_borders_down(x, y) {
            return;
        }
        if self.on_table_picker_down(x, y) {
            return;
        }
        if self.wiki_click(x, y) {
            return;
        }
        // A click outside a Wiki suggestion dismisses it but continues to the
        // underlying surface. Retire that scope before the underlying click
        // adopts a new focus, or the next paint restores the stale parent focus.
        self.sync_input_scopes();
        if self.math_editing.is_some() && self.math_pointer(x, y, false) {
            return;
        }
        if self.table_editing.is_some()
            && self.overlays.menu.is_none()
            && self.content() == MainContent::Document
            && self.begin_editor_control_drag(x, y)
        {
            return;
        }
        if self.table_editing.is_some() {
            let contains_active = self.table_editing.as_ref().is_some_and(|edit| {
                self.editor_area.contains(x, y) && edit.cell.rect.contains(x, y)
            });
            if contains_active {
                if let Some(edit) = self.table_editing.as_mut() {
                    edit.click(x, y, shift_down());
                }
                self.focus = Focus::TableCell;
                self.drag = Some(Drag {
                    target: DragTarget::TableCellSelect,
                    grab_offset: 0.0,
                });
                return;
            }
            if shift_down() && self.editor_area.contains(x, y) {
                let (area, scroll) = (self.editor_area, self.shell.active_scroll());
                let other_cell = self.shell.active().and_then(|t| t.buffer()).and_then(|b| {
                    self.doc
                        .table_cells(area, b.text(), scroll)
                        .into_iter()
                        .find(|c| c.rect.contains(x, y))
                });
                if let Some(other_cell) = other_cell {
                    self.shift_click_table_cell_at(other_cell, x, y);
                    self.focus = Focus::TableCell;
                    self.drag = Some(Drag {
                        target: DragTarget::TableCellSelect,
                        grab_offset: 0.0,
                    });
                    return;
                }
            }
            if !self.toolbar_area.contains(x, y) && !self.commit_table_cell() {
                return;
            }
        }
        if self.focus == Focus::CanvasText && !self.editor_area.contains(x, y) {
            self.canvas_finish_editing();
        }
        if self.focus == Focus::MindMapNode
            && !self.editor_area.contains(x, y)
            && !self.commit_active_mindmap_inline_edit()
        {
            return;
        }
        if let Some(edit) = self.title_editing.as_mut() {
            let r = self
                .doc
                .title_rect(self.editor_area, self.shell.active_scroll());
            if self.editor_area.contains(x, y) && r.contains(x, y) {
                edit.field.click(x - r.left, shift_down());
                return;
            }
            if !self.commit_title() {
                return;
            }
        }
        if self.craft.props_edit.is_some() {
            let active_rect = self
                .properties_layout()
                .and_then(|lay| lay.active_input_rect);
            if let Some(r) =
                active_rect.filter(|r| self.editor_area.contains(x, y) && r.contains(x, y))
            {
                if let Some(ed) = self.craft.props_edit.as_mut() {
                    ed.field.style = TextStyle::Tiny;
                    let prefix_w = crate::ui::properties_header::edit_chip_prefix_width(&ed.target);
                    ed.field
                        .click((x - r.left - 6.0 - prefix_w).max(0.0), shift_down());
                }
                self.sync_doc_props_editing();
                self.focus = Focus::PropertyChip;
                return;
            }
            if !self.commit_property_chip() {
                return;
            }
        }
        // 菜单打开时：点击菜单项则执行，点击外部区域仅关闭菜单并拦截此次点击（与 Radix 一致）。
        if self.overlays.menu.is_some() {
            self.menu_click(x, y);
            return;
        }
        // 查找条叠在编辑区上，先于工具栏与 chrome 命中；点在外面不关闭它
        if !self.ai.layout.messages_rect.contains(x, y) {
            self.ai_clear_text_selection();
        }
        if self.find.is_some() {
            if let Some(hit) = self.find_layout.hit(x, y) {
                self.on_find_click(hit, x);
                return;
            }
        }
        self.deactivate_linked_base_if_outside(x, y);
        // Finish unrelated inline fields before a tab-row click, as the normal
        // chrome dispatch used to do after hit testing.
        if self.nav.creating.is_some() && self.nav_layout.hit(x, y) != Some(NavHit::NewLibraryField)
        {
            self.finish_new_library();
        }
        if self.side.editing.is_some() && self.side.layout.hit(x, y) != Some(SidebarHit::Editor) {
            self.finish_sidebar_edit();
        }
        if self.focus == Focus::SidebarSearch
            && self.side.layout.hit(x, y) != Some(SidebarHit::Search)
        {
            self.focus = Focus::Main;
        }

        // Modal and floating controls above this point get the first chance to
        // handle the pointer. The tab row then owns its visible area before any
        // scrolled editor geometry can claim a clipped fragment of that row.
        let chrome = self.build_chrome();
        if self.tab_bar_click(&chrome, x, y) {
            return;
        }

        if self
            .ai
            .float
            .as_ref()
            .is_none_or(|float| !float.rect().contains(x, y))
        {
            if self.begin_scrollbar_drag(x, y) {
                return;
            }
            if !self.base_detail_open()
                && self.overlays.table_picker.is_none()
                && self.overlays.table_borders_popup.is_none()
                && self.workspace_pane_click(x, y)
            {
                return;
            }
        }
        // 覆盖层上的轨道条与原位审阅卡片自己处理点击，先于块手柄与标题区响应。
        if self.content() == MainContent::Document
            && self.active_doc_lens() == crate::ui::doc_lens::DocLens::Manuscript
        {
            if self.handle_inline_diff_click(x, y) {
                return;
            }
            if self.click_document_chunk_bar(x, y) {
                return;
            }
            if self.click_comment_bubble(x, y) {
                return;
            }
            if self.begin_editor_control_drag(x, y) {
                return;
            }
            if let Some((rect, start, empty)) =
                self.doc
                    .block_handle(self.editor_area, self.shell.active_scroll(), x, y)
            {
                if rect.contains(x, y) && self.begin_block_handle_press(start, empty, rect, x, y) {
                    return;
                }
            }
        }
        // 先处理编辑器工具栏和视图切换控件的点击，再检查外层窗口控件。
        if self.toolbar_area.contains(x, y) {
            if self.on_doc_lens_topbar_click(x, y) {
                return;
            }
            if self.content() == MainContent::Document
                && self.active_doc_lens() == crate::ui::doc_lens::DocLens::Manuscript
            {
                if let Some(hit) = self
                    .toolbar_layout()
                    .hit(x, y)
                    .filter(|&hit| self.toolbar_hit_enabled(hit))
                {
                    self.on_toolbar_click(hit);
                }
            }
            return;
        }
        if self.workflows_active() && self.workflows.view.area.contains(x, y) {
            self.workflows_click(x, y);
            return;
        }
        match chrome.hit(x, y) {
            Some(NodeKey::TitleBarBack) => self.return_from_auxiliary_page(),
            Some(NodeKey::TitleBarThemeToggle) => {
                let mode = if self.state.dark { "light" } else { "dark" };
                self.persist_chrome_setting(
                    "appearance.themeMode",
                    SettingValue::Text(mode.into()),
                );
                self.apply_setting_side_effects("appearance.themeMode");
            }
            Some(NodeKey::TitleBarAiToggle) => self.toggle_ai_panel(),
            Some(NodeKey::TitleBarNotifications) => self.toggle_notifications(),
            Some(NodeKey::TitleBarDesktop) => self.open_desktop_manager(),
            Some(NodeKey::TitleBarMarketplace) => self.open_marketplace(),
            Some(NodeKey::TitleBarTemplates) if self.commit_title() && self.commit_table_cell() => {
                self.open_auxiliary_page(WorkspaceView::Templates);
            }
            Some(NodeKey::TitleBarTemplates) => {}
            Some(NodeKey::TitleBarAutomations)
                if self.commit_title() && self.commit_table_cell() =>
            {
                self.workflows_open();
            }
            Some(NodeKey::TitleBarAutomations) => {}
            Some(NodeKey::TitleBarNewWindow) if self.commit_title() && self.commit_table_cell() => {
                self.open_new_window(None, false);
            }
            Some(NodeKey::TitleBarNewWindow) => {}
            Some(NodeKey::TitleBar) | None => {
                // 三个窗口按钮画在标题栏最右侧；WM_NCHITTEST 已经把它们放行成 HTCLIENT
                let viewport = self.renderer.viewport();
                self.caption_action = platform::caption_buttons(viewport)
                    .iter()
                    .position(|b| b.contains(x, y))
                    .map(|i| match i {
                        0 => CaptionAction::Minimize,
                        1 => CaptionAction::ToggleMaximize,
                        _ => CaptionAction::Close,
                    });
            }
            Some(NodeKey::NavigationResize) => {
                let edge = chrome.tree.rect(chrome.navigation).right;
                self.drag = Some(Drag {
                    target: DragTarget::Navigation,
                    grab_offset: x - edge,
                });
            }
            Some(NodeKey::SidebarResize) => {
                let edge = chrome.tree.rect(chrome.sidebar).right;
                self.drag = Some(Drag {
                    target: DragTarget::Sidebar,
                    grab_offset: x - edge,
                });
            }
            Some(NodeKey::RightSidebarResize) => {
                let edge = chrome.tree.rect(chrome.right_sidebar).left;
                self.drag = Some(Drag {
                    target: DragTarget::AiPanel,
                    grab_offset: x - edge,
                });
            }
            Some(NodeKey::RightSidebarToolbar) => {
                if let Some(panel) = chrome.toolbar_button_hit(&self.state, x, y) {
                    if panel == RightPanel::AgendaInspector
                        && self.state.view == WorkspaceView::Schedule
                    {
                        self.sched.view.panel_placement_override = Some(true);
                    }
                    self.set_right_panel(panel);
                }
            }
            Some(NodeKey::StatusBar) => self.on_status_click(x, y),
            Some(NodeKey::RightSidebarBody) if self.state.right_panel != RightPanel::Outline => {
                self.on_right_panel_click(x, y);
            }
            Some(NodeKey::RightSidebarBody) if self.state.right_panel == RightPanel::Outline => {
                self.on_outline_click(x, y);
            }
            Some(NodeKey::Editor) if self.content() == MainContent::Source => {
                let (area, scroll) = (self.editor_area, self.shell.active_scroll());
                if !area.contains(x, y) {
                    return;
                }
                let shift = shift_down();
                if let Some(buffer) = self.shell.active_buffer_mut() {
                    self.source.click(area, buffer, scroll, x, y, shift);
                }
                self.focus = Focus::Main;
                self.drag = Some(Drag {
                    target: DragTarget::EditorSelect,
                    grab_offset: 0.0,
                });
            }
            Some(NodeKey::Editor) if self.content() == MainContent::Document => {
                if self.doc_lens_mindmap_active() {
                    let _ = self.on_mindmap_pointer_down(x, y);
                    return;
                }
                if self.doc_lens_presentation_active() {
                    let _ = self.on_presentation_pointer_down(x, y);
                    return;
                }
                if self.outline.viewport.toggle.contains(x, y) {
                    self.toggle_file_area_outline();
                    return;
                }
                if self.outline.viewport.area.contains(x, y) {
                    self.on_outline_click(x, y);
                    return;
                }
                if let Some(hit) = self.backlinks.layout.hit(x, y) {
                    self.on_link_hit(hit);
                    return;
                }
                if self.on_linked_base_click(x, y) {
                    return;
                }
                let (area, scroll) = (self.editor_area, self.shell.active_scroll());
                let cell = self.shell.active().and_then(|t| t.buffer()).and_then(|b| {
                    self.doc
                        .table_cells(area, b.text(), scroll)
                        .into_iter()
                        .find(|c| c.rect.contains(x, y))
                });
                if !area.contains(x, y) {
                    return;
                }
                if self.doc.title_rect(area, scroll).contains(x, y) {
                    self.begin_title_edit();
                    return;
                }
                if self.handle_properties_click(x, y) {
                    return;
                }
                if let Some(cell) = cell {
                    self.begin_table_cell_at(cell, x, y);
                    if self.table_editing.is_some() {
                        self.drag = Some(Drag {
                            target: DragTarget::TableCellSelect,
                            grab_offset: 0.0,
                        });
                    }
                    return;
                }
                if !crate::ui::editor_preferences::current().live_line_source {
                    let formula = self
                        .shell
                        .active()
                        .and_then(|t| t.buffer())
                        .and_then(|b| self.doc.math_at(area, b.text(), scroll, x, y));
                    if let Some((range, tex, display)) = formula {
                        self.begin_math_edit(range, &tex, display);
                        return;
                    }
                }
                if let Some((start, toggle)) = self.doc.container_at(area, scroll, x, y) {
                    if toggle {
                        self.container_action(start, crate::ui::containers::Action::Toggle);
                    } else {
                        self.open_container_menu(start, x, y);
                    }
                    return;
                }
                // 点在渲染态的链接上：跳转，光标不动
                let link = self
                    .shell
                    .active()
                    .and_then(|t| t.buffer())
                    .and_then(|b| self.doc.link_at(area, b.text(), scroll, x, y));
                if let Some(target) = link {
                    self.open_link(&target);
                    return;
                }
                // 代码块头部的复制按钮：整段代码进剪贴板，光标不动，并触发直角「已复制」反馈
                let code_hit = self
                    .shell
                    .active()
                    .and_then(|t| t.buffer())
                    .and_then(|b| self.doc.code_copy_hit_at(area, b.text(), scroll, x, y));
                if let Some((code_start, code)) = code_hit {
                    let copied = platform::copy_to_clipboard(&code);
                    if copied {
                        self.craft.record_code_copied(code_start);
                        self.invalidate_main();
                    } else {
                        self.show_global_error_in(
                            crate::ui::notifications::Category::System,
                            mochi_i18n::text("app.common.copy_failed"),
                        );
                    }
                    return;
                }
                if let Some(hit) = self.doc.code_header_at(area, scroll, x, y) {
                    match hit {
                        code_blocks::Hit::Collapse(start) => {
                            if let Some(buffer) = self.shell.active_buffer_mut() {
                                self.doc.toggle_code(buffer, start);
                                self.after_doc_edit(false);
                            }
                            self.editor_engaged = false;
                        }
                        code_blocks::Hit::Language(start) => {
                            self.open_code_language_menu(start);
                        }
                        code_blocks::Hit::Title(start) => {
                            self.begin_code_title_edit(start, x);
                        }
                        code_blocks::Hit::Copy(_) => {}
                    }
                    return;
                }
                let progress = self
                    .shell
                    .active()
                    .and_then(|tab| tab.buffer())
                    .is_some_and(|buffer| self.doc.begin_progress_drag(area, buffer, scroll, x, y));
                if progress {
                    self.focus = Focus::Main;
                    self.drag = Some(Drag {
                        target: DragTarget::EditorProgress,
                        grab_offset: 0.0,
                    });
                    self.invalidate_main();
                    return;
                }
                let shift = shift_down();
                // 任务勾选框：仅点在方框上时切换完成态，不移动正文光标
                if !shift && self.craft.painter.is_none() {
                    if let Some(marker) = self.doc.callout_fold_at(area, scroll, x, y) {
                        let toggled = self
                            .shell
                            .active_buffer_mut()
                            .is_some_and(|buffer| DocPane::toggle_callout(buffer, marker));
                        if toggled {
                            self.focus = Focus::Main;
                            self.after_doc_edit(false);
                            return;
                        }
                    }
                    if let Some(marker) = self.doc.task_checkbox_at(area, scroll, x, y) {
                        let toggled = self
                            .shell
                            .active_buffer_mut()
                            .is_some_and(|buffer| DocPane::toggle_task(buffer, marker));
                        if toggled {
                            self.focus = Focus::Main;
                            self.after_doc_edit(false);
                            return;
                        }
                    }
                }
                self.craft.marquee_blocks.clear();
                if let Some(buffer) = self.shell.active_buffer_mut() {
                    self.doc.click(area, buffer, scroll, x, y, shift);
                }
                self.focus = Focus::Main;
                self.editor_engaged = true;
                if self.is_margin_marquee_zone(x, y) {
                    self.begin_block_marquee(x, y);
                } else {
                    self.drag = Some(Drag {
                        target: DragTarget::EditorSelect,
                        grab_offset: 0.0,
                    });
                }
                // 落点换了块就要重排（活动块露出源码）
                self.after_doc_edit(false);
            }
            Some(NodeKey::Editor) if self.content() == MainContent::Welcome => {
                self.on_welcome_click(x, y)
            }
            Some(NodeKey::Editor) if self.state.view == WorkspaceView::Graph => {
                self.on_workspace_graph_click(x, y)
            }
            Some(NodeKey::Editor) if self.state.view == WorkspaceView::Peers => {
                self.on_peers_main_click(HWND(self.hwnd_raw as *mut _), x, y)
            }
            Some(NodeKey::Sidebar) if self.state.view == WorkspaceView::Peers => {
                self.on_peers_sidebar_click(x, y)
            }
            Some(NodeKey::Editor) if self.state.view == WorkspaceView::Schedule => {
                self.on_schedule_click(x, y)
            }
            Some(NodeKey::Editor) if self.state.view == WorkspaceView::Inbox => {
                self.on_inbox_click(x, y)
            }
            Some(NodeKey::Editor) if self.state.view == WorkspaceView::Recent => {
                self.on_recent_click(x, y)
            }
            Some(NodeKey::Editor) if self.state.view == WorkspaceView::Templates => {
                self.on_templates_click(x, y)
            }
            Some(NodeKey::Editor) if self.state.view == WorkspaceView::Marketplace => {
                self.marketplace_click(x, y)
            }
            Some(NodeKey::Editor) if self.state.view == WorkspaceView::Home => {
                self.on_home_click(x, y)
            }
            Some(NodeKey::Editor) if self.state.view == WorkspaceView::Plugin => {
                if self.plugins.workspace_id() == Some("quick-navigation") {
                    self.on_quick_navigation_click(x, y)
                } else {
                    self.plugin_view_click(x, y);
                }
            }
            Some(NodeKey::Sidebar) if self.state.view == WorkspaceView::MochiAi => {
                self.on_ai_workspace_sidebar_click(x, y)
            }
            Some(NodeKey::Editor) if self.state.view == WorkspaceView::MochiAi => {
                self.on_assistant_click(HWND(self.hwnd_raw as *mut _), x, y)
            }
            Some(NodeKey::Sidebar) if self.state.view == WorkspaceView::Schedule => {
                self.on_schedule_sidebar_click(x, y)
            }
            Some(NodeKey::Editor) if self.settings_tab().is_some() => {
                self.on_settings_content_click(x, y)
            }
            Some(NodeKey::Sidebar) if self.settings_tab().is_some() => {
                self.on_settings_nav_click(x, y)
            }
            Some(NodeKey::Editor) | Some(NodeKey::Sidebar)
                if self.agent_config_section().is_some() =>
            {
                self.on_agent_config_click(x, y)
            }
            Some(NodeKey::Editor) | Some(NodeKey::Sidebar) if self.ai_memory_active() => {
                self.on_ai_memory_click(x, y)
            }
            Some(NodeKey::Editor) if self.viewer_tab().is_some() => self.on_viewer_click(x, y),
            Some(NodeKey::Sidebar) => {
                if let Some((files, heads)) = self.outline.sidebar_tabs {
                    if files.contains(x, y) {
                        self.outline.sidebar_active = false;
                        return;
                    }
                    if heads.contains(x, y) {
                        self.outline.sidebar_active = true;
                        return;
                    }
                    if self.outline.sidebar_active {
                        self.on_outline_click(x, y);
                        return;
                    }
                }
                self.on_sidebar_click(x, y);
            }
            Some(NodeKey::Navigation) => self.on_navigation_click(x, y),
            _ => {}
        }
    }

    /// Route a tab-row click before any scrolled editor hit regions can claim it.
    fn tab_bar_click(&mut self, chrome: &Chrome, x: f32, y: f32) -> bool {
        if chrome.tree.is_hidden(chrome.tab_bar) || chrome.hit(x, y) != Some(NodeKey::TabBar) {
            return false;
        }

        let rect = chrome.tree.rect(chrome.tab_bar);
        if let Some(direction) = tab_bar::navigation_hit(rect, x, y) {
            self.navigate_tab(match direction {
                tab_bar::Navigation::Back => NavigationDirection::Back,
                tab_bar::Navigation::Forward => NavigationDirection::Forward,
            });
            return true;
        }
        if tab_bar::split_button_rect(rect).contains(x, y) {
            self.open_workspace_pane_menu(self.split.layout.focused_pane, x, y);
            return true;
        }
        let new_tab = tab_bar::new_tab_button_rect(rect);
        if new_tab.contains(x, y) && !self.workspace_panes_visible() {
            self.open_new_tab_menu(new_tab);
            return true;
        }
        if self.workspace_panes_visible() {
            return true;
        }
        let (hit, _) = self.update_tab_bar_pointer_hit(rect, x, y);
        match hit {
            Some(tab_bar::Hit::Unpin(i)) => {
                self.toggle_tab_pin_and_sync(i);
                return true;
            }
            Some(tab_bar::Hit::Select(i)) => {
                self.shell.select_tab(i);
                if self.state.view.is_standalone() {
                    self.state.view = WorkspaceView::Editor;
                }
                self.remember_split_active();
                let area = tab_bar::tabs_content_area(rect);
                let layout_area = Rect::new(
                    area.left - self.tabs.scroll,
                    area.top,
                    area.right,
                    area.bottom,
                );
                let tab_rect = tab_bar::layout_with_fixed_width(
                    layout_area,
                    &self.tab_projection(),
                    self.state.compact_tab_bar,
                    self.tab_fixed_width(),
                )
                .get(i)
                .map(|tr| tr.rect);
                if let (Some(tab_id), Some(tab_rect)) =
                    (self.shell.tabs().get(i).map(|t| t.id), tab_rect)
                {
                    self.split.single_tab_drag = Some(split::SingleTabDrag {
                        index: i,
                        tab_id,
                        press_x: x,
                        press_y: y,
                        current_x: x,
                        current_y: y,
                        active: false,
                        target_slot: None,
                    });
                    self.drag = Some(Drag {
                        target: DragTarget::TabBarDrag,
                        grab_offset: x - tab_rect.left,
                    });
                }
            }
            Some(tab_bar::Hit::Close(i)) => {
                if let Some(tab_id) = self.shell.tabs().get(i).map(|tab| tab.id) {
                    self.tabs.pressed_close = Some(tab_id);
                    tab_bar::set_close_pressed(Some(i));
                }
            }
            None => {}
        }
        self.invalidate_main();
        self.sync_state();
        true
    }

    /// Complete a captured close only if the pointer is still over the same tab's close button.
    pub(super) fn finish_tab_close_press_at(&mut self, x: f32, y: f32) {
        let Some(pending_id) = self.tabs.pressed_close.take() else {
            return;
        };
        let mut changed = tab_bar::set_close_pressed(None);
        let mut closed = false;
        if !self.tab_bar_action_blocked(x, y) {
            let chrome = self.build_chrome();
            let (hit, pointer_changed) =
                self.update_tab_bar_pointer_hit(chrome.tree.rect(chrome.tab_bar), x, y);
            changed |= pointer_changed;
            if let Some(tab_bar::Hit::Close(index)) = hit {
                if self
                    .shell
                    .tabs()
                    .get(index)
                    .is_some_and(|tab| tab.id == pending_id)
                {
                    closed = self.close_tab_with_conflict_ui(index);
                }
            }
        }
        if closed {
            self.sync_state();
        }
        if changed || closed {
            self.invalidate_main();
        }
    }

    pub(super) fn tab_bar_action_blocked(&mut self, x: f32, y: f32) -> bool {
        if self.toast_overlay_blocks_pointer(x, y)
            || self.desktop_manager_captures_pointer(x, y)
            || self.has_overlay_modal()
            || self.menu_input_active()
            || self.base_detail_open()
            || self.table_editing.is_some()
            || self.title_editing.is_some()
            || self
                .ai
                .float
                .as_ref()
                .is_some_and(|float| float.rect().contains(x, y))
            || (self.workflows_active() && self.workflows.view.area.contains(x, y))
            || self.workspace_panes_visible()
        {
            return true;
        }
        let chrome = self.build_chrome();
        chrome.tree.is_hidden(chrome.tab_bar) || chrome.hit(x, y) != Some(NodeKey::TabBar)
    }

    /// 双击。`WM_LBUTTONDBLCLK` 之前系统已经发过一次 `WM_LBUTTONDOWN`，
    /// 单击该做的事（开文件、切展开）已经做完，这里只处理只有双击才做的：
    /// 侧栏拖动手柄双击复位宽度（`onDoubleClick={() => setSidebarWidth(260)}`）。
    pub fn on_double_click(&mut self, x: f32, y: f32) {
        if self.toast_overlay_blocks_pointer(x, y) {
            return;
        }
        if self.overlay_double_click(x, y) {
            return;
        }
        if self.toolbar_area.contains(x, y)
            && self.content() == MainContent::Document
            && self.active_doc_lens() == crate::ui::doc_lens::DocLens::Manuscript
            && self.toolbar_layout().hit(x, y) == Some(toolbar::Hit::FormatPainter)
        {
            self.lock_format_painter();
            return;
        }
        if self.toolbar_area.contains(x, y) {
            return;
        }
        if self.focus == Focus::CodeTitle && self.code_title_pointer(x, y, false) {
            if let Some(edit) = self.code_title_editing.as_mut() {
                edit.field.buffer.select_word();
            }
            return;
        }
        if self.focus == Focus::Math && self.math_pointer(x, y, false) {
            if let Some(edit) = self.math_editing.as_mut() {
                edit.field.buffer.select_word();
            }
            return;
        }
        if self.focus == Focus::BaseDetailBody {
            if let Some(rect) = self.base_detail_body_rect().filter(|r| r.contains(x, y)) {
                if let Some(field) = self.active_base_detail_body_field_mut() {
                    field.multiline_select(rect, x, y, false);
                    field.buffer.select_word();
                    field.sync_multiline_scroll(rect);
                }
                self.drag = None;
                return;
            }
        }
        if self.focus == Focus::BaseCell && !self.has_modal_input_scope() {
            if let Some(rect) = self.base_inline_input_rect().filter(|r| r.contains(x, y)) {
                if let Some(field) = self.active_base_inline_field_mut() {
                    field.multiline_select(rect, x, y, false);
                    field.buffer.select_word();
                    field.sync_multiline_scroll(rect);
                }
                self.drag = None;
                return;
            }
        }
        if self.focus == Focus::MindMapNode && !self.has_modal_input_scope() {
            if let Some(rect) = self
                .mindmap_inline_input_rect()
                .filter(|r| r.contains(x, y))
            {
                if let Some(field) = self.active_mindmap_inline_field_mut() {
                    field.multiline_select(rect, x, y, false);
                    field.buffer.select_word();
                    field.sync_multiline_scroll(rect);
                }
                self.drag = None;
                return;
            }
        }
        if let Some(edit) = self.table_editing.as_mut() {
            if edit.cell.rect.contains(x, y) {
                edit.field.buffer.select_word();
                self.focus = Focus::TableCell;
                self.drag = None;
                return;
            }
        }
        if self.agenda_document_double_click(x, y) {
            return;
        }
        if self.ai_scroll_enabled() {
            if let Some(surface) = self.ai_surface_at(x, y) {
                self.ai_focus_surface(surface);
            }
        }
        if self.overlays.menu.is_none()
            && self.overlays.dialog.is_none()
            && self.overlays.settings_overlay.is_none()
            && self.side.editing.is_some()
            && self.side.layout.hit(x, y) == Some(SidebarHit::Editor)
        {
            self.on_sidebar_click(x, y);
            if let Some(edit) = self.side.editing.as_mut() {
                edit.field.buffer.select_word();
            }
            return;
        }
        let desktop_capture = self.desktop_manager_captures_pointer(x, y);
        let desktop_area = self.desktop_manager_area();
        if let Some(p) = self.desktop.panel.as_mut().filter(|_| desktop_capture) {
            let layout = p.layout(desktop_area);
            p.double_click(&layout, x, y);
            return;
        }
        if self.workflows_active() && self.workflows.view.area.contains(x, y) {
            if self.workflows.view.field_rect.contains(x, y)
                && self.workflows.view.editor != Some(crate::ui::workflows::Editor::Result)
            {
                self.focus = Focus::Workflow;
                self.workflows.view.field.buffer.select_word();
            }
            return;
        }
        // 第一次点击已经滚动过。第二次点到轨道条上不能再选中覆盖层下面的
        // 词/图片，也不能重置相邻分栏。
        if self.scrollbar_hit(x, y) {
            return;
        }
        if self
            .ai
            .float
            .as_ref()
            .is_some_and(|f| f.rect().contains(x, y))
        {
            if self.ai.layout.hit(x, y) == Some(assistant::Hit::Input) {
                self.on_assistant_click(HWND(self.hwnd_raw as *mut _), x, y);
                self.ai.panel.input.buffer.select_word();
                self.drag = None;
            }
            return;
        }
        if self.ai_scroll_enabled() && self.ai.layout.hit(x, y) == Some(assistant::Hit::Input) {
            self.on_assistant_click(HWND(self.hwnd_raw as *mut _), x, y);
            self.ai.panel.input.buffer.select_word();
            self.drag = None;
            return;
        }
        if self.content() == MainContent::Document
            && self.overlays.dialog.is_none()
            && self.overlays.menu.is_none()
        {
            if let Some(start) =
                self.doc
                    .image_at(self.editor_area, self.shell.active_scroll(), x, y)
            {
                self.overlays.image_preview = self.editor_image_source(start);
                self.drag = None;
                return;
            }
        }
        if self.canvas_double_click(x, y) {
            return;
        }
        if self.mindmap_double_click(x, y) {
            return;
        }
        if self.state.view == WorkspaceView::Schedule && self.editor_area.contains(x, y) {
            if let Some(
                crate::ui::agenda::Hit::Day(date)
                | crate::ui::agenda::Hit::DayHead(date)
                | crate::ui::agenda::Hit::WeekSelectDay(date)
                | crate::ui::agenda::Hit::OpenDailyNote(date),
            ) = self.sched.layout.hit(x, y)
            {
                self.sched.view.drag = None;
                self.drag = None;
                self.open_daily_note(date);
                return;
            }
        }
        if self.try_base_double_click(x, y) {
            return;
        }
        if self.content() == MainContent::Document && self.linked_base_contains(x, y) {
            return;
        }
        if let Some(maybe_tab) = self.split_header_tab_body_at(x, y) {
            self.cancel_workspace_tab_drag();
            if let Some(tab_id) = maybe_tab.filter(|&id| id != split::AI_TAB) {
                if let Some(idx) = self.shell.tab_index_by_id(tab_id) {
                    if self.shell.promote_tab(idx) {
                        self.persist_workspace_layout();
                        self.invalidate_main();
                    }
                    if let Some(path) = self
                        .shell
                        .tabs()
                        .get(idx)
                        .and_then(|t| t.path())
                        .map(Path::to_path_buf)
                    {
                        self.reveal_path_in_file_tree(&path, true);
                    }
                }
            }
            return;
        }
        let chrome = self.build_chrome();
        match chrome.hit(x, y) {
            Some(NodeKey::TabBar) if !self.workspace_panes_visible() => {
                self.split.single_tab_drag = None;
                self.drag = None;
                let bar = chrome.tree.rect(chrome.tab_bar);
                if tab_bar::navigation_hit(bar, x, y).is_some()
                    || tab_bar::split_button_rect(bar).contains(x, y)
                    || tab_bar::new_tab_button_rect(bar).contains(x, y)
                {
                    return;
                }
                let area = tab_bar::tabs_content_area(bar);
                let hit = tab_bar::hit_scrolled_with_fixed_width(
                    area,
                    &self.tab_projection(),
                    self.state.compact_tab_bar,
                    self.tab_fixed_width(),
                    self.tabs.scroll,
                    x,
                    y,
                );
                if let Some(tab_bar::Hit::Select(idx)) = hit {
                    if self.shell.promote_tab(idx) {
                        self.persist_workspace_layout();
                        self.invalidate_main();
                    }
                    if let Some(path) = self
                        .shell
                        .tabs()
                        .get(idx)
                        .and_then(|t| t.path())
                        .map(Path::to_path_buf)
                    {
                        self.reveal_path_in_file_tree(&path, true);
                    }
                }
            }
            Some(NodeKey::SidebarResize) => {
                self.state.sidebar_width = theme::tokens().layout.sidebar_width;
                self.persist_chrome_setting(
                    "sidebar.width",
                    SettingValue::Number(f64::from(self.state.sidebar_width)),
                );
                self.drag = None;
                self.invalidate_main();
            }
            // 编辑器里双击选词。前一次单击已经把光标放好了
            Some(NodeKey::Editor) if self.editing_file() => {
                self.drag = None;
                self.focus = Focus::Main;
                self.editor_engaged = true;
                if let Some(buffer) = self.shell.active_buffer_mut() {
                    buffer.select_word();
                }
                self.after_edit(true);
            }
            _ => {}
        }
    }

    fn try_base_double_click(&mut self, x: f32, y: f32) -> bool {
        if self
            .active_base_state()
            .is_some_and(|s| s.inline_edit.is_some())
        {
            if let Some(rect) = self.base_inline_input_rect() {
                if rect.contains(x, y) {
                    if let Some(field) = self.active_base_inline_field_mut() {
                        field.multiline_select(rect, x, y, false);
                        field.buffer.select_word();
                        field.sync_multiline_scroll(rect);
                    }
                    self.drag = None;
                    return true;
                }
            }
        }
        let target_record = self.active_base_target().and_then(|(_, state, area)| {
            if state.has_popup() || state.inline_edit.is_some() {
                return None;
            }
            if let Some(record) = state.detail {
                let mut probe = state.clone();
                probe.detail = None;
                return (base_view::layout(&probe, area).hit(x, y)
                    == Some(base_view::Hit::Record(record)))
                .then_some(record);
            }
            if !area.contains(x, y) {
                return None;
            }
            match base_view::layout(state, area).hit(x, y) {
                Some(
                    base_view::Hit::BoardCard(record)
                    | base_view::Hit::Record(record)
                    | base_view::Hit::RecordSubDoc(record),
                ) => Some(record),
                Some(base_view::Hit::Cell(record, field)) if !state.editing => state
                    .table()
                    .fields
                    .get(field)
                    .is_none_or(|fld| {
                        !matches!(
                            fld.field_type,
                            mochi_core::base::FieldType::Checkbox
                                | mochi_core::base::FieldType::Progress
                                | mochi_core::base::FieldType::Url
                                | mochi_core::base::FieldType::Reference
                                | mochi_core::base::FieldType::Document
                        )
                    })
                    .then_some(record),
                _ => None,
            }
        });
        if let Some(record) = target_record {
            self.drag = None;
            if let Some(s) = self.active_base_state_mut() {
                let _ = s.end_drag();
            }
            self.open_record_sub_document(record);
            return true;
        }
        false
    }

    /// AI 开关这类画在标题栏里的自绘按钮。`WM_NCHITTEST` 要据此放行，
    /// 否则点击会被 `HTCAPTION` 吞成拖动窗口。
    pub fn hit_is_titlebar_button(&mut self, x: f32, y: f32) -> bool {
        if self.toast_overlay_blocks_pointer(x, y) {
            // Force client-area hit testing so an overlay over the title bar
            // cannot turn a toast click or details backdrop click into a drag.
            return true;
        }
        let chrome = self.build_chrome();
        self.notification_open()
            || matches!(
                chrome.hit(x, y),
                Some(
                    NodeKey::TitleBarBack
                        | NodeKey::TitleBarThemeToggle
                        | NodeKey::TitleBarAiToggle
                        | NodeKey::TitleBarNotifications
                        | NodeKey::TitleBarDesktop
                        | NodeKey::TitleBarMarketplace
                        | NodeKey::TitleBarTemplates
                        | NodeKey::TitleBarAutomations
                        | NodeKey::TitleBarNewWindow
                )
            )
    }
}

#[cfg(test)]
mod click_fix_tests {
    use super::*;

    #[test]
    fn double_click_in_dialog_field_selects_word_and_ai_float_blocks_underlying_clicks() {
        let settings = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(settings.service()).unwrap();
        app.renderer.prepare_snapshot(1200, 800, 96.0).unwrap();

        let mut field = TextField::new("");
        field.set_text("hello embedWidget world");
        app.overlays.dialog = Some(Dialog {
            title: "Edit".into(),
            description: String::new(),
            field: Some(field),
            fields: Vec::new(),
            active_field: 0,
            error: String::new(),
            note: None,
            buttons: vec![DialogButton {
                label: "OK".into(),
                kind: ButtonKind::Primary,
                action: DialogAction::Dismiss,
            }],
            dismiss: DialogAction::Dismiss,
            hover: None,
        });
        app.focus = Focus::Dialog;
        let viewport = app.renderer.viewport();
        let f_rect = app
            .overlays
            .dialog
            .as_ref()
            .unwrap()
            .field_rect(viewport)
            .unwrap();
        let f_left = app
            .overlays
            .dialog
            .as_ref()
            .unwrap()
            .field_text_left(viewport)
            .unwrap();
        let target_x = f_left + crate::ui::text::measure("hello embed", TextStyle::Body);
        let target_y = (f_rect.top + f_rect.bottom) * 0.5;
        app.on_double_click(target_x, target_y);
        let (a, b) = app
            .overlays
            .dialog
            .as_ref()
            .unwrap()
            .field
            .as_ref()
            .unwrap()
            .buffer
            .selection();
        let (lo, hi) = (a.min(b), a.max(b));
        assert_eq!(
            &app.overlays
                .dialog
                .as_ref()
                .unwrap()
                .field
                .as_ref()
                .unwrap()
                .text()[lo..hi],
            "embedWidget"
        );
        app.overlays.dialog = None;

        // Place an OCR badge directly underneath AiFloat and verify clicking inside AiFloat does NOT dismiss the badge.
        app.image_ocr.highlight = Some(super::image_ocr::ActiveOcrHighlight {
            doc_path: PathBuf::from("note.md"),
            query: "hit".into(),
            location: mochi_core::image_ocr::ImageOcrMatchLocation {
                ordinal: 1,
                note_line: 1,
                image_src: "a.png".into(),
                resolved_path: String::new(),
                is_pdf_page: false,
                boxes: Vec::new(),
            },
            pending_scroll: false,
            created_at: std::time::Instant::now(),
            badge_rect: Rect::new(800.0, 120.0, 960.0, 150.0),
        });
        app.ai.float = Some(AiFloat {
            x: 760.0,
            y: 80.0,
            w: 400.0,
            h: 560.0,
            drag: None,
        });
        app.paint(HWND::default()).unwrap();
        app.on_click(850.0, 135.0);
        assert!(
            app.image_ocr.highlight.is_some(),
            "clicking inside AiFloat must not leak to underlying OCR badge"
        );
    }
}
