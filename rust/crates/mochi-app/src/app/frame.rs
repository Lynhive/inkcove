//! 绘制应用主界面，并协调焦点、输入活动和光标刷新。
use super::*;

impl App {
    pub fn paint(&mut self, hwnd: HWND) -> Result<()> {
        if !hwnd.is_invalid()
            // SAFETY: 只读查询系统前台或活动窗口句柄，无悬垂指针风险。
            && unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() } == hwnd
        {
            self.acknowledge_visible_documents();
        }
        crate::ui::settings_values::set_installed_packs(self.installed_packs());
        self.poll_object_picker();
        self.inbox_poll_ai_triage();
        self.console_poll_jobs();
        self.plugin_observe();
        // 回复中的知识库图片只能从当前工作区读取。
        crate::ui::ai_markdown::set_workspace_root(
            self.shell
                .workspace()
                .map(|workspace| workspace.root.clone()),
        );
        self.ai_for_each_surface(|app| {
            app.sync_ai_composer_popup_hover();
            app.desktop_agent_requests();
            app.console_agent_requests(hwnd);
        });
        self.sync_input_scopes();
        self.window_motion.sync(
            [
                self.overlays.settings_overlay.is_some(),
                self.overlays.object_picker.is_some(),
                false,
                self.overlays.mapped_folder.is_some(),
                self.overlays.dialog.is_some(),
                self.overlays.export_form.is_some(),
                self.notification_open(),
                self.overlays.template_picker.is_some() || self.overlays.global_import.is_some(),
            ],
            !hwnd.is_invalid()
                && !self.window_motion.keyboard
                && platform::client_area_animations_enabled(),
        );
        if self.sync_document_format_changes() {
            self.sync_state();
        }
        self.sync_tree_style_remaps();
        if self.settings_tab().is_some() {
            self.seed_context_menu_catalog();
        }
        if self.state.view == WorkspaceView::QuickNote && !self.ensure_quick_note_tab() {
            self.state.view = WorkspaceView::Editor;
        }
        if self.overlays.object_picker.is_none()
            && self.overlays.global_import.is_none()
            && self.overlays.dialog.is_none()
            && self.title_editing.is_none()
            && self.code_title_editing.is_none()
            && self.commands.review.is_none()
        {
            let mut requested = None;
            self.ai_for_each_surface(|app| {
                if let Some(path) = app
                    .ai
                    .host
                    .as_ref()
                    .and_then(|h| h.take_knowledge_request())
                {
                    requested = Some(path);
                }
            });
            if let Some(path) = requested {
                let index = self.shell.workspace().and_then(|w| {
                    w.libraries.iter().position(|l| {
                        mochi_core::paths::to_forward_slashes(&l.path)
                            .eq_ignore_ascii_case(&mochi_core::paths::forward_slash_path(&path))
                    })
                });
                if let Some(index) = index {
                    self.shell.select_library(index);
                    self.state.view = WorkspaceView::Editor;
                    self.sync_state();
                }
            }
        }
        if self.overlays.object_picker.is_none()
            && self.overlays.global_import.is_none()
            && self.overlays.dialog.is_none()
            && self.title_editing.is_none()
            && self.code_title_editing.is_none()
            && self.commands.review.is_none()
        {
            let mut requested = None;
            self.ai_for_each_surface(|app| {
                if let Some(tab) = app.ai.host.as_ref().and_then(|h| h.take_settings_request()) {
                    requested = Some(tab);
                }
            });
            if let Some(tab) = requested {
                self.open_settings(&tab);
            }
        }
        // 首帧也必须先有真实 DIP 视口；离屏验收已有目标，不会创建窗口。
        self.renderer.ensure_target(hwnd)?;
        let ai_surface = self.ai_begin_surface_frame();
        let chrome = self.build_chrome();
        let palette = theme::configured_palette(self.state.dark);

