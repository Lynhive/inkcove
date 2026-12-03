//! 搜索命中的 span 使用 UTF-16 偏移，切 Rust 字符串前先换算。

use crate::ui::interaction::{HitList, ScrollState};
use std::collections::HashSet;

use mochi_core::search::saved::SavedSearch;
use mochi_core::search::{SearchFileGroup, SearchOptions, SearchQueryResult, SearchResultLine};

use super::draw::{hover_fill, Align, DrawList, TextStyle};
use super::icons::Icon;
use super::layout::Rect;
use super::text;
use super::theme::{self, Palette};
use super::widgets::{FieldLook, TextField};

/// 搜索面板的文件类型预设。
pub const FILE_TYPE_PRESETS: &[(&str, &str, &[&str])] = &[
    (
        "note",
        "ui.search.type.note",
        &[".md", ".mc", ".mdx", ".exam"],
    ),
    ("text", "ui.search.type.text", &[".txt"]),
    (
        "code",
        "ui.search.type.code",
        &[".ts", ".tsx", ".js", ".jsx", ".css", ".html", ".xml"],
    ),
    ("data", "ui.search.type.data", &[".json", ".yml", ".yaml"]),
];

/// 输入停顿多久才真正搜。
pub const DEBOUNCE_MS: u32 = 220;

pub const MAX_WIDTH: f32 = 768.0;
pub const AI_SESSION_PATH_PREFIX: &str = "mochi-ai-session:";
const FILE_ROW: f32 = 32.0;
const MATCH_ROW: f32 = 32.0;
const INPUT_ROW: f32 = 40.0;
const SCOPE_ROW: f32 = 26.0 + 8.0;
const OPTION_ROW: f32 = 28.0 + 10.0;
const ACTION_ROW: f32 = 28.0;
const FOOTER: f32 = 33.0;
const EMPTY_ROW: f32 = 36.0;
const SECTION_HEADER: f32 = 28.0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SearchScope {
    #[default]
    All,
    DocumentContent,
    Title,
    Session,
}

impl SearchScope {
    pub const ALL: [Self; 4] = [Self::All, Self::DocumentContent, Self::Title, Self::Session];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "全部",
            Self::DocumentContent => "文档内关键词",
            Self::Title => "按标题",
            Self::Session => "按会话",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmptySearchItem {
    Saved(usize),
    History(usize),
}

/// 列表里的一行：文件组头，或组内一条命中。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    File(usize),
    Match(usize, usize),
}

/// 搜索覆盖层的全部状态。
pub struct SearchState {
    pub query: TextField,
    pub scope: SearchScope,
    pub options: SearchOptions,
    pub filters_open: bool,
    pub collapsed: HashSet<String>,
    pub selected: usize,
    pub scroll: f32,
    pub result: Option<SearchQueryResult>,
    pub searching: bool,
    pub history: Vec<String>,
    pub saved_queries: Vec<SavedSearch>,
    pub syntax_help_open: bool,
    pub empty_selected: usize,
    pub hover: Option<SearchHit>,
    /// Inline feedback for saving and removing queries: (text, is_error).
    pub storage_message: Option<(String, bool)>,
}

impl Default for SearchState {
    fn default() -> Self {
        let mut query = TextField::localized("ui.search.query_placeholder");
        query.style = TextStyle::Search;
        SearchState {
            query,
            scope: SearchScope::All,
            options: SearchOptions::default(),
            filters_open: false,
            collapsed: HashSet::new(),
            selected: 0,
            scroll: 0.0,
            result: None,
            searching: false,
            history: Vec::new(),
            saved_queries: Vec::new(),
            syntax_help_open: false,
            empty_selected: 0,
            hover: None,
            storage_message: None,
        }
    }
}

impl SearchState {
    pub fn trimmed_query(&self) -> String {
        self.query.text().trim().to_owned()
    }

    /// Hover feedback stays independent of keyboard selection and query options.
    pub fn pointer_move(&mut self, layout: &SearchLayout, x: f32, y: f32) -> bool {
        let next = match layout.hit(x, y) {
            SearchHit::Backdrop | SearchHit::Inside | SearchHit::Input => None,
            SearchHit::SaveQuery if self.trimmed_query().is_empty() => None,
            hit => Some(hit),
        };
        let changed = self.hover != next;
        self.hover = next;
        changed
    }

    pub fn clear_hover(&mut self) -> bool {
        self.hover.take().is_some()
    }

    pub fn feedback_rect(&self, layout: &SearchLayout, x: f32, y: f32) -> Option<Rect> {
        let hit = layout.hit(x, y);
        match hit {
            SearchHit::Backdrop
            | SearchHit::Inside
            | SearchHit::Input
            | SearchHit::Row(_)
            | SearchHit::History(_)
            | SearchHit::Saved(_) => return None,
            SearchHit::SaveQuery if self.trimmed_query().is_empty() => return None,
            _ => {}
        }
        let rect = layout.rect_of(hit)?;
        if is_list_hit(hit) {
            intersection(rect, layout.list)
        } else {
            Some(rect)
        }
    }

    /// 展平成行：文件头 + 未折叠组的命中。
    pub fn rows(&self) -> Vec<RowKind> {
        let mut out = Vec::new();
        let Some(r) = &self.result else { return out };
        for (gi, g) in r.groups.iter().enumerate() {
            out.push(RowKind::File(gi));
            if self.collapsed.contains(&g.path) {
                continue;
            }
            for mi in 0..g.matches.len() {
                out.push(RowKind::Match(gi, mi));
            }
        }
        out
    }

    pub fn has_results(&self) -> bool {
        self.result
            .as_ref()
            .map(|r| !r.groups.is_empty())
            .unwrap_or(false)
    }

    /// 查询词变化时重置展开状态与选中项。
    pub fn on_query_changed(&mut self) {
        self.collapsed.clear();
        self.selected = 0;
        self.empty_selected = 0;
        self.scroll = 0.0;
        self.storage_message = None;
        if self.hover.is_some_and(is_list_hit)
            || self.hover == Some(SearchHit::SaveQuery) && self.trimmed_query().is_empty()
        {
            self.hover = None;
        }
    }

