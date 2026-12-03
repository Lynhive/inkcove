//! 今日日程：单日 / 一周时间轴，外加右侧当天待办。
//!
//! 时间轴上所有东西都能直接操作：空白处拖出新日程，拖动块改时间，拖底边改时长，
//! 把右侧待办拖进来就排出一个时间块。已过时间但还没确认的块带琥珀描边和 ✓ ✗。

use super::visual::{self, Colors};
use super::*;

pub const HOUR_H: f32 = 52.0;
pub fn hour_height() -> f32 {
    crate::ui::settings_values::number("schedule.hourHeight", HOUR_H)
}
pub const GUTTER: f32 = 56.0;
pub fn time_gutter() -> f32 {
    crate::ui::settings_values::number("schedule.timeGutter", GUTTER)
}
pub const TODO_W: f32 = 290.0;
pub fn todo_width() -> f32 {
    crate::ui::settings_values::number("schedule.todoWidth", TODO_W)
}

fn slot_header_height() -> f32 {
    TextStyle::Small.font_size().max(14.0) + TextStyle::Tiny.font_size().max(11.0) + 21.0
}

fn compact_slot_height() -> f32 {
    TextStyle::Small.font_size().max(14.0) + 10.0
}

#[derive(Debug, Clone)]
pub struct Geo {
    pub grid: Rect,
    /// 零点所在的 y（已减去滚动）。
    pub top: f32,
    pub hour_h: f32,
    pub days: Vec<(NaiveDate, f32, f32)>,
}

impl Geo {
    /// Pointer position may extend past midnight inside a short card's visual
    /// padding. Moving and resizing retain that offset from the real schedule.
    pub fn pointer_minute(&self, y: f32) -> i64 {
        (((y - self.top) / self.hour_h) * 60.0) as i64
    }

    pub fn minute_at(&self, y: f32) -> i64 {
        self.pointer_minute(y).clamp(0, 24 * 60)
    }

    pub fn y_of(&self, minute: i64) -> f32 {
        self.top + minute as f32 / 60.0 * self.hour_h
    }

    pub fn date_at(&self, x: f32) -> Option<NaiveDate> {
        self.days
            .iter()
            .find(|(_, l, r)| x >= *l && x < *r)
            .map(|(d, _, _)| *d)
            .or_else(|| {
                let first = self.days.first()?;
                let last = self.days.last()?;
                Some(if x < first.1 { first.0 } else { last.0 })
            })
    }

    pub fn column(&self, date: NaiveDate) -> Option<(f32, f32)> {
        self.days
            .iter()
            .find(|(d, _, _)| *d == date)
            .map(|(_, l, r)| (*l, *r))
    }
}

pub fn clock(minute: i64) -> String {
    format!("{:02}:{:02}", minute / 60, minute % 60)
}

