use chrono::NaiveDateTime;
use serde_json::json;

use super::model::*;
use super::ops::*;
use super::{batch, planner, query, time, weekly};

fn at(value: &str) -> NaiveDateTime {
    time::parse_stamp(value).unwrap()
}

fn editor<'a>(data: &'a mut AgendaData, now: &str) -> Editor<'a> {
    Editor::new(data, Clock::fixed(at(now)))
}

fn patch(value: serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
    value.as_object().unwrap().clone()
}

fn life_routine(ed: &mut Editor<'_>) -> String {
    ed.create_routine(RoutineDraft {
        schedule_type: ScheduleType::DailyLife,
        title: "睡觉".into(),
        rule: "FREQ=DAILY".into(),
        start_date: Some("2026-10-01".into()),
        time: Some("23:00".into()),
        duration_minutes: Some(480),
        ..Default::default()
    })
    .unwrap()
}

#[test]
fn old_agenda_entries_and_routines_default_to_standard() {
    let data: AgendaData = serde_json::from_value(json!({
        "entries": [{
            "id": "ent-old",
            "title": "旧日程",
            "start": "2026-10-08T09:00",
            "end": "2026-10-08T10:00",
            "status": "planned"
        }],
        "routines": [{
            "id": "rtn-old",
            "title": "旧习惯",
            "rule": "FREQ=DAILY",
            "start_date": "2026-10-01",
            "duration_minutes": 30
        }]
    }))
    .unwrap();

    assert_eq!(data.entries[0].schedule_type, ScheduleType::Standard);
    assert_eq!(data.routines[0].schedule_type, ScheduleType::Standard);
    assert!(data.entries[0].schedule_type.tracks_completion());
}

#[test]
fn batch_accepts_camel_case_schedule_type_for_custom_daily_life_routines() {
    let mut data = AgendaData::default();
    let mut ed = editor(&mut data, "2026-10-08T08:00");
    batch::run(
        &mut ed,
        &[json!({
            "op": "create",
            "kind": "routine",
            "title": "周末打游戏",
            "scheduleType": "daily_life",
            "rule": "FREQ=WEEKLY;BYDAY=SA,SU",
            "time": "20:00",
            "duration_minutes": 90
        })],
    )
    .unwrap();

    assert_eq!(ed.data.routines.len(), 1);
    assert_eq!(ed.data.routines[0].title, "周末打游戏");
    assert_eq!(ed.data.routines[0].schedule_type, ScheduleType::DailyLife);
}

#[test]
fn daily_life_requires_timed_standalone_schedules() {
    let mut data = AgendaData::default();
    let mut ed = editor(&mut data, "2026-10-08T08:00");
    let task_id = ed
        .create_task(TaskDraft {
            title: "写报告".into(),
            ..Default::default()
        })
        .unwrap();

    assert!(ed
        .create_entry(EntryDraft {
            schedule_type: ScheduleType::DailyLife,
            task_id: Some(task_id),
            title: "休息".into(),
            start: "2026-10-08T09:00".into(),
            end: "2026-10-08T10:00".into(),
            ..Default::default()
        })
        .is_err());
    assert!(ed
        .create_entry(EntryDraft {
            schedule_type: ScheduleType::DailyLife,
            title: "休息".into(),
            start: "2026-10-08".into(),
            end: "2026-10-08".into(),
            all_day: true,
            ..Default::default()
        })
        .is_err());
    assert!(ed
        .create_routine(RoutineDraft {
            schedule_type: ScheduleType::DailyLife,
            title: "睡觉".into(),
            rule: "FREQ=DAILY".into(),
            ..Default::default()
        })
        .is_err());
    assert!(ed.data.entries.is_empty());
    assert!(ed.data.routines.is_empty());
}

