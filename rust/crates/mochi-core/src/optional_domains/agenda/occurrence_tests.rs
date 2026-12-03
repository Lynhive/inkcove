//! 重复事项实例的稳定性、逻辑窗口、迁移和终态回归。

use super::model::*;
use super::ops::{Clock, Editor, RoutineDraft, TaskDraft};
use super::{occurrences, query, recur, time};
use chrono::{NaiveDate, NaiveDateTime};
use serde_json::json;

fn day(value: &str) -> NaiveDate {
    time::parse_date(value).unwrap()
}
fn at(value: &str) -> NaiveDateTime {
    time::parse_stamp(value).unwrap()
}
fn clock() -> Clock {
    Clock::fixed(at("2026-10-08T12:00"))
}
fn daily() -> Routine {
    Routine {
        id: "rtn-daily".into(),
        title: "每天阅读".into(),
        rule: "FREQ=DAILY".into(),
        start_date: "2026-10-06".into(),
        duration_minutes: 20,
        ..Default::default()
    }
}
fn data_with_daily() -> AgendaData {
    AgendaData {
        routines: vec![daily()],
        ..Default::default()
    }
}
fn generate(data: &mut AgendaData) {
    occurrences::reconcile(data, clock().today(), &clock().utc).unwrap();
}

#[test]
fn daily_occurrences_are_stable_real_tasks_without_implicit_schedule() {
    let mut data = data_with_daily();
    generate(&mut data);
    let today = occurrences::task_for(&data, "rtn-daily", day("2026-10-08")).unwrap();
    assert_eq!(today.id, "task-occ-rtn-daily-2026-10-08");
    assert_eq!(today.start.as_deref(), Some("2026-10-08T00:00"));
    assert_eq!(today.due.as_deref(), Some("2026-10-08T23:59"));
    assert_eq!(today.status, TaskStatus::Todo);
    assert!(data.entries.is_empty());
    assert!(query::day_slots(&data, day("2026-10-08"), clock().now).is_empty());
    let before = data.clone();
    generate(&mut data);
    assert_eq!(before, data, "重复加载不得改变ID、记录或时间戳");
}

#[test]
fn future_tasks_can_be_scheduled_without_starting_their_logical_window() {
    let mut data = data_with_daily();
    generate(&mut data);
    let id = occurrences::task_id("rtn-daily", day("2026-10-09"));
    let original = data.task(&id).unwrap().clone();
    Editor::new(&mut data, clock())
        .schedule_task(&id, "2026-10-08T15:00", "2026-10-08T15:30")
        .unwrap();
    let future = data.task(&id).unwrap();
    assert_eq!(future.start, original.start);
    assert_eq!(future.due, original.due);
    assert!(!query::is_actionable_task(future, clock().now));
    let todos = query::day_todos(&data, clock().today(), clock().now);
    assert!(!todos.scheduled.contains(&id));
    assert!(!todos.available.contains(&id));
    assert!(query::day_todos(&data, day("2026-10-09"), clock().now)
        .due
        .is_empty());
    assert_eq!(
        query::task_display_time(&data, future, clock().now).as_deref(),
        Some("2026-10-08T15:00")
    );
}

#[test]
fn unscheduled_task_shows_logical_due_and_start_is_editable_independently() {
    let mut data = AgendaData::default();
    let mut editor = Editor::new(&mut data, clock());
    let id = editor
        .create_task(TaskDraft {
            title: "论文".into(),
            start: Some("2026-10-09".into()),
            due: Some("2026-10-12T18:00".into()),
            ..Default::default()
        })
        .unwrap();
    assert!(!query::is_actionable_task(
        editor.data.task(&id).unwrap(),
        clock().now
    ));
    assert_eq!(
        query::task_display_time(editor.data, editor.data.task(&id).unwrap(), clock().now)
            .as_deref(),
        Some("2026-10-12T18:00")
    );
    editor
        .update(&id, json!({"start": null}).as_object().unwrap())
        .unwrap();
    assert!(query::is_actionable_task(
        editor.data.task(&id).unwrap(),
        clock().now
    ));
    let before = editor.data.task(&id).unwrap().clone();
    assert!(editor
        .update(&id, json!({"start": "2026-10-13"}).as_object().unwrap())
        .is_err());
    assert_eq!(editor.data.task(&id).unwrap(), &before);
}

