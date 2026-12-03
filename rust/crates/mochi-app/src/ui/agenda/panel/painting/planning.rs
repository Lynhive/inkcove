use super::*;

pub(super) fn paint_goal(
    pt: &mut Painter<'_>,
    st: &State,
    pn: &mut Panel,
    data: &AgendaData,
    id: &str,
    focus: Option<Focused>,
) {
    let Some(goal) = data.goal(id) else {
        return missing(pt);
    };
    header(
        pt,
        Kind::Goal,
        kind_label(Kind::Goal),
        false,
        st.panel_docked,
    );
    chain(pt, data, id);
    if goal.deleted_at.is_some() {
        pt.note(mochi_i18n::text("ui.agenda.goal.deleted_hint"), pt.c.danger);
        pt.action(
            pt.left,
            mochi_i18n::text("ui.common.restore_from_trash"),
            Some(Icon::ROTATE_CCW),
            Btn::Primary,
            Hit::Restore,
        );
        pt.y += 40.0;
        return;
    }
    paint_field(pt, pn, Field::Title, focus, None);
    let completed = goal.status == GoalStatus::Achieved;
    pt.action(
        pt.left,
        if completed {
            mochi_i18n::text("ui.agenda.action.reopen_completed")
        } else {
            mochi_i18n::text("ui.agenda.action.mark_completed")
        },
        Some(if completed {
            Icon::ROTATE_CCW
        } else {
            Icon::CHECK
        }),
        Btn::Ghost,
        Hit::GoalStatus(if completed {
            GoalStatus::Active
        } else {
            GoalStatus::Achieved
        }),
    );
    pt.y += 38.0;
    let items = GoalStatus::ALL
        .iter()
        .map(|s| {
            let color = match s {
                GoalStatus::Achieved => pt.c.success,
                GoalStatus::Abandoned => pt.p.muted,
                _ => pt.c.goal,
            };
            (
                goal_status_label(*s).to_owned(),
                goal.status == *s,
                color,
                Hit::GoalStatus(*s),
            )
        })
        .collect();
    pt.chips(items);
    let progress = query::goal_progress(data, id, st.now);
    let bar = Rect::new(pt.left, pt.y + 4.0, pt.right, pt.y + 10.0);
    visual::progress_bar(
        pt.list,
        bar,
        if completed { 1.0 } else { progress.ratio() },
        pt.c.goal,
        pt.p,
    );
    pt.y += 16.0;
    let mut facts = vec![mochi_i18n::message(
        "ui.agenda.progress.tasks",
        &[
            ("done", progress.tasks_done.to_string()),
            ("total", progress.tasks_total.to_string()),
        ],
    )];
    if progress.criteria_total > 0 {
        facts.push(mochi_i18n::message(
            "ui.agenda.progress.criteria",
            &[
                ("done", progress.criteria_done.to_string()),
                ("total", progress.criteria_total.to_string()),
            ],
        ));
    }
    if progress.tasks_overdue > 0 {
        facts.push(mochi_i18n::message(
            "ui.agenda.progress.overdue_tasks",
            &[("count", progress.tasks_overdue.to_string())],
        ));
    }
    facts.push(mochi_i18n::message(
        "ui.agenda.progress.invested",
        &[("duration", at::duration_short(progress.invested_minutes))],
    ));
    if progress.planned_minutes > 0 {
        facts.push(mochi_i18n::message(
            "ui.agenda.progress.scheduled",
            &[("duration", at::duration_short(progress.planned_minutes))],
        ));
    }
    pt.note(&facts.join(" · "), pt.p.muted);
    if progress.tasks_total > 0 && progress.tasks_open == 0 && goal.status.is_open() {
        pt.note(
            mochi_i18n::text("ui.agenda.goal.all_tasks_done_hint"),
            pt.c.goal,
        );
    }
    paint_field(
        pt,
        pn,
        Field::StartDate,
        focus,
        Some("ui.agenda.field.start_date"),
    );
    paint_field(
        pt,
        pn,
        Field::TargetDate,
        focus,
        Some(Field::TargetDate.label()),
    );
    picker(
        pt,
        "ui.agenda.kind.wish",
        titled(data, goal.wish_id.as_deref()),
        PickSlot::Parent,
        "ui.agenda.parent.no_wish",
    );
    picker(
        pt,
        "ui.agenda.kind.project",
        titled(data, goal.project_id.as_deref()),
        PickSlot::Project,
        "ui.agenda.project.none",
    );
    paint_field(pt, pn, Field::Tags, focus, Some(Field::Tags.label()));
    let criteria = goal.criteria.clone();
    steps(pt, pn, focus, &criteria, true);

    pt.section(mochi_i18n::text("ui.agenda.section.child_tasks"));
    let mut tasks: Vec<&core::Task> = data
        .tasks
        .iter()
        .filter(|t| t.deleted_at.is_none() && t.goal_id.as_deref() == Some(id))
        .collect();
    query::sort_tasks(&mut tasks, st.now);
    for task in tasks.iter().take(30) {
        let meta: Vec<String> = task_meta(data, task, st.now)
            .into_iter()
            .map(|(s, _)| s)
            .collect();
        let color = if task.status == TaskStatus::Done {
            pt.c.success
        } else {
            pt.c.task
        };
        let label = format!(
            "{}{}",
            if task.status == TaskStatus::Done {
                "✓ "
            } else {
                ""
            },
            task.title
        );
        pt.link_row(
            visual::kind_icon(Kind::Task),
            color,
            &label,
            &meta.join(" · "),
            Hit::Open(task.id.clone()),
        );
    }
    let routines: Vec<&core::Routine> = data
        .routines
        .iter()
        .filter(|r| r.deleted_at.is_none() && r.goal_id.as_deref() == Some(id))
        .collect();
    for routine in routines {
        pt.link_row(
            Icon::REPEAT,
            pt.c.routine,
            &routine.title,
            &recurrence_description(&routine.rule),
            Hit::Open(routine.id.clone()),
        );
    }
    let x = pt.action(
        pt.left,
        mochi_i18n::text("ui.agenda.action.add_task"),
        Some(Icon::PLUS),
        Btn::Ghost,
        Hit::NewChild(Kind::Task),
    );
    pt.action(
        x,
        mochi_i18n::text("ui.agenda.action.add_routine"),
        Some(Icon::REPEAT),
        Btn::Ghost,
        Hit::NewChild(Kind::Routine),
    );
    pt.y += 36.0;
    pt.section(mochi_i18n::text("ui.agenda.section.notes"));
    paint_field(pt, pn, Field::Note, focus, None);
    pt.section(mochi_i18n::text("ui.agenda.section.result_review"));
    paint_field(pt, pn, Field::ResultNote, focus, None);
    footer(pt, Some(goal.archived_at.is_some()), true);
    pt.note(mochi_i18n::text("ui.agenda.goal.delete_hint"), pt.p.muted);
}

