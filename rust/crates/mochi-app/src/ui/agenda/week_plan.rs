//! 周计划概览。宽屏按周一至周日分栏，较窄的主区聚焦所选日期。

use super::visual;
use super::*;
use mochi_core::agenda::weekly::{self, PlanDay, PlanItem, PlanItemKind, PlanStatus};

const WIDE_MIN_WIDTH: f32 = 1_080.0;

fn duration(minutes: i64) -> String {
    let minutes = minutes.max(0);
    match (minutes / 60, minutes % 60) {
        (0, mins) => format!("{mins}m"),
        (hours, 0) => format!("{hours}h"),
        (hours, mins) => format!("{hours}h {mins}m"),
    }
}

pub fn paint(
    list: &mut DrawList,
    area: Rect,
    st: &State,
    data: &AgendaData,
    lay: &mut Layout,
    p: &Palette,
) {
    let colors = visual::colors(p);
    let plan = weekly::plan(data, st.date, st.now);
    let selected = plan
        .days
        .iter()
        .find(|day| day.date == st.date)
        .or_else(|| plan.days.first());
    // The caller has already narrowed `area` when a docked inspector is open.
    // `State::panel` is temporarily taken while the main view is painted.
    let compact = area.width() < WIDE_MIN_WIDTH;
    let inner = Rect::new(
        area.left + 14.0,
        area.top + 10.0,
        area.right - 14.0,
        area.bottom - 10.0,
    );

    lay.viewport = inner;
    let content_top = inner.top - st.scroll.max(0.0);
    let mut y = content_top;
    list.push_clip(inner);

    y = draw_metrics(list, inner, y, &plan, &colors, p);
    y += 10.0;
    y = draw_progress(list, inner, y, &plan, selected, &colors, p);
    y += 10.0;

    if compact {
        y = draw_day_picker(list, lay, inner, y, &plan, st, p);
        y += 9.0;
    }

    if let Some(day) = selected {
        y = draw_selected_summary(list, lay, inner, y, day, st, &colors, p);
    }
    y += 10.0;

    if compact {
        if let Some(day) = selected {
            y = draw_selected_items(list, lay, inner, y, day, st, &colors, p);
        }
    } else {
        y = draw_week_columns(list, lay, inner, y, &plan.days, st, &colors, p);
    }

    lay.content_height = (y + 12.0 - content_top).max(inner.height());
    list.pop_clip();
}

fn draw_metrics(
    list: &mut DrawList,
    area: Rect,
    y: f32,
    plan: &weekly::WeekPlan,
    colors: &visual::Colors,
    p: &Palette,
) -> f32 {
    let columns = if area.width() < 620.0 { 2 } else { 4 };
    let gap = 8.0;
    let cell_w = ((area.width() - gap * (columns as f32 - 1.0)) / columns as f32).max(0.0);
    let rows = 4_usize.div_ceil(columns);
    let cell_h = 67.0;
    let metrics = [
        (
            tr("ui.agenda.week_plan.metric.planned_items"),
            msg(
                "ui.agenda.count.items",
                &[("count", plan.summary.item_count.to_string())],
            ),
            colors.entry,
        ),
        (
            tr("ui.agenda.week_plan.metric.planned_duration"),
            duration(plan.summary.planned_minutes),
            colors.task,
        ),
        (
            tr("ui.agenda.week_plan.metric.actual_time"),
            if plan.summary.logged_count == 0 {
                tr("ui.agenda.week_plan.not_recorded").to_owned()
            } else {
                duration(plan.summary.actual_minutes)
            },
            colors.success,
        ),
        (
            tr("ui.agenda.week_plan.metric.completion"),
            format!("{}%", plan.summary.progress_percent),
            colors.goal,
        ),
    ];

    for (index, (label, value, color)) in metrics.iter().enumerate() {
        let row = index / columns;
        let col = index % columns;
        let rect = Rect::new(
            area.left + col as f32 * (cell_w + gap),
            y + row as f32 * (cell_h + gap),
            area.left + col as f32 * (cell_w + gap) + cell_w,
            y + row as f32 * (cell_h + gap) + cell_h,
        );
        list.rounded_rect(rect, 9.0, p.surface_muted);
        list.rounded_rect(
            Rect::new(
                rect.left + 10.0,
                rect.top + 11.0,
                rect.left + 13.0,
                rect.bottom - 11.0,
            ),
            1.5,
            *color,
        );
        list.text_aligned(
            Rect::new(
                rect.left + 21.0,
                rect.top + 8.0,
                rect.right - 8.0,
                rect.top + 28.0,
            ),
            *label,
            TextStyle::Tiny,
            p.muted,
            Align::Leading,
        );
        list.text_aligned(
            Rect::new(
                rect.left + 21.0,
                rect.top + 29.0,
                rect.right - 8.0,
                rect.bottom - 7.0,
            ),
            value,
            TextStyle::Body16,
            p.foreground,
            Align::Leading,
        );
    }
    y + rows as f32 * cell_h + rows.saturating_sub(1) as f32 * gap
}