        self.list.clear();
        chrome.paint(&self.state, &mut self.list);
        self.paint_navigation(&chrome, &palette);
        self.paint_tab_bar(&chrome, &palette);
        // SAFETY: 只读查询窗口状态，Win32 对任意句柄值安全返回布尔结果。
        self.paint_caption_buttons(&palette, unsafe { IsZoomed(hwnd).as_bool() });
        self.paint_main(&chrome, &palette);
        let clip_pane = self.workspace_panes_visible();
        if clip_pane {
            self.list.push_clip(self.workspace_focused_rect());
        }
        self.paint_editor_comments(&palette);
        self.paint_editor_controls(&palette);
        self.paint_editor_craft_overlays(&palette);
        self.paint_script_buttons(&palette);
        self.paint_document_stream(&palette);
        if clip_pane {
            self.list.pop_clip();
        }
        if self.content() == MainContent::Document
            && self.overlays.dialog.is_none()
            && self.overlays.menu.is_none()
        {
            if let Some((x, y)) = self.block_pointer {
                if let Some((rect, _, empty)) =
                    self.doc
                        .block_handle(self.editor_area, self.shell.active_scroll(), x, y)
                {
                    self.list.rect(rect, palette.surface);
                    self.list.rounded_border(rect, 0.0, palette.border);
                    self.list.icon_centered(
                        rect,
                        if empty {
                            Icon::PLUS
                        } else {
                            Icon::GRIP_VERTICAL
                        },
                        16.0_f32.min(rect.width()),
                        palette.muted,
                    );
                }
            }
        }
        self.paint_sidebar(&chrome, &palette);
        self.paint_right_sidebar(&chrome, &palette);
        self.paint_scrollbars(&palette);
        if self.has_time_machine_diff() {
            self.list.clear_carets();
            self.paint_time_machine_diff(chrome.tree.rect(chrome.editor), &palette);
        }
        self.paint_status(&chrome, &palette);
        self.collect_toast_feedback();
        self.paint_notification_chrome(&chrome, &palette);
        let split_button = tab_bar::split_button_rect(chrome.tree.rect(chrome.tab_bar));
        if !chrome.tree.is_hidden(chrome.tab_bar)
            && self
                .block_pointer
                .is_some_and(|(x, y)| split_button.contains(x, y))
            && self.overlays.menu.is_none()
            && self.overlays.dialog.is_none()
        {
            let tip = Rect::from_size(
                (split_button.right - 156.0).max(0.0),
                split_button.bottom + 6.0,
                156.0,
                30.0,
            );
            self.list.rounded_rect(tip, 5.0, palette.surface);
            let label = mochi_i18n::text("app.frame.split_and_manage_panes");
            self.list.text_aligned(
                tip,
                label,
                TextStyle::Caption,
                palette.foreground,
                Align::Center,
            );
        }
        let new_tab_button = tab_bar::new_tab_button_rect(chrome.tree.rect(chrome.tab_bar));
        if !chrome.tree.is_hidden(chrome.tab_bar)
            && !self.workspace_panes_visible()
            && self
                .block_pointer
                .is_some_and(|(x, y)| new_tab_button.contains(x, y))
            && self.overlays.menu.is_none()
            && self.overlays.dialog.is_none()
        {
            let label = mochi_i18n::text("app.tabs.new_tab_tooltip");
            let width = crate::ui::text::measure(label, TextStyle::Caption) + 24.0;
            let tip = Rect::from_size(
                (new_tab_button.right - width).max(0.0),
                new_tab_button.bottom + 6.0,
                width,
                30.0,
            );
            self.list.rounded_rect(tip, 5.0, palette.surface);
            self.list.text_aligned(
                tip,
                label,
                TextStyle::Caption,
                palette.foreground,
                Align::Center,
            );
        }
        if self.overlays.menu.is_none()
            && self.overlays.dialog.is_none()
            && !self.is_dragging()
            && self.overlays.settings_overlay.is_none()
            && self.overlays.search.is_none()
            && self.overlays.command.is_none()
            && !self.notification_open()
            && self.overlays.object_picker.is_none()
            && self.overlays.template_picker.is_none()
            && self.overlays.global_import.is_none()
            && self.overlays.export_form.is_none()
            && self.overlays.image_preview.is_none()
            && !self.base_detail_open()
        {
            if let Some((px, py)) = self.block_pointer {
                let hovered_tab = if self.workspace_panes_visible() {
                    self.hovered_workspace_tab_rect(px, py)
                        .and_then(|(rect, tab_id)| {
                            if tab_id == split::AI_TAB {
                                Some((rect, mochi_i18n::text("app.tab.ai_assistant").to_owned()))
                            } else {
                                self.shell
                                    .tab_index_by_id(tab_id)
                                    .and_then(|i| self.shell.tabs().get(i))
                                    .map(|tab| (rect, Self::tab_hover_tooltip_text(tab)))
                            }
                        })
                } else if !chrome.tree.is_hidden(chrome.tab_bar) {
                    let bar = chrome.tree.rect(chrome.tab_bar);
                    let content_area = tab_bar::tabs_content_area(bar);
                    if content_area.contains(px, py) {
                        let tabs = self.tab_projection();
                        let fixed_width = self.tab_fixed_width();
                        let layout_area = Rect::new(
                            content_area.left - self.tabs.scroll,
                            content_area.top,
                            content_area.right,
                            content_area.bottom,
                        );
                        tab_bar::layout_with_fixed_width(
                            layout_area,
                            &tabs,
                            self.state.compact_tab_bar,
                            fixed_width,
                        )
                        .into_iter()
                        .find(|tr| tr.rect.contains(px, py))
                        .and_then(|tr| {
                            let anchor = tr.rect.intersect(&content_area);
                            self.shell
                                .tabs()
                                .get(tr.index)
                                .map(|tab| (anchor, Self::tab_hover_tooltip_text(tab)))
                        })
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Some((tab_rect, full_name)) = hovered_tab {
                    toolbar::paint_tooltip(
                        &mut self.list,
                        self.renderer.viewport(),
                        tab_rect,
                        &full_name,
                        &palette,
                    );
                }
            }
        }
        if matches!(self.content(), MainContent::Document | MainContent::Source)
            && self.overlays.menu.is_none()
            && self.overlays.dialog.is_none()
            && self.overlays.table_picker.is_none()
            && self.overlays.table_borders_popup.is_none()
            && self.overlays.settings_overlay.is_none()
        {
            if let Some(hit) = self.toolbar_hover {
                if let Some(anchor) = self.toolbar_layout().rect_of(hit) {
                    toolbar::paint_tooltip(
                        &mut self.list,
                        self.renderer.viewport(),
                        anchor,
                        toolbar::tooltip(hit),
                        &palette,
                    );
                }
            } else if self.doc_lenses.more_hover {
                let anchor = self.current_doc_lens_more_rect();
                if !anchor.is_empty() {
                    toolbar::paint_tooltip(
                        &mut self.list,
                        self.renderer.viewport(),
                        anchor,
                        toolbar::tooltip(toolbar::Hit::More),
                        &palette,
                    );
                }
            }
        }
        // Wallpaper only affects workspace surfaces; modal and menu surfaces stay opaque.
        let viewport = self.renderer.viewport();
        if crate::ui::settings_values::boolean("background.enabled", false) {
            if let Some((src, size)) = &self.background {
                crate::ui::background::apply(&mut self.list, src, *size, viewport, &palette);
            }
        }
        self.paint_base_modal(&palette);
        self.paint_overlay_range(overlays::Layer::Automation, overlays::Layer::Wiki, &palette);
        if self.ai_companion_float().is_some()
            && matches!(self.focus, Focus::AiInput | Focus::AiMessageQuery)
        {
            self.list.clear_carets();
        }
        self.paint_ai_float(&palette);
        self.paint_overlay_range(
            overlays::Layer::Settings,
            overlays::Layer::Settings,
            &palette,
        );
        if self.state.view == WorkspaceView::Schedule && !self.agenda_read_popup_active() {
            self.agenda_mode_tooltip(&palette);
        }
        self.paint_overlay_range(
            overlays::Layer::Menu,
            overlays::Layer::TemplatePicker,
            &palette,
        );
        // 裁剪栈必须成对出入，否则裁剪区域会泄漏到后续绘制。
        // debug 档直接崩在这里，比让它悄悄画错好。
        debug_assert!(self.list.finish().is_ok(), "裁剪栈没配平");

        self.paint_resource_detail(&palette);
        self.paint_plugin_status_tooltip(&palette);
        let preview_surface = self.ai_current_surface();
        if let Some((x, y)) = self.window_motion.pointer_pos {
            self.ai_route_pointer(x, y);
        }
        self.paint_link_preview(&palette);
        self.ai_activate_surface(preview_surface);
        self.paint_overlay_range(
            overlays::Layer::CommandReview,
            overlays::Layer::Import,
            &palette,
        );
        // 全局卡片和全文详情位于每一种编辑弹窗、选择器及导入面板之上。
        // 新提示可能在指针未移动时出现，也要立即暂停悬停中的消失计时。
        if let Some((x, y)) = self.window_motion.pointer_pos {
            let _ = self.toast_overlay_pointer(x, y);
        }
        let notice_area = self.toast_area_for_chrome(&chrome);
        if self
            .status_bar
            .details
            .as_ref()
            .is_none_or(|details| details.message != self.status_bar.toast.message)
        {
            self.status_bar
                .toast
                .paint(&mut self.list, notice_area, Self::now_ms(), &palette);
        }
        if let Some(details) = self.status_bar.details.as_mut() {
            self.list.clear_carets();
            details.paint(&mut self.list, viewport, &palette);
        }
        let hovered = if let Some((x, y)) = self.window_motion.pointer_pos {
            if self.toast_overlay_blocks_pointer(x, y) {
                self.toast_overlay_feedback_rect(x, y)
                    .map(window_motion::HoverTarget::Other)
            } else {
                self.window_hover_target(x, y)
            }
        } else {
            None
        };
        self.window_motion.pointer_target(hovered);
        self.window_motion.paint_hover(
            &mut self.list,
            &palette,
            chrome.tree.rect(chrome.navigation),
        );
        self.sync_remote_images();
        self.end_ai_embed_frame();
        self.ai_activate_surface(ai_surface);
        if !hwnd.is_invalid() {
            self.sync_input_window_focus(crate::window_has_input_focus(hwnd));
        }
        self.input_feedback
            .geometry(self.list.caret_rect(), crate::ui::input_feedback::now_ms());
        self.list.set_caret_visible(self.input_feedback.visible(
            crate::ui::input_feedback::now_ms(),
            crate::platform::caret_blink_period(),
        ));
        let presented = self.renderer.present(hwnd, palette.background, &self.list);
        self.begin_pending_table_cell();
        presented
    }

    pub fn input_activity(&mut self) {
        self.sync_input_scopes();
        self.input_feedback
            .activity(crate::ui::input_feedback::now_ms());
    }

    pub fn input_window_focus(&mut self, focused: bool) -> bool {
        let changed = self
            .input_feedback
            .focus(focused, crate::ui::input_feedback::now_ms());
        self.plugin_window_focus(focused);
        if !focused {
            self.cancel_editor_image_drag();
            self.on_control_pointer_up();
            self.on_ime_cancel();
            self.ai_for_each_surface(|app| app.ai.panel.thinking_scroll.end_drag());
        }
        changed
    }

    pub fn sync_input_window_focus(&mut self, focused: bool) -> bool {
        if self.input_feedback.is_focused() == focused {
            return false;
        }
        self.input_window_focus(focused)
    }

    pub fn caret_timer_delay(&self) -> Option<u32> {
        self.input_feedback.next_tick(
            crate::ui::input_feedback::now_ms(),
            crate::platform::caret_blink_period(),
        )
    }

    /// 光标闪烁只重放已构建好的帧。绝不为了切换光标而重读文件、扫描工作区
    /// 或重排大文档。
    pub fn paint_caret_tick(&mut self, hwnd: HWND) {
        let show = self.input_feedback.visible(
            crate::ui::input_feedback::now_ms(),
            crate::platform::caret_blink_period(),
        );
        if self.list.set_caret_visible(show) {
            let p = theme::configured_palette(self.state.dark);
            let _ = self.renderer.present(hwnd, p.background, &self.list);
        }
    }

    pub(super) fn tab_hover_tooltip_text(tab: &crate::shell::OpenTab) -> String {
        if let Some(path) = tab.path() {
            if mochi_core::folder_base::is_folder_sidecar_path(path) {
                if let Some(folder_name) = path
                    .parent()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .filter(|s| !s.is_empty())
                {
                    return folder_name;
                }
            }
            if let Some(file_name) = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .filter(|s| !s.is_empty())
            {
                return file_name;
            }
        }
        tab.display_title()
    }
}
