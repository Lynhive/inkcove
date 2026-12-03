use super::*;
use crate::ui::draw::DrawCmd;
use mochi_core::agenda::{Clock, Editor, EntryDraft, TaskDraft};

fn day(s: &str) -> NaiveDate {
    at::parse_date(s).unwrap()
}

#[test]
fn loose_times_accept_natural_language_and_bare_clock() {
    let today = day("2026-09-26");
    assert_eq!(
        parse_when("2026-09-28 14:00", today, today),
        Some((day("2026-09-28"), NaiveTime::from_hms_opt(14, 0, 0)))
    );
    assert_eq!(
        parse_when("15:30", day("2026-10-01"), today),
        Some((day("2026-10-01"), NaiveTime::from_hms_opt(15, 30, 0)))
    );
    assert_eq!(
        parse_when("明天 下午3点", today, today),
        Some((day("2026-09-27"), NaiveTime::from_hms_opt(15, 0, 0)))
    );
    assert_eq!(when_due("周五", today).as_deref(), Some("2026-10-02"));
    assert_eq!(parse_when("随便", today, today), None);
    assert_eq!(minutes_of("1.5h"), Ok(Some(90)));
    assert_eq!(
        parse_rule("每周一三").as_deref(),
        Some("FREQ=WEEKLY;BYDAY=MO,WE")
    );
}

#[test]
fn edits_only_send_changed_fields_and_moving_start_keeps_length() {
    let mut data = AgendaData::default();
    let now = at::parse_stamp("2026-09-26T08:00").unwrap();
    let mut ed = Editor::new(&mut data, Clock::fixed(now));
    let task = ed
        .create_task(TaskDraft {
            title: "数学作业".into(),
            ..Default::default()
        })
        .unwrap();
    let entry = ed
        .create_entry(EntryDraft {
            task_id: Some(task.clone()),
            start: "2026-09-26T19:00".into(),
            end: "2026-09-26T20:30".into(),
            ..Default::default()
        })
        .unwrap();
    let mut panel = Panel::open(&data, &task).unwrap();
    assert!(panel.changes(&data, now.date()).unwrap().is_empty());
    panel.field_mut(Field::Due).unwrap().set_text("明天 18:00");
    let patch = panel.changes(&data, now.date()).unwrap();
    assert_eq!(patch.len(), 1);
    assert_eq!(patch["due"], json!("2026-09-27T18:00"));

    let mut panel = Panel::open(&data, &entry).unwrap();
    assert!(!panel.has(Field::Title), "关联任务的时间块不维护自己的标题");
    panel.field_mut(Field::Start).unwrap().set_text("20:00");
    let patch = panel.changes(&data, now.date()).unwrap();
    assert_eq!(patch["start"], json!("2026-09-26T20:00"));
    assert_eq!(patch["end"], json!("2026-09-26T21:30"));
}

#[test]
fn new_entry_from_a_dragged_span_becomes_a_create_op() {
    let today = day("2026-09-26");
    let start = at::parse_stamp("2026-09-26T14:00").unwrap();
    let mut panel = Panel::new_record(
        Kind::Entry,
        today,
        Some((start, start + chrono::Duration::minutes(30))),
        None,
    );
    assert!(panel.create_op(today).is_err());
    panel.field_mut(Field::Title).unwrap().set_text("开会");
    let op = panel.create_op(today).unwrap();
    assert_eq!(op["start"], json!("2026-09-26T14:00"));
    assert_eq!(op["end"], json!("2026-09-26T14:30"));
    assert_eq!(op["kind"], json!("entry"));
}

#[test]
fn panel_header_exposes_dock_before_close() {
    let today = day("2026-10-08");
    let mut panel = Panel::new_record(Kind::Task, today, None, None);
    let data = AgendaData::default();
    let state = State::default();
    let mut layout = Layout::default();
    let mut list = DrawList::default();
    let area = Rect::new(300.0, 40.0, 620.0, 700.0);
    let palette = *theme::tokens().palette(false);

    paint(
        &mut list,
        area,
        &state,
        &mut panel,
        &data,
        &mut layout,
        None,
        &palette,
    );

    assert!(list.cmds().iter().any(|command| matches!(
        command,
        DrawCmd::Surface { rect, radius, color }
            if *rect == area && *radius == 0.0 && *color == palette.background
    )));

    let dock_hit = super::super::Hit::Panel(Hit::ToggleDocked);
    let close_hit = super::super::Hit::Panel(Hit::Close);
    let dock = layout
        .rect_of(&dock_hit)
        .expect("dock control has a hit target");
    let close = layout
        .rect_of(&close_hit)
        .expect("close control has a hit target");
    assert!(dock.left < close.left && dock.right <= close.left);
    assert_eq!(
        layout.hit(
            (dock.left + dock.right) / 2.0,
            (dock.top + dock.bottom) / 2.0
        ),
        Some(dock_hit)
    );
}

