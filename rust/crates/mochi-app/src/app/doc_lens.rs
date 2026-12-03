//! 文档三视图（文稿 / 导图 / 演示）切换的应用层编排：
//! 将三视图切换统一收纳进顶栏右侧「三个点」（`⋯`）菜单，管理导图编辑向 `TextBuffer` 的原位回写、
//! 演示模式的翻页/聚光灯/激光笔交互，以及分屏多栏与侧边大纲的三视图适配。

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use super::*;
use crate::ui::doc_lens::{
    self as lens_ui, DeckBarLayout, DeckHit, DocLens, PresentationTheme, SlideStageLayout,
};

const LASER_TRAIL_LIFE: Duration = Duration::from_millis(360);
const WHEEL_SLIDE_COOLDOWN: Duration = Duration::from_millis(260);

#[derive(Default)]
pub(super) struct Registry {
    pub(super) tabs: HashMap<u64, TabLensState>,
    pub(super) more_rect: Rect,
    pub(super) more_hover: bool,
    pub(super) deck_bar_layout: DeckBarLayout,
    pub(super) deck_bar_hover: Option<DeckHit>,
    pub(super) mindmap_hover: Option<crate::ui::mindmap_view::Hit>,
    pub(super) stage_layout: SlideStageLayout,
    last_wheel_flip: Option<Instant>,
}

#[derive(Default)]
pub(super) struct TabLensState {
    pub(super) lens: DocLens,
    pub(super) mindmap: Option<crate::ui::mindmap_view::State>,
    pub(super) mindmap_meta: Option<mochi_core::markdown_mindmap::MarkdownProjectionMeta>,
    pub(super) mindmap_synced_rev: Option<u64>,
    pub(super) slides: Vec<mochi_core::markdown_mindmap::MarkdownSlide>,
    pub(super) slides_synced_rev: Option<u64>,
    pub(super) slide_index: usize,
    pub(super) slide_scroll: f32,
    pub(super) theme: PresentationTheme,
    pub(super) spotlight_enabled: bool,
    pub(super) spotlight_target: Option<(usize, usize)>,
    pub(super) laser_enabled: bool,
    pub(super) laser_trail: VecDeque<(f32, f32, Instant)>,
}

impl App {
    /// 检查当前视图和活动标签是否支持切换文稿、导图和演示模式。
    pub(super) fn supports_doc_lens(&self) -> bool {
        if !matches!(
            self.state.view,
            WorkspaceView::Editor | WorkspaceView::QuickNote
        ) {
            return false;
        }
        let Some(tab) = self.shell.active() else {
            return false;
        };
        if !matches!(tab.kind, TabKind::File { .. }) || tab.buffer().is_none() {
            return false;
        }
        match tab
            .path()
            .and_then(|p| p.extension())
            .and_then(|e| e.to_str())
        {
            None => true,
            Some(ext) => matches!(ext.to_ascii_lowercase().as_str(), "md" | "markdown" | "mc"),
        }
    }

    pub(super) fn active_doc_lens(&self) -> DocLens {
        if !self.supports_doc_lens() {
            return DocLens::Manuscript;
        }
        if self.shell.active().is_some_and(|t| t.source_mode()) {
            return DocLens::Manuscript;
        }
        let Some(tab_id) = self.shell.active_tab_id() else {
            return DocLens::Manuscript;
        };
        self.doc_lenses
            .tabs
            .get(&tab_id)
            .map(|s| s.lens)
            .unwrap_or(DocLens::Manuscript)
    }

    pub(super) fn doc_lens_mindmap_active(&self) -> bool {
        self.active_doc_lens() == DocLens::MindMap && self.content() == MainContent::Document
    }

    pub(super) fn doc_lens_presentation_active(&self) -> bool {
        self.active_doc_lens() == DocLens::Presentation && self.content() == MainContent::Document
    }

    pub(super) fn doc_lens_mindmap_state(&self) -> Option<&crate::ui::mindmap_view::State> {
        let tab_id = self.shell.active_tab_id()?;
        self.doc_lenses.tabs.get(&tab_id)?.mindmap.as_ref()
    }

    pub(super) fn doc_lens_mindmap_state_mut(
        &mut self,
    ) -> Option<&mut crate::ui::mindmap_view::State> {
        let tab_id = self.shell.active_tab_id()?;
        self.doc_lenses.tabs.get_mut(&tab_id)?.mindmap.as_mut()
    }

    pub(super) fn active_presentation_scroll(&self) -> f32 {
        let Some(tab_id) = self.shell.active_tab_id() else {
            return 0.0;
        };
        self.doc_lenses
            .tabs
            .get(&tab_id)
            .map(|s| s.slide_scroll)
            .unwrap_or(0.0)
    }

    pub(super) fn active_presentation_slide_byte_offset(&self) -> usize {
        let Some(tab_id) = self.shell.active_tab_id() else {
            return 0;
        };
        self.doc_lenses
            .tabs
            .get(&tab_id)
            .and_then(|s| s.slides.get(s.slide_index))
            .map(|sl| sl.byte_offset)
            .unwrap_or(0)
    }

    pub(super) fn doc_lens_reserved_toolbar_width(&self) -> f32 {
        // 三视图切换已收纳进工具栏右端固定的「三个点」（`Hit::More`）菜单，不再额外挤占格式栏宽度。
        0.0
    }

    pub(super) fn current_doc_lens_more_rect(&self) -> Rect {
        if !self.supports_doc_lens() || self.toolbar_area.is_empty() {
            return Rect::ZERO;
        }
        lens_ui::layout_more_button(self.toolbar_area, self.plugin_toolbar_reserved_width())
    }

