//! 清单类视图：待办河流、待确认、重复安排、项目、回收站、操作记录和搜索。

use super::day::paint_todo_card;
use super::visual;
use super::*;

/// 可滚动清单的公共骨架。
struct Scroll {
    view: Rect,
    y: f32,
    scroll: f32,
}

impl Scroll {
    fn begin(list: &mut DrawList, area: Rect, st: &State) -> Self {
        let view = Rect::new(area.left, area.top, area.right, area.bottom);
        list.push_clip(view);
        Self {
            view,
            y: view.top + 12.0 - st.scroll,
            scroll: st.scroll,
        }
    }

    fn left(&self) -> f32 {
        self.view.left + 24.0
    }

    fn right(&self) -> f32 {
        (self.view.right - 24.0).min(self.view.left + 24.0 + 860.0)
    }

    fn visible(&self, h: f32) -> bool {
        self.y + h >= self.view.top && self.y <= self.view.bottom
    }

    fn end(self, list: &mut DrawList, lay: &mut Layout) {
        list.pop_clip();
        lay.viewport = self.view;
        lay.content_height = self.y + self.scroll - self.view.top + 24.0;
    }
}

fn heading(list: &mut DrawList, s: &mut Scroll, title: &str, color: u32) {
    list.text(
        Rect::new(s.left(), s.y + 8.0, s.right(), s.y + 28.0),
        title.to_owned(),
        TextStyle::Caption,
        color,
    );
    s.y += 32.0;
}

/// 一行：图标 + 标题 + 元信息，整行可点。
#[allow(clippy::too_many_arguments)]
fn row(
    list: &mut DrawList,
    lay: &mut Layout,
    s: &mut Scroll,
    icon: Icon,
    color: u32,
    title: &str,
    meta: &str,
    hit: Hit,
    indent: f32,
    p: &Palette,
) -> Rect {
    let h = if meta.is_empty() { 34.0 } else { 46.0 }
        + crate::ui::settings_values::number("schedule.listExtraSpacing", 0.0);
    let r = Rect::new(s.left() + indent, s.y, s.right(), s.y + h - 4.0);
    if let Hit::Open(id) = &hit {
        lay.record_bounds.push((id.clone(), r));
    }
    if s.visible(h) {
        list.rounded_rect(r, 8.0, p.surface_muted);
        list.icon_centered(
            Rect::new(r.left + 8.0, r.top, r.left + 30.0, r.top + 30.0),
            icon,
            14.0,
            color,
        );
        list.text_aligned(
            Rect::new(r.left + 36.0, r.top + 4.0, r.right - 8.0, r.top + 26.0),
            text::ellipsize(title, TextStyle::Small, r.width() - 48.0),
            TextStyle::Small,
            p.foreground,
            Align::Leading,
        );
        if !meta.is_empty() {
            list.text_aligned(
                Rect::new(r.left + 36.0, r.top + 22.0, r.right - 8.0, r.bottom - 2.0),
                text::ellipsize(meta, TextStyle::Tiny, r.width() - 48.0),
                TextStyle::Tiny,
                p.muted,
                Align::Leading,
            );
        }
        lay.push_clipped(r, s.view, hit);
    }
    s.y += h;
    r
}

fn small_button(
    list: &mut DrawList,
    lay: &mut Layout,
    clip: Rect,
    right: f32,
    top: f32,
    label: &str,
    style: Btn,
    hit: Hit,
    p: &Palette,
) -> f32 {
    let w = button_width(label, None);
    let r = Rect::new(right - w, top, right, top + 26.0);
    if r.bottom > clip.top && r.top < clip.bottom {
        button(list, lay, r, label, None, style, hit.clone(), p);
        // 重新按裁剪区登记，避免滚出去的按钮还能点。
        lay.entries.pop();
        lay.push_clipped(r, clip, hit);
    }
    right - w - 6.0
}

// ---------- 待办河流 ----------

#[allow(clippy::type_complexity)]
fn river_groups(
    data: &AgendaData,
    now: NaiveDateTime,
) -> (
    Vec<(NaiveDate, Vec<String>)>,
    Vec<String>,
    Vec<query::RoutineInterruption>,
) {
    let (mut dated, undated) = query::deadline_river(data, now);
    for (date, ids) in &mut dated {
        ids.retain(|id| {
            let historical = *date < now.date()
                && data
                    .task(id)
                    .is_some_and(|task| task.routine_id.is_some() && query::is_overdue(task, now));
            !historical
        });
    }
    dated.retain(|(_, ids)| !ids.is_empty());
    let interruptions = query::routine_interruptions(data, now.date(), now);
    (dated, undated, interruptions)
}

