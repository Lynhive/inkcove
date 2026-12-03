//! 递归工作区分屏协调器：`Shell` 持有文档缓冲区，各窗格独立持有展示状态。
use super::*;
use crate::workspace_layout::{
    Axis, LayoutGeometry, LayoutRect, LayoutSize, NodeId, PaneId, SplitDirection, WorkspaceLayout,
};
use interaction::HeaderHover;
use serde::{Deserialize, Serialize};
mod actions;
mod interaction;
mod persistence;
use interaction::{PaneButton, TabDrag};
#[cfg(test)]
mod tests;
pub(super) const AI_TAB: u64 = u64::MAX;
const HEADER_HEIGHT: f32 = 32.0;
pub(super) const DIVIDER_HIT_HALF_WIDTH: f32 = 8.0;
pub(super) fn rect(r: LayoutRect) -> Rect {
    Rect::new(r.x, r.y, r.x + r.width, r.y + r.height)
}
fn bounds(r: Rect) -> LayoutRect {
    LayoutRect::new(r.left, r.top, r.width(), r.height())
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct ViewState {
    pub scroll: f32,
    pub source_mode: bool,
    pub selection: Option<(usize, usize)>,
    pub chunk: Option<usize>,
    #[serde(default)]
    pub viewer: Option<ViewerPosition>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) enum ViewerPosition {
    Pdf {
        scroll: f32,
        zoom: f32,
        page: Option<usize>,
    },
    Image {
        scale: f32,
        rotation: u16,
        offset: (f32, f32),
    },
    Scroll(f32),
}
impl ViewerPosition {
    fn capture(content: &viewer::Content) -> Option<Self> {
        match content {
            viewer::Content::Pdf(s) => Some(Self::Pdf {
                scroll: s.scroll,
                zoom: s.zoom,
                page: s.resume_page,
            }),
            viewer::Content::Image(s) => Some(Self::Image {
                scale: s.scale,
                rotation: s.rotation,
                offset: s.offset,
            }),
            viewer::Content::Code(s) => Some(Self::Scroll(s.scroll)),
            viewer::Content::Link(s) => Some(Self::Scroll(s.scroll)),
            _ => None,
        }
    }
    fn apply(&self, content: &mut viewer::Content) {
        match (self, content) {
            (Self::Pdf { scroll, zoom, page }, viewer::Content::Pdf(s)) => {
                s.scroll = *scroll;
                s.zoom = *zoom;
                s.resume_page = *page;
            }
            (
                Self::Image {
                    scale,
                    rotation,
                    offset,
                },
                viewer::Content::Image(s),
            ) => {
                s.scale = *scale;
                s.rotation = *rotation;
                s.offset = *offset;
            }
            (Self::Scroll(scroll), viewer::Content::Code(s)) => s.scroll = *scroll,
            (Self::Scroll(scroll), viewer::Content::Link(s)) => s.scroll = *scroll,
            _ => (),
        }
    }
    pub(super) fn is_valid(&self) -> bool {
        match self {
            Self::Pdf { scroll, zoom, .. } => {
                scroll.is_finite()
                    && *scroll >= 0.0
                    && zoom.is_finite()
                    && (0.05..=20.0).contains(zoom)
            }
            Self::Image {
                scale,
                rotation,
                offset,
            } => {
                scale.is_finite()
                    && (0.05..=20.0).contains(scale)
                    && *rotation % 90 == 0
                    && offset.0.is_finite()
                    && offset.1.is_finite()
            }
            Self::Scroll(scroll) => scroll.is_finite() && *scroll >= 0.0,
        }
    }
}
#[derive(Default)]
pub(super) struct PaneState {
    pub tab: Option<u64>,
    pub doc: DocPane,
    pub doc_lenses: super::doc_lens::Registry,
    pub source: SourcePane,
    pub area: Rect,
    pub toolbar: Rect,
    pub scroll: f32,
    pub source_mode: bool,
    pub chunk_scroll_to_end: bool,
    pub views: HashMap<u64, ViewState>,
    viewer: viewer::Layout,
    pub(super) outline: super::document_outline::Viewport,
    links: backlinks::Layout,
    ai: assistant::Layout,
    pub linked_base_rects: Vec<(Rect, String)>,
}
#[derive(Clone, Copy, Debug)]
pub(in crate::app) struct SingleTabDrag {
    pub index: usize,
    pub tab_id: u64,
    pub press_x: f32,
    pub press_y: f32,
    pub current_x: f32,
    pub current_y: f32,
    pub active: bool,
    pub target_slot: Option<usize>,
}

pub(super) struct State {
    pub layout: WorkspaceLayout,
    pub panes: HashMap<PaneId, PaneState>,
    pub geometry: LayoutGeometry,
    pub ratio: f32,
    pub full: Rect,
    pub rendering: bool,
    headers: Vec<(PaneId, Rect)>,
    tabs: Vec<(PaneId, u64, Rect, Rect)>,
    pin_tabs: Vec<(PaneId, u64, Rect)>,
    buttons: Vec<(PaneId, PaneButton, Rect)>,
    header_hover: Option<HeaderHover>,
    tab_scroll: HashMap<PaneId, f32>,
    header_active: HashMap<PaneId, (Option<u64>, f32)>,
    divider_drag: Option<NodeId>,
    tab_drag: Option<TabDrag>,
    pub(in crate::app) single_tab_drag: Option<SingleTabDrag>,
    pub last_snapshot: String,
}
impl Default for State {
    fn default() -> Self {
        Self {
            layout: WorkspaceLayout::new(None),
            panes: HashMap::new(),
            geometry: LayoutGeometry::default(),
            ratio: 0.5,
            full: Rect::ZERO,
            rendering: false,
            headers: Vec::new(),
            tabs: Vec::new(),
            pin_tabs: Vec::new(),
            buttons: Vec::new(),
            header_hover: None,
            tab_scroll: HashMap::new(),
            header_active: HashMap::new(),
            divider_drag: None,
            tab_drag: None,
            single_tab_drag: None,
            last_snapshot: String::new(),
        }
    }
}
impl App {
    pub(super) fn workspace_panes_visible(&self) -> bool {
        self.split.layout.pane_ids().len() > 1
            && matches!(
                self.state.view,
                WorkspaceView::Editor | WorkspaceView::MochiAi
            )
    }
    pub(super) fn split_header_contains(&self, x: f32, y: f32) -> bool {
        self.split.headers.iter().any(|(_, h)| h.contains(x, y))
    }
    pub(super) fn workspace_focused_rect(&self) -> Rect {
        self.split
            .geometry
            .panes
            .iter()
            .find(|g| g.pane == self.split.layout.focused_pane)
            .map(|g| rect(g.rect))
            .unwrap_or(self.editor_area)
    }
    pub(super) fn visible_workspace_paths(&self) -> Vec<PathBuf> {
        let mut paths: Vec<_> = if self.state.view == WorkspaceView::Editor {
            self.active_file_path().into_iter().collect()
        } else {
            Vec::new()
        };
        if self.workspace_panes_visible() {
            for pane in self.split.layout.panes() {
                if pane.id() == self.split.layout.focused_pane {
                    continue;
                }
                if let Some(path) = pane
                    .active_tab()
                    .and_then(|id| self.shell.tab_index_by_id(id))
                    .and_then(|i| self.shell.tabs()[i].path())
                {
                    if !paths.iter().any(|p| p == path) {
                        paths.push(path.to_path_buf());
                    }
                }
            }
        }
        paths
    }
    pub(super) fn protect_workspace_tabs(&mut self) {
        let focus = self.split.layout.focused_pane;
        let paths = self
            .split
            .layout
            .panes()
            .iter()
            .filter(|p| p.id() != focus)
            .flat_map(|p| p.tabs())
            .filter_map(|id| self.shell.tab_index_by_id(*id))
            .filter_map(|i| self.shell.tabs()[i].path().map(Path::to_path_buf))
            .collect();
        self.shell.set_protected_view_paths(paths);
    }
    pub(super) fn invalidate_workspace_panes(&mut self) {
        for pane in self.split.panes.values_mut() {
            pane.doc.invalidate();
            pane.source.invalidate();
        }
    }
    pub(super) fn reconcile_split(&mut self) {
        if self.split.rendering {
            return;
        }
        let focus = self.split.layout.focused_pane;
        let ids: Vec<_> = self
            .shell
            .tabs()
            .iter()
            .map(|t| t.id)
            .chain([AI_TAB])
            .collect();
        self.split.layout.retain_tabs(ids);
        for id in self.shell.tabs().iter().map(|t| t.id).collect::<Vec<_>>() {
            if !self
                .split
                .layout
                .panes()
                .iter()
                .any(|p| p.tabs().contains(&id))
            {
                let _ = self.split.layout.add_tab(focus, id, false);
            }
        }
        if self.split.layout.pane_ids().len() == 1 {
            if let Some(pane) = self.split.layout.pane_mut(focus) {
                let has_ai = pane.tabs.contains(&AI_TAB);
                pane.tabs = self.shell.tabs().iter().map(|t| t.id).collect();
                if has_ai {
                    pane.tabs.push(AI_TAB);
                }
                if let Some(active) = pane.active_tab {
                    if !pane.tabs.contains(&active) {
                        pane.active_tab = pane.tabs.first().copied();
                    }
                }
            }
        }
        let current = if self.state.view == WorkspaceView::MochiAi {
            Some(AI_TAB)
        } else if self.state.view == WorkspaceView::Editor {
            self.shell.active_tab_id()
        } else {
            None
        };
        if let Some(id) = current {
            let _ = self.split.layout.add_tab(focus, id, false);
            let _ = self.split.layout.select_tab(focus, id);
        }
        let panes = self.split.layout.pane_ids();
        self.split.panes.retain(|id, _| panes.contains(id));
        self.split.tab_scroll.retain(|id, _| panes.contains(id));
        self.split.header_active.retain(|id, _| panes.contains(id));
        for id in panes {
            self.split.panes.entry(id).or_default();
        }
        self.protect_workspace_tabs();
    }
    pub(super) fn remember_split_active(&mut self) {
        self.reconcile_split();
    }
    pub(super) fn toggle_tab_pin_and_sync(&mut self, index: usize) {
        let Some(tab_id) = self.shell.tabs().get(index).map(|t| t.id) else {
            return;
        };
        if !self.shell.toggle_pin_tab(index) {
            return;
        }
        let now_pinned = self
            .shell
            .tab_index_by_id(tab_id)
            .is_some_and(|i| self.shell.tabs()[i].pinned);
        for pane_id in self.split.layout.pane_ids() {
            let contains = self
                .split
                .layout
                .pane(pane_id)
                .is_some_and(|p| p.tabs().contains(&tab_id));
            if !contains {
                continue;
            }
            if now_pinned {
                let _ = self.split.layout.reorder_tab(pane_id, tab_id, 0);
                self.split.tab_scroll.insert(pane_id, 0.0);
            } else {
                let pinned_in_pane = self
                    .split
                    .layout
                    .pane(pane_id)
                    .map(|p| {
                        p.tabs()
                            .iter()
                            .filter(|&&id| {
                                id != tab_id
                                    && self
                                        .shell
                                        .tab_index_by_id(id)
                                        .is_some_and(|i| self.shell.tabs()[i].pinned)
                            })
                            .count()
                    })
                    .unwrap_or(0);
                let _ = self
                    .split
                    .layout
                    .reorder_tab(pane_id, tab_id, pinned_in_pane);
            }
        }
        if now_pinned {
            self.tabs.scroll = 0.0;
        }
        self.reconcile_split();
        self.persist_workspace_layout();
        self.sync_state();
        self.invalidate_main();
    }
    fn remember_pane_view(&mut self, pane: PaneId, selection: bool) {
        let tab = self.split.layout.pane(pane).and_then(|p| p.active_tab());
        let chunk = self
            .active_file_path()
            .and_then(|path| self.doc.navigation_chunk_for(&path));
        let viewer = self
            .viewer_tab()
            .and_then(|(_, c)| ViewerPosition::capture(c));
        let ai_scroll = self.ai_page_controller().panel.scroll;
        let state = self.split.panes.entry(pane).or_default();
        state.tab = tab;
        if tab == Some(AI_TAB) {
            state.views.entry(AI_TAB).or_default().scroll = ai_scroll;
            return;
        }
        state.scroll = self.shell.active_scroll();
        state.source_mode = self.shell.active().is_some_and(|t| t.source_mode());
        if let Some(id) = tab.filter(|id| *id != AI_TAB) {
            let view = state.views.entry(id).or_default();
            view.scroll = state.scroll;
            view.source_mode = state.source_mode;
            view.chunk = chunk;
            view.viewer = viewer;
            if selection {
                view.selection = self.shell.active().and_then(|t| t.buffer()).map(|b| {
                    let (a, z) = b.selection();
                    (if b.cursor() == a { z } else { a }, b.cursor())
                });
            }
        }
    }
    fn stash_pane(&mut self, id: PaneId, selection: bool) {
        self.cancel_document_pointer_edit();
        self.stash_pane_view(id, selection);
    }

    fn stash_pane_view(&mut self, id: PaneId, selection: bool) {
        self.remember_pane_view(id, selection);
        let ai_layout = std::mem::take(&mut self.ai_page_controller_mut().layout);
        let pane = self.split.panes.entry(id).or_default();
        pane.doc = std::mem::take(&mut self.doc);
        pane.doc_lenses = std::mem::take(&mut self.doc_lenses);
        pane.source = std::mem::take(&mut self.source);
        pane.area = self.editor_area;
        pane.toolbar = self.toolbar_area;
        pane.viewer = std::mem::take(&mut self.viewer_layout);
        pane.outline = self.outline.viewport;
        pane.links = std::mem::take(&mut self.backlinks.layout);
        pane.linked_base_rects = std::mem::take(&mut self.linked_base.rects);
        pane.ai = ai_layout;
    }
    fn load_pane(&mut self, id: PaneId, selection: bool) {
        let tab = self.split.layout.pane(id).and_then(|p| p.active_tab());
        let index = tab.and_then(|id| self.shell.tab_index_by_id(id));
        self.shell.set_active_tab_for_layout(index);
        self.state.view = if tab == Some(AI_TAB) {
            WorkspaceView::MochiAi
        } else {
            WorkspaceView::Editor
        };
        let pane = self.split.panes.entry(id).or_default();
        if let Some(view) = tab.and_then(|tab| pane.views.get(&tab)) {
            if tab == Some(AI_TAB) {
                let scroll = view.scroll;
                let ai = if self.ai_surfaces.active == ai_surfaces::Surface::Page {
                    &mut self.ai
                } else {
                    self.ai_surfaces
                        .inactive
                        .as_deref_mut()
                        .unwrap_or(&mut self.ai)
                };
                ai.panel.scroll = scroll;
                ai.panel.stick_to_bottom = false;
            }
            self.shell.set_active_scroll(view.scroll);
            if let Some(TabKind::File { source_mode, .. }) =
                self.shell.active_mut().map(|t| &mut t.kind)
            {
                *source_mode = view.source_mode;
            }
            if selection {
                if let (Some((anchor, cursor)), Some(buffer)) =
                    (view.selection, self.shell.active_buffer_mut())
                {
                    buffer.set_cursor(anchor, false);
                    buffer.set_cursor(cursor, true);
                }
            }
            if let Some(TabKind::Viewer { content, .. }) =
                self.shell.active_mut().map(|t| &mut t.kind)
            {
                if let Some(position) = &view.viewer {
                    position.apply(content);
                }
            }
            if let (Some(path), Some(chunk)) =
                (self.shell.active().and_then(|t| t.path()), view.chunk)
            {
                pane.doc.restore_navigation_chunk(path, chunk);
            }
        }
        self.doc = std::mem::take(&mut pane.doc);
        self.doc_lenses = std::mem::take(&mut pane.doc_lenses);
        self.source = std::mem::take(&mut pane.source);
        self.editor_area = pane.area;
        self.toolbar_area = pane.toolbar;
        self.viewer_layout = std::mem::take(&mut pane.viewer);
        self.outline.viewport = pane.outline;
        self.backlinks.layout = std::mem::take(&mut pane.links);
        self.linked_base.rects = std::mem::take(&mut pane.linked_base_rects);
        let ai_layout = std::mem::take(&mut pane.ai);
        self.ai_page_controller_mut().layout = ai_layout;
        if let Some(g) = self.split.geometry.panes.iter().find(|g| g.pane == id) {
            let pane_rect = rect(g.rect);
            let body = Rect::new(
                pane_rect.left,
                (pane_rect.top + HEADER_HEIGHT).min(pane_rect.bottom),
                pane_rect.right,
                pane_rect.bottom,
            );
            let content = self.content();
            let doc_lens = self.active_doc_lens();
            if content == MainContent::Document
                && doc_lens == crate::ui::doc_lens::DocLens::Manuscript
                && self.shell.active().and_then(|t| t.buffer()).is_some()
            {
                let reserved =
                    self.plugin_toolbar_reserved_width() + self.doc_lens_reserved_toolbar_width();
                let probe = Rect::new(
                    body.left,
                    body.top,
                    (body.right - reserved).max(body.left),
                    body.top + toolbar::HEIGHT,
                );
                let lay = toolbar::layout_with_more(
                    probe,
                    self.current_heading_level(),
                    crate::ui::settings_values::boolean("editor.simpleDocumentMode", true),
                    self.supports_doc_lens(),
                );
                let bar = Rect::new(body.left, body.top, body.right, body.top + lay.height);
                self.toolbar_area = bar;
                if self.editor_area.is_empty() {
                    self.editor_area = Rect::new(body.left, bar.bottom, body.right, body.bottom);
                }
            } else if matches!(content, MainContent::Document | MainContent::Source) {
                if self.toolbar_area.is_empty() {
                    self.toolbar_area =
                        Rect::new(body.left, body.top, body.right, body.top + toolbar::HEIGHT);
                }
                if self.editor_area.is_empty() {
                    self.editor_area =
                        Rect::new(body.left, self.toolbar_area.bottom, body.right, body.bottom);
                }
            } else {
                self.toolbar_area = Rect::ZERO;
                if self.editor_area.is_empty() {
                    self.editor_area = body;
                }
            }
        }
        if selection {
            self.shell.record_active_file_visit();
        }
    }
    pub(super) fn focus_workspace_pane(&mut self, id: PaneId) -> bool {
        let old = self.split.layout.focused_pane;
        if old == id {
            return true;
        }
        if self.split.layout.pane(id).is_none()
            || !self.commit_title()
            || !self.commit_table_cell()
            || !self.commit_active_mindmap_inline_edit()
        {
            return false;
        }
        let _ = self.commit_property_chip();
        self.deactivate_active_linked_base();
        if let Some(buffer) = self.shell.active_buffer_mut() {
            buffer.cancel_composition();
        }
        self.stash_pane(old, true);
        let _ = self.split.layout.focus(id);
        self.load_pane(id, true);
        self.refresh_open_folder_bases();
        self.find = None;
        self.toolbar_hover = None;
        self.toolbar_menu = None;
        self.viewer_hover = None;
        self.editor_engaged = false;
        self.editor_ai.invalidate();
        self.focus = Focus::Main;
        self.sync_state();
        true
    }
    pub(super) fn select_workspace_tab(&mut self, pane: PaneId, tab: u64) -> bool {
        if !self.focus_workspace_pane(pane) || !self.commit_title() || !self.commit_table_cell() {
            return false;
        }
        let _ = self.commit_property_chip();
        self.deactivate_active_linked_base();
        self.stash_pane(pane, true);
        let _ = self.split.layout.select_tab(pane, tab);
        self.load_pane(pane, true);
        self.refresh_open_folder_bases();
        self.find = None;
        self.editor_engaged = false;
        self.sync_state();
        self.persist_workspace_layout();
        true
    }
    pub(super) fn split_workspace(&mut self, direction: SplitDirection, tab: Option<u64>) -> bool {
        if !self.commit_title() || !self.commit_table_cell() {
            return false;
        }
        let _ = self.commit_property_chip();
        self.deactivate_active_linked_base();
        if !matches!(
            self.state.view,
            WorkspaceView::Editor | WorkspaceView::MochiAi
        ) {
            self.state.view = WorkspaceView::Editor;
        }
        self.reconcile_split();
        let old = self.split.layout.focused_pane;
        self.stash_pane(old, true);
        match self.split.layout.split(old, direction, tab) {
            Ok(id) => {
                if self.split.layout.pane_ids().len() == 2
                    && (self.split.ratio - 0.5).abs() > f32::EPSILON
                {
                    if let Ok(geometry) = self.split.layout.geometry(
                        LayoutRect::new(0.0, 0.0, 1200.0, 800.0),
                        LayoutSize::new(180.0, 120.0),
                        6.0,
                        5.0,
                    ) {
                        if let Some(divider) = geometry.dividers.first() {
                            let _ = self.split.layout.set_divider_ratio(
                                divider.id,
                                self.split.ratio,
                                divider.parent_rect,
                                LayoutSize::new(180.0, 120.0),
                                6.0,
                            );
                        }
                    }
                }
                if let Some(tab) = tab {
                    if let Some(view) = self
                        .split
                        .panes
                        .get(&old)
                        .and_then(|p| p.views.get(&tab))
                        .cloned()
                    {
                        self.split
                            .panes
                            .entry(id)
                            .or_default()
                            .views
                            .insert(tab, view);
                    }
                }
                self.load_pane(id, true);
                self.focus = Focus::Main;
                self.find = None;
                self.editor_engaged = false;
                self.sync_state();
                self.persist_workspace_layout();
                true
            }
            Err(error) => {
                self.load_pane(old, true);
                self.show_global_error_in(
                    crate::ui::notifications::Category::System,
                    mochi_i18n::message("app.split.create_failed", &[("error", error.to_string())]),
                );
                false
            }
        }
    }
    pub(super) fn split_to_right(&mut self, path: PathBuf) {
        let tab = self
            .shell
            .tabs()
            .iter()
            .find(|t| {
                t.path()
                    .is_some_and(|open| mochi_core::paths::paths_equal(open, &path))
            })
            .map(|t| t.id);
        self.split_workspace(SplitDirection::Right, tab);
    }
    pub(super) fn focus_other_editor(&mut self) -> bool {
        self.focus_next_workspace_pane(false)
    }
    pub(super) fn focus_next_workspace_pane(&mut self, previous: bool) -> bool {
        let ids = self.split.layout.pane_ids();
        let i = ids
            .iter()
            .position(|id| *id == self.split.layout.focused_pane)
            .unwrap_or(0);
        self.focus_workspace_pane(ids[(i + if previous { ids.len() - 1 } else { 1 }) % ids.len()])
    }
    pub(super) fn close_split_view(&mut self) -> bool {
        if self.split.layout.pane_ids().len() == 1 {
            return true;
        }
        if !self.commit_title()
            || !self.commit_table_cell()
            || !self.commit_active_mindmap_inline_edit()
        {
            return false;
        }
        let _ = self.commit_property_chip();
        self.deactivate_active_linked_base();
        let id = self.split.layout.focused_pane;
        self.stash_pane(id, true);
        if let Ok(removed) = self.split.layout.remove_pane(id) {
            let destination = self.split.layout.focused_pane;
            for tab in removed.tabs() {
                let _ = self.split.layout.add_tab(destination, *tab, false);
            }
            if let Some(removed_state) = self.split.panes.remove(&id) {
                let target = self.split.panes.entry(destination).or_default();
                for (tab, view) in removed_state.views {
                    target.views.entry(tab).or_insert(view);
                }
                for (tab, lens_state) in removed_state.doc_lenses.tabs {
                    target.doc_lenses.tabs.entry(tab).or_insert(lens_state);
                }
            }
            self.load_pane(destination, true);
            self.focus = Focus::Main;
            self.find = None;
            self.editor_engaged = false;
            self.sync_state();
            self.persist_workspace_layout();
        }
        true
    }
    pub(super) fn clear_split_state(&mut self) {
        self.split = State::default();
        self.outline.viewport.visible = None;
        self.reconcile_split();
    }
    pub(super) fn finish_other_chunk_navigation(&mut self) {
        for pane in self.split.panes.values_mut() {
            if pane.chunk_scroll_to_end && !pane.doc.is_loading() {
                pane.scroll = pane.doc.max_scroll(pane.area);
                if let Some(view) = pane.tab.and_then(|t| pane.views.get_mut(&t)) {
                    view.scroll = pane.scroll;
                }
                pane.chunk_scroll_to_end = false;
            }
        }
    }
    pub(super) fn paint_main(&mut self, chrome: &Chrome, p: &Palette) {
        self.reconcile_split();
        let area = chrome.tree.rect(chrome.editor);
        if !self.workspace_panes_visible() {
            self.split.geometry = LayoutGeometry::default();
            self.paint_main_content(chrome, area, p);
            return;
        }
        self.split.full = area;
        self.split.geometry = self
            .split
            .layout
            .geometry(bounds(area), LayoutSize::new(180.0, 120.0), 6.0, 5.0)
            .unwrap_or_default();
        self.split.headers.clear();
        self.split.tabs.clear();
        self.split.pin_tabs.clear();
        self.split.buttons.clear();
        let geometry = self.split.geometry.clone();
        let focus = self.split.layout.focused_pane;
        self.stash_pane_view(focus, true);
        let find = self.find.take();
        let title = self.title_editing.take();
        let code_title = self.code_title_editing.take();
        let math = self.math_editing.take();
        let cell = self.table_editing.take();
        let input_focus = self.focus;
        let engaged = self.editor_engaged;
        let pointer = self.block_pointer;
        let hover = self.toolbar_hover.take();
        let toolbar_menu = self.toolbar_menu.take();
        let viewer_hover = self.viewer_hover.take();
        let ai_hover = (
            self.ai.panel.hover_message.take(),
            self.ai.panel.hover_content.take(),
            self.ai.panel.hover_hit.take(),
            self.ai.panel.hover_content_hit,
        );
        self.ai.panel.hover_content_hit = false;
        self.focus = Focus::SidebarSearch;
        self.editor_engaged = false;
        self.block_pointer = None;
        self.split.rendering = true;
        for g in geometry.panes.iter().filter(|g| g.pane != focus) {
            self.load_pane(g.pane, false);
            let body = self.paint_workspace_header(g.pane, rect(g.rect), p);
            self.list.push_clip(body);
            self.paint_main_content(chrome, body, p);
            self.list.pop_clip();
            self.stash_pane_view(g.pane, false);
        }
        self.load_pane(focus, false);
        self.split.rendering = false;
        self.find = find;
        self.title_editing = title;
        self.code_title_editing = code_title;
        self.math_editing = math;
        self.table_editing = cell;
        self.focus = input_focus;
        self.editor_engaged = engaged;
        self.block_pointer = pointer;
        self.toolbar_hover = hover;
        self.toolbar_menu = toolbar_menu;
        self.viewer_hover = viewer_hover;
        (
            self.ai.panel.hover_message,
            self.ai.panel.hover_content,
            self.ai.panel.hover_hit,
            self.ai.panel.hover_content_hit,
        ) = ai_hover;
        if let Some(g) = geometry.panes.iter().find(|g| g.pane == focus) {
            let body = self.paint_workspace_header(focus, rect(g.rect), p);
            self.list.push_clip(body);
            self.paint_main_content(chrome, body, p);
            self.list.pop_clip();
        }
        for g in &geometry.dividers {
            self.list.rect(rect(g.rect), p.border);
        }
        self.paint_workspace_drop(p);
    }
}
