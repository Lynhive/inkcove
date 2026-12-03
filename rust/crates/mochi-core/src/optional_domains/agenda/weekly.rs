//! 周计划的只读投影。它复用日程查询的重复发生去重逻辑，不写回任何记录。

use std::collections::HashSet;

use chrono::{NaiveDate, NaiveDateTime};
use serde::Serialize;

use super::model::{AgendaData, EntryStatus, ScheduleType, TaskStatus};
use super::{query, time};

/// 周计划中的记录种类。用它区分打开日程和勾选任务的操作。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanItemKind {
    Slot,
    Task,
}

/// 周计划中用于展示的统一状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanStatus {
    Planned,
    Doing,
    Done,
    Skipped,
}

/// 一条日程块或一项尚未安排时间块的到期/计划任务。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PlanItem {
    /// Slot 沿用查询 key；Task 使用任务 ID。可直接用于打开记录。
    pub key: String,
    pub title: String,
    pub note: String,
    pub kind: PlanItemKind,
    pub schedule_type: ScheduleType,
    /// 任务块和单独任务有值；独立日程和重复安排为空。
    pub task_id: Option<String>,
    pub status: PlanStatus,
    /// 日程块仅在自身状态为 Done 时完成；任务项跟随任务状态。
    pub completed: bool,
    /// 日程块时长；全天块为 0。单独任务使用预估分钟数。
    pub planned_minutes: i64,
    /// 只累计数据里明确填写的实际分钟数，没有填写时为 0。
    pub actual_minutes: i64,
    /// true 代表实际分钟字段已填写，包括明确填写 0 分钟。
    pub actual_logged: bool,
    /// 单独任务没有具体开始和结束时间。
    pub start: Option<NaiveDateTime>,
    pub end: Option<NaiveDateTime>,
    pub all_day: bool,
}