pub fn paint_river(
    list: &mut DrawList,
    area: Rect,
    st: &State,
    data: &AgendaData,
    lay: &mut Layout,
    p: &Palette,
) {
    let c = visual::colors(p);
    let (groups, undated, repeating_overdue) = river_groups(data, st.now);
    let mut s = Scroll::begin(list, area, st);
    let today = st.today();
    if groups.is_empty() && undated.is_empty() && repeating_overdue.is_empty() && !st.show_done {
        empty_state(
            list,
            area,
            tr("ui.agenda.lists.river.empty.title"),
            tr("ui.agenda.lists.river.empty.hint"),
            p,
        );
    }
    let rail_x = s.left() + 64.0;
    if !repeating_overdue.is_empty() {
        heading(
            list,
            &mut s,
            &msg(
                "ui.agenda.todo.group.count",
                &[
                    (
                        "label",
                        tr("ui.agenda.experience.todo.repeating_overdue").to_owned(),
                    ),
                    ("count", repeating_overdue.len().to_string()),
                ],
            ),
            c.routine,
        );
        for info in &repeating_overdue {
            let rect = Rect::new(rail_x + 16.0, s.y, s.right(), s.y + 48.0);
            lay.record_bounds
                .push((info.representative_task_id.clone(), rect));
            if s.visible(54.0) {
                day::paint_habit_interruption_card(list, lay, s.view, rect, info, st, &c, p);
            }
            s.y += 54.0;
        }
        s.y += 10.0;
    }
    for (date, ids) in &groups {
        let past_date = *date < today;
        let hard_overdue = past_date
            && ids
                .iter()
                .any(|id| data.task(id).is_some_and(|t| query::is_overdue(t, st.now)));
        let color = if hard_overdue {
            c.danger
        } else if past_date || *date == today {
            c.warning
        } else {
            p.muted
        };
        let label = at::relative_date_label(*date, today);
        let group_top = s.y;
        list.text_aligned(
            Rect::new(s.left(), s.y + 2.0, rail_x - 12.0, s.y + 22.0),
            label,
            TextStyle::Small,
            color,
            Align::Trailing,
        );
        if hard_overdue {
            list.text_aligned(
                Rect::new(s.left(), s.y + 20.0, rail_x - 12.0, s.y + 36.0),
                msg(
                    "ui.agenda.lists.days_overdue",
                    &[("count", (today - *date).num_days().to_string())],
                ),
                TextStyle::Tiny,
                c.danger,
                Align::Trailing,
            );
        } else if past_date {
            list.text_aligned(
                Rect::new(s.left(), s.y + 20.0, rail_x - 12.0, s.y + 36.0),
                tr("ui.agenda.experience.todo.planned_carryover"),
                TextStyle::Tiny,
                c.warning,
                Align::Trailing,
            );
        } else {
            list.text_aligned(
                Rect::new(s.left(), s.y + 20.0, rail_x - 12.0, s.y + 36.0),
                at::weekday_label(*date),
                TextStyle::Tiny,
                p.muted,
                Align::Trailing,
            );
        }
        list.rounded_rect(
            Rect::new(rail_x - 4.0, s.y + 8.0, rail_x + 4.0, s.y + 16.0),
            4.0,
            color,
        );
        for id in ids {
            let Some(task) = data.task(id) else { continue };
            let r = Rect::new(rail_x + 16.0, s.y, s.right(), s.y + 48.0);
            lay.record_bounds.push((task.id.clone(), r));
            if s.visible(54.0) {
                paint_todo_card(list, lay, s.view, r, task, data, st, &c, p);
            }
            s.y += 54.0;
        }
        list.vline(rail_x, group_top + 18.0, s.y + 6.0, p.border);
        s.y += 10.0;
    }
    if !undated.is_empty() {
        heading(
            list,
            &mut s,
            &msg(
                "ui.agenda.lists.river.undated",
                &[("count", undated.len().to_string())],
            ),
            p.muted,
        );
        for id in &undated {
            let Some(task) = data.task(id) else { continue };
            let r = Rect::new(rail_x + 16.0, s.y, s.right(), s.y + 48.0);
            lay.record_bounds.push((task.id.clone(), r));
            if s.visible(54.0) {
                paint_todo_card(list, lay, s.view, r, task, data, st, &c, p);
            }
            s.y += 54.0;
        }
    }
    if st.show_done {
        let mut done: Vec<&core::Task> = data
            .tasks
            .iter()
            .filter(|t| query::is_visible_task(t) && !t.status.is_open())
            .collect();
        done.sort_by(|a, b| {
            b.completed_at
                .as_deref()
                .unwrap_or(&b.updated_at)
                .cmp(a.completed_at.as_deref().unwrap_or(&a.updated_at))
        });
        if !done.is_empty() {
            heading(
                list,
                &mut s,
                &msg(
                    "ui.agenda.experience.todo.processed",
                    &[("count", done.len().to_string())],
                ),
                c.success,
            );
            for task in done {
                let r = Rect::new(rail_x + 16.0, s.y, s.right(), s.y + 48.0);
                lay.record_bounds.push((task.id.clone(), r));
                if s.visible(54.0) {
                    paint_todo_card(list, lay, s.view, r, task, data, st, &c, p);
                }
                s.y += 54.0;
            }
        }
    }
    s.end(list, lay);
}

