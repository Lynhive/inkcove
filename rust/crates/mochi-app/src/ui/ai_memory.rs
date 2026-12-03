//! AI 记忆库独立整页视图（对齐 Agent 配置页面的左侧导航 + 右侧整页卡片布局）。

use crate::ui::interaction::{HitList, ScrollState};
use mochi_core::memory::MemoryScope;

use super::draw::{Align, DrawList, TextStyle};
use super::icons::Icon;
use super::layout::Rect;
use super::text::{self, Emphasis};
use super::theme::{self, Palette};
use super::widgets::{FieldLook, TextField};
use super::workspace_ui;

pub const SCOPE_COUNT: usize = 4;

pub fn scopes() -> [(&'static str, &'static str, Icon); SCOPE_COUNT] {
    [
        (
            mochi_i18n::text("ui.ai_memory.scope.all.title"),
            mochi_i18n::text("ui.ai_memory.scope.all.desc"),
            Icon::BOXES,
        ),
        (
            mochi_i18n::text("ui.ai_memory.scope.global.title"),
            mochi_i18n::text("ui.ai_memory.scope.global.desc"),
            Icon::GLOBE,
        ),
        (
            mochi_i18n::text("ui.ai_memory.scope.library.title"),
            mochi_i18n::text("ui.ai_memory.scope.library.desc"),
            Icon::FOLDER,
        ),
        (
            mochi_i18n::text("ui.ai_memory.scope.document.title"),
            mochi_i18n::text("ui.ai_memory.scope.document.desc"),
            Icon::FILE_TEXT,
        ),
    ]
}

#[derive(Debug, Clone)]
pub struct MemoryPageItem {
    pub id: String,
    pub pinned: bool,
    pub scope: MemoryScope,
    pub scope_label: String,
    pub scope_ref: Option<String>,
    pub title: String,
    pub content: String,
    pub updated_label: String,
    pub hits: i64,
}

#[derive(Debug, Clone)]
pub struct MemoryEditor {
    /// `None` 表示新建记忆，`Some(id)` 表示编辑已有记忆。
    pub id: Option<String>,
    pub title: TextField,
    pub content: TextField,
    pub scope: MemoryScope,
    pub pinned: bool,
    pub content_rect: Rect,
}

impl MemoryEditor {
    pub fn new_entry(default_scope: MemoryScope) -> Self {
        Self {
            id: None,
            title: TextField::new(mochi_i18n::text("ui.ai_memory.placeholder.new_title")),
            content: TextField::new(mochi_i18n::text("ui.ai_memory.placeholder.new_content"))
                .multiline(),
            scope: default_scope,
            pinned: false,
            content_rect: Rect::ZERO,
        }
    }

    pub fn from_item(item: &MemoryPageItem) -> Self {
        Self {
            id: Some(item.id.clone()),
            title: TextField::new(mochi_i18n::text("ui.ai_memory.placeholder.edit_title"))
                .with_text(&item.title),
            content: TextField::new(mochi_i18n::text("ui.ai_memory.placeholder.edit_content"))
                .multiline()
                .with_text(&item.content),
            scope: item.scope.clone(),
            pinned: item.pinned,
            content_rect: Rect::ZERO,
        }
    }
}

// ---------- 左侧导航 ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavHit {
    Back,
    Scope(usize),
}

#[derive(Debug, Clone, Default)]
pub struct NavLayout {
    pub entries: Vec<(Rect, NavHit)>,
    pub content_height: f32,
    pub body: Rect,
}

impl NavLayout {
    pub fn hit(&self, x: f32, y: f32) -> Option<NavHit> {
        HitList::new(&self.entries)
            .first_at_where(x, y, |hit| *hit == NavHit::Back || self.body.contains(x, y))
            .map(|(_, h)| *h)
    }

    pub fn max_scroll(&self) -> f32 {
        ScrollState::new(self.content_height, self.body.height()).max_offset()
    }
}