/// 一天或整周的计划、完成和时间摘要。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Summary {
    /// 日程与待办总数，包含不跟踪完成的日常作息。
    pub item_count: usize,
    /// 参与完成进度的日程块与待办数。
    pub tracked_count: usize,
    pub completed_count: usize,
    /// 0 到 100 的整数百分比；空周为 0。
    pub progress_percent: u8,
    pub planned_minutes: i64,
    pub actual_minutes: i64,
    /// 至少有一项明确填写 actual_minutes 的计划项数。
    pub logged_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PlanDay {
    pub date: NaiveDate,
    pub items: Vec<PlanItem>,
    pub summary: Summary,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WeekPlan {
    /// 周一和周日，均包含在周计划内。
    pub start: NaiveDate,
    pub end: NaiveDate,
    /// 始终按周一到周日排列，共七天。
    pub days: Vec<PlanDay>,
    pub summary: Summary,
}

/// 按 `anchor` 所在的周生成周一至周日的计划。
///
/// 现有时间块和重复安排由 `query::slots_between` 解析；只把块放在开始日期，
/// 因此跨午夜块不会在第二天重复出现。未安排时间块的任务按本周截止日归栏，
/// 截止不在本周时才回退到 `planned_for`。本周已有有效时间块的任务不会重复出现。
pub fn plan(data: &AgendaData, anchor: NaiveDate, now: NaiveDateTime) -> WeekPlan {
    let start = time::week_start(anchor);
    let end = time::add_days(start, 6);
    let mut days: Vec<PlanDay> = (0..7)
        .map(|offset| PlanDay {
            date: time::add_days(start, offset),
            items: Vec::new(),
            summary: Summary::default(),
        })
        .collect();

    let slots: Vec<_> = query::slots_between(data, start, end, now)
        .into_iter()
        .filter(|slot| {
            slot.status != EntryStatus::Cancelled
                && slot.start.date() >= start
                && slot.start.date() <= end
                && slot_is_visible(data, slot)
        })
        .collect();
    let mut scheduled_tasks = HashSet::new();

    for slot in slots {
        if let Some(task_id) = slot.task_id.as_deref() {
            scheduled_tasks.insert(task_id.to_owned());
        }
        let Some(day) = day_mut(&mut days, start, slot.start.date()) else {
            continue;
        };
        let entry = slot.entry_id.as_deref().and_then(|id| data.entry(id));
        let actual = slot
            .schedule_type
            .tracks_completion()
            .then(|| entry.and_then(|entry| entry.actual_minutes))
            .flatten();
        let actual_minutes = actual.map(i64::from).unwrap_or(0);
        let planned_minutes = if slot.all_day {
            0
        } else {
            slot.minutes().max(0)
        };
        day.items.push(PlanItem {
            key: slot.key,
            title: slot.title,
            note: slot.note,
            kind: PlanItemKind::Slot,
            schedule_type: slot.schedule_type,
            task_id: slot.task_id,
            status: if slot.schedule_type.tracks_completion() {
                slot_status(slot.status)
            } else {
                PlanStatus::Planned
            },
            completed: slot.schedule_type.tracks_completion() && slot.status == EntryStatus::Done,
            planned_minutes,
            actual_minutes,
            actual_logged: actual.is_some(),
            start: Some(slot.start),
            end: Some(slot.end),
            all_day: slot.all_day,
        });
    }

    for task in data
        .tasks
        .iter()
        .filter(|task| query::is_visible_task(task))
        .filter(|task| task.status != TaskStatus::Cancelled)
    {
        if scheduled_tasks.contains(&task.id) {
            continue;
        }
        let due_date = task
            .due
            .as_deref()
            .and_then(time::Due::parse)
            .map(time::Due::date)
            .filter(|date| *date >= start && *date <= end);
        let planned_date = task
            .planned_for
            .as_deref()
            .and_then(time::parse_date)
            .filter(|date| *date >= start && *date <= end);
        let Some(date) = due_date.or(planned_date) else {
            continue;
        };
        let Some(day) = day_mut(&mut days, start, date) else {
            continue;
        };
        let status = task_status(task.status);
        day.items.push(PlanItem {
            key: task.id.clone(),
            title: task.title.clone(),
            note: task.note.clone(),
            kind: PlanItemKind::Task,
            schedule_type: ScheduleType::Standard,
            task_id: Some(task.id.clone()),
            status,
            completed: task.status == TaskStatus::Done,
            planned_minutes: task.estimate_minutes.map(i64::from).unwrap_or(0),
            actual_minutes: 0,
            actual_logged: false,
            start: None,
            end: None,
            all_day: false,
        });
    }

    for day in &mut days {
        day.summary = summarize(&day.items);
    }
    let items: Vec<&PlanItem> = days.iter().flat_map(|day| day.items.iter()).collect();
    let summary = summarize_refs(&items);

    WeekPlan {
        start,
        end,
        days,
        summary,
    }
}

fn slot_is_visible(data: &AgendaData, slot: &query::Slot) -> bool {
    !slot.task_deleted
        && slot
            .task_id
            .as_deref()
            .is_none_or(|id| data.task(id).is_some_and(query::is_visible_task))
        && slot.routine_id.as_deref().is_none_or(|id| {
            data.routine(id).is_some_and(|routine| {
                routine.deleted_at.is_none() && routine.archived_at.is_none()
            })
        })
}

fn day_mut(days: &mut [PlanDay], week_start: NaiveDate, date: NaiveDate) -> Option<&mut PlanDay> {
    let offset = (date - week_start).num_days();
    usize::try_from(offset)
        .ok()
        .and_then(|offset| days.get_mut(offset))
}

fn slot_status(status: EntryStatus) -> PlanStatus {
    match status {
        EntryStatus::Planned => PlanStatus::Planned,
        EntryStatus::Done => PlanStatus::Done,
        EntryStatus::Skipped => PlanStatus::Skipped,
        EntryStatus::Cancelled => PlanStatus::Planned,
    }
}

fn task_status(status: TaskStatus) -> PlanStatus {
    match status {
        TaskStatus::Todo => PlanStatus::Planned,
        TaskStatus::Doing => PlanStatus::Doing,
        TaskStatus::Done => PlanStatus::Done,
        TaskStatus::Failed => PlanStatus::Skipped,
        TaskStatus::Cancelled => PlanStatus::Planned,
    }
}

fn summarize(items: &[PlanItem]) -> Summary {
    summarize_refs(&items.iter().collect::<Vec<_>>())
}

fn summarize_refs(items: &[&PlanItem]) -> Summary {
    let item_count = items.len();
    let tracked_count = items
        .iter()
        .filter(|item| item.kind == PlanItemKind::Task || item.schedule_type.tracks_completion())
        .count();
    let completed_count = items
        .iter()
        .filter(|item| {
            (item.kind == PlanItemKind::Task || item.schedule_type.tracks_completion())
                && item.completed
        })
        .count();
    let progress_percent = if tracked_count == 0 {
        0
    } else {
        ((completed_count * 100 + tracked_count / 2) / tracked_count) as u8
    };
    Summary {
        item_count,
        tracked_count,
        completed_count,
        progress_percent,
        planned_minutes: items.iter().map(|item| item.planned_minutes).sum(),
        actual_minutes: items.iter().map(|item| item.actual_minutes).sum(),
        logged_count: items.iter().filter(|item| item.actual_logged).count(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agenda::model::{Entry, Routine, Task};

    fn date(value: &str) -> NaiveDate {
        time::parse_date(value).unwrap()
    }

    fn at(value: &str) -> NaiveDateTime {
        time::parse_stamp(value).unwrap()
    }

    fn entry(
        id: &str,
        start: &str,
        end: &str,
        status: EntryStatus,
        task_id: Option<&str>,
        actual_minutes: Option<u32>,
    ) -> Entry {
        Entry {
            id: id.into(),
            title: id.into(),
            start: start.into(),
            end: end.into(),
            status,
            task_id: task_id.map(str::to_owned),
            actual_minutes,
            ..Entry::default()
        }
    }

    fn task(id: &str, due: Option<&str>) -> Task {
        Task {
            id: id.into(),
            title: id.into(),
            due: due.map(str::to_owned),
            ..Task::default()
        }
    }

    #[test]
    fn week_is_monday_to_sunday_across_new_year() {
        let result = plan(
            &AgendaData::default(),
            date("2026-01-01"),
            at("2026-01-01T12:00"),
        );

        assert_eq!(result.start, date("2025-12-29"));
        assert_eq!(result.end, date("2026-01-04"));
        assert_eq!(
            result.days.iter().map(|day| day.date).collect::<Vec<_>>(),
            (29..=31)
                .map(|day| NaiveDate::from_ymd_opt(2025, 12, day).unwrap())
                .chain((1..=4).map(|day| NaiveDate::from_ymd_opt(2026, 1, day).unwrap()))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn materialized_routine_occurrence_replaces_its_virtual_slot() {
        let mut data = AgendaData::default();
        data.routines.push(Routine {
            id: "rtn-daily".into(),
            title: "每日复习".into(),
            rule: "FREQ=DAILY".into(),
            start_date: "2026-09-21".into(),
            time: Some("07:30".into()),
            duration_minutes: 20,
            ..Routine::default()
        });
        let mut materialized = entry(
            "ent-review",
            "2026-09-23T07:30",
            "2026-09-23T07:50",
            EntryStatus::Done,
            None,
            Some(12),
        );
        materialized.routine_id = Some("rtn-daily".into());
        materialized.occurrence = Some("2026-09-23".into());
        data.entries.push(materialized);

        let result = plan(&data, date("2026-09-23"), at("2026-09-23T08:00"));
        let wednesday = result
            .days
            .iter()
            .find(|day| day.date == date("2026-09-23"))
            .unwrap();

        assert_eq!(result.summary.item_count, 7);
        assert_eq!(wednesday.items.len(), 1);
        assert_eq!(wednesday.items[0].key, "ent-review");
        assert_eq!(wednesday.items[0].actual_minutes, 12);
    }

    #[test]
    fn scheduled_task_is_not_duplicated_as_due_task_and_blocks_stay_distinct() {
        let mut data = AgendaData::default();
        data.tasks.push(task("task-scheduled", Some("2026-09-25")));
        data.tasks.push(task("task-due", Some("2026-09-26")));
        data.entries.push(entry(
            "ent-first",
            "2026-09-22T09:00",
            "2026-09-22T10:00",
            EntryStatus::Planned,
            Some("task-scheduled"),
            None,
        ));
        data.entries.push(entry(
            "ent-second",
            "2026-09-25T09:00",
            "2026-09-25T10:30",
            EntryStatus::Planned,
            Some("task-scheduled"),
            None,
        ));

        let result = plan(&data, date("2026-09-23"), at("2026-09-23T08:00"));
        let scheduled = result
            .days
            .iter()
            .flat_map(|day| &day.items)
            .filter(|item| item.task_id.as_deref() == Some("task-scheduled"))
            .collect::<Vec<_>>();
        let standalone = result
            .days
            .iter()
            .flat_map(|day| &day.items)
            .filter(|item| item.kind == PlanItemKind::Task)
            .collect::<Vec<_>>();

        assert_eq!(scheduled.len(), 2);
        assert_eq!(standalone.len(), 1);
        assert_eq!(standalone[0].key, "task-due");
    }

    #[test]
    fn cancelled_task_keeps_its_uncancelled_schedule_block() {
        let mut data = AgendaData::default();
        let mut cancelled = task("task-cancelled", None);
        cancelled.status = TaskStatus::Cancelled;
        data.tasks.push(cancelled);
        data.entries.push(entry(
            "ent-retained",
            "2026-09-23T09:00",
            "2026-09-23T10:00",
            EntryStatus::Planned,
            Some("task-cancelled"),
            None,
        ));

        let result = plan(&data, date("2026-09-23"), at("2026-09-23T08:00"));
        let items = result
            .days
            .iter()
            .flat_map(|day| &day.items)
            .collect::<Vec<_>>();

        assert_eq!(items.len(), 1);
        assert_eq!(items[0].key, "ent-retained");
        assert_eq!(items[0].status, PlanStatus::Planned);
    }

    #[test]
    fn progress_and_actual_minutes_use_explicit_logs_only() {
        let mut data = AgendaData::default();
        data.entries.push(entry(
            "ent-logged",
            "2026-09-22T09:00",
            "2026-09-22T10:00",
            EntryStatus::Done,
            None,
            Some(25),
        ));
        data.entries.push(entry(
            "ent-no-log",
            "2026-09-23T09:00",
            "2026-09-23T09:30",
            EntryStatus::Done,
            None,
            None,
        ));
        data.entries.push(entry(
            "ent-pending",
            "2026-09-24T09:00",
            "2026-09-24T09:30",
            EntryStatus::Planned,
            None,
            None,
        ));
        data.entries.push(entry(
            "ent-zero-log",
            "2026-09-24T10:00",
            "2026-09-24T10:10",
            EntryStatus::Planned,
            None,
            Some(0),
        ));

        let result = plan(&data, date("2026-09-23"), at("2026-09-23T08:00"));

        assert_eq!(result.summary.item_count, 4);
        assert_eq!(result.summary.completed_count, 2);
        assert_eq!(result.summary.progress_percent, 50);
        assert_eq!(result.summary.planned_minutes, 130);
        assert_eq!(result.summary.actual_minutes, 25);
        assert_eq!(result.summary.logged_count, 2);
    }

    #[test]
    fn cancelled_deleted_and_archived_records_are_hidden_and_cross_midnight_stays_on_start_day() {
        let mut data = AgendaData::default();
        let mut deleted = task("task-deleted", None);
        deleted.deleted_at = Some("2026-09-01T00:00:00Z".into());
        data.tasks.push(deleted);
        let mut archived = task("task-archived", None);
        archived.archived_at = Some("2026-09-01T00:00:00Z".into());
        data.tasks.push(archived);
        data.entries.push(entry(
            "ent-cancelled",
            "2026-09-22T09:00",
            "2026-09-22T10:00",
            EntryStatus::Cancelled,
            None,
            None,
        ));
        data.entries.push(entry(
            "ent-deleted-task",
            "2026-09-23T09:00",
            "2026-09-23T10:00",
            EntryStatus::Planned,
            Some("task-deleted"),
            None,
        ));
        data.entries.push(entry(
            "ent-archived-task",
            "2026-09-24T09:00",
            "2026-09-24T10:00",
            EntryStatus::Planned,
            Some("task-archived"),
            None,
        ));
        data.entries.push(entry(
            "ent-before-week",
            "2026-09-20T23:30",
            "2026-09-21T00:30",
            EntryStatus::Planned,
            None,
            None,
        ));
        data.entries.push(entry(
            "ent-sunday-night",
            "2026-09-27T23:30",
            "2026-09-28T00:30",
            EntryStatus::Planned,
            None,
            None,
        ));

        let result = plan(&data, date("2026-09-23"), at("2026-09-23T08:00"));
        let all_items = result
            .days
            .iter()
            .flat_map(|day| &day.items)
            .collect::<Vec<_>>();
        let sunday = result
            .days
            .iter()
            .find(|day| day.date == date("2026-09-27"))
            .unwrap();

        assert_eq!(all_items.len(), 1);
        assert_eq!(all_items[0].key, "ent-sunday-night");
        assert_eq!(all_items[0].planned_minutes, 60);
        assert_eq!(sunday.items.len(), 1);
        assert_eq!(sunday.summary.planned_minutes, 60);
    }
}