pub fn paint(
    list: &mut DrawList,
    area: Rect,
    st: &State,
    data: &AgendaData,
    lay: &mut Layout,
    panel_open: bool,
    p: &Palette,
) {
    let c = visual::colors(p);
    // 新建/编辑面板和当天待办共用右侧这一栏：面板开着就由它占位。
    let show_todos = !panel_open && !st.week && area.width() >= 720.0;
    let main = if show_todos {
        Rect::new(area.left, area.top, area.right - todo_width(), area.bottom)
    } else {
        area
    };
    let days = st.days();
    let mut y = main.top;

    // 概览条：今天被排掉多少、还剩多少、有几个待确认。
    if !st.week {
        y = paint_summary(list, lay, main, y, st, data, &c, p);
    }
    if let Some(plan) = &st.plan {
        y = paint_plan_banner(list, lay, main, y, plan, p);
    }
    if let Some(review) = &st.ai_review {
        y = timeline_preview::paint_ai_review_banner(list, lay, main, y, review, &days, &c, p);
    }

    let grid_left = main.left + time_gutter();
    let col_w = ((main.right - 12.0 - grid_left) / days.len() as f32).max(40.0);
    let columns: Vec<(NaiveDate, f32, f32)> = days
        .iter()
        .enumerate()
        .map(|(i, d)| {
            (
                *d,
                grid_left + i as f32 * col_w,
                grid_left + (i + 1) as f32 * col_w,
            )
        })
        .collect();

    if st.week {
        let head = Rect::new(main.left, y, main.right, y + 44.0);
        for (date, l, r) in &columns {
            let cell = Rect::new(*l, head.top, *r, head.bottom);
            let today = *date == st.today();
            let chosen = *date == st.date;
            if chosen {
                list.rounded_rect(
                    Rect::new(
                        cell.left + 2.0,
                        cell.top + 4.0,
                        cell.right - 2.0,
                        cell.bottom - 4.0,
                    ),
                    6.0,
                    p.surface_muted,
                );
            }
            list.text_aligned(
                Rect::new(cell.left, cell.top + 4.0, cell.right, cell.top + 22.0),
                at::weekday_label(*date),
                TextStyle::Caption,
                p.muted,
                Align::Center,
            );
            list.text_aligned(
                Rect::new(cell.left, cell.top + 20.0, cell.right, cell.bottom - 2.0),
                date.day().to_string(),
                TextStyle::Label,
                if today { p.accent } else { p.foreground },
                Align::Center,
            );
            lay.push(cell, Hit::DayHead(*date));
            if col_w >= 76.0 {
                let diary_r = Rect::new(
                    cell.right - 20.0,
                    cell.top + 4.0,
                    cell.right - 2.0,
                    cell.top + 22.0,
                );
                let diary_hovered = lay.hovered == Some(Hit::OpenDailyNote(*date));
                if diary_hovered {
                    list.rounded_rect(diary_r, 4.0, p.selection_background_on(p.background));
                }
                list.icon_centered(
                    diary_r,
                    Icon::BOOK_OPEN,
                    11.0,
                    if diary_hovered {
                        p.accent
                    } else {
                        theme::mix(p.muted, p.background, 0.45)
                    },
                );
                lay.push(diary_r, Hit::OpenDailyNote(*date));
            }
        }
        y = head.bottom;
    }

    let from = *days.first().unwrap_or(&st.date);
    let to = *days.last().unwrap_or(&st.date);
    let slots: Vec<query::Slot> = query::slots_between(data, from, to, st.now)
        .into_iter()
        .filter(|s| {
            s.status != EntryStatus::Cancelled || st.selected.as_deref() == Some(s.key.as_str())
        })
        .collect();

    y = paint_all_day(list, lay, main, y, &columns, &slots, st, data, &c, p);
    list.hline(main.left, main.right, y, p.border);

    let grid = Rect::new(main.left, y, main.right, main.bottom);
    let content = 24.0 * hour_height() + 16.0;
    lay.viewport = grid;
    lay.content_height = content;
    let geo = Geo {
        grid,
        top: grid.top + 8.0 - st.scroll,
        hour_h: hour_height(),
        days: columns.clone(),
    };
    lay.push(grid, Hit::Grid);
    list.push_clip(grid);

    // 工作时段外加一层淡底。
    let (work_from, work_to) = work_minutes(data);
    for (_, l, r) in &columns {
        let shade = theme::mix(p.surface_muted, p.background, 0.5);
        let a = geo.y_of(0);
        let b = geo.y_of(work_from);
        list.rect(Rect::new(*l, a, *r, b), shade);
        let a = geo.y_of(work_to);
        let b = geo.y_of(24 * 60);
        list.rect(Rect::new(*l, a, *r, b), shade);
    }
    for hour in 0..=24 {
        let hy = geo.y_of(hour * 60);
        list.hline(grid_left, main.right - 12.0, hy, p.border);
        if hour < 24 {
            list.text_aligned(
                Rect::new(main.left, hy - 8.0, grid_left - 8.0, hy + 8.0),
                format!("{hour:02}:00"),
                TextStyle::Tiny,
                p.muted,
                Align::Trailing,
            );
        }
    }
    for (_, l, _) in &columns {
        list.vline(*l, geo.y_of(0), geo.y_of(24 * 60), p.border);
    }

    let dragging_key = st
        .drag
        .as_ref()
        .filter(|d| d.moved)
        .and_then(|d| match &d.kind {
            DragKind::Move { key } | DragKind::Resize { key } => Some(key.clone()),
            _ => None,
        });

    for (date, left, right) in &columns {
        let compact = st.week && right - left < 140.0;
        let day_start = date.and_time(chrono::NaiveTime::MIN);
        let day_end = at::add_days(*date, 1).and_time(chrono::NaiveTime::MIN);
        let mut todays: Vec<&query::Slot> = slots
            .iter()
            .filter(|s| !s.all_day && s.start < day_end && s.end > day_start)
            .collect();
        todays.sort_by_key(|s| (s.start, std::cmp::Reverse(s.end)));
        let (rects, min_content_h) = timeline_preview::layout_day_slots(
            &todays,
            *date,
            *left,
            *right,
            compact,
            &geo,
            slot_header_height(),
            compact_slot_height(),
        );
        lay.content_height = lay.content_height.max(min_content_h);
        for (slot, r) in todays.iter().zip(rects) {
            if dragging_key.as_deref() == Some(slot.key.as_str()) {
                continue;
            }
            paint_slot(
                list,
                lay,
                grid,
                r,
                slot,
                *date,
                compact,
                slot.end <= day_end,
                data,
                st,
                &c,
                p,
            );
        }
    }

    // 自动排入与 AI 规划预览。
    if let Some(plan) = &st.plan {
        timeline_preview::paint_auto_place_blocks(
            list,
            lay,
            grid,
            &geo,
            plan,
            &st.plan_unchecked,
            &c,
            p,
        );
    }
    if let Some(review) = &st.ai_review {
        timeline_preview::paint_ai_review_blocks(list, lay, grid, &geo, st, review, &c, p);
    }

    // 拖拽中的幽灵块。
    if let Some(drag) = st
        .drag
        .as_ref()
        .filter(|d| d.moved || matches!(d.kind, DragKind::Create))
    {
        if drag.moved && drag.inside {
            if let Some((l, r)) = geo.column(drag.date) {
                let rect = Rect::new(
                    l + 3.0,
                    geo.y_of(drag.start) + 1.0,
                    r - 4.0,
                    geo.y_of(drag.end) - 1.0,
                );
                let is_ai_review = matches!(
                    drag.kind,
                    DragKind::AiReviewMove { .. } | DragKind::AiReviewResize { .. }
                );
                if is_ai_review {
                    list.rounded_rect_alpha(
                        rect,
                        6.0,
                        theme::mix(c.warning, p.surface_elevated, 0.16),
                        0.96,
                    );
                    timeline_preview::dashed_rounded_border(list, rect, c.warning);
                } else {
                    list.rounded_rect(rect, 6.0, p.selection_background_on(p.background));
                    list.rounded_border(rect, 6.0, p.accent);
                }
                let label = match &drag.kind {
                    DragKind::Create => tr("ui.agenda.day.new_schedule").to_owned(),
                    DragKind::Todo { task_id, .. } => data.title_of(task_id).unwrap_or_default(),
                    DragKind::Move { key } | DragKind::Resize { key } => {
                        query::slot_by_key(data, key, st.now)
                            .map(|s| s.title)
                            .unwrap_or_default()
                    }
                    DragKind::AiReviewMove { index } | DragKind::AiReviewResize { index } => st
                        .ai_review
                        .as_ref()
                        .and_then(|rv| rv.items.iter().find(|i| i.op_index == *index))
                        .map(|i| i.title.clone())
                        .unwrap_or_default(),
                };
                list.text(
                    Rect::new(
                        rect.left + 8.0,
                        rect.top + 2.0,
                        rect.right - 4.0,
                        rect.top + 20.0,
                    ),
                    text::ellipsize(&label, TextStyle::Small, rect.width() - 12.0),
                    TextStyle::Small,
                    p.foreground,
                );
                list.text(
                    Rect::new(
                        rect.left + 8.0,
                        rect.top + 18.0,
                        rect.right - 4.0,
                        rect.top + 34.0,
                    ),
                    format!(
                        "{} – {} · {}",
                        clock(drag.start),
                        clock(drag.end),
                        at::duration_label(drag.end - drag.start)
                    ),
                    TextStyle::Tiny,
                    p.muted,
                );
            }
        }
    }

    // 现在线。
    if let Some((l, r)) = geo.column(st.today()) {
        let ny = geo.y_of(at::minute_of_day(st.now) as i64);
        list.rect(Rect::new(l, ny - 1.0, r, ny + 1.0), c.now);
        list.rounded_rect(Rect::new(l - 4.0, ny - 4.0, l + 4.0, ny + 4.0), 4.0, c.now);
    }
    list.pop_clip();
    lay.geo = Some(geo);

    if show_todos {
        paint_todos(
            list,
            lay,
            Rect::new(main.right, area.top, area.right, area.bottom),
            st,
            data,
            &c,
            p,
        );
    }
}

