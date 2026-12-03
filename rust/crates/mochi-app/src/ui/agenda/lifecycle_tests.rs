//! 默认待办、显式历史、首页与日历的生命周期一致性。

use super::*;
use crate::ui::draw::DrawCmd;
use crate::ui::today_schedule::{TodaySchedule, TodayTarget};

fn now() -> NaiveDateTime {
    at::parse_stamp("2026-10-08T12:00").unwrap()
}
fn state() -> State {
    State {
        now: now(),
        date: now().date(),
        month: now().date(),
        ..State::default()
    }
}
fn task(id: &str, status: TaskStatus, start: Option<&str>, due: Option<&str>) -> core::Task {
    core::Task {
        id: id.into(),
        title: id.into(),
        status,
        start: start.map(str::to_owned),
        due: due.map(str::to_owned),
        ..core::Task::default()
    }
}
fn sample() -> AgendaData {
    let mut repeating = task(
        "repeat-old",
        TaskStatus::Todo,
        Some("2026-10-07T00:00"),
        Some("2026-10-07T23:59"),
    );
    repeating.routine_id = Some("rtn-reading".into());
    repeating.occurrence = Some("2026-10-07".into());
    let mut done = task("done", TaskStatus::Done, None, Some("2026-10-08T18:00"));
    done.completed_at = Some("2026-10-08T10:00".into());
    AgendaData {
        tasks: vec![
            task(
                "available",
                TaskStatus::Todo,
                Some("2026-10-08T00:00"),
                None,
            ),
            task(
                "due",
                TaskStatus::Doing,
                Some("2026-10-08T09:00"),
                Some("2026-10-08T18:00"),
            ),
            task(
                "future",
                TaskStatus::Todo,
                Some("2026-10-09T00:00"),
                Some("2026-10-09T23:59"),
            ),
            task("failed", TaskStatus::Failed, None, Some("2026-10-08T18:00")),
            task(
                "cancelled",
                TaskStatus::Cancelled,
                None,
                Some("2026-10-08T18:00"),
            ),
            repeating,
            done,
        ],
        ..AgendaData::default()
    }
}
fn ids(groups: Vec<(&str, Vec<String>)>) -> Vec<String> {
    groups.into_iter().flat_map(|(_, ids)| ids).collect()
}
fn hit_ids(layout: &Layout) -> Vec<&str> {
    layout
        .entries
        .iter()
        .filter_map(|(_, hit)| match hit {
            Hit::Todo(id) | Hit::Check(id) => Some(id.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn home_and_day_sidebar_share_only_started_open_tasks_and_history_group() {
    let data = sample();
    let groups = todo_groups(&data, now().date(), now());
    assert_eq!(
        groups
            .iter()
            .find(|(label, _)| *label == "ui.agenda.experience.todo.repeating_overdue")
            .unwrap()
            .1,
        ["repeat-old"]
    );
    let day = ids(groups);
    assert_eq!(day, ["repeat-old", "due", "available"]);
    let today = TodaySchedule::from_agenda(&data, now());
    let home: Vec<_> = today
        .rows
        .iter()
        .filter_map(|row| match &row.target {
            TodayTarget::Task { id } => Some(id.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(home, day);
    assert_eq!(today.completed_today, 1);
    assert!(today.rows.iter().all(|row| row.group_label.is_some()));
    let old = today
        .rows
        .iter()
        .find(|row| row.target.source_id() == "repeat-old")
        .unwrap();
    assert!(
        old.time_label.contains("23:59"),
        "未排期应展示旧周期的实际逻辑截止"
    );
}

#[test]
fn todo_river_and_month_hide_future_and_terminal_tasks_by_default() {
    let data = sample();
    let p = theme::configured_palette(false);
    let mut list = DrawList::default();
    let mut river = Layout::default();
    super::super::lists::paint_river(
        &mut list,
        Rect::new(0.0, 0.0, 1200.0, 1200.0),
        &state(),
        &data,
        &mut river,
        &p,
    );
    for id in ["future", "done", "failed", "cancelled"] {
        assert!(!hit_ids(&river).contains(&id));
    }
    assert!(hit_ids(&river).contains(&"repeat-old"));
    let mut calendar = Layout::default();
    super::super::month::paint(
        &mut list,
        Rect::new(0.0, 0.0, 1200.0, 1200.0),
        &state(),
        &data,
        &mut calendar,
        true,
        &p,
    );
    for id in ["future", "done", "failed", "cancelled"] {
        assert!(!hit_ids(&calendar).contains(&id));
    }
    assert!(hit_ids(&calendar).contains(&"due"));
}

#[test]
fn explicit_history_shows_failed_done_and_cancelled_without_check_actions() {
    let data = sample();
    let mut st = state();
    st.show_done = true;
    let mut list = DrawList::default();
    let mut layout = Layout::default();
    super::super::lists::paint_river(
        &mut list,
        Rect::new(0.0, 0.0, 1200.0, 1200.0),
        &st,
        &data,
        &mut layout,
        &theme::configured_palette(false),
    );
    for id in ["done", "failed", "cancelled"] {
        assert!(layout.record_bounds.iter().any(|(record, _)| record == id));
        assert!(!layout
            .entries
            .iter()
            .any(|(_, hit)| hit == &Hit::Check(id.to_owned())));
    }
    assert!(list
        .cmds()
        .iter()
        .any(|cmd| matches!(cmd, DrawCmd::Icon { icon, .. } if *icon == Icon::X)));
    assert!(list
        .cmds()
        .iter()
        .any(|cmd| matches!(cmd, DrawCmd::Icon { icon, .. } if *icon == Icon::MINUS)));
}

#[test]
fn timing_separates_schedule_from_logical_deadline_without_mutating_tasks() {
    let mut data = AgendaData {
        tasks: vec![task(
            "task-paper",
            TaskStatus::Todo,
            Some("2026-10-08T00:00"),
            Some("2026-10-10T18:00"),
        )],
        ..AgendaData::default()
    };
    let before = data.tasks[0].clone();
    let unscheduled = visual::task_time_label(&data, &data.tasks[0], now()).unwrap();
    assert!(unscheduled.contains("18:00"));
    data.entries.push(core::Entry {
        id: "ent-paper".into(),
        task_id: Some("task-paper".into()),
        start: "2026-10-08T15:00".into(),
        end: "2026-10-08T16:00".into(),
        ..core::Entry::default()
    });
    let scheduled = visual::task_time_label(&data, &data.tasks[0], now()).unwrap();
    assert!(scheduled.contains("15:00"));
    assert!(scheduled.contains("16:00"), "安排结束不能仅用开始时间替代");
    assert!(!scheduled.contains("18:00"), "主时间应优先用户安排时段");
    let meta: Vec<_> = visual::task_meta(&data, &data.tasks[0], now())
        .into_iter()
        .map(|(label, _)| label)
        .collect();
    assert!(meta.iter().any(|label| label.contains("18:00")));
    assert!(meta
        .iter()
        .any(|label| label.contains("15:00") && label.contains("16:00")));
    assert_eq!(data.tasks[0], before);
}

#[test]
fn unprocessed_ended_schedule_stays_visible_until_its_result_is_handled() {
    let mut data = AgendaData {
        tasks: vec![task(
            "task-paper",
            TaskStatus::Todo,
            Some("2026-10-08T00:00"),
            Some("2026-10-10T18:00"),
        )],
        entries: vec![core::Entry {
            id: "ent-paper".into(),
            task_id: Some("task-paper".into()),
            start: "2026-10-08T10:00".into(),
            end: "2026-10-08T11:00".into(),
            ..core::Entry::default()
        }],
        ..AgendaData::default()
    };
    let before = data.tasks[0].clone();
    let label = visual::task_time_label(&data, &data.tasks[0], now()).unwrap();
    assert!(label.contains("10:00") && label.contains("11:00"));
    assert!(!label.contains("18:00"));
    let meta: Vec<_> = visual::task_meta(&data, &data.tasks[0], now())
        .into_iter()
        .map(|(label, _)| label)
        .collect();
    assert!(meta
        .iter()
        .any(|label| label.contains("10:00") && label.contains("11:00")));
    assert!(
        meta.iter().any(|label| label.contains("18:00")),
        "逻辑截止应独立展示"
    );
    assert_eq!(
        query::task_facts(&data, &data.tasks[0], now()).next_block,
        None
    );
    for status in [
        EntryStatus::Done,
        EntryStatus::Skipped,
        EntryStatus::Cancelled,
    ] {
        data.entries[0].status = status;
        let label = visual::task_time_label(&data, &data.tasks[0], now()).unwrap();
        assert!(
            label.contains("18:00"),
            "{status:?} should fall back to logical due"
        );
        assert!(!label.contains("10:00") && !label.contains("11:00"));
        assert!(!visual::task_meta(&data, &data.tasks[0], now())
            .iter()
            .any(|(label, _)| label.contains("10:00") && label.contains("11:00")));
    }
    assert_eq!(data.tasks[0], before);
}

#[test]
fn goal_children_follow_default_actionability_and_explicit_history() {
    let mut data = sample();
    data.goals.push(core::Goal {
        id: "goal-study".into(),
        title: "学习".into(),
        ..core::Goal::default()
    });
    for task in &mut data.tasks {
        task.goal_id = Some("goal-study".into());
    }
    let mut list = DrawList::default();
    let mut layout = Layout::default();
    super::super::goals::paint_goals(
        &mut list,
        Rect::new(0.0, 0.0, 1200.0, 1200.0),
        &state(),
        &data,
        &mut layout,
        &theme::configured_palette(false),
    );
    for id in ["future", "failed", "done", "cancelled"] {
        assert!(!layout
            .entries
            .iter()
            .any(|(_, hit)| hit == &Hit::Open(id.to_owned())));
    }
    assert!(layout
        .entries
        .iter()
        .any(|(_, hit)| hit == &Hit::Open("due".to_owned())));
}

#[test]
fn vacation_habit_folds_without_danger_cards_and_yesterday_planned_for_stays_in_carryover() {
    let mut data = AgendaData {
        routines: vec![core::Routine {
            id: "rtn-read".into(),
            title: "每天阅读 30 分钟".into(),
            rule: "FREQ=DAILY".into(),
            start_date: "2026-10-01".into(),
            duration_minutes: 30,
            ..core::Routine::default()
        }],
        tasks: vec![core::Task {
            id: "wed-plan".into(),
            title: "周三排好但没做完的事项".into(),
            planned_for: Some("2026-10-07".into()),
            ..core::Task::default()
        }],
        ..AgendaData::default()
    };
    core::occurrences::reconcile(&mut data, now().date(), "2026-10-08T12:00:00Z").unwrap();

    let groups = todo_groups(&data, now().date(), now());
    // 1. 7 天未做的每日习惯只折叠出 1 条代表项，绝不裂变成 7 张逾期卡。
    let habit_group = groups
        .iter()
        .find(|(label, _)| *label == "ui.agenda.experience.todo.repeating_overdue")
        .expect("paused habit group should exist");
    assert_eq!(habit_group.1.len(), 1);

    // 2. 昨天未做完的 planned_for 事项出现在 carryover 分组，而非沉进 available。
    let carryover = groups
        .iter()
        .find(|(label, _)| *label == "ui.agenda.experience.todo.planned_carryover")
        .expect("carryover group should exist");
    assert_eq!(carryover.1, ["wed-plan"]);

    // 3. 渲染右侧待办栏：存在 ResumeRoutine 与 RolloverCarryover 按钮，且无 c.danger 红字卡片。
    let p = theme::configured_palette(false);
    let c = visual::colors(&p);
    let mut list = DrawList::default();
    let mut layout = Layout::default();
    let st = state();
    super::paint(
        &mut list,
        Rect::new(0.0, 0.0, 1280.0, 900.0),
        &st,
        &data,
        &mut layout,
        false,
        &p,
    );
    assert!(layout
        .entries
        .iter()
        .any(|(_, hit)| hit == &Hit::ResumeRoutine("rtn-read".into())));
    assert!(layout
        .entries
        .iter()
        .any(|(_, hit)| hit == &Hit::RolloverCarryover));
    assert!(
        !list
            .cmds()
            .iter()
            .any(|cmd| matches!(cmd, DrawCmd::Text { text, color, .. } if text.contains("连续中断") && *color == c.danger)),
        "习惯中断文案绝不使用红色逾期危险色"
    );
    assert!(list.cmds().iter().any(
        |cmd| matches!(cmd, DrawCmd::Text { text, .. } if text.contains("7") && (text.contains("连续中断") || text.contains("Paused")))
    ));
}
