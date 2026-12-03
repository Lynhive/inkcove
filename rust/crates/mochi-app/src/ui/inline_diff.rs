//! 编辑器选区 AI 续写/改写与范围提案的行内对比卡片布局与绘制。
use crate::ui::interaction::{hit_region, ScrollState};
use std::ops::Range;

use crate::ui::agenda::wrap_plain;
use crate::ui::document;
use crate::ui::draw::{Align, DrawList, TextStyle};
use crate::ui::editor_preferences;
use crate::ui::icons::Icon;
use crate::ui::layout::Rect;
use crate::ui::text;
use crate::ui::theme::{self, Palette};

pub const MAX_VISIBLE_LINES: usize = 12;
pub const HEADER_HEIGHT: f32 = 26.0;
pub const LINE_HEIGHT: f32 = 20.0;
pub const BODY_PAD_V: f32 = 10.0;
pub const FOOTER_HEIGHT: f32 = 34.0;
pub const ZONE_MARGIN_V: f32 = 6.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    SelectionAi { append: bool },
    RangeProposal,
}

#[derive(Debug, Clone)]
pub struct Hunk {
    pub id: String,
    pub range: Range<usize>,
    pub old_text: String,
    pub new_text: String,
    pub prompt: Option<String>,
    pub entry_ids: Vec<String>,
    pub source: Source,
    pub scroll: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Accept(usize),
    Reject(usize),
    InsertBelow(usize),
    Retry(usize),
}

#[derive(Debug, Clone, Copy)]
pub struct DiffHit {
    pub rect: Rect,
    pub action: Action,
}

#[derive(Debug, Clone, Copy)]
pub struct CardSlot {
    pub hunk_index: usize,
    pub card_rect: Rect,
    pub body_rect: Rect,
    pub max_scroll: f32,
}

#[derive(Debug, Clone)]
pub struct CardMetrics {
    pub card_left: f32,
    pub card_right: f32,
    pub body_h: f32,
    pub card_h: f32,
    pub max_scroll: f32,
    pub wrapped: Vec<(bool, String)>,
}

impl CardMetrics {
    pub fn zone_gap(&self) -> f32 {
        self.card_h + ZONE_MARGIN_V * 2.0
    }
}

#[derive(Debug, Default)]
pub struct Session {
    pub path: std::path::PathBuf,
    pub snapshot: String,
    pub hunks: Vec<Hunk>,
    pub active: usize,
    pub hover: Option<Action>,
    pub hits: Vec<DiffHit>,
    pub card_rects: Vec<Rect>,
    pub card_slots: Vec<CardSlot>,
}

impl Session {
    pub fn hit_test(&self, x: f32, y: f32) -> Option<Action> {
        hit_region(self.hits.iter().rev(), x, y, |hit| hit.rect).map(|h| h.action)
    }

    pub fn contains_card(&self, x: f32, y: f32) -> bool {
        self.card_rects.iter().any(|r| r.contains(x, y))
    }

    pub fn scroll_at(&mut self, x: f32, y: f32, delta_px: f32) -> bool {
        let Some(slot) =
            hit_region(self.card_slots.iter().rev(), x, y, |slot| slot.card_rect).copied()
        else {
            return false;
        };
        if slot.max_scroll <= 0.0 {
            return false;
        }
        let Some(hunk) = self.hunks.get_mut(slot.hunk_index) else {
            return false;
        };
        let mut scroll = ScrollState::from_max(slot.max_scroll).with_offset(hunk.scroll);
        scroll.scroll_by(-delta_px);
        hunk.scroll = scroll.offset();
        self.active = slot.hunk_index;
        true
    }

    pub fn rebase_after_edit(&mut self, edited_range: Range<usize>, inserted_len: usize) {
        let old_len = edited_range.end.saturating_sub(edited_range.start);
        let delta = inserted_len as isize - old_len as isize;
        for hunk in &mut self.hunks {
            if hunk.range.start >= edited_range.end {
                hunk.range.start = (hunk.range.start as isize + delta).max(0) as usize;
                hunk.range.end = (hunk.range.end as isize + delta).max(0) as usize;
            }
        }
    }