fn paint_summary(
    list: &mut DrawList,
    lay: &mut Layout,
    main: Rect,
    y: f32,
    st: &State,
    data: &AgendaData,
    c: &Colors,
    p: &Palette,
) -> f32 {
    let (busy, capacity) = planner::day_load(data, st.date, st.now);
    let free_slots = planner::free_slots(data, st.date, st.now, None, 15);
    let free: i64 = free_slots.iter().map(|s| s.minutes()).sum();
    let confirm = query::confirm_queue(data, st.now).len();

    let pad = 16.0;
    let tile_gap = 8.0;
    let tile_h = 52.0;
    let tile_r = 8.0;
    let avail = main.width() - pad * 2.0;
    let show_free = st.date >= st.today();
    let show_confirm = confirm > 0;
    let show_countdown = core::countdown::featured(data, st.today()).is_some() && avail >= 420.0;

    let tile_count = 1 + show_free as usize + show_confirm as usize + show_countdown as usize;
    let tile_w = if tile_count > 1 {
        (avail - tile_gap * (tile_count - 1) as f32) / tile_count as f32
    } else {
        avail
    };
    let top = y + 6.0;
    let mut tx = main.left + pad;

    // Tile 1: 已安排
    {
        let tile = Rect::new(tx, top, tx + tile_w, top + tile_h);
        let ratio = busy as f32 / capacity.max(1) as f32;
        let color = if ratio > 0.9 {
            c.danger
        } else if ratio > 0.7 {
            c.warning
        } else {
            c.success
        };
        list.rounded_rect(tile, tile_r, p.surface_muted);
        list.icon_centered(
            Rect::new(
                tile.left + 8.0,
                tile.top + 6.0,
                tile.left + 22.0,
                tile.top + 20.0,
            ),
            Icon::CLOCK,
            11.0,
            p.muted,
        );
        list.text(
            Rect::new(
                tile.left + 26.0,
                tile.top + 6.0,
                tile.right - 6.0,
                tile.top + 20.0,
            ),
            tr("ui.agenda.day.summary.scheduled"),
            TextStyle::Tiny,
            p.muted,
        );
        let value = format!(
            "{} / {}",
            at::duration_label(busy),
            at::duration_label(capacity)
        );
        list.text(
            Rect::new(
                tile.left + 10.0,
                tile.top + 22.0,
                tile.right - 6.0,
                tile.top + 36.0,
            ),
            text::ellipsize(&value, TextStyle::Small, tile.width() - 16.0),
            TextStyle::Small,
            p.foreground,
        );
        visual::progress_bar(
            list,
            Rect::new(
                tile.left + 10.0,
                tile.top + 40.0,
                tile.right - 10.0,
                tile.top + 44.0,
            ),
            ratio,
            color,
            p,
        );
        tx += tile_w + tile_gap;
    }

    // Tile 2: 空闲
    if show_free {
        let tile = Rect::new(tx, top, tx + tile_w, top + tile_h);
        list.rounded_rect(tile, tile_r, theme::mix(p.surface_muted, p.background, 0.4));
        list.icon_centered(
            Rect::new(
                tile.left + 8.0,
                tile.top + 6.0,
                tile.left + 22.0,
                tile.top + 20.0,
            ),
            Icon::SUN,
            11.0,
            p.muted,
        );
        list.text(
            Rect::new(
                tile.left + 26.0,
                tile.top + 6.0,
                tile.right - 6.0,
                tile.top + 20.0,
            ),
            tr("ui.agenda.day.summary.free"),
            TextStyle::Tiny,
            p.muted,
        );
        list.text(
            Rect::new(
                tile.left + 10.0,
                tile.top + 22.0,
                tile.right - 6.0,
                tile.top + 36.0,
            ),
            at::duration_label(free),
            TextStyle::Small,
            p.foreground,
        );
        if let Some(slot) = free_slots.first() {
            let range = format!("{}-{}", at::hm(slot.start.time()), at::hm(slot.end.time()));
            list.text(
                Rect::new(
                    tile.left + 10.0,
                    tile.top + 37.0,
                    tile.right - 6.0,
                    tile.top + 49.0,
                ),
                text::ellipsize(&range, TextStyle::Tiny, tile.width() - 16.0),
                TextStyle::Tiny,
                p.muted,
            );
        }
        tx += tile_w + tile_gap;
    }

    // Tile 3: 待确认
    if show_confirm {
        let tile = Rect::new(tx, top, tx + tile_w, top + tile_h);
        list.rounded_rect(tile, tile_r, p.surface_muted);
        list.icon_centered(
            Rect::new(
                tile.left + 8.0,
                tile.top + 6.0,
                tile.left + 22.0,
                tile.top + 20.0,
            ),
            Icon::BELL,
            11.0,
            c.warning,
        );
        list.text(
            Rect::new(
                tile.left + 26.0,
                tile.top + 6.0,
                tile.right - 6.0,
                tile.top + 20.0,
            ),
            tr("ui.agenda.day.summary.needs_confirmation"),
            TextStyle::Tiny,
            c.warning,
        );
        list.text(
            Rect::new(
                tile.left + 10.0,
                tile.top + 22.0,
                tile.right - 6.0,
                tile.top + 36.0,
            ),
            msg("ui.agenda.count.items", &[("count", confirm.to_string())]),
            TextStyle::Small,
            c.warning,
        );
        lay.push(tile, Hit::ViewSwitch(View::Confirm));
        tx += tile_w + tile_gap;
    }

    // Tile 4: 倒数日
    if show_countdown {
        let tile = Rect::new(tx, top, tx + tile_w, top + tile_h);
        countdown::paint_day_summary_tile(list, lay, tile, tile_r, data, st.today(), c, p);
    }

    y + 64.0
}

