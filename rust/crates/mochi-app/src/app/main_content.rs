//! 根据当前页面状态绘制主内容区。
use super::*;

impl App {
    /// 主区内容绘制入口。所有内容类型均集中在此处 `match` 分派。
    pub(super) fn paint_main_content(&mut self, chrome: &Chrome, mut area: Rect, p: &Palette) {
        let content = self.content();
        self.outline.viewport.area = Rect::ZERO;
        self.outline.viewport.toggle = Rect::ZERO;
        self.backlinks.layout = backlinks::Layout::default();

        // 文稿模式绘制格式工具栏，导图、演示和源码模式使用精简顶栏。
        self.toolbar_area = Rect::ZERO;
        let doc_lens = self.active_doc_lens();
        if content == MainContent::Document
            && doc_lens == crate::ui::doc_lens::DocLens::Manuscript
            && self.shell.active().and_then(|t| t.buffer()).is_some()
        {
            let mut state = self
                .shell
                .active()
                .and_then(|t| t.buffer())
                .map(|b| toolbar::State::at(b.text(), b.cursor()))
                .unwrap_or_default();
            if let Some(edit) = self.table_editing.as_ref() {
                state = toolbar::State::at(edit.field.text(), edit.field.buffer.cursor());
                state.heading_level = 0;
            }
            let (can_undo, can_redo) = self.toolbar_history_state();
            state.can_undo = can_undo;
            state.can_redo = can_redo;
            state.text_color = self.last_editor_color(false);
            state.highlight_color = self.last_editor_color(true);
            state.format_painter_active = self.craft.painter.is_some();
            state.format_painter_locked = self.craft.painter.as_ref().is_some_and(|p| p.locked);
            state.open_hit = match self.toolbar_menu {
                Some(ToolbarMenu::Heading) => Some(toolbar::Hit::HeadingPicker),
                Some(ToolbarMenu::Insert) => Some(toolbar::Hit::Insert),
                Some(ToolbarMenu::Color(highlight)) => Some(toolbar::Hit::Color(highlight)),
                Some(ToolbarMenu::Align) => Some(toolbar::Hit::AlignPicker),
                Some(ToolbarMenu::Indent) => Some(toolbar::Hit::IndentPicker),
                Some(ToolbarMenu::More) => Some(toolbar::Hit::More),
                None => None,
            };
            let reserved =
                self.plugin_toolbar_reserved_width() + self.doc_lens_reserved_toolbar_width();
            let probe = Rect::new(
                area.left,
                area.top,
                (area.right - reserved).max(area.left),
                area.top + toolbar::HEIGHT,
            );
            let lay = toolbar::layout_with_more(
                probe,
                state.heading_level,
                crate::ui::settings_values::boolean("editor.simpleDocumentMode", true),
                self.supports_doc_lens(),
            );
            let bar = Rect::new(area.left, area.top, area.right, area.top + lay.height);
            self.toolbar_area = bar;
            area.top = bar.bottom;
            state.hover = self.toolbar_hover;
            state.heading_open = self.toolbar_menu == Some(ToolbarMenu::Heading);
            state.insert_open = self.toolbar_menu == Some(ToolbarMenu::Insert);
            self.list.push_clip(bar);
            toolbar::paint(&mut self.list, bar, &lay, &state, p);
            let plugin_toolbar_slots = self
                .plugin_slots()
                .into_iter()
                .filter(|slot| {
                    slot.contribution.slot == mochi_core::plugins::PluginSlot::EditorToolbar
                })
                .collect::<Vec<_>>();
            let mut right = bar.right - 12.0;
            for slot in plugin_toolbar_slots.iter().rev().take(2) {
                let width =
                    (crate::ui::text::measure(&slot.contribution.title, TextStyle::Caption) + 32.0)
                        .min(150.0);
                let button = Rect::new(right - width, bar.top + 6.0, right, bar.bottom - 6.0);
                self.list.rounded_border(button, 5.0, p.border);
                self.list.icon_centered(
                    Rect::new(
                        button.left + 6.0,
                        button.top,
                        button.left + 24.0,
                        button.bottom,
                    ),
                    crate::ui::icons::Icon::PUZZLE,
                    14.0,
                    p.muted,
                );
                self.list.text(
                    Rect::new(
                        button.left + 27.0,
                        button.top,
                        button.right - 7.0,
                        button.bottom,
                    ),
                    &slot.contribution.title,
                    TextStyle::Caption,
                    p.foreground,
                );
                right = button.left - 6.0;
            }
            self.doc_lenses.more_rect = lay.more_rect;
            self.doc_lenses.more_hover = state.hover == Some(toolbar::Hit::More);
            self.list.pop_clip();
        } else if (content == MainContent::Document
            && doc_lens != crate::ui::doc_lens::DocLens::Manuscript)
            || (content == MainContent::Source && self.supports_doc_lens())
        {
            self.paint_non_manuscript_doc_topbar(&mut area, p);
        }
        let manuscript_doc = content == MainContent::Document
            && doc_lens == crate::ui::doc_lens::DocLens::Manuscript;
        if (manuscript_doc || content == MainContent::Special && self.base_viewer_open())
            && crate::ui::settings_values::boolean("editorLayout.cardEnabled", false)
        {
            let margin = crate::ui::settings_values::number("editorLayout.cardMargin", 32.0)
                .min(area.width() / 4.0)
                .min(area.height() / 4.0);
            area = Rect::new(
                area.left + margin,
                area.top + margin,
                area.right - margin,
                area.bottom - margin,
            );
            self.list.rounded_rect_alpha(
                area,
                8.0,
                if self.state.dark { 0x1e1e1e } else { 0xffffff },
                crate::ui::settings_values::number("background.uiOpacity", 85.0) / 100.0,
            );
        }
        if manuscript_doc {
            let path = self.active_file_path();
            if let Err(error) = self.doc.load_outline_colors(path.as_deref()) {
                self.show_global_error_in(
                    crate::ui::notifications::Category::Document,
                    mochi_i18n::message(
                        "app.outline.colors_read_failed",
                        &[("error", error.to_string())],
                    ),
                );
            }
            let mode = self.outline_mode();
            if mode == "editor-right" {
                let width = app_settings::descriptor("outline.width")
                    .and_then(|d| {
                        if let SettingValue::Number(n) = self.app_settings.read(d) {
                            Some(n as f32)
                        } else {
                            None
                        }
                    })
                    .unwrap_or(270.0)
                    .min(area.width() * 0.40);
                if self.outline_visible_in_file_area()
                    && (area.width() > 500.0 || self.outline.viewport.visible.is_some())
                {
                    self.outline.viewport.area =
                        Rect::new(area.right - width, area.top, area.right, area.bottom);
                    self.outline.viewport.toggle = Rect::new(
                        self.outline.viewport.area.right - 30.0,
                        self.outline.viewport.area.top + 4.0,
                        self.outline.viewport.area.right - 6.0,
                        self.outline.viewport.area.top + 28.0,
                    );
                    area.right -= width + 24.0;
                } else {
                    // 大纲收起后正文恢复全宽，但在文件区右上角保留紧凑入口。
                    self.outline.viewport.toggle = Rect::new(
                        (area.right - 74.0).max(area.left),
                        area.top + 3.0,
                        (area.right - 12.0).max(area.left),
                        area.top + 27.0,
                    );
                }
            }
        }
        // 小记复用同一套文档标题、正文宽度和命中坐标；不要再插入工作区页头。
        if manuscript_doc {
            area = crate::ui::editor_preferences::current().aligned_area(area);
        }
        if (manuscript_doc || content == MainContent::Source) && area.height() >= 180.0 {
            let max_right = if manuscript_doc
                && !self.outline.viewport.toggle.is_empty()
                && self.outline.viewport.area.is_empty()
            {
                (self.outline.viewport.toggle.left - 12.0).min(area.right - 12.0)
            } else {
                area.right - 12.0
            };
            if self.paint_document_breadcrumb(
                Rect::new(area.left + 12.0, area.top + 3.0, max_right, area.top + 27.0),
                p,
            ) {
                area.top += 28.0;
            }
        }
        self.editor_area = area;
        let scroll = self.shell.active_scroll();

        match content {
            MainContent::Standalone(WorkspaceView::MochiAi) => {
                self.paint_ai_surface(ai_surfaces::Surface::Page, area, p);
            }
            MainContent::Home => {
                self.refresh_home_snapshot(false);
                if self.home_dirty && self.home_rx.is_none() {
                    if let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) {
                        self.start_home_analytics(HWND(self.hwnd_raw as *mut _), root);
                    }
                }
                let wallpaper = crate::ui::settings_values::boolean("background.enabled", false)
                    .then_some(self.background.as_ref())
                    .flatten()
                    .map(|(src, size)| (src.as_str(), *size, self.renderer.viewport()));
                self.home
                    .paint_with_wallpaper(&mut self.list, area, p, wallpaper);
            }
            MainContent::Document => {
                match self.active_doc_lens() {
                    crate::ui::doc_lens::DocLens::MindMap => {
                        self.paint_mindmap_lens(area, p);
                        return;
                    }
                    crate::ui::doc_lens::DocLens::Presentation => {
                        self.paint_presentation_lens(area, p);
                        return;
                    }
                    crate::ui::doc_lens::DocLens::Manuscript => {}
                }
                if self.hwnd_raw != 0 {
                    self.doc.set_progressive(true);
                }
                self.sync_document_inline_zones(area);
                let tab = self.shell.active_tab();
                let buffer = self.shell.active().and_then(|t| t.buffer());
                // 未激活编辑器时不展开源码也不绘制光标，使刚打开的文件整篇保持渲染态。
                // 查找条拿着焦点时选区（当前匹配）仍要显示，只是不画光标
                let find_focused = matches!(self.focus, Focus::FindQuery | Focus::FindReplacement);
                let caret = self.focus == Focus::Main && self.editor_engaged;
                let active = caret
                    || ((find_focused || self.overlays.menu.is_some()) && self.editor_engaged);
                let cursor = buffer.filter(|_| active).map(|b| b.display_cursor());
                let composed = buffer
                    .filter(|b| b.composition().is_some())
                    .map(|b| b.display_text().0);
                let base_dir = self
                    .shell
                    .active()
                    .and_then(|t| t.path())
                    .and_then(|p| p.parent().map(Path::to_path_buf));
                self.doc.set_base_dir(base_dir.as_deref());
                if let Some(path) = self.active_file_path() {
                    self.doc.set_code_document(&path);
                }
                if let Some(composed) = composed.as_deref() {
                    // 输入法预览不会提交进 TextBuffer，因此没有自己的内容版本号。
                    self.doc.ensure(area, tab, Some(composed), cursor);
                } else if let Some(buffer) = buffer {
                    self.doc.ensure_buffer(area, tab, buffer, cursor);
                } else {
                    self.doc.ensure(area, tab, None, cursor);
                }
                self.doc.apply_outline_colors();
                let mut area = area;
                if let Some(plan) = self.doc.chunk_plan() {
                    let bar = Rect::new(
                        area.left,
                        area.top,
                        area.right,
                        (area.top + crate::ui::large_document::BAR_HEIGHT).min(area.bottom),
                    );
                    crate::ui::large_document::paint_with_hover(
                        &mut self.list,
                        bar,
                        plan,
                        self.doc.chunk_index(),
                        self.doc.is_chunked(),
                        self.chunk_bar_hover,
                        p,
                    );
                    area.top = bar.bottom;
                    self.editor_area = area;
                }
                self.doc.hide_title(self.title_editing.is_some());
                let table_preview = self.table_editing.as_ref().map(|edit| {
                    let shown = edit.field.buffer.display_text().0;
                    (edit.cell.range.clone(), shown.into_owned())
                });
                self.doc.preview_table_cell(
                    table_preview
                        .as_ref()
                        .map(|(range, shown)| (range.clone(), shown.as_str())),
                );
                self.doc.paint(&mut self.list, area, scroll, p);
                if let Some(buffer) = buffer {
                    self.doc
                        .paint_overlay(&mut self.list, area, buffer, scroll, active, caret, p);
                }
                if self
                    .table_editing
                    .as_ref()
                    .is_some_and(|e| e.multi_range.is_some())
                {
                    self.refresh_table_multi_rects();
                }
                let table_cells_snapshot = self.table_editing.as_ref().and_then(|edit| {
                    let buf = self.shell.active().and_then(|t| t.buffer())?;
                    self.doc
                        .table_cells(area, buf.text(), scroll)
                        .into_iter()
                        .find(|c| c.range.start == edit.cell.range.start)
                });
                if let Some(edit) = self.table_editing.as_mut() {
                    if let Some(cell) = table_cells_snapshot {
                        edit.cell.rect = cell.rect;
                    }
                    let pad_left = crate::ui::editor_preferences::current().padding_left;
                    let col_left = (area.left + pad_left).min(area.right);
                    let col_right =
                        (area.left + pad_left + crate::ui::document::content_width(area))
                            .min(area.right)
                            .max(col_left);
                    let table_clip = Rect::new(col_left, area.top, col_right, area.bottom);
                    self.list.push_clip(table_clip);
                    edit.paint(&mut self.list, self.focus == Focus::TableCell, p);
                    self.list.pop_clip();
                }
                self.paint_title_edit(area, p);
                self.paint_math_edit(area, p);
                self.paint_code_header_controls(area, scroll, p);
                self.paint_linked_bases(area, scroll, p);
                self.paint_note_ocr_highlight(area, p);
                self.backlinks.view.scroll = 0.0;
                if crate::ui::settings_values::boolean("editor.showDocumentLinks", false) {
                    let top = area.top + self.doc.content_height() - scroll;
                    let tail = backlinks::layout_tail(
                        &self.backlinks.view,
                        Rect::new(area.left + 12.0, top, area.right - 12.0, top + 100000.0),
                        area,
                    );
                    self.doc.set_tail_height(tail.content_height + 160.0);
                    backlinks::paint(&mut self.list, &self.backlinks.view, &[], None, &tail, p);
                    self.backlinks.layout = tail;
                } else {
                    self.doc.set_tail_height(0.0);
                }
                if !self.outline.viewport.area.is_empty() {
                    let headings = self.doc.headings();
                    self.outline.viewport.scroll = self.outline.viewport.scroll.min(
                        outline::max_scroll(self.outline.viewport.area, headings.len()),
                    );
                    outline::paint(
                        &mut self.list,
                        self.outline.viewport.area,
                        headings,
                        self.doc.active_heading(scroll),
                        self.outline.viewport.scroll,
                        p,
                    );
                }
                if !self.outline.viewport.toggle.is_empty() {
                    let hovered = self.outline.toggle_hover;
                    let fg = if hovered { p.foreground } else { p.muted };
                    if hovered {
                        self.list.rounded_rect(
                            self.outline.viewport.toggle,
                            theme::RADIUS_CONTROL,
                            p.hover_background(),
                        );
                    }
                    if self.outline.viewport.area.is_empty() {
                        self.list.icon_centered(
                            Rect::new(
                                self.outline.viewport.toggle.left + 6.0,
                                self.outline.viewport.toggle.top,
                                self.outline.viewport.toggle.left + 22.0,
                                self.outline.viewport.toggle.bottom,
                            ),
                            Icon::LIST,
                            13.0,
                            fg,
                        );
                        self.list.text_aligned(
                            Rect::new(
                                self.outline.viewport.toggle.left + 22.0,
                                self.outline.viewport.toggle.top,
                                self.outline.viewport.toggle.right - 6.0,
                                self.outline.viewport.toggle.bottom,
                            ),
                            mochi_i18n::text("app.main.outline"),
                            TextStyle::Caption,
                            fg,
                            Align::Center,
                        );
                    } else {
                        self.list.icon_centered(
                            self.outline.viewport.toggle,
                            Icon::CHEVRON_RIGHT,
                            14.0,
                            fg,
                        );
                    }
                }
                self.paint_prediction(area, p);
                self.paint_find_bar(chrome, p);
                self.paint_document_inline_overlays(content, area, scroll, p);
            }
            MainContent::Source => {
                self.doc.set_tail_height(0.0);
                let Some(index) = self.shell.active_tab() else {
                    return;
                };
                let Some(buffer) = self.shell.active().and_then(|t| t.buffer()) else {
                    return;
                };
                self.source.ensure(area, index, buffer);
                self.source.paint(
                    &mut self.list,
                    area,
                    buffer,
                    scroll,
                    self.focus == Focus::Main,
                    p,
                );
                self.paint_find_bar(chrome, p);
            }
            MainContent::Special => {
                // 设置覆盖层只覆盖主内容区，不替换背景标签。这里必须读取实际活动标签；
                // settings_tab() 会优先返回 overlay 的分页，导致所有 Special 查看器都被画成设置页。
                let settings_tab = self.shell.active().and_then(|tab| match &tab.kind {
                    TabKind::Settings { tab, section } => Some((tab.clone(), section.clone())),
                    _ => None,
                });
                if let Some((tab, section)) = settings_tab {
                    if Self::is_provider_settings(&tab, &section) {
                        self.prefs.content_layout = Default::default();
                        self.paint_provider_settings(area, p);
                        return;
                    }
                    if Self::is_cloud_settings(&tab) {
                        self.prefs.content_layout = Default::default();
                        let sub = settings::paint_subpage_header(
                            &mut self.list,
                            area,
                            mochi_i18n::text("cloud_sync.title"),
                            p,
                        );
                        self.paint_cloud_sync_settings(
                            Rect::new(sub.left, sub.top + 4.0, sub.right, sub.bottom - 8.0),
                            p,
                        );
                        return;
                    }
                    if tab == "plugins" {
                        self.paint_plugin_settings(area, p);
                        return;
                    }
                    let pointer = self.window_motion.pointer_pos.or(self.block_pointer);
                    let section_opt = if matches!(tab.as_str(), "customization" | "ai") {
                        Some(section.as_str())
                    } else {
                        None
                    };
                    let mut lay = settings::content_layout_filtered(
                        area,
                        &tab,
                        section_opt,
                        self.prefs.scroll,
                        self.prefs.search.text(),
                    );
                    let max = lay.max_scroll();
                    let clamped = self.prefs.scroll.clamp(0.0, max);
                    if clamped != self.prefs.scroll {
                        self.prefs.scroll = clamped;
                        lay = settings::content_layout_filtered(
                            area,
                            &tab,
                            section_opt,
                            clamped,
                            self.prefs.search.text(),
                        );
                    }
                    settings::sync_editing_scroll(&lay, self.prefs.editing.as_mut());
                    let app_settings = &self.app_settings;
                    let read = |d: &app_settings::SettingDescriptor| app_settings.read(d);
                    let model = settings::ContentModel {
                        tab: &tab,
                        section: section_opt,
                        query: self.prefs.search.text(),
                        read: &read,
                        editing: self.prefs.editing.as_ref(),
                        pointer,
                    };
                    settings::paint_content(
                        &mut self.list,
                        area,
                        &lay,
                        &model,
                        self.prefs.scroll,
                        p,
                    );
                    settings::paint_search_bar(
                        &mut self.list,
                        &lay,
                        &self.prefs.search,
                        self.focus == Focus::SettingsSearch,
                        pointer,
                        p,
                    );
                    self.prefs.content_layout = lay;
                } else if let Some((path, content)) = self.viewer_tab() {
                    let path = path.to_path_buf();
                    let cache = match (content, self.shell.workspace()) {
                        (viewer::Content::Link(s), Some(ws))
                            if s.cached && s.content.is_empty() =>
                        {
                            mochi_core::link_files::read_cache(&ws.root, &s.url)
                        }
                        _ => None,
                    };
                    let is_pdf = matches!(content, viewer::Content::Pdf(_));
                    let is_sheet = matches!(content,viewer::Content::Spreadsheet(s)if !s.requested);
                    let is_exam = matches!(content, viewer::Content::Exam(_));
                    let is_mindmap = matches!(content, viewer::Content::MindMap(_));
                    let is_canvas = matches!(content, viewer::Content::Canvas(_));
                    if let Some(cache) = cache {
                        if let Some(viewer::Content::Link(s)) = self.viewer_content_for(&path) {
                            s.content = cache.content;
                        }
                    }
                    if is_pdf {
                        // 工作线程按需起；可见页没渲染的点名去要
                        self.ensure_pdf_job(&path);
                        self.request_visible_pdf_pages(area);
                    }
                    if is_sheet {
                        self.start_sheet_job(&path, None);
                    }
                    if is_exam {
                        self.load_exam_drafts();
                    }
                    if is_mindmap {
                        if let Some(viewer::Content::MindMap(state)) =
                            self.viewer_content_for(&path)
                        {
                            state.prepare_view(area);
                        }
                    }
                    if is_canvas {
                        let ws_root = self.shell.workspace().map(|ws| ws.root.clone());
                        if let Some(viewer::Content::Canvas(state)) = self.viewer_content_for(&path)
                        {
                            state.set_context_paths(ws_root, Some(path.clone()));
                        }
                    }
                    let Some(TabKind::Viewer { content, .. }) =
                        self.shell.active().map(|tab| &tab.kind)
                    else {
                        return;
                    };
                    if matches!(content, viewer::Content::Unsupported { message: None })
                        && self.paint_plugin_preview(&path, area, p)
                    {
                        self.viewer_layout = Default::default();
                        return;
                    }
                    let Some(TabKind::Viewer { content, .. }) =
                        self.shell.active().map(|tab| &tab.kind)
                    else {
                        return;
                    };
                    let lay = viewer::layout(area, content);
                    let src = path.to_string_lossy().into_owned();
                    let model = viewer::Model {
                        content,
                        path: &path,
                        image_src: &src,
                        now_ms: Self::now_ms().max(0) as u64,
                        hover: self.viewer_hover,
                    };
                    viewer::paint(&mut self.list, area, &lay, &model, p);
                    self.viewer_layout = lay;
                    self.paint_pdf_ocr_highlight(&path, p);
                    self.paint_find_bar(chrome, p);
                } else if let Some(text) = crate::view::placeholder_text(MainContent::Special) {
                    crate::view::placeholder(&mut self.list, area, text, p);
                }
            }
            MainContent::Standalone(WorkspaceView::Peers) => self.paint_peers_main(area, p),
            MainContent::Standalone(WorkspaceView::Schedule) => self.paint_schedule(area, p),
            MainContent::Standalone(WorkspaceView::Inbox) => self.paint_inbox(area, p),
            MainContent::Standalone(WorkspaceView::Recent) => self.paint_recent(area, p),
            MainContent::Standalone(WorkspaceView::Templates) => self.paint_templates(area, p),
            MainContent::Standalone(WorkspaceView::Marketplace) => self.paint_marketplace(area, p),
            MainContent::Standalone(WorkspaceView::DesktopCards) => self.paint_desktop_manager(p),
            MainContent::Standalone(WorkspaceView::Plugin) => self.paint_plugin_workspace(area, p),
            MainContent::Standalone(WorkspaceView::AgentConfig) => self.paint_agent_config(area, p),
            MainContent::Standalone(WorkspaceView::AiMemory) => self.paint_ai_memory(area, p),
            MainContent::Standalone(WorkspaceView::Automations) => self.paint_workflows(area, p),
            MainContent::Standalone(WorkspaceView::Graph) => {
                self.refresh_workspace_graph(false);
                crate::ui::workspace_graph::paint(
                    &mut self.list,
                    area,
                    &mut self.workspace_graph,
                    p,
                );
            }
            MainContent::Welcome => {
                self.paint_welcome(area, p);
            }
            empty => {
                if let Some(text) = crate::view::placeholder_text(empty) {
                    crate::view::placeholder(&mut self.list, area, text, p);
                }
            }
        }
    }

    fn paint_document_breadcrumb(&mut self, rect: Rect, p: &Palette) -> bool {
        let Some(path) = self.active_file_path() else {
            return false;
        };
        let ws = self.shell.workspace();
        let segments = breadcrumb_segments_for(
            &path,
            ws.map(|w| w.root.as_path()),
            ws.map(|w| w.name.as_str()),
            ws.map(|w| w.libraries.as_slice()).unwrap_or(&[]),
        );
        if segments.is_empty() || rect.width() <= 24.0 {
            return false;
        }
        let ai_restricted = ws.is_some_and(|w| {
            !mochi_core::ai::permission::AiPermissionService::new(&w.root)
                .is_path_visible(&path.to_string_lossy())
        });
        let mut path_rect = rect;
        if ai_restricted && rect.width() > 160.0 {
            let badge_label = "🔒 AI 不可见";
            let badge_w = crate::ui::text::measure(badge_label, TextStyle::Caption) + 14.0;
            let badge_rect = Rect::new(
                (rect.right - badge_w).max(rect.left),
                rect.top + 1.0,
                rect.right,
                rect.bottom - 1.0,
            );
            self.list.rounded_rect(badge_rect, 4.0, p.surface_muted);
            self.list.rounded_border(badge_rect, 4.0, p.border);
            self.list.text_aligned(
                badge_rect,
                badge_label,
                TextStyle::Caption,
                p.muted,
                Align::Center,
            );
            path_rect.right = (badge_rect.left - 8.0).max(path_rect.left);
        }
        let Some((current, parents)) = segments.split_last() else {
            return false;
        };
        let prefix = if parents.is_empty() {
            String::new()
        } else {
            let mut joined = format!("{} › ", parents.join(" › "));
            let current_min =
                crate::ui::text::measure(current, TextStyle::Caption).min(path_rect.width() * 0.5);
            if crate::ui::text::measure(&joined, TextStyle::Caption) + current_min
                > path_rect.width()
                && parents.len() > 2
            {
                joined = format!("{} › … › ", parents[0]);
            }
            joined
        };
        let prefix_width = crate::ui::text::measure(&prefix, TextStyle::Caption);
        if !prefix.is_empty() && prefix_width < path_rect.width() - 24.0 {
            let prefix_rect = Rect::new(
                path_rect.left,
                path_rect.top,
                path_rect.left + prefix_width,
                path_rect.bottom,
            );
            self.list
                .text(prefix_rect, &prefix, TextStyle::Caption, p.muted);
            let current_rect = Rect::new(
                prefix_rect.right,
                path_rect.top,
                path_rect.right,
                path_rect.bottom,
            );
            let shown =
                crate::ui::text::ellipsize(current, TextStyle::Caption, current_rect.width());
            self.list
                .text(current_rect, &shown, TextStyle::Caption, p.foreground);
        } else {
            let full = format!("{prefix}{current}");
            let shown = crate::ui::text::ellipsize(&full, TextStyle::Caption, path_rect.width());
            self.list
                .text(path_rect, &shown, TextStyle::Caption, p.foreground);
        }
        true
    }
}