#[test]
fn daily_life_type_clears_completion_and_rejects_task_links() {
    let mut data = AgendaData::default();
    let mut ed = editor(&mut data, "2026-10-08T12:00");
    let entry_id = ed
        .create_entry(EntryDraft {
            title: "午休".into(),
            start: "2026-10-08T09:00".into(),
            end: "2026-10-08T10:00".into(),
            ..Default::default()
        })
        .unwrap();
    ed.set_entry_status(&entry_id, EntryStatus::Done, Some(35))
        .unwrap();
    ed.update(&entry_id, &patch(json!({"schedule_type": "daily_life"})))
        .unwrap();

    let entry = ed.data.entry(&entry_id).unwrap();
    assert_eq!(entry.schedule_type, ScheduleType::DailyLife);
    assert_eq!(entry.status, EntryStatus::Planned);
    assert_eq!(entry.actual_minutes, None);
    assert_eq!(entry.confirmed_at, None);
    assert!(ed
        .set_entry_status(&entry_id, EntryStatus::Done, None)
        .is_err());

    let task_id = ed
        .create_task(TaskDraft {
            title: "后续任务".into(),
            ..Default::default()
        })
        .unwrap();
    assert!(ed.link(&entry_id, Some(&task_id)).is_err());
    assert_eq!(ed.data.entry(&entry_id).unwrap().task_id, None);
    assert!(ed
        .update(&entry_id, &patch(json!({"schedule_type": "standard"})))
        .is_ok());
    assert!(ed.link(&entry_id, Some(&task_id)).is_ok());
}

#[test]
fn daily_life_repeat_materializes_without_confirmation_or_completion() {
    let mut data = AgendaData::default();
    let routine_id = {
        let mut ed = editor(&mut data, "2026-10-08T10:00");
        life_routine(&mut ed)
    };
    let date = time::parse_date("2026-10-07").unwrap();
    let now = at("2026-10-08T10:00");
    let key = format!("{routine_id}@2026-10-07");
    let previous_night = query::day_slots(&data, date.succ_opt().unwrap(), now)
        .into_iter()
        .find(|slot| slot.key == key)
        .unwrap();
    assert_eq!(previous_night.schedule_type, ScheduleType::DailyLife);
    assert_eq!(time::stamp(previous_night.start), "2026-10-07T23:00");
    assert_eq!(time::stamp(previous_night.end), "2026-10-08T07:00");
    assert!(previous_night.time_passed);
    assert!(!previous_night.needs_confirm);
    assert!(query::confirm_queue(&data, now).is_empty());
    assert!(
        query::routine_stats(&data, data.routine(&routine_id).unwrap(), now.date())
            .recent
            .is_empty()
    );
    let nudges = query::nudges(&data, at("2026-10-08T07:05"), at("2026-10-08T08:00"));
    assert!(!nudges
        .iter()
        .any(|nudge| matches!(nudge, query::Nudge::Confirm { .. })));

    let mut ed = editor(&mut data, "2026-10-08T10:00");
    assert!(ed.confirm(&key, EntryStatus::Done).is_err());
    assert!(ed.data.entries.is_empty(), "拒绝确认不能先落地虚拟发生");
    assert!(batch::run(&mut ed, &[json!({"op": "complete_block", "id": key})]).is_err());
    assert!(
        ed.data.entries.is_empty(),
        "complete_block 失败不能留下落地记录"
    );
    let cancelled = ed.confirm(&key, EntryStatus::Cancelled).unwrap();
    let entry = ed.data.entry(&cancelled).unwrap();
    assert_eq!(entry.schedule_type, ScheduleType::DailyLife);
    assert_eq!(entry.status, EntryStatus::Cancelled);
}