pub(super) fn paint_wish(
    pt: &mut Painter<'_>,
    st: &State,
    pn: &mut Panel,
    data: &AgendaData,
    id: &str,
    focus: Option<Focused>,
) {
    let Some(wish) = data.wish(id) else {
        return missing(pt);
    };
    header(
        pt,
        Kind::Wish,
        kind_label(Kind::Wish),
        false,
        st.panel_docked,
    );
    if wish.deleted_at.is_some() {
        pt.note(mochi_i18n::text("ui.agenda.wish.deleted_hint"), pt.c.danger);
        pt.action(
            pt.left,
            mochi_i18n::text("ui.common.restore_from_trash"),
            Some(Icon::ROTATE_CCW),
            Btn::Primary,
            Hit::Restore,
        );
        pt.y += 40.0;
        return;
    }
    paint_field(pt, pn, Field::Title, focus, None);
    let completed = wish.status == WishStatus::Realized;
    pt.action(
        pt.left,
        if completed {
            mochi_i18n::text("ui.agenda.action.reopen_completed")
        } else {
            mochi_i18n::text("ui.agenda.action.mark_completed")
        },
        Some(if completed {
            Icon::ROTATE_CCW
        } else {
            Icon::CHECK
        }),
        Btn::Ghost,
        Hit::WishStatus(if completed {
            WishStatus::Open
        } else {
            WishStatus::Realized
        }),
    );
    pt.y += 38.0;
    let items = WishStatus::ALL
        .iter()
        .map(|s| {
            let color = if *s == WishStatus::Realized {
                pt.c.success
            } else {
                pt.c.wish
            };
            (
                wish_status_label(*s).to_owned(),
                wish.status == *s,
                color,
                Hit::WishStatus(*s),
            )
        })
        .collect();
    pt.chips(items);
    let progress = query::wish_progress(data, id, st.now);
    let ratio = if completed {
        1.0
    } else if progress.goals_total > 0 {
        progress.goals_achieved as f32 / progress.goals_total as f32
    } else {
        0.0
    };
    visual::progress_bar(
        pt.list,
        Rect::new(pt.left, pt.y + 4.0, pt.right, pt.y + 10.0),
        ratio,
        pt.c.wish,
        pt.p,
    );
    pt.y += 18.0;
    if progress.goals_total > 0 {
        pt.note(
            &mochi_i18n::message(
                "ui.agenda.progress.wish_summary",
                &[
                    ("total", progress.goals_total.to_string()),
                    ("achieved", progress.goals_achieved.to_string()),
                    ("invested", at::duration_label(progress.invested_minutes)),
                ],
            ),
            pt.p.muted,
        );
    }
    picker(
        pt,
        "ui.agenda.kind.project",
        titled(data, wish.project_id.as_deref()),
        PickSlot::Project,
        "ui.agenda.project.none",
    );
    paint_field(pt, pn, Field::Tags, focus, Some(Field::Tags.label()));
    pt.section(mochi_i18n::text("ui.agenda.section.wish_goals"));
    for goal in data
        .goals
        .iter()
        .filter(|g| g.deleted_at.is_none() && g.wish_id.as_deref() == Some(id))
    {
        let p = query::goal_progress(data, &goal.id, st.now);
        let meta = mochi_i18n::message(
            "ui.agenda.goal.goal_meta",
            &[
                ("status", goal_status_label(goal.status).to_owned()),
                ("done", p.tasks_done.to_string()),
                ("total", p.tasks_total.to_string()),
            ],
        );
        pt.link_row(
            Icon::TARGET,
            pt.c.goal,
            &goal.title,
            &meta,
            Hit::Open(goal.id.clone()),
        );
    }
    pt.action(
        pt.left,
        mochi_i18n::text("ui.agenda.action.add_goal"),
        Some(Icon::PLUS),
        Btn::Ghost,
        Hit::NewChild(Kind::Goal),
    );
    pt.y += 36.0;
    pt.section(mochi_i18n::text("ui.agenda.section.notes"));
    paint_field(pt, pn, Field::Note, focus, None);
    footer(pt, Some(wish.archived_at.is_some()), true);
}