fn breadcrumb_display_name(path: &std::path::Path) -> Option<String> {
    let name = path.file_name()?.to_string_lossy();
    let is_note = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("mc"));
    if is_note {
        Some(
            path.file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| name.into_owned()),
        )
    } else {
        Some(name.into_owned())
    }
}

use mochi_core::paths::strip_path_prefix as strip_path_prefix_normalized;

fn breadcrumb_segments_for(
    path: &std::path::Path,
    workspace_root: Option<&std::path::Path>,
    workspace_name: Option<&str>,
    libraries: &[mochi_core::domain::Library],
) -> Vec<String> {
    let mut segments = Vec::new();
    let rel = if let Some((lib, rel)) = libraries.iter().find_map(|lib| {
        let lib_base = if Path::new(&lib.path).is_absolute() {
            PathBuf::from(&lib.path)
        } else if let Some(root) = workspace_root {
            root.join(&lib.path)
        } else {
            PathBuf::from(&lib.path)
        };
        strip_path_prefix_normalized(path, &lib_base).map(|r| (lib, r))
    }) {
        if !lib.name.trim().is_empty() {
            segments.push(lib.name.clone());
        }
        Some(rel)
    } else if let Some(rel) =
        workspace_root.and_then(|root| strip_path_prefix_normalized(path, root))
    {
        if let Some(name) = workspace_name.filter(|n| !n.trim().is_empty()) {
            segments.push(name.to_owned());
        }
        Some(rel)
    } else {
        None
    };

    if let Some(rel) = rel {
        let components: Vec<_> = rel
            .components()
            .filter_map(|c| match c {
                std::path::Component::Normal(part) => Some(part),
                _ => None,
            })
            .collect();
        for (idx, part) in components.iter().enumerate() {
            if idx + 1 == components.len() {
                if let Some(name) = breadcrumb_display_name(path) {
                    segments.push(name);
                }
            } else {
                segments.push(part.to_string_lossy().into_owned());
            }
        }
        return segments;
    }

    if let Some(parent) = path
        .parent()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
    {
        segments.push(parent);
    }
    if let Some(name) = breadcrumb_display_name(path) {
        segments.push(name);
    }
    segments
}

