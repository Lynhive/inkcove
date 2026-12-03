//! 稳定的重复事项实例与兼容迁移。已有对象只补关联，不重置用户编辑或执行记录。

use anyhow::{bail, Result};
use chrono::{NaiveDate, NaiveTime};

use super::model::*;
use super::ops::{missing_entity, msg, occurrence_span};
use super::{recur, time};

pub const FUTURE_DAYS: i64 = 42;
pub const HISTORY_BATCH_LIMIT: usize = 2048;
pub const MATERIALIZATION_LIMIT: usize = 4096;

pub fn task_id(routine_id: &str, date: NaiveDate) -> String {
    format!("task-occ-{routine_id}-{}", time::date_key(date))
}

pub fn entry_id(routine_id: &str, date: NaiveDate) -> String {
    format!("ent-occ-{routine_id}-{}", time::date_key(date))
}

pub fn task_for<'a>(data: &'a AgendaData, routine_id: &str, date: NaiveDate) -> Option<&'a Task> {
    let date = time::date_key(date);
    data.tasks.iter().find(|task| {
        task.routine_id.as_deref() == Some(routine_id)
            && task.occurrence.as_deref() == Some(date.as_str())
    })
}

pub fn occurs(routine: &Routine, date: NaiveDate) -> bool {
    let (Some(rule), Some(anchor)) = (
        recur::parse(&routine.rule),
        time::parse_date(&routine.start_date),
    ) else {
        return false;
    };
    recur::occurs_on(&rule, anchor, date)
        && !routine
            .suppressed_occurrences
            .contains(&time::date_key(date))
        && routine
            .until
            .as_deref()
            .and_then(time::parse_date)
            .is_none_or(|until| date <= until)
}

/// 逻辑窗口与排期完全独立。没有固定时刻也有当天 00:00 至 23:59 的可执行窗口。
pub fn logical_span(date: NaiveDate) -> (String, String) {
    (
        time::stamp(date.and_time(NaiveTime::MIN)),
        time::stamp(date.and_time(NaiveTime::from_hms_opt(23, 59, 0).expect("valid time"))),
    )
}

fn legacy_status(data: &AgendaData, routine_id: &str, date: &str) -> (TaskStatus, Option<String>) {
    let entries: Vec<_> = data
        .entries
        .iter()
        .filter(|entry| {
            entry.routine_id.as_deref() == Some(routine_id)
                && entry.occurrence.as_deref() == Some(date)
        })
        .collect();
    let result = entries
        .iter()
        .find(|entry| entry.status == EntryStatus::Done)
        .or_else(|| {
            entries
                .iter()
                .find(|entry| entry.status == EntryStatus::Skipped)
        });
    if let Some(entry) = result {
        return (
            if entry.status == EntryStatus::Done {
                TaskStatus::Done
            } else {
                TaskStatus::Failed
            },
            entry
                .confirmed_at
                .clone()
                .or_else(|| Some(entry.updated_at.clone())),
        );
    }
    if !entries.is_empty()
        && entries
            .iter()
            .all(|entry| entry.status == EntryStatus::Cancelled)
    {
        (TaskStatus::Cancelled, None)
    } else {
        (TaskStatus::Todo, None)
    }
}