#[test]
fn goal_dates_can_be_created_edited_and_cleared_without_changing_routine_rules() {
    let today = day("2026-10-06");
    let mut panel = Panel::new_record(Kind::Goal, today, None, None);
    panel.field_mut(Field::Title).unwrap().set_text("学习算法");
    panel
        .field_mut(Field::StartDate)
        .unwrap()
        .set_text("2026-10-01");
    panel
        .field_mut(Field::TargetDate)
        .unwrap()
        .set_text("2026-10-31");
    let op = panel.create_op(today).unwrap();
    assert_eq!(op["start_date"], json!("2026-10-01"));
    assert_eq!(op["target_date"], json!("2026-10-31"));
    let mut data = AgendaData::default();
    data.goals.push(core::Goal {
        id: "goal-dates".into(),
        title: "学习算法".into(),
        start_date: Some("2026-10-01".into()),
        target_date: Some("2026-10-31".into()),
        ..Default::default()
    });
    let mut panel = Panel::open(&data, "goal-dates").unwrap();
    panel.field_mut(Field::StartDate).unwrap().clear();
    let patch = panel.changes(&data, today).unwrap();
    assert_eq!(patch.len(), 1);
    assert!(patch["start_date"].is_null());
    let routine = core::Routine {
        id: "rtn-dates".into(),
        start_date: "2026-10-01".into(),
        ..Default::default()
    };
    data.routines.push(routine);
    let mut panel = Panel::open(&data, "rtn-dates").unwrap();
    panel.field_mut(Field::StartDate).unwrap().clear();
    assert!(panel.changes(&data, today).is_err());
}

#[test]
fn daily_life_entry_and_routine_create_ops_keep_type_and_sleep_duration() {
    let today = day("2026-10-08");
    let start = at::parse_stamp("2026-10-08T22:00").unwrap();
    let mut entry = Panel::new_record(
        Kind::Entry,
        today,
        Some((start, start + chrono::Duration::minutes(30))),
        None,
    );
    entry.apply_daily_life_preset("睡觉", 480, today);
    let entry_op = entry.create_op(today).unwrap();
    assert_eq!(entry_op["schedule_type"], json!("daily_life"));
    assert_eq!(entry_op["start"], json!("2026-10-08T22:00"));
    assert_eq!(entry_op["end"], json!("2026-10-09T06:00"));
    assert_eq!(entry_op["all_day"], json!(false));
    assert_eq!(
        at::parse_stamp(entry_op["end"].as_str().unwrap()).unwrap()
            - at::parse_stamp(entry_op["start"].as_str().unwrap()).unwrap(),
        chrono::Duration::minutes(480)
    );
    assert!(entry_op.get("status").is_none());
    assert!(entry_op.get("actual_minutes").is_none());

    let mut routine = Panel::new_record(Kind::Routine, today, None, None);
    routine.apply_daily_life_preset("睡觉", 480, today);
    routine.field_mut(Field::Time).unwrap().set_text("22:00");
    let routine_op = routine.create_op(today).unwrap();
    assert_eq!(routine_op["schedule_type"], json!("daily_life"));
    assert_eq!(routine_op["time"], json!("22:00"));
    assert_eq!(routine_op["duration_minutes"], json!(480));
    assert!(routine_op.get("status").is_none());
    assert!(routine_op.get("actual_minutes").is_none());
}