fn draw_progress(
    list: &mut DrawList,
    area: Rect,
    y: f32,
    plan: &weekly::WeekPlan,
    selected: Option<&PlanDay>,
    colors: &visual::Colors,
    p: &Palette,
) -> f32 {
    let gap = 8.0;
    let width = ((area.width() - gap) / 2.0).max(0.0);
    let h = 77.0;
    let selected_summary = selected.map(|day| &day.summary);
    let cards = [
        (
            tr("ui.agenda.week_plan.progress.week"),
            plan.summary.completed_count,
            plan.summary.tracked_count,
            plan.summary.item_count,
            colors.entry,
        ),
        (
            tr("ui.agenda.week_plan.progress.selected_day"),
            selected_summary.map_or(0, |summary| summary.completed_count),
            selected_summary.map_or(0, |summary| summary.tracked_count),
            selected_summary.map_or(0, |summary| summary.item_count),
            colors.task,
        ),
    ];
    for (index, (label, completed, tracked, items, color)) in cards.iter().enumerate() {
        let x = area.left + index as f32 * (width + gap);
        let rect = Rect::new(x, y, x + width, y + h);
        list.rounded_rect(rect, 9.0, p.surface_muted);
        list.text_aligned(
            Rect::new(
                rect.left + 11.0,
                rect.top + 7.0,
                rect.right - 10.0,
                rect.top + 24.0,
            ),
            *label,
            TextStyle::Caption,
            p.muted,
            Align::Leading,
        );
        list.text_aligned(
            Rect::new(
                rect.left + 11.0,
                rect.top + 26.0,
                rect.right - 10.0,
                rect.top + 45.0,
            ),
            if tracked == items {
                msg(
                    "ui.agenda.week_plan.progress.complete",
                    &[
                        ("completed", completed.to_string()),
                        ("tracked", tracked.to_string()),
                    ],
                )
            } else if *tracked == 0 {
                msg(
                    "ui.agenda.week_plan.progress.untracked",
                    &[("items", items.to_string())],
                )
            } else {
                msg(
                    "ui.agenda.week_plan.progress.complete_with_total",
                    &[
                        ("completed", completed.to_string()),
                        ("tracked", tracked.to_string()),
                        ("items", items.to_string()),
                    ],
                )
            },
            TextStyle::Small,
            p.foreground,
            Align::Leading,
        );
        visual::progress_bar(
            list,
            Rect::new(
                rect.left + 11.0,
                rect.bottom - 16.0,
                rect.right - 11.0,
                rect.bottom - 10.0,
            ),
            if *tracked == 0 {
                0.0
            } else {
                *completed as f32 / *tracked as f32
            },
            *color,
            p,
        );
    }
    y + h
}