    /// 每次正文编辑（打字、粘贴、撤销或外部替换）后实时将待批阅的 `hunk.range` 平移对齐最新正文，
    /// 并对可能受多处替换影响的区间按最近 `old_text` 锚点二次校准。
    pub fn sync_with_source(&mut self, current: &str) {
        if self.snapshot == current {
            return;
        }
        if !self.snapshot.is_empty() {
            let (prefix, before_end, after_end) =
                crate::ui::editor::changed_bounds(&self.snapshot, current);
            self.rebase_after_edit(prefix..before_end, after_end.saturating_sub(prefix));
        }
        let len = current.len();
        for hunk in &mut self.hunks {
            hunk.range.start = hunk.range.start.min(len);
            hunk.range.end = hunk.range.end.min(len).max(hunk.range.start);
            if !hunk.old_text.is_empty()
                && current.get(hunk.range.clone()) != Some(hunk.old_text.as_str())
            {
                if let Some((best, _)) = current
                    .match_indices(&hunk.old_text)
                    .min_by_key(|(start, _)| start.abs_diff(hunk.range.start))
                {
                    hunk.range = best..best + hunk.old_text.len();
                }
            }
        }
        self.snapshot.clear();
        self.snapshot.push_str(current);
    }

    pub fn remap_path(&mut self, from: &std::path::Path, to: &std::path::Path) {
        if mochi_core::paths::paths_equal(&self.path, from) {
            self.path = to.to_path_buf();
        } else if mochi_core::paths::path_is_within(from, &self.path) {
            let norm_self = mochi_core::paths::normalize_native_path(&self.path);
            let norm_from = mochi_core::paths::normalize_native_path(from);
            if let Ok(rest) = norm_self.strip_prefix(&norm_from) {
                self.path = to.join(rest);
            }
        }
    }
}