#[test]
fn daily_life_recent_presets_are_deduplicated_and_existing_entry_stays_editable() {
    let today = day("2026-10-08");
    let data = AgendaData {
        entries: vec![
            core::Entry {
                id: "ent-custom-a".into(),
                title: "午间散步".into(),
                schedule_type: core::ScheduleType::DailyLife,
                start: "2026-10-08T12:00".into(),
                end: "2026-10-08T12:40".into(),
                updated_at: "2026-10-08T12:00".into(),
                ..Default::default()
            },
            core::Entry {
                id: "ent-custom-b".into(),
                title: "午间散步".into(),
                schedule_type: core::ScheduleType::DailyLife,
                start: "2026-10-07T12:00".into(),
                end: "2026-10-07T12:40".into(),
                updated_at: "2026-10-07T12:00".into(),
                ..Default::default()
            },
        ],
        routines: vec![
            core::Routine {
                id: "rtn-custom".into(),
                title: "午间散步".into(),
                schedule_type: core::ScheduleType::DailyLife,
                duration_minutes: 40,
                time: Some("12:00".into()),
                updated_at: "2026-10-06T12:00".into(),
                ..Default::default()
            },
            core::Routine {
                id: "rtn-archived".into(),
                title: "已归档作息".into(),
                schedule_type: core::ScheduleType::DailyLife,
                duration_minutes: 25,
                archived_at: Some("2026-10-05T12:00".into()),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let mut panel = Panel::open(&data, "ent-custom-a").unwrap();
    assert_eq!(panel.schedule_type, core::ScheduleType::DailyLife);
    assert!(!panel.has(Field::Actual));
    panel.field_mut(Field::End).unwrap().set_text("13:00");
    let edit = panel.changes(&data, today).unwrap();
    assert_eq!(edit["end"], json!("2026-10-08T13:00"));
    assert!(edit.get("schedule_type").is_none());

    let mut list = DrawList::default();
    let mut layout = Layout::default();
    paint(
        &mut list,
        Rect::new(0.0, 0.0, 420.0, 1_500.0),
        &State::default(),
        &mut panel,
        &data,
        &mut layout,
        None,
        &theme::configured_palette(false),
    );
    let suggestion = Hit::DailyLifePreset {
        title: "午间散步".into(),
        duration_minutes: 40,
    };
    assert_eq!(
        layout
            .entries
            .iter()
            .filter(|(_, hit)| *hit == crate::ui::agenda::Hit::Panel(suggestion.clone()))
            .count(),
        1,
        "same custom title and duration should appear only once"
    );
    assert!(layout.entries.iter().all(|(_, hit)| *hit
        != crate::ui::agenda::Hit::Panel(Hit::DailyLifePreset {
            title: "已归档作息".into(),
            duration_minutes: 25,
        })));

    let cancel = crate::ui::agenda::Hit::Panel(Hit::EntryStatus(EntryStatus::Cancelled));
    let done = crate::ui::agenda::Hit::Panel(Hit::EntryStatus(EntryStatus::Done));
    let skipped = crate::ui::agenda::Hit::Panel(Hit::EntryStatus(EntryStatus::Skipped));
    let complete_task = crate::ui::agenda::Hit::Panel(Hit::CompleteBlockAndTask);
    assert!(layout.rect_of(&cancel).is_some());
    assert!(layout.rect_of(&done).is_none());
    assert!(layout.rect_of(&skipped).is_none());
    assert!(layout.rect_of(&complete_task).is_none());

    let mut routine_panel = Panel::open(&data, "rtn-custom").unwrap();
    let mut routine_list = DrawList::default();
    let mut routine_layout = Layout::default();
    paint(
        &mut routine_list,
        Rect::new(0.0, 0.0, 420.0, 1_500.0),
        &State::default(),
        &mut routine_panel,
        &data,
        &mut routine_layout,
        None,
        &theme::configured_palette(false),
    );
    assert!(routine_layout
        .rect_of(&crate::ui::agenda::Hit::Panel(Hit::RoutineActive(true)))
        .is_some());
    assert!(routine_layout
        .rect_of(&crate::ui::agenda::Hit::Panel(Hit::RoutineActive(false)))
        .is_some());
}

#[test]
fn countdown_panel_creates_edits_and_requires_target_date() {
    let today = day("2026-11-23");
    let mut panel = Panel::new_record(Kind::Countdown, today, None, None);
    panel.field_mut(Field::Title).unwrap().set_text("考研初试");
    panel
        .field_mut(Field::TargetDate)
        .unwrap()
        .set_text("2026-12-20");
    panel.picks.repeat = core::CountdownRepeat::Yearly;
    panel.picks.pinned = true;
    let op = panel.create_op(today).unwrap();
    assert_eq!(op["kind"], json!("countdown"));
    assert_eq!(op["title"], json!("考研初试"));
    assert_eq!(op["target_date"], json!("2026-12-20"));
    assert_eq!(op["repeat"], json!("yearly"));
    assert_eq!(op["pinned"], json!(true));

    let mut data = AgendaData::default();
    data.countdowns.push(core::Countdown {
        id: "cd-1".into(),
        title: "考研初试".into(),
        target_date: "2026-12-20".into(),
        repeat: core::CountdownRepeat::Once,
        pinned: false,
        ..Default::default()
    });
    let mut edit = Panel::open(&data, "cd-1").unwrap();
    edit.field_mut(Field::TargetDate).unwrap().clear();
    assert!(edit.changes(&data, today).is_err());
    edit.field_mut(Field::TargetDate)
        .unwrap()
        .set_text("2026-12-25");
    let patch = edit.changes(&data, today).unwrap();
    assert_eq!(patch["target_date"], json!("2026-12-25"));
}