fn display_data(entries: Vec<Entry>) -> AgendaData {
    AgendaData {
        tasks: vec![Task {
            id: "task-display".into(),
            title: "安排与逻辑期限".into(),
            start: Some("2026-10-08T00:00".into()),
            due: Some("2026-10-10T18:00".into()),
            ..Default::default()
        }],
        entries,
        ..Default::default()
    }
}

fn display_entry(id: &str, start: &str, end: &str, status: EntryStatus) -> Entry {
    Entry {
        id: id.into(),
        task_id: Some("task-display".into()),
        start: start.into(),
        end: end.into(),
        status,
        ..Default::default()
    }
}

#[test]
fn ended_unprocessed_schedule_keeps_its_span_without_changing_planner_facts() {
    let data = display_data(vec![
        display_entry(
            "ent-old",
            "2026-10-07T09:00",
            "2026-10-07T10:00",
            EntryStatus::Planned,
        ),
        display_entry(
            "ent-recent",
            "2026-10-08T10:00",
            "2026-10-08T11:00",
            EntryStatus::Planned,
        ),
    ]);
    let before = data.clone();
    let task = &data.tasks[0];
    let schedule = query::task_display_schedule(&data, task, clock().now).unwrap();
    assert_eq!(schedule.start, at("2026-10-08T10:00"));
    assert_eq!(schedule.end, at("2026-10-08T11:00"));
    assert_eq!(
        query::task_display_time(&data, task, clock().now).as_deref(),
        Some("2026-10-08T10:00")
    );
    let facts = query::task_facts(&data, task, clock().now);
    assert_eq!(
        facts.next_block, None,
        "display fallback must not become a future planner block"
    );
    assert_eq!(facts.unconfirmed, 2);
    assert_eq!(data, before);
}

#[test]
fn display_schedule_prefers_current_then_nearest_future_over_past_unprocessed() {
    let mut data = display_data(vec![
        display_entry(
            "ent-past",
            "2026-10-08T09:00",
            "2026-10-08T10:00",
            EntryStatus::Planned,
        ),
        display_entry(
            "ent-later",
            "2026-10-08T16:00",
            "2026-10-08T17:00",
            EntryStatus::Planned,
        ),
        display_entry(
            "ent-next",
            "2026-10-08T14:00",
            "2026-10-08T15:00",
            EntryStatus::Planned,
        ),
        display_entry(
            "ent-current",
            "2026-10-08T11:30",
            "2026-10-08T12:30",
            EntryStatus::Planned,
        ),
    ]);
    let selected = query::task_display_schedule(&data, &data.tasks[0], clock().now).unwrap();
    assert_eq!(
        (selected.start, selected.end),
        (at("2026-10-08T11:30"), at("2026-10-08T12:30"))
    );
    data.entries.last_mut().unwrap().status = EntryStatus::Done;
    let selected = query::task_display_schedule(&data, &data.tasks[0], clock().now).unwrap();
    assert_eq!(
        (selected.start, selected.end),
        (at("2026-10-08T14:00"), at("2026-10-08T15:00"))
    );
}