fn paint_plan_banner(
    list: &mut DrawList,
    lay: &mut Layout,
    main: Rect,
    y: f32,
    plan: &[Placement],
    p: &Palette,
) -> f32 {
    let r = Rect::new(main.left + 16.0, y + 4.0, main.right - 16.0, y + 40.0);
    list.rounded_rect(r, 8.0, p.surface_muted);
    list.rounded_border(r, 8.0, p.border);
    list.rounded_rect(
        Rect::new(r.left, r.top + 8.0, r.left + 3.0, r.bottom - 8.0),
        1.5,
        p.accent,
    );
    let msg = if plan.is_empty() {
        tr("ui.agenda.day.plan.no_items").to_owned()
    } else {
        let minutes: i64 = plan
            .iter()
            .map(|x| at::minutes_between(x.start, x.end))
            .sum();
        msg(
            "ui.agenda.day.plan.preview",
            &[
                ("count", plan.len().to_string()),
                ("duration", at::duration_label(minutes)),
            ],
        )
    };
    list.icon_centered(
        Rect::new(r.left + 8.0, r.top, r.left + 28.0, r.bottom),
        Icon::ZAP,
        14.0,
        p.accent,
    );
    list.text_aligned(
        Rect::new(r.left + 32.0, r.top, r.right - 180.0, r.bottom),
        text::ellipsize(&msg, TextStyle::Small, r.width() - 220.0),
        TextStyle::Small,
        p.foreground,
        Align::Leading,
    );
    let mut x = r.right - 8.0;
    let discard = tr("ui.agenda.day.plan.discard");
    let w = button_width(discard, None);
    button(
        list,
        lay,
        Rect::new(x - w, r.top + 5.0, x, r.bottom - 5.0),
        discard,
        None,
        Btn::Ghost,
        Hit::PlanDiscard,
        p,
    );
    x -= w + 6.0;
    if !plan.is_empty() {
        let accept_all = tr("ui.agenda.day.plan.accept_all");
        let w = button_width(accept_all, None);
        button(
            list,
            lay,
            Rect::new(x - w, r.top + 5.0, x, r.bottom - 5.0),
            accept_all,
            None,
            Btn::Primary,
            Hit::PlanAccept,
            p,
        );
    }
    y + 46.0
}

#[allow(clippy::too_many_arguments)]
fn paint_all_day(
    list: &mut DrawList,
    lay: &mut Layout,
    main: Rect,
    y: f32,
    columns: &[(NaiveDate, f32, f32)],
    slots: &[query::Slot],
    st: &State,
    data: &AgendaData,
    c: &Colors,
    p: &Palette,
) -> f32 {
    let per_day: Vec<Vec<&query::Slot>> = columns
        .iter()
        .map(|(date, _, _)| {
            let start = date.and_time(chrono::NaiveTime::MIN);
            let end = at::add_days(*date, 1).and_time(chrono::NaiveTime::MIN);
            slots
                .iter()
                .filter(|s| s.all_day && s.start < end && s.end > start)
                .collect()
        })
        .collect();
    let max_items = per_day.iter().map(Vec::len).max().unwrap_or(0);
    if max_items == 0 {
        return y;
    }
    let visible_rows = if st.all_day_expanded {
        max_items
    } else {
        max_items.min(3)
    };
    let has_overflow = max_items > 3;
    let toggle_h = if has_overflow { 22.0 } else { 0.0 };
    let h = visible_rows as f32 * 32.0 + 8.0 + toggle_h;

    let bg = Rect::new(main.left + time_gutter() - 4.0, y, main.right - 8.0, y + h);
    list.rounded_rect(bg, 6.0, theme::mix(p.surface_muted, p.background, 0.3));

    list.text_aligned(
        Rect::new(
            main.left,
            y + 4.0,
            main.left + time_gutter() - 8.0,
            y + 24.0,
        ),
        tr("ui.agenda.day.all_day"),
        TextStyle::Tiny,
        p.muted,
        Align::Trailing,
    );
    for ((_, l, r), items) in columns.iter().zip(&per_day) {
        let limit = if st.all_day_expanded {
            items.len()
        } else {
            items.len().min(3)
        };
        for (i, slot) in items.iter().enumerate().take(limit) {
            let top = y + 4.0 + i as f32 * 32.0;
            let rect = Rect::new(l + 3.0, top, r - 4.0, top + 28.0);
            let color = visual::slot_color(data, slot, c);
            let selected = st.selected.as_deref() == Some(slot.key.as_str());
            let tracks_completion = slot.schedule_type.tracks_completion();
            let tint = if !tracks_completion || slot.status == EntryStatus::Planned {
                0.10
            } else {
                0.04
            };
            let fill = theme::mix(color, p.surface_elevated, tint);
            list.rounded_rect_alpha(rect, 5.0, fill, 1.0);
            if selected {
                list.rounded_border(rect, 5.0, color);
            }
            let fg = if !tracks_completion || slot.status == EntryStatus::Planned {
                p.foreground
            } else {
                p.muted
            };
            let fg = if selected && slot.status == EntryStatus::Cancelled {
                p.foreground
            } else {
                fg
            };
            let title_left = if tracks_completion {
                rect.left + 8.0
            } else {
                visual::daily_life_marker(
                    list,
                    Rect::new(
                        rect.left + 6.0,
                        rect.top + 1.0,
                        rect.right - 4.0,
                        rect.bottom - 1.0,
                    ),
                    p,
                )
            };
            let title = if slot.status == EntryStatus::Cancelled {
                msg(
                    "ui.agenda.day.cancelled_title",
                    &[("title", slot.title.clone())],
                )
            } else {
                slot.title.clone()
            };
            list.text_aligned(
                Rect::new(title_left, rect.top, rect.right - 4.0, rect.bottom),
                text::ellipsize(
                    &title,
                    TextStyle::Small,
                    (rect.right - 4.0 - title_left).max(0.0),
                ),
                TextStyle::Small,
                fg,
                Align::Leading,
            );
            lay.push(rect, Hit::Slot(slot.key.clone()));
        }
    }
    if has_overflow {
        let ty = y + visible_rows as f32 * 32.0 + 6.0;
        let icon = if st.all_day_expanded {
            Icon::CHEVRON_UP
        } else {
            Icon::CHEVRON_DOWN
        };
        let label = if st.all_day_expanded {
            tr("ui.agenda.day.collapse").to_owned()
        } else {
            msg(
                "ui.agenda.day.expand_all",
                &[("count", max_items.to_string())],
            )
        };
        let tr = Rect::new(
            main.left + time_gutter(),
            ty,
            main.left + time_gutter() + 100.0,
            ty + 18.0,
        );
        list.icon_centered(
            Rect::new(tr.left, tr.top, tr.left + 14.0, tr.bottom),
            icon,
            11.0,
            p.muted,
        );
        list.text_aligned(
            Rect::new(tr.left + 16.0, tr.top, tr.right, tr.bottom),
            label,
            TextStyle::Tiny,
            p.muted,
            Align::Leading,
        );
        lay.push(tr, Hit::AllDayToggle);
    }
    y + h + 4.0
}