fn draw_day_picker(
    list: &mut DrawList,
    lay: &mut Layout,
    area: Rect,
    y: f32,
    plan: &weekly::WeekPlan,
    st: &State,
    p: &Palette,
) -> f32 {
    let gap = 4.0;
    let cell_w = ((area.width() - gap * 6.0) / 7.0).max(0.0);
    let h = 45.0;
    for (index, day) in plan.days.iter().enumerate() {
        let left = area.left + index as f32 * (cell_w + gap);
        let target = Rect::new(left, y, left + cell_w, y + h);
        let hit = Hit::WeekSelectDay(day.date);
        let rect = control_rect(lay, target, &hit);
        let selected = st.date == day.date;
        let hovered = lay.hovered.as_ref() == Some(&hit);
        let base = if selected {
            p.selection_background_on(p.background)
        } else if hovered {
            p.surface_muted
        } else {
            p.background
        };
        list.rounded_rect(rect, 8.0, base);
        list.rounded_border(
            rect,
            8.0,
            if selected {
                p.selection_border()
            } else {
                p.border
            },
        );
        list.text_aligned(
            Rect::new(
                rect.left + 2.0,
                rect.top + 5.0,
                rect.right - 2.0,
                rect.top + 21.0,
            ),
            at::weekday_label(day.date),
            TextStyle::Tiny,
            if selected { p.foreground } else { p.muted },
            Align::Center,
        );
        list.text_aligned(
            Rect::new(
                rect.left + 2.0,
                rect.top + 21.0,
                rect.right - 2.0,
                rect.bottom - 4.0,
            ),
            msg(
                "ui.agenda.week_plan.day_number",
                &[("day", day.date.day().to_string())],
            ),
            TextStyle::Small,
            if day.date == st.today() {
                visual::colors(p).entry
            } else {
                p.foreground
            },
            Align::Center,
        );
        lay.push_clipped(target, lay.viewport, hit);
        if cell_w >= 68.0 {
            let diary_r = Rect::new(
                rect.right - 20.0,
                rect.top + 4.0,
                rect.right - 2.0,
                rect.top + 22.0,
            );
            let diary_hovered = lay.hovered == Some(Hit::OpenDailyNote(day.date));
            if diary_hovered {
                list.rounded_rect(diary_r, 4.0, p.selection_background_on(p.surface_muted));
            }
            list.icon_centered(
                diary_r,
                Icon::BOOK_OPEN,
                11.0,
                if diary_hovered { p.accent } else { p.muted },
            );
            lay.push_clipped(diary_r, lay.viewport, Hit::OpenDailyNote(day.date));
        }
    }
    y + h
}

fn draw_selected_summary(
    list: &mut DrawList,
    lay: &mut Layout,
    area: Rect,
    y: f32,
    day: &PlanDay,
    st: &State,
    colors: &visual::Colors,
    p: &Palette,
) -> f32 {
    let h = 75.0;
    let rect = Rect::new(area.left, y, area.right, y + h);
    list.rounded_rect(rect, 9.0, p.surface_muted);
    let title = format!(
        "{} · {}",
        at::relative_date_label(day.date, st.today()),
        at::date_label(day.date)
    );
    list.text_aligned(
        Rect::new(
            rect.left + 12.0,
            rect.top + 8.0,
            rect.right - 128.0,
            rect.top + 28.0,
        ),
        text::ellipsize(&title, TextStyle::Small, rect.width() - 154.0),
        TextStyle::Small,
        p.foreground,
        Align::Leading,
    );
    let actual = if day.summary.logged_count == 0 {
        tr("ui.agenda.week_plan.not_recorded").to_owned()
    } else {
        duration(day.summary.actual_minutes)
    };
    let line = if day.summary.tracked_count == day.summary.item_count {
        msg(
            "ui.agenda.week_plan.summary.tracked",
            &[
                ("items", day.summary.item_count.to_string()),
                ("completed", day.summary.completed_count.to_string()),
                ("planned", duration(day.summary.planned_minutes)),
                ("actual", actual),
            ],
        )
    } else if day.summary.tracked_count == 0 {
        msg(
            "ui.agenda.week_plan.summary.untracked",
            &[
                ("items", day.summary.item_count.to_string()),
                ("planned", duration(day.summary.planned_minutes)),
                ("actual", actual),
            ],
        )
    } else {
        msg(
            "ui.agenda.week_plan.summary.mixed",
            &[
                ("items", day.summary.item_count.to_string()),
                ("completed", day.summary.completed_count.to_string()),
                ("tracked", day.summary.tracked_count.to_string()),
                ("planned", duration(day.summary.planned_minutes)),
                ("actual", actual),
            ],
        )
    };
    list.text_aligned(
        Rect::new(
            rect.left + 12.0,
            rect.top + 31.0,
            rect.right - 126.0,
            rect.top + 49.0,
        ),
        text::ellipsize(&line, TextStyle::Caption, rect.width() - 150.0),
        TextStyle::Caption,
        p.muted,
        Align::Leading,
    );
    visual::progress_bar(
        list,
        Rect::new(
            rect.left + 12.0,
            rect.bottom - 13.0,
            rect.right - 126.0,
            rect.bottom - 7.0,
        ),
        if day.summary.tracked_count == 0 {
            0.0
        } else {
            day.summary.completed_count as f32 / day.summary.tracked_count as f32
        },
        colors.task,
        p,
    );
    clipped_button(
        list,
        lay,
        Rect::new(
            rect.right - 112.0,
            rect.top + 21.0,
            rect.right - 10.0,
            rect.top + 49.0,
        ),
        lay.viewport,
        tr("ui.agenda.week_plan.new_plan"),
        Btn::Ghost,
        Hit::WeekNew(day.date),
        p,
    );
    y + h
}

