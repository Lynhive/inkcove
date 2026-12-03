//! 统一文本差异（Side-by-Side / Unified / 行内修改高亮 / 增删统计徽标）绘制底座。

use std::ops::Range;

use mochi_core::text_diff::{DiffLineKind, SideCell, UnifiedRow};

use super::draw::{Align, DrawList, TextStyle};
use super::layout::Rect;
use super::text;
use super::theme::{self, Palette};

pub const SIDE_GUTTER_W: f32 = 44.0;
pub const INLINE_GUTTER_W: f32 = 76.0;
pub const SIGN_W: f32 = 18.0;
pub const REMOVE_RGB: u32 = 0xEB423D;
pub const ADD_RGB: u32 = 0x29B861;
pub const HUNK_RGB: u32 = 0x3B82F6;

pub fn row_height() -> f32 {
    TextStyle::Mono.line_height().max(22.0)
}

pub fn sign_color(kind: DiffLineKind, dark: bool, p: &Palette) -> u32 {
    match kind {
        DiffLineKind::Removed => {
            if dark {
                0xF87171
            } else {
                0xDC2626
            }
        }
        DiffLineKind::Added => {
            if dark {
                0x4ADE80
            } else {
                0x16A34A
            }
        }
        _ => p.muted,
    }
}

/// 在右界锚点左侧绘制 `+added` / `-removed` 统计胶囊，返回剩余可用右边界。
pub fn paint_stat_pills(
    list: &mut DrawList,
    right_limit: f32,
    top_y: f32,
    added_lines: usize,
    removed_lines: usize,
    min_left: f32,
    p: &Palette,
) -> f32 {
    let mut stat_right = right_limit;
    let rem_text = format!("-{removed_lines}");
    let add_text = format!("+{added_lines}");
    let dark = theme::is_dark(p);
    let rem_w = text::measure(&rem_text, TextStyle::Caption) + 12.0;
    let add_w = text::measure(&add_text, TextStyle::Caption) + 12.0;
    if stat_right - (rem_w + add_w + 8.0) > min_left {
        let rem_rect = Rect::from_size(stat_right - rem_w, top_y, rem_w, 22.0);
        list.rounded_rect_alpha(rem_rect, 4.0, REMOVE_RGB, if dark { 0.20 } else { 0.12 });
        list.text_aligned(
            rem_rect,
            &rem_text,
            TextStyle::Caption,
            if dark { 0xFCA5A5 } else { 0xB91C1C },
            Align::Center,
        );
        stat_right = rem_rect.left - 4.0;

        let add_rect = Rect::from_size(stat_right - add_w, top_y, add_w, 22.0);
        list.rounded_rect_alpha(add_rect, 4.0, ADD_RGB, if dark { 0.20 } else { 0.12 });
        list.text_aligned(
            add_rect,
            &add_text,
            TextStyle::Caption,
            if dark { 0x86EFAC } else { 0x15803D },
            Align::Center,
        );
        stat_right = add_rect.left - 10.0;
    }
    stat_right
}

pub fn paint_side_cell(
    list: &mut DrawList,
    col: Rect,
    cell: Option<&SideCell>,
    dark: bool,
    p: &Palette,
) {
    if col.is_empty() {
        return;
    }
    list.push_clip(col);
    match cell {
        None => {
            list.rect_alpha(col, p.hover_background(), 0.35);
            list.vline(col.left + SIDE_GUTTER_W, col.top, col.bottom, p.border);
        }
        Some(c) => {
            let (sign, tint) = match c.kind {
                DiffLineKind::Removed => ("-", Some(REMOVE_RGB)),
                DiffLineKind::Added => ("+", Some(ADD_RGB)),
                _ => (" ", None),
            };
            if let Some(rgb) = tint {
                list.rect_alpha(col, rgb, if dark { 0.16 } else { 0.10 });
            }
            let num_rect = Rect::new(
                col.left + 4.0,
                col.top,
                col.left + SIDE_GUTTER_W - 6.0,
                col.bottom,
            );
            list.text_aligned(
                num_rect,
                c.line_no.to_string(),
                TextStyle::Caption,
                p.muted,
                Align::Trailing,
            );
            list.vline(col.left + SIDE_GUTTER_W, col.top, col.bottom, p.border);

            let sign_rect = Rect::new(
                col.left + SIDE_GUTTER_W + 4.0,
                col.top,
                col.left + SIDE_GUTTER_W + SIGN_W,
                col.bottom,
            );
            list.text(
                sign_rect,
                sign,
                TextStyle::Mono,
                sign_color(c.kind, dark, p),
            );

            let text_rect = Rect::new(
                col.left + SIDE_GUTTER_W + SIGN_W,
                col.top,
                col.right - 6.0,
                col.bottom,
            );
            if !text_rect.is_empty() {
                if let Some(rgb) = tint {
                    paint_intraline_highlights(
                        list,
                        text_rect,
                        &c.text,
                        &c.highlights,
                        rgb,
                        if dark { 0.34 } else { 0.24 },
                    );
                }
                list.text(text_rect, &c.text, TextStyle::Mono, p.foreground);
            }
        }
    }
    list.pop_clip();
}