#[allow(clippy::too_many_arguments)]
fn paint_slot(
    list: &mut DrawList,
    lay: &mut Layout,
    clip: Rect,
    r: Rect,
    slot: &query::Slot,
    date: NaiveDate,
    compact: bool,
    resize_at_end: bool,
    data: &AgendaData,
    st: &State,
    c: &Colors,
    p: &Palette,
) {
    let color = visual::slot_color(data, slot, c);
    let tracks_completion = slot.schedule_type.tracks_completion();
    let selected = st.selected.as_deref() == Some(slot.key.as_str());
    let completed = tracks_completion && slot.status != EntryStatus::Planned;
    let fill = theme::mix(
        color,
        p.surface_elevated,
        if completed { 0.025 } else { 0.055 },
    );
    let header_fill = theme::mix(
        color,
        p.surface_elevated,
        if selected { 0.16 } else { 0.10 },
    );
    let fg = p.foreground;
    let secondary = theme::mix(color, p.foreground, 0.16);
    // Keep content readable when window surfaces are replaced with wallpaper.
    list.rounded_rect_alpha(r, 6.0, fill, 1.0);
    let header_h = if compact {
        compact_slot_height()
    } else {
        slot_header_height()
    }
    .min(r.height());
    let header_top = r.top.max(clip.top + 2.0).min(r.bottom - header_h);
    let header = Rect::new(r.left, header_top, r.right, header_top + header_h);
    list.rounded_rect_alpha(header, 6.0, header_fill, 1.0);
    list.rounded_rect(
        Rect::new(r.left, r.top + 3.0, r.left + 1.0, r.bottom - 3.0),
        0.5,
        color,
    );
    if tracks_completion && slot.needs_confirm {
        list.rounded_border(r, 6.0, c.warning);
    } else if selected || slot.is_now(st.now) {
        list.rounded_border(r, 6.0, color);
    }
    lay.push_clipped(r, clip, Hit::Slot(slot.key.clone()));
    if resize_at_end && !slot.all_day {
        let handle = Rect::new(r.left, r.bottom - 5.0, r.right, r.bottom + 1.0);
        lay.push_clipped(handle, clip, Hit::SlotResize(slot.key.clone()));
    }
    let content_clip = r.intersect(&clip);
    list.push_clip(content_clip);
    let mut title = slot.title.clone();
    if slot.task_deleted {
        title = msg("ui.agenda.day.deleted_task_title", &[("title", title)]);
    }
    if slot.status == EntryStatus::Cancelled {
        title = msg("ui.agenda.day.cancelled_title", &[("title", title)]);
    }
    let tight = compact || (!slot.needs_confirm && r.height() < 38.0);
    let title_top = header.top + if tight { 3.0 } else { 5.0 };
    let title_bottom =
        (title_top + TextStyle::Small.font_size().max(14.0) + 4.0).min(header.bottom - 3.0);
    let mut left = r.left + if compact { 4.0 } else { 8.0 };
    if !compact && !tracks_completion && r.width() >= 60.0 {
        left = visual::daily_life_marker(
            list,
            Rect::new(left, title_top, r.right - 4.0, title_bottom),
            p,
        );
    } else if !compact && slot.routine_id.is_some() && r.width() >= 60.0 {
        list.icon_centered(
            Rect::new(left, title_top, left + 14.0, title_bottom),
            Icon::REPEAT,
            11.0,
            color,
        );
        left += 16.0;
    } else if !compact && slot.task_id.is_some() && r.width() >= 60.0 {
        let done = slot.task_status == Some(TaskStatus::Done);
        let check_r = Rect::new(left, title_top, left + 14.0, title_bottom);
        visual::check_circle(list, check_r, done, color, p);
        if let Some(ref tid) = slot.task_id {
            let hit_r = Rect::new(left - 3.0, title_top - 3.0, left + 18.0, title_bottom + 3.0);
            lay.push_clipped(hit_r, content_clip, Hit::Check(tid.clone()));
        }
        left += 20.0;
    }
    let show_focus_btn = !compact
        && crate::ui::settings_values::installed_packs()
            .supports(mochi_core::official_packs::OfficialPackId::Pomodoro)
        && !lay.read_only
        && tracks_completion
        && !slot.needs_confirm
        && slot.status == EntryStatus::Planned
        && r.width() >= 156.0;
    let buttons = if !compact && tracks_completion && slot.needs_confirm && r.width() >= 176.0 {
        60.0
    } else if show_focus_btn {
        24.0
    } else if !compact && tracks_completion && slot.status == EntryStatus::Done && r.width() >= 60.0
    {
        20.0
    } else {
        0.0
    };
    let text_right = r.right - if compact { 4.0 } else { 6.0 } - buttons;
    let title_w = (text_right - left).max(0.0);
    let shown = text::ellipsize(&title, TextStyle::Small, title_w);
    let tr = Rect::new(left, title_top, text_right, title_bottom);
    list.text(tr, shown.clone(), TextStyle::Small, fg);
    if tracks_completion && slot.status == EntryStatus::Skipped {
        let w = text::measure(&shown, TextStyle::Small);
        list.hline(left, left + w, tr.top + 10.0, p.muted);
    }
    if show_focus_btn {
        let focus_hit = Hit::StartFocus {
            id: slot.key.clone(),
            title: slot.title.clone(),
        };
        let play_r = Rect::new(r.right - 26.0, title_top, r.right - 6.0, title_bottom);
        let play_hovered = lay.hovered.as_ref() == Some(&focus_hit);
        if play_hovered {
            list.rounded_rect(play_r, 4.0, p.selection_background_on(header_fill));
        }
        list.icon_centered(
            play_r,
            Icon::PLAY,
            10.5,
            if play_hovered { p.accent } else { secondary },
        );
        lay.push_clipped(play_r, content_clip, focus_hit);
    } else if tracks_completion && slot.status == EntryStatus::Done && buttons > 0.0 {
        list.icon_centered(
            Rect::new(r.right - 24.0, title_top, r.right - 6.0, title_bottom),
            Icon::CHECK,
            12.0,
            c.success,
        );
    }
    if !compact && header.bottom - (title_bottom + 2.0) >= 12.0 {
        let mut meta = slot_time_label(slot, date, text_right - r.left - 8.0);
        if !slot.location.is_empty() {
            meta.push_str(" · ");
            meta.push_str(&slot.location);
        }
        list.text(
            Rect::new(
                r.left + 8.0,
                title_bottom + 2.0,
                text_right,
                header.bottom - 4.0,
            ),
            text::ellipsize(&meta, TextStyle::Tiny, (text_right - r.left - 8.0).max(0.0)),
            TextStyle::Tiny,
            secondary,
        );
    }
    if tracks_completion && slot.needs_confirm && buttons > 0.0 {
        let b1 = Rect::new(r.right - 62.0, title_top, r.right - 36.0, title_top + 26.0);
        let b2 = Rect::new(r.right - 32.0, title_top, r.right - 6.0, title_top + 26.0);
        list.rounded_rect_alpha(
            b1,
            5.0,
            theme::mix(c.success, p.surface_elevated, 0.12),
            1.0,
        );
        list.icon_centered(b1, Icon::CHECK, 11.0, c.success);
        list.rounded_rect_alpha(b2, 5.0, theme::mix(c.danger, p.surface_elevated, 0.10), 1.0);
        list.icon_centered(b2, Icon::X, 11.0, c.danger);
        lay.push_clipped(
            b1,
            content_clip,
            Hit::SlotConfirm(slot.key.clone(), EntryStatus::Done),
        );
        lay.push_clipped(
            b2,
            content_clip,
            Hit::SlotConfirm(slot.key.clone(), EntryStatus::Skipped),
        );
    }
    list.pop_clip();
}