const NAV_HEADER: f32 = 96.0;

pub fn nav_layout(area: Rect, scroll: f32) -> NavLayout {
    let mut out = NavLayout::default();
    if area.is_empty() {
        return out;
    }
    out.body = Rect::new(area.left, area.top + NAV_HEADER, area.right, area.bottom);
    out.entries.push((
        Rect::new(
            area.left + 12.0,
            area.top + 12.0,
            area.right - 12.0,
            area.top + 48.0,
        ),
        NavHit::Back,
    ));
    let mut y = out.body.top + 12.0 - scroll;
    let x0 = area.left + 8.0;
    let x1 = area.right - 8.0;
    for si in 0..SCOPE_COUNT {
        out.entries
            .push((Rect::new(x0, y, x1, y + 38.0), NavHit::Scope(si)));
        y += 38.0 + 4.0;
    }
    out.content_height = y + scroll - (area.top + NAV_HEADER);
    out
}

pub fn paint_nav(
    list: &mut DrawList,
    area: Rect,
    lay: &NavLayout,
    counts: &[usize; 4],
    active: usize,
    hover: Option<NavHit>,
    p: &Palette,
) {
    if area.is_empty() {
        return;
    }
    list.push_clip(area);
    list.rect(area, p.surface);
    list.border_right(area, p.border);
    let head = Rect::new(
        area.left + 12.0,
        area.top + 62.0,
        area.right - 12.0,
        area.top + 82.0,
    );
    list.icon_centered(
        Rect::new(head.left, head.top, head.left + 16.0, head.bottom),
        Icon::TAG,
        16.0,
        p.muted,
    );
    list.text(
        Rect::new(head.left + 24.0, head.top, head.right, head.bottom),
        mochi_i18n::text("ui.ai_memory.nav_title"),
        TextStyle::Label,
        p.muted,
    );
    if let Some((back, _)) = lay.entries.iter().find(|(_, hit)| *hit == NavHit::Back) {
        if hover == Some(NavHit::Back) {
            list.hover_fill(*back, theme::RADIUS_CONTROL, p);
        }
        list.icon_centered(
            Rect::new(back.left + 8.0, back.top, back.left + 24.0, back.bottom),
            Icon::ARROW_LEFT,
            16.0,
            p.muted,
        );
        list.text(
            Rect::new(back.left + 32.0, back.top, back.right - 8.0, back.bottom),
            mochi_i18n::text("ui.agent_config.back"),
            TextStyle::Label,
            p.foreground,
        );
    }
    list.hline(area.left, area.right, area.top + NAV_HEADER - 1.0, p.border);

    let scope_items = scopes();
    list.push_clip(lay.body);
    for (r, hit) in &lay.entries {
        if *hit == NavHit::Back {
            continue;
        }
        if hover == Some(*hit) {
            list.hover_fill(*r, theme::RADIUS_CONTROL, p);
        }
        if let NavHit::Scope(si) = hit {
            let (title, _, icon) = scope_items[*si];
            let is_active = *si == active;
            if is_active {
                list.rounded_rect(
                    *r,
                    theme::RADIUS_CONTROL,
                    p.selection_background_on(p.surface),
                );
            }
            let color = if is_active { p.accent } else { p.foreground };
            list.icon_centered(
                Rect::new(r.left + 8.0, r.top, r.left + 24.0, r.bottom),
                icon,
                16.0,
                color,
            );
            list.text_run(
                Rect::new(r.left + 32.0, r.top, r.right - 36.0, r.bottom),
                title,
                TextStyle::Label,
                color,
                Align::Leading,
                if is_active {
                    Emphasis::Bold
                } else {
                    Emphasis::None
                },
            );
            list.text_aligned(
                Rect::new(r.right - 36.0, r.top, r.right - 8.0, r.bottom),
                counts.get(*si).copied().unwrap_or(0).to_string(),
                TextStyle::Caption,
                p.muted,
                Align::Trailing,
            );
        }
    }
    list.pop_clip();
    list.pop_clip();
}