pub fn paint_unified_row(list: &mut DrawList, r: Rect, row: &UnifiedRow, dark: bool, p: &Palette) {
    let (sign, tint) = match row.kind {
        DiffLineKind::Removed => ("-", Some(REMOVE_RGB)),
        DiffLineKind::Added => ("+", Some(ADD_RGB)),
        _ => (" ", None),
    };
    if let Some(rgb) = tint {
        list.rect_alpha(r, rgb, if dark { 0.16 } else { 0.10 });
    }
    let half_g = INLINE_GUTTER_W * 0.5;
    if let Some(old) = row.old_line {
        list.text_aligned(
            Rect::new(r.left + 4.0, r.top, r.left + half_g - 4.0, r.bottom),
            old.to_string(),
            TextStyle::Caption,
            p.muted,
            Align::Trailing,
        );
    }
    list.vline(r.left + half_g, r.top, r.bottom, p.border);
    if let Some(new) = row.new_line {
        list.text_aligned(
            Rect::new(
                r.left + half_g + 4.0,
                r.top,
                r.left + INLINE_GUTTER_W - 4.0,
                r.bottom,
            ),
            new.to_string(),
            TextStyle::Caption,
            p.muted,
            Align::Trailing,
        );
    }
    list.vline(r.left + INLINE_GUTTER_W, r.top, r.bottom, p.border);

    list.text(
        Rect::new(
            r.left + INLINE_GUTTER_W + 4.0,
            r.top,
            r.left + INLINE_GUTTER_W + SIGN_W,
            r.bottom,
        ),
        sign,
        TextStyle::Mono,
        sign_color(row.kind, dark, p),
    );

    let text_rect = Rect::new(
        r.left + INLINE_GUTTER_W + SIGN_W,
        r.top,
        r.right - 8.0,
        r.bottom,
    );
    if !text_rect.is_empty() {
        if let Some(rgb) = tint {
            paint_intraline_highlights(
                list,
                text_rect,
                &row.text,
                &row.highlights,
                rgb,
                if dark { 0.34 } else { 0.24 },
            );
        }
        list.text(text_rect, &row.text, TextStyle::Mono, p.foreground);
    }
}

pub fn paint_hunk_row(list: &mut DrawList, r: Rect, header: &str, dark: bool, p: &Palette) {
    list.rect_alpha(r, HUNK_RGB, if dark { 0.14 } else { 0.08 });
    list.hline(r.left, r.right, r.top, p.border);
    list.hline(r.left, r.right, r.bottom - 1.0, p.border);
    list.text(
        Rect::new(r.left + 12.0, r.top, r.right - 12.0, r.bottom),
        header,
        TextStyle::Mono,
        if dark { 0x93C5FD } else { 0x1D4ED8 },
    );
}

pub fn paint_intraline_highlights(
    list: &mut DrawList,
    text_rect: Rect,
    line: &str,
    highlights: &[Range<usize>],
    rgb: u32,
    alpha: f32,
) {
    for r in highlights {
        if r.start >= r.end
            || r.end > line.len()
            || !line.is_char_boundary(r.start)
            || !line.is_char_boundary(r.end)
        {
            continue;
        }
        let prefix_w = text::measure(&line[..r.start], TextStyle::Mono);
        let span_w = text::measure(&line[r.clone()], TextStyle::Mono).max(3.0);
        let hl = Rect::new(
            text_rect.left + prefix_w,
            text_rect.top + 2.0,
            text_rect.left + prefix_w + span_w,
            text_rect.bottom - 2.0,
        )
        .intersect(&text_rect);
        if !hl.is_empty() {
            list.rounded_rect_alpha(hl, 2.5, rgb, alpha);
        }
    }
}

/// 卡片内嵌预览区的轻量纵向滑块（供行内 Diff 卡片等局部滚动区共享）。
pub fn paint_mini_scrollbar(
    list: &mut DrawList,
    track: Rect,
    scroll: f32,
    max_scroll: f32,
    visible_ratio: f32,
    thumb_color: u32,
    p: &Palette,
) {
    if max_scroll <= 0.0 || track.height() <= 12.0 {
        return;
    }
    list.rect_alpha(track, p.border, 0.45);
    let thumb_h = (track.height() * visible_ratio.clamp(0.05, 1.0)).clamp(18.0, track.height());
    let travel = (track.height() - thumb_h).max(0.0);
    let ratio = (scroll / max_scroll).clamp(0.0, 1.0);
    let thumb_top = track.top + travel * ratio;
    list.rect(
        Rect::new(track.left, thumb_top, track.right, thumb_top + thumb_h),
        thumb_color,
    );
}