/// 不核对当前规则，供旧历史关联使用；规则后来改变也不会丢失此前发生。
pub(super) fn ensure_task(
    data: &mut AgendaData,
    routine: &Routine,
    date: NaiveDate,
    stamp: &str,
) -> Result<String> {
    if let Some(task) = task_for(data, &routine.id, date) {
        return Ok(task.id.clone());
    }
    let occurrence = time::date_key(date);
    let id = task_id(&routine.id, date);
    if data.task(&id).is_some() {
        bail!(
            "{}",
            mochi_i18n::message("core.agenda.error.occurrence_id_conflict", &[("id", id)])
        );
    }
    let source_id = routine.task_id.as_deref().or_else(|| {
        data.entries
            .iter()
            .find(|entry| {
                entry.routine_id.as_deref() == Some(routine.id.as_str())
                    && entry.occurrence.as_deref() == Some(occurrence.as_str())
            })
            .and_then(|entry| entry.task_id.as_deref())
    });
    let source = source_id.and_then(|id| data.task(id)).cloned();
    let (status, closed_at) = legacy_status(data, &routine.id, &occurrence);
    let (start, due) = logical_span(date);
    let mut task = source.unwrap_or_default();
    task.id = id.clone();
    if task.title.is_empty() {
        task.title = routine.title.clone();
    }
    if task.note.is_empty() {
        task.note = routine.note.clone();
    }
    task.goal_id = routine.goal_id.clone().or(task.goal_id);
    task.project_id = routine.project_id.clone().or(task.project_id);
    task.status = status;
    task.start = Some(start);
    task.due = Some(due);
    task.planned_for = None;
    task.routine_id = Some(routine.id.clone());
    task.occurrence = Some(occurrence);
    task.recurrence_template = false;
    task.estimate_minutes = task.estimate_minutes.or(Some(routine.duration_minutes));
    task.completed_at = (status == TaskStatus::Done).then_some(closed_at).flatten();
    task.archived_at = None;
    task.deleted_at = None;
    task.created_at = stamp.to_owned();
    task.updated_at = stamp.to_owned();
    for step in &mut task.steps {
        step.done = status == TaskStatus::Done;
    }
    data.tasks.push(task);
    Ok(id)
}

/// 迁移既有发生：保留 Entry ID、执行结果、时间、备注及挂载字段。
fn migrate_entries(data: &mut AgendaData, stamp: &str) -> Result<()> {
    let entries = data.entries.clone();
    for entry in &entries {
        if entry.detached_task_title.is_some() {
            continue;
        }
        let (Some(routine_id), Some(date)) = (
            entry.routine_id.as_deref(),
            entry.occurrence.as_deref().and_then(time::parse_date),
        ) else {
            continue;
        };
        let Some(routine) = data
            .routine(routine_id)
            .cloned()
            .filter(|r| r.schedule_type.tracks_completion())
        else {
            continue;
        };
        if routine
            .suppressed_occurrences
            .contains(&time::date_key(date))
        {
            continue;
        }
        let shared_source = entry
            .task_id
            .as_deref()
            .filter(|id| {
                routine.task_id.as_deref() == Some(*id)
                    || entries.iter().any(|other| {
                        other.id != entry.id
                            && other.task_id.as_deref() == Some(*id)
                            && other.occurrence != entry.occurrence
                    })
            })
            .map(str::to_owned);
        if let Some(source_id) = shared_source
            .as_deref()
            .filter(|id| routine.task_id.as_deref() == Some(*id))
        {
            if let Some(source) = data.task_mut(source_id) {
                source.recurrence_template = true;
            }
        }
        // 已有独立实例沿用原 ID 和所有用户数据，仅补齐来源和缺省逻辑窗口。
        if shared_source.is_none() {
            let (status, completed_at) = legacy_status(data, routine_id, &time::date_key(date));
            if let Some(task) = entry.task_id.as_deref().and_then(|id| data.task_mut(id)) {
                if task.routine_id.is_none() && !task.recurrence_template {
                    let (start, due) = logical_span(date);
                    task.routine_id = Some(routine_id.to_owned());
                    task.occurrence = Some(time::date_key(date));
                    task.start = task.start.clone().or(Some(start));
                    task.due = task.due.clone().or(Some(due));
                    if task.status.is_open() && !status.is_open() {
                        task.status = status;
                        if status == TaskStatus::Done {
                            task.completed_at = task.completed_at.clone().or(completed_at);
                        }
                    }
                }
            }
        }
        let task_id = ensure_task(data, &routine, date, stamp)?;
        if let Some(target) = data.entry_mut(&entry.id) {
            target.task_id = Some(task_id);
        }
    }
    Ok(())
}

fn append_backlog(data: &mut AgendaData, routine_id: &str, from: NaiveDate, to: NaiveDate) {
    let from_key = time::date_key(from);
    let to_key = time::date_key(to);
    if from <= to
        && !data.occurrence_backlog.iter().any(|pending| {
            pending.routine_id == routine_id && pending.from == from_key && pending.to == to_key
        })
    {
        data.occurrence_backlog.push(OccurrenceBacklog {
            routine_id: routine_id.to_owned(),
            from: from_key,
            to: to_key,
        });
    }
}

