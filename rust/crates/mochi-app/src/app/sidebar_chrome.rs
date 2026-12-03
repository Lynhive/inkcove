//! 绘制侧边栏、标签栏和窗口标题栏按钮。
use super::*;

impl App {
    pub(super) fn update_sidebar_folder_counts(&mut self) {
        let root = self
            .shell
            .workspace()
            .map(|workspace| workspace.root.as_path());
        self.side
            .folder_counts
            .sync_workspace(root, self.shell.tree_revision());
        let folders = self
            .shell
            .rows()
            .iter()
            .filter(|row| row.is_dir && row.has_children)
            .map(|row| row.path.clone())
            .collect::<Vec<_>>();
        self.side.folder_counts.request(folders);
    }

    pub(super) fn poll_sidebar_folder_counts(&mut self) -> bool {
        let root = self
            .shell
            .workspace()
            .map(|workspace| workspace.root.as_path());
        self.side
            .folder_counts
            .sync_workspace(root, self.shell.tree_revision());
        self.side.folder_counts.poll()
    }

    /// 侧栏内容：头部 + 文件树。面板已经由 chrome 铺好底色。
    /// 当前标签是设置页时，左面板换成设置导航。
    pub(super) fn paint_sidebar(&mut self, chrome: &Chrome, p: &Palette) {
        self.sync_hidden_libraries_to_shell();
        self.outline.sidebar_tabs = None;
        if chrome.tree.is_hidden(chrome.sidebar) {
            self.side.layout = SidebarLayout::default();
            self.prefs.nav_layout = SettingsNavLayout::default();
            return;
        }
        // 拖动手柄占右侧 4px，内容区让开
        let area = chrome.tree.rect(chrome.sidebar);
        let mut area = Rect::new(
            area.left,
            area.top,
            area.right - crate::ui::chrome::configured_layout().resize_handle_width,
            area.bottom,
        );
        if self.content() == MainContent::Document && self.outline_mode() == "left-sidebar" {
            let mid = (area.left + area.right) / 2.0;
            let files = Rect::new(area.left, area.top, mid, area.top + 32.0);
            let heads = Rect::new(mid, area.top, area.right, area.top + 32.0);
            self.list.text_aligned(
                files,
                mochi_i18n::text("app.sidebar.files"),
                TextStyle::Caption,
                if !self.outline.sidebar_active {
                    p.accent
                } else {
                    p.muted
                },
                Align::Center,
            );
            self.list.text_aligned(
                heads,
                mochi_i18n::text("app.sidebar.outline"),
                TextStyle::Caption,
                if self.outline.sidebar_active {
                    p.accent
                } else {
                    p.muted
                },
                Align::Center,
            );
            self.outline.sidebar_tabs = Some((files, heads));
            area.top += 32.0;
            if self.outline.sidebar_active {
                self.side.layout = SidebarLayout::default();
                self.outline.viewport.area = area;
                if let Some((headings, _, active)) = self.full_outline_for_non_manuscript() {
                    self.outline.viewport.scroll = self
                        .outline
                        .viewport
                        .scroll
                        .min(outline::max_scroll(area, headings.len()));
                    outline::paint(
                        &mut self.list,
                        area,
                        &headings,
                        active,
                        self.outline.viewport.scroll,
                        p,
                    );
                } else {
                    let headings = self.doc.headings();
                    self.outline.viewport.scroll = self
                        .outline
                        .viewport
                        .scroll
                        .min(outline::max_scroll(area, headings.len()));
                    outline::paint(
                        &mut self.list,
                        area,
                        headings,
                        self.doc.active_heading(self.shell.active_scroll()),
                        self.outline.viewport.scroll,
                        p,
                    );
                }
                return;
            }
        }
        if self.state.view == WorkspaceView::MochiAi {
            self.side.layout = SidebarLayout::default();
            self.sync_external_agent_search();
            let ws_info = self
                .shell
                .workspace()
                .map(|ws| (ws.root.clone(), std::sync::Arc::clone(&ws.index)));
            self.ai.workspace.sync_search(
                ws_info.as_ref().map(|(r, idx)| (r.as_path(), idx)),
                &self.ai.panel.sessions,
            );
            let mut lay = ai_workspace::layout(&self.ai.workspace, &self.ai.panel.sessions, area);
            if self.ai.workspace.scroll > lay.max_scroll() {
                self.ai.workspace.scroll = lay.max_scroll();
                lay = ai_workspace::layout(&self.ai.workspace, &self.ai.panel.sessions, area);
            }
            ai_workspace::paint(
                &mut self.list,
                area,
                &mut self.ai.workspace,
                &lay,
                self.ai.panel.active.as_ref().map(|c| c.id.as_str()),
                self.focus == Focus::AiSessionQuery,
                self.ai.panel.is_streaming(),
                p,
            );
            self.ai.workspace_side = lay;
            return;
        }
        if self.state.view == WorkspaceView::Peers {
            self.side.layout = SidebarLayout::default();
            self.prefs.nav_layout = SettingsNavLayout::default();
            self.paint_peers_sidebar(area, p);
            return;
        }
        // 日程视图：左面板是日历侧栏（`leftPanelContent === 'calendar'`）
        if self.state.view == WorkspaceView::Schedule {
            self.side.layout = SidebarLayout::default();
            self.prefs.nav_layout = SettingsNavLayout::default();
            self.paint_schedule_sidebar(area, p);
            return;
        }
        self.sched.side_layout = Default::default();
        if self.overlays.settings_overlay.is_none() {
            if let Some((tab, section)) = self.settings_tab() {
                self.side.layout = SidebarLayout::default();
                let expanded = self.settings_customization_expanded(&tab);
                let lay = settings::nav_layout_with(area, &tab, expanded, self.prefs.nav_scroll);
                settings::paint_nav(
                    &mut self.list,
                    area,
                    &lay,
                    &tab,
                    &section,
                    self.block_pointer,
                    p,
                );
                self.prefs.nav_scroll = lay.scroll;
                self.prefs.nav_layout = lay;
                return;
            }
        }
        self.prefs.nav_layout = SettingsNavLayout::default();
        // AI 记忆库：左面板切换为范围导航
        if self.ai_memory_active() {
            self.side.layout = SidebarLayout::default();
            self.agent.nav_layout = agent_config::NavLayout::default();
            self.ensure_ai_memory_loaded();
            let mut lay = crate::ui::ai_memory::nav_layout(area, self.memory_page.nav_scroll);
            if self.memory_page.nav_scroll > lay.max_scroll() {
                self.memory_page.nav_scroll = lay.max_scroll();
                lay = crate::ui::ai_memory::nav_layout(area, self.memory_page.nav_scroll);
            }
            crate::ui::ai_memory::paint_nav(
                &mut self.list,
                area,
                &lay,
                &self.memory_page.counts,
                self.memory_page.scope,
                self.memory_page.nav_hover,
                p,
            );
            self.memory_page.nav_layout = lay;
            return;
        }
        self.memory_page.nav_layout = crate::ui::ai_memory::NavLayout::default();
        // Agent 配置：左面板是「AI 定义」导航（`AIPromptsNavigation`）
        if let Some(section) = self.agent_config_section() {
            self.side.layout = SidebarLayout::default();
            self.ensure_agent_config_loaded();
            let mut lay = agent_config::nav_layout(area, &self.agent.data, self.agent.nav_scroll);
            if self.agent.nav_scroll > lay.max_scroll() {
                self.agent.nav_scroll = lay.max_scroll();
                lay = agent_config::nav_layout(area, &self.agent.data, self.agent.nav_scroll);
            }
            agent_config::paint_nav(
                &mut self.list,
                area,
                &lay,
                &self.agent.data,
                section,
                self.agent.nav_hover,
                p,
            );
            self.agent.nav_layout = lay;
            return;
        }
        self.agent.nav_layout = agent_config::NavLayout::default();
        self.update_sidebar_folder_counts();
        let title = self.sidebar_title();
        let active = self.active_file_path();
        let drop_indicator = self.side.tree_drag.as_ref().and_then(|drag| {
            let drop = drag.drop.as_ref().filter(|_| drag.active)?;
            let row = self
                .shell
                .rows()
                .iter()
                .position(|row| row.path == drop.path)?;
            Some(match drop.kind {
                SidebarTreeDropKind::Before => TreeDropIndicator::Before(row),
                SidebarTreeDropKind::After => TreeDropIndicator::After(row),
                SidebarTreeDropKind::Into => TreeDropIndicator::Into(row),
            })
        });
        let editing_for_layout = self.side.editing.clone();
        let script_paths = self.tree_script_paths();
        let restricted_paths: std::collections::HashSet<PathBuf> = self
            .shell
            .workspace()
            .map(|ws| {
                let perms = mochi_core::ai::permission::AiPermissionService::new(&ws.root);
                self.shell
                    .rows()
                    .iter()
                    .filter(|row| !perms.is_path_visible(&row.path.to_string_lossy()))
                    .map(|row| row.path.clone())
                    .collect()
            })
            .unwrap_or_default();
        let model = SidebarModel {
            icons: Some(&self.file_icons),
            title: &title,
            rows: self.shell.rows(),
            child_counts: Some(self.side.folder_counts.values()),
            pending_child_counts: Some(self.side.folder_counts.pending_paths()),
            loading_paths: self.shell.tree_loading_paths().collect(),
            active_path: active.as_deref(),
            selected_row: self.shell.selected(),
            hover_row: self.side.hover,
            action_hover: if self.side.editing.is_none() && self.sidebar_scope_menu_open() {
                Some(SidebarHit::Title)
            } else {
                self.side.action_hover
            },
            search: &self.side.search,
            search_focused: self.focus == Focus::SidebarSearch,
            all_expanded: self.shell.all_expanded(),
            editing: editing_for_layout.as_ref(),
            drop_indicator,
        };
        let plugin_sidebar_slots = self
            .plugin_slots()
            .into_iter()
            .filter(|slot| slot.contribution.slot == mochi_core::plugins::PluginSlot::Sidebar)
            .collect::<Vec<_>>();
        // 插件侧栏使用宿主保留的独立受控空间，不会覆盖或篡改文件树区域。
        let tree_area = if plugin_sidebar_slots.is_empty() {
            area
        } else {
            Rect::new(area.left, area.top, area.right, area.bottom - 72.0)
        };
        let show_icons = crate::ui::tree_preferences::show_module_icons(self.tree_module());
        let mut layout =
            sidebar::layout_with_icons(&model, tree_area, self.side.scroll, show_icons);
        let max = layout.max_scroll();
        if self.side.scroll > max && !self.shell.tree_loading_pending() {
            self.side.scroll = max;
            layout = sidebar::layout_with_icons(&model, tree_area, max, show_icons);
        }
        if self.side.reveal_editor {
            if let Some(rect) = layout.editor_row_rect() {
                let delta = if rect.top < layout.content.top {
                    rect.top - layout.content.top
                } else if rect.bottom > layout.content.bottom {
                    rect.bottom - layout.content.bottom
                } else {
                    0.0
                };
                self.side.scroll = (self.side.scroll + delta).clamp(0.0, layout.max_scroll());
                layout =
                    sidebar::layout_with_icons(&model, tree_area, self.side.scroll, show_icons);
            }
            self.side.reveal_editor = false;
        }
        if std::mem::take(&mut self.side.reveal_selected) {
            if let Some(selected) = self.shell.selected() {
                let rect = layout.rect_of(SidebarHit::Row(selected)).or_else(|| {
                    let visible = sidebar::visible_rows(
                        self.shell.rows(),
                        sidebar::effective_tree_query(self.side.search.text()),
                    );
                    let pos = visible.iter().position(|&idx| idx == selected)?;
                    let raw_pad = crate::ui::settings_values::number("sidebar.paddingTop", 0.0);
                    let pad_top = if raw_pad.is_finite() {
                        raw_pad.clamp(0.0, 80.0)
                    } else {
                        0.0
                    };
                    let height = sidebar::row_height().max(1.0);
                    let gap = sidebar::row_gap().max(0.0);
                    let top = layout.content.top - self.side.scroll
                        + pad_top
                        + pos as f32 * (height + gap);
                    Some(Rect::new(
                        layout.content.left,
                        top,
                        layout.content.right,
                        top + height,
                    ))
                });
                if let Some(rect) = rect {
                    let margin =
                        8.0_f32.min((layout.content.height() - rect.height()).max(0.0) * 0.5);
                    let delta = if rect.top < layout.content.top + margin {
                        rect.top - (layout.content.top + margin)
                    } else if rect.bottom > layout.content.bottom - margin {
                        rect.bottom - (layout.content.bottom - margin)
                    } else {
                        0.0
                    };
                    if delta.abs() > f32::EPSILON {
                        self.side.scroll =
                            (self.side.scroll + delta).clamp(0.0, layout.max_scroll());
                        layout = sidebar::layout_with_icons(
                            &model,
                            tree_area,
                            self.side.scroll,
                            show_icons,
                        );
                    }
                }
            }
        }
        if let (Some(edit), Some(rect)) = (self.side.editing.as_mut(), layout.editor_field_rect()) {
            edit.field
                .sync_singleline_scroll((rect.width() - 8.0).max(1.0));
        }
        if self.shell.focused_tree_folder().is_some() {
            layout.enable_folder_back();
        }
        layout.root_path = self
            .shell
            .focused_tree_folder()
            .map(Path::to_path_buf)
            .or_else(|| {
                self.shell
                    .selected_library()
                    .and_then(|index| self.shell.workspace()?.libraries.get(index))
                    .map(|library| {
                        mochi_core::paths::normalize_native_path(Path::new(&library.path))
                    })
            });
        layout.script_paths = script_paths;
        layout.restricted_paths = restricted_paths;
        let model = SidebarModel {
            editing: self.side.editing.as_ref(),
            ..model
        };
        let styles = crate::ui::tree_preferences::Styles::read();
        let row_palette = |row: &crate::shell::Row| styles.palette(&row.path, row.is_dir, p);
        let favorites = self.favorite_keys();
        let favorite = |row: &crate::shell::Row| {
            !row.is_dir && favorites.contains(&crate::ui::tree_preferences::path_key(&row.path))
        };
        let appearance = sidebar::Appearance {
            row_palette: &row_palette,
            favorite: &favorite,
            show_icons,
            show_extensions: crate::ui::settings_values::boolean(
                "sidebar.showFileExtensions",
                false,
            ),
        };
        sidebar::paint_custom(
            &mut self.list,
            tree_area,
            &model,
            &layout,
            p,
            Some(&appearance),
        );
        self.paint_document_unread_tree(&layout, p);
        self.request_tree_script_markers(&layout);
        if !plugin_sidebar_slots.is_empty() {
            let host = Rect::new(area.left, area.bottom - 72.0, area.right, area.bottom);
            self.list.rect(
                Rect::new(host.left, host.top, host.right, host.top + 1.0),
                p.border,
            );
            let mut y = host.top + 8.0;
            self.plugins_clear_sidebar_hits();
            for slot in plugin_sidebar_slots.iter().take(2) {
                let row = Rect::new(host.left + 12.0, y, host.right - 12.0, y + 24.0);
                if let Some(view) = Self::slot_view_id(slot) {
                    self.plugins_add_sidebar_hit(row, &slot.plugin.manifest.id, view);
                }
                self.list.text(
                    row,
                    format!(
                        "{} · {}",
                        slot.plugin.manifest.name, slot.contribution.title
                    ),
                    TextStyle::Caption,
                    p.foreground,
                );
                y += 28.0;
            }
        }
        if self.shell.favorites_selected() && self.side.editing.is_none() {
            let hint = if !self.shell.favorites_error().is_empty() {
                Some((
                    mochi_i18n::text("app.sidebar.favorites_load_failed"),
                    p.danger,
                ))
            } else if self.shell.rows().is_empty() {
                Some((
                    mochi_i18n::text("app.sidebar.favorites_empty_hint"),
                    p.muted,
                ))
            } else if sidebar::visible_rows(
                self.shell.rows(),
                sidebar::effective_tree_query(self.side.search.text()),
            )
            .is_empty()
            {
                Some((
                    mochi_i18n::text("app.sidebar.favorites_no_matches"),
                    p.muted,
                ))
            } else {
                None
            };
            if let Some((message, color)) = hint {
                let content = layout.content;
                self.list.push_clip(content);
                self.list.text(
                    Rect::new(
                        content.left + 12.0,
                        content.top + 16.0,
                        content.right - 12.0,
                        content.top + 88.0,
                    ),
                    message,
                    TextStyle::Caption,
                    color,
                );
                self.list.pop_clip();
            }
        }
        self.side.layout = layout;
    }