// ---------- 右侧整页内容 ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Refresh,
    New,
    Query,
    QueryClear,
    ScopeCard(usize),
    EditTitle,
    EditContent,
    EditScope(usize),
    EditPin,
    EditSave,
    EditCancel,
    Pin(usize),
    Edit(usize),
    Delete(usize),
    Blank,
}

#[derive(Debug, Clone)]
pub struct LaidCard {
    pub rect: Rect,
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub entries: Vec<(Rect, Hit)>,
    pub body: Rect,
    pub content_height: f32,
    pub query_rect: Option<Rect>,
    pub editor_card: Option<Rect>,
    pub editor_title_rect: Option<Rect>,
    pub editor_content_rect: Option<Rect>,
    pub cards: Vec<LaidCard>,
}

impl Layout {
    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        HitList::new(&self.entries)
            .last_at_where(x, y, |h| {
                (matches!(h, Hit::New | Hit::Refresh | Hit::Query | Hit::QueryClear)
                    || self.body.contains(x, y))
            })
            .map(|(_, h)| *h)
    }

    pub fn rect_of(&self, target: Hit) -> Option<Rect> {
        HitList::new(&self.entries).first_rect(&target)
    }

    pub fn max_scroll(&self) -> f32 {
        ScrollState::new(self.content_height, self.body.height()).max_offset()
    }
}

const HEADER_H: f32 = 108.0;
const PAD: f32 = 32.0;
const SCOPE_CARD_H: f32 = 74.0;

fn content_area(area: Rect) -> Rect {
    let margin = ((area.width() - 1280.0) / 2.0).max(0.0);
    Rect::new(
        area.left + margin,
        area.top,
        area.right - margin,
        area.bottom,
    )
}