#[test]
fn processed_or_absent_schedules_fall_back_to_logical_due() {
    for status in [
        EntryStatus::Done,
        EntryStatus::Skipped,
        EntryStatus::Cancelled,
    ] {
        let data = display_data(vec![display_entry(
            "ent-processed",
            "2026-10-08T15:00",
            "2026-10-08T16:00",
            status,
        )]);
        assert_eq!(
            query::task_display_schedule(&data, &data.tasks[0], clock().now),
            None,
            "{status:?}"
        );
        assert_eq!(
            query::task_display_time(&data, &data.tasks[0], clock().now).as_deref(),
            Some("2026-10-10T18:00")
        );
    }
    let mut data = display_data(Vec::new());
    assert_eq!(
        query::task_display_schedule(&data, &data.tasks[0], clock().now),
        None
    );
    assert_eq!(
        query::task_display_time(&data, &data.tasks[0], clock().now).as_deref(),
        Some("2026-10-10T18:00")
    );
    data.tasks[0].due = None;
    assert_eq!(
        query::task_display_time(&data, &data.tasks[0], clock().now),
        None
    );
}

#[test]
fn fixed_routine_display_retains_unprocessed_past_span_but_never_revives_cancelled_entries() {
    let mut data = data_with_daily();
    data.routines[0].time = Some("09:00".into());
    generate(&mut data);
    let id = occurrences::task_id("rtn-daily", clock().today());
    let selected =
        query::task_display_schedule(&data, data.task(&id).unwrap(), clock().now).unwrap();
    assert_eq!(
        (selected.start, selected.end),
        (at("2026-10-08T09:00"), at("2026-10-08T09:20"))
    );
    assert_eq!(
        query::task_facts(&data, data.task(&id).unwrap(), clock().now).next_block,
        None
    );
    data.task_mut(&id).unwrap().status = TaskStatus::Failed;
    assert_eq!(
        query::task_display_schedule(&data, data.task(&id).unwrap(), clock().now),
        None
    );
    data.task_mut(&id).unwrap().status = TaskStatus::Todo;
    data.entries.push(Entry {
        id: "ent-cancelled-reschedule".into(),
        task_id: Some(id.clone()),
        start: "2026-10-08T15:00".into(),
        end: "2026-10-08T16:00".into(),
        status: EntryStatus::Cancelled,
        ..Default::default()
    });
    assert_eq!(
        query::task_display_schedule(&data, data.task(&id).unwrap(), clock().now),
        None
    );
    assert_eq!(
        query::task_display_time(&data, data.task(&id).unwrap(), clock().now).as_deref(),
        Some("2026-10-08T23:59")
    );
}

#[test]
fn history_overdue_has_its_own_group_and_failed_is_terminal() {
    let mut data = data_with_daily();
    generate(&mut data);
    let old = occurrences::task_id("rtn-daily", day("2026-10-06"));
    let yesterday = occurrences::task_id("rtn-daily", day("2026-10-07"));
    let today = occurrences::task_id("rtn-daily", clock().today());
    let todos = query::day_todos(&data, clock().today(), clock().now);
    assert_eq!(todos.repeating_overdue, vec![yesterday.clone()]);
    assert_eq!(todos.routine_interruptions.len(), 1);
    assert_eq!(todos.routine_interruptions[0].missed_days, 2);
    assert_eq!(
        todos.routine_interruptions[0].missed_task_ids,
        vec![old.clone(), yesterday.clone()]
    );
    assert!(todos.due.contains(&today));
    assert!(!todos.overdue.contains(&old));
    Editor::new(&mut data, clock())
        .set_task_status(&old, TaskStatus::Failed)
        .unwrap();
    assert!(!query::is_actionable_task(
        data.task(&old).unwrap(),
        clock().now
    ));
    assert!(!query::is_overdue(data.task(&old).unwrap(), clock().now));
    // 2026-10-07 仍未处理时，中断天数缩减为 1 天，已标记 Failed 的 10-06 不再列入未处理列表。
    let after_first = query::day_todos(&data, clock().today(), clock().now);
    assert_eq!(after_first.routine_interruptions[0].missed_days, 1);
    assert!(!after_first.routine_interruptions[0]
        .missed_task_ids
        .contains(&old));
    Editor::new(&mut data, clock())
        .set_task_status(&yesterday, TaskStatus::Failed)
        .unwrap();
    assert!(query::day_todos(&data, clock().today(), clock().now)
        .repeating_overdue
        .is_empty());
    let encoded = serde_json::to_string(&data).unwrap();
    let mut restored: AgendaData = serde_json::from_str(&encoded).unwrap();
    generate(&mut restored);
    assert_eq!(restored.task(&old).unwrap().status, TaskStatus::Failed);
}