    pub fn apply_result(&mut self, result: SearchQueryResult) {
        self.result = Some(result);
        self.searching = false;
        let n = self.rows().len();
        if self.selected >= n {
            self.selected = n.saturating_sub(1);
        }
    }

    pub fn clear_results(&mut self) {
        self.result = None;
        self.searching = false;
    }

    /// 某个预设是否整组都在筛选里。
    pub fn preset_active(&self, exts: &[&str]) -> bool {
        exts.iter()
            .all(|e| self.options.extensions.iter().any(|x| x == e))
    }

    pub fn toggle_preset(&mut self, exts: &[&str]) {
        if self.preset_active(exts) {
            self.options
                .extensions
                .retain(|x| !exts.contains(&x.as_str()));
        } else {
            for e in exts {
                if !self.options.extensions.iter().any(|x| x == e) {
                    self.options.extensions.push((*e).to_owned());
                }
            }
        }
    }

    pub fn add_to_history(&mut self, q: &str) {
        if q.is_empty() {
            return;
        }
        self.history.retain(|h| h != q);
        self.history.insert(0, q.to_owned());
        self.history.truncate(20);
    }

    pub fn empty_item_count(&self) -> usize {
        self.saved_queries.len() + self.history.len().min(8)
    }

    pub fn empty_item_at(&self, index: usize) -> Option<EmptySearchItem> {
        if index < self.saved_queries.len() {
            Some(EmptySearchItem::Saved(index))
        } else {
            let history_index = index - self.saved_queries.len();
            (history_index < self.history.len().min(8))
                .then_some(EmptySearchItem::History(history_index))
        }
    }

    pub fn move_empty_selection(&mut self, delta: i32) -> bool {
        let count = self.empty_item_count();
        if count == 0 {
            return false;
        }
        self.empty_selected =
            (self.empty_selected as i32 + delta).clamp(0, count as i32 - 1) as usize;
        true
    }

    pub fn keep_empty_selection_visible(&mut self, list_height: f32, max_scroll: f32) {
        let Some(row) = self.empty_item_content_rect(self.empty_selected) else {
            return;
        };
        if row.top < self.scroll {
            self.scroll = row.top;
        } else if row.bottom > self.scroll + list_height {
            self.scroll = row.bottom - list_height;
        }
        self.scroll = ScrollState::from_max(max_scroll.max(0.0)).clamp(self.scroll);
    }

    fn empty_item_content_rect(&self, index: usize) -> Option<Rect> {
        let mut top = 8.0;
        if !self.saved_queries.is_empty() {
            top += SECTION_HEADER + 4.0;
            if index < self.saved_queries.len() {
                top += index as f32 * EMPTY_ROW;
                return Some(Rect::new(0.0, top, 1.0, top + EMPTY_ROW));
            }
            top += self.saved_queries.len() as f32 * EMPTY_ROW + 8.0;
        }
        if !self.history.is_empty() {
            top += SECTION_HEADER + 4.0;
            let history_index = index.saturating_sub(self.saved_queries.len());
            if history_index < self.history.len().min(8) {
                top += history_index as f32 * EMPTY_ROW;
                return Some(Rect::new(0.0, top, 1.0, top + EMPTY_ROW));
            }
        }
        None
    }

    /// 选中项对应的命中（文件头取组内第一条）。
    pub fn result_at(&self, row: RowKind) -> Option<&SearchResultLine> {
        let r = self.result.as_ref()?;
        match row {
            RowKind::File(g) => r.groups.get(g)?.matches.first(),
            RowKind::Match(g, m) => r.groups.get(g)?.matches.get(m),
        }
    }

    /// 选中项对应的目标路径或会话标识（即使仅标题/元数据命中无正文行也能打开）。
    pub fn target_path(&self, row: RowKind) -> Option<&str> {
        let r = self.result.as_ref()?;
        match row {
            RowKind::File(g) => r.groups.get(g).map(|grp| grp.path.as_str()),
            RowKind::Match(g, m) => r
                .groups
                .get(g)?
                .matches
                .get(m)
                .map(|line| line.path.as_str()),
        }
    }

    pub fn group_has_matches(&self, row: RowKind) -> bool {
        let Some(r) = self.result.as_ref() else {
            return false;
        };
        let gi = match row {
            RowKind::File(g) | RowKind::Match(g, _) => g,
        };
        r.groups.get(gi).is_some_and(|g| !g.matches.is_empty())
    }