fn slot_time_label(slot: &query::Slot, date: NaiveDate, width: f32) -> String {
    let range = if slot.start.date() == slot.end.date() {
        format!("{}–{}", at::hm(slot.start.time()), at::hm(slot.end.time()))
    } else {
        format!(
            "{}–{}",
            slot.start.format("%m.%d %H:%M"),
            slot.end.format("%m.%d %H:%M")
        )
    };
    let full = format!("{} · {}", range, at::duration_short(slot.minutes()));
    if text::measure(&full, TextStyle::Tiny) <= width {
        full
    } else if text::measure(&range, TextStyle::Tiny) <= width {
        range
    } else {
        let start = if slot.start.date() < date {
            "00:00".to_owned()
        } else {
            at::hm(slot.start.time())
        };
        let end = if slot.end.date() > date {
            "24:00".to_owned()
        } else {
            at::hm(slot.end.time())
        };
        format!("{start}–{end}")
    }
}

/// 右侧当天待办。按分组依次排列，同一任务只出现一次。
pub fn todo_groups(
    data: &AgendaData,
    date: NaiveDate,
    now: NaiveDateTime,
) -> Vec<(&'static str, Vec<String>)> {
    let todos = query::day_todos(data, date, now);
    let mut groups = Vec::new();
    for (label, ids) in [
        ("ui.agenda.todo.group.overdue", todos.overdue),
        (
            "ui.agenda.experience.todo.repeating_overdue",
            todos.repeating_overdue,
        ),
        ("ui.agenda.todo.group.due_today", todos.due),
        (
            "ui.agenda.experience.todo.planned_carryover",
            todos.carryover,
        ),
        ("ui.agenda.todo.group.planned_today", todos.planned),
        ("ui.agenda.todo.group.scheduled", todos.scheduled),
        ("ui.agenda.todo.group.doing", todos.doing),
        ("ui.agenda.experience.todo.available", todos.available),
    ] {
        if !ids.is_empty() {
            groups.push((label, ids));
        }
    }
    groups
}

const CARD_H: f32 = 54.0;
pub fn todo_card_height() -> f32 {
    crate::ui::settings_values::number("schedule.todoCardHeight", CARD_H)
}

