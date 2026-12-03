//! 多维表格看板视图（Board）的布局、绘制与跨列拖拽辅助逻辑。
use super::*;
use crate::ui::interaction::ScrollState;

pub(super) const COL_STRIDE: f32 = 280.0;
pub(super) const CARD_WIDTH: f32 = 268.0;
pub(super) const HEADER_HEIGHT: f32 = 42.0;
pub(super) const CARDS_TOP: f32 = 48.0;
pub(super) const CARD_TITLE_H: f32 = 38.0;
pub(super) const CARD_PROP_H: f32 = 32.0;
pub(super) const CARD_GAP: f32 = 12.0;
pub(super) const ADD_BTN_H: f32 = 34.0;

pub(super) fn is_empty_value(val: &Value) -> bool {
    match val {
        Value::Null => true,
        Value::String(s) => s.trim().is_empty(),
        Value::Array(arr) => {
            arr.is_empty()
                || arr
                    .iter()
                    .all(|v| v.is_null() || v.as_str().is_some_and(|s| s.trim().is_empty()))
        }
        _ => false,
    }
}

/// 返回看板卡片正文区需要展示的字段下标：
/// 1. 排除首列主键字段 `0`（已提拔为卡片大标题）；
/// 2. 排除当前分组列 `group_by` 自身的标签字段；
/// 3. 排除值为空的字段。
pub(super) fn card_fields(s: &State, record_idx: usize) -> Vec<usize> {
    s.cached_board_card_fields(record_idx)
}

pub(super) fn card_height(prop_count: usize) -> f32 {
    CARD_TITLE_H + prop_count as f32 * CARD_PROP_H + if prop_count > 0 { 6.0 } else { 0.0 }
}

pub(super) fn card_primary_title(t: &BaseTable, record_idx: usize) -> Option<String> {
    let primary_field = t.fields.first()?;
    let record = t.records.get(record_idx)?;
    let val = resolved_cell_value(t, record, primary_field);
    let formatted = format_cell_value(primary_field, &val);
    let trimmed = formatted.trim();
    (!trimmed.is_empty()).then(|| trimmed.replace('\n', " "))
}

pub(super) fn add_hits(l: &mut Layout, s: &State) {
    let groups = s.groups();
    let add_tail = if s.editing { ADD_BTN_H + 12.0 } else { 0.0 };
    l.max_x =
        ScrollState::new(groups.len() as f32 * COL_STRIDE + 12.0, l.body.width()).max_offset();
    let sx = s.scroll_x.min(l.max_x);
    let max_card_h = card_height(s.table().fields.len().saturating_sub(1));
    let est_unmeasured_h = CARD_TITLE_H + CARD_PROP_H + 6.0;
    let measure_bottom_limit = s.scroll_y + l.body.height() + max_card_h;

    let mut tallest = 0.0f32;
    for (g, (_, rows)) in groups.iter().enumerate() {
        let left = l.body.left + 12.0 + g as f32 * COL_STRIDE - sx;
        let col_visible = left + CARD_WIDTH >= l.body.left && left <= l.body.right;
        let mut col_h = 0.0f32;
        for (idx, &r) in rows.iter().enumerate() {
            if let Some(cached_h) = s.peek_board_card_height(r) {
                col_h += cached_h + CARD_GAP;
                continue;
            }
            if !col_visible || col_h + max_card_h < s.scroll_y {
                col_h += est_unmeasured_h + CARD_GAP;
                continue;
            }
            if col_h > measure_bottom_limit {
                let remaining = rows.len() - idx;
                col_h += remaining as f32 * (est_unmeasured_h + CARD_GAP);
                break;
            }
            let props = card_fields(s, r);
            col_h += card_height(props.len()) + CARD_GAP;
        }
        tallest = tallest.max(col_h + add_tail);
    }
    l.max_y = ScrollState::new(CARDS_TOP + tallest, l.body.height()).max_offset();

    let has_primary_field = !s.table().fields.is_empty();
    for (g, (option, rows)) in groups.iter().enumerate() {
        let left = l.body.left + 12.0 + g as f32 * COL_STRIDE - sx;
        if left + CARD_WIDTH < l.body.left || left > l.body.right {
            continue;
        }
        let mut add = |rect: Rect, hit: Hit| {
            let rect = Rect::new(
                rect.left.max(l.body.left),
                rect.top.max(l.body.top + HEADER_HEIGHT),
                rect.right.min(l.body.right),
                rect.bottom.min(l.body.bottom),
            );
            if rect.width() > 0.0 && rect.height() > 0.0 {
                l.entries.push((rect, hit));
            }
        };
        let mut y = l.body.top + CARDS_TOP - s.scroll_y.min(l.max_y);
        for &r in rows {
            if y > l.body.bottom {
                break;
            }
            if let Some(cached_h) = s.peek_board_card_height(r) {
                if y + cached_h < l.body.top + HEADER_HEIGHT {
                    y += cached_h + CARD_GAP;
                    continue;
                }
            } else if y + max_card_h < l.body.top + HEADER_HEIGHT {
                y += est_unmeasured_h + CARD_GAP;
                continue;
            }
            let props = card_fields(s, r);
            let h = card_height(props.len());
            if y + h >= l.body.top + HEADER_HEIGHT && y <= l.body.bottom {
                add(
                    Rect::new(left, y, left + CARD_WIDTH, y + h),
                    Hit::BoardCard(r),
                );
                if has_primary_field {
                    add(
                        Rect::new(left + 8.0, y + 2.0, left + 232.0, y + CARD_TITLE_H - 2.0),
                        Hit::Cell(r, 0),
                    );
                }
                add(
                    Rect::new(left + 234.0, y + 2.0, left + 264.0, y + CARD_TITLE_H - 2.0),
                    Hit::Record(r),
                );
                for (position, &f) in props.iter().enumerate() {
                    let cy = y + CARD_TITLE_H + position as f32 * CARD_PROP_H;
                    add(
                        Rect::new(left + 8.0, cy, left + 260.0, cy + CARD_PROP_H),
                        Hit::Cell(r, f),
                    );
                }
            }
            y += h + CARD_GAP;
        }
        if s.editing && y + ADD_BTN_H >= l.body.top + HEADER_HEIGHT && y <= l.body.bottom {
            let opt_idx = option.is_some().then_some(g);
            add(
                Rect::new(left, y, left + CARD_WIDTH, y + ADD_BTN_H),
                Hit::BoardAddRecord(opt_idx),
            );
        }
    }
}