fn draw_selected_items(
    list: &mut DrawList,
    lay: &mut Layout,
    area: Rect,
    y: f32,
    day: &PlanDay,
    st: &State,
    colors: &visual::Colors,
    p: &Palette,
) -> f32 {
    list.text_aligned(
        Rect::new(area.left, y, area.right, y + 23.0),
        tr("ui.agenda.week_plan.day_plan"),
        TextStyle::Label,
        p.foreground,
        Align::Leading,
    );
    let mut cursor = y + 28.0;
    if day.items.is_empty() {
        let rect = Rect::new(area.left, cursor, area.right, cursor + 64.0);
        list.rounded_rect(rect, 8.0, p.surface_muted);
        list.text_aligned(
            rect,
            tr("ui.agenda.week_plan.day_empty"),
            TextStyle::Caption,
            p.muted,
            Align::Center,
        );
        cursor += 64.0;
    } else {
        for item in &day.items {
            let h = item_card_height(item, true);
            let rect = Rect::new(area.left, cursor, area.right, cursor + h);
            draw_item_card(list, lay, rect, lay.viewport, item, st, colors, p, true);
            cursor += h + 7.0;
        }
    }
    cursor
}

fn draw_week_columns(
    list: &mut DrawList,
    lay: &mut Layout,
    area: Rect,
    y: f32,
    days: &[PlanDay],
    st: &State,
    colors: &visual::Colors,
    p: &Palette,
) -> f32 {
    let gap = 8.0;
    let width = ((area.width() - gap * 6.0) / 7.0).max(0.0);
    let header_h = 62.0;
    let card_gap = 6.0;
    let lane_heights = days
        .iter()
        .map(|day| {
            if day.items.is_empty() {
                header_h + 48.0
            } else {
                header_h
                    + day
                        .items
                        .iter()
                        .map(|item| item_card_height(item, false) + card_gap)
                        .sum::<f32>()
            }
        })
        .collect::<Vec<_>>();
    let lane_h = lane_heights.iter().copied().fold(header_h, f32::max);

    list.text_aligned(
        Rect::new(area.left, y, area.right, y + 23.0),
        tr("ui.agenda.week_plan.week_schedule"),
        TextStyle::Label,
        p.foreground,
        Align::Leading,
    );
    let top = y + 28.0;
    for (index, day) in days.iter().enumerate() {
        let left = area.left + index as f32 * (width + gap);
        let lane = Rect::new(left, top, left + width, top + lane_h);
        let selected = day.date == st.date;
        let hovered = lay.hovered == Some(Hit::WeekSelectDay(day.date));
        list.rounded_rect(
            lane,
            8.0,
            if selected || hovered {
                theme::mix(p.surface_muted, p.surface_elevated, 0.45)
            } else {
                p.surface_muted
            },
        );
        list.rounded_border(
            lane,
            8.0,
            if selected {
                p.selection_border()
            } else {
                p.border
            },
        );
        lay.push_clipped(lane, lay.viewport, Hit::WeekSelectDay(day.date));

        let show_diary = width >= 136.0;
        let heading_right = if show_diary {
            lane.right - 76.0
        } else {
            lane.right - 60.0
        };
        list.text_aligned(
            Rect::new(
                lane.left + 7.0,
                lane.top + 6.0,
                heading_right,
                lane.top + 23.0,
            ),
            msg(
                "ui.agenda.week_plan.date_heading",
                &[
                    ("weekday", at::weekday_label(day.date).to_owned()),
                    ("day", day.date.day().to_string()),
                ],
            ),
            TextStyle::Tiny,
            if day.date == st.today() {
                colors.entry
            } else {
                p.foreground
            },
            Align::Leading,
        );
        if show_diary {
            let diary_r = Rect::new(
                lane.right - 74.0,
                lane.top + 5.0,
                lane.right - 56.0,
                lane.top + 25.0,
            );
            let diary_hovered = lay.hovered == Some(Hit::OpenDailyNote(day.date));
            if diary_hovered {
                list.rounded_rect(diary_r, 4.0, p.selection_background_on(p.surface_muted));
            }
            list.icon_centered(
                diary_r,
                Icon::BOOK_OPEN,
                12.0,
                if diary_hovered { p.accent } else { p.muted },
            );
            lay.push_clipped(diary_r, lay.viewport, Hit::OpenDailyNote(day.date));
        }
        clipped_button(
            list,
            lay,
            Rect::new(
                lane.right - 54.0,
                lane.top + 5.0,
                lane.right - 6.0,
                lane.top + 25.0,
            ),
            lay.viewport,
            tr("ui.agenda.week_plan.add"),
            Btn::Ghost,
            Hit::WeekNew(day.date),
            p,
        );
        let completion_line = if day.summary.tracked_count == day.summary.item_count {
            msg(
                "ui.agenda.week_plan.completion_short",
                &[
                    ("completed", day.summary.completed_count.to_string()),
                    ("tracked", day.summary.tracked_count.to_string()),
                ],
            )
        } else if day.summary.tracked_count == 0 {
            msg(
                "ui.agenda.week_plan.progress.untracked",
                &[("items", day.summary.item_count.to_string())],
            )
        } else {
            msg(
                "ui.agenda.week_plan.completion_with_total",
                &[
                    ("completed", day.summary.completed_count.to_string()),
                    ("tracked", day.summary.tracked_count.to_string()),
                    ("items", day.summary.item_count.to_string()),
                ],
            )
        };
        list.text_aligned(
            Rect::new(
                lane.left + 7.0,
                lane.top + 26.0,
                lane.right - 7.0,
                lane.top + 42.0,
            ),
            completion_line,
            TextStyle::Tiny,
            p.muted,
            Align::Leading,
        );
        visual::progress_bar(
            list,
            Rect::new(
                lane.left + 7.0,
                lane.top + 48.0,
                lane.right - 7.0,
                lane.top + 53.0,
            ),
            if day.summary.tracked_count == 0 {
                0.0
            } else {
                day.summary.completed_count as f32 / day.summary.tracked_count as f32
            },
            if selected { colors.entry } else { colors.task },
            p,
        );

        if day.items.is_empty() {
            list.text_aligned(
                Rect::new(
                    lane.left + 7.0,
                    lane.top + header_h + 12.0,
                    lane.right - 7.0,
                    lane.top + header_h + 34.0,
                ),
                tr("ui.agenda.week_plan.no_plan"),
                TextStyle::Tiny,
                p.muted,
                Align::Center,
            );
        } else {
            let mut item_y = lane.top + header_h;
            for item in &day.items {
                let h = item_card_height(item, false);
                let rect = Rect::new(lane.left + 5.0, item_y, lane.right - 5.0, item_y + h);
                draw_item_card(list, lay, rect, lay.viewport, item, st, colors, p, false);
                item_y += h + card_gap;
            }
        }
    }
    top + lane_h
}

