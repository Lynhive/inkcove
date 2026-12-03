//! 处理鼠标移动、悬停和内容区域的指针状态。
use super::*;

impl App {
    /// Capture or focus loss must retire every pointer press without activating it.
    pub fn cancel_pointer_interactions(&mut self) -> bool {
        let mut cancelled = self.cancel_horizontal_drag()
            | self.cancel_document_pointer_edit()
            | self.cancel_editor_image_drag()
            | self.cancel_scrollbar_drag()
            | self.cancel_sidebar_tree_drag()
            | self.cancel_navigation_library_drag()
            | self.cancel_canvas_drag()
            | self.cancel_mindmap_reparent_drag()
            | self.cancel_tab_close_press()
            | self.on_control_pointer_up()
            | self.on_base_pointer_up()
            | self.on_schedule_pointer_up()
            | self.commands.pressed.take().is_some();

        cancelled |= self.cancel_workspace_pointer_drag();
        cancelled |= self.editor_pointer.select_pointer.take().is_some();
        cancelled |= self.drag.take().is_some();
        cancelled
    }

    pub fn on_pointer_leave(&mut self) -> bool {
        let code_hover_changed = self
            .window_motion
            .pointer_pos
            .and_then(|(x, y)| self.code_control_at(x, y))
            .is_some();
        let controls_changed = self.clear_control_hover() | self.on_control_pointer_up();
        let link_changed = self.clear_link_preview();
        let tab_pointer_changed = tab_bar::set_pointer_hit(None);
        let tab_close_pressed_changed = tab_bar::set_close_pressed(None);
        let schedule_pointer_changed = self.sched.view.pointer.take().is_some()
            | self.sched.view.hovered.take().is_some()
            | self.sched.view.pressed.take().is_some();
        let toast_changed = self.toast_pointer_leave();
        self.cancel_menu_hover();
        let scope_menu_changed = self.sidebar_scope_menu_open();
        if scope_menu_changed {
            self.overlays.menu = None;
        }
        let import_changed = self
            .overlays
            .global_import
            .as_mut()
            .is_some_and(|p| p.view.hover.take().is_some());
        let dialog_changed = self
            .overlays
            .dialog
            .as_mut()
            .is_some_and(Dialog::pointer_leave);
        self.window_motion.pointer_pos = None;
        let window_changed = self.window_motion.pointer(None);
        let provider_changed = self
            .prefs
            .providers
            .interaction
            .pointer(None, Self::now_ms())
            | self.cloud.hover.take().is_some();
        let notification_changed = self.notifications.title_hover.take().is_some()
            | self.notifications.view.hover.take().is_some()
            | self.notifications.view.scrollbar.hover.take().is_some();
        let mut scrollbar_changed = self.scrollbars.interaction.hover.take().is_some();
        match self.viewer_content_mut() {
            Some(viewer::Content::Base(state)) => {
                scrollbar_changed |= state.pointer_leave();
            }
            Some(viewer::Content::Canvas(state)) => {
                scrollbar_changed |= state.pointer_leave();
            }
            _ => {}
        }
        let changed =
            self.block_pointer.take().is_some() | self.workspace_graph.hover_hit.take().is_some();
        let props_changed = self.doc.set_props_hover(None);
        let resource_changed = self.on_resource_hover(f32::NEG_INFINITY, f32::NEG_INFINITY);
        let mut ai_changed = false;
        self.ai_for_each_surface(|app| {
            ai_changed |= app.ai.panel.hover_message.take().is_some()
                | app.ai.panel.hover_content.take().is_some()
                | app.ai.panel.hover_hit.take().is_some();
            app.ai.panel.hover_content_hit = false;
        });
        link_changed
            || code_hover_changed
            || controls_changed
            || scope_menu_changed
            || changed
            || props_changed
            || resource_changed
            || ai_changed
            || scrollbar_changed
            || notification_changed
            || provider_changed
            || window_changed
            || import_changed
            || dialog_changed
            || tab_pointer_changed
            || tab_close_pressed_changed
            || schedule_pointer_changed
            || toast_changed
    }

    /// 拖动中。返回是否需要重画。
    pub fn on_mouse_move(&mut self, x: f32, y: f32) -> bool {
        let scope_hover_changed = self
            .side
            .layout
            .rect_of(SidebarHit::Title)
            .is_some_and(|rect| {
                rect.contains(x, y)
                    != self
                        .window_motion
                        .pointer_pos
                        .is_some_and(|(px, py)| rect.contains(px, py))
            });
        let code_hover_changed = self
            .window_motion
            .pointer_pos
            .and_then(|(px, py)| self.code_control_at(px, py))
            != self.code_control_at(x, y);
        self.window_motion.pointer_pos = Some((x, y));
        let dialog_drag = self.top_overlay_layer() == Some(overlays::Layer::Dialog)
            && self.drag.is_some_and(|d| {
                matches!(
                    d.target,
                    DragTarget::DialogFieldSelect
                        | DragTarget::DialogFieldScrollbar
                        | DragTarget::DialogNoteScrollbar
                )
            });
        if !dialog_drag {
            if let Some(toast_changed) = self.toast_overlay_pointer(x, y) {
                return toast_changed || scope_hover_changed;
            }
        }
        let previous = self.ai_route_pointer(x, y);
        let link_changed = self.update_link_preview(x, y);
        let changed = self.on_mouse_move_routed(x, y)
            || link_changed
            || scope_hover_changed
            || code_hover_changed;
        self.ai_activate_surface(previous);
        changed
    }

