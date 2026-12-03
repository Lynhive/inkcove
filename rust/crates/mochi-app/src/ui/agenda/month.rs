//! 月历：日程月历（每格显示当天的日程）与待办月历（每格显示当天截止 / 计划的待办）。
//! 点格子进入那一天的时间轴。

use std::collections::HashMap;

use chrono::NaiveTime;

use super::visual;
use super::*;

#[derive(Clone, Copy)]
enum TaskDateSource {
    Due,
    Planned,
    Scheduled {
        start: NaiveDateTime,
        all_day: bool,
        continuation: bool,
    },
}

#[derive(Default)]
struct TaskDateSources {
    due: bool,
    planned: bool,
    scheduled: Option<(NaiveDateTime, bool, bool)>,
}

struct TodoCalendarTask<'a> {
    task: &'a core::Task,
    sources: TaskDateSources,
}

fn task_shown_in_calendar(task: &core::Task, show_done: bool, now: NaiveDateTime) -> bool {
    query::is_visible_task(task)
        && (query::is_actionable_task(task, now) || (show_done && !task.status.is_open()))
}

fn record_task_date<'a>(
    by_day: &mut HashMap<NaiveDate, HashMap<String, TodoCalendarTask<'a>>>,
    date: NaiveDate,
    task: &'a core::Task,
    source: TaskDateSource,
) {
    let item = by_day
        .entry(date)
        .or_default()
        .entry(task.id.clone())
        .or_insert_with(|| TodoCalendarTask {
            task,
            sources: TaskDateSources::default(),
        });
    match source {
        TaskDateSource::Due => item.sources.due = true,
        TaskDateSource::Planned => item.sources.planned = true,
        TaskDateSource::Scheduled {
            start,
            all_day,
            continuation,
        } => {
            if item
                .sources
                .scheduled
                .is_none_or(|(existing, _, _)| start < existing)
            {
                item.sources.scheduled = Some((start, all_day, continuation));
            }
        }
    }
}

fn last_occupied_date(end: NaiveDateTime) -> Option<NaiveDate> {
    if end.time() == NaiveTime::MIN {
        end.date().pred_opt()
    } else {
        Some(end.date())
    }
}

fn todo_calendar_tasks<'a>(
    data: &'a AgendaData,
    from: NaiveDate,
    to: NaiveDate,
    now: NaiveDateTime,
    show_done: bool,
    reveal_key: Option<&str>,
) -> HashMap<NaiveDate, Vec<TodoCalendarTask<'a>>> {
    let mut by_day: HashMap<NaiveDate, HashMap<String, TodoCalendarTask<'a>>> = HashMap::new();
    for task in data
        .tasks
        .iter()
        .filter(|task| task_shown_in_calendar(task, show_done, now))
    {
        if let Some(due) = task.due.as_deref().and_then(at::Due::parse) {
            let date = due.date();
            if (from..=to).contains(&date) {
                record_task_date(&mut by_day, date, task, TaskDateSource::Due);
            }
        }
        if let Some(date) = task.planned_for.as_deref().and_then(at::parse_date) {
            if (from..=to).contains(&date) {
                record_task_date(&mut by_day, date, task, TaskDateSource::Planned);
            }
        }
    }

    for slot in query::slots_between(data, from, to, now) {
        if slot.status == EntryStatus::Cancelled {
            continue;
        }
        let Some(task) = slot
            .task_id
            .as_deref()
            .and_then(|id| data.task(id))
            .filter(|task| task_shown_in_calendar(task, show_done, now))
        else {
            continue;
        };
        let first_date = slot.start.date().max(from);
        let Some(last_date) = last_occupied_date(slot.end).map(|date| date.min(to)) else {
            continue;
        };
        let mut date = first_date;
        while date <= last_date {
            record_task_date(
                &mut by_day,
                date,
                task,
                TaskDateSource::Scheduled {
                    start: slot.start,
                    all_day: slot.all_day,
                    continuation: date > slot.start.date(),
                },
            );
            let Some(next) = date.succ_opt() else {
                break;
            };
            date = next;
        }
    }

    by_day
        .into_iter()
        .map(|(date, tasks)| {
            let mut tasks: Vec<TodoCalendarTask<'a>> = tasks.into_values().collect();
            tasks.sort_by(|a, b| {
                (reveal_key == Some(b.task.id.as_str()))
                    .cmp(&(reveal_key == Some(a.task.id.as_str())))
                    .then_with(|| b.task.priority.rank().cmp(&a.task.priority.rank()))
                    .then_with(|| b.sources.due.cmp(&a.sources.due))
                    .then_with(|| a.sources.scheduled.cmp(&b.sources.scheduled))
                    .then_with(|| a.task.title.cmp(&b.task.title))
            });
            (date, tasks)
        })
        .collect()
}