fn item_card_height(item: &PlanItem, compact: bool) -> f32 {
    let base = if compact { 92.0 } else { 84.0 };
    base + if item.note.trim().is_empty() {
        0.0
    } else {
        16.0
    }
}

fn draw_item_card(
    list: &mut DrawList,
    lay: &mut Layout,
    rect: Rect,
    clip: Rect,
    item: &PlanItem,
    st: &State,
    colors: &visual::Colors,
    p: &Palette,
    compact: bool,
) {
    let key = Hit::Open(item.key.clone());
    let hovered = lay.hovered.as_ref() == Some(&key);
    let target = rect;
    let rect = control_rect(lay, target, &key);
    let background = if hovered {
        theme::mix(p.background, p.surface_muted, 0.7)
    } else {
        p.background
    };
    list.rounded_rect(rect, 7.0, background);
    list.rounded_border(
        rect,
        7.0,
        if st.selected.as_deref() == Some(item.key.as_str()) {
            p.selection_border()
        } else {
            p.border
        },
    );
    list.rounded_rect(
        Rect::new(
            rect.left + 1.0,
            rect.top + 8.0,
            rect.left + 3.5,
            rect.bottom - 8.0,
        ),
        1.2,
        item_color(item, colors),
    );
    lay.push_clipped(target, clip, key);

    let tracks_completion =
        item.kind == PlanItemKind::Task || item.schedule_type.tracks_completion();
    let title_left = if tracks_completion {
        visual::check_circle(
            list,
            Rect::new(
                rect.left + 7.0,
                rect.top + 5.0,
                rect.left + 23.0,
                rect.top + 23.0,
            ),
            item.completed,
            if item.completed {
                colors.success
            } else {
                item_color(item, colors)
            },
            p,
        );
        rect.left + 26.0
    } else {
        visual::daily_life_marker(
            list,
            Rect::new(
                rect.left + 7.0,
                rect.top + 5.0,
                rect.right - 7.0,
                rect.top + 23.0,
            ),
            p,
        )
    };
    let title_color = if tracks_completion && item.completed {
        p.muted
    } else {
        p.foreground
    };
    let title_rect = Rect::new(
        title_left,
        rect.top + 5.0,
        rect.right - 7.0,
        rect.top + 23.0,
    );
    list.text_aligned(
        title_rect,
        text::ellipsize(&item.title, TextStyle::Tiny, title_rect.width()),
        TextStyle::Tiny,
        title_color,
        Align::Leading,
    );

    let mut text_y = rect.top + 25.0;
    if !item.note.trim().is_empty() {
        let note_rect = Rect::new(rect.left + 8.0, text_y, rect.right - 7.0, text_y + 15.0);
        list.text_aligned(
            note_rect,
            text::ellipsize(item.note.trim(), TextStyle::Tiny, note_rect.width()),
            TextStyle::Tiny,
            p.muted,
            Align::Leading,
        );
        text_y += 15.0;
    }
    let time = if !tracks_completion {
        item_time_label(item)
    } else {
        let state = match (&item.status, &item.kind) {
            (PlanStatus::Planned, PlanItemKind::Task) => tr("ui.agenda.task_status.todo"),
            (PlanStatus::Planned, _) => tr("ui.agenda.week_plan.status.planned"),
            (PlanStatus::Doing, _) => tr("ui.agenda.task_status.doing"),
            (PlanStatus::Done, _) => tr("ui.agenda.task_status.done"),
            (PlanStatus::Skipped, _) => tr("ui.agenda.entry_status.skipped"),
        };
        msg(
            "ui.agenda.week_plan.status_time",
            &[
                ("status", state.to_owned()),
                ("time", item_time_label(item)),
            ],
        )
    };
    let time_rect = Rect::new(rect.left + 8.0, text_y, rect.right - 7.0, text_y + 15.0);
    list.text_aligned(
        time_rect,
        text::ellipsize(&time, TextStyle::Tiny, time_rect.width()),
        TextStyle::Tiny,
        p.muted,
        Align::Leading,
    );
    text_y += 15.0;
    let duration = if tracks_completion && item.actual_logged {
        msg(
            "ui.agenda.week_plan.duration.actual",
            &[
                ("planned", duration(item.planned_minutes)),
                ("actual", duration(item.actual_minutes)),
            ],
        )
    } else {
        msg(
            "ui.agenda.week_plan.duration.planned",
            &[("duration", duration(item.planned_minutes))],
        )
    };
    let duration_rect = Rect::new(rect.left + 8.0, text_y, rect.right - 7.0, text_y + 15.0);
    list.text_aligned(
        duration_rect,
        text::ellipsize(&duration, TextStyle::Tiny, duration_rect.width()),
        TextStyle::Tiny,
        p.muted,
        Align::Leading,
    );

    let button_h = if compact { 23.0 } else { 21.0 };
    let button_y = rect.bottom - button_h - 5.0;
    let button_gap = 4.0;
    let edit_w = if compact { 54.0 } else { 48.0 };
    let done_w = if compact { 58.0 } else { 50.0 };
    let right = rect.right - 6.0;
    let edit_right = if tracks_completion {
        let status = if item.completed {
            tr("ui.agenda.week_plan.reopen")
        } else if matches!(&item.status, PlanStatus::Skipped) {
            tr("ui.agenda.week_plan.mark_complete")
        } else {
            tr("ui.agenda.task_status.done")
        };
        let done_hit = match &item.kind {
            PlanItemKind::Task => item
                .task_id
                .as_ref()
                .map(|id| Hit::Check(id.clone()))
                .unwrap_or_else(|| Hit::Open(item.key.clone())),
            PlanItemKind::Slot if item.completed => {
                Hit::Confirm(item.key.clone(), EntryStatus::Planned)
            }
            PlanItemKind::Slot => Hit::Confirm(item.key.clone(), EntryStatus::Done),
        };
        clipped_button(
            list,
            lay,
            Rect::new(right - done_w, button_y, right, button_y + button_h),
            clip,
            status,
            Btn::Ghost,
            done_hit,
            p,
        );
        right - done_w - button_gap
    } else {
        right
    };
    clipped_button(
        list,
        lay,
        Rect::new(
            edit_right - edit_w,
            button_y,
            edit_right,
            button_y + button_h,
        ),
        clip,
        tr("ui.agenda.week_plan.edit"),
        Btn::Ghost,
        Hit::Open(item.key.clone()),
        p,
    );
}