/// 分批生成区间，不会构造无界的日期向量。返回新增数量与尚未生成的首日。
fn fill(
    data: &mut AgendaData,
    routine: &Routine,
    from: NaiveDate,
    to: NaiveDate,
    stamp: &str,
    limit: usize,
) -> Result<(usize, Option<NaiveDate>)> {
    let (Some(rule), Some(anchor)) = (
        recur::parse(&routine.rule),
        time::parse_date(&routine.start_date),
    ) else {
        return Ok((0, None));
    };
    let until = routine
        .until
        .as_deref()
        .and_then(time::parse_date)
        .unwrap_or(to)
        .min(to);
    let mut cursor = from;
    let mut created = 0;
    while let Some(date) =
        recur::next_on_or_after(&rule, anchor, cursor).filter(|date| *date <= until)
    {
        if !routine
            .suppressed_occurrences
            .contains(&time::date_key(date))
            && task_for(data, &routine.id, date).is_none()
        {
            if created >= limit {
                return Ok((created, Some(date)));
            }
            ensure_task(data, routine, date, stamp)?;
            created += 1;
        }
        let Some(next) = date.checked_add_days(chrono::Days::new(1)) else {
            break;
        };
        cursor = next;
    }
    Ok((created, None))
}

/// 显式为浏览或排期区间生成事项；超出单批限额的区间记录在 occurrence_backlog。
pub fn materialize_between(
    data: &mut AgendaData,
    from: NaiveDate,
    to: NaiveDate,
    stamp: &str,
) -> Result<usize> {
    if from > to {
        return Ok(0);
    }
    let routines: Vec<_> = data
        .routines
        .iter()
        .filter(|routine| {
            routine.schedule_type.tracks_completion()
                && routine.deleted_at.is_none()
                && routine.archived_at.is_none()
                && routine.status == RoutineStatus::Active
        })
        .cloned()
        .collect();
    let mut created = 0;
    for routine in routines {
        let (count, pending) = fill(
            data,
            &routine,
            from,
            to,
            stamp,
            MATERIALIZATION_LIMIT.saturating_sub(created),
        )?;
        created += count;
        if let Some(pending) = pending {
            append_backlog(data, &routine.id, pending, to);
        }
    }
    Ok(created)
}

/// 锁内加载时调用：先保留旧记录，再保证当前/未来可排期，并分批补齐全部历史。
pub fn reconcile(data: &mut AgendaData, today: NaiveDate, stamp: &str) -> Result<usize> {
    migrate_entries(data, stamp)?;
    let routines = data.routines.clone();
    let templates: std::collections::HashSet<_> = routines
        .iter()
        .filter(|routine| routine.schedule_type.tracks_completion())
        .filter_map(|routine| routine.task_id.clone())
        .collect();
    for task in &mut data.tasks {
        task.recurrence_template = templates.contains(task.id.as_str());
    }
    let previous_backlog = std::mem::take(&mut data.occurrence_backlog);
    let future_to = time::add_days(today, FUTURE_DAYS);
    let mut created = materialize_between(data, today, future_to, stamp)?;
    for pending in previous_backlog {
        let (Some(from), Some(to)) = (
            time::parse_date(&pending.from),
            time::parse_date(&pending.to),
        ) else {
            continue;
        };
        if to <= future_to {
            continue;
        }
        let Some(routine) = data
            .live_routine(&pending.routine_id)
            .cloned()
            .filter(|routine| {
                routine.schedule_type.tracks_completion()
                    && routine.status == RoutineStatus::Active
                    && routine.archived_at.is_none()
            })
        else {
            continue;
        };
        let (count, remaining) = fill(
            data,
            &routine,
            from,
            to,
            stamp,
            MATERIALIZATION_LIMIT.saturating_sub(created),
        )?;
        created += count;
        if let Some(remaining) = remaining {
            append_backlog(data, &routine.id, remaining, to);
        }
    }
    let mut historical = 0;
    for routine in routines.into_iter().filter(|routine| {
        routine.schedule_type.tracks_completion()
            && routine.deleted_at.is_none()
            && routine.archived_at.is_none()
            && routine.status == RoutineStatus::Active
    }) {
        let Some(anchor) = time::parse_date(&routine.start_date) else {
            continue;
        };
        let from = routine
            .materialized_through
            .as_deref()
            .and_then(time::parse_date)
            .and_then(|date| date.checked_add_days(chrono::Days::new(1)))
            .unwrap_or(anchor)
            .max(anchor);
        let to = time::add_days(today, -1);
        if from > to {
            continue;
        }
        let limit = HISTORY_BATCH_LIMIT
            .saturating_sub(historical)
            .min(MATERIALIZATION_LIMIT.saturating_sub(created + historical));
        let (count, pending) = fill(data, &routine, from, to, stamp, limit)?;
        historical += count;
        if let Some(pending) = pending {
            append_backlog(data, &routine.id, pending, to);
        }
        let checked_through = pending.map(|date| time::add_days(date, -1)).unwrap_or(to);
        if let Some(target) = data.routine_mut(&routine.id) {
            target.materialized_through = Some(time::date_key(checked_through));
        }
    }
    created += historical;
    data.version = data.version.max(DATA_VERSION);
    Ok(created)
}