// ---------- 待确认 ----------

pub fn paint_confirm(
    list: &mut DrawList,
    area: Rect,
    st: &State,
    data: &AgendaData,
    lay: &mut Layout,
    p: &Palette,
) {
    let c = visual::colors(p);
    let queue = query::confirm_queue(data, st.now);
    if queue.is_empty() {
        empty_state(list, area, tr("ui.agenda.lists.confirm.empty.title"), "", p);
        lay.viewport = area;
        lay.content_height = 0.0;
        return;
    }
    let mut s = Scroll::begin(list, area, st);
    list.text(
        Rect::new(s.left(), s.y, s.right(), s.y + 22.0),
        tr("ui.agenda.lists.confirm.intro"),
        TextStyle::Small,
        p.muted,
    );
    s.y += 32.0;
    for slot in queue
        .iter()
        .filter(|slot| slot.schedule_type.tracks_completion())
    {
        let h = 64.0;
        let r = Rect::new(s.left(), s.y, s.right(), s.y + h - 8.0);
        if s.visible(h) {
            let color = visual::slot_color(data, slot, &c);
            list.rounded_rect(r, 8.0, p.surface_muted);
            list.rounded_rect(
                Rect::new(r.left, r.top + 8.0, r.left + 3.0, r.bottom - 8.0),
                1.5,
                color,
            );
            lay.push_clipped(r, s.view, Hit::Open(slot.key.clone()));
            let mut title = slot.title.clone();
            if slot.task_deleted {
                title = msg("ui.agenda.day.deleted_task_title", &[("title", title)]);
            }
            let when = format!(
                "{} {}–{} · {}",
                at::relative_date_label(slot.start.date(), st.today()),
                at::hm(slot.start.time()),
                at::hm(slot.end.time()),
                at::duration_label(slot.minutes())
            );
            let kind = if slot.routine_id.is_some() {
                tr("ui.agenda.kind.routine")
            } else if slot.task_id.is_some() {
                tr("ui.agenda.kind.task_block")
            } else {
                tr("ui.agenda.kind.entry")
            };
            let buttons_w = 320.0;
            list.text_aligned(
                Rect::new(
                    r.left + 14.0,
                    r.top + 6.0,
                    r.right - buttons_w,
                    r.top + 28.0,
                ),
                text::ellipsize(&title, TextStyle::Label, r.width() - buttons_w - 20.0),
                TextStyle::Label,
                p.foreground,
                Align::Leading,
            );
            list.text_aligned(
                Rect::new(
                    r.left + 14.0,
                    r.top + 28.0,
                    r.right - buttons_w,
                    r.bottom - 4.0,
                ),
                format!("{kind} · {when}"),
                TextStyle::Caption,
                p.muted,
                Align::Leading,
            );
            let top = r.top + (r.height() - 26.0) / 2.0;
            let mut x = r.right - 10.0;
            x = small_button(
                list,
                lay,
                s.view,
                x,
                top,
                tr("ui.agenda.lists.confirm.skip"),
                Btn::Ghost,
                Hit::Confirm(slot.key.clone(), EntryStatus::Skipped),
                p,
            );
            x = small_button(
                list,
                lay,
                s.view,
                x,
                top,
                tr("ui.agenda.lists.confirm.done"),
                Btn::Primary,
                Hit::Confirm(slot.key.clone(), EntryStatus::Done),
                p,
            );
            if slot.task_id.is_some() && slot.task_status.is_some_and(|t| t.is_open()) {
                small_button(
                    list,
                    lay,
                    s.view,
                    x,
                    top,
                    tr("ui.agenda.lists.confirm.done_and_complete_task"),
                    Btn::Ghost,
                    Hit::ConfirmAndComplete(slot.key.clone()),
                    p,
                );
            }
        }
        s.y += h;
    }
    s.end(list, lay);
}

fn live<T>(deleted: &Option<String>, archived: &Option<String>, _t: &T) -> bool {
    deleted.is_none() && archived.is_none()
}

// ---------- 重复安排 ----------

