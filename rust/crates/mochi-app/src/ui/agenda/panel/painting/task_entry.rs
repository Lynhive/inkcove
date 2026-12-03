use super::*;

pub(super) fn paint_task(
    pt: &mut Painter<'_>,
    st: &State,
    pn: &mut Panel,
    data: &AgendaData,
    id: &str,
    focus: Option<Focused>,
) {
    let Some(task) = data.task(id) else {
        return missing(pt);
    };
    header(
        pt,
        Kind::Task,
        kind_label(Kind::Task),
        false,
        st.panel_docked,
    );
    chain(pt, data, id);
    if task.deleted_at.is_some() {
        pt.note(mochi_i18n::text("ui.agenda.task.deleted_hint"), pt.c.danger);
        let x = pt.left;
        pt.action(
            x,
            mochi_i18n::text("ui.common.restore_from_trash"),
            Some(Icon::ROTATE_CCW),
            Btn::Primary,
            Hit::Restore,
        );
        pt.y += 40.0;
        return;
    }
    paint_field(pt, pn, Field::Title, focus, None);
    let facts = query::task_facts(data, task, st.now);
    // 计算出的展示信息，与生命周期分开。
    let mut badges: Vec<(String, u32)> = Vec::new();
    if facts.overdue {
        badges.push((
            mochi_i18n::text("ui.agenda.badge.overdue").into(),
            pt.c.danger,
        ));
    }
    if facts.scheduled {
        badges.push((
            mochi_i18n::text("ui.agenda.badge.scheduled").into(),
            pt.c.task,
        ));
    }
    if facts.unconfirmed > 0 {
        badges.push((
            mochi_i18n::message(
                "ui.agenda.badge.unconfirmed_blocks",
                &[("count", facts.unconfirmed.to_string())],
            ),
            pt.c.warning,
        ));
    }
    if task.archived_at.is_some() {
        badges.push((
            mochi_i18n::text("ui.agenda.badge.archived").into(),
            pt.p.muted,
        ));
    }
    if !badges.is_empty() {
        let mut x = pt.left;
        for (label, color) in badges {
            x += visual::badge(pt.list, x, pt.y, &label, color, pt.p);
        }
        pt.y += 26.0;
    }
    let items = TaskStatus::ALL
        .iter()
        .map(|s| {
            let color = match s {
                TaskStatus::Done => pt.c.success,
                TaskStatus::Cancelled => pt.p.muted,
                TaskStatus::Failed => pt.c.danger,
                _ => pt.c.task,
            };
            (
                task_status_label(*s).to_owned(),
                task.status == *s,
                color,
                Hit::TaskStatus(*s),
            )
        })
        .collect();
    pt.chips(items);
    if let Some(prompt) = pn.prompt.clone() {
        future_prompt(pt, &prompt);
    }
    let items = Priority::ALL
        .iter()
        .map(|x| {
            let color = visual::priority_color(&pt.c, *x).unwrap_or(pt.c.task);
            (
                mochi_i18n::message(
                    "ui.agenda.priority_option",
                    &[("priority", priority_label(*x).to_owned())],
                ),
                task.priority == *x,
                color,
                Hit::Priority(*x),
            )
        })
        .collect();
    pt.chips(items);
    for f in [
        Field::TaskStart,
        Field::Due,
        Field::Planned,
        Field::Estimate,
    ] {
        paint_field(pt, pn, f, focus, Some(f.label()));
    }
    pt.note(
        mochi_i18n::text("agenda_documents.logical_time_hint"),
        pt.p.muted,
    );
    picker(
        pt,
        "ui.agenda.kind.goal",
        titled(data, task.goal_id.as_deref()),
        PickSlot::Parent,
        "ui.agenda.parent.no_goal",
    );
    picker(
        pt,
        "ui.agenda.kind.project",
        titled(data, task.project_id.as_deref()),
        PickSlot::Project,
        "ui.agenda.project.none",
    );
    for f in [Field::Source, Field::Tags] {
        paint_field(pt, pn, f, focus, Some(f.label()));
    }

    // 时间块：同一个任务可以排很多次，每次都只是新增安排。
    let blocks = query::task_blocks(data, id);
    let head = if blocks.is_empty() {
        mochi_i18n::text("ui.agenda.section.time_blocks").to_owned()
    } else {
        mochi_i18n::message(
            "ui.agenda.section.time_blocks_summary",
            &[
                ("count", blocks.len().to_string()),
                ("invested", at::duration_short(facts.done_minutes)),
                ("planned", at::duration_short(facts.planned_minutes)),
            ],
        )
    };
    pt.section(&head);
    for entry in &blocks {
        let (Some(s), Some(e)) = (at::parse_stamp(&entry.start), at::parse_stamp(&entry.end))
        else {
            continue;
        };
        let status_color = visual::entry_status_color(&pt.c, entry.status);
        let mut meta = entry_status_label(entry.status).to_owned();
        if entry.status == EntryStatus::Planned && e <= st.now {
            meta = mochi_i18n::text("ui.agenda.entry_status.needs_confirmation").into();
        }
        if !entry.note.is_empty() {
            meta.push_str(" · ");
            meta.push_str(&entry.note);
        }
        let title = format!(
            "{} {}–{} · {}",
            at::relative_date_label(s.date(), st.today()),
            at::hm(s.time()),
            at::hm(e.time()),
            at::duration_short(at::minutes_between(s, e))
        );
        pt.link_row(
            Icon::CLOCK,
            status_color,
            &title,
            &meta,
            Hit::Open(entry.id.clone()),
        );
    }
    let x = pt.action(
        pt.left,
        mochi_i18n::text("ui.agenda.action.schedule_again"),
        Some(Icon::PLUS),
        Btn::Ghost,
        Hit::ScheduleTask,
    );
    pt.list.text_aligned(
        Rect::new(x, pt.y, pt.right, pt.y + 28.0),
        mochi_i18n::text("ui.agenda.task.schedule_hint"),
        TextStyle::Tiny,
        pt.p.muted,
        Align::Leading,
    );
    pt.y += 36.0;
    let steps_list = task.steps.clone();
    steps(pt, pn, focus, &steps_list, false);
    pt.section(mochi_i18n::text("ui.agenda.section.notes"));
    paint_field(pt, pn, Field::Note, focus, None);
    if let Some(done) = task.completed_at.as_deref() {
        pt.note(
            &mochi_i18n::message(
                "ui.agenda.completed_at",
                &[(
                    "date",
                    mochi_core::text_util::truncate_chars(&done.replace('T', " "), 16).to_owned(),
                )],
            ),
            pt.p.muted,
        );
    }
    footer(pt, Some(task.archived_at.is_some()), true);
}