pub(super) fn paint_routine(
    pt: &mut Painter<'_>,
    st: &State,
    pn: &mut Panel,
    data: &AgendaData,
    id: &str,
    focus: Option<Focused>,
) {
    let Some(routine) = data.routine(id) else {
        return missing(pt);
    };
    header(
        pt,
        Kind::Routine,
        kind_label(Kind::Routine),
        false,
        st.panel_docked,
    );
    chain(pt, data, id);
    if routine.deleted_at.is_some() {
        pt.note(
            mochi_i18n::text("ui.agenda.routine.deleted_hint"),
            pt.c.danger,
        );
        pt.action(
            pt.left,
            mochi_i18n::text("ui.common.restore_from_trash"),
            Some(Icon::ROTATE_CCW),
            Btn::Primary,
            Hit::Restore,
        );
        pt.y += 40.0;
        return;
    }
    paint_field(pt, pn, Field::Title, focus, None);
    schedule_type_picker(pt, pn, false);
    let active = routine.status == RoutineStatus::Active;
    pt.chips(vec![
        (
            routine_status_label(RoutineStatus::Active).to_owned(),
            active,
            pt.c.routine,
            Hit::RoutineActive(true),
        ),
        (
            routine_status_label(RoutineStatus::Paused).to_owned(),
            !active,
            pt.p.muted,
            Hit::RoutineActive(false),
        ),
    ]);
    if routine.schedule_type.tracks_completion() {
        let stats = query::routine_stats(data, routine, st.today());
        let mut x = pt.left;
        for (_, status) in &stats.recent {
            let dot = Rect::new(x, pt.y, x + 14.0, pt.y + 14.0);
            let fill = match status {
                Some(EntryStatus::Done) => pt.c.routine,
                Some(EntryStatus::Skipped) => theme::mix(pt.c.danger, pt.p.surface, 0.5),
                Some(_) => pt.p.border,
                None => pt.p.background,
            };
            pt.list.rounded_rect(dot, 3.0, fill);
            if status.is_none() {
                pt.list.rounded_border(dot, 3.0, pt.p.border);
            }
            x += 17.0;
        }
        pt.y += 20.0;
        pt.note(
            &mochi_i18n::message(
                "ui.agenda.routine.stats",
                &[
                    ("streak", stats.streak.to_string()),
                    ("done", stats.done_30.to_string()),
                    ("expected", stats.expected_30.to_string()),
                ],
            ),
            pt.p.muted,
        );
    } else {
        daily_life_presets(pt, data);
        pt.note(
            mochi_i18n::text("ui.agenda.routine.daily_life_hint"),
            pt.p.muted,
        );
    }
    rule_presets(pt, pn.text(Field::Rule));
    for f in [
        Field::Rule,
        Field::Time,
        Field::Duration,
        Field::StartDate,
        Field::Until,
    ] {
        paint_field(pt, pn, f, focus, Some(f.label()));
    }
    picker(
        pt,
        "ui.agenda.kind.goal",
        titled(data, routine.goal_id.as_deref()),
        PickSlot::Parent,
        "ui.agenda.parent.goal_optional",
    );
    picker(
        pt,
        "ui.agenda.kind.project",
        titled(data, routine.project_id.as_deref()),
        PickSlot::Project,
        "ui.agenda.project.none",
    );
    swatches(pt, routine.color.as_deref());
    pt.section(mochi_i18n::text("ui.agenda.section.notes"));
    paint_field(pt, pn, Field::Note, focus, None);
    footer(pt, Some(routine.archived_at.is_some()), true);
}

