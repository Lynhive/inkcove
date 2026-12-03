//! 目标与愿景列表视图，按层级聚合展示关联事项。

use super::visual::{self, Colors};
use super::*;
use chrono::NaiveDate;

const PAGE_PAD_X: f32 = 24.0;
const PAGE_PAD_TOP: f32 = 18.0;
const PAGE_PAD_BOTTOM: f32 = 24.0;
const MAX_CONTENT_WIDTH: f32 = 1120.0;
const WIDE_COLUMNS_AT: f32 = 720.0;
const CARD_HEIGHT: f32 = 62.0;
const WISH_GOAL_CARD_HEIGHT: f32 = 132.0;
const CARD_GAP_X: f32 = 12.0;
const CARD_GAP_Y: f32 = 10.0;
const GROUP_GAP: f32 = 30.0;

struct Flow {
    clip: Rect,
    left: f32,
    right: f32,
    y: f32,
    scroll: f32,
    columns: usize,
}

impl Flow {
    fn begin(list: &mut DrawList, area: Rect, st: &State) -> Self {
        list.push_clip(area);
        let width = (area.width() - PAGE_PAD_X * 2.0).clamp(0.0, MAX_CONTENT_WIDTH);
        let left = area.left + (area.width() - width) / 2.0;
        Self {
            clip: area,
            left,
            right: left + width,
            y: area.top + PAGE_PAD_TOP - st.scroll,
            scroll: st.scroll,
            columns: if width >= WIDE_COLUMNS_AT { 2 } else { 1 },
        }
    }

    fn width(&self) -> f32 {
        (self.right - self.left).max(0.0)
    }

    fn finish(self, list: &mut DrawList, lay: &mut Layout) {
        list.pop_clip();
        lay.viewport = self.clip;
        lay.content_height = (self.y + self.scroll - self.clip.top + PAGE_PAD_BOTTOM).max(0.0);
    }
}