pub fn measure_hunk_card(area: Rect, hunk: &Hunk) -> CardMetrics {
    // 对齐编辑器正文内容列，避免横跨整窗边缘显得突兀
    let origin_x = area.left + editor_preferences::current().padding_left;
    let content_w = document::content_width(area);
    let card_left = origin_x
        .max(area.left + 12.0)
        .min((area.right - 220.0).max(area.left + 8.0));
    let card_right = (card_left + content_w)
        .min(area.right - 16.0)
        .max(card_left + 200.0);
    let inner_w = (card_right - card_left - 34.0).max(120.0);

    let is_selection_ai = matches!(hunk.source, Source::SelectionAi { .. });
    let mut preview_lines: Vec<(bool, String)> = Vec::new();
    if !is_selection_ai && !hunk.old_text.is_empty() && hunk.range.is_empty() {
        for line in hunk.old_text.lines() {
            preview_lines.push((false, format!("- {line}")));
        }
    }
    if hunk.new_text.is_empty() {
        preview_lines.push((
            false,
            mochi_i18n::text("ui.inline_diff.delete_selection_placeholder").to_owned(),
        ));
    } else {
        for line in hunk.new_text.lines() {
            if is_selection_ai {
                preview_lines.push((true, line.to_owned()));
            } else {
                preview_lines.push((true, format!("+ {line}")));
            }
        }
    }

    let mut wrapped: Vec<(bool, String)> = Vec::new();
    for (is_add, text_line) in preview_lines {
        if text_line.is_empty() {
            wrapped.push((is_add, String::new()));
            continue;
        }
        let lines = wrap_plain(&text_line, TextStyle::Body, inner_w);
        if lines.is_empty() {
            wrapped.push((is_add, text_line));
        } else {
            for w in lines {
                wrapped.push((is_add, w));
            }
        }
    }
    if wrapped.is_empty() {
        wrapped.push((true, String::new()));
    }

    let visible_lines = wrapped.len().clamp(1, MAX_VISIBLE_LINES);
    let content_h = (wrapped.len() as f32) * LINE_HEIGHT;
    let visible_text_h = (visible_lines as f32) * LINE_HEIGHT;
    let body_h = visible_text_h + BODY_PAD_V * 2.0;
    let max_scroll = ScrollState::new(content_h, visible_text_h).max_offset();
    let card_h = HEADER_HEIGHT + body_h + FOOTER_HEIGHT;

    CardMetrics {
        card_left,
        card_right,
        body_h,
        card_h,
        max_scroll,
        wrapped,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn paint_hunk_card(
    list: &mut DrawList,
    area: Rect,
    old_rects: &[Rect],
    zone_anchor_y: Option<f32>,
    fallback_anchor: Option<Rect>,
    scroll: f32,
    hunk: &Hunk,
    idx: usize,
    active: bool,
    hover: Option<Action>,
    p: &Palette,
    hits: &mut Vec<DiffHit>,
    card_rects: &mut Vec<Rect>,
    card_slots: &mut Vec<CardSlot>,
) {
    // 原文选区使用温和主题水墨淡底，避免突兀粉红块与当前背景冲突
    let mark_tint = theme::mix(p.accent, p.surface_muted, 0.35);
    for r in old_rects {
        if let Some(clipped) = r.intersect_non_empty(&area) {
            list.rect_alpha(clipped, mark_tint, 0.36);
            list.hline(clipped.left, clipped.right, clipped.bottom - 1.0, p.accent);
        }
    }

    let metrics = measure_hunk_card(area, hunk);
    // 推开排版（View Zone）模式下直接按文档空间锚点随正文 1:1 滚动，不再吸顶遮挡相邻段落
    let card_top = if let Some(anchor_y) = zone_anchor_y {
        area.top + anchor_y + ZONE_MARGIN_V - scroll
    } else {
        old_rects
            .last()
            .map(|r| r.bottom + ZONE_MARGIN_V)
            .or_else(|| fallback_anchor.map(|r| r.bottom + ZONE_MARGIN_V))
            .unwrap_or(area.top + 16.0)
    };
    let card_rect = Rect::new(
        metrics.card_left,
        card_top,
        metrics.card_right,
        card_top + metrics.card_h,
    );
    let Some(visible_card) = card_rect.intersect_non_empty(&area) else {
        return;
    };

    let header_rect = Rect::new(
        card_rect.left + 2.0,
        card_rect.top + 1.0,
        card_rect.right - 1.0,
        card_rect.top + HEADER_HEIGHT,
    );
    let footer_top = card_rect.bottom - FOOTER_HEIGHT;
    let body_rect = Rect::new(
        card_rect.left + 2.0,
        header_rect.bottom,
        card_rect.right - 1.0,
        footer_top,
    );

    card_rects.push(visible_card);
    card_slots.push(CardSlot {
        hunk_index: idx,
        card_rect: visible_card,
        body_rect: body_rect.intersect(&area),
        max_scroll: metrics.max_scroll,
    });

    list.push_clip(area);

    // 差异面板使用直角边框，将绘制范围裁剪到 `area`。
    list.rect(card_rect, p.surface_elevated);
    list.rounded_border(
        card_rect,
        0.0,
        if active { p.border_strong() } else { p.border },
    );
    list.rect(
        Rect::new(
            card_rect.left,
            card_rect.top,
            card_rect.left + 2.0,
            card_rect.bottom,
        ),
        if active { p.accent } else { p.border_strong() },
    );

    // 2. 顶部极简标题栏
    list.rect(header_rect, p.surface_muted);
    list.hline(
        card_rect.left + 2.0,
        card_rect.right - 1.0,
        header_rect.bottom,
        p.border,
    );
    list.icon_centered(
        Rect::new(
            card_rect.left + 10.0,
            header_rect.top,
            card_rect.left + 24.0,
            header_rect.bottom,
        ),
        Icon::SPARKLES,
        12.0,
        p.accent_text(),
    );
    let title = match hunk.source {
        Source::SelectionAi { append: true } => {
            mochi_i18n::text("ui.inline_diff.title.continue_writing")
        }
        Source::SelectionAi { append: false } => mochi_i18n::text("ui.inline_diff.title.rewrite"),
        Source::RangeProposal => mochi_i18n::text("ui.inline_diff.title.range_proposal"),
    };
    let hint_reserve = if metrics.max_scroll > 0.0 {
        228.0
    } else {
        148.0
    };
    list.text(
        Rect::new(
            card_rect.left + 28.0,
            header_rect.top + 5.0,
            (card_rect.right - hint_reserve).max(card_rect.left + 90.0),
            header_rect.bottom,
        ),
        title,
        TextStyle::Caption,
        p.foreground,
    );
    if card_rect.width() >= 300.0 {
        let hint = if metrics.max_scroll > 0.0 {
            mochi_i18n::message(
                "ui.inline_diff.hint.scrollable",
                &[("count", metrics.wrapped.len().to_string())],
            )
        } else {
            mochi_i18n::text("ui.inline_diff.hint.compact").to_owned()
        };
        list.text_aligned(
            Rect::new(
                card_rect.right - hint_reserve,
                header_rect.top + 5.0,
                card_rect.right - 10.0,
                header_rect.bottom,
            ),
            &hint,
            TextStyle::Caption,
            p.muted,
            Align::Trailing,
        );
    }

    // 3. 正文预览区（支持完整内容包裹 + 超出 MAX_VISIBLE_LINES 时内部平滑滚轮 + 垂直滚动条）
    if let Some(body_clip) = body_rect.intersect_non_empty(&area) {
        list.push_clip(body_clip);
        let scroll_y = ScrollState::from_max(metrics.max_scroll).clamp(hunk.scroll);
        let mut y = body_rect.top + BODY_PAD_V - scroll_y;
        let text_right = if metrics.max_scroll > 0.0 {
            card_rect.right - 16.0
        } else {
            card_rect.right - 12.0
        };
        for (is_add, line) in &metrics.wrapped {
            if y + LINE_HEIGHT > body_clip.top && y < body_clip.bottom {
                let row = Rect::new(card_rect.left + 14.0, y, text_right, y + LINE_HEIGHT);
                let fg = if *is_add { p.foreground } else { p.muted };
                list.text(
                    Rect::new(row.left, row.top + 1.0, row.right, row.bottom),
                    line,
                    TextStyle::Body,
                    fg,
                );
            }
            y += LINE_HEIGHT;
        }
        if metrics.max_scroll > 0.0 {
            let track = Rect::new(
                card_rect.right - 7.0,
                body_rect.top + 4.0,
                card_rect.right - 3.0,
                body_rect.bottom - 4.0,
            );
            let total_h = (metrics.wrapped.len() as f32 * LINE_HEIGHT).max(1.0);
            let visible_h = (MAX_VISIBLE_LINES as f32) * LINE_HEIGHT;
            crate::ui::diff_view::paint_mini_scrollbar(
                list,
                track,
                scroll_y,
                metrics.max_scroll,
                visible_h / total_h,
                if active { p.accent } else { p.border_strong() },
                p,
            );
        }
        list.pop_clip();
    }

    // 4. 底部方形操作栏
    let footer_rect = Rect::new(
        card_rect.left + 2.0,
        footer_top,
        card_rect.right - 1.0,
        card_rect.bottom - 1.0,
    );
    list.rect(footer_rect, p.surface);
    list.hline(
        card_rect.left + 2.0,
        card_rect.right - 1.0,
        footer_top,
        p.border,
    );

    let btn_y = footer_top + 5.0;
    let btn_h = 24.0;
    let mut bx = card_rect.left + 10.0;
    let mut push_btn = |label: &str, icon: Icon, primary: bool, action: Action| {
        let w = text::measure(label, TextStyle::Caption) + 28.0;
        if bx + w > card_rect.right - 8.0 {
            return;
        }
        let r = Rect::new(bx, btn_y, bx + w, btn_y + btn_h);
        let is_hovered = hover == Some(action);
        let (bg, border, fg) = if primary {
            (
                theme::mix(
                    p.accent,
                    p.surface_elevated,
                    if is_hovered { 0.22 } else { 0.12 },
                ),
                p.accent,
                p.accent_text(),
            )
        } else if is_hovered {
            (p.surface_muted, p.border_strong(), p.foreground)
        } else {
            (p.background, p.border, p.foreground)
        };
        list.rect(r, bg);
        list.rounded_border(r, 0.0, border);
        list.icon_centered(
            Rect::new(r.left + 6.0, r.top, r.left + 19.0, r.bottom),
            icon,
            12.0,
            fg,
        );
        list.text(
            Rect::new(r.left + 21.0, r.top + 4.0, r.right - 6.0, r.bottom),
            label,
            TextStyle::Caption,
            fg,
        );
        if let Some(hit_rect) = r.intersect_non_empty(&area) {
            hits.push(DiffHit {
                rect: hit_rect,
                action,
            });
        }
        bx = r.right + 6.0;
    };

    let accept_label = match hunk.source {
        Source::SelectionAi { append: true } => {
            mochi_i18n::text("ui.inline_diff.action.apply_continuation")
        }
        _ => mochi_i18n::text("ui.inline_diff.action.replace"),
    };
    push_btn(accept_label, Icon::CHECK, true, Action::Accept(idx));
    if !matches!(hunk.source, Source::SelectionAi { append: true }) {
        push_btn(
            mochi_i18n::text("ui.inline_diff.action.insert_below"),
            Icon::ARROW_DOWN,
            false,
            Action::InsertBelow(idx),
        );
    }
    if hunk.prompt.is_some() {
        push_btn(
            mochi_i18n::text("ui.inline_diff.action.retry"),
            Icon::ROTATE_CW,
            false,
            Action::Retry(idx),
        );
    }
    push_btn(
        mochi_i18n::text("ui.inline_diff.action.reject"),
        Icon::X,
        false,
        Action::Reject(idx),
    );

    list.pop_clip();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rebase_shifts_subsequent_hunks_after_accept() {
        let mut session = Session {
            path: "a.md".into(),
            snapshot: String::new(),
            hunks: vec![
                Hunk {
                    id: "1".into(),
                    range: 0..4,
                    old_text: "abcd".into(),
                    new_text: "abcdef".into(),
                    prompt: None,
                    entry_ids: vec![],
                    source: Source::RangeProposal,
                    scroll: 0.0,
                },
                Hunk {
                    id: "2".into(),
                    range: 10..15,
                    old_text: "12345".into(),
                    new_text: "x".into(),
                    prompt: None,
                    entry_ids: vec![],
                    source: Source::RangeProposal,
                    scroll: 0.0,
                },
            ],
            active: 0,
            hover: None,
            hits: vec![],
            card_rects: vec![],
            card_slots: vec![],
        };
        let first = session.hunks.remove(0);
        session.rebase_after_edit(first.range, first.new_text.len());
        assert_eq!(session.hunks[0].range, 12..17);
    }

    #[test]
    fn inline_diff_card_uses_strictly_square_corners_and_theme_palette() {
        let mut list = DrawList::new();
        let area = Rect::new(40.0, 40.0, 960.0, 720.0);
        let old_rects = [Rect::new(120.0, 96.0, 180.0, 120.0)];
        let hunk = Hunk {
            id: "sel-1".into(),
            range: 0..6,
            old_text: "你好".into(),
            new_text: "Hello".into(),
            prompt: Some("将以下文本翻译成英文".into()),
            entry_ids: vec![],
            source: Source::SelectionAi { append: false },
            scroll: 0.0,
        };
        let mut hits = Vec::new();
        let mut card_rects = Vec::new();
        let mut card_slots = Vec::new();
        let p = crate::ui::theme::configured_palette(false);
        paint_hunk_card(
            &mut list,
            area,
            &old_rects,
            Some(80.0),
            None,
            0.0,
            &hunk,
            0,
            true,
            None,
            &p,
            &mut hits,
            &mut card_rects,
            &mut card_slots,
        );
        assert_eq!(card_rects.len(), 1);
        assert_eq!(hits.len(), 4);
        for cmd in list.cmds() {
            match cmd {
                crate::ui::draw::DrawCmd::RoundedRect { radius, .. }
                | crate::ui::draw::DrawCmd::RoundedRectAlpha { radius, .. }
                | crate::ui::draw::DrawCmd::RoundedBorder { radius, .. }
                | crate::ui::draw::DrawCmd::Surface { radius, .. }
                | crate::ui::draw::DrawCmd::SolidButton { radius, .. } => {
                    assert_eq!(*radius, 0.0, "inline diff card must use 0.0 square corners");
                }
                _ => {}
            }
        }
    }

    #[test]
    fn long_rewrite_preserves_all_lines_and_scrolls_inside_card_without_truncation() {
        let area = Rect::new(40.0, 40.0, 960.0, 720.0);
        let new_text = (1..=24)
            .map(|i| format!("第 {i} 行改写内容"))
            .collect::<Vec<_>>()
            .join("\n");
        let hunk = Hunk {
            id: "sel-long".into(),
            range: 0..12,
            old_text: "原始段落".into(),
            new_text,
            prompt: Some("扩写".into()),
            entry_ids: vec![],
            source: Source::SelectionAi { append: false },
            scroll: 0.0,
        };
        let metrics = measure_hunk_card(area, &hunk);
        assert_eq!(metrics.wrapped.len(), 24);
        assert!(
            metrics.max_scroll > 200.0,
            "expected scrollable body for 24 lines"
        );
        assert_eq!(metrics.wrapped.last().unwrap().1, "第 24 行改写内容");

        let p = crate::ui::theme::configured_palette(false);
        let mut session = Session {
            path: "a.md".into(),
            snapshot: String::new(),
            hunks: vec![hunk],
            active: 0,
            hover: None,
            hits: vec![],
            card_rects: vec![],
            card_slots: vec![],
        };
        let mut list = DrawList::new();
        paint_hunk_card(
            &mut list,
            area,
            &[],
            Some(40.0),
            None,
            0.0,
            &session.hunks[0],
            0,
            true,
            None,
            &p,
            &mut session.hits,
            &mut session.card_rects,
            &mut session.card_slots,
        );
        let slot = session.card_slots[0];
        let cx = (slot.card_rect.left + slot.card_rect.right) * 0.5;
        let cy = (slot.card_rect.top + slot.card_rect.bottom) * 0.5;
        assert!(session.scroll_at(cx, cy, -500.0));
        assert!(
            (session.hunks[0].scroll - metrics.max_scroll).abs() < 0.01,
            "scroll should clamp cleanly at max_scroll"
        );

        let mut bottom_list = DrawList::new();
        paint_hunk_card(
            &mut bottom_list,
            area,
            &[],
            Some(40.0),
            None,
            0.0,
            &session.hunks[0],
            0,
            true,
            None,
            &p,
            &mut Vec::new(),
            &mut Vec::new(),
            &mut Vec::new(),
        );
        let rendered_last_line = bottom_list.cmds().iter().any(|cmd| match cmd {
            crate::ui::draw::DrawCmd::Text { text, .. } => text == "第 24 行改写内容",
            _ => false,
        });
        assert!(
            rendered_last_line,
            "scrolling to bottom of inline diff card must reveal line 24 without truncation"
        );
    }
}