pub(super) fn paint(list: &mut DrawList, s: &State, l: &Layout, p: &Palette) {
    list.rect(l.body, p.surface_muted);
    let groups = s.groups();
    let t = s.table();
    let max_card_h = card_height(t.fields.len().saturating_sub(1));
    let est_unmeasured_h = CARD_TITLE_H + CARD_PROP_H + 6.0;
    let active_drag = match &s.drag {
        Some(Drag::BoardCard {
            record,
            target_group,
            cursor_x,
            cursor_y,
            grab_dx,
            grab_dy,
            card_h,
            active: true,
            ..
        }) => Some((
            *record,
            *target_group,
            *cursor_x,
            *cursor_y,
            *grab_dx,
            *grab_dy,
            *card_h,
        )),
        _ => None,
    };

    for (g, (option, rows)) in groups.iter().enumerate() {
        let left = l.body.left + 12.0 + g as f32 * COL_STRIDE - s.scroll_x.min(l.max_x);
        if left + CARD_WIDTH < l.body.left || left > l.body.right {
            continue;
        }
        let col_rect = Rect::new(
            left - 4.0,
            l.body.top + HEADER_HEIGHT,
            left + CARD_WIDTH + 4.0,
            l.body.bottom,
        );
        if active_drag.is_some_and(|(_, target_g, ..)| target_g == g) {
            list.rounded_rect(col_rect, 6.0, theme::mix(p.accent, p.surface_muted, 0.10));
            list.rounded_border(col_rect, 6.0, theme::mix(p.accent, p.border, 0.55));
        }

        list.push_clip(Rect::new(
            left,
            l.body.top + HEADER_HEIGHT,
            left + CARD_WIDTH,
            l.body.bottom,
        ));
        let mut y = l.body.top + CARDS_TOP - s.scroll_y.min(l.max_y);
        for &r in rows {
            if y > l.body.bottom {
                break;
            }
            if let Some(cached_h) = s.peek_board_card_height(r) {
                if y + cached_h < l.body.top + HEADER_HEIGHT {
                    y += cached_h + CARD_GAP;
                    continue;
                }
            } else if y + max_card_h < l.body.top + HEADER_HEIGHT {
                y += est_unmeasured_h + CARD_GAP;
                continue;
            }
            let props = card_fields(s, r);
            let h = card_height(props.len());
            if y + h < l.body.top + HEADER_HEIGHT {
                y += h + CARD_GAP;
                continue;
            }
            let dragging_this = active_drag.is_some_and(|(drag_r, ..)| drag_r == r);
            paint_card(
                list,
                s,
                t,
                r,
                &props,
                Rect::new(left, y, left + CARD_WIDTH, y + h),
                dragging_this,
                false,
                p,
            );
            y += h + CARD_GAP;
        }
        if s.editing && y <= l.body.bottom {
            let opt_idx = option.is_some().then_some(g);
            let add_rect = Rect::new(left, y, left + CARD_WIDTH, y + ADD_BTN_H);
            let hovered = s.hover == Some(Hit::BoardAddRecord(opt_idx));
            let radius = board_card_radius().max(4.0);
            if hovered {
                list.rounded_rect(
                    add_rect,
                    radius,
                    theme::mix(p.background, p.surface_muted, 0.65),
                );
                list.rounded_border(add_rect, radius, p.border);
            }
            list.text(
                Rect::new(
                    left + 10.0,
                    add_rect.top,
                    left + CARD_WIDTH - 10.0,
                    add_rect.bottom,
                ),
                "+ 新建",
                TextStyle::Caption,
                if hovered { p.foreground } else { p.muted },
            );
        }
        list.pop_clip();

        let head = Rect::new(left, l.body.top, left + CARD_WIDTH, l.body.top + 40.0);
        list.rect(head, p.surface_muted);
        if let Some(o) = option {
            super::painting::pill(
                list,
                Rect::new(left + 4.0, head.top, left + 218.0, head.bottom),
                &o.label,
                o.color,
                p,
            );
        } else {
            list.text(
                Rect::new(left + 8.0, head.top, left + 210.0, head.bottom),
                mochi_i18n::text("ui.base_view.group.ungrouped"),
                TextStyle::Caption,
                p.muted,
            );
        }
        list.text(
            Rect::new(left + 231.0, head.top, left + 264.0, head.bottom),
            rows.len().to_string(),
            TextStyle::Caption,
            p.muted,
        );
    }

    if groups.is_empty() {
        list.text(
            Rect::new(
                l.body.left + 24.0,
                l.body.top + 24.0,
                l.body.right - 24.0,
                l.body.top + 70.0,
            ),
            mochi_i18n::text("ui.base_view.board.group_hint"),
            TextStyle::Label,
            p.muted,
        );
    }

    if let Some((record, _, cursor_x, cursor_y, grab_dx, grab_dy, card_h)) = active_drag {
        if record < t.records.len() {
            let props = card_fields(s, record);
            let ghost_left = cursor_x - grab_dx;
            let ghost_top = cursor_y - grab_dy;
            let ghost = Rect::new(
                ghost_left,
                ghost_top,
                ghost_left + CARD_WIDTH,
                ghost_top + card_h,
            );
            paint_card(list, s, t, record, &props, ghost, false, true, p);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_card(
    list: &mut DrawList,
    s: &State,
    t: &BaseTable,
    r: usize,
    props: &[usize],
    card: Rect,
    dimmed: bool,
    floating: bool,
    p: &Palette,
) {
    let radius = board_card_radius();
    let bg = if dimmed {
        theme::mix(p.background, p.surface_muted, 0.45)
    } else if floating {
        p.surface_elevated
    } else {
        p.background
    };
    let border = if floating {
        p.accent
    } else if s.selected.is_some_and(|(sr, _)| sr == r) {
        theme::mix(p.accent, p.border, 0.65)
    } else {
        p.border
    };
    list.rounded_rect(card, radius, bg);
    list.rounded_border(card, radius, border);

    let title = card_primary_title(t, r);
    let (title_text, title_color) = match title.as_deref() {
        Some(txt) => (txt, if dimmed { p.muted } else { p.foreground }),
        None => ("未命名", p.muted),
    };
    list.text(
        Rect::new(
            card.left + 12.0,
            card.top + 2.0,
            card.left + 232.0,
            card.top + CARD_TITLE_H,
        ),
        text::ellipsize(title_text, TextStyle::Label, 216.0),
        TextStyle::Label,
        title_color,
    );

    let more_btn = Rect::new(
        card.left + 234.0,
        card.top + 5.0,
        card.left + 262.0,
        card.top + 33.0,
    );
    if !floating && s.hover == Some(Hit::Record(r)) {
        list.hover_fill(more_btn, 4.0, p);
    }
    list.text_aligned(
        more_btn,
        "···",
        TextStyle::Caption,
        if !floating && s.hover == Some(Hit::Record(r)) {
            p.foreground
        } else {
            p.muted
        },
        crate::ui::draw::Align::Center,
    );

    if !props.is_empty() {
        list.hline(
            card.left + 10.0,
            card.right - 10.0,
            card.top + CARD_TITLE_H - 1.0,
            theme::mix(p.border, bg, 0.5),
        );
    }

    for (position, &f) in props.iter().enumerate() {
        let field = &t.fields[f];
        let cy = card.top + CARD_TITLE_H + position as f32 * CARD_PROP_H;
        list.text(
            Rect::new(card.left + 12.0, cy, card.left + 90.0, cy + CARD_PROP_H),
            text::ellipsize(&field.name, TextStyle::Tiny, 76.0),
            TextStyle::Tiny,
            p.muted,
        );
        let val = resolved_cell_value(t, &t.records[r], field);
        cell(
            list,
            Rect::new(card.left + 92.0, cy, card.left + 260.0, cy + CARD_PROP_H),
            field,
            &val,
            p,
        );
    }
}