fn todo_calendar_label(item: &TodoCalendarTask<'_>) -> String {
    let title = &item.task.title;
    if let Some((start, all_day, continuation)) = item.sources.scheduled {
        if continuation {
            return msg(
                "ui.agenda.month.task.continuation",
                &[("title", title.clone())],
            );
        }
        let time = if all_day {
            tr("ui.agenda.day.all_day").to_owned()
        } else {
            at::hm(start.time())
        };
        let scheduled = format!("{time} · {title}");
        if let Some(due) = item.task.due.as_deref() {
            let deadline = at::Due::parse(due)
                .map(|parsed| match parsed {
                    at::Due::At(at) if at.date() == start.date() => at::hm(at.time()),
                    at::Due::Date(date) if date == start.date() => {
                        tr("ui.agenda.experience.timing.end_of_day").to_owned()
                    }
                    _ => at::due_label(due, start.date()),
                })
                .unwrap_or_else(|| due.to_owned());
            format!(
                "{scheduled} · {}",
                msg("ui.agenda.experience.timing.due", &[("date", deadline)])
            )
        } else {
            scheduled
        }
    } else if item.sources.planned && !item.sources.due {
        msg("ui.agenda.month.task.planned", &[("title", title.clone())])
    } else if item.sources.due {
        let due = item
            .task
            .due
            .as_deref()
            .and_then(at::Due::parse)
            .map(|due| match due {
                at::Due::At(at) => at::hm(at.time()),
                at::Due::Date(_) => tr("ui.agenda.experience.timing.end_of_day").to_owned(),
            })
            .unwrap_or_default();
        msg(
            "ui.agenda.experience.month.due",
            &[("time", due), ("title", title.clone())],
        )
    } else {
        title.clone()
    }
}