    pub(super) fn current_deck_bar_layout(&self) -> DeckBarLayout {
        if !self.doc_lens_presentation_active() || self.toolbar_area.is_empty() {
            return DeckBarLayout::default();
        }
        if !self.doc_lenses.deck_bar_layout.prev_btn.is_empty()
            && self.toolbar_area.contains(
                self.doc_lenses.deck_bar_layout.prev_btn.left,
                self.toolbar_area.top + 8.0,
            )
        {
            return self.doc_lenses.deck_bar_layout.clone();
        }
        let more_rect = self.current_doc_lens_more_rect();
        let is_inkstone = self
            .shell
            .active_tab_id()
            .and_then(|id| self.doc_lenses.tabs.get(&id))
            .map(|s| match s.theme {
                PresentationTheme::Auto => self.state.dark,
                PresentationTheme::XuanPaper => false,
                PresentationTheme::Inkstone => true,
            })
            .unwrap_or(self.state.dark);
        lens_ui::layout_deck_topbar(self.toolbar_area, more_rect.left, is_inkstone)
    }

    /// 构建「三个点」弹出菜单顶部的三视图切换条目（文稿 / 导图 / 演示）。
    pub(super) fn doc_lens_menu_items(&self) -> Vec<MenuItem<MenuAction>> {
        if !self.supports_doc_lens() {
            return Vec::new();
        }
        let in_source = self.shell.active().is_some_and(|t| t.source_mode());
        let active = self.active_doc_lens();
        DocLens::ALL
            .into_iter()
            .map(|lens| {
                MenuItem::new(lens.label(), MenuAction::SelectDocLens(lens))
                    .icon(lens.icon())
                    .checked(!in_source && active == lens)
            })
            .collect()
    }

    /// 在导图、演示或源码顶栏点击「三个点」时打开三视图切换菜单（窄栏演示模式下自动收纳溢出工具）。
    pub(super) fn open_doc_lens_more_menu(&mut self, anchor: Rect) {
        use crate::ui::icons::Icon;
        let mut items = self.doc_lens_menu_items();
        if self.doc_lens_presentation_active() {
            let deck_lay = self.current_deck_bar_layout();
            let (spotlight_on, laser_on, is_inkstone) = self
                .shell
                .active_tab_id()
                .and_then(|id| self.doc_lenses.tabs.get(&id))
                .map(|s| {
                    let ink = match s.theme {
                        PresentationTheme::Auto => self.state.dark,
                        PresentationTheme::XuanPaper => false,
                        PresentationTheme::Inkstone => true,
                    };
                    (s.spotlight_enabled, s.laser_enabled, ink)
                })
                .unwrap_or((false, false, self.state.dark));
            let base_len = items.len();
            if deck_lay.spotlight_btn.is_empty() {
                let mut item = MenuItem::new(
                    mochi_i18n::text("app.doc_lens.spotlight"),
                    MenuAction::DeckAction(DeckHit::ToggleSpotlight),
                )
                .icon(Icon::SPARKLES)
                .checked(spotlight_on);
                if items.len() == base_len && base_len > 0 {
                    item = item.separated();
                }
                items.push(item);
            }
            if deck_lay.laser_btn.is_empty() {
                let mut item = MenuItem::new(
                    mochi_i18n::text("app.doc_lens.laser"),
                    MenuAction::DeckAction(DeckHit::ToggleLaser),
                )
                .icon(Icon::CIRCLE)
                .checked(laser_on);
                if items.len() == base_len && base_len > 0 {
                    item = item.separated();
                }
                items.push(item);
            }
            if deck_lay.theme_btn.is_empty() {
                let (icon, label) = if is_inkstone {
                    (Icon::MOON, mochi_i18n::text("app.doc_lens.theme_ink"))
                } else {
                    (Icon::SUN, mochi_i18n::text("app.doc_lens.theme_xuan"))
                };
                let mut item =
                    MenuItem::new(label, MenuAction::DeckAction(DeckHit::ToggleTheme)).icon(icon);
                if items.len() == base_len && base_len > 0 {
                    item = item.separated();
                }
                items.push(item);
            }
        }
        if items.is_empty() {
            return;
        }
        let anchor_rect = if anchor.is_empty() {
            self.toolbar_area
        } else {
            anchor
        };
        self.overlays.menu = Some(Menu::open_anchored(
            items,
            anchor_rect,
            self.renderer.viewport(),
        ));
        self.toolbar_menu = Some(ToolbarMenu::More);
    }

    /// 切换当前 `.md / .mc` 文档的空间透镜（`文稿` / `导图` / `演示`）。
    pub(super) fn set_active_doc_lens(&mut self, next: DocLens) {
        if !self.supports_doc_lens() {
            return;
        }
        if !self.commit_property_chip()
            || !self.commit_active_mindmap_inline_edit()
            || !self.commit_table_cell()
            || !self.commit_title()
        {
            return;
        }
        self.commit_code_title();
        self.reconcile_math_editing();
        if let Some(prev_base) = self.linked_base.take_active() {
            if let Some(entry) = self.linked_base.entries.get_mut(&prev_base) {
                let _ = entry.state.commit_inline_edit();
                entry.state.close_popup();
            }
            self.persist_linked_base(&prev_base);
        }
        self.doc.embeds.blur();
        self.toolbar_menu = None;
        self.overlays.menu = None;
        if next != DocLens::Manuscript {
            self.find = None;
        }

        if self.shell.active().is_some_and(|t| t.source_mode()) {
            self.toggle_source_mode();
        }
        let Some(tab_id) = self.shell.active_tab_id() else {
            return;
        };
        {
            let entry = self.doc_lenses.tabs.entry(tab_id).or_default();
            entry.lens = next;
            if next != DocLens::Presentation {
                entry.laser_trail.clear();
            }
        }
        self.focus = Focus::Main;
        self.editor_engaged = false;
        self.drag = None;

        match next {
            DocLens::Manuscript => {
                self.doc.hide_title(false);
                if let Some(path) = self.active_file_path() {
                    self.doc.set_code_document(&path);
                }
            }
            DocLens::MindMap => {
                self.doc.hide_title(false);
                self.ensure_mindmap_lens_synced();
            }
            DocLens::Presentation => {
                self.doc_lenses.mindmap_hover = None;
                self.ensure_presentation_slides_synced();
            }
        }
        self.invalidate_main();
    }