    fn on_mouse_move_routed(&mut self, x: f32, y: f32) -> bool {
        if self.top_overlay_layer() == Some(overlays::Layer::Dialog) {
            if let (Some(d), Some(drag)) = (self.overlays.dialog.as_mut(), self.drag) {
                let viewport = self.renderer.viewport();
                match drag.target {
                    DragTarget::DialogFieldScrollbar => {
                        if let (Some(rect), Some(field)) =
                            (d.field_rect(viewport), d.field.as_mut())
                        {
                            let _ = field.multiline_scrollbar_drag(rect, x, y);
                        }
                        return true;
                    }
                    DragTarget::DialogNoteScrollbar => {
                        let _ = d.drag_note_scrollbar(viewport, y, drag.grab_offset);
                        return true;
                    }
                    DragTarget::DialogFieldSelect if d.is_multiline_editor() => {
                        if let (Some(rect), Some(field)) =
                            (d.field_rect(viewport), d.field.as_mut())
                        {
                            field.multiline_select(rect, x, y, true);
                        }
                        return true;
                    }
                    _ => {}
                }
            }
        }
        let window_changed = self
            .window_motion
            .pointer_target(self.window_hover_target(x, y));
        // Parent controls can schedule the first menu before any menu exists.
        // The hover controller checks the shared modal boundary itself.
        self.queue_menu_hover(x, y);
        if let Some(changed) = self.overlay_pointer_move(x, y) {
            return changed || window_changed;
        }
        if self.desktop_manager_captures_pointer(x, y) {
            let changed = self.notifications.title_hover.take().is_some();
            return self.desktop_manager_pointer(x, y) || changed;
        }
        if self
            .desktop
            .panel
            .as_mut()
            .is_some_and(|panel| panel.clear_pointer())
        {
            self.invalidate_main();
        }
        self.window_motion.pointer_pos = Some((x, y));
        if self.ai_float_drag_to(x, y) {
            return true;
        }
        let provider_hit = if self.overlays.dialog.is_none()
            && self.overlays.menu.is_none()
            && !self.notification_open()
            && self
                .settings_tab()
                .is_some_and(|(tab, section)| Self::is_provider_settings(&tab, &section))
        {
            self.prefs.provider_layout.hit(x, y)
        } else {
            None
        };
        let cloud_visible = self.overlays.dialog.is_none()
            && self.overlays.menu.is_none()
            && !self.notification_open()
            && self
                .settings_tab()
                .is_some_and(|(tab, _)| Self::is_cloud_settings(&tab));
        let cloud_changed = if cloud_visible {
            self.cloud_sync_hover(x, y)
        } else {
            self.cloud.hover.take().is_some()
        };
        let provider_changed = self
            .prefs
            .providers
            .interaction
            .pointer(provider_hit, Self::now_ms())
            | cloud_changed;
        if self.nav.library_drag.is_some() {
            self.update_navigation_library_drag(x, y);
            return true;
        }
        if self.workflows_active()
            && self.overlays.dialog.is_none()
            && self.overlays.settings_overlay.is_none()
            && (self.workflows.view.area.contains(x, y) || self.workflows.view.drag.is_some())
        {
            return self.workflows.view.motion(x, y);
        }
        if self.notification_open() {
            return self.notification_pointer(x, y) || window_changed;
        }
        let chrome = self.build_chrome();
        let hover = chrome.hit(x, y).filter(|h| {
            matches!(
                h,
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
        });
        let title_changed = self.notifications.title_hover != hover;
        self.notifications.title_hover = hover;
        let scrollbar_changed = self.scrollbar_pointer(x, y);
        if self.scrollbars.interaction.dragging() {
            return true;
        }
        self.on_content_mouse_move(x, y)
            || scrollbar_changed
            || title_changed
            || provider_changed
            || window_changed
    }

    pub(super) fn on_content_mouse_move(&mut self, x: f32, y: f32) -> bool {
        if self
            .drag
            .is_some_and(|d| d.target == DragTarget::AiInputSelect)
        {
            return self.drag_ai_input_selection(x, y);
        }
        if let Some(dialog) = self.overlays.object_picker.as_mut() {
            let layout = crate::ui::object_picker::layout(&dialog.state, self.renderer.viewport());
            if self
                .drag
                .is_some_and(|d| d.target == DragTarget::ObjectPickerQuery)
            {
                dialog.state.query.click(x - layout.query.left - 12.0, true);
                return true;
            }
            return dialog.state.hover(&layout, x, y);
        }
        if self
            .drag
            .is_some_and(|d| d.target == DragTarget::AiTextSelect)
        {
            return self.ai_update_text_selection(x, y);
        }
        if self
            .drag
            .is_some_and(|d| d.target == DragTarget::SidebarTree)
        {
            return self.update_sidebar_tree_drag(x, y);
        }
        // 即使底下有多维表格详情，模态字段的指针捕获仍然优先。
        if self.overlays.settings_overlay.is_some() {
            let prev = self.block_pointer.replace((x, y));
            let content_bar = self.settings_content_scrollbar_hotzone();
            let row_or_bar_changed = self.prefs.nav_layout.scrollbar.is_some_and(|bar| {
                bar.hotzone.contains(x, y)
                    != prev.is_some_and(|(px, py)| bar.hotzone.contains(px, py))
            }) || content_bar.is_some_and(|bar| {
                bar.contains(x, y) != prev.is_some_and(|(px, py)| bar.contains(px, py))
            }) || self.prefs.content_layout.body.contains(x, y)
                || prev.is_some_and(|(px, py)| self.prefs.content_layout.body.contains(px, py));
            return self.on_mouse_move_inner(x, y) || row_or_bar_changed;
        }
        if self.state.view == WorkspaceView::Peers
            && self.overlays.dialog.is_none()
            && self.overlays.menu.is_none()
        {
            let changed = self.on_peers_hover(x, y);
            return self.on_mouse_move_inner(x, y) || changed;
        }
        let session_hover = if self.state.view == WorkspaceView::MochiAi
            && self.overlays.dialog.is_none()
            && self.overlays.menu.is_none()
        {
            let side = &self.ai_page_controller().workspace_side;
            side.rows
                .iter()
                .find(|(r, _)| side.list.contains(x, y) && r.contains(x, y))
                .map(|(_, m)| m.id.clone())
        } else {
            None
        };
        let control_hover = if self.state.view == WorkspaceView::MochiAi
            && self.overlays.dialog.is_none()
            && self.overlays.menu.is_none()
        {
            self.ai_page_controller()
                .workspace_side
                .hit(x, y)
                .filter(|hit| {
                    matches!(
                        hit,
                        ai_workspace::Hit::AgentSourceMenu
                            | ai_workspace::Hit::ConfigureExternalPath
                            | ai_workspace::Hit::New
                            | ai_workspace::Hit::View(_)
                            | ai_workspace::Hit::SearchMode(_)
                            | ai_workspace::Hit::ProjectMenu(_)
                            | ai_workspace::Hit::OpenDocument(_)
                    )
                })
        } else {
            None
        };
        let page_ws = &mut self.ai_page_controller_mut().workspace;
        let session_changed =
            page_ws.hover != session_hover || page_ws.control_hover != control_hover;
        page_ws.control_hover = control_hover;
        page_ws.hover = session_hover;
        let resource_changed = self.on_resource_hover(x, y);
        let base_changed = self.on_base_pointer(x, y) || self.on_linked_base_pointer(x, y);
        if self.base_detail_open()
            && self.overlays.dialog.is_none()
            && self.overlays.menu.is_none()
            && self.overlays.search.is_none()
            && self.overlays.command.is_none()
        {
            return base_changed;
        }
        if matches!(self.viewer_tab(),Some((_,viewer::Content::Base(state)))if state.dragging())
            || self.linked_base_dragging()
        {
            return base_changed;
        }
        let previous = self.block_pointer.and_then(|(x, y)| {
            self.doc
                .block_handle(self.editor_area, self.shell.active_scroll(), x, y)
        });
        let old_image = self
            .block_pointer
            .and_then(|(x, y)| self.editor_image_pointer_key(x, y));
        let split_chrome = self.build_chrome();
        let split_button = tab_bar::split_button_rect(split_chrome.tree.rect(split_chrome.tab_bar));
        let new_tab_button =
            tab_bar::new_tab_button_rect(split_chrome.tree.rect(split_chrome.tab_bar));
        let split_hover_changed = self
            .block_pointer
            .is_some_and(|(px, py)| split_button.contains(px, py))
            != split_button.contains(x, y)
            || self
                .block_pointer
                .is_some_and(|(px, py)| new_tab_button.contains(px, py))
                != new_tab_button.contains(x, y);
        let navigation_area = split_chrome.tree.rect(split_chrome.tab_bar);
        let navigation_hover_changed = self
            .block_pointer
            .and_then(|(px, py)| tab_bar::navigation_hit(navigation_area, px, py))
            != tab_bar::navigation_hit(navigation_area, x, y);
        self.block_pointer = Some((x, y));
        let current = self
            .doc
            .block_handle(self.editor_area, self.shell.active_scroll(), x, y);
        let block_changed = previous != current || old_image != self.editor_image_pointer_key(x, y);
        let horizontal_changed = self.ai_scroll_pointer(x, y);
        if self.ai.panel.horizontal.dragging() || self.ai.panel.thinking_scroll.dragging() {
            return horizontal_changed;
        }
        let hover = if self.overlays.dialog.is_none()
            && self.overlays.export_form.is_none()
            && self.overlays.menu.is_none()
            && ((self.state.ai_panel_open && self.state.right_panel == RightPanel::Assistant)
                || self.state.view == WorkspaceView::MochiAi
                || self.ai.float.is_some())
        {
            self.ai.layout.message_at(self.ai.panel.scroll, x, y)
        } else {
            None
        };
        let hit_hover = if self.ai_scroll_enabled() {
            match self.ai.layout.hit(x, y) {
                Some(assistant::Hit::Messages) => self
                    .ai
                    .layout
                    .message_hit(self.ai.panel.scroll, x, y)
                    .or(Some(assistant::Hit::Messages)),
                other => other,
            }
        } else {
            None
        };
        let embed_changed = if self.ai.panel.embeds.has_pressed() {
            false
        } else {
            self.ai.panel.embeds.hover(x, y)
        };
        let hit_changed = self.ai.panel.hover_hit != hit_hover || embed_changed;
        self.ai.panel.hover_hit = hit_hover;
        let changed = self.ai.panel.hover_message != hover;
        self.ai.panel.hover_message = hover;
        let on_running_embed = self.ai.panel.embeds.target_at(x, y).is_some();
        let content = if on_running_embed {
            None
        } else {
            hover.and_then(|_| self.ai.layout.content_at(self.ai.panel.scroll, x, y, true))
        };
        let content_hit = content.is_some()
            && self.ai.layout.content_at(self.ai.panel.scroll, x, y, false) == content;
        let content_changed = self.ai.panel.hover_content != content
            || self.ai.panel.hover_content_hit != content_hit;
        self.ai.panel.hover_content = content;
        self.ai.panel.hover_content_hit = content_hit;
        let cards_changed = self.desktop_sidebar_pointer(x, y);
        self.on_mouse_move_inner(x, y)
            || cards_changed
            || changed
            || content_changed
            || horizontal_changed
            || block_changed
            || base_changed
            || resource_changed
            || session_changed
            || hit_changed
            || split_hover_changed
            || navigation_hover_changed
    }

    pub(super) fn on_mouse_move_inner(&mut self, x: f32, y: f32) -> bool {
        if let Some(changed) = self.overlay_pointer_move(x, y) {
            return changed;
        }
        let viewport = self.renderer.viewport();
        // 窗口按钮的悬停高亮
        let hover = platform::caption_buttons(viewport)
            .iter()
            .position(|b| b.contains(x, y));
        let mut changed = hover != self.caption_hover;
        let find_hover = self.find_control_hit(x, y);
        if let Some(find) = self.find.as_mut() {
            changed |= find.hover != find_hover;
            find.hover = find_hover;
        }
        changed |= self.workspace_header_pointer_move(x, y);
        let chrome = self.build_chrome();
        let right_hover = chrome.toolbar_button_hit(&self.state, x, y);
        changed |= self.state.right_toolbar_hover != right_hover;
        self.state.right_toolbar_hover = right_hover;
        let action_hover = self.side.layout.hit(x, y).filter(|hit| {
            matches!(
                hit,
                SidebarHit::Title
                    | SidebarHit::Back
                    | SidebarHit::ExpandAll
                    | SidebarHit::Refresh
                    | SidebarHit::SearchClear
            )
        });
        changed |= self.side.action_hover != action_hover;
        self.side.action_hover = action_hover;
        if matches!(self.state.view, WorkspaceView::Schedule) {
            changed |= self.agenda_hover(x, y);
        }
        if self.has_time_machine_diff() {
            changed |= self.time_machine_diff_hover(x, y);
        }
        if self.state.view == WorkspaceView::Inbox {
            let hover = self
                .views
                .inbox_layout
                .hit(x, y)
                .filter(|h| *h != views::inbox::Hit::Blank);
            changed |= hover != self.views.inbox.hover;
            self.views.inbox.hover = hover;
        }
        if self.state.view == WorkspaceView::Marketplace {
            let hover = self.marketplace.layout.hit(x, y);
            changed |= hover != self.marketplace.view.hover;
            self.marketplace.view.hover = hover;
        }
        if self.state.view == WorkspaceView::Templates {
            let hover = self
                .views
                .templates_layout
                .hit(x, y)
                .filter(|h| *h != crate::ui::templates::Hit::Blank);
            changed |= hover != self.views.templates.hover;
            self.views.templates.hover = hover;
        }
        if self.content() == MainContent::Welcome {
            changed |= self.welcome.update_hover(x, y);
        }
        if self.content() == MainContent::Home {
            changed |= self.home.set_hover(self.editor_area, x, y);
        }
        let tab_chrome = self.build_chrome();
        let (_tab_hit, tab_pointer_changed) =
            self.update_tab_bar_pointer_hit(tab_chrome.tree.rect(tab_chrome.tab_bar), x, y);
        changed |= tab_pointer_changed;
        self.caption_hover = hover;
        let hover = if self.content() == MainContent::Document {
            self.backlinks.layout.hover_at(x, y)
        } else {
            None
        };
        if hover != self.backlinks.view.hover {
            self.backlinks.view.hover = hover;
            changed = true;
        }
        // 文件树行的悬停（hover:bg-surface-muted + 子项数）
        let row_hover = match self.side.layout.hit(x, y) {
            Some(SidebarHit::Row(i)) | Some(SidebarHit::RowChevron(i)) => Some(i),
            _ => None,
        };
        if row_hover != self.side.hover {
            self.side.hover = row_hover;
            changed = true;
        }
        // 更新工具栏和视图切换控件的悬停状态。
        changed |= self.on_doc_lens_pointer_move(x, y);
        let bar_hover = if self.toolbar_area.contains(x, y)
            && self.content() == MainContent::Document
            && self.active_doc_lens() == crate::ui::doc_lens::DocLens::Manuscript
        {
            self.toolbar_layout()
                .hit(x, y)
                .filter(|&hit| self.toolbar_hit_enabled(hit))
        } else {
            None
        };
        if bar_hover != self.toolbar_hover {
            self.toolbar_hover = bar_hover;
            changed = true;
        }
        // Agent 配置页按钮悬停
        if self.agent_config_section().is_some() {
            let nav_hover = self.agent.nav_layout.hit(x, y);
            if nav_hover != self.agent.nav_hover {
                self.agent.nav_hover = nav_hover;
                changed = true;
            }
            let hover = self
                .agent
                .layout
                .hit(x, y)
                .filter(|h| *h != agent_config::Hit::Blank);
            if hover != self.agent.hover {
                self.agent.hover = hover;
                changed = true;
            }
        }
        if self.ai_memory_active() {
            let nav_hover = self.memory_page.nav_layout.hit(x, y);
            if nav_hover != self.memory_page.nav_hover {
                self.memory_page.nav_hover = nav_hover;
                changed = true;
            }
            let hover = self
                .memory_page
                .layout
                .hit(x, y)
                .filter(|h| *h != crate::ui::ai_memory::Hit::Blank);
            if hover != self.memory_page.hover {
                self.memory_page.hover = hover;
                changed = true;
            }
        }
        // 查看器按钮悬停
        if self.viewer_tab().is_some() {
            let hover = self
                .viewer_layout
                .hit(x, y)
                .filter(|h| !matches!(h, viewer::Hit::ImageCanvas | viewer::Hit::Body));
            if hover != self.viewer_hover {
                self.viewer_hover = hover;
                changed = true;
            }
            let body = self.viewer_layout.body;
            if let Some(viewer::Content::Canvas(state)) = self.viewer_content_mut() {
                changed |= state.pointer_hover(body, x, y);
            }
            changed |= self.interactive_hover(x, y);
        } else if self.content() == MainContent::Document && self.drag.is_none() {
            changed |= self.doc.embeds.hover(x, y);
        }

        if self.drag.map(|d| d.target) != Some(DragTarget::WorkspaceGraphMarquee)
            && self.workspace_graph.marquee.is_some()
        {
            self.workspace_graph.marquee = None;
            changed = true;
        }
        changed |= self.update_workspace_graph_hover(x, y);
        changed |= self.update_inline_diff_hover(x, y);
        changed |= self.update_properties_hover(x, y);
        changed |= self.update_document_header_hover(x, y);

        let Some(drag) = self.drag else {
            return changed;
        };
        let clamps = theme::tokens().clamps;
        let window_width = viewport.width();
        match drag.target {
            DragTarget::SidebarTree => return self.update_sidebar_tree_drag(x, y),
            DragTarget::EditorBlockMove => return self.update_block_handle_drag(x, y) || changed,
            DragTarget::EditorBlockMarquee => return self.update_block_marquee(x, y) || changed,
            DragTarget::ScheduleBlock => return self.schedule_drag_to(x, y) || changed,
            DragTarget::AiTextSelect => return self.ai_update_text_selection(x, y),
            DragTarget::AiInputSelect => return self.drag_ai_input_selection(x, y),
            DragTarget::TableCellSelect => return self.drag_table_cell_selection(x, y),
            DragTarget::BaseCellSelect => return self.drag_base_cell_selection(x, y),
            DragTarget::BaseDetailBodySelect => return self.drag_base_detail_body_selection(x, y),
            DragTarget::BaseGridSelect => return self.drag_base_grid_selection(x, y),
            DragTarget::MindMapNodeSelect => return self.drag_mindmap_node_selection(x, y),
            DragTarget::MindMapNodeDrag => {
                return self.update_mindmap_reparent_drag(x, y) || changed
            }
            DragTarget::CodeTitleSelect => return self.code_title_pointer(x, y, true),
            DragTarget::MathSelect => return self.math_pointer(x, y, true),
            DragTarget::EditorCode => return self.drag_code_scroll(x, drag.grab_offset),
            DragTarget::EditorProgress => {
                return self
                    .doc
                    .progress_drag
                    .as_mut()
                    .is_some_and(|drag| drag.update(x));
            }
            DragTarget::ObjectPickerQuery
            | DragTarget::DialogFieldSelect
            | DragTarget::DialogFieldScrollbar
            | DragTarget::DialogNoteScrollbar => return false,
            DragTarget::TablePickerSelect => return self.on_table_picker_move(x, y),
            DragTarget::EditorImage | DragTarget::EditorImageMove => {
                return self.drag_editor_image(x, y)
            }
            DragTarget::EditorTable => {
                if let Some((start, track, thumb_width, max)) = self.editor_pointer.table_drag {
                    self.doc.set_table_scroll(
                        start,
                        ((x - track.left - drag.grab_offset)
                            / (track.width() - thumb_width).max(1.0)
                            * max)
                            .clamp(0.0, max),
                    );
                }
                return true;
            }
            DragTarget::Split => {
                self.workspace_divider_drag(x, y, drag.grab_offset);
            }
            DragTarget::TabBarDrag => return self.update_single_tab_drag(x, y) || changed,
            DragTarget::WorkspaceTab => return self.workspace_tab_drag(x, y),
            DragTarget::Navigation => {
                self.state.navigation_width = clamps.navigation(x - drag.grab_offset);
            }
            DragTarget::SettingsNav => {
                if let Some(bar) = self.prefs.nav_layout.scrollbar {
                    let travel = (bar.track.height() - bar.thumb.height()).max(1.0);
                    let ratio = ((y - bar.track.top - drag.grab_offset) / travel).clamp(0.0, 1.0);
                    self.prefs.nav_scroll = bar.max * ratio;
                }
                return true;
            }
            DragTarget::SettingsContent => {
                self.drag_settings_content_scrollbar(y, drag.grab_offset);
                return true;
            }
            DragTarget::Sidebar => {
                let nav_right = self.nav_layout.scroll_area.right.max(0.0);
                self.state.sidebar_width =
                    (x - drag.grab_offset - nav_right).clamp(SIDEBAR_MIN, SIDEBAR_MAX);
            }
            DragTarget::AiPanel => {
                // 右侧栏靠右，宽度是「窗口右缘减去面板左缘」
                let left = x - drag.grab_offset;
                self.state.ai_panel_width = clamps.ai_panel(window_width - left, window_width);
            }
            DragTarget::ViewerPan => return self.on_viewer_pan(x, y) || changed,
            DragTarget::CanvasCard => return self.canvas_drag_to(x, y) || changed,
            DragTarget::CanvasPan => return self.canvas_pan_to(x, y) || changed,
            DragTarget::PdfAnnotation => return self.pdf_drag_to(x, y) || changed,
            DragTarget::EditorSelect => {
                return self.drag_editor_selection(x, y) || changed;
            }
            DragTarget::ProviderFieldSelect => {
                let Some(form) = self.prefs.providers.form.as_mut() else {
                    return changed;
                };
                let Some(rect) = self.prefs.provider_layout.field(form.focus) else {
                    return changed;
                };
                if form.focus == 3 {
                    form.fields[form.focus].click_masked(x - rect.left - 12.0, true);
                } else {
                    form.fields[form.focus].click(x - rect.left - 12.0, true);
                }
                return true;
            }
            DragTarget::SettingsFieldSelect => {
                let Some(edit) = self.prefs.editing.as_mut() else {
                    return changed;
                };
                let Some(rect) = self.prefs.content_layout.control_rect(edit.index) else {
                    return changed;
                };
                let left = mochi_core::app_settings::descriptors()
                    .get(edit.index)
                    .filter(|d| {
                        crate::ui::settings::is_slider_setting(&d.key) && rect.width() >= 150.0
                    })
                    .map(|_| crate::ui::settings::slider_split(rect).1.left)
                    .unwrap_or(rect.left);
                edit.field.click(x - left - 10.0, true);
                return true;
            }
            DragTarget::SettingsSlider(index) => {
                return self.apply_settings_slider(index, x, false) || changed;
            }
            DragTarget::EditorTableColumn => return self.resize_editor_table_column(x),
            DragTarget::WorkspaceGraphPan => {
                return self.update_workspace_graph_pan(x, y) || changed
            }
            DragTarget::WorkspaceGraphMarquee => {
                return self.update_workspace_graph_marquee(x, y) || changed
            }
            DragTarget::WorkspaceGraphTimeline => {
                return self.update_workspace_graph_timeline(x) || changed
            }
        }
        // 编辑器宽度变了，正文要重排
        self.invalidate_main();
        true
    }

    /// Updates tab and close-button hover independently. Re-hit after publishing the parent
    /// tab hover so a previously hidden close slot responds on the first pointer move.
    pub(super) fn update_tab_bar_pointer_hit(
        &mut self,
        bar: Rect,
        x: f32,
        y: f32,
    ) -> (Option<tab_bar::Hit>, bool) {
        let tabs = self.tab_projection();
        let area = tab_bar::tabs_content_area(bar);
        let hit_at_pointer = || {
            tab_bar::hit_scrolled_with_fixed_width(
                area,
                &tabs,
                self.state.compact_tab_bar,
                self.tab_fixed_width(),
                self.tabs.scroll,
                x,
                y,
            )
        };

        let mut changed = tab_bar::set_pointer_hit(hit_at_pointer());
        let hit = hit_at_pointer();
        changed |= tab_bar::set_pointer_hit(hit);

        let pressed = self.tabs.pressed_close.and_then(|pending_id| {
            let tab_index = self.shell.tab_index_by_id(pending_id)?;
            (hit == Some(tab_bar::Hit::Close(tab_index))).then_some(tab_index)
        });
        changed |= tab_bar::set_close_pressed(pressed);
        (hit, changed)
    }

    pub fn is_dragging(&self) -> bool {
        if self.assistant_gear_scrollbar_dragging()
            || self
                .overlays
                .menu
                .as_ref()
                .is_some_and(Menu::is_scrollbar_dragging)
            || self
                .wiki_suggestions
                .suggestion
                .as_ref()
                .is_some_and(|s| s.menu.is_scrollbar_dragging())
        {
            return true;
        }
        if self.desktop.panel.as_ref().is_some_and(|p| p.dragging()) {
            return true;
        }
        if self.nav.library_drag.is_some() {
            return true;
        }
        if self.workflows.view.drag.is_some() {
            return true;
        }
        if self.notifications.view.scrollbar.dragging() {
            return true;
        }
        self.tabs.pressed_close.is_some()
            || self.drag.is_some()
            || self.scrollbars.interaction.dragging()
            || self.ai.panel.horizontal.dragging()
            || self.ai.panel.thinking_scroll.dragging()
            || matches!(self.viewer_tab(),Some((_,viewer::Content::Base(state)))if state.dragging())
            || self.linked_base_dragging()
    }

    /// Clears the captured close gesture without changing the tab list.
    pub fn cancel_tab_close_press(&mut self) -> bool {
        let pending = self.tabs.pressed_close.take().is_some();
        pending | tab_bar::set_close_pressed(None)
    }

    /// 鼠标抬起时再采样一次坐标。Windows 在拖动很快、或刚越过窗口边界后松开时，
    /// 不保证会在 `WM_LBUTTONUP` 前再发一条 `WM_MOUSEMOVE`；如果只依赖 move 事件，
    /// 文件夹会被误判成普通单击而折叠。
    pub fn end_drag_at(&mut self, x: f32, y: f32) {
        if self
            .drag
            .is_some_and(|drag| drag.target == DragTarget::EditorProgress)
        {
            if let Some(mut progress) = self.doc.progress_drag.take() {
                progress.update(x);
                let scroll = self.shell.active_scroll();
                if self
                    .shell
                    .active_buffer_mut()
                    .is_some_and(|buffer| progress.apply(buffer))
                {
                    self.after_doc_edit(false);
                    self.shell
                        .set_active_scroll(scroll.min(self.doc.max_scroll(self.editor_area)));
                }
                self.invalidate_main();
            }
            self.end_drag();
            return;
        }
        if self.toast_overlay_blocks_pointer(x, y) {
            if self.workspace_graph.marquee.is_some() {
                self.finish_workspace_graph_marquee();
            }
            self.end_drag();
            return;
        }
        if self.move_assistant_gear_scrollbar(x, y) {
            self.end_assistant_gear_scrollbar_drag();
            return;
        }
        if self.tabs.pressed_close.is_some() {
            self.finish_tab_close_press_at(x, y);
            return;
        }
        if self
            .drag
            .is_some_and(|d| d.target == DragTarget::TablePickerSelect)
        {
            self.on_table_picker_up(x, y);
            self.drag = None;
            return;
        }
        if self
            .drag
            .is_some_and(|d| d.target == DragTarget::TabBarDrag)
        {
            self.finish_single_tab_drag(x, y);
            self.drag = None;
            return;
        }
        if self.finish_workspace_tab_drag(x, y) {
            self.drag = None;
            return;
        }
        if let Some(menu) = self.overlays.menu.as_mut() {
            if menu.is_scrollbar_dragging() {
                menu.pointer_move(x, y);
                menu.end_scrollbar_drag();
                return;
            }
        }
        if let Some(suggestion) = self.wiki_suggestions.suggestion.as_mut() {
            if suggestion.menu.is_scrollbar_dragging() {
                suggestion.menu.pointer_move(x, y);
                suggestion.menu.end_scrollbar_drag();
                return;
            }
        }
        if self.desktop_manager_captures_pointer(x, y) {
            self.desktop_manager_pointer(x, y);
            if let Some(p) = self.desktop.panel.as_mut() {
                p.pointer_up();
            }
            self.desktop_sync_live_preview();
            return;
        }
        if self.nav.library_drag.is_some() {
            self.finish_navigation_library_drag(x, y);
            return;
        }
        if self.workflows.view.drag.is_some() {
            self.workflows.view.motion(x, y);
            self.workflows.view.release(x, y);
            return;
        }
        if self.notification_open() {
            self.notification_pointer(x, y);
            self.notifications.view.scrollbar.end();
            return;
        }
        self.scrollbar_pointer(x, y);
        if let Some(drag) = self.drag {
            match drag.target {
                DragTarget::EditorCode => {
                    self.drag_code_scroll(x, drag.grab_offset);
                }
                DragTarget::EditorSelect => {
                    self.drag_editor_selection(x, y);
                    self.apply_active_format_painter_if_armed();
                }
                DragTarget::EditorBlockMove => {
                    self.drag = None;
                    self.finish_block_handle_drag(x, y);
                    return;
                }
                DragTarget::EditorBlockMarquee => {
                    self.drag = None;
                    self.finish_block_marquee(x, y);
                    return;
                }
                DragTarget::TableCellSelect => {
                    self.drag_table_cell_selection(x, y);
                }
                DragTarget::MindMapNodeSelect => {
                    self.drag_mindmap_node_selection(x, y);
                }
                DragTarget::MindMapNodeDrag => {
                    self.update_mindmap_reparent_drag(x, y);
                }
                DragTarget::CodeTitleSelect => {
                    self.code_title_pointer(x, y, true);
                }
                DragTarget::MathSelect => {
                    self.math_pointer(x, y, true);
                }
                DragTarget::AiInputSelect => {
                    self.drag_ai_input_selection(x, y);
                }
                DragTarget::EditorImage | DragTarget::EditorImageMove => {
                    self.drag_editor_image(x, y);
                }
                DragTarget::SettingsNav => {
                    if let Some(bar) = self.prefs.nav_layout.scrollbar {
                        let travel = (bar.track.height() - bar.thumb.height()).max(1.0);
                        let ratio =
                            ((y - bar.track.top - drag.grab_offset) / travel).clamp(0.0, 1.0);
                        self.prefs.nav_scroll = bar.max * ratio;
                    }
                }
                DragTarget::SettingsContent => {
                    self.drag_settings_content_scrollbar(y, drag.grab_offset);
                }
                _ => {}
            }
        }
        if self
            .drag
            .is_some_and(|d| matches!(d.target, DragTarget::CanvasCard | DragTarget::CanvasPan))
        {
            self.canvas_drag_to(x, y);
        }
        if matches!(self.viewer_tab(),Some((_,viewer::Content::Base(state)))if state.dragging()) {
            self.on_base_pointer(x, y);
        }
        if self.linked_base_dragging() {
            self.on_linked_base_pointer(x, y);
        }
        if self
            .drag
            .is_some_and(|d| d.target == DragTarget::SidebarTree)
        {
            self.update_sidebar_tree_drag(x, y);
        }
        if self.drag.is_some_and(|d| d.target == DragTarget::ViewerPan) {
            self.interactive_release(Some((x, y)));
        }
        if self
            .drag
            .is_some_and(|d| d.target == DragTarget::WorkspaceGraphPan)
        {
            self.update_workspace_graph_pan(x, y);
            self.finish_workspace_graph_pan(x, y);
        }
        if self
            .drag
            .is_some_and(|d| d.target == DragTarget::WorkspaceGraphTimeline)
        {
            self.update_workspace_graph_timeline(x);
        }
        if self
            .drag
            .is_some_and(|d| d.target == DragTarget::WorkspaceGraphMarquee)
            || self.workspace_graph.marquee.is_some()
        {
            self.update_workspace_graph_marquee(x, y);
            self.finish_workspace_graph_marquee();
        }
        self.end_drag();
    }

    pub fn end_drag(&mut self) {
        self.cancel_document_pointer_edit();
        self.end_assistant_gear_scrollbar_drag();
        self.cancel_tab_close_press();
        if self
            .drag
            .is_some_and(|d| d.target == DragTarget::TabBarDrag)
        {
            self.split.single_tab_drag = None;
            self.invalidate_main();
        }
        if self
            .drag
            .is_some_and(|d| d.target == DragTarget::WorkspaceTab)
        {
            self.cancel_workspace_tab_drag();
        }
        if let Some(menu) = self.overlays.menu.as_mut() {
            menu.end_scrollbar_drag();
        }
        if let Some(suggestion) = self.wiki_suggestions.suggestion.as_mut() {
            suggestion.menu.end_scrollbar_drag();
        }
        if let Some(p) = self
            .desktop
            .panel
            .as_mut()
            .filter(|_| self.overlays.object_picker.is_none())
        {
            p.pointer_up();
        }
        if self.cancel_navigation_library_drag() {
            return;
        }
        self.workflows.view.drag = None;
        self.notifications.view.scrollbar.end();
        self.scrollbars.interaction.end();
        if self
            .drag
            .is_some_and(|d| d.target == DragTarget::SidebarTree)
        {
            self.finish_sidebar_tree_drag();
            self.drag = None;
            return;
        }
        if self
            .drag
            .is_some_and(|d| d.target == DragTarget::AiTextSelect)
        {
            self.ai_end_text_selection();
        }
        if self
            .drag
            .is_some_and(|d| d.target == DragTarget::ScheduleBlock)
        {
            self.drag = None;
            self.finish_schedule_drag();
            return;
        }
        if self.drag.map(|drag| drag.target) == Some(DragTarget::Split) {
            self.persist_workspace_layout();
        }
        let geometry = match self.drag.map(|drag| drag.target) {
            Some(DragTarget::Split) => Some((
                "editorLayout.splitRatio",
                (f64::from(self.split.ratio) * 1000.0).round() / 1000.0,
            )),
            Some(DragTarget::Navigation) => Some((
                "navigation.width",
                f64::from(self.state.navigation_width.round()),
            )),
            Some(DragTarget::Sidebar) => {
                Some(("sidebar.width", f64::from(self.state.sidebar_width.round())))
            }
            Some(DragTarget::AiPanel) => Some((
                "editorLayout.aiPanelWidth",
                f64::from(self.state.ai_panel_width.round()),
            )),
            _ => None,
        };
        if let Some((key, value)) = geometry {
            self.persist_chrome_setting(key, SettingValue::Number(value));
        }
        let (base_saved, deferred_board_click) =
            if let Some(viewer::Content::Base(state)) = self.viewer_content_mut() {
                (state.end_drag(), state.take_deferred_board_click())
            } else {
                (false, None)
            };
        if base_saved {
            let mut synced_folder = false;
            if let Some((path, _)) = self.viewer_tab() {
                let path = path.to_path_buf();
                synced_folder = self.sync_folder_base_mutations(&path);
                self.sync_linked_bases_from_open_tab(&path);
            }
            if !synced_folder {
                self.schedule_autosave();
            }
        }
        let linked_deferred_click = self.end_linked_base_drag();
        let deferred_board_click = deferred_board_click.or(linked_deferred_click);
        self.finish_document_pointer_drag();
        self.ai.panel.horizontal.end_drag();
        self.ai.panel.thinking_scroll.end_drag();
        if self.drag.map(|d| d.target) == Some(DragTarget::PdfAnnotation) {
            let completed = match self.viewer_content_mut() {
                Some(viewer::Content::Pdf(s)) => s.annotations.finish(),
                _ => None,
            };
            if let (Some(a), Some((path, viewer::Content::Pdf(s)))) = (completed, self.viewer_tab())
            {
                let path = path.to_path_buf();
                let mut items = s.annotations.items.clone();
                let id = a.id.clone();
                items.push(a);
                if self.pdf_save_annotations(&path, items) {
                    if let Some(viewer::Content::Pdf(s)) = self.viewer_content_mut() {
                        s.annotations.selected = Some(id);
                    }
                }
            }
        }
        if self.drag.map(|d| d.target) == Some(DragTarget::MindMapNodeDrag) {
            self.finish_mindmap_reparent_drag();
        }
        if self.drag.map(|d| d.target) == Some(DragTarget::ViewerPan) {
            self.interactive_release(None);
            if let Some(state) = self.active_mindmap_state_mut() {
                state.dragging = None;
            }
            if let Some(viewer::Content::Image(s)) = self.viewer_content_mut() {
                s.dragging = None;
            }
        }
        if self
            .drag
            .is_some_and(|d| matches!(d.target, DragTarget::CanvasCard | DragTarget::CanvasPan))
        {
            self.canvas_release();
        }
        if let Some(DragTarget::SettingsSlider(index)) = self.drag.map(|d| d.target) {
            if let Some(d) = mochi_core::app_settings::descriptors().get(index) {
                let _ = self.app_settings.flush();
                self.apply_setting_side_effects(&d.key);
            }
        }
        if self.workspace_graph.marquee.take().is_some() {
            self.invalidate_main();
        }
        if let Some(d) = self.overlays.dialog.as_mut() {
            d.end_scrollbar_drag();
        }
        self.workspace_graph.pan_press = None;
        self.drag = None;
        if let Some((hit, x, y)) = deferred_board_click {
            self.on_base_click_at(hit, x, y);
            self.drag = None;
        }
        self.ai_float_end_drag();
    }

    pub(super) fn open_mount_menu_hover_hit(&self) -> Option<assistant::Hit> {
        let menu = self.overlays.menu.as_ref()?;
        for item in &menu.items {
            match &item.action {
                MenuAction::MountAiMessage(sid, mid, _)
                | MenuAction::PickAiMessageDocuments(sid, mid) => {
                    return self
                        .ai
                        .layout
                        .messages
                        .iter()
                        .position(|m| {
                            m.action_target
                                .as_ref()
                                .is_some_and(|(s, id)| s == sid && id == mid)
                        })
                        .map(|i| assistant::Hit::Message(i, assistant::MessageAction::Mount));
                }
                MenuAction::MountAiSession(_) | MenuAction::PickAiMountDocument => {
                    return Some(assistant::Hit::MountSession);
                }
                _ => {}
            }
        }
        None
    }

    pub(super) fn settings_content_scrollbar_hotzone(&self) -> Option<Rect> {
        let (tab, section) = self.settings_tab()?;
        let zone = if Self::is_cloud_settings(&tab) {
            self.cloud.layout.scrollbar_hotzone()
        } else if Self::is_provider_settings(&tab, &section) {
            self.prefs.provider_layout.scrollbar_hotzone()
        } else {
            self.prefs.content_layout.scrollbar_hotzone()
        };
        (!zone.is_empty()).then_some(zone)
    }

    pub(super) fn drag_settings_content_scrollbar(&mut self, y: f32, grab_offset: f32) {
        let Some((tab, section)) = self.settings_tab() else {
            return;
        };
        if Self::is_cloud_settings(&tab) {
            let lay = &self.cloud.layout;
            self.cloud.scroll = settings::scrollbar_scroll_from_pointer(
                lay.scrollbar_track,
                lay.scrollbar_thumb,
                lay.max_scroll(),
                y,
                grab_offset,
            );
        } else if Self::is_provider_settings(&tab, &section) {
            let lay = &self.prefs.provider_layout;
            self.prefs.providers.scroll = settings::scrollbar_scroll_from_pointer(
                lay.scrollbar_track,
                lay.scrollbar_thumb,
                lay.max_scroll(),
                y,
                grab_offset,
            );
        } else {
            let lay = &self.prefs.content_layout;
            self.prefs.scroll = settings::scrollbar_scroll_from_pointer(
                lay.scrollbar_track,
                lay.scrollbar_thumb,
                lay.max_scroll(),
                y,
                grab_offset,
            );
            self.sync_settings_section();
        }
    }

    pub(super) fn finish_single_tab_drag(&mut self, x: f32, y: f32) {
        let _ = self.update_single_tab_drag(x, y);
        let Some(drag_state) = self.split.single_tab_drag.take() else {
            return;
        };
        if drag_state.active {
            if self.try_drop_dragged_tab_across_windows(drag_state.tab_id, x, y) {
                self.invalidate_main();
                return;
            }
            if let (Some(from), Some(slot)) = (
                self.shell.tab_index_by_id(drag_state.tab_id),
                drag_state.target_slot,
            ) {
                let target_idx = if slot > from { slot - 1 } else { slot };
                if self.shell.move_tab(from, target_idx) {
                    self.reconcile_split();
                    self.persist_workspace_layout();
                    self.sync_state();
                }
            }
            self.invalidate_main();
        }
    }

    pub(super) fn update_single_tab_drag(&mut self, x: f32, y: f32) -> bool {
        let Some(mut drag_state) = self.split.single_tab_drag else {
            return false;
        };
        let Some(current_idx) = self.shell.tab_index_by_id(drag_state.tab_id) else {
            self.split.single_tab_drag = None;
            if self
                .drag
                .is_some_and(|d| d.target == DragTarget::TabBarDrag)
            {
                self.drag = None;
            }
            self.invalidate_main();
            return true;
        };
        drag_state.index = current_idx;
        drag_state.current_x = x;
        drag_state.current_y = y;
        if !drag_state.active && (x - drag_state.press_x).hypot(y - drag_state.press_y) >= 6.0 {
            drag_state.active = true;
        }
        if !drag_state.active {
            self.split.single_tab_drag = Some(drag_state);
            return false;
        }
        let chrome = self.build_chrome();
        let full_area = chrome.tree.rect(chrome.tab_bar);
        let vertical_escape = (y - full_area.bottom).max(full_area.top - y);
        if vertical_escape > 48.0 {
            drag_state.target_slot = None;
            self.split.single_tab_drag = Some(drag_state);
            self.invalidate_main();
            return true;
        }
        let area = tab_bar::tabs_content_area(full_area);
        let tabs = self.tab_projection();
        let compact = self.state.compact_tab_bar;
        let fixed_width = self.tab_fixed_width();
        if !area.is_empty() && !tabs.is_empty() {
            let max_scroll =
                tab_bar::max_scroll_with_fixed_width(area, &tabs, compact, fixed_width);
            let edge = 28.0_f32.min(area.width() * 0.25).max(1.0);
            if x < area.left + edge {
                let factor = ((area.left + edge - x) / edge).clamp(0.15, 2.0);
                self.tabs.scroll = (self.tabs.scroll - 14.0 * factor).clamp(0.0, max_scroll);
            } else if x > area.right - edge {
                let factor = ((x - (area.right - edge)) / edge).clamp(0.15, 2.0);
                self.tabs.scroll = (self.tabs.scroll + 14.0 * factor).clamp(0.0, max_scroll);
            }
            let layout_area = Rect::new(
                area.left - self.tabs.scroll,
                area.top,
                area.right,
                area.bottom,
            );
            let rects = tab_bar::layout_with_fixed_width(layout_area, &tabs, compact, fixed_width);
            let mut raw_slot = 0usize;
            for tr in &rects {
                let mid = (tr.rect.left + tr.rect.right) * 0.5;
                if x >= mid {
                    raw_slot = tr.index + 1;
                } else {
                    break;
                }
            }
            let pinned_count = tabs.iter().filter(|t| t.pinned).count();
            let is_pinned = tabs.get(current_idx).is_some_and(|t| t.pinned);
            let clamped_slot = if is_pinned {
                raw_slot.clamp(0, pinned_count)
            } else {
                raw_slot.clamp(pinned_count, tabs.len())
            };
            drag_state.target_slot = Some(clamped_slot);
        }
        self.split.single_tab_drag = Some(drag_state);
        self.invalidate_main();
        true
    }
}