impl super::ops::Editor<'_> {
    /// 得到可挂载、可排期的真实事项实例；未来实例保持逻辑开始，因此默认待办隐藏。
    pub fn materialize_task(&mut self, routine_id: &str, date: NaiveDate) -> Result<String> {
        if let Some(task) = task_for(self.data, routine_id, date) {
            return Ok(task.id.clone());
        }
        let routine = self
            .data
            .live_routine(routine_id)
            .cloned()
            .ok_or_else(|| super::ops::missing_entity(Kind::Routine, routine_id))?;
        if !routine.schedule_type.tracks_completion()
            || !occurs(&routine, date)
            || routine.status != RoutineStatus::Active
            || routine.archived_at.is_some()
        {
            bail!(
                "{}",
                mochi_i18n::message(
                    "core.agenda.error.invalid_occurrence_date",
                    &[("key", format!("{routine_id}@{}", time::date_key(date)))]
                )
            );
        }
        let stamp = self.stamp();
        ensure_task(self.data, &routine, date, &stamp)
    }
}

impl super::ops::Editor<'_> {
    /// 把重复安排某一天的虚拟发生落成真实日程（已存在则直接返回）。
    pub fn materialize(&mut self, routine_id: &str, date: NaiveDate) -> Result<String> {
        let key = time::date_key(date);
        let routine = self
            .data
            .live_routine(routine_id)
            .cloned()
            .ok_or_else(|| missing_entity(Kind::Routine, routine_id))?;
        let existing = self
            .data
            .entries
            .iter()
            .find(|e| {
                e.routine_id.as_deref() == Some(routine_id)
                    && e.occurrence.as_deref() == Some(key.as_str())
            })
            .map(|entry| entry.id.clone());
        if existing.is_none()
            && (!occurs(&routine, date)
                || routine.status != RoutineStatus::Active
                || routine.archived_at.is_some())
        {
            bail!(
                "{}",
                msg(
                    "core.agenda.error.invalid_occurrence_date",
                    &[("key", format!("{routine_id}@{key}"))]
                )
            );
        }
        let id = entry_id(routine_id, date);
        if existing.is_none() && self.data.entry(&id).is_some() {
            bail!(
                "{}",
                mochi_i18n::message("core.agenda.error.occurrence_id_conflict", &[("id", id)])
            );
        }
        let stamp = self.stamp();
        let task_id = if routine.schedule_type.tracks_completion() {
            Some(ensure_task(self.data, &routine, date, &stamp)?)
        } else {
            None
        };
        if let Some(existing) = existing {
            if let Some(entry) = self.data.entry_mut(&existing) {
                entry.task_id = task_id;
            }
            return Ok(existing);
        }
        let (start, end, all_day) = occurrence_span(&routine, date);
        let now = self.stamp();
        self.data.entries.push(Entry {
            id: id.clone(),
            schedule_type: routine.schedule_type,
            task_id,
            routine_id: Some(routine_id.to_owned()),
            occurrence: Some(key),
            start: time::stamp(start),
            end: time::stamp(end),
            all_day,
            color: routine.color.clone(),
            project_id: routine.project_id.clone(),
            reminders: routine.reminders.clone(),
            created_at: now.clone(),
            updated_at: now,
            ..Default::default()
        });
        Ok(id)
    }

    /// 确认某个 ID 的执行情况：真实日程直接改；虚拟发生（`rtn-…@YYYY-MM-DD`）先落地再改。
    pub fn confirm(&mut self, key: &str, status: EntryStatus) -> Result<String> {
        self.ensure_entry_status_allowed(key, status)?;
        let id = self.resolve_entry(key)?;
        self.set_entry_status(&id, status, None)?;
        Ok(id)
    }

    /// 将同一习惯在 `before_date` 之前所有未处理的实例静默归结为 `Cancelled`，
    /// 避免休假/出差后堆出多张过期习惯卡制造逾期负债感。
    pub fn settle_past_routine_occurrences(
        &mut self,
        routine_id: &str,
        before_date: NaiveDate,
    ) -> Result<usize> {
        let stamp = self.stamp();
        let cutoff = before_date.and_time(NaiveTime::MIN);
        let mut settled_ids = Vec::new();
        for task in &mut self.data.tasks {
            if task.deleted_at.is_some()
                || task.recurrence_template
                || !task.status.is_open()
                || task.routine_id.as_deref() != Some(routine_id)
            {
                continue;
            }
            let task_date = task
                .occurrence
                .as_deref()
                .and_then(time::parse_date)
                .or_else(|| {
                    task.due
                        .as_deref()
                        .and_then(time::Due::parse)
                        .map(|d| d.date())
                });
            if task_date.is_some_and(|d| d < before_date) {
                task.status = TaskStatus::Cancelled;
                task.completed_at = None;
                task.updated_at = stamp.clone();
                settled_ids.push(task.id.clone());
            }
        }
        if !settled_ids.is_empty() {
            for entry in &mut self.data.entries {
                if entry.status == EntryStatus::Planned
                    && (entry.routine_id.as_deref() == Some(routine_id)
                        || entry
                            .task_id
                            .as_deref()
                            .is_some_and(|id| settled_ids.iter().any(|s| s == id)))
                    && time::parse_stamp(&entry.end).is_some_and(|end| end <= cutoff)
                {
                    entry.status = EntryStatus::Cancelled;
                    entry.updated_at = stamp.clone();
                }
            }
        }
        Ok(settled_ids.len())
    }

    /// 习惯「今日重新续上」：归结 `today` 之前的未处理中断实例，并确保今日实例可立即打卡（若今日按规则应发生）。
    pub fn resume_routine(&mut self, routine_id: &str, today: NaiveDate) -> Result<Option<String>> {
        self.settle_past_routine_occurrences(routine_id, today)?;
        if let Some(routine) = self.data.live_routine(routine_id).cloned() {
            if routine.schedule_type.tracks_completion()
                && routine.status == RoutineStatus::Active
                && routine.archived_at.is_none()
                && occurs(&routine, today)
            {
                let id = ensure_task(self.data, &routine, today, &self.stamp())?;
                return Ok(Some(id));
            }
        }
        Ok(task_for(self.data, routine_id, today)
            .filter(|t| t.deleted_at.is_none() && t.status.is_open())
            .map(|t| t.id.clone()))
    }

    /// 将所有往日未完成的 `planned_for < today` 意向任务一键顺延到 `today`。
    pub fn rollover_carryover_tasks(&mut self, today: NaiveDate) -> Result<usize> {
        let stamp = self.stamp();
        let today_key = time::date_key(today);
        let mut moved = 0usize;
        for task in &mut self.data.tasks {
            if task.deleted_at.is_some()
                || task.archived_at.is_some()
                || task.recurrence_template
                || !task.status.is_open()
                || task.routine_id.is_some()
            {
                continue;
            }
            let planned_before = task
                .planned_for
                .as_deref()
                .and_then(time::parse_date)
                .is_some_and(|d| d < today);
            if planned_before {
                task.planned_for = Some(today_key.clone());
                task.updated_at = stamp.clone();
                moved += 1;
            }
        }
        Ok(moved)
    }
}