pub fn paint_routines(
    list: &mut DrawList,
    area: Rect,
    st: &State,
    data: &AgendaData,
    lay: &mut Layout,
    p: &Palette,
) {
    let c = visual::colors(p);
    let routines: Vec<&core::Routine> = data
        .routines
        .iter()
        .filter(|r| live(&r.deleted_at, &r.archived_at, r))
        .collect();
    if routines.is_empty() {
        empty_state(
            list,
            area,
            tr("ui.agenda.lists.routines.empty.title"),
            tr("ui.agenda.lists.routines.empty.hint"),
            p,
        );
        lay.viewport = area;
        return;
    }
    let mut s = Scroll::begin(list, area, st);
    for routine in routines {
        let h = 92.0;
        let r = Rect::new(s.left(), s.y, s.right(), s.y + h - 10.0);
        if s.visible(h) {
            let active = routine.status == core::RoutineStatus::Active;
            let tracks_completion = routine.schedule_type.tracks_completion();
            let color = routine
                .color
                .as_deref()
                .and_then(visual::parse_color)
                .unwrap_or(c.routine);
            list.rounded_rect(r, 10.0, p.surface_muted);
            lay.push_clipped(r, s.view, Hit::Open(routine.id.clone()));
            list.icon_centered(
                Rect::new(r.left + 10.0, r.top + 8.0, r.left + 32.0, r.top + 32.0),
                if tracks_completion {
                    Icon::REPEAT
                } else {
                    Icon::CLOCK
                },
                15.0,
                if active && tracks_completion {
                    color
                } else {
                    p.muted
                },
            );
            list.text_aligned(
                Rect::new(r.left + 40.0, r.top + 8.0, r.right - 120.0, r.top + 32.0),
                text::ellipsize(&routine.title, TextStyle::Label, r.width() - 170.0),
                TextStyle::Label,
                if active { p.foreground } else { p.muted },
                Align::Leading,
            );
            let mut when = core::recur::describe(&routine.rule);
            match &routine.time {
                Some(t) => when.push_str(&format!(" {t}")),
                None => when.push_str(&format!(" · {}", tr("ui.agenda.day.all_day"))),
            }
            if routine.duration_minutes > 0 {
                when.push_str(&format!(
                    " · {}",
                    at::duration_label(routine.duration_minutes as i64)
                ));
            }
            if let Some(goal) = routine.goal_id.as_deref() {
                when.push_str(&msg(
                    "ui.agenda.todo.for_goal",
                    &[("goal", data.title_of(goal).unwrap_or_default())],
                ));
            }
            list.text_aligned(
                Rect::new(r.left + 40.0, r.top + 30.0, r.right - 120.0, r.top + 50.0),
                text::ellipsize(&when, TextStyle::Caption, r.width() - 170.0),
                TextStyle::Caption,
                p.muted,
                Align::Leading,
            );
            if tracks_completion {
                let stats = query::routine_stats(data, routine, st.today());
                let mut x = r.left + 40.0;
                for (_, status) in &stats.recent {
                    let dot = Rect::new(x, r.top + 58.0, x + 12.0, r.top + 70.0);
                    let fill = match status {
                        Some(EntryStatus::Done) => color,
                        Some(EntryStatus::Skipped) => theme::mix(c.danger, p.surface, 0.5),
                        Some(_) => p.border,
                        None => p.background,
                    };
                    list.rounded_rect(dot, 3.0, fill);
                    if status.is_none() {
                        list.rounded_border(dot, 3.0, p.border);
                    }
                    x += 15.0;
                }
                list.text_aligned(
                    Rect::new(x + 8.0, r.top + 54.0, r.right - 120.0, r.top + 74.0),
                    msg(
                        "ui.agenda.lists.routines.streak",
                        &[
                            ("streak", stats.streak.to_string()),
                            ("done", stats.done_30.to_string()),
                            ("expected", stats.expected_30.to_string()),
                        ],
                    ),
                    TextStyle::Tiny,
                    p.muted,
                    Align::Leading,
                );
            } else {
                visual::daily_life_marker(
                    list,
                    Rect::new(r.left + 40.0, r.top + 54.0, r.right - 120.0, r.top + 74.0),
                    p,
                );
            }
            let label = if active {
                tr("ui.agenda.lists.routines.pause")
            } else {
                tr("ui.agenda.lists.routines.resume")
            };
            small_button(
                list,
                lay,
                s.view,
                r.right - 12.0,
                r.top + 10.0,
                label,
                Btn::Ghost,
                Hit::RoutineToggle(routine.id.clone()),
                p,
            );
        }
        s.y += h;
    }
    s.end(list, lay);
}

// ---------- 项目 ----------