pub(super) fn paint_project(
    pt: &mut Painter<'_>,
    st: &State,
    pn: &mut Panel,
    data: &AgendaData,
    id: &str,
    focus: Option<Focused>,
) {
    let Some(project) = data.project(id) else {
        return missing(pt);
    };
    header(
        pt,
        Kind::Project,
        kind_label(Kind::Project),
        false,
        st.panel_docked,
    );
    if project.deleted_at.is_some() {
        pt.note(
            mochi_i18n::text("ui.agenda.project.deleted_hint"),
            pt.c.danger,
        );
        pt.action(
            pt.left,
            mochi_i18n::text("ui.common.restore_from_trash"),
            Some(Icon::ROTATE_CCW),
            Btn::Primary,
            Hit::Restore,
        );
        pt.y += 40.0;
        return;
    }
    paint_field(pt, pn, Field::Title, focus, None);
    let items = ProjectStatus::ALL
        .iter()
        .map(|s| {
            (
                project_status_label(*s).to_owned(),
                project.status == *s,
                pt.c.muted,
                Hit::ProjectStatus(*s),
            )
        })
        .collect();
    pt.chips(items);
    swatches(pt, project.color.as_deref());
    let pid = Some(id);
    pt.section(mochi_i18n::text("ui.agenda.kind.goal"));
    for goal in data
        .goals
        .iter()
        .filter(|g| g.deleted_at.is_none() && g.project_id.as_deref() == pid)
    {
        pt.link_row(
            Icon::TARGET,
            pt.c.goal,
            &goal.title,
            goal_status_label(goal.status),
            Hit::Open(goal.id.clone()),
        );
    }
    pt.section(mochi_i18n::text("ui.agenda.project.open_tasks"));
    let mut tasks: Vec<&core::Task> = data
        .tasks
        .iter()
        .filter(|t| query::is_actionable_task(t, st.now) && t.project_id.as_deref() == pid)
        .collect();
    query::sort_tasks(&mut tasks, st.now);
    for task in tasks.iter().take(30) {
        let meta: Vec<String> = task_meta(data, task, st.now)
            .into_iter()
            .map(|(s, _)| s)
            .collect();
        pt.link_row(
            visual::kind_icon(Kind::Task),
            pt.c.task,
            &task.title,
            &meta.join(" · "),
            Hit::Open(task.id.clone()),
        );
    }
    pt.action(
        pt.left,
        mochi_i18n::text("ui.agenda.action.add_task"),
        Some(Icon::PLUS),
        Btn::Ghost,
        Hit::NewChild(Kind::Task),
    );
    pt.y += 36.0;
    pt.section(mochi_i18n::text("ui.agenda.section.notes"));
    paint_field(pt, pn, Field::Note, focus, None);
    footer(pt, Some(project.archived_at.is_some()), true);
}