    fn active_doc_title_label(&self) -> String {
        self.shell
            .active()
            .and_then(|t| t.path())
            .and_then(|p| p.file_stem())
            .and_then(|s| s.to_str())
            .map(str::to_owned)
            .unwrap_or_else(|| "未命名文稿".to_owned())
    }

    pub(super) fn ensure_mindmap_lens_synced(&mut self) {
        let Some(tab_id) = self.shell.active_tab_id() else {
            return;
        };
        let Some((rev, text)) = self
            .shell
            .active()
            .and_then(|t| t.buffer())
            .map(|b| (b.revision(), b.text().to_owned()))
        else {
            return;
        };
        let needs_rebuild = self
            .doc_lenses
            .tabs
            .get(&tab_id)
            .is_none_or(|s| s.mindmap.is_none() || s.mindmap_synced_rev != Some(rev));
        if !needs_rebuild {
            return;
        }
        let title_fallback = self.active_doc_title_label();
        let (mm_doc, meta) =
            mochi_core::markdown_mindmap::markdown_to_mindmap(&title_fallback, &text);
        let entry = self.doc_lenses.tabs.entry(tab_id).or_default();
        let prev_camera = entry
            .mindmap
            .as_ref()
            .filter(|m| !m.needs_initial_fit)
            .map(|m| (m.view, m.selected.clone()));
        let mut mm_state = crate::ui::mindmap_view::State::from_document(mm_doc);
        if let Some((view, selected)) = prev_camera {
            mm_state.view = view;
            mm_state.needs_initial_fit = false;
            if let Some(sel) = selected {
                if mm_state.document.node_at(&sel).is_some() {
                    mm_state.selected = Some(sel);
                }
            }
        }
        entry.mindmap = Some(mm_state);
        entry.mindmap_meta = Some(meta);
        entry.mindmap_synced_rev = Some(rev);
    }

    /// 将 `[🌿 导图]` 透镜中的结构重排、标题改写、新增/删除分支无损同步回当前笔记的 `TextBuffer`。
    pub(super) fn sync_markdown_from_mindmap_lens(&mut self) {
        let Some(tab_id) = self.shell.active_tab_id() else {
            return;
        };
        let Some(next_markdown) = self.doc_lenses.tabs.get(&tab_id).and_then(|entry| {
            let state = entry.mindmap.as_ref()?;
            let meta = entry.mindmap_meta.as_ref()?;
            Some(mochi_core::markdown_mindmap::apply_mindmap_to_markdown(
                &state.document,
                meta,
            ))
        }) else {
            return;
        };
        let mut new_rev = None;
        if let Some(buffer) = self.shell.active_buffer_mut() {
            if buffer.text() != next_markdown {
                let len = buffer.text().len();
                buffer.replace_range(0..len, &next_markdown);
                let clamped_cursor = buffer.cursor().min(buffer.text().len());
                buffer.set_cursor(clamped_cursor, false);
                new_rev = Some(buffer.revision());
            } else {
                new_rev = Some(buffer.revision());
            }
        }
        if let Some(rev) = new_rev {
            if let Some(entry) = self.doc_lenses.tabs.get_mut(&tab_id) {
                entry.mindmap_synced_rev = Some(rev);
                if let Some(mm) = entry.mindmap.as_mut() {
                    mm.saved_document = mm.document.clone();
                }
            }
            self.after_doc_edit(false);
        }
    }

    pub(super) fn ensure_presentation_slides_synced(&mut self) {
        let Some(tab_id) = self.shell.active_tab_id() else {
            return;
        };
        let Some((rev, text)) = self
            .shell
            .active()
            .and_then(|t| t.buffer())
            .map(|b| (b.revision(), b.text().to_owned()))
        else {
            return;
        };
        let needs_rebuild = self
            .doc_lenses
            .tabs
            .get(&tab_id)
            .is_none_or(|s| s.slides.is_empty() || s.slides_synced_rev != Some(rev));
        if !needs_rebuild {
            return;
        }
        let title_fallback = self.active_doc_title_label();
        let slides = mochi_core::markdown_mindmap::split_markdown_slides(&title_fallback, &text);
        let entry = self.doc_lenses.tabs.entry(tab_id).or_default();
        entry.slides = slides;
        if entry.slide_index >= entry.slides.len() {
            entry.slide_index = entry.slides.len().saturating_sub(1);
        }
        entry.slides_synced_rev = Some(rev);
    }