pub fn paint_projects(
    list: &mut DrawList,
    area: Rect,
    st: &State,
    data: &AgendaData,
    lay: &mut Layout,
    p: &Palette,
) {
    let c = visual::colors(p);
    let projects: Vec<&core::Project> = data
        .projects
        .iter()
        .filter(|x| live(&x.deleted_at, &x.archived_at, x))
        .collect();
    if projects.is_empty() {
        empty_state(
            list,
            area,
            tr("ui.agenda.lists.projects.empty.title"),
            tr("ui.agenda.lists.projects.empty.hint"),
            p,
        );
        lay.viewport = area;
        return;
    }
    let mut s = Scroll::begin(list, area, st);
    let upcoming_slots =
        query::slots_between(data, st.today(), at::add_days(st.today(), 29), st.now);
    let width = (s.right() - s.left()).max(0.0);
    let columns: usize = if width >= 720.0 { 2 } else { 1 };
    let gap_x = 12.0;
    let gap_y = 10.0;
    let card_h = 132.0;
    let card_w = ((width - gap_x * columns.saturating_sub(1) as f32) / columns as f32).max(0.0);
    let accents = [c.entry, c.goal, c.task, c.wish, c.routine];
    for (index, project) in projects.iter().enumerate() {
        let open_tasks = data
            .tasks
            .iter()
            .filter(|task| {
                query::is_actionable_task(task, st.now)
                    && task.project_id.as_deref() == Some(project.id.as_str())
            })
            .count();
        let upcoming = upcoming_slots
            .iter()
            .filter(|slot| {
                slot.status == EntryStatus::Planned
                    && slot.start >= st.now
                    && slot.project_id.as_deref() == Some(project.id.as_str())
            })
            .count();
        let goals = data
            .goals
            .iter()
            .filter(|goal| {
                goal.deleted_at.is_none()
                    && goal.archived_at.is_none()
                    && goal.status == core::GoalStatus::Active
                    && goal.project_id.as_deref() == Some(project.id.as_str())
            })
            .count();
        let accent = project
            .color
            .as_deref()
            .and_then(visual::parse_color)
            .unwrap_or(accents[index % accents.len()]);
        let row_index = index / columns;
        let column_index = index % columns;
        let left = s.left() + column_index as f32 * (card_w + gap_x);
        let top = s.y + row_index as f32 * (card_h + gap_y);
        let target = Rect::new(left, top, left + card_w, top + card_h);
        lay.record_bounds.push((project.id.clone(), target));
        let hit = Hit::Open(project.id.clone());
        let hovered = lay.hovered.as_ref() == Some(&hit);
        let pressed = hovered && lay.pressed.as_ref() == Some(&hit);
        let painted = if pressed {
            Rect::new(
                target.left + 0.75,
                target.top + 1.0,
                target.right - 0.75,
                target.bottom,
            )
        } else {
            target
        };
        if target.bottom >= s.view.top && target.top <= s.view.bottom {
            let tint = if pressed {
                0.20
            } else if hovered {
                0.14
            } else {
                0.085
            };
            list.rounded_rect(painted, 9.0, theme::mix(accent, p.surface, tint));
            list.rounded_border(
                painted,
                9.0,
                theme::mix(accent, p.border, if hovered { 0.5 } else { 0.28 }),
            );
            list.icon_centered(
                Rect::new(
                    painted.left + 10.0,
                    painted.top + 7.0,
                    painted.left + 32.0,
                    painted.top + 29.0,
                ),
                Icon::FOLDER_KANBAN,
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
                    &project.name,
                    TextStyle::Small,
                    (painted.width() - 84.0).max(0.0),
                ),
                TextStyle::Small,
                p.foreground,
                Align::Leading,
            );
            let note = if project.note.trim().is_empty() {
                project.status.label()
            } else {
                project.note.trim()
            };
            list.text_aligned(
                Rect::new(
                    painted.left + 12.0,
                    painted.top + 31.0,
                    painted.right - 12.0,
                    painted.top + 48.0,
                ),
                text::ellipsize(note, TextStyle::Tiny, (painted.width() - 24.0).max(0.0)),
                TextStyle::Tiny,
                p.muted,
                Align::Leading,
            );

            let metric_gap = 8.0;
            let metric_left = painted.left + 12.0;
            let metric_width = ((painted.width() - 24.0 - metric_gap * 2.0) / 3.0).max(0.0);
            let metrics = [
                (open_tasks, "ui.agenda.lists.projects.open_tasks"),
                (upcoming, "ui.agenda.lists.projects.upcoming"),
                (goals, "ui.agenda.lists.projects.active_goals"),
            ];
            for (metric_index, (value, label)) in metrics.iter().enumerate() {
                let metric_x = metric_left + metric_index as f32 * (metric_width + metric_gap);
                list.text_aligned(
                    Rect::new(
                        metric_x,
                        painted.top + 61.0,
                        metric_x + metric_width,
                        painted.top + 84.0,
                    ),
                    value.to_string(),
                    TextStyle::Label,
                    p.foreground,
                    Align::Leading,
                );
                list.text_aligned(
                    Rect::new(
                        metric_x,
                        painted.top + 86.0,
                        metric_x + metric_width,
                        painted.top + 103.0,
                    ),
                    tr(label),
                    TextStyle::Tiny,
                    p.muted,
                    Align::Leading,
                );
            }
            list.rounded_rect(
                Rect::new(
                    painted.left + 12.0,
                    painted.bottom - 12.0,
                    painted.right - 12.0,
                    painted.bottom - 9.0,
                ),
                1.5,
                theme::mix(accent, p.border, 0.5),
            );
            lay.push_clipped(target, s.view, hit);
        }
    }
    let rows = projects.len().div_ceil(columns);
    s.y += rows as f32 * (card_h + gap_y) - gap_y;
    s.end(list, lay);
}