#[allow(clippy::too_many_arguments)]
fn paint_todos(
    list: &mut DrawList,
    lay: &mut Layout,
    area: Rect,
    st: &State,
    data: &AgendaData,
    c: &Colors,
    p: &Palette,
) {
    list.surface(area, theme::mix(p.surface_muted, p.background, 0.45));
    list.vline(area.left, area.top, area.bottom, p.border);
    let head = Rect::new(
        area.left + 14.0,
        area.top + 8.0,
        area.right - 12.0,
        area.top + 36.0,
    );
    let label = if st.date == st.today() {
        tr("ui.agenda.todo.title.today").to_owned()
    } else {
        msg(
            "ui.agenda.todo.title.date",
            &[("date", at::relative_date_label(st.date, st.today()))],
        )
    };
    list.text_aligned(head, label, TextStyle::Label, p.foreground, Align::Leading);
    let new_todo = tr("ui.agenda.todo.new");
    let w = button_width(new_todo, Some(Icon::PLUS));
    button(
        list,
        lay,
        Rect::new(head.right - w, head.top, head.right, head.bottom),
        new_todo,
        Some(Icon::PLUS),
        Btn::Ghost,
        Hit::New(Kind::Task),
        p,
    );
    let view = Rect::new(area.left + 1.0, head.bottom + 6.0, area.right, area.bottom);
    lay.push(view, Hit::Blank);
    let groups = todo_groups(data, st.date, st.now);
    list.push_clip(view);
    let mut y = view.top - st.todo_scroll;
    if groups.is_empty() {
        list.icon_centered(
            Rect::new(
                (view.left + view.right) / 2.0 - 12.0,
                y + 14.0,
                (view.left + view.right) / 2.0 + 12.0,
                y + 38.0,
            ),
            Icon::CHECK_CIRCLE2,
            18.0,
            theme::mix(p.muted, p.background, 0.5),
        );
        list.text_aligned(
            Rect::new(view.left + 14.0, y + 42.0, view.right - 14.0, y + 60.0),
            tr("ui.agenda.todo.empty.today"),
            TextStyle::Small,
            p.muted,
            Align::Center,
        );
        y += 74.0;
    }
    let day_todos = query::day_todos(data, st.date, st.now);
    for (label, ids) in &groups {
        let color = match *label {
            "ui.agenda.todo.group.overdue" => c.danger,
            "ui.agenda.experience.todo.repeating_overdue" => c.routine,
            "ui.agenda.todo.group.due_today" | "ui.agenda.experience.todo.planned_carryover" => {
                c.warning
            }
            _ => p.muted,
        };
        if matches!(
            *label,
            "ui.agenda.todo.group.overdue" | "ui.agenda.experience.todo.planned_carryover"
        ) {
            let group_h = 28.0 + ids.len() as f32 * todo_card_height() + 4.0;
            list.rounded_rect_alpha(
                Rect::new(view.left + 4.0, y, view.right - 4.0, y + group_h),
                6.0,
                color,
                0.06,
            );
        }
        list.text(
            Rect::new(view.left + 14.0, y + 6.0, view.right - 12.0, y + 24.0),
            msg(
                "ui.agenda.todo.group.count",
                &[
                    ("label", tr(label).to_owned()),
                    ("count", ids.len().to_string()),
                ],
            ),
            TextStyle::Caption,
            color,
        );
        if *label == "ui.agenda.experience.todo.planned_carryover" && !lay.read_only {
            let move_label = tr("ui.agenda.experience.todo.rollover_today");
            let bw = (text::measure(move_label, TextStyle::Tiny) + 14.0).min(110.0);
            let btn_r = Rect::new(view.right - 10.0 - bw, y + 4.0, view.right - 10.0, y + 24.0);
            let hovered = lay.hovered.as_ref() == Some(&Hit::RolloverCarryover);
            list.rounded_rect(
                btn_r,
                5.0,
                if hovered {
                    theme::mix(c.warning, p.surface_muted, 0.22)
                } else {
                    theme::mix(c.warning, p.surface, 0.12)
                },
            );
            list.text_aligned(btn_r, move_label, TextStyle::Tiny, c.warning, Align::Center);
            lay.push_clipped(btn_r, view, Hit::RolloverCarryover);
        }
        y += 28.0;
        for id in ids {
            let r = Rect::new(
                view.left + 10.0,
                y,
                view.right - 10.0,
                y + todo_card_height() - 6.0,
            );
            if *label == "ui.agenda.experience.todo.repeating_overdue" {
                if let Some(info) = day_todos
                    .routine_interruptions
                    .iter()
                    .find(|item| &item.representative_task_id == id)
                {
                    paint_habit_interruption_card(list, lay, view, r, info, st, c, p);
                    y += todo_card_height();
                    continue;
                }
            }
            let Some(task) = data.task(id) else { continue };
            paint_todo_card(list, lay, view, r, task, data, st, c, p);
            y += todo_card_height();
        }
        y += 4.0;
    }
    if st.date == st.today() {
        let completed = query::day_todos(data, st.date, st.now).done.len();
        if completed > 0 {
            list.text(
                Rect::new(view.left + 14.0, y + 6.0, view.right - 12.0, y + 24.0),
                msg(
                    "ui.agenda.experience.todo.completed_today",
                    &[("count", completed.to_string())],
                ),
                TextStyle::Tiny,
                c.success,
            );
            y += 28.0;
        }
    }
    list.text(
        Rect::new(view.left + 14.0, y + 6.0, view.right - 12.0, y + 24.0),
        tr("ui.agenda.todo.drag_hint"),
        TextStyle::Tiny,
        p.muted,
    );
    y += 28.0;
    if !groups.is_empty() {
        let view_all = tr("ui.agenda.todo.view_all");
        let bw = button_width(view_all, Some(Icon::LIST_TODO));
        button(
            list,
            lay,
            Rect::new(
                view.left + 10.0,
                y,
                (view.left + 10.0 + bw).min(view.right - 10.0),
                y + 28.0,
            ),
            view_all,
            Some(Icon::LIST_TODO),
            Btn::Ghost,
            Hit::ViewSwitch(View::Todos),
            p,
        );
        y += 36.0;
    } else {
        y += 4.0;
    }
    list.pop_clip();
    lay.todo_rect = view;
    lay.todo_height = y + st.todo_scroll - view.top;
}