#[test]
fn moving_a_materialized_daily_life_occurrence_keeps_its_type_and_override() {
    let mut data = AgendaData::default();
    let routine_id = {
        let mut ed = editor(&mut data, "2026-10-07T20:00");
        life_routine(&mut ed)
    };
    let date = time::parse_date("2026-10-07").unwrap();
    let occurrence_id = {
        let mut ed = editor(&mut data, "2026-10-07T20:00");
        let id = ed.materialize(&routine_id, date).unwrap();
        ed.move_entry(&id, at("2026-10-07T22:00"), at("2026-10-08T06:00"))
            .unwrap();
        id
    };

    let moved = query::slot_by_key(&data, &occurrence_id, at("2026-10-08T08:00")).unwrap();
    assert_eq!(moved.schedule_type, ScheduleType::DailyLife);
    assert_eq!(time::stamp(moved.start), "2026-10-07T22:00");
    assert_eq!(time::stamp(moved.end), "2026-10-08T06:00");
    assert!(!moved.needs_confirm);
    let slots = query::day_slots(&data, date, at("2026-10-08T08:00"));
    assert!(slots.iter().any(|slot| slot.key == occurrence_id));
    assert!(!slots
        .iter()
        .any(|slot| slot.key == format!("{routine_id}@2026-10-07")));
}

#[test]
fn daily_life_cross_midnight_blocks_reserve_time_but_do_not_count_as_done() {
    let mut data = AgendaData::default();
    data.settings.work_start = "06:00".into();
    data.settings.work_end = "09:00".into();
    {
        let mut ed = editor(&mut data, "2026-10-08T06:00");
        life_routine(&mut ed);
        ed.create_entry(EntryDraft {
            title: "写代码".into(),
            start: "2026-10-08T08:00".into(),
            end: "2026-10-08T09:00".into(),
            ..Default::default()
        })
        .unwrap();
    }

    let now = at("2026-10-08T06:00");
    let day = time::parse_date("2026-10-08").unwrap();
    let summary = query::range_summary(&data, day, day, now);
    assert_eq!(
        summary[0].busy_minutes, 540,
        "按日统计跨午夜时段与当晚睡眠及任务时长"
    );
    assert_eq!(summary[0].done, 0);
    let (busy, capacity) = planner::day_load(&data, day, now);
    assert_eq!((busy, capacity), (120, 180));
    let free = planner::free_slots(
        &data,
        day,
        now,
        Some((at("2026-10-08T06:00"), at("2026-10-08T09:00"))),
        30,
    );
    assert_eq!(free.len(), 1);
    assert_eq!(time::stamp(free[0].start), "2026-10-08T07:00");
    assert_eq!(time::stamp(free[0].end), "2026-10-08T08:00");
}

#[test]
fn weekly_progress_excludes_daily_life_but_keeps_its_planned_minutes() {
    let mut data = AgendaData::default();
    {
        let mut ed = editor(&mut data, "2026-10-08T08:00");
        ed.create_entry(EntryDraft {
            schedule_type: ScheduleType::DailyLife,
            title: "游戏".into(),
            start: "2026-10-08T09:00".into(),
            end: "2026-10-08T10:00".into(),
            ..Default::default()
        })
        .unwrap();
        let standard = ed
            .create_entry(EntryDraft {
                title: "整理资料".into(),
                start: "2026-10-08T10:00".into(),
                end: "2026-10-08T11:00".into(),
                ..Default::default()
            })
            .unwrap();
        ed.set_entry_status(&standard, EntryStatus::Done, Some(60))
            .unwrap();
    }

    let day = time::parse_date("2026-10-08").unwrap();
    let plan = weekly::plan(&data, day, at("2026-10-08T12:00"));
    assert_eq!(plan.summary.item_count, 2);
    assert_eq!(plan.summary.tracked_count, 1);
    assert_eq!(plan.summary.completed_count, 1);
    assert_eq!(plan.summary.progress_percent, 100);
    assert_eq!(plan.summary.planned_minutes, 120);
    assert_eq!(plan.summary.actual_minutes, 60);
    assert!(plan.days.iter().flat_map(|day| &day.items).any(|item| {
        item.schedule_type == ScheduleType::DailyLife
            && !item.completed
            && item.planned_minutes == 60
    }));
}