// ---------- 回收站 ----------

pub fn paint_trash(
    list: &mut DrawList,
    area: Rect,
    st: &State,
    data: &AgendaData,
    lay: &mut Layout,
    p: &Palette,
) {
    let c = visual::colors(p);
    let items = query::trash(data);
    let archived: Vec<(Kind, String, String)> = archived_items(data);
    if items.is_empty() && archived.is_empty() {
        empty_state(
            list,
            area,
            tr("ui.agenda.lists.trash.empty.title"),
            tr("ui.agenda.lists.trash.empty.hint"),
            p,
        );
        lay.viewport = area;
        return;
    }
    let mut s = Scroll::begin(list, area, st);
    if !items.is_empty() {
        heading(
            list,
            &mut s,
            &msg(
                "ui.agenda.lists.trash.deleted",
                &[("count", items.len().to_string())],
            ),
            p.muted,
        );
    }
    for (kind, id, title, deleted_at) in &items {
        let meta = msg(
            "ui.agenda.lists.trash.deleted_meta",
            &[
                ("kind", kind.label().to_owned()),
                ("date", deleted_at.replace('T', " ")),
            ],
        );
        let r = row(
            list,
            lay,
            &mut s,
            visual::kind_icon(*kind),
            visual::kind_color(&c, *kind),
            title,
            &meta,
            Hit::Blank,
            0.0,
            p,
        );
        lay.record_bounds.push((id.clone(), r));
        let top = r.top + (r.height() - 26.0) / 2.0;
        let x = small_button(
            list,
            lay,
            s.view,
            r.right - 8.0,
            top,
            tr("ui.agenda.lists.trash.delete_permanently"),
            Btn::Danger,
            Hit::Purge(id.clone()),
            p,
        );
        small_button(
            list,
            lay,
            s.view,
            x,
            top,
            tr("ui.agenda.lists.trash.restore"),
            Btn::Ghost,
            Hit::Restore(id.clone()),
            p,
        );
    }
    if !archived.is_empty() {
        heading(
            list,
            &mut s,
            &msg(
                "ui.agenda.lists.trash.archived",
                &[("count", archived.len().to_string())],
            ),
            p.muted,
        );
        for (kind, id, title) in &archived {
            row(
                list,
                lay,
                &mut s,
                visual::kind_icon(*kind),
                visual::kind_color(&c, *kind),
                title,
                kind.label(),
                Hit::Open(id.clone()),
                0.0,
                p,
            );
        }
    }
    s.end(list, lay);
}

fn archived_items(data: &AgendaData) -> Vec<(Kind, String, String)> {
    let mut out = Vec::new();
    for w in data
        .wishes
        .iter()
        .filter(|x| x.deleted_at.is_none() && x.archived_at.is_some())
    {
        out.push((Kind::Wish, w.id.clone(), w.title.clone()));
    }
    for g in data
        .goals
        .iter()
        .filter(|x| x.deleted_at.is_none() && x.archived_at.is_some())
    {
        out.push((Kind::Goal, g.id.clone(), g.title.clone()));
    }
    for t in data
        .tasks
        .iter()
        .filter(|x| x.deleted_at.is_none() && x.archived_at.is_some())
    {
        out.push((Kind::Task, t.id.clone(), t.title.clone()));
    }
    for r in data
        .routines
        .iter()
        .filter(|x| x.deleted_at.is_none() && x.archived_at.is_some())
    {
        out.push((Kind::Routine, r.id.clone(), r.title.clone()));
    }
    for x in data
        .projects
        .iter()
        .filter(|x| x.deleted_at.is_none() && x.archived_at.is_some())
    {
        out.push((Kind::Project, x.id.clone(), x.name.clone()));
    }
    for c in data
        .countdowns
        .iter()
        .filter(|x| x.deleted_at.is_none() && x.archived_at.is_some())
    {
        out.push((Kind::Countdown, c.id.clone(), c.title.clone()));
    }
    out
}

// ---------- 操作记录 ----------

