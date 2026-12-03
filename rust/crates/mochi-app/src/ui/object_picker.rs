//! 只返回对象选择结果，不打开系统对话框，也不执行挂载或写入。

use crate::ui::interaction::{HitList, ScrollState};
use mochi_core::object_reference::{ObjectCandidate, ObjectKind, ObjectReference, ObjectScope};

use super::draw::{DrawList, TextStyle};
use super::icons::Icon;
use super::layout::Rect;
use super::text;
use super::theme::Palette;
use super::widgets::{FieldKey, FieldLook, TextField};

mod refresh;
pub(crate) use refresh::reconcile_candidates;

pub const MAX_RESULTS: usize = 100;
const PANEL_MAX_WIDTH: f32 = 680.0;
const PANEL_MAX_HEIGHT: f32 = 680.0;
const PANEL_RADIUS: f32 = 12.0;
const HEADER_HEIGHT: f32 = 132.0;
const SCOPE_HEIGHT: f32 = 34.0;
const SELECTED_HEIGHT: f32 = 48.0;
const ROW_HEIGHT: f32 = 48.0;
const FOOTER_HEIGHT: f32 = 54.0;
const COMPACT_FOOTER_HEIGHT: f32 = 48.0;
const PADDING: f32 = 18.0;

/// 选择器里的一个命中目标。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Backdrop,
    Inside,
    Query,
    Close,
    Scope(ObjectScope),
    GenerateDocument,
    Ancestor(mochi_core::agenda::Kind),
    Selected(usize),
    ClearSelected,
    Candidate(usize),
    Cancel,
    Confirm,
}

/// 绘制、鼠标输入与测试共用的几何。
#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub panel: Rect,
    pub title: Rect,
    pub description: Rect,
    pub query: Rect,
    pub scopes: Vec<(Rect, ObjectScope)>,
    pub selected: Rect,
    pub clear_selected: Rect,
    pub list: Rect,
    pub footer: Rect,
    pub entries: Vec<(Rect, Hit)>,
    pub content_height: f32,
    pub compact: bool,
}

impl Layout {
    pub fn hit(&self, x: f32, y: f32) -> Hit {
        HitList::new(&self.entries)
            .last_at(x, y)
            .map(|(_, hit)| *hit)
            .unwrap_or_else(|| {
                if self.panel.contains(x, y) {
                    Hit::Inside
                } else {
                    Hit::Backdrop
                }
            })
    }