fn item_time_label(item: &PlanItem) -> String {
    if item.all_day {
        return tr("ui.agenda.day.all_day").to_owned();
    }
    match (item.start, item.end) {
        (Some(start), Some(end)) if start.date() != end.date() => msg(
            "ui.agenda.week_plan.time_range_days",
            &[
                ("start", at::hm(start.time())),
                ("end", at::hm(end.time())),
                ("days", (end.date() - start.date()).num_days().to_string()),
            ],
        ),
        (Some(start), Some(end)) => {
            format!("{}–{}", at::hm(start.time()), at::hm(end.time()))
        }
        (Some(start), None) => at::hm(start.time()),
        _ => tr("ui.agenda.week_plan.status.planned").to_owned(),
    }
}

fn item_color(item: &PlanItem, colors: &visual::Colors) -> u32 {
    match &item.kind {
        PlanItemKind::Slot => colors.entry,
        PlanItemKind::Task => colors.task,
    }
}

fn clipped_button(
    list: &mut DrawList,
    lay: &mut Layout,
    target: Rect,
    clip: Rect,
    label: &str,
    style: Btn,
    hit: Hit,
    p: &Palette,
) {
    let hovered = lay.hovered.as_ref() == Some(&hit);
    let pressed = hovered && lay.pressed.as_ref() == Some(&hit);
    let rect = control_rect(lay, target, &hit);
    let (background, foreground) = match style {
        Btn::Primary => (
            Some(theme::mix(p.foreground, p.surface, 0.88)),
            p.background,
        ),
        Btn::Toggle(true) => (Some(p.surface_elevated), p.foreground),
        Btn::Toggle(false) | Btn::Ghost => (None, p.foreground),
        Btn::Danger => (Some(theme::mix(p.danger, p.surface, 0.14)), p.danger),
    };
    if let Some(background) = background {
        list.rounded_rect(rect, 6.0, background);
    } else if hovered {
        list.rounded_rect(
            rect,
            6.0,
            theme::mix(p.foreground, p.surface, if pressed { 0.09 } else { 0.04 }),
        );
    }
    if hovered || matches!(style, Btn::Toggle(true) | Btn::Ghost) {
        list.rounded_border(
            rect,
            6.0,
            if hovered {
                theme::mix(p.foreground, p.border, 0.18)
            } else {
                p.border
            },
        );
    }
    list.text_aligned(
        Rect::new(
            rect.left + 3.0,
            rect.top + 1.0,
            rect.right - 3.0,
            rect.bottom - 1.0,
        ),
        label,
        TextStyle::Tiny,
        foreground,
        Align::Center,
    );
    lay.push_clipped(target, clip, hit);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 10, day).expect("fixed test date")
    }

    fn state_on(day: u32) -> State {
        let date = date(day);
        let mut state = State::default();
        state.date = date;
        state.now = date.and_hms_opt(8, 0, 0).expect("fixed test time");
        state
    }

    fn one_entry(day: u32) -> AgendaData {
        let date = date(day).format("%Y-%m-%d").to_string();
        AgendaData {
            entries: vec![core::Entry {
                id: "entry-1".to_owned(),
                title: "写周报".to_owned(),
                start: format!("{date}T09:00"),
                end: format!("{date}T10:00"),
                status: EntryStatus::Planned,
                ..core::Entry::default()
            }],
            ..AgendaData::default()
        }
    }

    fn one_daily_life_entry(day: u32) -> AgendaData {
        let mut data = one_entry(day);
        data.entries[0].schedule_type = core::ScheduleType::DailyLife;
        data.entries[0].status = EntryStatus::Done;
        data
    }

    fn render_with_list(area: Rect, state: &State, data: &AgendaData) -> (Layout, DrawList) {
        let mut list = DrawList::default();
        let mut layout = Layout::default();
        paint(
            &mut list,
            area,
            state,
            data,
            &mut layout,
            &theme::configured_palette(false),
        );
        (layout, list)
    }

    fn render(area: Rect, state: &State, data: &AgendaData) -> Layout {
        render_with_list(area, state, data).0
    }

    fn center(rect: Rect) -> (f32, f32) {
        (
            (rect.left + rect.right) / 2.0,
            (rect.top + rect.bottom) / 2.0,
        )
    }

    fn hit_at(layout: &Layout, point: (f32, f32)) -> Option<Hit> {
        layout.hit(point.0, point.1)
    }

    #[test]
    fn wide_columns_select_and_add_to_their_own_dates() {
        let state = state_on(7);
        let data = AgendaData::default();
        let layout = render(Rect::new(0.0, 0.0, 1_200.0, 800.0), &state, &data);
        let plan = weekly::plan(&data, state.date, state.now);

        assert_eq!(plan.days.len(), 7);
        for day in &plan.days {
            let select = Hit::WeekSelectDay(day.date);
            let select_rect = layout.rect_of(&select).expect("day column hit");
            assert_eq!(hit_at(&layout, center(select_rect)), Some(select));

            let new = Hit::WeekNew(day.date);
            let new_rect = layout.rect_of(&new).expect("day add hit");
            assert_eq!(hit_at(&layout, center(new_rect)), Some(new));
        }
    }

    #[test]
    fn slot_completion_button_takes_priority_over_opening_its_card() {
        let state = state_on(5);
        let data = one_entry(5);
        let layout = render(Rect::new(0.0, 0.0, 1_200.0, 800.0), &state, &data);
        let open = Hit::Open("entry-1".to_owned());
        let card = layout
            .entries
            .iter()
            .filter_map(|(rect, hit)| (hit == &open).then_some(*rect))
            .max_by(|a, b| (a.width() * a.height()).total_cmp(&(b.width() * b.height())))
            .expect("entry card open hit");
        let complete = Hit::Confirm("entry-1".to_owned(), EntryStatus::Done);
        let complete_rect = layout.rect_of(&complete).expect("completion button hit");

        assert_eq!(hit_at(&layout, center(complete_rect)), Some(complete));
        let title_point = (card.left + 45.0, card.top + 12.0);
        assert_eq!(hit_at(&layout, title_point), Some(open));
    }

    #[test]
    fn daily_life_slot_keeps_time_and_opening_but_omits_completion_controls() {
        use crate::ui::draw::DrawCmd;

        let state = state_on(5);
        let data = one_daily_life_entry(5);
        let plan = weekly::plan(&data, state.date, state.now);
        assert_eq!(plan.summary.item_count, 1);
        assert_eq!(plan.summary.tracked_count, 0);
        assert_eq!(plan.summary.planned_minutes, 60);

        let (layout, list) = render_with_list(Rect::new(0.0, 0.0, 1_200.0, 800.0), &state, &data);
        assert!(layout
            .entries
            .iter()
            .any(|(_, hit)| hit == &Hit::Open("entry-1".to_owned())));
        assert!(!layout.entries.iter().any(|(_, hit)| {
            matches!(hit, Hit::Confirm(id, _) if id == "entry-1")
                || matches!(hit, Hit::Check(id) if id == "entry-1")
        }));
        let labels: Vec<&str> = list
            .cmds()
            .iter()
            .filter_map(|cmd| match cmd {
                DrawCmd::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert!(labels.iter().any(|label| label.contains("日常作息")));
        assert!(labels.iter().any(|label| label.contains("09:00–10:00")));
        assert!(!labels
            .iter()
            .any(|label| matches!(*label, "已完成" | "未执行" | "补完成" | "重开")));
    }

    #[test]
    fn compact_picker_hits_switch_to_the_requested_date() {
        let state = state_on(7);
        let data = AgendaData::default();
        let layout = render(Rect::new(0.0, 0.0, 900.0, 800.0), &state, &data);
        let plan = weekly::plan(&data, state.date, state.now);

        for day in &plan.days {
            let hit = Hit::WeekSelectDay(day.date);
            let rect = layout.rect_of(&hit).expect("compact date picker hit");
            assert_eq!(hit_at(&layout, center(rect)), Some(hit));
        }
        assert_eq!(state.date, date(7));
    }

    #[test]
    fn scrolled_content_outside_the_viewport_has_no_clickable_hits() {
        let mut state = state_on(5);
        let data = one_entry(5);
        let area = Rect::new(0.0, 0.0, 900.0, 600.0);
        let initial = render(area, &state, &data);
        assert!(initial
            .entries
            .iter()
            .any(|(_, hit)| hit == &Hit::Open("entry-1".to_owned())));

        state.scroll = initial.content_height + 20.0;
        let scrolled = render(area, &state, &data);

        assert!(scrolled.entries.is_empty());
        assert_eq!(
            hit_at(&scrolled, center(scrolled.viewport)),
            None,
            "off-viewport plan cards must not remain clickable"
        );
    }
}