pub fn paint_history(list: &mut DrawList, area: Rect, st: &State, lay: &mut Layout, p: &Palette) {
    if st.history.is_empty() {
        empty_state(
            list,
            area,
            tr("ui.agenda.lists.history.empty.title"),
            tr("ui.agenda.lists.history.empty.hint"),
            p,
        );
        lay.viewport = area;
        return;
    }
    let mut s = Scroll::begin(list, area, st);
    for entry in &st.history {
        let h = 28.0 + entry.lines.len().min(6) as f32 * 20.0 + 10.0;
        if s.visible(h) {
            list.text(
                Rect::new(s.left(), s.y + 4.0, s.right(), s.y + 24.0),
                format!(
                    "{} · {}",
                    mochi_core::text_util::truncate_chars(&entry.at.replace('T', " "), 16)
                        .to_owned(),
                    entry.source.label()
                ),
                TextStyle::Caption,
                p.muted,
            );
            let mut y = s.y + 26.0;
            for line in entry.lines.iter().take(6) {
                list.text(
                    Rect::new(s.left() + 14.0, y, s.right(), y + 20.0),
                    text::ellipsize(line, TextStyle::Small, s.right() - s.left() - 14.0),
                    TextStyle::Small,
                    p.foreground,
                );
                y += 20.0;
            }
            if entry.lines.len() > 6 {
                list.text(
                    Rect::new(s.left() + 14.0, y, s.right(), y + 18.0),
                    msg(
                        "ui.agenda.lists.history.more",
                        &[("count", entry.lines.len().to_string())],
                    ),
                    TextStyle::Tiny,
                    p.muted,
                );
            }
        }
        s.y += h;
    }
    s.end(list, lay);
}

// ---------- 搜索 ----------