#[derive(Clone, Copy)]
enum Child<'a> {
    Task(&'a core::Task),
    Routine(&'a core::Routine),
}

fn live_goal(goal: &core::Goal) -> bool {
    goal.deleted_at.is_none() && goal.archived_at.is_none()
}

fn live_wish(wish: &core::Wish) -> bool {
    wish.deleted_at.is_none() && wish.archived_at.is_none()
}

fn goal_matches_filter(goal: &core::Goal, completed_only: bool) -> bool {
    (goal.status == core::GoalStatus::Achieved) == completed_only
}

fn wish_matches_filter(wish: &core::Wish, completed_only: bool) -> bool {
    (wish.status == core::WishStatus::Realized) == completed_only
}

fn indexed_goals(data: &AgendaData, completed_only: bool) -> Vec<(usize, &core::Goal)> {
    data.goals
        .iter()
        .enumerate()
        .filter(|(_, goal)| live_goal(goal) && goal_matches_filter(goal, completed_only))
        .collect()
}

fn indexed_wishes(data: &AgendaData, completed_only: bool) -> Vec<(usize, &core::Wish)> {
    data.wishes
        .iter()
        .enumerate()
        .filter(|(_, wish)| live_wish(wish) && wish_matches_filter(wish, completed_only))
        .collect()
}

fn group_color(index: usize, c: &Colors, p: &Palette) -> u32 {
    let cyan = if theme::is_dark(p) {
        0x22D3EE
    } else {
        0x0E7490
    };
    [c.entry, c.goal, cyan, c.wish][index % 4]
}

fn parent_header(
    list: &mut DrawList,
    lay: &mut Layout,
    clip: Rect,
    rect: Rect,
    id: &str,
    title: &str,
    meta: &str,
    icon: Icon,
    accent: u32,
    p: &Palette,
) {
    let hit = Hit::Open(id.to_owned());
    lay.record_bounds.push((id.to_owned(), rect));
    let hovered = lay.hovered.as_ref() == Some(&hit);
    let pressed = hovered && lay.pressed.as_ref() == Some(&hit);
    let painted = if pressed {
        Rect::new(
            rect.left + 1.0,
            rect.top + 1.0,
            rect.right - 1.0,
            rect.bottom,
        )
    } else {
        rect
    };
    let tint = if pressed {
        0.17
    } else if hovered {
        0.13
    } else {
        0.075
    };
    list.rounded_surface(painted, 10.0, theme::mix(accent, p.surface_muted, tint));
    list.rounded_border(
        painted,
        10.0,
        theme::mix(accent, p.border, if hovered { 0.42 } else { 0.23 }),
    );
    list.rounded_rect(
        Rect::new(
            painted.left,
            painted.top + 10.0,
            painted.left + 3.0,
            painted.bottom - 10.0,
        ),
        1.5,
        accent,
    );
    list.icon_centered(
        Rect::new(
            painted.left + 12.0,
            painted.top + 10.0,
            painted.left + 38.0,
            painted.top + 38.0,
        ),
        icon,
        17.0,
        accent,
    );
    list.text_aligned(
        Rect::new(
            painted.left + 46.0,
            painted.top + 7.0,
            painted.right - 92.0,
            painted.top + 31.0,
        ),
        text::ellipsize(title, TextStyle::Label, (painted.width() - 154.0).max(0.0)),
        TextStyle::Label,
        p.foreground,
        Align::Leading,
    );
    list.text_aligned(
        Rect::new(
            painted.left + 46.0,
            painted.top + 34.0,
            painted.right - 66.0,
            painted.bottom - 7.0,
        ),
        text::ellipsize(meta, TextStyle::Tiny, (painted.width() - 124.0).max(0.0)),
        TextStyle::Tiny,
        p.muted,
        Align::Leading,
    );
    list.text_aligned(
        Rect::new(
            painted.right - 62.0,
            painted.top,
            painted.right - 12.0,
            painted.bottom,
        ),
        tr("ui.agenda.goals.manage"),
        TextStyle::Tiny,
        if hovered { accent } else { p.muted },
        Align::Trailing,
    );
    lay.push_clipped(rect, clip, hit);
}

fn progress_row(
    list: &mut DrawList,
    left: f32,
    right: f32,
    y: f32,
    ratio: f32,
    summary: &str,
    accent: u32,
    p: &Palette,
) {
    visual::progress_bar(list, Rect::new(left, y, right, y + 5.0), ratio, accent, p);
    list.text_aligned(
        Rect::new(left, y + 9.0, right, y + 25.0),
        text::ellipsize(summary, TextStyle::Tiny, right - left),
        TextStyle::Tiny,
        p.muted,
        Align::Leading,
    );
}

fn goal_period(goal: &core::Goal, today: NaiveDate) -> String {
    let start = goal.start_date.as_deref().and_then(at::parse_date);
    let created = at::parse_stamp(&goal.created_at)
        .map(|stamp| stamp.date())
        .or_else(|| at::parse_date(&goal.created_at));

    let mut parts = Vec::with_capacity(3);
    if let Some(start) = start {
        parts.push(msg(
            "ui.agenda.goals.start_date",
            &[("date", start.format("%Y-%m-%d").to_string())],
        ));
        let days = today.signed_duration_since(start).num_days();
        parts.push(if days < 0 {
            msg(
                "ui.agenda.goals.starts_in_days",
                &[("count", (-days).to_string())],
            )
        } else if days == 0 {
            tr("ui.agenda.goals.starts_today").to_owned()
        } else {
            msg(
                "ui.agenda.goals.elapsed_days",
                &[("count", days.to_string())],
            )
        });
    } else if let Some(created) = created {
        parts.push(msg(
            "ui.agenda.goals.created_date",
            &[("date", created.format("%Y-%m-%d").to_string())],
        ));
    } else {
        parts.push(tr("ui.agenda.goals.start_not_set").to_owned());
    }
    parts.push(
        goal.target_date
            .as_deref()
            .map(|value| {
                at::parse_date(value)
                    .map(|date| {
                        msg(
                            "ui.agenda.goals.due_date",
                            &[("date", date.format("%Y-%m-%d").to_string())],
                        )
                    })
                    .unwrap_or_else(|| {
                        msg("ui.agenda.goals.due_date", &[("date", value.to_owned())])
                    })
            })
            .unwrap_or_else(|| tr("ui.agenda.goals.due_not_set").to_owned()),
    );
    parts.join(" · ")
}

fn created_label(created_at: &str) -> String {
    at::parse_stamp(created_at)
        .map(|stamp| {
            msg(
                "ui.agenda.goals.created_date",
                &[("date", stamp.format("%Y-%m-%d").to_string())],
            )
        })
        .or_else(|| {
            at::parse_date(created_at).map(|date| {
                msg(
                    "ui.agenda.goals.created_date",
                    &[("date", date.format("%Y-%m-%d").to_string())],
                )
            })
        })
        .unwrap_or_else(|| tr("ui.agenda.goals.created_date_unknown").to_owned())
}

fn goal_summary(goal: &core::Goal, progress: &query::GoalProgress) -> String {
    let basis = if progress.criteria_total > 0 {
        msg(
            "ui.agenda.goals.criteria_progress",
            &[
                ("done", progress.criteria_done.to_string()),
                ("total", progress.criteria_total.to_string()),
            ],
        )
    } else {
        msg(
            "ui.agenda.goals.task_progress",
            &[
                ("done", progress.tasks_done.to_string()),
                ("total", progress.tasks_total.to_string()),
            ],
        )
    };
    let mut parts = vec![
        format!(
            "{}%",
            (progress.ratio().clamp(0.0, 1.0) * 100.0).round() as u32
        ),
        basis,
    ];
    if progress.tasks_overdue > 0 {
        parts.push(msg(
            "ui.agenda.goals.overdue_tasks",
            &[("count", progress.tasks_overdue.to_string())],
        ));
    }
    if progress.invested_minutes > 0 {
        parts.push(msg(
            "ui.agenda.goals.invested",
            &[("duration", at::duration_short(progress.invested_minutes))],
        ));
    }
    if progress.routines > 0 {
        parts.push(msg(
            "ui.agenda.goals.routines_count",
            &[("count", progress.routines.to_string())],
        ));
    }
    if goal.status == core::GoalStatus::Achieved {
        parts[0] = tr("ui.agenda.goals.achieved_100").to_owned();
    }
    parts.join(" · ")
}

fn wish_summary(wish: &core::Wish, progress: &query::WishProgress) -> String {
    let status = wish.status.label();
    let invested = if progress.invested_minutes > 0 {
        msg(
            "ui.agenda.goals.total_invested",
            &[("duration", at::duration_short(progress.invested_minutes))],
        )
    } else {
        String::new()
    };
    msg(
        "ui.agenda.goals.wish_summary",
        &[
            ("status", status.to_owned()),
            ("total", progress.goals_total.to_string()),
            ("achieved", progress.goals_achieved.to_string()),
            ("invested", invested),
        ],
    )
}

fn wish_ratio(wish: &core::Wish, progress: &query::WishProgress) -> f32 {
    if wish.status == core::WishStatus::Realized {
        1.0
    } else if progress.goals_total == 0 {
        0.0
    } else {
        progress.goals_achieved as f32 / progress.goals_total as f32
    }
}

fn goal_ratio(goal: &core::Goal, progress: &query::GoalProgress) -> f32 {
    if goal.status == core::GoalStatus::Achieved {
        1.0
    } else {
        progress.ratio()
    }
}

fn children_for_goal<'a>(data: &'a AgendaData, goal_id: &str, st: &State) -> Vec<Child<'a>> {
    let mut tasks: Vec<&core::Task> = data
        .tasks
        .iter()
        .filter(|task| {
            query::is_visible_task(task)
                && (query::is_actionable_task(task, st.now)
                    || ((st.show_done || st.completed_only) && !task.status.is_open()))
                && task.goal_id.as_deref() == Some(goal_id)
        })
        .collect();
    query::sort_tasks(&mut tasks, st.now);

    let mut routines: Vec<&core::Routine> = data
        .routines
        .iter()
        .filter(|routine| {
            routine.deleted_at.is_none()
                && routine.archived_at.is_none()
                && routine.goal_id.as_deref() == Some(goal_id)
        })
        .collect();
    routines.sort_by(|a, b| {
        (a.status != core::RoutineStatus::Active)
            .cmp(&(b.status != core::RoutineStatus::Active))
            .then_with(|| a.title.cmp(&b.title))
    });

    tasks
        .into_iter()
        .map(Child::Task)
        .chain(routines.into_iter().map(Child::Routine))
        .collect()
}