pub fn paint(
    list: &mut DrawList,
    area: Rect,
    st: &State,
    data: &AgendaData,
    lay: &mut Layout,
    todos: bool,
    p: &Palette,
) {
    let c = visual::colors(p);
    let first = at::week_start(at::month_start(st.month));
    let last = at::add_days(first, 41);
    let inner = Rect::new(
        area.left + 16.0,
        area.top + 8.0,
        area.right - 16.0,
        area.bottom - 12.0,
    );
    let head_h = 26.0;
    let col_w = inner.width() / 7.0;
    for (i, key) in [
        "ui.agenda.weekday.mon",
        "ui.agenda.weekday.tue",
        "ui.agenda.weekday.wed",
        "ui.agenda.weekday.thu",
        "ui.agenda.weekday.fri",
        "ui.agenda.weekday.sat",
        "ui.agenda.weekday.sun",
    ]
    .iter()
    .enumerate()
    {
        let r = Rect::new(
            inner.left + i as f32 * col_w,
            inner.top,
            inner.left + (i + 1) as f32 * col_w,
            inner.top + head_h,
        );
        list.text_aligned(r, tr(key), TextStyle::Caption, p.muted, Align::Center);
    }
    let grid_top = inner.top + head_h;
    let row_h = ((inner.bottom - grid_top) / 6.0).max(64.0);
    lay.viewport = Rect::new(inner.left, grid_top, inner.right, inner.bottom);
    lay.content_height = row_h * 6.0;
    list.push_clip(lay.viewport);
    let top = grid_top - st.scroll;

    let summaries: HashMap<String, query::DaySummary> = if todos {
        HashMap::new()
    } else {
        query::range_summary(data, first, last, st.now)
            .into_iter()
            .map(|s| (s.date.clone(), s))
            .collect()
    };
    let tasks_by_day = todos.then(|| {
        todo_calendar_tasks(
            data,
            first,
            last,
            st.now,
            st.show_done,
            st.reveal_key.as_deref().or(st.selected.as_deref()),
        )
    });

    for index in 0..42 {
        let date = at::add_days(first, index);
        let row = (index / 7) as f32;
        let col = (index % 7) as f32;
        let cell = Rect::new(
            inner.left + col * col_w,
            top + row * row_h,
            inner.left + (col + 1.0) * col_w,
            top + (row + 1.0) * row_h,
        );
        let in_month = date.month() == st.month.month();
        let today = date == st.today();
        let selected = !todos && st.view == View::Month && date == st.date;
        let hovered = st.pointer.is_some_and(|(x, y)| cell.contains(x, y));
        let bg = if hovered {
            p.surface_muted
        } else if in_month {
            p.background
        } else {
            theme::mix(p.surface_muted, p.background, 0.4)
        };
        list.rect(
            Rect::new(
                cell.left + 0.5,
                cell.top + 0.5,
                cell.right - 0.5,
                cell.bottom - 0.5,
            ),
            bg,
        );
        list.hline(cell.left, cell.right, cell.top, p.border);
        list.vline(cell.left, cell.top, cell.bottom, p.border);
        lay.push_clipped(cell, lay.viewport, Hit::Day(date));

        let num = Rect::new(
            cell.left + 6.0,
            cell.top + 4.0,
            cell.left + 30.0,
            cell.top + 26.0,
        );
        if selected {
            list.rounded_rect(num, 11.0, p.selection_background_on(bg));
            list.rounded_border(num, 11.0, p.selection_border());
        }
        list.text_aligned(
            num,
            date.day().to_string(),
            TextStyle::Small,
            if today {
                p.accent_text()
            } else if in_month {
                p.foreground
            } else {
                p.muted
            },
            Align::Center,
        );
        if today {
            let center = (num.left + num.right) / 2.0;
            list.rounded_rect(
                Rect::new(center - 1.5, cell.top + 26.5, center + 1.5, cell.top + 29.5),
                1.5,
                p.accent_text(),
            );
        }
        if !todos && cell.width() >= 68.0 {
            let diary_r = Rect::new(
                cell.right - 24.0,
                cell.top + 4.0,
                cell.right - 4.0,
                cell.top + 24.0,
            );
            let diary_hovered = lay.hovered == Some(Hit::OpenDailyNote(date));
            if diary_hovered {
                list.rounded_rect(diary_r, 5.0, p.selection_background_on(bg));
            }
            list.icon_centered(
                diary_r,
                Icon::BOOK_OPEN,
                12.0,
                if diary_hovered {
                    p.accent
                } else {
                    theme::mix(p.muted, bg, 0.35)
                },
            );
            lay.push_clipped(diary_r, lay.viewport, Hit::OpenDailyNote(date));
        }
        let line_h = if todos { 21.0 } else { 19.0 };
        let mut y = cell.top + 30.0;
        let capacity = (((cell.bottom - 4.0 - y) / line_h).floor() as usize).max(1);
        if todos {
            let items = tasks_by_day
                .as_ref()
                .and_then(|days| days.get(&date))
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let overdue = items
                .iter()
                .filter(|item| {
                    item.sources.due
                        && item.task.status != TaskStatus::Done
                        && query::is_overdue(item.task, st.now)
                })
                .count();
            if overdue > 0 {
                visual::badge(
                    list,
                    cell.right - 60.0,
                    cell.top + 5.0,
                    &msg(
                        "ui.agenda.month.overdue_count",
                        &[("count", overdue.to_string())],
                    ),
                    c.danger,
                    p,
                );
            }
            let shown = if items.len() > capacity && capacity > 1 {
                capacity - 1
            } else {
                items.len().min(capacity)
            };
            for item in items.iter().take(shown) {
                let task = item.task;
                let r = Rect::new(cell.left + 4.0, y, cell.right - 4.0, y + line_h - 2.0);
                let done = task.status == TaskStatus::Done;
                let processed = !task.status.is_open();
                let overdue = item.sources.due && !done && query::is_overdue(task, st.now);
                let color = if task.status == TaskStatus::Failed || overdue {
                    c.danger
                } else if task.status == TaskStatus::Cancelled {
                    p.muted
                } else if item.sources.due {
                    c.task
                } else if item.sources.scheduled.is_some() {
                    c.entry
                } else {
                    c.task
                };
                let selected = st.selected.as_deref() == Some(task.id.as_str());
                let hovered = st.pointer.is_some_and(|(x, y)| r.contains(x, y));
                let fill = if selected {
                    theme::mix(color, p.selection_background_on(p.background), 0.18)
                } else if hovered {
                    theme::mix(color, p.surface_muted, 0.11)
                } else {
                    theme::mix(color, p.background, 0.07)
                };
                list.rounded_rect(r, 4.0, fill);
                if selected {
                    list.rounded_border(r, 4.0, theme::mix(color, p.selection_border(), 0.48));
                } else if hovered {
                    list.rounded_border(r, 4.0, theme::mix(color, p.border, 0.42));
                }
                visual::task_marker(
                    list,
                    Rect::new(r.left, r.top + 1.0, r.left + 15.0, r.bottom - 1.0),
                    task.status,
                    &c,
                    p,
                );
                let label = if processed {
                    format!("{} · {}", todo_calendar_label(item), task.status.label())
                } else {
                    todo_calendar_label(item)
                };
                let title_rect = Rect::new(r.left + 19.0, r.top, r.right - 2.0, r.bottom);
                list.text_aligned(
                    title_rect,
                    text::ellipsize(&label, TextStyle::Small, title_rect.width()),
                    TextStyle::Small,
                    if processed {
                        p.muted
                    } else if overdue {
                        c.danger
                    } else {
                        p.foreground
                    },
                    Align::Leading,
                );
                lay.record_bounds.push((task.id.clone(), r));
                lay.push_clipped(r, lay.viewport, Hit::Todo(task.id.clone()));
                y += line_h;
            }
            if items.len() > shown && capacity > 1 {
                list.text(
                    Rect::new(cell.left + 8.0, y, cell.right - 4.0, y + line_h),
                    msg(
                        "ui.agenda.month.more_items",
                        &[("count", (items.len() - shown).to_string())],
                    ),
                    TextStyle::Tiny,
                    p.muted,
                );
            }
        } else {
            let day_countdowns = core::countdown::on_date(data, date, st.today());
            if let Some(sum) = summaries.get(&at::date_key(date)) {
                if sum.needs_confirm > 0 {
                    visual::badge(
                        list,
                        cell.right - 58.0,
                        cell.top + 5.0,
                        &msg(
                            "ui.agenda.month.confirm_count",
                            &[("count", sum.needs_confirm.to_string())],
                        ),
                        c.warning,
                        p,
                    );
                } else if sum.busy_minutes > 0 {
                    list.text_aligned(
                        Rect::new(cell.left, cell.top + 5.0, cell.right - 8.0, cell.top + 23.0),
                        at::duration_short(sum.busy_minutes),
                        TextStyle::Tiny,
                        p.muted,
                        Align::Trailing,
                    );
                }
            }
            let mut remaining = capacity;
            for (cd, summary) in day_countdowns.iter().take(remaining) {
                let r = Rect::new(cell.left + 4.0, y, cell.right - 4.0, y + line_h - 2.0);
                let accent = countdown::accent_color(data, cd, summary, &c);
                list.rounded_rect_alpha(r, 4.0, accent, 0.16);
                list.rounded_rect(
                    Rect::new(r.left, r.top + 3.0, r.left + 2.5, r.bottom - 3.0),
                    1.0,
                    accent,
                );
                list.icon_centered(
                    Rect::new(r.left + 4.0, r.top, r.left + 16.0, r.bottom),
                    Icon::TIMER,
                    10.0,
                    accent,
                );
                let label = text::ellipsize(
                    &cd.title,
                    TextStyle::Tiny,
                    (r.right - 4.0 - (r.left + 18.0)).max(0.0),
                );
                list.text_aligned(
                    Rect::new(r.left + 18.0, r.top, r.right - 2.0, r.bottom),
                    label,
                    TextStyle::Tiny,
                    p.foreground,
                    Align::Leading,
                );
                lay.record_bounds.push((cd.id.clone(), r));
                lay.push_clipped(r, lay.viewport, Hit::Open(cd.id.clone()));
                y += line_h;
                remaining = remaining.saturating_sub(1);
            }
            if let Some(sum) = summaries.get(&at::date_key(date)) {
                let total = sum.slots;
                let shown = if remaining == 0 {
                    0
                } else if total > remaining && remaining > 1 {
                    remaining - 1
                } else {
                    total.min(remaining)
                }
                .min(sum.titles.len());
                for (title, status, color, schedule_type) in sum.titles.iter().take(shown) {
                    let r = Rect::new(cell.left + 4.0, y, cell.right - 4.0, y + line_h - 2.0);
                    let tint = color
                        .as_deref()
                        .and_then(visual::parse_color)
                        .unwrap_or(c.entry);
                    let tracks_completion = schedule_type.tracks_completion();
                    let planned = !tracks_completion || *status == EntryStatus::Planned;
                    list.rounded_rect_alpha(
                        r,
                        4.0,
                        tint,
                        if !tracks_completion {
                            0.12
                        } else if planned {
                            0.16
                        } else {
                            0.06
                        },
                    );
                    list.rounded_rect(
                        Rect::new(r.left, r.top + 3.0, r.left + 2.5, r.bottom - 3.0),
                        1.0,
                        tint,
                    );
                    let title_left = if tracks_completion {
                        r.left + 7.0
                    } else {
                        visual::daily_life_marker(
                            list,
                            Rect::new(r.left + 6.0, r.top, r.right - 2.0, r.bottom),
                            p,
                        )
                    };
                    let label = text::ellipsize(
                        title,
                        TextStyle::Tiny,
                        (r.right - 2.0 - title_left).max(0.0),
                    );
                    list.text_aligned(
                        Rect::new(title_left, r.top, r.right - 2.0, r.bottom),
                        label.clone(),
                        TextStyle::Tiny,
                        if !tracks_completion || planned {
                            p.foreground
                        } else {
                            p.muted
                        },
                        Align::Leading,
                    );
                    if tracks_completion && *status == EntryStatus::Skipped {
                        list.hline(
                            r.left + 7.0,
                            r.left + 7.0 + text::measure(&label, TextStyle::Tiny),
                            r.top + 9.0,
                            p.muted,
                        );
                    }
                    y += line_h;
                }
                if total > shown && remaining > 0 {
                    list.text(
                        Rect::new(cell.left + 8.0, y, cell.right - 4.0, y + line_h),
                        msg(
                            "ui.agenda.month.more_items",
                            &[("count", (total - shown).to_string())],
                        ),
                        TextStyle::Tiny,
                        p.muted,
                    );
                }
                if sum.due_tasks > 0 && y + line_h < cell.bottom {
                    let label = if sum.overdue_tasks > 0 {
                        msg(
                            "ui.agenda.month.due_summary_overdue",
                            &[
                                ("due", sum.due_tasks.to_string()),
                                ("overdue", sum.overdue_tasks.to_string()),
                            ],
                        )
                    } else {
                        msg(
                            "ui.agenda.month.due_summary",
                            &[("count", sum.due_tasks.to_string())],
                        )
                    };
                    list.text(
                        Rect::new(
                            cell.left + 8.0,
                            cell.bottom - 20.0,
                            cell.right - 4.0,
                            cell.bottom - 2.0,
                        ),
                        text::ellipsize(&label, TextStyle::Tiny, cell.width() - 12.0),
                        TextStyle::Tiny,
                        if sum.overdue_tasks > 0 {
                            c.danger
                        } else {
                            c.task
                        },
                    );
                }
            }
        }
    }
    list.pop_clip();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::draw::DrawCmd;

    fn render_slot(schedule_type: core::ScheduleType, status: EntryStatus) -> (DrawList, Palette) {
        let date = NaiveDate::from_ymd_opt(2026, 10, 5).expect("fixed test date");
        let mut state = State::default();
        state.view = View::Month;
        state.date = date;
        state.month = date;
        state.now = date.and_hms_opt(8, 0, 0).expect("fixed test time");
        let data = AgendaData {
            entries: vec![core::Entry {
                id: "entry-1".to_owned(),
                title: "晨间散步".to_owned(),
                start: "2026-10-05T09:00".to_owned(),
                end: "2026-10-05T10:00".to_owned(),
                schedule_type,
                status,
                ..core::Entry::default()
            }],
            ..AgendaData::default()
        };
        let palette = theme::configured_palette(false);
        let mut list = DrawList::default();
        let mut layout = Layout::default();
        paint(
            &mut list,
            Rect::new(0.0, 0.0, 1_400.0, 660.0),
            &state,
            &data,
            &mut layout,
            false,
            &palette,
        );
        (list, palette)
    }

    fn render_todos(data: &AgendaData, show_done: bool) -> (DrawList, Layout) {
        render_todos_with_reveal(data, show_done, None)
    }

    fn render_todos_with_reveal(
        data: &AgendaData,
        show_done: bool,
        reveal_key: Option<&str>,
    ) -> (DrawList, Layout) {
        render_todos_with_selection(data, show_done, reveal_key, None)
    }

    fn render_todos_with_selection(
        data: &AgendaData,
        show_done: bool,
        reveal_key: Option<&str>,
        selected: Option<&str>,
    ) -> (DrawList, Layout) {
        render_todos_with_interaction(data, show_done, reveal_key, selected, None)
    }

    fn render_todos_with_interaction(
        data: &AgendaData,
        show_done: bool,
        reveal_key: Option<&str>,
        selected: Option<&str>,
        pointer: Option<(f32, f32)>,
    ) -> (DrawList, Layout) {
        let date = NaiveDate::from_ymd_opt(2026, 10, 1).expect("fixed test date");
        let mut state = State::default();
        state.view = View::Todos;
        state.todo_month = true;
        state.month = date;
        state.date = date;
        state.now = date.and_hms_opt(8, 0, 0).expect("fixed test time");
        state.show_done = show_done;
        state.reveal_key = reveal_key.map(str::to_owned);
        state.selected = selected.map(str::to_owned);
        state.pointer = pointer;
        let mut list = DrawList::default();
        let mut layout = Layout::default();
        paint(
            &mut list,
            Rect::new(0.0, 0.0, 980.0, 660.0),
            &state,
            data,
            &mut layout,
            true,
            &theme::configured_palette(false),
        );
        (list, layout)
    }

    fn linked_entry(id: &str, task_id: &str, start: &str, end: &str) -> core::Entry {
        core::Entry {
            id: id.to_owned(),
            task_id: Some(task_id.to_owned()),
            start: start.to_owned(),
            end: end.to_owned(),
            ..core::Entry::default()
        }
    }

    #[test]
    fn daily_life_month_entry_keeps_foreground_and_shows_clock_label_when_skipped() {
        let (list, palette) = render_slot(core::ScheduleType::DailyLife, EntryStatus::Skipped);
        let title_color = list.cmds().iter().find_map(|cmd| match cmd {
            DrawCmd::Text { text, color, .. } if text == "晨间散步" => Some(*color),
            _ => None,
        });
        let labels: Vec<&str> = list
            .cmds()
            .iter()
            .filter_map(|cmd| match cmd {
                DrawCmd::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        let icons: Vec<Icon> = list
            .cmds()
            .iter()
            .filter_map(|cmd| match cmd {
                DrawCmd::Icon { icon, .. } => Some(*icon),
                _ => None,
            })
            .collect();

        assert_eq!(title_color, Some(palette.foreground));
        assert!(labels.contains(&"日常作息"));
        assert!(icons.contains(&Icon::CLOCK));
    }

    #[test]
    fn standard_skipped_month_entry_keeps_muted_title() {
        let (list, palette) = render_slot(core::ScheduleType::Standard, EntryStatus::Skipped);
        let title_color = list.cmds().iter().find_map(|cmd| match cmd {
            DrawCmd::Text { text, color, .. } if text == "晨间散步" => Some(*color),
            _ => None,
        });

        assert_eq!(title_color, Some(palette.muted));
    }

    #[test]
    fn todo_month_deduplicates_each_tasks_due_plan_and_scheduled_dates() {
        let data = AgendaData {
            tasks: vec![core::Task {
                id: "task-1".to_owned(),
                title: "准备演示".to_owned(),
                due: Some("2026-10-05".to_owned()),
                planned_for: Some("2026-10-09".to_owned()),
                ..core::Task::default()
            }],
            entries: vec![
                linked_entry("slot-1", "task-1", "2026-10-05T09:00", "2026-10-05T10:00"),
                linked_entry("slot-2", "task-1", "2026-10-05T11:00", "2026-10-05T12:00"),
                linked_entry("slot-3", "task-1", "2026-10-07T15:00", "2026-10-07T16:00"),
            ],
            ..AgendaData::default()
        };
        let (list, layout) = render_todos(&data, false);
        let task_hits = layout
            .entries
            .iter()
            .filter(|(_, hit)| hit == &Hit::Todo("task-1".to_owned()))
            .count();
        let labels: Vec<&str> = list
            .cmds()
            .iter()
            .filter_map(|cmd| match cmd {
                DrawCmd::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();

        assert_eq!(task_hits, 3, "one clickable item per unique task/date");
        assert!(labels
            .iter()
            .any(|label| label.starts_with("09:00") && label.contains("准备")));
        assert!(labels
            .iter()
            .any(|label| label.starts_with("15:00") && label.contains("准备")));
        assert!(labels
            .iter()
            .any(|label| label.starts_with("计划 ·") && label.contains("准备")));
    }

    #[test]
    fn todo_month_honors_done_filter_and_never_places_undated_or_cancelled_tasks() {
        let data = AgendaData {
            tasks: vec![
                core::Task {
                    id: "done-task".to_owned(),
                    title: "已完成事项".to_owned(),
                    due: Some("2026-10-05".to_owned()),
                    status: TaskStatus::Done,
                    ..core::Task::default()
                },
                core::Task {
                    id: "undated-task".to_owned(),
                    title: "没有日期的事项".to_owned(),
                    ..core::Task::default()
                },
                core::Task {
                    id: "cancelled-task".to_owned(),
                    title: "取消的事项".to_owned(),
                    ..core::Task::default()
                },
            ],
            entries: vec![core::Entry {
                id: "cancelled-slot".to_owned(),
                task_id: Some("cancelled-task".to_owned()),
                start: "2026-10-05T09:00".to_owned(),
                end: "2026-10-05T10:00".to_owned(),
                status: EntryStatus::Cancelled,
                ..core::Entry::default()
            }],
            ..AgendaData::default()
        };

        let (_, hidden) = render_todos(&data, false);
        assert!(!hidden.entries.iter().any(|(_, hit)| {
            matches!(hit, Hit::Todo(id) if id == "done-task" || id == "undated-task" || id == "cancelled-task")
        }));

        let (_, shown) = render_todos(&data, true);
        assert!(shown
            .entries
            .iter()
            .any(|(_, hit)| hit == &Hit::Todo("done-task".to_owned())));
        assert!(!shown.entries.iter().any(|(_, hit)| {
            matches!(hit, Hit::Todo(id) if id == "undated-task" || id == "cancelled-task")
        }));
    }

    #[test]
    fn todo_month_keeps_a_revealed_overflow_task_visible_and_records_its_bounds() {
        let tasks = (1..=5)
            .map(|index| core::Task {
                id: format!("task-{index}"),
                title: format!("事项 {index}"),
                due: Some("2026-10-05".to_owned()),
                ..core::Task::default()
            })
            .collect();
        let data = AgendaData {
            tasks,
            ..AgendaData::default()
        };
        let (_, layout) = render_todos_with_reveal(&data, false, Some("task-5"));

        assert!(layout
            .entries
            .iter()
            .any(|(_, hit)| hit == &Hit::Todo("task-5".to_owned())));
        assert!(layout.record_bounds.iter().any(|(id, _)| id == "task-5"));
    }

    #[test]
    fn todo_month_keeps_a_selected_overflow_task_visible_after_reveal_expires() {
        let tasks = (1..=5)
            .map(|index| core::Task {
                id: format!("task-{index}"),
                title: format!("事项 {index}"),
                due: Some("2026-10-05".to_owned()),
                ..core::Task::default()
            })
            .collect();
        let data = AgendaData {
            tasks,
            ..AgendaData::default()
        };
        let (list, layout) = render_todos_with_selection(&data, false, None, Some("task-5"));

        let selected_rect = layout
            .entries
            .iter()
            .find_map(|(rect, hit)| (hit == &Hit::Todo("task-5".to_owned())).then_some(*rect))
            .expect("selected task remains visible");
        let palette = theme::configured_palette(false);
        let task_color = visual::colors(&palette).task;
        assert!(list.cmds().iter().any(|cmd| {
            matches!(cmd, DrawCmd::RoundedRect { rect, .. } if *rect == selected_rect)
        }));
        assert!(list.cmds().iter().any(|cmd| {
            matches!(cmd, DrawCmd::RoundedBorder { rect, color, .. }
                if *rect == selected_rect
                    && *color == theme::mix(task_color, palette.selection_border(), 0.48))
        }));
    }

    #[test]
    fn todo_month_task_row_shows_hover_feedback() {
        let data = AgendaData {
            tasks: vec![core::Task {
                id: "hover-task".to_owned(),
                title: "有日期的事项".to_owned(),
                due: Some("2026-10-05".to_owned()),
                ..core::Task::default()
            }],
            ..AgendaData::default()
        };
        let (_, initial_layout) = render_todos(&data, false);
        let initial_rect = initial_layout
            .record_bounds
            .iter()
            .find_map(|(id, rect)| (id == "hover-task").then_some(*rect))
            .expect("task row bounds");
        let pointer = (
            (initial_rect.left + initial_rect.right) / 2.0,
            (initial_rect.top + initial_rect.bottom) / 2.0,
        );
        let (list, layout) = render_todos_with_interaction(&data, false, None, None, Some(pointer));
        let hovered_rect = layout
            .entries
            .iter()
            .find_map(|(rect, hit)| (hit == &Hit::Todo("hover-task".to_owned())).then_some(*rect))
            .expect("hovered task row hit region");
        let palette = theme::configured_palette(false);
        let task_color = visual::colors(&palette).task;

        assert_eq!(hovered_rect, initial_rect);
        assert!(list.cmds().iter().any(|cmd| {
            matches!(cmd, DrawCmd::RoundedBorder { rect, color, .. }
                if *rect == hovered_rect && *color == theme::mix(task_color, palette.border, 0.42))
        }));
    }

    #[test]
    fn todo_month_shows_cross_midnight_scheduled_tasks_on_each_occupied_date() {
        let data = AgendaData {
            tasks: vec![core::Task {
                id: "overnight-task".to_owned(),
                title: "夜间整理".to_owned(),
                ..core::Task::default()
            }],
            entries: vec![linked_entry(
                "overnight-slot",
                "overnight-task",
                "2026-10-05T23:30",
                "2026-10-06T00:30",
            )],
            ..AgendaData::default()
        };
        let (list, layout) = render_todos(&data, false);
        let task_hits = layout
            .entries
            .iter()
            .filter(|(_, hit)| hit == &Hit::Todo("overnight-task".to_owned()))
            .count();
        let labels: Vec<&str> = list
            .cmds()
            .iter()
            .filter_map(|cmd| match cmd {
                DrawCmd::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();

        assert_eq!(task_hits, 2);
        assert!(labels
            .iter()
            .any(|label| label.starts_with("23:30") && label.contains("夜间整理")));
        assert!(labels
            .iter()
            .any(|label| label.starts_with("继续 ·") && label.contains("夜间整理")));
    }

    #[test]
    fn scheduled_date_spans_exclude_midnight_end_and_clamp_to_grid() {
        let from = NaiveDate::from_ymd_opt(2026, 10, 31).expect("fixed start date");
        let to = NaiveDate::from_ymd_opt(2026, 11, 1).expect("fixed end date");
        let data = AgendaData {
            tasks: vec![
                core::Task {
                    id: "ends-at-midnight".to_owned(),
                    ..core::Task::default()
                },
                core::Task {
                    id: "ends-outside-grid".to_owned(),
                    ..core::Task::default()
                },
            ],
            entries: vec![
                linked_entry(
                    "slot-midnight",
                    "ends-at-midnight",
                    "2026-10-31T23:00",
                    "2026-11-01T00:00",
                ),
                linked_entry(
                    "slot-outside-grid",
                    "ends-outside-grid",
                    "2026-11-01T23:00",
                    "2026-11-02T00:00",
                ),
            ],
            ..AgendaData::default()
        };
        let tasks = todo_calendar_tasks(
            &data,
            from,
            to,
            from.and_hms_opt(8, 0, 0).expect("fixed time"),
            false,
            None,
        );

        assert!(tasks.contains_key(&from));
        assert!(tasks.contains_key(&to));
        assert!(!tasks.contains_key(&NaiveDate::from_ymd_opt(2026, 11, 2).unwrap()));
        assert_eq!(tasks.get(&from).unwrap().len(), 1);
        assert_eq!(tasks.get(&to).unwrap().len(), 1);
    }
}