    /// 当处于 `导图`、`演示` 或源码态时绘制统一高度的顶栏与右侧「三个点」（`⋯`）入口。
    pub(super) fn paint_non_manuscript_doc_topbar(&mut self, area: &mut Rect, p: &Palette) {
        self.doc_lenses.deck_bar_layout = DeckBarLayout::default();
        if !self.supports_doc_lens() {
            self.doc_lenses.more_rect = Rect::ZERO;
            self.doc_lenses.more_hover = false;
            return;
        }
        let bar = Rect::new(
            area.left,
            area.top,
            area.right,
            (area.top + toolbar::HEIGHT).min(area.bottom),
        );
        self.toolbar_area = bar;
        area.top = bar.bottom;

        let plugin_reserved = self.plugin_toolbar_reserved_width();
        let more_rect = lens_ui::layout_more_button(bar, plugin_reserved);
        let max_left_right = (more_rect.left - 6.0).max(bar.left);
        let lens = self.active_doc_lens();
        let menu_open = self.toolbar_menu == Some(ToolbarMenu::More);
        let hovered = self.doc_lenses.more_hover;

        self.list.push_clip(bar);
        match lens {
            DocLens::MindMap => {
                let doc_title = self.active_doc_title_label();
                lens_ui::paint_mindmap_lens_topbar(
                    &mut self.list,
                    bar,
                    max_left_right,
                    &doc_title,
                    p,
                );
                lens_ui::paint_more_button(&mut self.list, more_rect, hovered, menu_open, p);
            }
            DocLens::Presentation => {
                self.ensure_presentation_slides_synced();
                let tab_id = self.shell.active_tab_id().unwrap_or(0);
                let (slide_idx, slide_total, slide_title, spotlight_on, laser_on, theme_pref) =
                    self.doc_lenses
                        .tabs
                        .get(&tab_id)
                        .map(|s| {
                            let title = s
                                .slides
                                .get(s.slide_index)
                                .map(|sl| sl.title.clone())
                                .unwrap_or_default();
                            (
                                s.slide_index,
                                s.slides.len().max(1),
                                title,
                                s.spotlight_enabled,
                                s.laser_enabled,
                                s.theme,
                            )
                        })
                        .unwrap_or((0, 1, String::new(), false, false, PresentationTheme::Auto));
                let zen = lens_ui::resolve_zen_colors(p, theme_pref);
                let deck_lay = lens_ui::layout_deck_topbar(bar, max_left_right, zen.is_inkstone);
                lens_ui::paint_deck_topbar(
                    &mut self.list,
                    bar,
                    &deck_lay,
                    slide_idx,
                    slide_total,
                    &slide_title,
                    spotlight_on,
                    laser_on,
                    self.doc_lenses.deck_bar_hover,
                    &zen,
                );
                lens_ui::paint_more_button(
                    &mut self.list,
                    more_rect,
                    hovered,
                    menu_open,
                    &zen.palette,
                );
                self.doc_lenses.deck_bar_layout = deck_lay;
            }
            DocLens::Manuscript => {
                // `MainContent::Source` 模式顶栏
                let doc_title = self.active_doc_title_label();
                lens_ui::paint_mindmap_lens_topbar(
                    &mut self.list,
                    bar,
                    max_left_right,
                    &doc_title,
                    p,
                );
                lens_ui::paint_more_button(&mut self.list, more_rect, hovered, menu_open, p);
            }
        }
        self.doc_lenses.more_rect = more_rect;
        self.list.pop_clip();
    }

    pub(super) fn paint_mindmap_lens(&mut self, area: Rect, p: &Palette) {
        self.ensure_mindmap_lens_synced();
        self.editor_area = area;
        self.viewer_layout = Default::default();
        self.viewer_layout.body = area;

        let Some(tab_id) = self.shell.active_tab_id() else {
            return;
        };
        if let Some(entry) = self.doc_lenses.tabs.get_mut(&tab_id) {
            if let Some(mm) = entry.mindmap.as_mut() {
                mm.prepare_view(area);
            }
        }
        let pointer = self.window_motion.pointer_pos;
        if let Some(mm) = self
            .doc_lenses
            .tabs
            .get(&tab_id)
            .and_then(|e| e.mindmap.as_ref())
        {
            let layout = crate::ui::mindmap_view::layout(mm, area);
            let hover = pointer
                .and_then(|(px, py)| layout.hit(px, py))
                .or(self.doc_lenses.mindmap_hover);
            self.doc_lenses.mindmap_hover = hover;
            crate::ui::mindmap_view::paint(&mut self.list, area, mm, &layout, hover, p);
        }
    }

    pub(super) fn paint_presentation_lens(&mut self, area: Rect, p: &Palette) {
        self.ensure_presentation_slides_synced();
        let Some(tab_id) = self.shell.active_tab_id() else {
            return;
        };
        let Some((
            slide_idx,
            slide_total,
            slide_md,
            is_cover,
            mut slide_scroll,
            theme_pref,
            spotlight_on,
            spotlight_target,
            laser_on,
        )) = self.doc_lenses.tabs.get(&tab_id).and_then(|s| {
            let sl = s.slides.get(s.slide_index)?;
            Some((
                s.slide_index,
                s.slides.len(),
                sl.markdown.clone(),
                sl.is_cover,
                s.slide_scroll,
                s.theme,
                s.spotlight_enabled,
                s.spotlight_target,
                s.laser_enabled,
            ))
        })
        else {
            return;
        };

        let zen = lens_ui::resolve_zen_colors(p, theme_pref);
        let stage = lens_ui::layout_slide_stage(area, slide_total, is_cover);
        lens_ui::paint_slide_backdrop_and_sheet(
            &mut self.list,
            &stage,
            slide_idx,
            slide_total,
            &zen,
        );

        let content_rect = stage.content_rect;
        self.editor_area = content_rect;
        self.doc_lenses.stage_layout = stage.clone();

        let base_dir = self
            .shell
            .active()
            .and_then(|t| t.path())
            .and_then(|path| path.parent().map(Path::to_path_buf));
        self.doc.set_base_dir(base_dir.as_deref());
        // 幻灯片使用独立的文档键并隐藏文件标题，避免沿用文稿的折叠位置和表格列宽。
        let slide_doc = PathBuf::from(format!(
            "{}{tab_id}_{slide_idx}",
            crate::view::DocPane::SLIDE_DOC_PREFIX
        ));
        self.doc.set_code_document(&slide_doc);
        self.doc.set_inline_zones(Vec::new());
        self.doc.hide_title(true);
        self.doc.preview_table_cell(None);
        self.doc.set_tail_height(0.0);

        let tab_slot = self.shell.active_tab().unwrap_or(0);
        let deck_cache_tab = tab_slot ^ ((slide_idx.wrapping_add(1)) << 20);
        self.doc
            .ensure(content_rect, Some(deck_cache_tab), Some(&slide_md), None);
        self.doc.apply_outline_colors();

        let max_scroll = self.doc.max_scroll(content_rect);
        slide_scroll = slide_scroll.clamp(0.0, max_scroll);
        if let Some(entry) = self.doc_lenses.tabs.get_mut(&tab_id) {
            entry.slide_scroll = slide_scroll;
        }

        self.doc
            .paint(&mut self.list, content_rect, slide_scroll, &zen.palette);
        self.paint_code_header_controls(content_rect, slide_scroll, &zen.palette);
        self.paint_linked_bases(content_rect, slide_scroll, &zen.palette);

        if spotlight_on {
            let code_lines = self.doc.code_line_rects(content_rect, slide_scroll);
            lens_ui::paint_code_spotlight(
                &mut self.list,
                content_rect,
                &code_lines,
                spotlight_target,
                &zen,
            );
        }

        let now = Instant::now();
        let mut trail_points = Vec::new();
        if let Some(entry) = self.doc_lenses.tabs.get_mut(&tab_id) {
            while entry
                .laser_trail
                .front()
                .is_some_and(|(_, _, t)| now.saturating_duration_since(*t) >= LASER_TRAIL_LIFE)
            {
                entry.laser_trail.pop_front();
            }
            for &(lx, ly, ts) in &entry.laser_trail {
                let age = now.saturating_duration_since(ts).as_secs_f32();
                let life = (1.0 - age / LASER_TRAIL_LIFE.as_secs_f32()).clamp(0.0, 1.0);
                trail_points.push((lx, ly, life));
            }
        }
        let head = if laser_on {
            self.window_motion
                .pointer_pos
                .filter(|&(px, py)| stage.stage_rect.contains(px, py))
        } else {
            None
        };
        if !trail_points.is_empty() || head.is_some() {
            lens_ui::paint_laser_pointer(
                &mut self.list,
                stage.stage_rect,
                &trail_points,
                head,
                zen.seal_red,
            );
        }
    }