fn grid_rects(left: f32, right: f32, top: f32, count: usize, columns: usize) -> Vec<Rect> {
    grid_rects_with_height(left, right, top, count, columns, CARD_HEIGHT)
}

fn grid_rects_with_height(
    left: f32,
    right: f32,
    top: f32,
    count: usize,
    columns: usize,
    height: f32,
) -> Vec<Rect> {
    if count == 0 {
        return Vec::new();
    }
    let columns = columns.clamp(1, 2);
    let gap = if columns == 2 { CARD_GAP_X } else { 0.0 };
    let width = ((right - left - gap * (columns - 1) as f32) / columns as f32).max(0.0);
    (0..count)
        .map(|index| {
            let col = index % columns;
            let row = index / columns;
            let x = left + col as f32 * (width + gap);
            let y = top + row as f32 * (height + CARD_GAP_Y);
            Rect::new(x, y, x + width, y + height)
        })
        .collect()
}

fn grid_bottom(top: f32, count: usize, columns: usize) -> f32 {
    if count == 0 {
        return top;
    }
    let rows = count.div_ceil(columns.clamp(1, 2));
    top + rows as f32 * (CARD_HEIGHT + CARD_GAP_Y) - CARD_GAP_Y
}

fn grid_bottom_with_height(top: f32, count: usize, columns: usize, height: f32) -> f32 {
    if count == 0 {
        return top;
    }
    let rows = count.div_ceil(columns.clamp(1, 2));
    top + rows as f32 * (height + CARD_GAP_Y) - CARD_GAP_Y
}

fn task_completion_label(task: &core::Task, wide: bool) -> String {
    if task.status != TaskStatus::Done {
        return task.status.label().to_owned();
    }
    if wide {
        if let Some(done) = task.completed_at.as_deref().and_then(at::parse_stamp) {
            return msg(
                "ui.agenda.goals.completed_date",
                &[("date", done.format("%m-%d").to_string())],
            );
        }
    }
    tr("ui.agenda.task_status.done").to_owned()
}

fn child_note(child: Child<'_>, data: &AgendaData, st: &State) -> String {
    match child {
        Child::Task(task) => {
            let mut labels: Vec<_> = visual::task_meta(data, task, st.now)
                .into_iter()
                .map(|(label, _)| label)
                .take(3)
                .collect();
            if !task.note.trim().is_empty() {
                labels.push(one_line(&task.note));
            }
            if labels.is_empty() {
                tr("ui.agenda.goals.child_empty").to_owned()
            } else {
                labels.join(" · ")
            }
        }
        Child::Routine(routine) if !routine.note.trim().is_empty() => one_line(&routine.note),
        Child::Routine(routine) => core::recur::describe(&routine.rule),
    }
}