#[allow(clippy::too_many_arguments)]
pub fn paint_todo_card(
    list: &mut DrawList,
    lay: &mut Layout,
    clip: Rect,
    r: Rect,
    task: &core::Task,
    data: &AgendaData,
    st: &State,
    c: &Colors,
    p: &Palette,
) {
    let done = task.status == TaskStatus::Done;
    let processed = !task.status.is_open();
    let selected = st.selected.as_deref() == Some(task.id.as_str());
    list.rounded_rect(r, 8.0, p.background);
    list.rounded_border(r, 8.0, if selected { p.accent } else { p.border });
    if let Some(color) = visual::priority_color(c, task.priority) {
        list.rounded_rect(
            Rect::new(r.left, r.top + 8.0, r.left + 3.0, r.bottom - 8.0),
            1.5,
            color,
        );
    }
    let check = Rect::new(r.left + 6.0, r.top + 4.0, r.left + 30.0, r.top + 26.0);
    visual::task_marker(list, check, task.status, c, p);
    let show_focus_btn = task.status.is_open()
        && !lay.read_only
        && r.width() >= 140.0
        && crate::ui::settings_values::installed_packs()
            .supports(mochi_core::official_packs::OfficialPackId::Pomodoro);
    let title_right = if show_focus_btn {
        r.right - 34.0
    } else {
        r.right - 8.0
    };
    let title_r = Rect::new(r.left + 32.0, r.top + 4.0, title_right, r.top + 26.0);
    let shown = text::ellipsize(&task.title, TextStyle::Small, title_r.width().max(0.0));
    list.text_aligned(
        title_r,
        shown.clone(),
        TextStyle::Small,
        if processed { p.muted } else { p.foreground },
        Align::Leading,
    );
    if done {
        list.hline(
            title_r.left,
            title_r.left + text::measure(&shown, TextStyle::Small),
            title_r.top + 11.0,
            p.muted,
        );
    }
    let overdue = query::is_overdue(task, st.now);
    let meta: Vec<String> = visual::task_meta(data, task, st.now)
        .into_iter()
        .map(|(s, _)| s)
        .collect();
    let meta = if meta.is_empty() {
        task.goal_id
            .as_deref()
            .map(|g| {
                msg(
                    "ui.agenda.todo.for_goal",
                    &[("goal", data.title_of(g).unwrap_or_default())],
                )
            })
            .unwrap_or_else(|| tr("ui.agenda.todo.unscheduled").to_owned())
    } else {
        meta.join(" · ")
    };
    list.text_aligned(
        Rect::new(r.left + 32.0, r.top + 25.0, r.right - 8.0, r.bottom - 3.0),
        text::ellipsize(&meta, TextStyle::Tiny, r.width() - 42.0),
        TextStyle::Tiny,
        if overdue { c.danger } else { p.muted },
        Align::Leading,
    );
    lay.push_clipped(r, clip, Hit::Todo(task.id.clone()));
    if task.status.is_open() {
        lay.push_clipped(check, clip, Hit::Check(task.id.clone()));
    }
    if show_focus_btn {
        let focus_hit = Hit::StartFocus {
            id: task.id.clone(),
            title: task.title.clone(),
        };
        let play_r = Rect::new(r.right - 30.0, r.top + 4.0, r.right - 6.0, r.top + 26.0);
        let play_hovered = lay.hovered.as_ref() == Some(&focus_hit);
        list.rounded_rect(
            play_r,
            5.0,
            if play_hovered {
                theme::mix(p.accent, p.surface_muted, 0.14)
            } else {
                p.surface_muted
            },
        );
        list.icon_centered(
            play_r,
            Icon::PLAY,
            10.5,
            if play_hovered { p.accent } else { p.muted },
        );
        lay.push_clipped(play_r, clip, focus_hit);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn paint_habit_interruption_card(
    list: &mut DrawList,
    lay: &mut Layout,
    clip: Rect,
    r: Rect,
    info: &query::RoutineInterruption,
    st: &State,
    c: &Colors,
    p: &Palette,
) {
    let selected = st.selected.as_deref() == Some(info.representative_task_id.as_str());
    list.rounded_rect(r, 8.0, p.background);
    list.rounded_border(r, 8.0, if selected { p.accent } else { p.border });
    list.rounded_rect(
        Rect::new(r.left, r.top + 8.0, r.left + 3.0, r.bottom - 8.0),
        1.5,
        c.routine,
    );
    let icon_r = Rect::new(r.left + 8.0, r.top + 5.0, r.left + 28.0, r.top + 25.0);
    list.icon_centered(icon_r, Icon::REPEAT, 13.0, c.routine);

    let resume_label = tr("ui.agenda.experience.todo.resume_today_btn");
    let show_btn = !lay.read_only && r.width() >= 156.0;
    let btn_w = if show_btn {
        (text::measure(resume_label, TextStyle::Tiny) + 16.0).min(84.0)
    } else {
        0.0
    };
    let title_right = if show_btn {
        r.right - btn_w - 12.0
    } else {
        r.right - 8.0
    };
    let title_r = Rect::new(r.left + 32.0, r.top + 4.0, title_right, r.top + 26.0);
    list.text_aligned(
        title_r,
        text::ellipsize(&info.title, TextStyle::Small, title_r.width().max(0.0)),
        TextStyle::Small,
        p.foreground,
        Align::Leading,
    );
    let summary = msg(
        "ui.agenda.experience.todo.habit_interrupted_resume",
        &[("days", info.missed_days.to_string())],
    );
    list.text_aligned(
        Rect::new(r.left + 32.0, r.top + 25.0, title_right, r.bottom - 3.0),
        text::ellipsize(
            &summary,
            TextStyle::Tiny,
            (title_right - r.left - 32.0).max(0.0),
        ),
        TextStyle::Tiny,
        c.routine,
        Align::Leading,
    );
    lay.push_clipped(r, clip, Hit::Todo(info.representative_task_id.clone()));
    if show_btn {
        let resume_hit = Hit::ResumeRoutine(info.routine_id.clone());
        let cy = (r.top + r.bottom) * 0.5;
        let btn_r = Rect::new(r.right - btn_w - 8.0, cy - 12.0, r.right - 8.0, cy + 12.0);
        let hovered = lay.hovered.as_ref() == Some(&resume_hit);
        list.rounded_rect(
            btn_r,
            6.0,
            if hovered {
                theme::mix(c.routine, p.surface_muted, 0.24)
            } else {
                theme::mix(c.routine, p.surface, 0.14)
            },
        );
        list.text_aligned(
            btn_r,
            resume_label,
            TextStyle::Tiny,
            c.routine,
            Align::Center,
        );
        lay.push_clipped(btn_r, clip, resume_hit);
    }
}

#[cfg(test)]
#[path = "lifecycle_tests.rs"]
mod lifecycle_tests;
#[cfg(test)]
#[path = "day_tests.rs"]
mod tests;