    pub(super) fn on_doc_lens_topbar_click(&mut self, x: f32, y: f32) -> bool {
        if !self.supports_doc_lens() || !self.toolbar_area.contains(x, y) {
            return false;
        }
        let in_source = self.shell.active().is_some_and(|t| t.source_mode());
        let lens = self.active_doc_lens();
        // 文稿态（非源码模式）由编辑器格式栏的 `toolbar::Hit::More` 统一接管「三个点」入口。
        if lens == DocLens::Manuscript && !in_source {
            return false;
        }
        let more_rect = self.current_doc_lens_more_rect();
        if more_rect.contains(x, y) {
            self.open_doc_lens_more_menu(more_rect);
            return true;
        }
        if lens == DocLens::Presentation {
            if let Some(hit) = self.current_deck_bar_layout().hit(x, y) {
                self.run_deck_hit(hit);
                return true;
            }
            return true;
        }
        true
    }

    pub(super) fn run_deck_hit(&mut self, hit: DeckHit) {
        let Some(tab_id) = self.shell.active_tab_id() else {
            return;
        };
        let dark_base = self.state.dark;
        if let Some(entry) = self.doc_lenses.tabs.get_mut(&tab_id) {
            match hit {
                DeckHit::PrevSlide => {
                    if entry.slide_index > 0 {
                        entry.slide_index -= 1;
                        entry.slide_scroll = 0.0;
                        entry.spotlight_target = None;
                    }
                }
                DeckHit::NextSlide => {
                    if entry.slide_index + 1 < entry.slides.len() {
                        entry.slide_index += 1;
                        entry.slide_scroll = 0.0;
                        entry.spotlight_target = None;
                    }
                }
                DeckHit::SlideDot(idx) => {
                    if idx < entry.slides.len() && idx != entry.slide_index {
                        entry.slide_index = idx;
                        entry.slide_scroll = 0.0;
                        entry.spotlight_target = None;
                    }
                }
                DeckHit::ToggleSpotlight => {
                    entry.spotlight_enabled = !entry.spotlight_enabled;
                    if !entry.spotlight_enabled {
                        entry.spotlight_target = None;
                    }
                }
                DeckHit::ToggleLaser => {
                    entry.laser_enabled = !entry.laser_enabled;
                    if !entry.laser_enabled {
                        entry.laser_trail.clear();
                    }
                }
                DeckHit::ToggleTheme => {
                    let currently_ink = match entry.theme {
                        PresentationTheme::Auto => dark_base,
                        PresentationTheme::XuanPaper => false,
                        PresentationTheme::Inkstone => true,
                    };
                    entry.theme = if currently_ink {
                        PresentationTheme::XuanPaper
                    } else {
                        PresentationTheme::Inkstone
                    };
                }
            }
        }
        self.invalidate_main();
    }

    pub(super) fn on_presentation_pointer_down(&mut self, x: f32, y: f32) -> bool {
        if !self.doc_lens_presentation_active() {
            return false;
        }
        if let Some(idx) = self.doc_lenses.stage_layout.hit_dot(x, y) {
            self.run_deck_hit(DeckHit::SlideDot(idx));
            return true;
        }
        if self.on_linked_base_click(x, y) {
            return true;
        }
        let area = self.editor_area;
        let scroll = self.active_presentation_scroll();
        if area.contains(x, y) {
            if let Some(tab_id) = self.shell.active_tab_id() {
                if let Some(slide_md) = self
                    .doc_lenses
                    .tabs
                    .get(&tab_id)
                    .and_then(|s| s.slides.get(s.slide_index))
                    .map(|sl| sl.markdown.clone())
                {
                    if let Some((code_start, code)) =
                        self.doc.code_copy_hit_at(area, &slide_md, scroll, x, y)
                    {
                        if platform::copy_to_clipboard(&code) {
                            self.craft.record_code_copied(code_start);
                            self.invalidate_main();
                        }
                        return true;
                    }
                    if let Some(target_link) = self.doc.link_at(area, &slide_md, scroll, x, y) {
                        self.open_link(&target_link);
                        return true;
                    }
                }
            }

            // 点击代码块中的某一行时，切换该行的代码行聚光灯状态。
            let code_lines = self.doc.code_line_rects(area, scroll);
            if let Some(&(block_idx, line_idx, _, _)) = code_lines
                .iter()
                .find(|(_, _, _, line_rect)| line_rect.contains(x, y))
            {
                if let Some(tab_id) = self.shell.active_tab_id() {
                    if let Some(entry) = self.doc_lenses.tabs.get_mut(&tab_id) {
                        if entry.spotlight_enabled
                            && entry.spotlight_target == Some((block_idx, line_idx))
                        {
                            entry.spotlight_enabled = false;
                            entry.spotlight_target = None;
                        } else {
                            entry.spotlight_enabled = true;
                            entry.spotlight_target = Some((block_idx, line_idx));
                        }
                    }
                }
                self.focus = Focus::Main;
                self.invalidate_main();
                return true;
            }
        }

        // 点击幻灯片宣纸两侧装裱留白可快速前后翻页（未开激光笔时）
        let stage = &self.doc_lenses.stage_layout;
        let laser_on = self
            .shell
            .active_tab_id()
            .and_then(|id| self.doc_lenses.tabs.get(&id))
            .is_some_and(|s| s.laser_enabled);
        if !laser_on && stage.stage_rect.contains(x, y) && !stage.sheet_rect.contains(x, y) {
            if x < stage.sheet_rect.left {
                self.run_deck_hit(DeckHit::PrevSlide);
            } else if x > stage.sheet_rect.right {
                self.run_deck_hit(DeckHit::NextSlide);
            }
            return true;
        }

        self.focus = Focus::Main;
        true
    }