    pub fn max_scroll(&self) -> f32 {
        ScrollState::new(self.content_height, self.list.height()).max_offset()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyResult {
    Edited,
    Moved,
    Submit,
    Cancel,
    Ignored,
}

/// 可搜索、可多选的选择器状态。
#[derive(Debug, Clone)]
pub struct State {
    pub title: String,
    pub description: String,
    pub query: TextField,
    pub candidates: Vec<ObjectCandidate>,
    pub scope: ObjectScope,
    /// 把行和粘贴的链接限定为工作区文档对象。AI 文件挂载和 Document
    /// 字段会置起这个标志；通用引用字段保持关闭，
    /// 日程和 AI 对象才能继续被选。
    pub documents_only: bool,
    pub agenda_items_only: bool,
    pub agenda_document_files: bool,
    pub ancestor_options: mochi_core::agenda::documents::AncestorOptions,
    /// URL 按插入顺序保存，确保多维表格单元格的差异保持稳定。
    pub selected: Vec<String>,
    pub scroll: f32,
    pub selected_row: usize,
    pub hover: Option<Hit>,
    keyboard_row_focus: bool,
}

impl State {
    pub fn new(
        title: impl Into<String>,
        description: impl Into<String>,
        candidates: Vec<ObjectCandidate>,
        selected: impl IntoIterator<Item = String>,
    ) -> Self {
        let mut query = TextField::localized("surfaces.picker.query");
        query.style = TextStyle::Label;
        let mut state = Self {
            title: title.into(),
            description: description.into(),
            query,
            candidates,
            scope: ObjectScope::All,
            documents_only: false,
            agenda_items_only: false,
            agenda_document_files: false,
            ancestor_options: Default::default(),
            selected: Vec::new(),
            scroll: 0.0,
            selected_row: 0,
            hover: None,
            keyboard_row_focus: false,
        };
        for url in selected {
            state.select_url(url);
        }
        state
    }

    pub fn for_references(
        candidates: Vec<ObjectCandidate>,
        selected: impl IntoIterator<Item = String>,
    ) -> Self {
        Self::new(
            mochi_i18n::text("surfaces.picker.title"),
            mochi_i18n::text("surfaces.picker.description"),
            candidates,
            selected,
        )
    }

    pub fn for_ai_mount(
        candidates: Vec<ObjectCandidate>,
        selected: impl IntoIterator<Item = String>,
    ) -> Self {
        let mut state = Self::new(
            mochi_i18n::text("surfaces.picker.attach_title"),
            mochi_i18n::text("surfaces.picker.attach_description"),
            candidates,
            selected,
        );
        state.set_documents_only(true);
        state
    }

    pub fn set_documents_only(&mut self, enabled: bool) {
        self.documents_only = enabled;
        if enabled {
            self.scope = ObjectScope::Files;
            self.selected.retain(|url| {
                ObjectReference::parse(url).is_some_and(|reference| reference.is_document())
            });
        }
        self.query_changed();
    }

    pub fn set_agenda_items_only(&mut self) {
        self.documents_only = false;
        self.agenda_items_only = true;
        self.scope = ObjectScope::Todos;
        self.query_changed();
    }

    pub fn set_agenda_document_files(&mut self) {
        self.set_documents_only(true);
        self.agenda_document_files = true;
        self.query_changed();
    }

    fn accepts_kind(&self, kind: ObjectKind) -> bool {
        if self.agenda_document_files && kind != ObjectKind::Document {
            return false;
        }
        if self.agenda_items_only && kind.scope() != ObjectScope::Schedule {
            return false;
        }
        (!self.documents_only
            || matches!(
                kind,
                ObjectKind::Document | ObjectKind::Directory | ObjectKind::Block
            ))
            && self.scope.accepts(kind)
    }

    fn accepts_reference(&self, reference: &ObjectReference) -> bool {
        self.accepts_kind(reference.kind)
    }

    fn select_url(&mut self, url: String) {
        if ObjectReference::parse(&url).is_some_and(|reference| self.accepts_reference(&reference))
            && !self.selected.iter().any(|item| item == &url)
        {
            self.selected.push(url);
        }
    }

    pub fn selected_urls(&self) -> Vec<String> {
        self.selected.clone()
    }

    pub fn is_selected(&self, url: &str) -> bool {
        self.selected.iter().any(|item| item == url)
    }

    pub fn toggle_url(&mut self, url: &str) {
        if let Some(index) = self.selected.iter().position(|item| item == url) {
            self.selected.remove(index);
        } else if ObjectReference::parse(url)
            .is_some_and(|reference| self.accepts_reference(&reference))
        {
            self.selected.push(url.to_owned());
        }
    }

    pub fn set_scope(&mut self, scope: ObjectScope) {
        if self.scope != scope {
            self.scope = scope;
            self.scroll = 0.0;
            self.selected_row = 0;
            self.hover = None;
        }
    }

    pub fn query_changed(&mut self) {
        self.scroll = 0.0;
        self.selected_row = 0;
        self.hover = None;
        self.keyboard_row_focus = false;
    }

    fn matching_candidates(&self) -> Vec<(usize, ObjectCandidate)> {
        let query = self.query.text().trim();
        let mut rows = self
            .candidates
            .iter()
            .enumerate()
            .filter(|(_, candidate)| self.accepts_kind(candidate.kind) && candidate.matches(query))
            .map(|(index, candidate)| (index, candidate.clone()))
            .collect::<Vec<_>>();
        if let Some(reference) = ObjectReference::parse(query) {
            if self.accepts_reference(&reference)
                && !rows.iter().any(|(_, candidate)| candidate.url == query)
            {
                rows.insert(
                    0,
                    (
                        usize::MAX,
                        ObjectCandidate::new(
                            query,
                            reference.display_label(),
                            reference.kind.label(),
                            reference.kind,
                        ),
                    ),
                );
            }
        }
        rows
    }

    /// 搜索候选，并把合法的粘贴 Mochi 链接只收录一次。UI 会限制渲染
    /// 行数，`filtered_candidate_count` 暴露完整的匹配数，
    /// 底栏才能说明还有更多结果。
    pub fn filtered_candidates(&self) -> Vec<(usize, ObjectCandidate)> {
        let mut rows = self.matching_candidates();
        rows.truncate(MAX_RESULTS);
        rows
    }

    pub fn filtered_candidate_count(&self) -> usize {
        self.matching_candidates().len()
    }

    pub fn visible_count(&self) -> usize {
        self.filtered_candidates().len()
    }

    pub fn toggle_row(&mut self, row: usize) -> bool {
        let Some((_, candidate)) = self.filtered_candidates().get(row).cloned() else {
            return false;
        };
        let url = candidate.url;
        self.toggle_url(&url);
        self.selected_row = row.min(self.visible_count().saturating_sub(1));
        true
    }

    pub fn remove_selected(&mut self, index: usize) -> bool {
        if index >= self.selected.len() {
            return false;
        }
        self.selected.remove(index);
        true
    }

    pub fn move_selection(&mut self, delta: i32) -> bool {
        let count = self.visible_count();
        if count == 0 {
            self.selected_row = 0;
            return false;
        }
        let next = (self.selected_row as i32 + delta).clamp(0, count as i32 - 1) as usize;
        let changed = next != self.selected_row;
        self.selected_row = next;
        changed
    }

    pub fn key(&mut self, key: u16, shift: bool, ctrl: bool) -> KeyResult {
        use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_ESCAPE, VK_RETURN, VK_UP};
        match key {
            k if k == VK_DOWN.0 => {
                self.move_selection(1);
                self.keyboard_row_focus = true;
                KeyResult::Moved
            }
            k if k == VK_UP.0 => {
                self.move_selection(-1);
                self.keyboard_row_focus = true;
                KeyResult::Moved
            }
            k if k == VK_RETURN.0 => {
                if ctrl {
                    KeyResult::Submit
                } else {
                    if self.visible_count() > 0 {
                        self.toggle_row(self.selected_row);
                    }
                    KeyResult::Edited
                }
            }
            k if k == VK_ESCAPE.0 => KeyResult::Cancel,
            _ => match self.query.key(key, shift, ctrl) {
                FieldKey::Edited => {
                    self.query_changed();
                    KeyResult::Edited
                }
                FieldKey::Submit => KeyResult::Submit,
                FieldKey::Cancel => KeyResult::Cancel,
                FieldKey::Ignored => KeyResult::Ignored,
            },
        }
    }

    pub fn char(&mut self, character: char) -> bool {
        let changed = self.query.char(character);
        if changed {
            self.query_changed();
        }
        changed
    }

    pub fn click(&mut self, layout: &Layout, x: f32, y: f32) -> PickerAction {
        match layout.hit(x, y) {
            Hit::Backdrop | Hit::Close | Hit::Cancel => PickerAction::Cancel,
            Hit::Confirm => PickerAction::Confirm(self.selected_urls()),
            Hit::GenerateDocument => PickerAction::GenerateDocument,
            Hit::Ancestor(kind) => {
                use mochi_core::agenda::Kind;
                match kind {
                    Kind::Goal => self.ancestor_options.goals = !self.ancestor_options.goals,
                    Kind::Wish => self.ancestor_options.wishes = !self.ancestor_options.wishes,
                    Kind::Project => {
                        self.ancestor_options.projects = !self.ancestor_options.projects
                    }
                    _ => {}
                }
                PickerAction::Changed
            }
            Hit::Scope(scope) => {
                self.keyboard_row_focus = false;
                self.set_scope(scope);
                PickerAction::Changed
            }
            Hit::Selected(index) => {
                self.keyboard_row_focus = false;
                self.remove_selected(index);
                PickerAction::Changed
            }
            Hit::ClearSelected => {
                self.keyboard_row_focus = false;
                self.selected.clear();
                self.hover = None;
                PickerAction::Changed
            }
            Hit::Candidate(index) => {
                self.keyboard_row_focus = false;
                if self.toggle_row(index) {
                    PickerAction::Changed
                } else {
                    PickerAction::None
                }
            }
            Hit::Query | Hit::Inside => {
                self.keyboard_row_focus = false;
                PickerAction::FocusQuery
            }
        }
    }

    pub fn hover(&mut self, layout: &Layout, x: f32, y: f32) -> bool {
        self.keyboard_row_focus = false;
        let next = match layout.hit(x, y) {
            Hit::Backdrop | Hit::Inside | Hit::Query => None,
            hit => Some(hit),
        };
        let changed = next != self.hover;
        self.hover = next;
        changed
    }

    pub fn scroll_by(&mut self, layout: &Layout, notches: f32) {
        self.scroll = ScrollState::from_max(layout.max_scroll())
            .clamp(self.scroll - notches * ROW_HEIGHT * 3.0);
        self.hover = None;
    }

    pub fn reveal_selected_row(&mut self, layout: &Layout) {
        if layout.list.height() <= 0.0 || self.visible_count() == 0 {
            self.scroll = ScrollState::from_max(layout.max_scroll()).clamp(self.scroll);
            return;
        }
        let top = self.selected_row as f32 * ROW_HEIGHT;
        if top < self.scroll {
            self.scroll = top;
        } else if top + ROW_HEIGHT > self.scroll + layout.list.height() {
            self.scroll = top + ROW_HEIGHT - layout.list.height();
        }
        self.scroll = ScrollState::from_max(layout.max_scroll()).clamp(self.scroll);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickerAction {
    None,
    Changed,
    FocusQuery,
    Cancel,
    Confirm(Vec<String>),
    GenerateDocument,
}

pub fn layout(state: &State, viewport: Rect) -> Layout {
    let mut layout = Layout::default();
    if viewport.is_empty() {
        return layout;
    }
    // 紧凑窗口下，桌面最小尺寸必须让位于实际视口；
    // 否则面板会超出命中测试表面，关闭/确认按钮点不到。
    let width = PANEL_MAX_WIDTH.min((viewport.width() - 16.0).max(1.0));
    let height = PANEL_MAX_HEIGHT.min((viewport.height() - 16.0).max(1.0));
    let left = ((viewport.left + viewport.right - width) / 2.0).round();
    let top = ((viewport.top + viewport.bottom - height) / 2.0).round();
    let panel = Rect::new(left, top, left + width, top + height);
    layout.panel = panel;
    layout.compact = panel.width() < 480.0 || panel.height() < 380.0;
    // 背景遮罩在命中栈中必须低于所有控件。条目按从后向前检查，
    // 把遮罩放在最后会吞掉本该给面板的点击，对话框就像卡死了。
    layout.entries.push((viewport, Hit::Backdrop));
    layout.entries.push((panel, Hit::Inside));
    layout.title = Rect::new(
        panel.left + PADDING,
        panel.top + if layout.compact { 8.0 } else { 14.0 },
        panel.right - 58.0,
        panel.top + if layout.compact { 32.0 } else { 42.0 },
    );
    layout.description = Rect::new(
        panel.left + PADDING,
        panel.top + if layout.compact { 34.0 } else { 44.0 },
        panel.right - PADDING,
        panel.top + if layout.compact { 48.0 } else { 60.0 },
    );
    layout.entries.push((
        Rect::new(
            panel.right - 42.0,
            panel.top + 12.0,
            panel.right - 14.0,
            panel.top + 40.0,
        ),
        Hit::Close,
    ));

    layout.query = Rect::new(
        panel.left + PADDING,
        panel.top + if layout.compact { 52.0 } else { 64.0 },
        panel.right - PADDING,
        panel.top + if layout.compact { 86.0 } else { 102.0 },
    );
    layout.entries.push((layout.query, Hit::Query));
    let header_height = if layout.compact { 96.0 } else { HEADER_HEIGHT };
    let scope_height = if layout.compact { 30.0 } else { SCOPE_HEIGHT };
    let footer_height = if layout.compact {
        COMPACT_FOOTER_HEIGHT
    } else {
        FOOTER_HEIGHT
    };
    let mut y = panel.top + header_height;
    let scopes_width = panel.width() - PADDING * 2.0;
    let scopes: &[ObjectScope] = if state.agenda_items_only {
        &ObjectScope::AGENDA
    } else if state.documents_only {
        &[ObjectScope::Files]
    } else {
        &ObjectScope::ALL
    };
    let scope_gap = if layout.compact { 2.0 } else { 0.0 };
    let scope_width = ((scopes_width - scope_gap * (scopes.len().saturating_sub(1) as f32))
        / scopes.len() as f32)
        .max(0.0);
    let mut x = panel.left + PADDING;
    for &scope in scopes {
        let rect = Rect::new(
            x,
            y,
            (x + scope_width).min(panel.right - PADDING),
            y + scope_height,
        );
        if !rect.is_empty() {
            layout.scopes.push((rect, scope));
            layout.entries.push((rect, Hit::Scope(scope)));
        }
        x += scope_width + scope_gap;
    }
    y += scope_height + if layout.compact { 4.0 } else { 8.0 };
    if state.agenda_document_files {
        let rect = Rect::new(panel.left + PADDING, y, panel.right - PADDING, y + 30.0);
        layout.entries.push((rect, Hit::GenerateDocument));
        y += 36.0;
    }
    if state.agenda_items_only {
        let width = (panel.width() - PADDING * 2.0) / 3.0;
        for (index, kind) in [
            mochi_core::agenda::Kind::Goal,
            mochi_core::agenda::Kind::Wish,
            mochi_core::agenda::Kind::Project,
        ]
        .into_iter()
        .enumerate()
        {
            let x = panel.left + PADDING + index as f32 * width;
            layout.entries.push((
                Rect::new(x, y, x + width - 3.0, y + 30.0),
                Hit::Ancestor(kind),
            ));
        }
        y += 36.0;
    }

    let footer_top = panel.bottom - footer_height;
    let selected_height = if layout.compact {
        40.0
    } else {
        SELECTED_HEIGHT
    };
    let selection_fits = footer_top - y >= selected_height + 4.0 + ROW_HEIGHT;
    if !state.selected.is_empty() && selection_fits {
        layout.selected = Rect::new(
            panel.left + PADDING,
            y,
            panel.right - PADDING,
            y + selected_height,
        );
        layout.clear_selected = Rect::new(
            layout.selected.right - 60.0,
            layout.selected.top + 6.0,
            layout.selected.right - 8.0,
            layout.selected.bottom - 6.0,
        );
        for (index, rect, _) in selected_chips(state, selected_chips_area(&layout)) {
            layout.entries.push((rect, Hit::Selected(index)));
        }
        layout
            .entries
            .push((layout.clear_selected, Hit::ClearSelected));
        y += selected_height + 4.0;
    } else if !state.selected.is_empty() {
        let cancel_left = panel.right - 190.0;
        layout.clear_selected = Rect::new(
            panel.left + PADDING,
            footer_top + (footer_height - 28.0) / 2.0,
            (panel.left + PADDING + 52.0).min(cancel_left - 4.0),
            footer_top + (footer_height + 28.0) / 2.0,
        );
        if !layout.clear_selected.is_empty() {
            layout
                .entries
                .push((layout.clear_selected, Hit::ClearSelected));
        }
    }

    layout.list = Rect::new(
        panel.left + PADDING,
        y,
        panel.right - PADDING,
        (footer_top - 1.0).max(y),
    );
    layout.footer = Rect::new(panel.left, footer_top, panel.right, panel.bottom);
    let rows = state.filtered_candidates().len();
    layout.content_height = rows as f32 * ROW_HEIGHT;
    for row in 0..rows {
        let top = layout.list.top + row as f32 * ROW_HEIGHT - state.scroll;
        let bottom = top + ROW_HEIGHT;
        if bottom <= layout.list.top || top >= layout.list.bottom {
            continue;
        }
        let clipped_top = top.max(layout.list.top);
        let clipped_bottom = bottom.min(layout.list.bottom);
        if clipped_bottom > clipped_top {
            layout.entries.push((
                Rect::new(
                    layout.list.left,
                    clipped_top,
                    layout.list.right,
                    clipped_bottom,
                ),
                Hit::Candidate(row),
            ));
        }
    }
    let cancel = Rect::new(
        panel.right - 190.0,
        footer_top + 10.0,
        panel.right - 104.0,
        panel.bottom - 10.0,
    );
    let confirm = Rect::new(
        panel.right - 96.0,
        footer_top + 10.0,
        panel.right - PADDING,
        panel.bottom - 10.0,
    );
    layout.entries.push((cancel, Hit::Cancel));
    layout.entries.push((confirm, Hit::Confirm));
    layout
}

fn kind_icon(kind: ObjectKind) -> Icon {
    match kind {
        ObjectKind::Document | ObjectKind::Block => Icon::FILE_TEXT,
        ObjectKind::PdfAnnotation => Icon::FILE,
        ObjectKind::Directory => Icon::FOLDER,
        ObjectKind::Record => Icon::TABLE,
        ObjectKind::Task
        | ObjectKind::Event
        | ObjectKind::Wish
        | ObjectKind::Goal
        | ObjectKind::Routine
        | ObjectKind::Project => Icon::CALENDAR_DAYS,
        ObjectKind::AiSession | ObjectKind::AiMessage => Icon::SPARKLES,
    }
}

fn compact_scope_label(scope: ObjectScope) -> &'static str {
    match scope {
        ObjectScope::All => mochi_i18n::text("surfaces.picker.all"),
        ObjectScope::Files => mochi_i18n::text("surfaces.picker.files"),
        ObjectScope::Records => mochi_i18n::text("surfaces.picker.records"),
        ObjectScope::Schedule => mochi_i18n::text("surfaces.picker.schedule"),
        ObjectScope::Ai => "AI",
        _ => scope.label(),
    }
}

fn candidate_checkbox(row: Rect) -> Rect {
    Rect::new(
        row.left + 8.0,
        row.top + 15.0,
        row.left + 26.0,
        row.top + 33.0,
    )
}

fn selected_chips_area(layout: &Layout) -> Rect {
    Rect::new(
        layout.selected.left,
        layout.selected.top,
        layout.clear_selected.left - 4.0,
        layout.selected.bottom,
    )
}

fn clear_selected_is_in_footer(layout: &Layout) -> bool {
    !layout.clear_selected.is_empty()
        && layout.clear_selected.top >= layout.footer.top
        && layout.clear_selected.bottom <= layout.footer.bottom
}

fn footer_status_rect(layout: &Layout) -> Rect {
    let left = if clear_selected_is_in_footer(layout) {
        layout.clear_selected.right + 8.0
    } else {
        layout.footer.left + PADDING
    };
    Rect::new(
        left,
        layout.footer.top,
        (layout.footer.right - 198.0).max(left),
        layout.footer.bottom,
    )
}

fn selected_chips(state: &State, area: Rect) -> Vec<(usize, Rect, String)> {
    let mut chips = Vec::new();
    let mut x = area.left + 8.0;
    for (index, url) in state.selected.iter().enumerate() {
        if x + 28.0 > area.right {
            break;
        }
        let label = ObjectReference::parse(url)
            .map(|reference| reference.display_label())
            .unwrap_or_else(|| url.clone());
        let width = (text::measure(&label, TextStyle::Tiny) + 26.0)
            .max(28.0)
            .min(area.right - x);
        chips.push((
            index,
            Rect::new(x, area.top + 8.0, x + width, area.bottom - 8.0),
            label,
        ));
        x += width + 5.0;
    }
    chips
}

pub fn paint(state: &mut State, list: &mut DrawList, viewport: Rect, p: &Palette) {
    let layout = layout(state, viewport);
    if layout.panel.is_empty() {
        return;
    }
    list.modal_overlay(viewport, p);
    list.dialog_surface(layout.panel, p);
    list.text(layout.title, &state.title, TextStyle::Large, p.foreground);
    if let Some((close, _)) = layout.entries.iter().find(|(_, hit)| *hit == Hit::Close) {
        let hovered = state.hover == Some(Hit::Close);
        if hovered {
            list.hover_fill(*close, 5.0, p);
        }
        list.icon_centered(
            *close,
            Icon::X,
            17.0,
            if hovered { p.foreground } else { p.muted },
        );
    }
    if !state.description.is_empty() {
        list.text(
            layout.description,
            text::ellipsize(
                &state.description,
                TextStyle::Tiny,
                layout.panel.width() - PADDING * 2.0,
            ),
            TextStyle::Tiny,
            p.muted,
        );
    }
    state
        .query
        .paint(list, layout.query, true, p, FieldLook::dialog(p));
    for (rect, scope) in &layout.scopes {
        let active = *scope == state.scope;
        if active || state.hover == Some(Hit::Scope(*scope)) {
            list.rounded_rect(
                *rect,
                6.0,
                if active {
                    p.selection_background()
                } else {
                    p.surface_muted
                },
            );
        }
        let label = if layout.compact {
            compact_scope_label(*scope)
        } else {
            scope.label()
        };
        list.text(
            Rect::new(rect.left + 4.0, rect.top, rect.right - 4.0, rect.bottom),
            text::ellipsize(
                label,
                if layout.compact {
                    TextStyle::Tiny
                } else {
                    TextStyle::Caption
                },
                (rect.width() - 8.0).max(0.0),
            ),
            if layout.compact {
                TextStyle::Tiny
            } else {
                TextStyle::Caption
            },
            if active { p.accent_text() } else { p.muted },
        );
    }
    for (rect, hit) in &layout.entries {
        let (label, selected) = match hit {
            Hit::GenerateDocument => (
                mochi_i18n::text("agenda_documents.generate").to_owned(),
                false,
            ),
            Hit::Ancestor(kind) => {
                use mochi_core::agenda::Kind;
                let selected = match kind {
                    Kind::Goal => state.ancestor_options.goals,
                    Kind::Wish => state.ancestor_options.wishes,
                    Kind::Project => state.ancestor_options.projects,
                    _ => false,
                };
                (
                    mochi_i18n::message(
                        "agenda_documents.attach_ancestor",
                        &[("kind", kind.label().to_owned())],
                    ),
                    selected,
                )
            }
            _ => continue,
        };
        if selected || state.hover.as_ref() == Some(hit) {
            list.rounded_rect(*rect, 5.0, p.selection_background());
        }
        let label = if matches!(hit, Hit::Ancestor(_)) {
            format!("{} {label}", if selected { "☑" } else { "☐" })
        } else {
            format!("+ {label}")
        };
        list.text(
            *rect,
            text::ellipsize(&label, TextStyle::Tiny, rect.width().max(0.0)),
            TextStyle::Tiny,
            if selected {
                p.accent_text()
            } else {
                p.foreground
            },
        );
    }
    if !layout.selected.is_empty() {
        list.rounded_rect(layout.selected, 6.0, p.surface_muted);
        for (_, chip, label) in selected_chips(state, selected_chips_area(&layout)) {
            list.rounded_rect(chip, 5.0, p.selection_background());
            list.text(
                Rect::new(chip.left + 7.0, chip.top, chip.right - 18.0, chip.bottom),
                text::ellipsize(&label, TextStyle::Tiny, (chip.width() - 24.0).max(4.0)),
                TextStyle::Tiny,
                p.accent_text(),
            );
            list.text(
                Rect::new(chip.right - 15.0, chip.top, chip.right - 4.0, chip.bottom),
                "×",
                TextStyle::Tiny,
                p.muted,
            );
        }
        if state.hover == Some(Hit::ClearSelected) {
            list.rounded_rect(layout.clear_selected, 5.0, p.surface_elevated);
            list.rounded_border(layout.clear_selected, 5.0, p.border_strong());
        }
        list.text(
            layout.clear_selected,
            mochi_i18n::text("surfaces.picker.clear"),
            TextStyle::Tiny,
            if state.hover == Some(Hit::ClearSelected) {
                p.foreground
            } else {
                p.muted
            },
        );
    } else if !layout.clear_selected.is_empty() {
        if state.hover == Some(Hit::ClearSelected) {
            list.hover_fill(layout.clear_selected, 5.0, p);
            list.rounded_border(layout.clear_selected, 5.0, p.border_strong());
        }
        list.text(
            layout.clear_selected,
            mochi_i18n::text("surfaces.picker.clear"),
            TextStyle::Tiny,
            if state.hover == Some(Hit::ClearSelected) {
                p.foreground
            } else {
                p.muted
            },
        );
    }
    list.push_clip(layout.list);
    for (row, (_, candidate)) in state.filtered_candidates().iter().enumerate() {
        let top = layout.list.top + row as f32 * ROW_HEIGHT - state.scroll;
        let rect = Rect::new(layout.list.left, top, layout.list.right, top + ROW_HEIGHT);
        if rect.bottom <= layout.list.top || rect.top >= layout.list.bottom {
            continue;
        }
        let selected = state.is_selected(&candidate.url);
        let keyboard_focus = state.keyboard_row_focus && state.selected_row == row;
        if selected || state.hover == Some(Hit::Candidate(row)) || keyboard_focus {
            list.rounded_rect(
                rect.inset(super::layout::Edges {
                    left: 2.0,
                    top: 2.0,
                    right: 2.0,
                    bottom: 2.0,
                }),
                6.0,
                if selected {
                    p.selection_background()
                } else {
                    p.surface_muted
                },
            );
        }
        if keyboard_focus {
            list.rounded_border(
                rect.inset(super::layout::Edges {
                    left: 2.0,
                    top: 2.0,
                    right: 2.0,
                    bottom: 2.0,
                }),
                6.0,
                p.focus_ring(),
            );
        }
        let check = candidate_checkbox(rect);
        if selected {
            list.rounded_rect(check, 5.0, p.selection_background());
            list.rounded_border(check, 5.0, p.border_strong());
            list.text(check, "✓", TextStyle::Tiny, p.accent_text());
        } else {
            list.rounded_border(check, 5.0, p.border_strong());
        }
        list.icon_centered(
            Rect::new(
                rect.left + 32.0,
                rect.top + 8.0,
                rect.left + 52.0,
                rect.bottom - 8.0,
            ),
            kind_icon(candidate.kind),
            16.0,
            p.muted,
        );
        list.text(
            Rect::new(
                rect.left + 60.0,
                rect.top + 5.0,
                rect.right - 10.0,
                rect.top + 24.0,
            ),
            text::ellipsize(&candidate.title, TextStyle::Caption, rect.width() - 70.0),
            TextStyle::Caption,
            p.foreground,
        );
        list.text(
            Rect::new(
                rect.left + 60.0,
                rect.top + 25.0,
                rect.right - 10.0,
                rect.bottom - 4.0,
            ),
            text::ellipsize(
                &format!("{} · {}", candidate.kind.label(), candidate.description),
                TextStyle::Tiny,
                rect.width() - 70.0,
            ),
            TextStyle::Tiny,
            p.muted,
        );
    }
    list.pop_clip();
    if state.filtered_candidates().is_empty() {
        list.text(
            Rect::new(
                layout.list.left + 12.0,
                layout.list.top + 26.0,
                layout.list.right - 12.0,
                layout.list.top + 56.0,
            ),
            if state.query.text().trim().is_empty() {
                mochi_i18n::text("surfaces.picker.empty")
            } else {
                mochi_i18n::text("surfaces.picker.no_matches")
            },
            TextStyle::Caption,
            p.muted,
        );
    }
    list.hline(
        layout.footer.left,
        layout.footer.right,
        layout.footer.top,
        p.border,
    );
    let total = state.filtered_candidate_count();
    let shown = state.filtered_candidates().len();
    let footer_label = if layout.compact {
        mochi_i18n::message(
            "surfaces.picker.selected",
            &[("count", state.selected.len().to_string())],
        )
    } else if total > shown {
        mochi_i18n::message(
            "surfaces.picker.limited",
            &[
                ("count", state.selected.len().to_string()),
                ("shown", shown.to_string()),
                ("total", total.to_string()),
            ],
        )
    } else {
        mochi_i18n::message(
            "surfaces.picker.total",
            &[
                ("count", state.selected.len().to_string()),
                ("total", total.to_string()),
            ],
        )
    };
    let footer_status = footer_status_rect(&layout);
    list.text(
        footer_status,
        text::ellipsize(
            &footer_label,
            TextStyle::Tiny,
            footer_status.width().max(0.0),
        ),
        TextStyle::Tiny,
        p.muted,
    );
    if state.hover == Some(Hit::Cancel) {
        list.rounded_rect(
            Rect::new(
                layout.footer.right - 190.0,
                layout.footer.top + 10.0,
                layout.footer.right - 104.0,
                layout.footer.bottom - 10.0,
            ),
            6.0,
            p.surface_muted,
        );
    }
    list.text(
        Rect::new(
            layout.footer.right - 184.0,
            layout.footer.top + 10.0,
            layout.footer.right - 110.0,
            layout.footer.bottom - 10.0,
        ),
        mochi_i18n::text("surfaces.picker.cancel"),
        TextStyle::Caption,
        p.foreground,
    );
    list.glass_button(
        Rect::new(
            layout.footer.right - 96.0,
            layout.footer.top + 10.0,
            layout.footer.right - PADDING,
            layout.footer.bottom - 10.0,
        ),
        6.0,
        p,
        state.hover == Some(Hit::Confirm),
    );
    list.text(
        Rect::new(
            layout.footer.right - 88.0,
            layout.footer.top + 10.0,
            layout.footer.right - PADDING - 8.0,
            layout.footer.bottom - 10.0,
        ),
        mochi_i18n::text("surfaces.picker.confirm"),
        TextStyle::Caption,
        p.button_foreground(),
    );
}

#[cfg(test)]
mod tests {
    #[test]
    fn selected_chip_remove_hits_follow_the_painted_text_width() {
        use super::*;
        let mut state = State::new(
            "选择对象",
            "",
            vec![],
            [
                "inkcove://open?path=notes%2Fa.md&label=较长的中文文档名称".to_owned(),
                "inkcove://open?path=notes%2Fb.md&label=second".to_owned(),
            ],
        );
        let viewport = Rect::from_size(0.0, 0.0, 1200.0, 800.0);
        let lay = layout(&state, viewport);
        let chips = selected_chips(&state, selected_chips_area(&lay));
        let second = chips[1].1;
        assert_eq!(
            lay.hit(second.right - 9.0, second.top + 10.0),
            Hit::Selected(1)
        );
        state.click(&lay, second.right - 9.0, second.top + 10.0);
        assert_eq!(state.selected.len(), 1);
        let lay = layout(&state, viewport);
        let first = selected_chips(&state, selected_chips_area(&lay))[0].1;
        state.click(&lay, first.right - 9.0, first.top + 10.0);
        assert!(state.selected.is_empty());
    }
    use super::*;
    use mochi_core::object_reference::{
        build_block_reference, build_document_reference, ObjectKind,
    };
    use std::path::Path;

    fn picker() -> State {
        let workspace = Path::new("D:/workspace");
        let a = build_document_reference(
            Path::new("D:/workspace/a.md"),
            ObjectKind::Document,
            Some(workspace),
            Some("甲"),
        );
        let b = build_document_reference(
            Path::new("D:/workspace/b.md"),
            ObjectKind::Document,
            Some(workspace),
            Some("乙"),
        );
        State::for_references(
            vec![
                ObjectCandidate::new(a.clone(), "甲", "a.md", ObjectKind::Document),
                ObjectCandidate::new(b, "乙", "b.md", ObjectKind::Document),
            ],
            [a],
        )
    }

    #[test]
    fn geometry_keeps_controls_inside_panel_and_outside_hits_are_backdrop() {
        let state = picker();
        let viewport = Rect::new(0.0, 0.0, 1200.0, 800.0);
        let layout = layout(&state, viewport);
        assert!(layout.panel.left > viewport.left);
        assert!(layout.panel.right < viewport.right);
        assert!(layout.panel.top > viewport.top);
        assert!(layout.panel.bottom < viewport.bottom);
        assert_eq!(layout.hit(1.0, 1.0), Hit::Backdrop);
        assert_eq!(
            layout.hit(layout.query.left + 2.0, layout.query.top + 2.0),
            Hit::Query
        );
        assert!(matches!(
            layout.hit(layout.panel.left + 4.0, layout.panel.top + 4.0),
            Hit::Inside | Hit::Close
        ));
        assert!(layout
            .entries
            .iter()
            .all(|(rect, _)| rect.left >= viewport.left && rect.right <= viewport.right));
    }

    #[test]
    fn filtering_and_multiselect_preserve_url_order() {
        let mut state = picker();
        assert_eq!(state.selected.len(), 1);
        assert_eq!(state.visible_count(), 2);
        state.toggle_row(1);
        assert_eq!(state.selected.len(), 2);
        assert!(state.selected[0].contains("a.md"));
        state.query.char('乙');
        assert_eq!(state.visible_count(), 1);
        state.toggle_row(0);
        assert_eq!(state.selected.len(), 1);
    }

    #[test]
    fn pasted_reference_is_a_selectable_row() {
        let mut state = picker();
        state.query.set_text("inkcove://open?path=extra.md");
        state.query_changed();
        assert_eq!(state.visible_count(), 1);
        state.toggle_row(0);
        assert!(state.is_selected("inkcove://open?path=extra.md"));
        assert!(state.is_selected("inkcove://open?path=a.md&label=%E7%94%B2"));
    }

    #[test]
    fn scope_switch_excludes_unrelated_kinds() {
        let mut state = picker();
        state.candidates.push(ObjectCandidate::new(
            "inkcove://open?path=schedule&kind=task&item=t",
            "任务",
            "日程任务",
            ObjectKind::Task,
        ));
        state.set_scope(ObjectScope::Schedule);
        assert_eq!(state.visible_count(), 1);
        state.set_scope(ObjectScope::Files);
        assert_eq!(state.visible_count(), 2);
    }

    #[test]
    fn document_mode_rejects_non_document_rows_and_enter_only_toggles() {
        let document = "inkcove://open?path=notes.md".to_owned();
        let task = "inkcove://open?path=schedule&kind=task&item=t".to_owned();
        let mut state = State::for_ai_mount(
            vec![
                ObjectCandidate::new(document.clone(), "文档", "notes.md", ObjectKind::Document),
                ObjectCandidate::new(task, "任务", "日程", ObjectKind::Task),
            ],
            [],
        );
        assert_eq!(state.scope, ObjectScope::Files);
        assert!(state.documents_only);
        assert_eq!(state.visible_count(), 1);
        use windows::Win32::UI::Input::KeyboardAndMouse::VK_RETURN;
        assert_eq!(state.key(VK_RETURN.0, false, false), KeyResult::Edited);
        assert_eq!(state.selected_urls(), vec![document]);
        assert_eq!(state.key(VK_RETURN.0, false, true), KeyResult::Submit);
    }

    #[test]
    fn files_scope_and_document_mode_include_persisted_block_rows() {
        let block = build_block_reference(
            Path::new("D:/workspace/notes.md"),
            "block_00000000-0000-4000-8000-000000000001",
            Some(Path::new("D:/workspace")),
            Some("块标题"),
        )
        .unwrap();
        let mut state = State::for_references(
            vec![ObjectCandidate::new(
                block.clone(),
                "块标题",
                "notes.md · block_00000000-0000-4000-8000-000000000001",
                ObjectKind::Block,
            )],
            [],
        );
        state.set_scope(ObjectScope::Files);
        assert_eq!(state.visible_count(), 1);
        state.set_documents_only(true);
        assert_eq!(state.visible_count(), 1);
        state.toggle_row(0);
        assert_eq!(state.selected_urls(), vec![block]);
    }

    #[test]
    fn compact_viewport_keeps_panel_inside_hit_surface() {
        let mut state = picker();
        let viewport = Rect::new(0.0, 0.0, 280.0, 250.0);
        let layout = layout(&state, viewport);
        assert!(layout.panel.left >= viewport.left);
        assert!(layout.panel.right <= viewport.right);
        assert!(layout.panel.top >= viewport.top);
        assert!(layout.panel.bottom <= viewport.bottom);
        assert_eq!(
            layout
                .scopes
                .iter()
                .map(|(_, scope)| *scope)
                .collect::<Vec<_>>(),
            ObjectScope::ALL
        );
        assert!(layout.scopes.iter().all(|(rect, _)| rect.width() >= 40.0));
        assert!(layout.selected.is_empty());
        assert!(!layout.clear_selected.is_empty());
        assert!(layout.list.height() >= ROW_HEIGHT);
        assert!(layout.list.bottom <= layout.footer.top);
        assert_eq!(
            layout.hit(
                layout.clear_selected.left + 10.0,
                layout.clear_selected.top + 10.0
            ),
            Hit::ClearSelected
        );
        assert_eq!(
            state.click(
                &layout,
                layout.clear_selected.left + 10.0,
                layout.clear_selected.top + 10.0
            ),
            PickerAction::Changed
        );
        assert!(state.selected.is_empty());
    }

    #[test]
    fn clear_selected_reaches_references_that_overflow_the_chip_row() {
        let workspace = Path::new("D:/workspace");
        let selected = (0..20)
            .map(|index| {
                let path = workspace.join(format!("legacy/{index}.md"));
                build_document_reference(
                    &path,
                    ObjectKind::Document,
                    Some(workspace),
                    Some("很长的既有引用名称"),
                )
            })
            .collect::<Vec<_>>();
        let mut state = State::new("选择对象", "", vec![], selected);
        let viewport = Rect::from_size(0.0, 0.0, 1200.0, 800.0);
        let initial_layout = layout(&state, viewport);
        assert!(
            selected_chips(&state, selected_chips_area(&initial_layout)).len()
                < state.selected.len()
        );
        assert_eq!(
            initial_layout.hit(
                initial_layout.clear_selected.left + 10.0,
                initial_layout.clear_selected.top + 10.0
            ),
            Hit::ClearSelected
        );
        state.click(
            &initial_layout,
            initial_layout.clear_selected.left + 10.0,
            initial_layout.clear_selected.top + 10.0,
        );
        assert!(state.selected.is_empty());
        let empty_layout = layout(&state, viewport);
        assert_eq!(
            empty_layout.hit(
                empty_layout.footer.right - 50.0,
                empty_layout.footer.top + 20.0
            ),
            Hit::Confirm
        );
    }

    #[test]
    fn footer_status_remains_visible_when_clear_button_is_in_chip_row() {
        let mut state = picker();
        let viewport = Rect::from_size(0.0, 0.0, 1200.0, 800.0);
        let layout = layout(&state, viewport);
        assert!(!layout.selected.is_empty());
        assert!(layout.clear_selected.bottom <= layout.footer.top);
        let status = footer_status_rect(&layout);
        assert!(status.width() > 0.0);

        let mut list = DrawList::new();
        paint(
            &mut state,
            &mut list,
            viewport,
            &crate::ui::theme::configured_palette(false),
        );
        assert!(list.cmds().iter().any(|command| matches!(
            command,
            crate::ui::draw::DrawCmd::Text { rect, text, .. }
                if rect.width() > 0.0 && text.starts_with("已选择 1 项")
        )));
    }

    #[test]
    fn keyboard_navigation_scrolls_the_active_row_into_view() {
        use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_UP};

        let candidates = (0..30)
            .map(|index| {
                ObjectCandidate::new(
                    format!("inkcove://open?path=notes/{index}.md"),
                    format!("文档 {index}"),
                    "notes",
                    ObjectKind::Document,
                )
            })
            .collect();
        let mut state = State::new("选择对象", "", candidates, []);
        let viewport = Rect::from_size(0.0, 0.0, 900.0, 520.0);
        for _ in 0..12 {
            assert_eq!(state.key(VK_DOWN.0, false, false), KeyResult::Moved);
        }
        assert!(state.keyboard_row_focus);
        let initial_layout = layout(&state, viewport);
        state.reveal_selected_row(&initial_layout);
        let visible_layout = layout(&state, viewport);
        let row_top =
            visible_layout.list.top + state.selected_row as f32 * ROW_HEIGHT - state.scroll;
        assert!(row_top >= visible_layout.list.top);
        assert!(row_top + ROW_HEIGHT <= visible_layout.list.bottom);
        assert_eq!(
            visible_layout.hit(visible_layout.list.left + 4.0, row_top + ROW_HEIGHT / 2.0),
            Hit::Candidate(12)
        );
        assert_eq!(state.key(VK_UP.0, false, false), KeyResult::Moved);
        assert_eq!(state.selected_row, 11);
    }

    #[test]
    fn candidate_checkbox_sits_before_its_icon_inside_the_full_row_hit_target() {
        let state = picker();
        let viewport = Rect::from_size(0.0, 0.0, 900.0, 600.0);
        let layout = layout(&state, viewport);
        let top = layout.list.top - state.scroll;
        let row = Rect::new(layout.list.left, top, layout.list.right, top + ROW_HEIGHT);
        let checkbox = candidate_checkbox(row);
        assert!(checkbox.right < row.left + 32.0);
        assert_eq!(
            layout.hit(checkbox.left + 4.0, checkbox.top + 4.0),
            Hit::Candidate(0)
        );
    }
}