pub(super) fn paint_entry(
    pt: &mut Painter<'_>,
    st: &State,
    pn: &mut Panel,
    data: &AgendaData,
    id: &str,
    focus: Option<Focused>,
) {
    let Some(entry) = data.entry(id) else {
        return missing(pt);
    };
    let linked = entry.task_id.is_some() || entry.detached_task_title.is_some();
    header(
        pt,
        Kind::Entry,
        if linked {
            mochi_i18n::text("ui.agenda.entry.task_block")
        } else if entry.routine_id.is_some() {
            mochi_i18n::text("ui.agenda.entry.routine_occurrence")
        } else {
            kind_label(Kind::Entry)
        },
        false,
        st.panel_docked,
    );
    chain(pt, data, id);
    if linked {
        let title = data.entry_title(entry);
        let r = Rect::new(pt.left, pt.y, pt.right, pt.y + 34.0);
        pt.list.text_aligned(
            Rect::new(r.left + 4.0, r.top, r.right - 70.0, r.bottom),
            text::ellipsize(&title, TextStyle::Body16, r.width() - 80.0),
            TextStyle::Body16,
            pt.p.foreground,
            Align::Leading,
        );
        if let Some(task) = entry.task_id.as_deref().and_then(|t| data.live_task(t)) {
            let open = Rect::new(r.right - 64.0, r.top + 5.0, r.right, r.bottom - 5.0);
            pt.list.text_aligned(
                open,
                mochi_i18n::text("ui.agenda.action.open_task"),
                TextStyle::Small,
                pt.c.task,
                Align::Trailing,
            );
            pt.push(open, Hit::Open(task.id.clone()));
        }
        pt.y += 38.0;
        if data.entry_task_deleted(entry) {
            pt.note(
                mochi_i18n::text("ui.agenda.entry.deleted_task_hint"),
                pt.c.danger,
            );
        } else {
            pt.note(
                mochi_i18n::text("ui.agenda.entry.linked_task_hint"),
                pt.p.muted,
            );
        }
    } else {
        paint_field(pt, pn, Field::Title, focus, None);
    }
    schedule_type_picker(pt, pn, entry.task_id.is_some());
    if entry.schedule_type == core::ScheduleType::DailyLife && !linked {
        daily_life_presets(pt, data);
    }
    // 标准日程的执行状态只描述这一次安排。
    let passed = at::parse_stamp(&entry.end).is_some_and(|e| e <= st.now);
    if entry.schedule_type.tracks_completion() && passed && entry.status == EntryStatus::Planned {
        pt.note(
            mochi_i18n::text("ui.agenda.entry.past_unconfirmed_hint"),
            pt.c.warning,
        );
    }
    if entry.schedule_type.tracks_completion() {
        let items = EntryStatus::ALL
            .iter()
            .map(|s| {
                (
                    entry_status_label(*s).to_owned(),
                    entry.status == *s,
                    visual::entry_status_color(&pt.c, *s),
                    Hit::EntryStatus(*s),
                )
            })
            .collect();
        pt.chips(items);
        if let Some(task) = entry.task_id.as_deref().and_then(|t| data.live_task(t)) {
            if task.status.is_open() {
                let x = pt.left;
                pt.action(
                    x,
                    mochi_i18n::text("ui.agenda.action.mark_done_and_complete_task"),
                    Some(Icon::CHECK),
                    Btn::Ghost,
                    Hit::CompleteBlockAndTask,
                );
                pt.y += 34.0;
                pt.note(
                    mochi_i18n::text("ui.agenda.entry.done_does_not_complete_task_hint"),
                    pt.p.muted,
                );
            }
        }
    } else if entry.status == EntryStatus::Cancelled {
        pt.note(
            mochi_i18n::text("ui.agenda.entry.daily_life_cancelled"),
            pt.p.muted,
        );
        pt.action(
            pt.left,
            mochi_i18n::text("ui.agenda.action.restore_occurrence"),
            Some(Icon::ROTATE_CCW),
            Btn::Ghost,
            Hit::EntryStatus(EntryStatus::Planned),
        );
        pt.y += 34.0;
    } else {
        pt.action(
            pt.left,
            mochi_i18n::text("ui.agenda.action.cancel_occurrence"),
            Some(Icon::X),
            Btn::Ghost,
            Hit::EntryStatus(EntryStatus::Cancelled),
        );
        pt.y += 34.0;
    }
    if entry.schedule_type.tracks_completion() {
        if let Some(prompt) = pn.prompt.clone() {
            future_prompt(pt, &prompt);
        }
    }
    for f in [Field::Start, Field::End] {
        paint_field(
            pt,
            pn,
            f,
            focus,
            Some(if entry.all_day {
                if f == Field::Start {
                    "ui.agenda.field.start_date"
                } else {
                    "ui.agenda.field.end_date"
                }
            } else {
                f.label()
            }),
        );
    }
    let minutes = query::entry_minutes(entry);
    if minutes > 0 {
        pt.note(
            &mochi_i18n::message(
                "ui.agenda.entry.duration_summary",
                &[("duration", at::duration_label(minutes))],
            ),
            pt.p.muted,
        );
    }
    if pn.has(Field::Location) {
        paint_field(
            pt,
            pn,
            Field::Location,
            focus,
            Some(Field::Location.label()),
        );
    }
    if entry.schedule_type.tracks_completion() && pn.has(Field::Actual) {
        paint_field(pt, pn, Field::Actual, focus, Some(Field::Actual.label()));
    }
    if entry.routine_id.is_none()
        && ((entry.schedule_type == core::ScheduleType::Standard
            && !data.entry_task_deleted(entry))
            || entry.task_id.is_some())
    {
        picker(
            pt,
            "ui.agenda.kind.task",
            titled(data, entry.task_id.as_deref()),
            PickSlot::Parent,
            "ui.agenda.parent.task_optional",
        );
    }
    if entry.task_id.is_none() {
        picker(
            pt,
            "ui.agenda.kind.project",
            titled(data, entry.project_id.as_deref()),
            PickSlot::Project,
            "ui.agenda.project.none",
        );
        swatches(pt, entry.color.as_deref());
    }
    if let Some(routine) = entry
        .routine_id
        .as_deref()
        .and_then(|r| data.live_routine(r))
    {
        pt.link_row(
            Icon::REPEAT,
            pt.c.routine,
            &routine.title,
            &recurrence_description(&routine.rule),
            Hit::Open(routine.id.clone()),
        );
    }
    pt.section(mochi_i18n::text("ui.agenda.section.occurrence_notes"));
    paint_field(pt, pn, Field::Note, focus, None);
    footer(pt, None, true);
    if entry.schedule_type == core::ScheduleType::DailyLife {
        pt.note(
            mochi_i18n::text("ui.agenda.entry.delete_daily_life_hint"),
            pt.p.muted,
        );
    } else {
        pt.note(mochi_i18n::text("ui.agenda.entry.delete_hint"), pt.p.muted);
    }
}