#[cfg(test)]
mod breadcrumb_tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn breadcrumb_includes_library_folders_and_note_stem() {
        let root = PathBuf::from("D:/vault");
        let lib_path = root.join("notes");
        let lib = mochi_core::domain::Library {
            id: "lib-1".into(),
            name: "知识库".into(),
            kind: "notes".into(),
            path: lib_path.to_string_lossy().into_owned(),
            icon: None,
            sidebar_config: None,
            created_at: String::new(),
            updated_at: String::new(),
        };
        let doc = lib_path
            .join("产品设计")
            .join("切面一")
            .join("保留的笔记.md");
        let segments = breadcrumb_segments_for(&doc, Some(&root), Some("Mochi"), &[lib]);
        assert_eq!(segments, vec!["知识库", "产品设计", "切面一", "保留的笔记"]);
    }

    #[cfg(windows)]
    #[test]
    fn breadcrumb_matches_case_insensitive_drive_and_mixed_slashes_on_windows() {
        let root = PathBuf::from(r"D:\vault");
        let lib = mochi_core::domain::Library {
            id: "lib-1".into(),
            name: "知识库".into(),
            kind: "notes".into(),
            path: "D:/vault/notes".into(),
            icon: None,
            sidebar_config: None,
            created_at: String::new(),
            updated_at: String::new(),
        };
        let doc = PathBuf::from(r"d:\vault\notes\章节A\子目录\跨盘符大小写.md");
        let segments = breadcrumb_segments_for(&doc, Some(&root), Some("Mochi"), &[lib]);
        assert_eq!(segments, vec!["知识库", "章节A", "子目录", "跨盘符大小写"]);
    }
}