    pub fn move_selection(&mut self, delta: i32) {
        let n = self.rows().len();
        if n == 0 {
            return;
        }
        self.selected = (self.selected as i32 + delta).clamp(0, n as i32 - 1) as usize;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchHit {
    Backdrop,
    Input,
    Close,
    Scope(SearchScope),
    CaseSensitive,
    WholeWord,
    Regex,
    Phrase,
    Filters,
    /// 筛选药丸；`None` 是「全部」。
    Preset(Option<usize>),
    Row(usize),
    /// 文件头左侧的折叠箭头。
    Collapse(usize),
    History(usize),
    ClearHistory,
    SaveQuery,
    SyntaxHelp,
    Saved(usize),
    RemoveSaved(usize),
    /// 内容盒里但不在任何控件上。
    Inside,
}

#[derive(Debug, Clone, Default)]
pub struct SearchLayout {
    pub panel: Rect,
    pub entries: Vec<(Rect, SearchHit)>,
    hit_entries: Vec<(Rect, SearchHit)>,
    pub list: Rect,
    pub content_height: f32,
    pub syntax_help: Option<Rect>,
    pub storage_message: Option<Rect>,
}

impl SearchLayout {
    pub fn hit(&self, x: f32, y: f32) -> SearchHit {
        if let Some((_, h)) = HitList::new(&self.hit_entries).last_at(x, y) {
            return *h;
        }
        if self.panel.contains(x, y) {
            SearchHit::Inside
        } else {
            SearchHit::Backdrop
        }
    }

    pub fn rect_of(&self, hit: SearchHit) -> Option<Rect> {
        HitList::new(&self.entries).first_rect(&hit)
    }

    pub fn max_scroll(&self) -> f32 {
        ScrollState::new(self.content_height, self.list.height()).max_offset()
    }
}

fn intersection(a: Rect, b: Rect) -> Option<Rect> {
    let visible = Rect::new(
        a.left.max(b.left),
        a.top.max(b.top),
        a.right.min(b.right),
        a.bottom.min(b.bottom),
    );
    (!visible.is_empty()).then_some(visible)
}

fn is_list_hit(hit: SearchHit) -> bool {
    matches!(
        hit,
        SearchHit::Row(_)
            | SearchHit::Collapse(_)
            | SearchHit::History(_)
            | SearchHit::ClearHistory
            | SearchHit::Saved(_)
            | SearchHit::RemoveSaved(_)
    )
}

pub fn layout(s: &SearchState, viewport: Rect) -> SearchLayout {
    let mut out = SearchLayout::default();
    if viewport.is_empty() {
        return out;
    }
    let width = MAX_WIDTH.min(viewport.width() - 32.0).max(200.0);
    let left = ((viewport.left + viewport.right) / 2.0 - width / 2.0).round();
    let top = (viewport.top + viewport.height() * 0.12).round();
    let max_h = (viewport.height() * 0.72).round();

    // ── 头部 ──
    let mut y = top + 12.0; // pt-3
    let px = left + 16.0;
    let pr = left + width - 16.0;
    let input_row = Rect::new(px, y, pr, y + INPUT_ROW);
    out.entries.push((
        Rect::new(pr - 28.0, y + 6.0, pr, y + 34.0),
        SearchHit::Close,
    ));
    out.entries.push((
        Rect::new(px + 17.0 + 8.0, y, pr - 28.0 - 8.0 - 24.0, y + INPUT_ROW),
        SearchHit::Input,
    ));
    let _ = input_row;
    y += INPUT_ROW;
    // 搜索范围切换行：全部 / 文档内关键词 / 按标题 / 按会话
    let mut sx = px;
    for scope in SearchScope::ALL {
        let sw = (text::measure(scope.label(), TextStyle::Caption) + 20.0).max(48.0);
        out.entries.push((
            Rect::new(sx, y, (sx + sw).min(pr), y + 26.0),
            SearchHit::Scope(scope),
        ));
        sx += sw + 6.0;
    }
    y += SCOPE_ROW;
    // 选项行
    let mut x = px;
    for hit in [
        SearchHit::CaseSensitive,
        SearchHit::WholeWord,
        SearchHit::Regex,
        SearchHit::Phrase,
    ] {
        out.entries.push((Rect::new(x, y, x + 28.0, y + 28.0), hit));
        x += 28.0 + 4.0;
    }
    x += 4.0 + 1.0 + 4.0; // mx-1 竖线
    let filter_w = 13.0
        + 6.0
        + text::measure(mochi_i18n::text("ui.search.file_type"), TextStyle::Caption)
        + 16.0
        + if s.options.extensions.is_empty() {
            0.0
        } else {
            text::measure(
                &format!("·{}", s.options.extensions.len()),
                TextStyle::Caption,
            ) + 4.0
        };
    out.entries
        .push((Rect::new(x, y, x + filter_w, y + 28.0), SearchHit::Filters));
    y += OPTION_ROW;
    if s.filters_open {
        y += 1.0 + 10.0;
        let mut fx = px;
        let pill = |label: &str| text::measure(label, TextStyle::Caption) + 20.0;
        let w = pill(mochi_i18n::text("ui.search.all"));
        out.entries
            .push((Rect::new(fx, y, fx + w, y + 24.0), SearchHit::Preset(None)));
        fx += w + 6.0;
        for (i, (_, label, _)) in FILE_TYPE_PRESETS.iter().enumerate() {
            let w = pill(mochi_i18n::text(label));
            out.entries.push((
                Rect::new(fx, y, fx + w, y + 24.0),
                SearchHit::Preset(Some(i)),
            ));
            fx += w + 6.0;
        }
        y += 24.0 + 10.0;
    }
    y += 4.0;
    let syntax_width = text::measure(
        mochi_i18n::text("ui.search.syntax_help"),
        TextStyle::Caption,
    ) + 18.0;
    let save_width =
        text::measure(mochi_i18n::text("ui.search.save_query"), TextStyle::Caption) + 18.0;
    let action_y = y;
    let syntax = Rect::new(px, action_y, px + syntax_width, action_y + ACTION_ROW);
    let save = Rect::new(pr - save_width, action_y, pr, action_y + ACTION_ROW);
    out.entries.push((syntax, SearchHit::SyntaxHelp));
    out.entries.push((save, SearchHit::SaveQuery));
    y += ACTION_ROW;

    // On narrow windows, keep the syntax sample on its own line so it remains
    // readable between the two labelled controls.
    if width < 420.0 {
        y += 3.0;
        y += 18.0;
    }
    if s.syntax_help_open {
        y += 4.0;
        let legacy_mode = s.options.use_regex || s.options.match_phrase;
        let help_height = if legacy_mode { 72.0 } else { 56.0 };
        out.syntax_help = Some(Rect::new(px, y, pr, y + help_height));
        y += help_height + 6.0;
    }
    if s.storage_message.is_some() {
        out.storage_message = Some(Rect::new(px, y, pr, y + 20.0));
        y += 20.0;
    }
    y += 1.0; // border-b
    let header_bottom = y;

    // ── 列表 ──
    let rows = s.rows();
    let query = s.trimmed_query();
    let content_height = if query.is_empty() {
        if s.saved_queries.is_empty() && s.history.is_empty() {
            40.0 + 16.0 + 20.0 + 8.0 + 16.0 * 2.0 + 56.0 * 2.0
        } else {
            let saved_height = if s.saved_queries.is_empty() {
                0.0
            } else {
                SECTION_HEADER + 4.0 + s.saved_queries.len() as f32 * EMPTY_ROW + 8.0
            };
            let history_height = if s.history.is_empty() {
                0.0
            } else {
                SECTION_HEADER + 4.0 + s.history.len().min(8) as f32 * EMPTY_ROW + 8.0
            };
            8.0 + saved_height + history_height
        }
    } else if rows.is_empty() {
        56.0 * 2.0 + 20.0 + 8.0 + 16.0
    } else {
        rows.iter()
            .map(|r| match r {
                RowKind::File(_) => FILE_ROW,
                RowKind::Match(..) => MATCH_ROW,
            })
            .sum()
    };
    let footer = if s.has_results() { FOOTER } else { 0.0 };
    let list_h = content_height
        .min(max_h - (header_bottom - top) - footer)
        .max(0.0);
    let list = Rect::new(left, header_bottom, left + width, header_bottom + list_h);
    out.list = list;
    out.content_height = content_height;
    let scroll = s.scroll.min(out.max_scroll()).max(0.0);

    let mut ly = list.top - scroll;
    if query.is_empty() && (!s.saved_queries.is_empty() || !s.history.is_empty()) {
        ly += 8.0;
        if !s.saved_queries.is_empty() {
            ly += SECTION_HEADER;
            ly += 4.0;
            for i in 0..s.saved_queries.len() {
                let row = Rect::new(list.left, ly, list.right, ly + EMPTY_ROW);
                out.entries.push((row, SearchHit::Saved(i)));
                let remove = Rect::new(
                    list.right - 16.0 - 48.0,
                    ly + 6.0,
                    list.right - 16.0,
                    ly + 30.0,
                );
                out.entries.push((remove, SearchHit::RemoveSaved(i)));
                ly += EMPTY_ROW;
            }
            ly += 8.0;
        }
        if !s.history.is_empty() {
            out.entries.push((
                Rect::new(
                    list.right - 16.0 - 52.0,
                    ly + 4.0,
                    list.right - 16.0,
                    ly + 24.0,
                ),
                SearchHit::ClearHistory,
            ));
            ly += SECTION_HEADER;
            ly += 4.0;
            for i in 0..s.history.len().min(8) {
                out.entries.push((
                    Rect::new(list.left, ly, list.right, ly + EMPTY_ROW),
                    SearchHit::History(i),
                ));
                ly += EMPTY_ROW;
            }
        }
    } else {
        for (i, row) in rows.iter().enumerate() {
            let h = match row {
                RowKind::File(_) => FILE_ROW,
                RowKind::Match(..) => MATCH_ROW,
            };
            let r = Rect::new(list.left, ly, list.right, ly + h);
            // 行先、箭头后：命中测试从后往前找，箭头要赢过它所在的行
            out.entries.push((r, SearchHit::Row(i)));
            if let RowKind::File(_) = row {
                out.entries.push((
                    Rect::new(
                        list.left + 12.0,
                        ly + 6.0,
                        list.left + 12.0 + 18.0,
                        ly + 26.0,
                    ),
                    SearchHit::Collapse(i),
                ));
            }
            ly += h;
        }
    }
    // 滚出列表的行不参与命中
    out.entries
        .retain(|(r, h)| !is_list_hit(*h) || r.bottom > list.top && r.top < list.bottom);
    out.hit_entries = out
        .entries
        .iter()
        .filter_map(|(r, hit)| {
            if *hit == SearchHit::SaveQuery && query.is_empty() {
                return None;
            }
            if is_list_hit(*hit) {
                intersection(*r, list).map(|visible| (visible, *hit))
            } else {
                Some((*r, *hit))
            }
        })
        .collect();
    out.panel = Rect::new(left, top, left + width, list.bottom + footer);
    out
}

/// UTF-16 偏移 → 字节偏移（span 与 JS 一致按码元计）。
fn byte_at_utf16(s: &str, units: u32) -> usize {
    super::editor::byte_offset_from_utf16(s, units as usize)
}

fn selected_control_fill(p: &Palette, hovered: bool) -> u32 {
    let fill = p.selection_background_on(p.surface_elevated);
    if hovered {
        theme::mix(p.foreground, fill, 0.06)
    } else {
        fill
    }
}

pub fn paint(
    list: &mut DrawList,
    s: &mut SearchState,
    lay: &SearchLayout,
    viewport: Rect,
    p: &Palette,
) {
    if viewport.is_empty() || lay.panel.is_empty() {
        return;
    }
    // 遮罩 bg-black/40
    list.modal_overlay(viewport, p);
    let panel = lay.panel;
    list.dialog_surface(panel, p);

    // ── 输入行 ──
    let input = lay.rect_of(SearchHit::Input).unwrap_or(Rect::ZERO);
    list.icon_centered(
        Rect::new(
            panel.left + 16.0,
            input.top,
            panel.left + 16.0 + 17.0,
            input.bottom,
        ),
        Icon::SEARCH,
        17.0,
        p.muted,
    );
    s.query.paint(list, input, true, p, FieldLook::bare());
    if s.searching {
        list.icon_centered(
            Rect::new(
                input.right + 8.0,
                input.top,
                input.right + 24.0,
                input.bottom,
            ),
            Icon::LOADER2,
            16.0,
            p.accent,
        );
    }
    if let Some(r) = lay.rect_of(SearchHit::Close) {
        let hovered = s.hover == Some(SearchHit::Close);
        if hovered {
            hover_fill(list, r, theme::RADIUS_CONTROL, p);
        }
        list.icon_centered(
            r,
            Icon::X,
            16.0,
            if hovered { p.foreground } else { p.muted },
        );
    }

    // ── 搜索范围行 ──
    for scope in SearchScope::ALL {
        let hit = SearchHit::Scope(scope);
        let Some(r) = lay.rect_of(hit) else { continue };
        let active = s.scope == scope;
        let hovered = s.hover == Some(hit);
        if active {
            list.rounded_rect(r, theme::RADIUS_CONTROL, selected_control_fill(p, hovered));
            list.rounded_border(r, theme::RADIUS_CONTROL, p.selection_border());
        } else {
            if hovered {
                hover_fill(list, r, theme::RADIUS_CONTROL, p);
            }
            list.rounded_border(
                r,
                theme::RADIUS_CONTROL,
                if hovered { p.border_strong() } else { p.border },
            );
        }
        list.text_aligned(
            r,
            scope.label(),
            TextStyle::Caption,
            if active {
                p.accent
            } else if hovered {
                p.foreground
            } else {
                p.muted
            },
            Align::Center,
        );
    }

    // ── 选项行 ──
    let toggles = [
        (
            SearchHit::CaseSensitive,
            Icon::CASE_SENSITIVE,
            s.options.case_sensitive,
        ),
        (SearchHit::WholeWord, Icon::WHOLE_WORD, s.options.whole_word),
        (SearchHit::Regex, Icon::REGEX, s.options.use_regex),
        (SearchHit::Phrase, Icon::QUOTE, s.options.match_phrase),
    ];
    for (hit, icon, active) in toggles {
        let Some(r) = lay.rect_of(hit) else { continue };
        let hovered = s.hover == Some(hit);
        if active {
            list.rounded_rect(r, theme::RADIUS_CONTROL, selected_control_fill(p, hovered));
            list.rounded_border(r, theme::RADIUS_CONTROL, p.selection_border());
        } else if hovered {
            hover_fill(list, r, theme::RADIUS_CONTROL, p);
        }
        list.icon_centered(
            r,
            icon,
            15.0,
            if active {
                p.accent
            } else if hovered {
                p.foreground
            } else {
                p.muted
            },
        );
    }
    if let Some(r) = lay.rect_of(SearchHit::Filters) {
        // 竖线 mx-1 h-4
        list.rect(
            Rect::new(r.left - 5.0, r.top + 6.0, r.left - 4.0, r.top + 22.0),
            p.border,
        );
        let active = s.filters_open || !s.options.extensions.is_empty();
        let hovered = s.hover == Some(SearchHit::Filters);
        if active {
            list.rounded_rect(r, theme::RADIUS_CONTROL, selected_control_fill(p, hovered));
        } else if hovered {
            hover_fill(list, r, theme::RADIUS_CONTROL, p);
        }
        let color = if active {
            p.accent
        } else if hovered {
            p.foreground
        } else {
            p.muted
        };
        list.icon_centered(
            Rect::new(r.left + 8.0, r.top, r.left + 21.0, r.bottom),
            Icon::SLIDERS_HORIZONTAL,
            13.0,
            color,
        );
        let mut label = mochi_i18n::text("ui.search.file_type").to_owned();
        if !s.options.extensions.is_empty() {
            label.push_str(&format!(" ·{}", s.options.extensions.len()));
        }
        list.text(
            Rect::new(r.left + 27.0, r.top, r.right, r.bottom),
            label,
            TextStyle::Caption,
            color,
        );
        // 统计（右侧）
        if let Some(res) = &s.result {
            if !res.groups.is_empty() {
                let st = &res.stats;
                let mut t = if st.total_matches == 0 {
                    mochi_i18n::message(
                        "ui.search.stats.conditions",
                        &[("files", st.total_files.to_string())],
                    )
                } else {
                    mochi_i18n::message(
                        "ui.search.stats.matches",
                        &[
                            ("files", st.total_files.to_string()),
                            ("matches", st.total_matches.to_string()),
                        ],
                    )
                };
                if st.truncated {
                    t.push_str(mochi_i18n::text("ui.search.stats.truncated"));
                }
                t.push_str(&mochi_i18n::message(
                    "ui.search.stats.duration",
                    &[("duration", st.duration_ms.to_string())],
                ));
                list.text_aligned(
                    Rect::new(r.right + 8.0, r.top, panel.right - 16.0, r.bottom),
                    t,
                    TextStyle::Caption,
                    p.muted,
                    Align::Trailing,
                );
            }
        }
    }
    // ── 筛选行 ──
    if s.filters_open {
        if let Some(first) = lay.rect_of(SearchHit::Preset(None)) {
            list.hline(
                panel.left + 16.0,
                panel.right - 16.0,
                first.top - 10.0 - 1.0,
                p.border,
            );
        }
        let paint_pill =
            |list: &mut DrawList, r: Rect, label: &str, active: bool, hovered: bool| {
                if active {
                    list.rounded_rect(r, theme::RADIUS_CONTROL, selected_control_fill(p, hovered));
                    list.rounded_border(r, theme::RADIUS_CONTROL, p.selection_border());
                } else {
                    if hovered {
                        hover_fill(list, r, theme::RADIUS_CONTROL, p);
                    }
                    list.rounded_border(
                        r,
                        theme::RADIUS_CONTROL,
                        if hovered { p.border_strong() } else { p.border },
                    );
                }
                list.text_aligned(
                    r,
                    label,
                    TextStyle::Caption,
                    if active {
                        p.accent
                    } else if hovered {
                        p.foreground
                    } else {
                        p.muted
                    },
                    Align::Center,
                );
            };
        if let Some(r) = lay.rect_of(SearchHit::Preset(None)) {
            paint_pill(
                list,
                r,
                mochi_i18n::text("ui.search.all"),
                s.options.extensions.is_empty(),
                s.hover == Some(SearchHit::Preset(None)),
            );
        }
        for (i, (_, label, exts)) in FILE_TYPE_PRESETS.iter().enumerate() {
            if let Some(r) = lay.rect_of(SearchHit::Preset(Some(i))) {
                paint_pill(
                    list,
                    r,
                    mochi_i18n::text(label),
                    s.preset_active(exts),
                    s.hover == Some(SearchHit::Preset(Some(i))),
                );
            }
        }
    }
    // ── 查询操作与语法提示 ──
    if let Some(r) = lay.rect_of(SearchHit::SyntaxHelp) {
        let active = s.syntax_help_open;
        let hovered = s.hover == Some(SearchHit::SyntaxHelp);
        if active {
            list.rounded_rect(r, theme::RADIUS_CONTROL, selected_control_fill(p, hovered));
            list.rounded_border(r, theme::RADIUS_CONTROL, p.selection_border());
        } else {
            if hovered {
                hover_fill(list, r, theme::RADIUS_CONTROL, p);
            }
            list.rounded_border(
                r,
                theme::RADIUS_CONTROL,
                if hovered { p.border_strong() } else { p.border },
            );
        }
        list.text_aligned(
            r,
            mochi_i18n::text("ui.search.syntax_help"),
            TextStyle::Caption,
            if active {
                p.accent
            } else if hovered {
                p.foreground
            } else {
                p.muted
            },
            Align::Center,
        );
    }
    if let Some(r) = lay.rect_of(SearchHit::SaveQuery) {
        let enabled = !s.trimmed_query().is_empty();
        let hovered = enabled && s.hover == Some(SearchHit::SaveQuery);
        if enabled {
            list.rounded_rect(r, theme::RADIUS_CONTROL, selected_control_fill(p, hovered));
            list.rounded_border(r, theme::RADIUS_CONTROL, p.selection_border());
        } else {
            list.rounded_border(r, theme::RADIUS_CONTROL, p.border);
        }
        list.text_aligned(
            r,
            mochi_i18n::text("ui.search.save_query"),
            TextStyle::Caption,
            if enabled {
                p.accent
            } else {
                theme::mix(p.muted, p.surface_elevated, 0.55)
            },
            Align::Center,
        );
    }
    if let (Some(syntax), Some(save)) = (
        lay.rect_of(SearchHit::SyntaxHelp),
        lay.rect_of(SearchHit::SaveQuery),
    ) {
        let example = if s.options.use_regex || s.options.match_phrase {
            mochi_i18n::text("ui.search.example.regex_notice")
        } else {
            mochi_i18n::text("ui.search.example.quick_filter")
        };
        let sample = if panel.width() < 420.0 {
            Rect::new(
                panel.left + 16.0,
                syntax.bottom + 3.0,
                panel.right - 16.0,
                syntax.bottom + 21.0,
            )
        } else {
            Rect::new(
                syntax.right + 8.0,
                syntax.top,
                save.left - 8.0,
                syntax.bottom,
            )
        };
        list.text(
            sample,
            text::ellipsize(example, TextStyle::Caption, sample.width()),
            TextStyle::Caption,
            p.muted,
        );
    }
    if let Some(r) = lay.syntax_help {
        list.rounded_rect(r, theme::RADIUS_CONTROL, p.surface_muted);
        list.rounded_border(r, theme::RADIUS_CONTROL, p.border);
        list.text(
            Rect::new(r.left + 10.0, r.top + 4.0, r.right - 10.0, r.top + 20.0),
            text::ellipsize(
                mochi_i18n::text("ui.search.example.path_status_tag"),
                TextStyle::Caption,
                r.width() - 20.0,
            ),
            TextStyle::Caption,
            p.foreground,
        );
        list.text(
            Rect::new(r.left + 10.0, r.top + 21.0, r.right - 10.0, r.top + 38.0),
            text::ellipsize(
                mochi_i18n::text("ui.search.example.task_paragraph"),
                TextStyle::Caption,
                r.width() - 20.0,
            ),
            TextStyle::Caption,
            p.muted,
        );
        list.text(
            Rect::new(r.left + 10.0, r.top + 38.0, r.right - 10.0, r.top + 55.0),
            text::ellipsize(
                mochi_i18n::text("ui.search.example.boolean"),
                TextStyle::Caption,
                r.width() - 20.0,
            ),
            TextStyle::Caption,
            p.muted,
        );
        if s.options.use_regex || s.options.match_phrase {
            list.text(
                Rect::new(r.left + 10.0, r.top + 55.0, r.right - 10.0, r.bottom - 3.0),
                mochi_i18n::text("ui.search.example.regular_mode_only"),
                TextStyle::Caption,
                p.danger,
            );
        }
    }
    if let (Some(r), Some((message, is_error))) = (lay.storage_message, &s.storage_message) {
        list.text(
            r,
            message.clone(),
            TextStyle::Caption,
            if *is_error { p.danger } else { p.accent },
        );
    }
    list.hline(panel.left, panel.right, lay.list.top - 1.0, p.border);

    // ── 列表 ──
    let lr = lay.list;
    list.push_clip(lr);
    let query = s.trimmed_query();
    let rows = s.rows();
    let selected_bg = p.selection_background_on(p.surface_elevated);
    if query.is_empty() {
        if s.saved_queries.is_empty() && s.history.is_empty() {
            let cy = lr.top + 56.0;
            list.icon_centered(
                Rect::new(lr.left, cy, lr.right, cy + 40.0),
                Icon::SEARCH,
                40.0,
                p.border,
            );
            list.text_aligned(
                Rect::new(lr.left, cy + 56.0, lr.right, cy + 76.0),
                mochi_i18n::text("ui.search.empty.title"),
                TextStyle::Label,
                p.foreground,
                Align::Center,
            );
            list.text_aligned(
                Rect::new(lr.left, cy + 84.0, lr.right, cy + 102.0),
                mochi_i18n::text("ui.search.empty.multiple_terms"),
                TextStyle::Caption,
                p.muted,
                Align::Center,
            );
            list.text_aligned(
                Rect::new(lr.left, cy + 102.0, lr.right, cy + 120.0),
                mochi_i18n::text("ui.search.empty.exact_phrase"),
                TextStyle::Caption,
                p.muted,
                Align::Center,
            );
        } else {
            let mut y = lr.top - s.scroll.min(lay.max_scroll()).max(0.0) + 8.0;
            if !s.saved_queries.is_empty() {
                list.text(
                    Rect::new(lr.left + 16.0, y, lr.right - 16.0, y + SECTION_HEADER),
                    mochi_i18n::message(
                        "ui.search.saved_queries",
                        &[("count", s.saved_queries.len().to_string())],
                    ),
                    TextStyle::Caption,
                    p.muted,
                );
                y += SECTION_HEADER + 4.0;
                for (i, saved) in s.saved_queries.iter().enumerate() {
                    let Some(r) = lay.rect_of(SearchHit::Saved(i)) else {
                        y += EMPTY_ROW;
                        continue;
                    };
                    let selected = s.empty_selected == i;
                    if selected {
                        list.rounded_rect(r, theme::RADIUS_CONTROL, selected_bg);
                    } else if s.hover == Some(SearchHit::Saved(i))
                        || s.hover == Some(SearchHit::RemoveSaved(i))
                    {
                        hover_fill(list, r, theme::RADIUS_CONTROL, p);
                    }
                    list.icon_centered(
                        Rect::new(r.left + 16.0, r.top, r.left + 29.0, r.bottom),
                        Icon::SEARCH,
                        13.0,
                        p.accent,
                    );
                    let remove = lay.rect_of(SearchHit::RemoveSaved(i)).unwrap_or(Rect::ZERO);
                    list.text(
                        Rect::new(r.left + 39.0, r.top, remove.left - 8.0, r.bottom),
                        text::ellipsize(&saved.name, TextStyle::Label, remove.left - r.left - 48.0),
                        TextStyle::Label,
                        if selected {
                            p.accent_text()
                        } else {
                            p.foreground
                        },
                    );
                    let remove_hover = s.hover == Some(SearchHit::RemoveSaved(i));
                    if remove_hover {
                        hover_fill(list, remove, theme::RADIUS_CONTROL, p);
                    }
                    let remove_color = if remove_hover { p.foreground } else { p.muted };
                    list.icon_centered(
                        Rect::new(
                            remove.left + 2.0,
                            remove.top,
                            remove.left + 14.0,
                            remove.bottom,
                        ),
                        Icon::TRASH2,
                        11.0,
                        remove_color,
                    );
                    list.text(
                        Rect::new(remove.left + 16.0, remove.top, remove.right, remove.bottom),
                        mochi_i18n::text("ui.search.delete"),
                        TextStyle::Caption,
                        remove_color,
                    );
                    y += EMPTY_ROW;
                }
                y += 8.0;
            }
            if !s.history.is_empty() {
                let header = Rect::new(lr.left + 16.0, y, lr.right - 16.0, y + SECTION_HEADER);
                list.icon_centered(
                    Rect::new(header.left, header.top, header.left + 12.0, header.bottom),
                    Icon::HISTORY,
                    12.0,
                    p.muted,
                );
                list.text(
                    Rect::new(header.left + 18.0, header.top, header.right, header.bottom),
                    mochi_i18n::text("ui.search.recent_searches"),
                    TextStyle::Caption,
                    p.muted,
                );
                if let Some(clear) = lay.rect_of(SearchHit::ClearHistory) {
                    let hovered = s.hover == Some(SearchHit::ClearHistory);
                    if hovered {
                        hover_fill(list, clear, theme::RADIUS_CONTROL, p);
                    }
                    let color = if hovered { p.foreground } else { p.muted };
                    list.icon_centered(
                        Rect::new(clear.left + 4.0, clear.top, clear.left + 15.0, clear.bottom),
                        Icon::TRASH2,
                        11.0,
                        color,
                    );
                    list.text(
                        Rect::new(clear.left + 19.0, clear.top, clear.right, clear.bottom),
                        mochi_i18n::text("ui.search.clear"),
                        TextStyle::Caption,
                        color,
                    );
                }
            }
            for i in 0..s.history.len().min(8) {
                let Some(r) = lay.rect_of(SearchHit::History(i)) else {
                    continue;
                };
                let selected = s.empty_selected == s.saved_queries.len() + i;
                if selected {
                    list.rounded_rect(r, theme::RADIUS_CONTROL, selected_bg);
                } else if s.hover == Some(SearchHit::History(i)) {
                    hover_fill(list, r, theme::RADIUS_CONTROL, p);
                }
                list.icon_centered(
                    Rect::new(r.left + 16.0, r.top, r.left + 29.0, r.bottom),
                    Icon::SEARCH,
                    13.0,
                    p.muted,
                );
                list.text(
                    Rect::new(r.left + 39.0, r.top, r.right - 16.0, r.bottom),
                    text::ellipsize(&s.history[i], TextStyle::Label, r.width() - 60.0),
                    TextStyle::Label,
                    if selected {
                        p.accent_text()
                    } else {
                        p.foreground
                    },
                );
            }
        }
    } else if s.searching && !s.has_results() {
        let cy = lr.top + 56.0;
        list.icon_centered(
            Rect::new(lr.left, cy, lr.right, cy + 32.0),
            Icon::LOADER2,
            32.0,
            p.accent,
        );
        list.text_aligned(
            Rect::new(lr.left, cy + 48.0, lr.right, cy + 68.0),
            mochi_i18n::text("ui.search.searching"),
            TextStyle::Label,
            p.muted,
            Align::Center,
        );
    } else if !s.has_results() {
        let cy = lr.top + 56.0;
        match s.result.as_ref().and_then(|r| r.error.clone()) {
            Some(err) => list.text_aligned(
                Rect::new(lr.left + 32.0, cy, lr.right - 32.0, cy + 20.0),
                err,
                TextStyle::Label,
                0xE5484D,
                Align::Center,
            ),
            None => {
                list.text_aligned(
                    Rect::new(lr.left, cy, lr.right, cy + 20.0),
                    mochi_i18n::message("ui.search.no_results", &[("query", query.clone())]),
                    TextStyle::Label,
                    p.foreground,
                    Align::Center,
                );
                list.text_aligned(
                    Rect::new(lr.left, cy + 28.0, lr.right, cy + 46.0),
                    mochi_i18n::text("ui.search.no_results_hint"),
                    TextStyle::Caption,
                    p.muted,
                    Align::Center,
                );
            }
        }
    } else if let Some(res) = &s.result {
        for (i, row) in rows.iter().enumerate() {
            let Some(r) = lay.rect_of(SearchHit::Row(i)) else {
                continue;
            };
            let selected = s.selected == i;
            if selected {
                list.rect(r, selected_bg);
            }
            match *row {
                RowKind::File(gi) => paint_file_row(
                    list,
                    r,
                    &res.groups[gi],
                    s.collapsed.contains(&res.groups[gi].path),
                    s.hover == Some(SearchHit::Collapse(i)),
                    p,
                ),
                RowKind::Match(gi, mi) => paint_match_row(list, r, &res.groups[gi].matches[mi], p),
            }
        }
    }
    list.pop_clip();

    // ── 底栏 ──
    if s.has_results() {
        let f = Rect::new(panel.left, lr.bottom, panel.right, panel.bottom);
        list.rect(f, p.surface);
        list.hline(f.left, f.right, f.top, p.border);
        list.text(
            Rect::new(f.left + 16.0, f.top, f.right, f.bottom),
            mochi_i18n::text("ui.search.footer.navigation"),
            TextStyle::Caption,
            p.muted,
        );
        list.text_aligned(
            Rect::new(f.left, f.top, f.right - 16.0, f.bottom),
            mochi_i18n::text("ui.search.footer.open_close"),
            TextStyle::Caption,
            p.muted,
            Align::Trailing,
        );
    }
}

fn directory_of(rel: &str) -> &str {
    match rel.rfind('/') {
        Some(i) => &rel[..i],
        None => "",
    }
}

fn paint_file_row(
    list: &mut DrawList,
    r: Rect,
    g: &SearchFileGroup,
    collapsed: bool,
    collapse_hover: bool,
    p: &Palette,
) {
    let mut x = r.left + 12.0;
    if collapse_hover {
        list.rounded_rect(
            Rect::new(x, r.top + 6.0, x + 18.0, r.top + 26.0),
            theme::RADIUS_CONTROL,
            p.surface_muted,
        );
    }
    list.icon_centered(
        Rect::new(x, r.top, x + 18.0, r.bottom),
        if collapsed {
            Icon::CHEVRON_RIGHT
        } else {
            Icon::CHEVRON_DOWN
        },
        14.0,
        if collapse_hover {
            p.foreground
        } else {
            p.muted
        },
    );
    x += 18.0 + 6.0;
    let (icon, color) = if g.path.starts_with(AI_SESSION_PATH_PREFIX) {
        (Icon::BOT, p.accent)
    } else if g.path.ends_with(".link.json") {
        (Icon::LINK, p.accent)
    } else {
        (Icon::FILE_TEXT, p.muted)
    };
    list.icon_centered(Rect::new(x, r.top, x + 14.0, r.bottom), icon, 14.0, color);
    x += 14.0 + 6.0;
    // Metadata-only results still represent a matching file; don't show a zero-count pill.
    let text_right = if g.match_count > 0 {
        let count = g.match_count.to_string();
        let cw = text::measure(&count, TextStyle::Caption) + 12.0;
        let pill = Rect::new(
            r.right - 12.0 - cw,
            r.top + 8.0,
            r.right - 12.0,
            r.bottom - 8.0,
        );
        list.rounded_rect(pill, theme::RADIUS_CONTROL, p.surface_muted);
        list.rounded_border(pill, theme::RADIUS_CONTROL, p.border);
        list.text_aligned(pill, count, TextStyle::Caption, p.muted, Align::Center);
        pill.left
    } else {
        r.right - 12.0
    };
    // 标题（命中标题时 accent 半粗）
    let title_color = if g.title_matched {
        p.accent
    } else {
        p.foreground
    };
    let title_w = text::measure(&g.title, TextStyle::Body).min(text_right - 8.0 - x);
    list.text_run(
        Rect::new(x, r.top, x + title_w + 2.0, r.bottom),
        text::ellipsize(&g.title, TextStyle::Body, title_w),
        TextStyle::Body,
        title_color,
        Align::Leading,
        super::text::Emphasis::Bold,
    );
    x += title_w + 6.0;
    let dir = directory_of(&g.rel_path);
    if !dir.is_empty() && text_right - 8.0 > x + 20.0 {
        list.text(
            Rect::new(x, r.top, text_right - 8.0, r.bottom),
            text::ellipsize(dir, TextStyle::Caption, text_right - 8.0 - x),
            TextStyle::Caption,
            p.muted,
        );
    }
}

fn paint_match_row(list: &mut DrawList, r: Rect, m: &SearchResultLine, p: &Palette) {
    // pl-9 = 36；行号 w-9 右对齐
    let num = Rect::new(r.left + 36.0, r.top, r.left + 36.0 + 36.0, r.bottom);
    list.text_aligned(
        num,
        if m.base_location.is_some() {
            "▦".into()
        } else {
            m.line.to_string()
        },
        TextStyle::Caption,
        p.muted,
        Align::Trailing,
    );
    let mut x = num.right + 10.0;
    let right = r.right - 16.0;
    let mark = theme::mix(p.accent, p.surface_elevated, 0.34);
    let style = TextStyle::Body;
    let pad = (r.height() - style.line_height()) / 2.0;
    // 按 span 切成普通/高亮交替片段
    let spans: Vec<(u32, u32)> = if m.spans.is_empty() {
        vec![(m.match_start, m.match_end)]
    } else {
        m.spans.iter().map(|s| (s.start, s.end)).collect()
    };
    let content = &m.content;
    let mut cursor = 0usize;
    let mut pieces: Vec<(usize, usize, bool)> = Vec::new();
    for (a, b) in spans {
        let a = byte_at_utf16(content, a).max(cursor);
        let b = byte_at_utf16(content, b).min(content.len());
        if b <= a {
            continue;
        }
        if a > cursor {
            pieces.push((cursor, a, false));
        }
        pieces.push((a, b, true));
        cursor = b;
    }
    if cursor < content.len() {
        pieces.push((cursor, content.len(), false));
    }
    for (a, b, hit) in pieces {
        if x >= right {
            break;
        }
        let piece = text::ellipsize(&content[a..b], style, right - x);
        let w = text::measure(&piece, style);
        if hit {
            list.rounded_rect(
                Rect::new(x - 1.0, r.top + pad, x + w + 1.0, r.bottom - pad),
                theme::RADIUS_CONTROL,
                mark,
            );
        }
        list.text_run(
            Rect::new(x, r.top, x + w + 2.0, r.bottom),
            piece,
            style,
            p.foreground,
            Align::Leading,
            if hit {
                super::text::Emphasis::Bold
            } else {
                super::text::Emphasis::None
            },
        );
        x += w;
    }
}

#[cfg(test)]
#[path = "search/tests.rs"]
mod tests;