pub fn layout(
    area: Rect,
    items: &[MemoryPageItem],
    has_query: bool,
    editor: Option<&MemoryEditor>,
    scroll: f32,
) -> Layout {
    let area = content_area(area);
    let mut out = Layout::default();
    if area.is_empty() {
        return out;
    }
    let compact = area.width() < 620.0;
    let header_h = if compact { 142.0 } else { HEADER_H };
    let header = Rect::new(area.left, area.top, area.right, area.top + header_h);

    let new_w = 16.0
        + 6.0
        + text::measure(
            mochi_i18n::text("ui.ai_memory.action.new"),
            TextStyle::Label,
        )
        + 24.0;
    let refresh_w = 16.0
        + 6.0
        + text::measure(
            mochi_i18n::text("ui.ai_memory.action.refresh"),
            TextStyle::Label,
        )
        + 24.0;
    let btn_top = header.top + if compact { 96.0 } else { 28.0 };
    let new_rect = Rect::new(
        header.right - PAD - new_w,
        btn_top,
        header.right - PAD,
        btn_top + 32.0,
    );
    let refresh_rect = Rect::new(
        new_rect.left - 8.0 - refresh_w,
        btn_top,
        new_rect.left - 8.0,
        btn_top + 32.0,
    );
    out.entries.push((refresh_rect, Hit::Refresh));
    out.entries.push((new_rect, Hit::New));

    let search_bar = Rect::new(
        area.left + PAD,
        header.bottom + 14.0,
        area.right - PAD,
        header.bottom + 48.0,
    );
    out.query_rect = Some(search_bar);
    out.entries.push((search_bar, Hit::Query));
    if has_query {
        out.entries.push((
            Rect::new(
                search_bar.right - 30.0,
                search_bar.top + 3.0,
                search_bar.right - 4.0,
                search_bar.bottom - 3.0,
            ),
            Hit::QueryClear,
        ));
    }

    let body = Rect::new(area.left, search_bar.bottom + 14.0, area.right, area.bottom);
    out.body = body;
    out.entries.push((body, Hit::Blank));

    let inner_left = body.left + PAD;
    let inner_right = body.right - PAD;
    let inner_w = (inner_right - inner_left).max(160.0);
    let mut y = body.top + 8.0 - scroll;

    // 四个范围概览卡（与 Agent 配置顶部分区卡片一致的整页视觉层级）
    let cols = if inner_w >= 860.0 {
        4
    } else if inner_w >= 460.0 {
        2
    } else {
        1
    };
    let gap = 12.0;
    let card_w = (inner_w - gap * (cols as f32 - 1.0)) / cols as f32;
    for si in 0..SCOPE_COUNT {
        let col = si % cols;
        let row = si / cols;
        let left = inner_left + col as f32 * (card_w + gap);
        let top = y + row as f32 * (SCOPE_CARD_H + gap);
        out.entries.push((
            Rect::new(left, top, left + card_w, top + SCOPE_CARD_H),
            Hit::ScopeCard(si),
        ));
    }
    let scope_rows = SCOPE_COUNT.div_ceil(cols);
    y += scope_rows as f32 * SCOPE_CARD_H + (scope_rows as f32 - 1.0) * gap + 20.0;

    if editor.is_some() {
        let editor_h = 248.0;
        let card = Rect::new(inner_left, y, inner_right, y + editor_h);
        out.editor_card = Some(card);
        let mut sx = card.left + 16.0;
        let scope_y = card.top + 42.0;
        for (idx, label) in [
            mochi_i18n::text("ui.ai_memory.scope.short.global"),
            mochi_i18n::text("ui.ai_memory.scope.library.title"),
            mochi_i18n::text("ui.ai_memory.scope.document.title"),
        ]
        .iter()
        .enumerate()
        {
            let w = text::measure(label, TextStyle::Caption) + 20.0;
            out.entries.push((
                Rect::new(sx, scope_y, sx + w, scope_y + 26.0),
                Hit::EditScope(idx),
            ));
            sx += w + 8.0;
        }
        let pin_w = text::measure(
            mochi_i18n::text("ui.ai_memory.editor.pin_toggle"),
            TextStyle::Caption,
        ) + 20.0;
        out.entries.push((
            Rect::new(sx + 8.0, scope_y, sx + 8.0 + pin_w, scope_y + 26.0),
            Hit::EditPin,
        ));

        let title_r = Rect::new(
            card.left + 16.0,
            card.top + 78.0,
            card.right - 16.0,
            card.top + 112.0,
        );
        out.editor_title_rect = Some(title_r);
        out.entries.push((title_r, Hit::EditTitle));

        let content_r = Rect::new(
            card.left + 16.0,
            card.top + 120.0,
            card.right - 16.0,
            card.top + 196.0,
        );
        out.editor_content_rect = Some(content_r);
        out.entries.push((content_r, Hit::EditContent));

        let cancel_r = Rect::new(
            card.right - 16.0 - 72.0,
            card.bottom - 42.0,
            card.right - 16.0,
            card.bottom - 12.0,
        );
        let save_r = Rect::new(
            cancel_r.left - 8.0 - 72.0,
            card.bottom - 42.0,
            cancel_r.left - 8.0,
            card.bottom - 12.0,
        );
        out.entries.push((save_r, Hit::EditSave));
        out.entries.push((cancel_r, Hit::EditCancel));
        y += editor_h + 16.0;
    }

    if items.is_empty() {
        y += 96.0;
    } else {
        let text_w = (inner_w - 36.0).max(80.0);
        let line_h = TextStyle::Body.line_height().max(20.0);
        for (idx, item) in items.iter().enumerate() {
            let lines = super::cloud_sync::wrap(&item.content, TextStyle::Body, text_w);
            let line_count = lines.len().max(1);
            let card_h = 52.0 + line_count as f32 * line_h + 16.0;
            let card = Rect::new(inner_left, y, inner_right, y + card_h);

            let btn_top_y = card.top + 12.0;
            let del_r = Rect::new(
                card.right - 16.0 - 60.0,
                btn_top_y,
                card.right - 16.0,
                btn_top_y + 28.0,
            );
            let edit_r = Rect::new(
                del_r.left - 6.0 - 60.0,
                btn_top_y,
                del_r.left - 6.0,
                btn_top_y + 28.0,
            );
            let pin_w = if item.pinned { 78.0 } else { 60.0 };
            let pin_r = Rect::new(
                edit_r.left - 6.0 - pin_w,
                btn_top_y,
                edit_r.left - 6.0,
                btn_top_y + 28.0,
            );
            out.entries.push((pin_r, Hit::Pin(idx)));
            out.entries.push((edit_r, Hit::Edit(idx)));
            out.entries.push((del_r, Hit::Delete(idx)));

            out.cards.push(LaidCard { rect: card, lines });
            y += card_h + 12.0;
        }
    }

    out.content_height = (y + scroll - body.top + 24.0).max(0.0);
    out
}