    pub(super) fn presentation_key(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        if !self.doc_lens_presentation_active()
            || self.focus != Focus::Main
            || self.has_modal_input_scope()
        {
            return false;
        }
        if ctrl {
            return false;
        }
        match key {
            0x1b => {
                // Esc：若开着代码聚光灯或激光笔则先熄灭；否则一键退回 `[📝 文稿]`
                let cleared_tool = self.shell.active_tab_id().is_some_and(|id| {
                    self.doc_lenses.tabs.get_mut(&id).is_some_and(|s| {
                        if s.spotlight_enabled || s.laser_enabled {
                            s.spotlight_enabled = false;
                            s.spotlight_target = None;
                            s.laser_enabled = false;
                            s.laser_trail.clear();
                            true
                        } else {
                            false
                        }
                    })
                });
                if cleared_tool {
                    self.invalidate_main();
                } else {
                    self.set_active_doc_lens(DocLens::Manuscript);
                }
                true
            }
            0x27 | 0x22 | 0x4e => {
                self.run_deck_hit(DeckHit::NextSlide);
                true
            }
            0x25 | 0x21 | 0x08 | 0x50 => {
                self.run_deck_hit(DeckHit::PrevSlide);
                true
            }
            0x20 => {
                if shift {
                    self.run_deck_hit(DeckHit::PrevSlide);
                } else {
                    self.run_deck_hit(DeckHit::NextSlide);
                }
                true
            }
            0x24 => {
                self.run_deck_hit(DeckHit::SlideDot(0));
                true
            }
            0x23 => {
                let last = self
                    .shell
                    .active_tab_id()
                    .and_then(|id| self.doc_lenses.tabs.get(&id))
                    .map(|s| s.slides.len().saturating_sub(1))
                    .unwrap_or(0);
                self.run_deck_hit(DeckHit::SlideDot(last));
                true
            }
            0x26 | 0x28 => {
                let step_down = key == 0x28;
                if self.step_presentation_spotlight(step_down) {
                    return true;
                }
                let area = self.editor_area;
                let max_scroll = self.doc.max_scroll(area);
                if let Some(tab_id) = self.shell.active_tab_id() {
                    if let Some(entry) = self.doc_lenses.tabs.get_mut(&tab_id) {
                        let delta = if step_down { 72.0 } else { -72.0 };
                        entry.slide_scroll = (entry.slide_scroll + delta).clamp(0.0, max_scroll);
                        self.invalidate_main();
                    }
                }
                true
            }
            0x47 | 0x53 => {
                self.run_deck_hit(DeckHit::ToggleSpotlight);
                true
            }
            0x4c => {
                self.run_deck_hit(DeckHit::ToggleLaser);
                true
            }
            0x54 => {
                self.run_deck_hit(DeckHit::ToggleTheme);
                true
            }
            _ => false,
        }
    }

    fn step_presentation_spotlight(&mut self, down: bool) -> bool {
        let Some(tab_id) = self.shell.active_tab_id() else {
            return false;
        };
        let spotlight_on = self
            .doc_lenses
            .tabs
            .get(&tab_id)
            .is_some_and(|s| s.spotlight_enabled);
        if !spotlight_on {
            return false;
        }
        let area = self.editor_area;
        let scroll = self.active_presentation_scroll();
        let code_lines = self.doc.code_line_rects(area, scroll);
        if code_lines.is_empty() {
            return false;
        }
        let cur_target = self
            .doc_lenses
            .tabs
            .get(&tab_id)
            .and_then(|s| s.spotlight_target);
        let cur_pos = cur_target
            .and_then(|(b, l)| {
                code_lines
                    .iter()
                    .position(|&(bi, li, _, _)| bi == b && li == l)
            })
            .unwrap_or(0);
        let next_pos = if cur_target.is_none() {
            0
        } else if down {
            (cur_pos + 1).min(code_lines.len() - 1)
        } else {
            cur_pos.saturating_sub(1)
        };
        let (nb, nl, _, line_rect) = code_lines[next_pos];
        let max_scroll = self.doc.max_scroll(area);
        if let Some(entry) = self.doc_lenses.tabs.get_mut(&tab_id) {
            entry.spotlight_target = Some((nb, nl));
            if line_rect.bottom > area.bottom - 20.0 {
                entry.slide_scroll = (entry.slide_scroll
                    + (line_rect.bottom - (area.bottom - 20.0)))
                    .clamp(0.0, max_scroll);
            } else if line_rect.top < area.top + 20.0 {
                entry.slide_scroll = (entry.slide_scroll - ((area.top + 20.0) - line_rect.top))
                    .clamp(0.0, max_scroll);
            }
        }
        self.invalidate_main();
        true
    }