pub(super) fn paint_occurrence(pt: &mut Painter<'_>, st: &State, data: &AgendaData, key: &str) {
    let Some(slot) = query::slot_by_key(data, key, st.now) else {
        return missing(pt);
    };
    header(
        pt,
        Kind::Routine,
        mochi_i18n::text("ui.agenda.entry.routine_occurrence"),
        false,
        st.panel_docked,
    );
    chain(pt, data, key.split('@').next().unwrap_or(key));
    pt.list.text(
        Rect::new(pt.left + 4.0, pt.y, pt.right, pt.y + 26.0),
        text::ellipsize(&slot.title, TextStyle::Body16, pt.right - pt.left),
        TextStyle::Body16,
        pt.p.foreground,
    );
    pt.y += 32.0;
    let when = if slot.all_day {
        mochi_i18n::message(
            "ui.agenda.entry.all_day_on_date",
            &[("date", at::date_label(slot.start.date()))],
        )
    } else {
        format!(
            "{} {}–{}",
            at::date_label(slot.start.date()),
            at::hm(slot.start.time()),
            at::hm(slot.end.time())
        )
    };
    pt.note(&when, pt.p.muted);
    if slot.schedule_type.tracks_completion() && slot.time_passed {
        pt.note(
            mochi_i18n::text("ui.agenda.entry.past_unconfirmed_short_hint"),
            pt.c.warning,
        );
    }
    if slot.schedule_type.tracks_completion() {
        let items = [
            EntryStatus::Done,
            EntryStatus::Skipped,
            EntryStatus::Cancelled,
        ]
        .iter()
        .map(|s| {
            (
                entry_status_label(*s).to_owned(),
                false,
                visual::entry_status_color(&pt.c, *s),
                Hit::EntryStatus(*s),
            )
        })
        .collect();
        pt.chips(items);
        pt.note(
            mochi_i18n::text("ui.agenda.entry.occurrence_independent_hint"),
            pt.p.muted,
        );
    } else {
        pt.note(
            mochi_i18n::text("ui.agenda.entry.occurrence_daily_life_hint"),
            pt.p.muted,
        );
        pt.action(
            pt.left,
            mochi_i18n::text("ui.agenda.action.cancel_daily_life_occurrence"),
            Some(Icon::X),
            Btn::Ghost,
            Hit::EntryStatus(EntryStatus::Cancelled),
        );
        pt.y += 34.0;
    }
    if let Some(routine) = slot
        .routine_id
        .as_deref()
        .and_then(|r| data.live_routine(r))
    {
        pt.section(mochi_i18n::text("ui.agenda.section.from"));
        pt.link_row(
            Icon::REPEAT,
            pt.c.routine,
            &routine.title,
            &recurrence_description(&routine.rule),
            Hit::Open(routine.id.clone()),
        );
    }
}