pub(super) fn paint_countdown(
    pt: &mut Painter<'_>,
    st: &State,
    pn: &mut Panel,
    data: &AgendaData,
    id: &str,
    focus: Option<Focused>,
) {
    let Some(countdown) = data.countdown(id) else {
        return missing(pt);
    };
    header(
        pt,
        Kind::Countdown,
        kind_label(Kind::Countdown),
        false,
        st.panel_docked,
    );
    if countdown.deleted_at.is_some() {
        pt.note(
            mochi_i18n::text("ui.agenda.countdown.deleted_hint"),
            pt.c.danger,
        );
        pt.action(
            pt.left,
            mochi_i18n::text("ui.common.restore_from_trash"),
            Some(Icon::ROTATE_CCW),
            Btn::Primary,
            Hit::Restore,
        );
        pt.y += 40.0;
        return;
    }
    paint_field(pt, pn, Field::Title, focus, None);
    if let Some(summary) = core::countdown::evaluate(countdown, st.today()) {
        let accent = crate::ui::agenda::countdown::accent_color(data, countdown, &summary, &pt.c);
        let box_rect = Rect::new(pt.left, pt.y, pt.right, pt.y + 58.0);
        pt.list
            .rounded_rect(box_rect, 9.0, theme::mix(accent, pt.p.surface_muted, 0.14));
        pt.list
            .rounded_border(box_rect, 9.0, theme::mix(accent, pt.p.border, 0.35));
        pt.list.text_aligned(
            Rect::new(
                box_rect.left + 12.0,
                box_rect.top + 8.0,
                box_rect.right - 12.0,
                box_rect.top + 34.0,
            ),
            crate::ui::agenda::countdown::status_phrase(&summary),
            TextStyle::Body16,
            accent,
            Align::Leading,
        );
        let mut detail = format!(
            "{} · {}",
            at::date_key(summary.effective_date),
            at::weekday_label(summary.effective_date)
        );
        if let Some(years) = summary.anniversary_years {
            detail.push_str(" · ");
            detail.push_str(&mochi_i18n::message(
                "ui.agenda.countdown.badge.anniversary",
                &[("years", years.to_string())],
            ));
        }
        pt.list.text_aligned(
            Rect::new(
                box_rect.left + 12.0,
                box_rect.top + 34.0,
                box_rect.right - 12.0,
                box_rect.bottom - 6.0,
            ),
            detail,
            TextStyle::Tiny,
            pt.p.muted,
            Align::Leading,
        );
        pt.y = box_rect.bottom + 10.0;
    }
    paint_field(
        pt,
        pn,
        Field::TargetDate,
        focus,
        Some(Field::TargetDate.label()),
    );
    pt.section(mochi_i18n::text("ui.agenda.countdown.field.repeat"));
    let repeats = core::CountdownRepeat::ALL
        .iter()
        .map(|r| {
            (
                r.label().to_owned(),
                countdown.repeat == *r,
                pt.c.countdown,
                Hit::CountdownRepeat(*r),
            )
        })
        .collect();
    pt.chips(repeats);
    pt.action(
        pt.left,
        if countdown.pinned {
            mochi_i18n::text("ui.agenda.countdown.unpin_action")
        } else {
            mochi_i18n::text("ui.agenda.countdown.pin_action")
        },
        Some(Icon::PIN),
        Btn::Toggle(countdown.pinned),
        Hit::CountdownPinned(!countdown.pinned),
    );
    pt.y += 38.0;
    picker(
        pt,
        "ui.agenda.kind.project",
        titled(data, countdown.project_id.as_deref()),
        PickSlot::Project,
        "ui.agenda.project.none",
    );
    swatches(pt, countdown.color.as_deref());
    paint_field(pt, pn, Field::Tags, focus, Some(Field::Tags.label()));
    pt.section(mochi_i18n::text("ui.agenda.section.notes"));
    paint_field(pt, pn, Field::Note, focus, None);
    footer(pt, Some(countdown.archived_at.is_some()), true);
}