    pub(super) fn on_presentation_wheel(&mut self, x: f32, y: f32, delta: i16) -> bool {
        if !self.doc_lens_presentation_active() {
            return false;
        }
        let stage = self.doc_lenses.stage_layout.stage_rect;
        if !stage.contains(x, y) {
            return false;
        }
        let notches = f32::from(delta) / 120.0;
        if self.doc.embeds.wheel(x, y, notches) {
            self.invalidate_main();
            return true;
        }
        if self.on_linked_base_wheel(x, y, notches) {
            return true;
        }
        let step = notches * theme::SCROLL_STEP;
        let area = self.editor_area;
        let cur_scroll = self.active_presentation_scroll();
        if shift_down()
            && (self.doc.scroll_code(area, cur_scroll, x, y, step)
                || self.doc.scroll_table(area, cur_scroll, x, y, step))
        {
            self.invalidate_main();
            return true;
        }
        let max_scroll = self.doc.max_scroll(area);
        if max_scroll > 2.0 {
            let can_scroll_up = step > 0.0 && cur_scroll > 0.5;
            let can_scroll_down = step < 0.0 && cur_scroll < max_scroll - 0.5;
            if can_scroll_up || can_scroll_down {
                if let Some(tab_id) = self.shell.active_tab_id() {
                    if let Some(entry) = self.doc_lenses.tabs.get_mut(&tab_id) {
                        entry.slide_scroll = (cur_scroll - step).clamp(0.0, max_scroll);
                    }
                }
                self.invalidate_main();
                return true;
            }
        }

        let now = Instant::now();
        if self
            .doc_lenses
            .last_wheel_flip
            .is_none_or(|prev| now.saturating_duration_since(prev) >= WHEEL_SLIDE_COOLDOWN)
        {
            self.doc_lenses.last_wheel_flip = Some(now);
            if delta < 0 {
                self.run_deck_hit(DeckHit::NextSlide);
            } else if delta > 0 {
                self.run_deck_hit(DeckHit::PrevSlide);
            }
        }
        true
    }

    pub(super) fn on_doc_lens_pointer_move(&mut self, x: f32, y: f32) -> bool {
        let mut changed = false;
        let in_source = self.shell.active().is_some_and(|t| t.source_mode());
        let non_manuscript_topbar = self.supports_doc_lens()
            && (self.active_doc_lens() != DocLens::Manuscript || in_source);
        let more_hover = non_manuscript_topbar
            && self.toolbar_area.contains(x, y)
            && self.current_doc_lens_more_rect().contains(x, y);
        if more_hover != self.doc_lenses.more_hover {
            self.doc_lenses.more_hover = more_hover;
            changed = true;
        }

        let deck_hover = if self.doc_lens_presentation_active() && self.toolbar_area.contains(x, y)
        {
            self.current_deck_bar_layout().hit(x, y)
        } else {
            None
        };
        if deck_hover != self.doc_lenses.deck_bar_hover {
            self.doc_lenses.deck_bar_hover = deck_hover;
            changed = true;
        }

        let mm_hover = if self.doc_lens_mindmap_active() && self.editor_area.contains(x, y) {
            let area = self.editor_area;
            self.doc_lens_mindmap_state()
                .and_then(|mm| crate::ui::mindmap_view::layout(mm, area).hit(x, y))
        } else {
            None
        };
        if mm_hover != self.doc_lenses.mindmap_hover {
            self.doc_lenses.mindmap_hover = mm_hover;
            changed = true;
        }

        if self.doc_lens_presentation_active() {
            if let Some(tab_id) = self.shell.active_tab_id() {
                let stage_contains = self.doc_lenses.stage_layout.stage_rect.contains(x, y);
                if let Some(entry) = self.doc_lenses.tabs.get_mut(&tab_id) {
                    if entry.laser_enabled && stage_contains {
                        let now = Instant::now();
                        let should_push = entry
                            .laser_trail
                            .back()
                            .is_none_or(|&(lx, ly, _)| (x - lx).hypot(y - ly) >= 2.0);
                        if should_push {
                            entry.laser_trail.push_back((x, y, now));
                            while entry.laser_trail.len() > 64 {
                                entry.laser_trail.pop_front();
                            }
                        }
                        changed = true;
                    }
                }
            }
        }
        changed
    }

    pub(super) fn has_active_presentation_laser_trail(&self) -> bool {
        self.doc_lens_presentation_active()
            && self
                .shell
                .active_tab_id()
                .and_then(|id| self.doc_lenses.tabs.get(&id))
                .is_some_and(|s| !s.laser_trail.is_empty())
    }

    pub(super) fn active_outline_count(&self) -> usize {
        if let Some((headings, _, _)) = self.full_outline_for_non_manuscript() {
            headings.len()
        } else {
            self.doc.headings().len()
        }
    }