pub fn paint_search(
    list: &mut DrawList,
    area: Rect,
    st: &State,
    data: &AgendaData,
    lay: &mut Layout,
    p: &Palette,
) {
    let c = visual::colors(p);
    let results = query::search(data, st.query.text(), true);
    let mut s = Scroll::begin(list, area, st);
    heading(
        list,
        &mut s,
        &msg(
            "ui.agenda.lists.search.heading",
            &[
                ("query", st.query.text().trim().to_owned()),
                ("count", results.len().to_string()),
            ],
        ),
        p.muted,
    );
    if results.is_empty() {
        list.text(
            Rect::new(s.left(), s.y, s.right(), s.y + 22.0),
            tr("ui.agenda.lists.search.empty"),
            TextStyle::Small,
            p.muted,
        );
        s.y += 30.0;
    }
    for (kind, id, title) in &results {
        let chain: Vec<String> = query::why_chain(data, id)
            .into_iter()
            .map(|n| n.title)
            .collect();
        let mut meta = kind.label().to_owned();
        if !chain.is_empty() {
            meta.push_str(" · ");
            meta.push_str(&chain.join(" › "));
        }
        if let Some(entry) = data.entry(id) {
            meta.push_str(&format!(" · {}", entry.start.replace('T', " ")));
        } else if let Some(cd) = data.countdown(id) {
            if let Some(summary) = core::countdown::evaluate(cd, st.today()) {
                meta.push_str(&format!(
                    " · {} · {}",
                    at::date_key(summary.effective_date),
                    countdown::status_phrase(&summary)
                ));
            }
        }
        row(
            list,
            lay,
            &mut s,
            visual::kind_icon(*kind),
            visual::kind_color(&c, *kind),
            title,
            &meta,
            Hit::Open(id.clone()),
            0.0,
            p,
        );
    }
    s.end(list, lay);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::draw::DrawCmd;

    fn routine_view(schedule_type: core::ScheduleType) -> (DrawList, Layout) {
        let data = AgendaData {
            routines: vec![core::Routine {
                id: "routine-1".to_owned(),
                title: "晨间散步".to_owned(),
                schedule_type,
                rule: "FREQ=DAILY".to_owned(),
                start_date: "2026-10-01".to_owned(),
                time: Some("07:30".to_owned()),
                duration_minutes: 25,
                ..core::Routine::default()
            }],
            ..AgendaData::default()
        };
        let state = State::default();
        let mut list = DrawList::default();
        let mut layout = Layout::default();
        paint_routines(
            &mut list,
            Rect::new(0.0, 0.0, 960.0, 640.0),
            &state,
            &data,
            &mut layout,
            &theme::configured_palette(false),
        );
        (list, layout)
    }

    fn project_view(width: f32) -> (DrawList, Layout) {
        let data = AgendaData {
            projects: vec![
                core::Project {
                    id: "project-1".to_owned(),
                    name: "课程资料库".to_owned(),
                    note: "整理课程阅读与笔记".to_owned(),
                    color: Some("#4763D1".to_owned()),
                    ..core::Project::default()
                },
                core::Project {
                    id: "project-2".to_owned(),
                    name: "个人计划".to_owned(),
                    ..core::Project::default()
                },
            ],
            tasks: vec![
                core::Task {
                    id: "open-task".to_owned(),
                    title: "复习资料".to_owned(),
                    project_id: Some("project-1".to_owned()),
                    ..core::Task::default()
                },
                core::Task {
                    id: "done-task".to_owned(),
                    title: "已完成事项".to_owned(),
                    project_id: Some("project-1".to_owned()),
                    status: TaskStatus::Done,
                    ..core::Task::default()
                },
            ],
            entries: vec![core::Entry {
                id: "future-entry".to_owned(),
                title: "课程复习".to_owned(),
                project_id: Some("project-1".to_owned()),
                start: "2026-10-09T09:00".to_owned(),
                end: "2026-10-09T10:00".to_owned(),
                ..core::Entry::default()
            }],
            goals: vec![core::Goal {
                id: "active-goal".to_owned(),
                title: "掌握课程".to_owned(),
                project_id: Some("project-1".to_owned()),
                ..core::Goal::default()
            }],
            ..AgendaData::default()
        };
        let date = NaiveDate::from_ymd_opt(2026, 10, 8).expect("fixed test date");
        let mut state = State::default();
        state.view = View::Projects;
        state.date = date;
        state.now = date.and_hms_opt(8, 0, 0).expect("fixed test time");
        let mut list = DrawList::default();
        let mut layout = Layout::default();
        paint_projects(
            &mut list,
            Rect::new(0.0, 0.0, width, 520.0),
            &state,
            &data,
            &mut layout,
            &theme::configured_palette(false),
        );
        (list, layout)
    }

    #[test]
    fn daily_life_routine_uses_clock_label_without_completion_heat_or_streak() {
        let (list, layout) = routine_view(core::ScheduleType::DailyLife);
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
        assert!(!text.iter().any(|label| label.contains("近 30 天")));
        assert!(!text.iter().any(|label| label.contains("连续")));
        assert!(icons.contains(&Icon::CLOCK));
        assert!(!icons.contains(&Icon::REPEAT));
        assert!(layout
            .entries
            .iter()
            .any(|(_, hit)| hit == &Hit::Open("routine-1".to_owned())));
        assert!(!layout
            .entries
            .iter()
            .any(|(_, hit)| matches!(hit, Hit::Confirm(_, _) | Hit::Check(_))));
    }

    #[test]
    fn standard_routine_keeps_its_repeat_icon_and_completion_streak() {
        let (list, _) = routine_view(core::ScheduleType::Standard);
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

        assert!(text.iter().any(|label| label.contains("近 30 天")));
        assert!(icons.contains(&Icon::REPEAT));
    }

    #[test]
    fn project_cards_are_colored_clickable_and_show_meaningful_counters() {
        let (list, layout) = project_view(1_000.0);
        let project = Hit::Open("project-1".to_owned());
        let card = layout
            .entries
            .iter()
            .find_map(|(rect, hit)| (hit == &project).then_some(*rect))
            .expect("project card hit region");
        assert_eq!(
            layout.hit(
                (card.left + card.right) / 2.0,
                (card.top + card.bottom) / 2.0
            ),
            Some(project)
        );
        assert!(layout.record_bounds.iter().any(|(id, _)| id == "project-1"));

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

        assert!(labels.contains(&"未完成任务"));
        assert!(labels.contains(&"未来30天日程"));
        assert!(labels.contains(&"进行中目标"));
        assert!(labels.contains(&"1"));
        assert!(icons.contains(&Icon::FOLDER_KANBAN));
    }

    #[test]
    fn project_cards_switch_from_two_columns_to_one_on_narrow_views() {
        let (_, wide) = project_view(1_000.0);
        let (_, narrow) = project_view(600.0);
        let project_rect = |layout: &Layout, id: &str| {
            layout
                .entries
                .iter()
                .find_map(|(rect, hit)| (hit == &Hit::Open(id.to_owned())).then_some(*rect))
                .expect("project card hit region")
        };
        let wide_first = project_rect(&wide, "project-1");
        let wide_second = project_rect(&wide, "project-2");
        let narrow_first = project_rect(&narrow, "project-1");
        let narrow_second = project_rect(&narrow, "project-2");

        assert_eq!(wide_first.top, wide_second.top);
        assert!(wide_second.left > wide_first.left);
        assert!(narrow_second.top > narrow_first.top);
    }

    #[test]
    fn todo_river_records_done_tasks_past_the_former_sixty_item_limit() {
        let tasks = (1..=61)
            .map(|index| core::Task {
                id: format!("done-{index}"),
                title: format!("已完成事项 {index}"),
                status: TaskStatus::Done,
                completed_at: Some(if index == 61 {
                    "2026-01-01T00:00".to_owned()
                } else {
                    format!("2026-09-{:02}T12:00", index % 28 + 1)
                }),
                ..core::Task::default()
            })
            .collect();
        let data = AgendaData {
            tasks,
            ..AgendaData::default()
        };
        let now = NaiveDate::from_ymd_opt(2026, 10, 8)
            .unwrap()
            .and_hms_opt(12, 0, 0)
            .unwrap();
        let mut state = State::default();
        state.view = View::Todos;
        state.show_done = true;
        state.now = now;
        let mut list = DrawList::default();
        let mut layout = Layout::default();
        paint_river(
            &mut list,
            Rect::new(0.0, 0.0, 900.0, 240.0),
            &state,
            &data,
            &mut layout,
            &theme::configured_palette(false),
        );

        assert!(layout.record_bounds.iter().any(|(id, _)| id == "done-61"));
        assert!(layout.content_height > 61.0 * 54.0);
    }
}