pub struct Model<'a> {
    pub scope: usize,
    pub counts: &'a [usize; 4],
    pub items: &'a [MemoryPageItem],
    pub active_context_hint: &'a str,
    pub hover: Option<Hit>,
    pub query_focused: bool,
    pub title_focused: bool,
    pub content_focused: bool,
}

pub fn paint(
    list: &mut DrawList,
    area: Rect,
    lay: &Layout,
    query: &mut TextField,
    editor: Option<&mut MemoryEditor>,
    m: &Model<'_>,
    scroll: f32,
    p: &Palette,
) {
    let full_area = area;
    let area = content_area(area);
    if area.is_empty() {
        return;
    }
    list.push_clip(full_area);
    list.rect(full_area, p.background);

    let scope_items = scopes();
    let (scope_title, scope_desc, scope_icon) =
        scope_items.get(m.scope).copied().unwrap_or(scope_items[0]);
    let header_bottom = lay
        .query_rect
        .map(|r| r.top - 14.0)
        .unwrap_or(area.top + HEADER_H);
    let header = Rect::new(area.left, area.top, area.right, header_bottom);
    list.hline(
        full_area.left,
        full_area.right,
        header.bottom - 1.0,
        p.border,
    );

    let title_right = lay
        .rect_of(Hit::Refresh)
        .map(|r| r.left - 16.0)
        .unwrap_or(header.right - PAD);
    list.icon_centered(
        Rect::new(
            header.left + PAD,
            header.top + 24.0,
            header.left + PAD + 24.0,
            header.top + 54.0,
        ),
        scope_icon,
        22.0,
        p.accent,
    );
    list.text_run(
        Rect::new(
            header.left + PAD + 32.0,
            header.top + 20.0,
            title_right.max(header.left + PAD + 80.0),
            header.top + 56.0,
        ),
        scope_title,
        TextStyle::Display,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );
    let sub = if m.active_context_hint.is_empty() {
        scope_desc.to_owned()
    } else {
        format!("{scope_desc}  ·  {}", m.active_context_hint)
    };
    list.text(
        Rect::new(
            header.left + PAD,
            header.top + 62.0,
            header.right - PAD,
            header.top + 88.0,
        ),
        text::ellipsize(
            &sub,
            TextStyle::Body,
            (header.width() - PAD * 2.0).max(40.0),
        ),
        TextStyle::Body,
        p.muted,
    );

    if let Some(r) = lay.rect_of(Hit::Refresh) {
        workspace_ui::button(
            list,
            r,
            mochi_i18n::text("ui.ai_memory.action.refresh"),
            Some(Icon::REFRESH_CW),
            false,
            m.hover == Some(Hit::Refresh),
            p,
        );
    }
    if let Some(r) = lay.rect_of(Hit::New) {
        workspace_ui::button(
            list,
            r,
            mochi_i18n::text("ui.ai_memory.action.new"),
            Some(Icon::PLUS),
            true,
            m.hover == Some(Hit::New),
            p,
        );
    }

    if let Some(qr) = lay.query_rect {
        let mut look = FieldLook::search(p);
        look.padding_right += 96.0;
        query.paint(list, qr, m.query_focused, p, look);
        let right_pad = if lay.rect_of(Hit::QueryClear).is_some() {
            34.0
        } else {
            10.0
        };
        list.text_aligned(
            Rect::new(qr.right - 120.0, qr.top, qr.right - right_pad, qr.bottom),
            mochi_i18n::message(
                "ui.ai_memory.count",
                &[("count", m.items.len().to_string())],
            ),
            TextStyle::Caption,
            p.muted,
            Align::Trailing,
        );
        if let Some(clear_r) = lay.rect_of(Hit::QueryClear) {
            if m.hover == Some(Hit::QueryClear) {
                list.hover_fill(clear_r, theme::RADIUS_CONTROL, p);
            }
            list.icon_centered(clear_r, Icon::X, 14.0, p.muted);
        }
    }

    list.push_clip(lay.body);

    // 范围概览卡
    for (si, (title, desc, icon)) in scope_items.iter().enumerate() {
        let Some(r) = lay.rect_of(Hit::ScopeCard(si)) else {
            continue;
        };
        if r.bottom < lay.body.top || r.top > lay.body.bottom {
            continue;
        }
        let active = m.scope == si;
        let hovered = m.hover == Some(Hit::ScopeCard(si));
        let bg = if active {
            p.selection_background_on(p.surface)
        } else if hovered {
            p.hover_background()
        } else {
            p.surface
        };
        let border = if active {
            p.selection_border()
        } else if hovered {
            p.border_strong()
        } else {
            p.border
        };
        list.rounded_rect(r, theme::RADIUS_CONTROL, bg);
        list.rounded_border(r, theme::RADIUS_CONTROL, border);
        list.icon_centered(
            Rect::new(r.left + 14.0, r.top + 12.0, r.left + 32.0, r.top + 32.0),
            *icon,
            16.0,
            if active { p.accent } else { p.muted },
        );
        list.text_run(
            Rect::new(r.left + 38.0, r.top + 10.0, r.right - 48.0, r.top + 34.0),
            *title,
            TextStyle::Label,
            if active {
                p.accent_text()
            } else {
                p.foreground
            },
            Align::Leading,
            Emphasis::Bold,
        );
        list.text_aligned(
            Rect::new(r.right - 48.0, r.top + 10.0, r.right - 14.0, r.top + 34.0),
            m.counts.get(si).copied().unwrap_or(0).to_string(),
            TextStyle::Label,
            if active { p.accent } else { p.muted },
            Align::Trailing,
        );
        list.text(
            Rect::new(r.left + 14.0, r.top + 38.0, r.right - 14.0, r.bottom - 10.0),
            text::ellipsize(desc, TextStyle::Caption, (r.width() - 28.0).max(20.0)),
            TextStyle::Caption,
            p.muted,
        );
    }

    // 新建/编辑面板
    if let (Some(card), Some(ed)) = (lay.editor_card, editor) {
        list.rounded_rect(card, theme::RADIUS_CONTROL, p.surface);
        list.rounded_border(card, theme::RADIUS_CONTROL, p.selection_border());
        list.text_run(
            Rect::new(
                card.left + 16.0,
                card.top + 12.0,
                card.right - 16.0,
                card.top + 36.0,
            ),
            if ed.id.is_some() {
                mochi_i18n::text("ui.ai_memory.editor.edit_heading")
            } else {
                mochi_i18n::text("ui.ai_memory.editor.new_heading")
            },
            TextStyle::Label,
            p.foreground,
            Align::Leading,
            Emphasis::Bold,
        );

        let scopes = [
            (
                MemoryScope::Global,
                mochi_i18n::text("ui.ai_memory.scope.short.global"),
            ),
            (
                MemoryScope::Library,
                mochi_i18n::text("ui.ai_memory.scope.library.title"),
            ),
            (
                MemoryScope::Document,
                mochi_i18n::text("ui.ai_memory.scope.document.title"),
            ),
        ];
        for (idx, (sc, label)) in scopes.iter().enumerate() {
            if let Some(r) = lay.rect_of(Hit::EditScope(idx)) {
                let active = &ed.scope == sc;
                let hovered = m.hover == Some(Hit::EditScope(idx));
                workspace_ui::button(list, r, label, None, active, hovered, p);
            }
        }
        if let Some(r) = lay.rect_of(Hit::EditPin) {
            workspace_ui::button(
                list,
                r,
                mochi_i18n::text("ui.ai_memory.editor.pin_toggle"),
                None,
                ed.pinned,
                m.hover == Some(Hit::EditPin),
                p,
            );
        }
        if let Some(tr_rect) = lay.editor_title_rect {
            ed.title
                .paint(list, tr_rect, m.title_focused, p, FieldLook::dialog(p));
        }
        if let Some(cr_rect) = lay.editor_content_rect {
            ed.content_rect = cr_rect;
            ed.content
                .paint_multiline(list, cr_rect, m.content_focused, p);
        }
        if let Some(save_r) = lay.rect_of(Hit::EditSave) {
            workspace_ui::button(
                list,
                save_r,
                mochi_i18n::text("ui.ai_memory.action.save"),
                None,
                true,
                m.hover == Some(Hit::EditSave),
                p,
            );
        }
        if let Some(cancel_r) = lay.rect_of(Hit::EditCancel) {
            workspace_ui::button(
                list,
                cancel_r,
                mochi_i18n::text("ui.ai_memory.action.cancel"),
                None,
                false,
                m.hover == Some(Hit::EditCancel),
                p,
            );
        }
    }

    // 记忆卡片列表
    if m.items.is_empty() {
        let top = lay.editor_card.map(|r| r.bottom + 16.0).unwrap_or_else(|| {
            lay.rect_of(Hit::ScopeCard(SCOPE_COUNT - 1))
                .map(|r| r.bottom + 20.0)
                .unwrap_or(lay.body.top + 32.0)
        });
        let empty = Rect::new(area.left + PAD, top, area.right - PAD, top + 84.0);
        list.rounded_rect(empty, theme::RADIUS_CONTROL, p.surface);
        list.rounded_border(empty, theme::RADIUS_CONTROL, p.border);
        list.text_aligned(
            empty,
            mochi_i18n::text("ui.ai_memory.empty"),
            TextStyle::Body,
            p.muted,
            Align::Center,
        );
    } else {
        let line_h = TextStyle::Body.line_height().max(20.0);
        for (idx, (item, laid)) in m.items.iter().zip(lay.cards.iter()).enumerate() {
            let card = laid.rect;
            if card.bottom < lay.body.top || card.top > lay.body.bottom {
                continue;
            }
            list.rounded_rect(card, theme::RADIUS_CONTROL, p.surface);
            list.rounded_border(
                card,
                theme::RADIUS_CONTROL,
                if item.pinned {
                    theme::mix(p.accent, p.border, 0.45)
                } else {
                    p.border
                },
            );

            let actions_left = lay
                .rect_of(Hit::Pin(idx))
                .map(|r| r.left - 12.0)
                .unwrap_or(card.right - 200.0);

            let mut badge_x = card.left + 16.0;
            if item.pinned {
                let pin_badge =
                    Rect::new(badge_x, card.top + 14.0, badge_x + 52.0, card.top + 34.0);
                list.rounded_rect(
                    pin_badge,
                    theme::RADIUS_CONTROL,
                    theme::mix(p.accent, p.surface, 0.16),
                );
                list.text_aligned(
                    pin_badge,
                    mochi_i18n::text("ui.ai_memory.badge.pinned"),
                    TextStyle::Tiny,
                    p.accent_text(),
                    Align::Center,
                );
                badge_x = pin_badge.right + 8.0;
            }

            let scope_badge_text = match item.scope_ref.as_deref().filter(|s| !s.is_empty()) {
                Some(r_path) => format!("{} · {}", item.scope_label, r_path),
                None => item.scope_label.clone(),
            };
            let scope_badge_text = text::ellipsize(&scope_badge_text, TextStyle::Tiny, 200.0);
            let scope_w = text::measure(&scope_badge_text, TextStyle::Tiny) + 14.0;
            let scope_badge = Rect::new(
                badge_x,
                card.top + 14.0,
                (badge_x + scope_w).min(actions_left),
                card.top + 34.0,
            );
            list.rounded_rect(scope_badge, theme::RADIUS_CONTROL, p.surface_muted);
            list.rounded_border(scope_badge, theme::RADIUS_CONTROL, p.border);
            list.text_aligned(
                scope_badge,
                &scope_badge_text,
                TextStyle::Tiny,
                p.muted,
                Align::Center,
            );
            badge_x = scope_badge.right + 10.0;

            if badge_x < actions_left - 24.0 {
                let meta_suffix = if item.hits > 0 {
                    mochi_i18n::message(
                        "ui.ai_memory.meta.hits_and_updated",
                        &[
                            ("hits", item.hits.to_string()),
                            ("updated", item.updated_label.clone()),
                        ],
                    )
                } else {
                    format!("  ·  {}", item.updated_label)
                };
                let title_full = format!("{}{}", item.title, meta_suffix);
                list.text_run(
                    Rect::new(badge_x, card.top + 12.0, actions_left, card.top + 38.0),
                    text::ellipsize(
                        &item.title,
                        TextStyle::Label,
                        (actions_left - badge_x).max(40.0),
                    ),
                    TextStyle::Label,
                    p.foreground,
                    Align::Leading,
                    Emphasis::Bold,
                );
                let title_w = text::measure(&item.title, TextStyle::Label);
                if badge_x + title_w + 16.0 < actions_left {
                    list.text(
                        Rect::new(
                            badge_x + title_w + 4.0,
                            card.top + 14.0,
                            actions_left,
                            card.top + 38.0,
                        ),
                        text::ellipsize(
                            &meta_suffix,
                            TextStyle::Tiny,
                            (actions_left - badge_x - title_w - 4.0).max(20.0),
                        ),
                        TextStyle::Tiny,
                        p.muted,
                    );
                }
                let _ = title_full;
            }

            if let Some(pin_r) = lay.rect_of(Hit::Pin(idx)) {
                workspace_ui::button(
                    list,
                    pin_r,
                    if item.pinned {
                        mochi_i18n::text("ui.ai_memory.action.unpin")
                    } else {
                        mochi_i18n::text("ui.ai_memory.action.pin")
                    },
                    None,
                    item.pinned,
                    m.hover == Some(Hit::Pin(idx)),
                    p,
                );
            }
            if let Some(edit_r) = lay.rect_of(Hit::Edit(idx)) {
                workspace_ui::button(
                    list,
                    edit_r,
                    mochi_i18n::text("ui.ai_memory.action.edit"),
                    None,
                    false,
                    m.hover == Some(Hit::Edit(idx)),
                    p,
                );
            }
            if let Some(del_r) = lay.rect_of(Hit::Delete(idx)) {
                workspace_ui::button(
                    list,
                    del_r,
                    mochi_i18n::text("ui.ai_memory.action.delete"),
                    None,
                    false,
                    m.hover == Some(Hit::Delete(idx)),
                    p,
                );
            }

            let mut ly = card.top + 48.0;
            for line in &laid.lines {
                list.text(
                    Rect::new(card.left + 16.0, ly, card.right - 16.0, ly + line_h),
                    line,
                    TextStyle::Body,
                    p.foreground,
                );
                ly += line_h;
            }
        }
    }

    list.pop_clip();
    let _ = (full_area, scroll);
    list.pop_clip();
}