#[test]
fn ten_day_vacation_collapses_daily_habit_and_carryover_preserves_unfinished_planned_for() {
    let mut data = AgendaData {
        routines: vec![Routine {
            id: "rtn-read".into(),
            title: "每天阅读 30 分钟".into(),
            rule: "FREQ=DAILY".into(),
            start_date: "2026-11-05".into(),
            duration_minutes: 30,
            ..Default::default()
        }],
        tasks: vec![
            Task {
                id: "wed-plan-1".into(),
                title: "整理架构评审纪要".into(),
                planned_for: Some("2026-11-14".into()),
                ..Default::default()
            },
            Task {
                id: "wed-plan-2".into(),
                title: "回复客户邮件".into(),
                planned_for: Some("2026-11-14".into()),
                ..Default::default()
            },
            Task {
                id: "backlog-undated".into(),
                title: "某天想看的书单".into(),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let thu_morning = Clock::fixed(at("2026-11-15T08:30"));
    occurrences::reconcile(&mut data, thu_morning.today(), &thu_morning.utc).unwrap();

    let todos = query::day_todos(&data, thu_morning.today(), thu_morning.now);
    // 1. 周三未完成且无截止日期 due 的计划事项保留在 carryover，不退回 available 池。
    assert_eq!(todos.carryover, vec!["wed-plan-1", "wed-plan-2"]);
    assert!(!todos.available.contains(&"wed-plan-1".to_owned()));
    assert!(!todos.available.contains(&"wed-plan-2".to_owned()));

    // 2. 休假 10 天的每日习惯折叠为单条中断摘要（missed_days = 10），不展开为 10 张逾期卡片。
    assert_eq!(todos.repeating_overdue.len(), 1);
    assert!(todos.overdue.is_empty());
    assert_eq!(todos.routine_interruptions.len(), 1);
    assert_eq!(todos.routine_interruptions[0].missed_days, 10);
    assert_eq!(todos.routine_interruptions[0].missed_task_ids.len(), 10);

    // 3. 执行「今日重新续上」归结 10 天历史中断，并返回今日实例。
    let mut ed = Editor::new(&mut data, thu_morning.clone());
    let resumed_today = ed.resume_routine("rtn-read", thu_morning.today()).unwrap();
    assert_eq!(
        resumed_today.as_deref(),
        Some("task-occ-rtn-read-2026-11-15")
    );
    let moved = ed.rollover_carryover_tasks(thu_morning.today()).unwrap();
    assert_eq!(moved, 2);

    let after = query::day_todos(&data, thu_morning.today(), thu_morning.now);
    assert!(after.repeating_overdue.is_empty());
    assert!(after.routine_interruptions.is_empty());
    assert!(after.carryover.is_empty());
    assert_eq!(after.planned, vec!["wed-plan-1", "wed-plan-2"]);
}

#[test]
fn migration_preserves_legacy_entry_identity_outcomes_and_user_schedule() {
    let mut data = data_with_daily();
    for (date, status) in [
        ("2026-10-05", EntryStatus::Done),
        ("2026-10-06", EntryStatus::Skipped),
        ("2026-10-07", EntryStatus::Cancelled),
    ] {
        data.entries.push(Entry {
            id: format!("ent-old-{date}"),
            routine_id: Some("rtn-daily".into()),
            occurrence: Some(date.into()),
            start: format!("{date}T09:10"),
            end: format!("{date}T09:45"),
            status,
            note: "保留的日程备注".into(),
            actual_minutes: Some(33),
            confirmed_at: Some(clock().utc.clone()),
            created_at: "old-created".into(),
            updated_at: "old-updated".into(),
            ..Default::default()
        });
    }
    let original_entries = data.entries.clone();
    generate(&mut data);
    for original in original_entries {
        let entry = data.entry(&original.id).unwrap();
        assert_eq!(
            (
                &entry.start,
                &entry.end,
                entry.status,
                &entry.note,
                entry.actual_minutes
            ),
            (
                &original.start,
                &original.end,
                original.status,
                &original.note,
                original.actual_minutes
            )
        );
        assert_eq!(entry.confirmed_at, original.confirmed_at);
        let task = data.task(entry.task_id.as_deref().unwrap()).unwrap();
        let expected = match original.status {
            EntryStatus::Done => TaskStatus::Done,
            EntryStatus::Skipped => TaskStatus::Failed,
            _ => TaskStatus::Cancelled,
        };
        assert_eq!(task.status, expected);
    }
    let before = data.clone();
    generate(&mut data);
    assert_eq!(before, data);
}

#[test]
fn shared_template_is_retained_and_instances_own_their_execution() {
    let mut data = data_with_daily();
    data.routines[0].task_id = Some("task-template".into());
    data.tasks.push(Task {
        id: "task-template".into(),
        title: "原任务".into(),
        note: "附件关联和正文保留".into(),
        status: TaskStatus::Done,
        completed_at: Some("original-completed".into()),
        steps: vec![Step {
            id: "step-original".into(),
            title: "阅读".into(),
            done: true,
        }],
        ..Default::default()
    });
    generate(&mut data);
    let original = data.task("task-template").unwrap();
    assert_eq!(original.status, TaskStatus::Done);
    assert_eq!(original.completed_at.as_deref(), Some("original-completed"));
    assert!(original.steps[0].done);
    assert!(original.recurrence_template);
    assert!(!query::is_visible_task(original));
    let instance = occurrences::task_for(&data, "rtn-daily", clock().today()).unwrap();
    assert_eq!(instance.note, original.note);
    assert_eq!(instance.status, TaskStatus::Todo);
    assert!(!instance.steps[0].done);
}

#[test]
fn same_title_never_hides_or_repurposes_an_unlinked_old_task() {
    let mut data = data_with_daily();
    let original = Task {
        id: "task-independent".into(),
        title: daily().title,
        note: "独立待办".into(),
        ..Default::default()
    };
    data.tasks.push(original.clone());
    generate(&mut data);
    assert_eq!(data.task(&original.id).unwrap(), &original);
    assert!(query::is_visible_task(data.task(&original.id).unwrap()));
    assert!(query::is_actionable_task(
        data.task(&original.id).unwrap(),
        clock().now
    ));
}

#[test]
fn rescheduling_an_instance_removes_its_virtual_fixed_block() {
    let mut data = data_with_daily();
    data.routines[0].time = Some("07:00".into());
    generate(&mut data);
    let id = occurrences::task_id("rtn-daily", clock().today());
    let before = query::day_slots(&data, clock().today(), clock().now);
    assert_eq!(before.len(), 1);
    assert_eq!(before[0].task_id.as_deref(), Some(id.as_str()));
    let physical = Editor::new(&mut data, clock())
        .schedule_task(&id, "2026-10-09T16:00", "2026-10-09T16:20")
        .unwrap();
    assert!(query::day_slots(&data, clock().today(), clock().now).is_empty());
    let next_day = query::day_slots(&data, day("2026-10-09"), clock().now);
    assert_eq!(
        next_day
            .iter()
            .filter(|slot| slot.task_id.as_deref() == Some(id.as_str()))
            .count(),
        1
    );
    assert!(next_day
        .iter()
        .any(|slot| slot.entry_id.as_deref() == Some(physical.as_str())));
}

#[test]
fn confirming_legacy_occurrence_updates_its_independent_task_only() {
    let mut data = data_with_daily();
    generate(&mut data);
    let old = occurrences::task_id("rtn-daily", day("2026-10-07"));
    let today = occurrences::task_id("rtn-daily", clock().today());
    let mut editor = Editor::new(&mut data, clock());
    let id = editor
        .confirm("rtn-daily@2026-10-07", EntryStatus::Skipped)
        .unwrap();
    let again = editor
        .confirm("rtn-daily@2026-10-07", EntryStatus::Skipped)
        .unwrap();
    assert_eq!(id, again);
    assert_eq!(editor.data.task(&old).unwrap().status, TaskStatus::Failed);
    assert_eq!(editor.data.task(&today).unwrap().status, TaskStatus::Todo);
    assert_eq!(
        editor
            .data
            .entries
            .iter()
            .filter(|entry| entry.id == id)
            .count(),
        1
    );
}

#[test]
fn invalid_occurrence_does_not_leave_an_instance_or_entry() {
    let mut data = data_with_daily();
    let before = data.clone();
    assert!(Editor::new(&mut data, clock())
        .materialize("rtn-daily", day("2026-10-01"))
        .is_err());
    assert_eq!(before, data);
    assert!(Editor::new(&mut data, clock())
        .materialize_task("rtn-daily", day("2026-10-01"))
        .is_err());
    assert_eq!(before, data);
}

#[test]
fn old_history_is_bounded_and_pending_range_is_explicit() {
    let mut data = data_with_daily();
    data.routines[0].start_date = "1900-01-01".into();
    let count = occurrences::reconcile(&mut data, clock().today(), &clock().utc).unwrap();
    assert!(count <= occurrences::MATERIALIZATION_LIMIT);
    assert!(count <= occurrences::HISTORY_BATCH_LIMIT + (occurrences::FUTURE_DAYS as usize + 1));
    assert!(occurrences::task_for(&data, "rtn-daily", clock().today()).is_some());
    let pending = data
        .occurrence_backlog
        .iter()
        .find(|pending| pending.routine_id == "rtn-daily")
        .unwrap()
        .clone();
    assert!(pending.from.as_str() > "1900-01-01");
    assert_eq!(pending.to, "2026-10-07");
    generate(&mut data);
    let advanced = data
        .occurrence_backlog
        .iter()
        .find(|pending| pending.routine_id == "rtn-daily")
        .unwrap();
    assert!(advanced.from > pending.from);
}

#[test]
fn purged_occurrence_is_not_recreated_and_keeps_detached_entry_history() {
    let mut data = data_with_daily();
    generate(&mut data);
    let id = occurrences::task_id("rtn-daily", clock().today());
    let mut editor = Editor::new(&mut data, clock());
    let entry = editor.materialize("rtn-daily", clock().today()).unwrap();
    editor.delete(&id, false).unwrap();
    editor.purge(&id).unwrap();
    generate(&mut data);
    assert!(data.task(&id).is_none());
    let history = data.entry(&entry).unwrap();
    assert!(history.task_id.is_none());
    assert_eq!(history.detached_task_title.as_deref(), Some("每天阅读"));
}

#[test]
fn daily_life_has_no_actionable_task_instances() {
    let mut data = AgendaData::default();
    let routine = Editor::new(&mut data, clock())
        .create_routine(RoutineDraft {
            title: "睡眠".into(),
            schedule_type: ScheduleType::DailyLife,
            rule: "FREQ=DAILY".into(),
            time: Some("23:00".into()),
            duration_minutes: Some(480),
            ..Default::default()
        })
        .unwrap();
    assert!(data.tasks.is_empty());
    let slots = query::day_slots(&data, clock().today(), clock().now);
    assert!(slots
        .iter()
        .any(|slot| slot.routine_id.as_deref() == Some(routine.as_str())));
}

#[test]
fn future_occurrence_cache_does_not_change_goal_progress_denominator() {
    let mut data = data_with_daily();
    data.routines[0].goal_id = Some("goal-reading".into());
    data.routines[0].project_id = Some("project-reading".into());
    data.routines[0].task_id = Some("task-template".into());
    data.goals.push(Goal {
        id: "goal-reading".into(),
        wish_id: Some("wish-learning".into()),
        ..Default::default()
    });
    data.wishes.push(Wish {
        id: "wish-learning".into(),
        ..Default::default()
    });
    data.tasks.push(Task {
        id: "task-template".into(),
        title: "保留的重复模板".into(),
        recurrence_template: true,
        goal_id: Some("goal-reading".into()),
        ..Default::default()
    });
    data.tasks.push(Task {
        id: "task-future-plan".into(),
        title: "普通未来目标任务".into(),
        start: Some("2026-11-01T00:00".into()),
        goal_id: Some("goal-reading".into()),
        ..Default::default()
    });
    occurrences::materialize_between(&mut data, day("2026-10-06"), clock().today(), &clock().utc)
        .unwrap();
    let mut editor = Editor::new(&mut data, clock());
    let completed = editor.materialize("rtn-daily", day("2026-10-06")).unwrap();
    editor
        .set_entry_status(&completed, EntryStatus::Done, Some(20))
        .unwrap();
    let before = query::goal_progress(&data, "goal-reading", clock().now);
    assert_eq!(
        (before.tasks_total, before.tasks_done, before.tasks_open),
        (4, 1, 3)
    );
    assert_eq!(before.invested_minutes, 20);
    let wish_before = query::wish_progress(&data, "wish-learning", clock().now);

    generate(&mut data);
    assert!(
        data.tasks.len() > 40,
        "future scheduling cache was populated"
    );
    let after = query::goal_progress(&data, "goal-reading", clock().now);
    assert_eq!(
        after, before,
        "cache population must not move goal progress"
    );
    assert_eq!(after.ratio(), 0.25);
    assert_eq!(
        query::wish_progress(&data, "wish-learning", clock().now),
        wish_before
    );
    let project_open = data
        .tasks
        .iter()
        .filter(|task| {
            query::is_actionable_task(task, clock().now)
                && task.project_id.as_deref() == Some("project-reading")
        })
        .count();
    assert_eq!(project_open, 2);

    let next_day = query::goal_progress(&data, "goal-reading", at("2026-10-09T00:00"));
    assert_eq!(next_day.tasks_total, before.tasks_total + 1);
    assert_eq!(next_day.tasks_open, before.tasks_open + 1);
}

#[test]
fn direct_next_date_agrees_with_recurrence_rules() {
    for (wire, anchor) in [
        ("FREQ=DAILY;INTERVAL=3", "2026-01-01"),
        ("FREQ=WEEKLY;INTERVAL=2;BYDAY=SU,MO,FR", "2026-01-03"),
        ("FREQ=MONTHLY;BYMONTHDAY=31", "2026-01-31"),
        ("FREQ=YEARLY", "2026-03-18"),
        ("FREQ=YEARLY;BYMONTH=5;BYMONTHDAY=20", "2026-01-01"),
    ] {
        let rule = recur::parse(wire).unwrap();
        let anchor = day(anchor);
        let expected = recur::dates_between(&rule, anchor, day("2026-01-01"), day("2026-05-31"));
        let mut cursor = day("2026-01-01");
        let mut actual = Vec::new();
        while let Some(next) =
            recur::next_on_or_after(&rule, anchor, cursor).filter(|date| *date <= day("2026-05-31"))
        {
            actual.push(next);
            cursor = time::add_days(next, 1);
        }
        assert_eq!(actual, expected, "{wire}");
    }
}