    pub(super) fn tab_fixed_width(&self) -> bool {
        crate::ui::settings_values::boolean("tabs.fixedWidth", true)
    }

    pub(super) fn paint_tab_bar(&mut self, chrome: &Chrome, p: &Palette) {
        if chrome.tree.is_hidden(chrome.tab_bar) {
            return;
        }
        if self.workspace_panes_visible() {
            let full = chrome.tree.rect(chrome.tab_bar);
            let enabled = [
                self.tab_navigation_enabled(NavigationDirection::Back),
                self.tab_navigation_enabled(NavigationDirection::Forward),
            ];
            let navigation_hover = self
                .block_pointer
                .and_then(|(x, y)| tab_bar::navigation_hit(full, x, y));
            tab_bar::paint_navigation(&mut self.list, full, enabled, navigation_hover, p);
            let split_hover = self
                .block_pointer
                .is_some_and(|(x, y)| tab_bar::split_button_rect(full).contains(x, y));
            tab_bar::paint_split_button(&mut self.list, full, true, true, split_hover, p);
            return;
        }
        let tabs = self.tab_projection();
        let full_area = chrome.tree.rect(chrome.tab_bar);
        let area = tab_bar::tabs_content_area(full_area);
        let fixed_width = self.tab_fixed_width();
        self.tabs.reveal_active(
            area,
            &tabs,
            self.shell.active_tab(),
            self.state.compact_tab_bar,
            fixed_width,
        );
        tab_bar::paint_scrolled_with_fixed_width(
            &mut self.list,
            area,
            &tabs,
            self.shell.active_tab(),
            self.state.compact_tab_bar,
            fixed_width,
            self.tabs.scroll,
            p,
        );
        if let Some(drag) = self.split.single_tab_drag.filter(|d| d.active) {
            let dragged_idx = self
                .shell
                .tab_index_by_id(drag.tab_id)
                .unwrap_or(drag.index);
            tab_bar::paint_drag_feedback(
                &mut self.list,
                area,
                &tabs,
                self.state.compact_tab_bar,
                fixed_width,
                self.tabs.scroll,
                dragged_idx,
                drag.target_slot,
                p,
            );
        }
        if self.show_document_unread() {
            self.list.push_clip(area);
            for (index, tab) in tab_bar::layout_with_fixed_width(
                area,
                &tabs,
                self.state.compact_tab_bar,
                fixed_width,
            )
            .iter()
            .enumerate()
            {
                if self
                    .shell
                    .tabs()
                    .get(index)
                    .and_then(|tab| tab.path())
                    .is_some_and(|path| {
                        self.nav
                            .unread
                            .documents
                            .contains_key(&mochi_core::document_unread::key(path))
                    })
                {
                    self.list.rounded_rect(
                        Rect::from_size(
                            tab.rect.right - self.tabs.scroll - 8.0,
                            tab.rect.top + 3.0,
                            6.0,
                            6.0,
                        ),
                        3.0,
                        p.accent,
                    );
                }
            }
            self.list.pop_clip();
        }
        let enabled = [
            self.tab_navigation_enabled(NavigationDirection::Back),
            self.tab_navigation_enabled(NavigationDirection::Forward),
        ];
        let navigation_hover = self
            .block_pointer
            .and_then(|(x, y)| tab_bar::navigation_hit(full_area, x, y));
        tab_bar::paint_navigation(&mut self.list, full_area, enabled, navigation_hover, p);
        let new_tab_hover = self
            .block_pointer
            .is_some_and(|(x, y)| tab_bar::new_tab_button_rect(full_area).contains(x, y));
        tab_bar::paint_new_tab_button(&mut self.list, full_area, new_tab_hover, p);
        let hover = self
            .block_pointer
            .is_some_and(|(x, y)| tab_bar::split_button_rect(full_area).contains(x, y));
        tab_bar::paint_split_button(
            &mut self.list,
            full_area,
            self.shell.active().is_some(),
            self.split.layout.pane_ids().len() > 1,
            hover,
            p,
        );
    }

    // 自定义非客户区后，系统不绘制标题栏按钮。
    pub(super) fn paint_caption_buttons(&mut self, p: &Palette, maximized: bool) {
        let viewport = self.renderer.viewport();
        let glyphs = [
            "\u{2500}",
            if maximized { "\u{2750}" } else { "\u{2610}" },
            "\u{2715}",
        ];
        for (i, rect) in platform::caption_buttons(viewport).iter().enumerate() {
            if self.caption_hover == Some(i) {
                // 沿用 Windows 标题栏的关闭按钮悬停颜色。
                let bg = if i == 2 { p.danger } else { p.surface_muted };
                self.list.rect(*rect, bg);
            }
            let fg = if self.caption_hover == Some(2) && i == 2 {
                p.surface
            } else {
                p.foreground
            };
            self.list
                .text_aligned(*rect, glyphs[i], TextStyle::Caption, fg, Align::Center);
        }
    }
}