fn one_line(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn child_id(child: Child<'_>) -> &str {
    match child {
        Child::Task(task) => &task.id,
        Child::Routine(routine) => &routine.id,
    }
}

fn paint_card_surface(
    list: &mut DrawList,
    rect: Rect,
    accent: u32,
    hovered: bool,
    pressed: bool,
    p: &Palette,
) -> Rect {
    let rect = if pressed {
        Rect::new(
            rect.left + 0.75,
            rect.top + 1.0,
            rect.right - 0.75,
            rect.bottom,
        )
    } else {
        rect
    };
    let tint = if pressed {
        0.20
    } else if hovered {
        0.14
    } else {
        0.085
    };
    list.rounded_surface(rect, 9.0, theme::mix(accent, p.surface, tint));
    list.rounded_border(
        rect,
        9.0,
        theme::mix(accent, p.border, if hovered { 0.5 } else { 0.28 }),
    );
    rect
}

fn paint_child(
    list: &mut DrawList,
    lay: &mut Layout,
    clip: Rect,
    rect: Rect,
    child: Child<'_>,
    data: &AgendaData,
    st: &State,
    accent: u32,
    c: &Colors,
    p: &Palette,
) {
    let open = Hit::Open(child_id(child).to_owned());
    lay.record_bounds.push((child_id(child).to_owned(), rect));
    let check = match child {
        Child::Task(task) if task.status.is_open() => Some(Hit::Check(task.id.clone())),
        Child::Task(_) => None,
        Child::Routine(_) => None,
    };
    let hovered = lay.hovered.as_ref() == Some(&open)
        || check
            .as_ref()
            .is_some_and(|hit| lay.hovered.as_ref() == Some(hit));
    let pressed = hovered
        && (lay.pressed.as_ref() == Some(&open)
            || check
                .as_ref()
                .is_some_and(|hit| lay.pressed.as_ref() == Some(hit)));
    let painted = paint_card_surface(list, rect, accent, hovered, pressed, p);

    let (icon, icon_color, title, trailing, trailing_color) = match child {
        Child::Task(task) => {
            let done = task.status == TaskStatus::Done;
            let overdue = !done && query::is_overdue(task, st.now);
            (
                None,
                if done {
                    c.success
                } else if task.status == TaskStatus::Failed || overdue {
                    c.danger
                } else {
                    accent
                },
                task.title.as_str(),
                task_completion_label(task, painted.width() >= 310.0),
                if done {
                    c.success
                } else if task.status == TaskStatus::Failed || overdue {
                    c.danger
                } else {
                    p.muted
                },
            )
        }
        Child::Routine(routine) => {
            if routine.schedule_type.tracks_completion() {
                let done_recent = query::routine_stats(data, routine, st.today());
                let count = done_recent
                    .recent
                    .iter()
                    .filter(|(_, status)| *status == Some(EntryStatus::Done))
                    .count();
                (
                    Some(Icon::REPEAT),
                    accent,
                    routine.title.as_str(),
                    msg(
                        "ui.agenda.goals.routine_recent",
                        &[("count", count.to_string())],
                    ),
                    if routine.status == core::RoutineStatus::Active {
                        accent
                    } else {
                        p.muted
                    },
                )
            } else {
                (
                    Some(Icon::CLOCK),
                    p.muted,
                    routine.title.as_str(),
                    tr("ui.agenda.kind.daily_life").to_owned(),
                    p.muted,
                )
            }
        }
    };

    let title_left = if let Some(icon) = icon {
        list.icon_centered(
            Rect::new(
                painted.left + 9.0,
                painted.top + 8.0,
                painted.left + 31.0,
                painted.top + 30.0,
            ),
            icon,
            14.0,
            icon_color,
        );
        painted.left + 37.0
    } else {
        let check_rect = Rect::new(
            painted.left + 8.0,
            painted.top + 9.0,
            painted.left + 31.0,
            painted.top + 31.0,
        );
        if hovered
            && check
                .as_ref()
                .is_some_and(|hit| lay.hovered.as_ref() == Some(hit))
        {
            list.rounded_rect_alpha(
                Rect::new(
                    check_rect.left + 2.0,
                    check_rect.top + 2.0,
                    check_rect.right - 2.0,
                    check_rect.bottom - 2.0,
                ),
                8.0,
                accent,
                if pressed { 0.18 } else { 0.11 },
            );
        }
        if let Child::Task(task) = child {
            visual::task_marker(list, check_rect, task.status, c, p);
        }
        painted.left + 37.0
    };
    let trailing_width = match child {
        Child::Routine(_) => 110.0,
        Child::Task(_) if painted.width() >= 310.0 => 110.0,
        Child::Task(_) => 76.0,
    };
    list.text_aligned(
        Rect::new(
            title_left,
            painted.top + 7.0,
            painted.right - trailing_width,
            painted.top + 30.0,
        ),
        text::ellipsize(
            title,
            TextStyle::Small,
            painted.right - trailing_width - title_left - 4.0,
        ),
        TextStyle::Small,
        p.foreground,
        Align::Leading,
    );
    list.text_aligned(
        Rect::new(
            painted.right - trailing_width,
            painted.top + 7.0,
            painted.right - 10.0,
            painted.top + 27.0,
        ),
        text::ellipsize(&trailing, TextStyle::Tiny, trailing_width - 12.0),
        TextStyle::Tiny,
        trailing_color,
        Align::Trailing,
    );

    let note = child_note(child, data, st);
    list.text_aligned(
        Rect::new(
            title_left,
            painted.top + 34.0,
            painted.right - 10.0,
            painted.bottom - 7.0,
        ),
        text::ellipsize(&note, TextStyle::Tiny, painted.right - 10.0 - title_left),
        TextStyle::Tiny,
        p.muted,
        Align::Leading,
    );

    lay.push_clipped(rect, clip, open);
    if let Some(check) = check {
        let check_rect = Rect::new(
            rect.left + 8.0,
            rect.top + 9.0,
            rect.left + 31.0,
            rect.top + 31.0,
        );
        lay.push_clipped(check_rect, clip, check);
    }
}

fn paint_children(
    list: &mut DrawList,
    lay: &mut Layout,
    flow: &Flow,
    left: f32,
    right: f32,
    top: f32,
    children: &[Child<'_>],
    data: &AgendaData,
    st: &State,
    accent: u32,
    c: &Colors,
    p: &Palette,
) -> f32 {
    if children.is_empty() {
        list.text_aligned(
            Rect::new(left + 14.0, top + 2.0, right, top + 22.0),
            tr("ui.agenda.goals.children.empty"),
            TextStyle::Tiny,
            p.muted,
            Align::Leading,
        );
        return top + 28.0;
    }
    let rects = grid_rects(left, right, top, children.len(), flow.columns);
    for (child, rect) in children.iter().copied().zip(rects) {
        paint_child(list, lay, flow.clip, rect, child, data, st, accent, c, p);
    }
    grid_bottom(top, children.len(), flow.columns)
}

fn goal_detail(goal: &core::Goal, progress: &query::GoalProgress) -> String {
    goal_summary(goal, progress)
        .split_once(" · ")
        .map(|(_, details)| details.to_owned())
        .unwrap_or_else(|| tr("ui.agenda.goals.progress_unknown").to_owned())
}

fn paint_wish_goal_card(
    list: &mut DrawList,
    lay: &mut Layout,
    clip: Rect,
    rect: Rect,
    goal: &core::Goal,
    data: &AgendaData,
    st: &State,
    accent: u32,
    p: &Palette,
) {
    let hit = Hit::Open(goal.id.clone());
    lay.record_bounds.push((goal.id.clone(), rect));
    let hovered = lay.hovered.as_ref() == Some(&hit);
    let pressed = hovered && lay.pressed.as_ref() == Some(&hit);
    let painted = paint_card_surface(list, rect, accent, hovered, pressed, p);

    list.icon_centered(
        Rect::new(
            painted.left + 10.0,
            painted.top + 8.0,
            painted.left + 32.0,
            painted.top + 30.0,
        ),
        Icon::TARGET,
        15.0,
        accent,
    );
    list.icon_centered(
        Rect::new(
            painted.right - 29.0,
            painted.top + 6.0,
            painted.right - 9.0,
            painted.top + 28.0,
        ),
        Icon::CHEVRON_RIGHT,
        12.0,
        if hovered { accent } else { p.muted },
    );
    list.text_aligned(
        Rect::new(
            painted.left + 38.0,
            painted.top + 6.0,
            painted.right - 38.0,
            painted.top + 29.0,
        ),
        text::ellipsize(
            &goal.title,
            TextStyle::Small,
            (painted.width() - 84.0).max(0.0),
        ),
        TextStyle::Small,
        p.foreground,
        Align::Leading,
    );

    let note = if goal.note.trim().is_empty() {
        tr("ui.agenda.goals.note_empty")
    } else {
        goal.note.trim()
    };
    let note_left = painted.left + 12.0;
    let note_right = painted.right - 12.0;
    let note_width = (note_right - note_left).max(0.0);
    let note_lines = wrap_plain(note, TextStyle::Tiny, note_width);
    for (index, line) in note_lines.iter().take(2).enumerate() {
        let y = painted.top + 31.0 + index as f32 * 14.0;
        list.text_aligned(
            Rect::new(note_left, y, note_right, y + 13.0),
            text::ellipsize(line, TextStyle::Tiny, note_width),
            TextStyle::Tiny,
            p.muted,
            Align::Leading,
        );
    }

    let period = format!(
        "{} · {}",
        goal.status.label(),
        goal_period(goal, st.today())
    );
    list.text_aligned(
        Rect::new(
            note_left,
            painted.top + 61.0,
            note_right,
            painted.top + 79.0,
        ),
        text::ellipsize(&period, TextStyle::Tiny, note_width),
        TextStyle::Tiny,
        p.muted,
        Align::Leading,
    );

    let progress = query::goal_progress(data, &goal.id, st.now);
    let percent = (goal_ratio(goal, &progress).clamp(0.0, 1.0) * 100.0).round() as u32;
    visual::progress_bar(
        list,
        Rect::new(
            note_left,
            painted.top + 91.0,
            (painted.right - 62.0).max(note_left),
            painted.top + 96.0,
        ),
        percent as f32 / 100.0,
        accent,
        p,
    );
    list.text_aligned(
        Rect::new(
            painted.right - 56.0,
            painted.top + 84.0,
            painted.right - 12.0,
            painted.top + 101.0,
        ),
        format!("{percent}%"),
        TextStyle::Tiny,
        accent,
        Align::Trailing,
    );
    list.text_aligned(
        Rect::new(
            note_left,
            painted.top + 103.0,
            note_right,
            painted.bottom - 7.0,
        ),
        text::ellipsize(&goal_detail(goal, &progress), TextStyle::Tiny, note_width),
        TextStyle::Tiny,
        p.muted,
        Align::Leading,
    );
    lay.push_clipped(rect, clip, hit);
}

fn paint_goal_block(
    list: &mut DrawList,
    lay: &mut Layout,
    flow: &mut Flow,
    goal: &core::Goal,
    data: &AgendaData,
    st: &State,
    c: &Colors,
    accent: u32,
    indent: f32,
    p: &Palette,
) {
    let left = flow.left + indent.min(flow.width() * 0.25);
    let right = flow.right;
    let header = Rect::new(left, flow.y, right, flow.y + 64.0);
    let progress = query::goal_progress(data, &goal.id, st.now);
    let period = goal_period(goal, st.today());
    parent_header(
        list,
        lay,
        flow.clip,
        header,
        &goal.id,
        &goal.title,
        &format!("{} · {period}", goal.status.label()),
        Icon::TARGET,
        accent,
        p,
    );
    flow.y += 73.0;
    let summary = goal_summary(goal, &progress);
    progress_row(
        list,
        left + 2.0,
        right - 2.0,
        flow.y,
        goal_ratio(goal, &progress),
        &summary,
        accent,
        p,
    );
    flow.y += 35.0;
    let children = children_for_goal(data, &goal.id, st);
    flow.y = paint_children(
        list, lay, flow, left, right, flow.y, &children, data, st, accent, c, p,
    ) + 4.0;
}

fn finish_group(flow: &mut Flow, list: &mut DrawList, color: u32, p: &Palette) {
    let y = flow.y + (GROUP_GAP / 2.0);
    list.hline(flow.left, flow.right, y, theme::mix(color, p.border, 0.22));
    flow.y += GROUP_GAP;
}

/// Paint the goal list, including each goal's linked tasks and routine templates.
pub fn paint_goals(
    list: &mut DrawList,
    area: Rect,
    st: &State,
    data: &AgendaData,
    lay: &mut Layout,
    p: &Palette,
) {
    let c = visual::colors(p);
    let goals = indexed_goals(data, st.completed_only);
    let mut flow = Flow::begin(list, area, st);
    if goals.is_empty() {
        let (title, hint) = if st.completed_only {
            (
                tr("ui.agenda.goals.empty.completed.title"),
                tr("ui.agenda.goals.empty.completed.hint"),
            )
        } else {
            (
                tr("ui.agenda.goals.empty.active.title"),
                tr("ui.agenda.goals.empty.active.hint"),
            )
        };
        empty_state(list, area, title, hint, p);
        flow.finish(list, lay);
        return;
    }

    for (index, goal) in goals {
        let accent = group_color(index, &c, p);
        paint_goal_block(list, lay, &mut flow, goal, data, st, &c, accent, 0.0, p);
        finish_group(&mut flow, list, accent, p);
    }
    flow.finish(list, lay);
}

/// Paint wishes with compact cards for their linked goals.
pub fn paint_wishes(
    list: &mut DrawList,
    area: Rect,
    st: &State,
    data: &AgendaData,
    lay: &mut Layout,
    p: &Palette,
) {
    let c = visual::colors(p);
    let wishes = indexed_wishes(data, st.completed_only);
    let mut flow = Flow::begin(list, area, st);
    if wishes.is_empty() {
        let (title, hint) = if st.completed_only {
            (
                tr("ui.agenda.wishes.empty.completed.title"),
                tr("ui.agenda.wishes.empty.completed.hint"),
            )
        } else {
            (
                tr("ui.agenda.wishes.empty.active.title"),
                tr("ui.agenda.wishes.empty.active.hint"),
            )
        };
        empty_state(list, area, title, hint, p);
        flow.finish(list, lay);
        return;
    }

    for (wish_index, wish) in wishes {
        let wish_color = group_color(wish_index, &c, p);
        let progress = query::wish_progress(data, &wish.id, st.now);
        let header = Rect::new(flow.left, flow.y, flow.right, flow.y + 64.0);
        parent_header(
            list,
            lay,
            flow.clip,
            header,
            &wish.id,
            &wish.title,
            &format!(
                "{} · {}",
                wish_summary(wish, &progress),
                created_label(&wish.created_at)
            ),
            Icon::SPARKLES,
            wish_color,
            p,
        );
        flow.y += 73.0;
        let completed_ratio = if wish.status == core::WishStatus::Realized {
            1.0
        } else if progress.goals_total > 0 {
            progress.goals_achieved as f32 / progress.goals_total as f32
        } else {
            0.0
        };
        let wish_progress_text = if wish.status == core::WishStatus::Realized {
            msg(
                "ui.agenda.wishes.progress.realized",
                &[
                    ("achieved", progress.goals_achieved.to_string()),
                    ("total", progress.goals_total.to_string()),
                ],
            )
        } else {
            msg(
                "ui.agenda.wishes.progress.goals",
                &[
                    (
                        "percent",
                        ((completed_ratio * 100.0).round() as u32).to_string(),
                    ),
                    ("achieved", progress.goals_achieved.to_string()),
                    ("total", progress.goals_total.to_string()),
                ],
            )
        };
        progress_row(
            list,
            flow.left + 2.0,
            flow.right - 2.0,
            flow.y,
            wish_ratio(wish, &progress),
            &wish_progress_text,
            wish_color,
            p,
        );
        flow.y += 37.0;

        let mut goals: Vec<(usize, &core::Goal)> = data
            .goals
            .iter()
            .enumerate()
            .filter(|(_, goal)| {
                live_goal(goal) && goal.wish_id.as_deref() == Some(wish.id.as_str())
            })
            .collect();
        goals.sort_by(|(_, a), (_, b)| {
            (a.status == core::GoalStatus::Achieved)
                .cmp(&(b.status == core::GoalStatus::Achieved))
                .then_with(|| a.title.cmp(&b.title))
        });
        if goals.is_empty() {
            list.text_aligned(
                Rect::new(flow.left + 14.0, flow.y + 3.0, flow.right, flow.y + 22.0),
                tr("ui.agenda.wishes.no_goals"),
                TextStyle::Tiny,
                p.muted,
                Align::Leading,
            );
            flow.y += 30.0;
        } else {
            let rects = grid_rects_with_height(
                flow.left,
                flow.right,
                flow.y,
                goals.len(),
                flow.columns,
                WISH_GOAL_CARD_HEIGHT,
            );
            for ((goal_index, goal), rect) in goals.iter().zip(rects) {
                let accent = group_color(*goal_index, &c, p);
                paint_wish_goal_card(list, lay, flow.clip, rect, goal, data, st, accent, p);
            }
            flow.y =
                grid_bottom_with_height(flow.y, goals.len(), flow.columns, WISH_GOAL_CARD_HEIGHT);
        }
        finish_group(&mut flow, list, wish_color, p);
    }
    flow.finish(list, lay);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::draw::DrawCmd;

    fn routine_child_view(schedule_type: core::ScheduleType) -> (DrawList, Layout) {
        let mut data = AgendaData::default();
        data.goals.push(core::Goal {
            id: "goal-1".to_owned(),
            title: "身心健康".to_owned(),
            ..core::Goal::default()
        });
        data.routines.push(core::Routine {
            id: "routine-1".to_owned(),
            title: "晨间散步".to_owned(),
            schedule_type,
            goal_id: Some("goal-1".to_owned()),
            rule: "FREQ=DAILY".to_owned(),
            start_date: "2026-10-01".to_owned(),
            time: Some("07:30".to_owned()),
            duration_minutes: 25,
            ..core::Routine::default()
        });
        let mut state = State::default();
        state.completed_only = false;
        let mut list = DrawList::default();
        let mut layout = Layout::default();
        paint_goals(
            &mut list,
            Rect::new(0.0, 0.0, 1_000.0, 700.0),
            &state,
            &data,
            &mut layout,
            &theme::configured_palette(false),
        );
        (list, layout)
    }

    #[test]
    fn completion_filter_keeps_terminal_unresolved_parents_visible() {
        let mut active = core::Goal::default();
        active.status = core::GoalStatus::Active;
        let mut paused = core::Goal::default();
        paused.status = core::GoalStatus::Paused;
        let mut abandoned = core::Goal::default();
        abandoned.status = core::GoalStatus::Abandoned;
        let mut achieved = core::Goal::default();
        achieved.status = core::GoalStatus::Achieved;
        let mut realized = core::Wish::default();
        realized.status = core::WishStatus::Realized;
        let mut dropped = core::Wish::default();
        dropped.status = core::WishStatus::Dropped;

        assert!(goal_matches_filter(&active, false));
        assert!(goal_matches_filter(&paused, false));
        assert!(goal_matches_filter(&abandoned, false));
        assert!(!goal_matches_filter(&achieved, false));
        assert!(goal_matches_filter(&achieved, true));
        assert!(!goal_matches_filter(&abandoned, true));
        assert!(wish_matches_filter(&dropped, false));
        assert!(wish_matches_filter(&realized, true));
        assert!(!wish_matches_filter(&realized, false));
    }

    #[test]
    fn child_grid_switches_to_one_column_below_the_wide_threshold() {
        let wide = grid_rects(24.0, 824.0, 100.0, 3, 2);
        assert_eq!(wide.len(), 3);
        assert!(wide[0].right < wide[1].left);
        assert_eq!(wide[0].top, wide[1].top);
        assert!(wide[2].top > wide[0].top);

        let narrow = grid_rects(24.0, 520.0, 100.0, 2, 1);
        assert_eq!(narrow[0].left, 24.0);
        assert_eq!(narrow[0].right, 520.0);
        assert!(narrow[1].top > narrow[0].top);
    }

    #[test]
    fn task_check_hit_has_priority_over_the_card_open_hit() {
        let mut layout = Layout::default();
        let card = Rect::new(10.0, 20.0, 300.0, 82.0);
        let check = Rect::new(18.0, 29.0, 41.0, 51.0);
        let id = "task-1".to_owned();
        layout.push_clipped(card, card, Hit::Open(id.clone()));
        layout.push_clipped(check, card, Hit::Check(id.clone()));

        assert_eq!(layout.hit(20.0, 35.0), Some(Hit::Check(id)));
        assert_eq!(layout.hit(80.0, 35.0), Some(Hit::Open("task-1".to_owned())));
    }

    #[test]
    fn wish_goal_cards_open_goals_without_exposing_child_task_hits() {
        let mut data = AgendaData::default();
        data.wishes.push(core::Wish {
            id: "wish-1".to_owned(),
            title: "更多户外时间".to_owned(),
            ..core::Wish::default()
        });
        data.goals.push(core::Goal {
            id: "goal-1".to_owned(),
            title: "每周徒步".to_owned(),
            wish_id: Some("wish-1".to_owned()),
            status: core::GoalStatus::Active,
            ..core::Goal::default()
        });
        data.tasks.push(core::Task {
            id: "task-1".to_owned(),
            title: "规划路线".to_owned(),
            goal_id: Some("goal-1".to_owned()),
            ..core::Task::default()
        });

        let mut state = State::default();
        state.completed_only = false;
        let mut list = DrawList::default();
        let mut layout = Layout::default();
        paint_wishes(
            &mut list,
            Rect::new(0.0, 0.0, 1000.0, 700.0),
            &state,
            &data,
            &mut layout,
            &theme::configured_palette(false),
        );

        assert!(layout
            .entries
            .iter()
            .any(|(_, hit)| hit == &Hit::Open("wish-1".to_owned())));
        assert!(layout
            .entries
            .iter()
            .any(|(_, hit)| hit == &Hit::Open("goal-1".to_owned())));
        assert!(!layout
            .entries
            .iter()
            .any(|(_, hit)| matches!(hit, Hit::Check(_))));
        assert!(!layout
            .entries
            .iter()
            .any(|(_, hit)| hit == &Hit::Open("task-1".to_owned())));
    }

    #[test]
    fn completion_filters_keep_palette_slots_from_original_data_order() {
        let mut data = AgendaData::default();
        data.goals = vec![
            core::Goal {
                id: "goal-open".to_owned(),
                status: core::GoalStatus::Active,
                ..core::Goal::default()
            },
            core::Goal {
                id: "goal-done".to_owned(),
                status: core::GoalStatus::Achieved,
                ..core::Goal::default()
            },
        ];
        data.wishes = vec![
            core::Wish {
                id: "wish-open".to_owned(),
                status: core::WishStatus::Open,
                ..core::Wish::default()
            },
            core::Wish {
                id: "wish-done".to_owned(),
                status: core::WishStatus::Realized,
                ..core::Wish::default()
            },
        ];

        assert_eq!(indexed_goals(&data, false)[0].0, 0);
        assert_eq!(indexed_goals(&data, true)[0].0, 1);
        assert_eq!(indexed_wishes(&data, false)[0].0, 0);
        assert_eq!(indexed_wishes(&data, true)[0].0, 1);
    }

    #[test]
    fn old_goals_use_creation_date_instead_of_a_fake_start_date() {
        let goal = core::Goal {
            created_at: "2026-10-01T09:30".to_owned(),
            target_date: None,
            ..core::Goal::default()
        };
        assert_eq!(
            goal_period(&goal, NaiveDate::from_ymd_opt(2026, 10, 6).unwrap()),
            "创建于 2026-10-01 · 未设截止"
        );
    }

    #[test]
    fn daily_life_goal_child_uses_clock_label_without_completion_stats_or_check_hit() {
        let (list, layout) = routine_child_view(core::ScheduleType::DailyLife);
        let text: Vec<&str> = list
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

        assert!(text.contains(&"日常作息"));
        assert!(text.iter().any(|label| label.contains("晨间散步")));
        assert!(!text.iter().any(|label| label.contains("近14天完成")));
        assert!(icons.contains(&Icon::CLOCK));
        assert!(!icons.contains(&Icon::REPEAT));
        assert!(layout
            .entries
            .iter()
            .any(|(_, hit)| hit == &Hit::Open("routine-1".to_owned())));
        assert!(!layout
            .entries
            .iter()
            .any(|(_, hit)| matches!(hit, Hit::Check(_))));
    }

    #[test]
    fn standard_goal_routine_keeps_repeat_icon_and_recent_completion_count() {
        let (list, _) = routine_child_view(core::ScheduleType::Standard);
        let text: Vec<&str> = list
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

        assert!(text.iter().any(|label| label.contains("近14天完成")));
        assert!(icons.contains(&Icon::REPEAT));
    }
}