    /// 当处于导图或演示视图（或 `DocPane` 当前承载单页幻灯片切片）时，
    /// 为左/右侧栏大纲提取完整文档的干净标题列表、源码偏移与当前高亮项。
    pub(super) fn full_outline_for_non_manuscript(
        &self,
    ) -> Option<(Vec<crate::ui::document::Heading>, Vec<usize>, Option<usize>)> {
        let lens = self.active_doc_lens();
        if lens == DocLens::Manuscript && !self.doc.is_slide_document() {
            return None;
        }
        let source = self.shell.active().and_then(|t| t.buffer())?.text();
        let parsed = crate::ui::document::parse_ranged(source);
        let mut color_by_start: HashMap<usize, u32> = HashMap::new();
        if let Some(path) = self.active_file_path() {
            if let Ok(file) = mochi_core::sidecars::load_outline_colors(&path.to_string_lossy()) {
                for resolved in crate::ui::heading_colors::resolve(source, &parsed, &file.headings)
                {
                    if let Some(entry) = file.headings.get(resolved.index) {
                        color_by_start.insert(resolved.start, entry.color);
                    }
                }
            }
        }
        let mut headings = Vec::new();
        let mut offsets = Vec::new();
        for rb in &parsed.blocks {
            let (level, raw_text) = match &rb.block {
                crate::ui::document::Block::Heading { level, text } => (*level, text.as_str()),
                crate::ui::document::Block::Aligned {
                    level: lvl @ 1..=6,
                    text,
                    ..
                } => (*lvl, text.as_str()),
                _ => continue,
            };
            offsets.push(rb.start);
            headings.push(crate::ui::document::Heading {
                level,
                text: crate::ui::text::plain_heading_with_references(raw_text, &parsed.references),
                y: 0.0,
                id: None,
                color: color_by_start.get(&rb.start).copied(),
            });
        }
        let active = match lens {
            DocLens::Presentation => {
                let slide_off = self.active_presentation_slide_byte_offset();
                let next_slide_off = self
                    .shell
                    .active_tab_id()
                    .and_then(|id| self.doc_lenses.tabs.get(&id))
                    .and_then(|s| s.slides.get(s.slide_index + 1))
                    .map(|sl| sl.byte_offset)
                    .unwrap_or(usize::MAX);
                offsets
                    .iter()
                    .position(|&off| off >= slide_off && off < next_slide_off)
                    .or_else(|| {
                        let passed = offsets.partition_point(|&off| off <= slide_off);
                        passed.checked_sub(1)
                    })
            }
            DocLens::MindMap => self.doc_lens_mindmap_state().and_then(|mm| {
                let mut cur = mm.selected.clone()?;
                loop {
                    if let Some(id) = mm.document.node_id(&cur) {
                        if let Some(sec_num) = id
                            .strip_prefix("SEC_")
                            .and_then(|n| n.parse::<usize>().ok())
                        {
                            return sec_num.checked_sub(1).filter(|&idx| idx < headings.len());
                        }
                    }
                    if cur.is_empty() {
                        return None;
                    }
                    cur.pop();
                }
            }),
            DocLens::Manuscript => None,
        };
        Some((headings, offsets, active))
    }

    /// 在导图或演示模式下点击侧栏大纲时，联动定位到对应章节节点或幻灯片。
    pub(super) fn jump_lens_to_outline_heading(&mut self, index: usize) -> bool {
        let Some((_, offsets, _)) = self.full_outline_for_non_manuscript() else {
            return false;
        };
        let Some(&byte_offset) = offsets.get(index) else {
            return false;
        };
        match self.active_doc_lens() {
            DocLens::Presentation => {
                self.ensure_presentation_slides_synced();
                let Some(tab_id) = self.shell.active_tab_id() else {
                    return false;
                };
                if let Some(entry) = self.doc_lenses.tabs.get_mut(&tab_id) {
                    if entry.slides.is_empty() {
                        return false;
                    }
                    let target_slide = entry
                        .slides
                        .partition_point(|sl| sl.byte_offset <= byte_offset)
                        .saturating_sub(1);
                    entry.slide_index = target_slide;
                    entry.slide_scroll = 0.0;
                    entry.spotlight_target = None;
                }
                self.invalidate_main();
                true
            }
            DocLens::MindMap => {
                self.ensure_mindmap_lens_synced();
                let target_id = format!("SEC_{}", index + 1);
                let area = self.editor_area;
                if let Some(mm) = self.doc_lens_mindmap_state_mut() {
                    if let Some(path) = find_mindmap_path_by_id(&mm.document, &[], &target_id) {
                        for depth in 0..path.len() {
                            let _ = mm.document.set_folded(&path[..depth], false);
                        }
                        mm.selected = Some(path.clone());
                        if !area.is_empty() {
                            let lay = crate::ui::mindmap_view::layout(mm, area);
                            if let Some(node) = lay.nodes.iter().find(|n| n.path == path) {
                                mm.needs_initial_fit = false;
                                mm.view.x =
                                    f64::from((node.world_rect.left + node.world_rect.right) * 0.5);
                                mm.view.y =
                                    f64::from((node.world_rect.top + node.world_rect.bottom) * 0.5);
                            }
                        }
                    }
                }
                self.invalidate_main();
                true
            }
            DocLens::Manuscript => false,
        }
    }
}

fn find_mindmap_path_by_id(
    doc: &mochi_core::mindmap::MindMapDocument,
    path: &[usize],
    target_id: &str,
) -> Option<Vec<usize>> {
    if doc.node_id(path) == Some(target_id) {
        return Some(path.to_vec());
    }
    for child in doc.node_children(path).unwrap_or_default() {
        if let Some(found) = find_mindmap_path_by_id(doc, &child, target_id) {
            return Some(found);
        }
    }
    None
}

#[cfg(test)]
#[path = "doc_lens_tests.rs"]
mod tests;

#[cfg(test)]
mod lens_isolation_tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn presentation_slides_hide_file_title_and_properties_and_ignore_manuscript_folds() {
        // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        {
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))))
            .unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();
            let path = root.join("唯一文件名标识XYZ.md");
            let src = "# 第一幕\n\n幻灯片一正文\n\n---\n\n# 第二幕\n\n幻灯片二正文\n";
            std::fs::write(&path, src).unwrap();
            assert!(app.shell.open_file(&path));
            app.state.view = WorkspaceView::Editor;
            app.sync_state();
            app.renderer.prepare_snapshot(1280, 800, 96.0).unwrap();

            // Fold offset 0 in Manuscript
            app.doc.toggle_heading_fold(&path, 0);
            app.set_active_doc_lens(DocLens::Presentation);
            app.paint(HWND::default()).unwrap();

            assert!(app.doc.is_slide_document());
            assert_eq!(app.doc.body_top_offset(app.editor_area), 0.0);
            assert_eq!(app.doc.title_rect(app.editor_area, 0.0), Rect::ZERO);

            //Mindmap lens hover tracking triggers repaint on node hit
            app.set_active_doc_lens(DocLens::MindMap);
            app.paint(HWND::default()).unwrap();
            let node_rect = {
                let mm = app.doc_lens_mindmap_state().unwrap();
                crate::ui::mindmap_view::layout(mm, app.editor_area).nodes[0].rect
            };
            assert!(app.on_doc_lens_pointer_move(
                (node_rect.left + node_rect.right) * 0.5,
                (node_rect.top + node_rect.bottom) * 0.5,
            ));
        }
    }
}
