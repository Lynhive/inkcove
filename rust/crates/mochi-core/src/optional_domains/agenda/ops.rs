//! 所有写操作。每个操作只改它声明要改的字段，不做任何静默级联：
//!
//! - 日程结束不会自动标记已执行，任务不会因此完成；
//! - 普通时间块的执行与任务独立；重复发生的确认同步其独立事项实例；
//!   [`Editor::complete_entry_and_task`] 是普通任务的显式组合操作；
//! - 任务全部完成不会达成目标，目标达成不会实现愿景；
//! - 关联 / 取消关联 / 改父级只改关系字段；
//! - 归档只改默认可见性；删除父级只解除子项关联；删除任务留墓碑。

use anyhow::{anyhow, bail, Result};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
pub(super) use mochi_i18n::{message as msg, text as tr};
use serde::Deserialize;
use serde_json::{Map, Value};

use super::model::*;
use super::occurrences;
use super::recur;
use super::time;

pub(super) fn localized_error(key: &str, args: &[(&str, String)]) -> anyhow::Error {
    anyhow!(msg(key, args))
}

pub(super) fn missing_entity(kind: Kind, id: &str) -> anyhow::Error {
    localized_error(
        "core.agenda.error.entity_not_found_id",
        &[("kind", kind.label().to_owned()), ("id", id.to_owned())],
    )
}

pub(super) fn missing_entity_without_id(kind: Kind) -> anyhow::Error {
    localized_error(
        "core.agenda.error.entity_not_found",
        &[("kind", kind.label().to_owned())],
    )
}

fn missing_live_entity(kind: Kind, id: &str) -> anyhow::Error {
    localized_error(
        "core.agenda.error.entity_not_live",
        &[("kind", kind.label().to_owned()), ("id", id.to_owned())],
    )
}

/// 操作用的「现在」：本地墙钟 + UTC 元数据时间戳。测试里可以固定。
#[derive(Debug, Clone)]
pub struct Clock {
    pub now: NaiveDateTime,
    pub utc: String,
}

impl Clock {
    pub fn system() -> Self {
        Self {
            now: time::now(),
            utc: crate::jstime::now(),
        }
    }

    pub fn fixed(now: NaiveDateTime) -> Self {
        Self {
            now,
            utc: format!("{}:00.000Z", time::stamp(now)),
        }
    }

    pub fn today(&self) -> NaiveDate {
        self.now.date()
    }
}

pub fn new_id(kind: Kind) -> String {
    format!(
        "{}-{}-{}",
        kind.id_prefix(),
        crate::jstime::now_millis(),
        crate::paths::random_base36(6)
    )
}

// ---------------- 草稿 ----------------

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct WishDraft {
    pub title: String,
    pub note: String,
    pub project_id: Option<String>,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct GoalDraft {
    pub title: String,
    pub note: String,
    pub criteria: Vec<String>,
    pub wish_id: Option<String>,
    pub project_id: Option<String>,
    pub start_date: Option<String>,
    pub target_date: Option<String>,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct TaskDraft {
    pub title: String,
    pub note: String,
    pub goal_id: Option<String>,
    pub project_id: Option<String>,
    pub priority: Option<Priority>,
    pub start: Option<String>,
    pub due: Option<String>,
    pub planned_for: Option<String>,
    pub estimate_minutes: Option<u32>,
    pub source: String,
    pub steps: Vec<String>,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct EntryDraft {
    pub schedule_type: ScheduleType,
    pub title: String,
    pub note: String,
    pub task_id: Option<String>,
    pub start: String,
    pub end: String,
    pub all_day: bool,
    pub location: String,
    pub color: Option<String>,
    pub project_id: Option<String>,
    pub reminders: Vec<u32>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RoutineDraft {
    pub schedule_type: ScheduleType,
    pub title: String,
    pub note: String,
    pub task_id: Option<String>,
    pub rule: String,
    pub start_date: Option<String>,
    pub until: Option<String>,
    pub time: Option<String>,
    pub duration_minutes: Option<u32>,
    pub goal_id: Option<String>,
    pub project_id: Option<String>,
    pub reminders: Vec<u32>,
    pub color: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ProjectDraft {
    pub name: String,
    pub note: String,
    pub color: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct CountdownDraft {
    pub title: String,
    pub note: String,
    pub target_date: String,
    pub repeat: CountdownRepeat,
    pub pinned: bool,
    pub color: Option<String>,
    pub project_id: Option<String>,
    pub tags: Vec<String>,
}

/// 完成 / 取消任务后的提示信息：它还有哪些未来的计划时间块。
/// 默认保留，只有用户明确选择时才调用 [`Editor::cancel_future_entries`]。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FutureBlocks {
    pub entry_ids: Vec<String>,
}

// ---------------- 编辑 ----------------

pub struct Editor<'a> {
    pub data: &'a mut AgendaData,
    pub clock: Clock,
}

fn clean_title(title: &str, fallback: &str) -> Result<String> {
    let title = title.trim();
    if title.is_empty() {
        if fallback.is_empty() {
            bail!("{}", tr("core.agenda.error.title_required"));
        }
        return Ok(fallback.to_owned());
    }
    Ok(crate::text_util::truncate_chars(title, 200).to_owned())
}

fn clean_tags(tags: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for tag in tags {
        let tag = tag.trim().trim_start_matches('#').to_owned();
        if !tag.is_empty() && !out.contains(&tag) {
            out.push(tag);
        }
    }
    out
}

fn steps_from(titles: &[String]) -> Vec<Step> {
    titles
        .iter()
        .map(|t| t.trim())
        .filter(|t| !t.is_empty())
        .enumerate()
        .map(|(i, t)| Step {
            id: format!("s{}{}", crate::paths::random_base36(4), i),
            title: t.to_owned(),
            done: false,
        })
        .collect()
}

fn opt_due(value: Option<&str>) -> Result<Option<String>> {
    match value.map(str::trim).filter(|v| !v.is_empty()) {
        None => Ok(None),
        Some(v) => time::normalize_due(v).map(Some).ok_or_else(|| {
            localized_error("core.agenda.error.invalid_due", &[("value", v.to_owned())])
        }),
    }
}

fn opt_date(value: Option<&str>) -> Result<Option<String>> {
    match value.map(str::trim).filter(|v| !v.is_empty()) {
        None => Ok(None),
        Some(v) => time::normalize_date(v).map(Some).ok_or_else(|| {
            localized_error("core.agenda.error.invalid_date", &[("value", v.to_owned())])
        }),
    }
}

fn validate_goal_period(start_date: Option<&str>, target_date: Option<&str>) -> Result<()> {
    if start_date
        .zip(target_date)
        .is_some_and(|(start, target)| start > target)
    {
        bail!("{}", tr("core.agenda.error.goal_start_after_target"));
    }
    Ok(())
}

fn validate_task_period(start: Option<&str>, due: Option<&str>) -> Result<()> {
    let start_at = start.and_then(time::Due::parse).map(|value| match value {
        time::Due::Date(date) => date.and_time(NaiveTime::MIN),
        time::Due::At(at) => at,
    });
    if start_at
        .zip(due.and_then(time::Due::parse))
        .is_some_and(|(start, due)| match due {
            time::Due::Date(_) => start >= due.deadline(),
            time::Due::At(_) => start > due.deadline(),
        })
    {
        bail!("{}", tr("core.agenda.error.task_start_after_due"));
    }
    Ok(())
}

/// 解析一个时间段；全天时对齐到零点，结束至少晚于开始。
pub fn normalize_span(start: &str, end: &str, all_day: bool) -> Result<(String, String)> {
    let start_at = time::parse_stamp(start)
        .or_else(|| time::parse_date(start).map(|d| d.and_time(NaiveTime::MIN)))
        .ok_or_else(|| {
            localized_error(
                "core.agenda.error.invalid_start",
                &[("value", start.to_owned())],
            )
        })?;
    let mut end_at = time::parse_stamp(end)
        .or_else(|| {
            time::parse_date(end).map(|d| {
                // 全天日程的日期结束是包含式的：「到 25 号」= 26 号零点。
                if all_day {
                    time::add_days(d, 1).and_time(NaiveTime::MIN)
                } else {
                    d.and_time(NaiveTime::MIN)
                }
            })
        })
        .unwrap_or(start_at + chrono::Duration::minutes(60));
    let start_at = if all_day {
        start_at.date().and_time(NaiveTime::MIN)
    } else {
        start_at
    };
    if all_day && end_at.time() != NaiveTime::MIN {
        end_at = time::add_days(end_at.date(), 1).and_time(NaiveTime::MIN);
    }
    if end_at <= start_at {
        if all_day {
            end_at = time::add_days(start_at.date(), 1).and_time(NaiveTime::MIN);
        } else {
            bail!("{}", tr("core.agenda.error.end_before_start"));
        }
    }
    Ok((time::stamp(start_at), time::stamp(end_at)))
}

impl<'a> Editor<'a> {
    pub fn new(data: &'a mut AgendaData, clock: Clock) -> Self {
        Self { data, clock }
    }

    pub(super) fn stamp(&self) -> String {
        self.clock.utc.clone()
    }

    // ---------------- 校验 ----------------

    fn check_project(&self, id: Option<&str>) -> Result<()> {
        if let Some(id) = id {
            if self.data.live_project(id).is_none() {
                return Err(missing_live_entity(Kind::Project, id));
            }
        }
        Ok(())
    }

    fn check_goal(&self, id: Option<&str>) -> Result<()> {
        if let Some(id) = id {
            if self.data.live_goal(id).is_none() {
                return Err(missing_live_entity(Kind::Goal, id));
            }
        }
        Ok(())
    }

    fn check_wish(&self, id: Option<&str>) -> Result<()> {
        if let Some(id) = id {
            if self.data.live_wish(id).is_none() {
                return Err(missing_live_entity(Kind::Wish, id));
            }
        }
        Ok(())
    }

    fn check_task(&self, id: Option<&str>) -> Result<()> {
        if let Some(id) = id {
            if self.data.live_task(id).is_none() {
                return Err(missing_live_entity(Kind::Task, id));
            }
        }
        Ok(())
    }

    // ---------------- 创建 ----------------

    pub fn create_wish(&mut self, draft: WishDraft) -> Result<String> {
        self.check_project(draft.project_id.as_deref())?;
        let id = new_id(Kind::Wish);
        let now = self.stamp();
        self.data.wishes.push(Wish {
            id: id.clone(),
            title: clean_title(&draft.title, "")?,
            note: draft.note.trim().to_owned(),
            project_id: draft.project_id,
            tags: clean_tags(&draft.tags),
            created_at: now.clone(),
            updated_at: now,
            ..Default::default()
        });
        Ok(id)
    }

    pub fn create_goal(&mut self, draft: GoalDraft) -> Result<String> {
        self.check_wish(draft.wish_id.as_deref())?;
        self.check_project(draft.project_id.as_deref())?;
        let start_date = opt_date(draft.start_date.as_deref())?;
        let target_date = opt_date(draft.target_date.as_deref())?;
        validate_goal_period(start_date.as_deref(), target_date.as_deref())?;
        let id = new_id(Kind::Goal);
        let now = self.stamp();
        self.data.goals.push(Goal {
            id: id.clone(),
            title: clean_title(&draft.title, "")?,
            note: draft.note.trim().to_owned(),
            criteria: steps_from(&draft.criteria),
            wish_id: draft.wish_id,
            project_id: draft.project_id,
            start_date,
            target_date,
            tags: clean_tags(&draft.tags),
            created_at: now.clone(),
            updated_at: now,
            ..Default::default()
        });
        Ok(id)
    }

    pub fn create_task(&mut self, draft: TaskDraft) -> Result<String> {
        self.check_goal(draft.goal_id.as_deref())?;
        self.check_project(draft.project_id.as_deref())?;
        let start = opt_due(draft.start.as_deref())?;
        let due = opt_due(draft.due.as_deref())?;
        validate_task_period(start.as_deref(), due.as_deref())?;
        let id = new_id(Kind::Task);
        let now = self.stamp();
        self.data.tasks.push(Task {
            id: id.clone(),
            title: clean_title(&draft.title, "")?,
            note: draft.note.trim().to_owned(),
            goal_id: draft.goal_id,
            project_id: draft.project_id,
            priority: draft.priority.unwrap_or_default(),
            start,
            due,
            planned_for: opt_date(draft.planned_for.as_deref())?,
            estimate_minutes: draft.estimate_minutes.filter(|m| *m > 0),
            source: draft.source.trim().to_owned(),
            steps: steps_from(&draft.steps),
            tags: clean_tags(&draft.tags),
            created_at: now.clone(),
            updated_at: now,
            ..Default::default()
        });
        Ok(id)
    }

    pub fn create_entry(&mut self, draft: EntryDraft) -> Result<String> {
        if draft.schedule_type == ScheduleType::DailyLife {
            if draft.task_id.is_some() {
                bail!("{}", tr("core.agenda.error.daily_life_task_link"));
            }
            if draft.all_day {
                bail!("{}", tr("core.agenda.error.daily_life_requires_time"));
            }
        }
        self.check_task(draft.task_id.as_deref())?;
        self.check_project(draft.project_id.as_deref())?;
        let (start, end) = normalize_span(&draft.start, &draft.end, draft.all_day)?;
        let title = if draft.task_id.is_some() {
            String::new()
        } else {
            clean_title(&draft.title, "")?
        };
        let id = new_id(Kind::Entry);
        let now = self.stamp();
        self.data.entries.push(Entry {
            id: id.clone(),
            schedule_type: draft.schedule_type,
            title,
            note: draft.note.trim().to_owned(),
            task_id: draft.task_id,
            start,
            end,
            all_day: draft.all_day,
            location: draft.location.trim().to_owned(),
            color: draft.color,
            project_id: draft.project_id,
            reminders: draft.reminders,
            created_at: now.clone(),
            updated_at: now,
            ..Default::default()
        });
        Ok(id)
    }

    /// 给任务新增一个时间块。每次排期都只是新增，从不覆盖已有的块。
    pub fn schedule_task(&mut self, task_id: &str, start: &str, end: &str) -> Result<String> {
        self.check_task(Some(task_id))?;
        self.create_entry(EntryDraft {
            task_id: Some(task_id.to_owned()),
            start: start.to_owned(),
            end: end.to_owned(),
            ..Default::default()
        })
    }

    pub fn create_routine(&mut self, draft: RoutineDraft) -> Result<String> {
        self.check_task(draft.task_id.as_deref())?;
        if draft.schedule_type == ScheduleType::DailyLife && draft.task_id.is_some() {
            bail!("{}", tr("core.agenda.error.daily_life_task_link"));
        }
        if draft.schedule_type == ScheduleType::DailyLife
            && draft
                .time
                .as_deref()
                .map(str::trim)
                .is_none_or(str::is_empty)
        {
            bail!("{}", tr("core.agenda.error.daily_life_requires_fixed_time"));
        }
        self.check_goal(draft.goal_id.as_deref())?;
        self.check_project(draft.project_id.as_deref())?;
        let rule = recur::normalize(&draft.rule).ok_or_else(|| {
            localized_error(
                "core.agenda.error.invalid_recurrence_value",
                &[("value", draft.rule.clone())],
            )
        })?;
        let time = match draft
            .time
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
        {
            Some(t) => Some(time::parse_hm(t).map(time::hm).ok_or_else(|| {
                localized_error("core.agenda.error.invalid_time", &[("value", t.to_owned())])
            })?),
            None => None,
        };
        let id = new_id(Kind::Routine);
        let now = self.stamp();
        self.data.routines.push(Routine {
            id: id.clone(),
            schedule_type: draft.schedule_type,
            title: clean_title(&draft.title, "")?,
            note: draft.note.trim().to_owned(),
            task_id: draft.task_id,
            rule,
            start_date: opt_date(draft.start_date.as_deref())?
                .unwrap_or_else(|| time::date_key(self.clock.today())),
            until: opt_date(draft.until.as_deref())?,
            time,
            duration_minutes: draft
                .duration_minutes
                .filter(|m| *m > 0)
                .unwrap_or(30)
                .min(24 * 60 * 30),
            goal_id: draft.goal_id,
            project_id: draft.project_id,
            reminders: draft.reminders,
            color: draft.color,
            created_at: now.clone(),
            updated_at: now,
            ..Default::default()
        });
        let stamp = self.stamp();
        occurrences::reconcile(self.data, self.clock.today(), &stamp)?;
        Ok(id)
    }

    pub fn create_project(&mut self, draft: ProjectDraft) -> Result<String> {
        let id = new_id(Kind::Project);
        let now = self.stamp();
        self.data.projects.push(Project {
            id: id.clone(),
            name: clean_title(&draft.name, "")?,
            note: draft.note.trim().to_owned(),
            color: draft.color,
            created_at: now.clone(),
            updated_at: now,
            ..Default::default()
        });
        Ok(id)
    }

    pub fn create_countdown(&mut self, draft: CountdownDraft) -> Result<String> {
        self.check_project(draft.project_id.as_deref())?;
        let target_date = opt_date(Some(&draft.target_date))?
            .ok_or_else(|| anyhow!(tr("core.agenda.error.target_date_required")))?;
        let id = new_id(Kind::Countdown);
        let now = self.stamp();
        self.data.countdowns.push(Countdown {
            id: id.clone(),
            title: clean_title(&draft.title, "")?,
            note: draft.note.trim().to_owned(),
            target_date,
            repeat: draft.repeat,
            pinned: draft.pinned,
            color: draft.color,
            project_id: draft.project_id,
            tags: clean_tags(&draft.tags),
            created_at: now.clone(),
            updated_at: now,
            ..Default::default()
        });
        Ok(id)
    }

    // ---------------- 更新 ----------------

    /// 按字段白名单修改一条记录。状态、删除、归档走各自的专用操作。
    ///
    /// 值为 `null` 表示清空。只动 patch 里出现的字段。
    pub fn update(&mut self, id: &str, patch: &Map<String, Value>) -> Result<()> {
        let kind = Kind::of_id(id).ok_or_else(|| {
            localized_error(
                "core.agenda.error.unknown_record_id",
                &[("id", id.to_owned())],
            )
        })?;
        let allowed: &[&str] = match kind {
            Kind::Wish => &["title", "note", "project_id", "tags"],
            Kind::Goal => &[
                "title",
                "note",
                "criteria",
                "wish_id",
                "project_id",
                "start_date",
                "target_date",
                "result_note",
                "tags",
            ],
            Kind::Task => &[
                "title",
                "note",
                "goal_id",
                "project_id",
                "priority",
                "start",
                "due",
                "planned_for",
                "estimate_minutes",
                "actual_minutes",
                "source",
                "steps",
                "tags",
            ],
            Kind::Entry => &[
                "schedule_type",
                "title",
                "note",
                "task_id",
                "start",
                "end",
                "all_day",
                "location",
                "color",
                "project_id",
                "reminders",
                "actual_minutes",
            ],
            Kind::Routine => &[
                "schedule_type",
                "title",
                "note",
                "task_id",
                "rule",
                "start_date",
                "until",
                "time",
                "duration_minutes",
                "goal_id",
                "project_id",
                "reminders",
                "color",
            ],
            Kind::Project => &["name", "note", "color"],
            Kind::Countdown => &[
                "title",
                "note",
                "target_date",
                "repeat",
                "pinned",
                "color",
                "project_id",
                "tags",
            ],
        };
        let mut clean = Map::new();
        for (key, value) in patch {
            if !allowed.contains(&key.as_str()) {
                bail!(
                    "{}",
                    mochi_i18n::message(
                        "core.agenda.error.kind.field_edit",
                        &[("kind", kind.label().to_owned()), ("field", key.clone()),],
                    )
                );
            }
            clean.insert(key.clone(), self.normalize_field(kind, key, value)?);
        }
        if clean.is_empty() {
            return Ok(());
        }
        // 关系目标必须存在。
        let target = |key: &str| clean.get(key).and_then(Value::as_str).map(str::to_owned);
        self.check_goal(target("goal_id").as_deref())?;
        self.check_wish(target("wish_id").as_deref())?;
        self.check_task(target("task_id").as_deref())?;
        self.check_project(target("project_id").as_deref())?;
        if kind == Kind::Entry {
            let entry = self
                .data
                .entry(id)
                .ok_or_else(|| missing_entity(Kind::Entry, id))?;
            let schedule_type = clean
                .get("schedule_type")
                .and_then(Value::as_str)
                .and_then(ScheduleType::from_wire)
                .unwrap_or(entry.schedule_type);
            let task_id = match clean.get("task_id") {
                Some(Value::String(value)) if !value.is_empty() => Some(value.as_str()),
                Some(Value::Null) => None,
                _ => entry.task_id.as_deref(),
            };
            let all_day = clean
                .get("all_day")
                .and_then(Value::as_bool)
                .unwrap_or(entry.all_day);
            if schedule_type == ScheduleType::DailyLife {
                if task_id.is_some() {
                    bail!("{}", tr("core.agenda.error.daily_life_task_link"));
                }
                if all_day {
                    bail!("{}", tr("core.agenda.error.daily_life_requires_time"));
                }
            }
        }
        if kind == Kind::Routine {
            let routine = self
                .data
                .routine(id)
                .ok_or_else(|| missing_entity(Kind::Routine, id))?;
            let schedule_type = clean
                .get("schedule_type")
                .and_then(Value::as_str)
                .and_then(ScheduleType::from_wire)
                .unwrap_or(routine.schedule_type);
            let time = match clean.get("time") {
                Some(Value::String(value)) if !value.is_empty() => Some(value.as_str()),
                Some(Value::Null) => None,
                _ => routine.time.as_deref(),
            };
            if schedule_type == ScheduleType::DailyLife && time.is_none() {
                bail!("{}", tr("core.agenda.error.daily_life_requires_fixed_time"));
            }
        }
        if kind == Kind::Goal {
            let goal = self
                .data
                .goal(id)
                .ok_or_else(|| missing_entity(Kind::Goal, id))?;
            let patched_date = |key: &str, current: &Option<String>| match clean.get(key) {
                Some(Value::Null) => None,
                Some(Value::String(value)) => Some(value.clone()),
                _ => current.clone(),
            };
            let start_date = patched_date("start_date", &goal.start_date);
            let target_date = patched_date("target_date", &goal.target_date);
            validate_goal_period(start_date.as_deref(), target_date.as_deref())?;
        }
        if kind == Kind::Task {
            let task = self
                .data
                .task(id)
                .ok_or_else(|| missing_entity(Kind::Task, id))?;
            let patched = |key: &str, current: &Option<String>| match clean.get(key) {
                Some(Value::Null) => None,
                Some(Value::String(value)) => Some(value.clone()),
                _ => current.clone(),
            };
            validate_task_period(
                patched("start", &task.start).as_deref(),
                patched("due", &task.due).as_deref(),
            )?;
        }
        let stamp = self.stamp();
        macro_rules! merge {
            ($items:expr) => {{
                let item = $items.iter_mut().find(|r| r.id == id).ok_or_else(|| {
                    anyhow!(
                        "{}",
                        mochi_i18n::message(
                            "core.agenda.error.kind.not_found",
                            &[("kind", kind.label().to_owned()), ("id", id.to_owned())],
                        )
                    )
                })?;
                let mut value = serde_json::to_value(&*item)?;
                let object = value.as_object_mut().expect("记录序列化为对象");
                for (key, v) in &clean {
                    if v.is_null() {
                        object.remove(key);
                    } else {
                        object.insert(key.clone(), v.clone());
                    }
                }
                let mut next = serde_json::from_value(value)?;
                std::mem::swap(item, &mut next);
                item.updated_at = stamp;
            }};
        }
        match kind {
            Kind::Wish => merge!(self.data.wishes),
            Kind::Goal => merge!(self.data.goals),
            Kind::Task => merge!(self.data.tasks),
            Kind::Entry => {
                merge!(self.data.entries);
                let entry = self.data.entry_mut(id).expect("刚更新过");
                if entry.schedule_type == ScheduleType::DailyLife {
                    if matches!(entry.status, EntryStatus::Done | EntryStatus::Skipped) {
                        entry.status = EntryStatus::Planned;
                    }
                    if entry.status != EntryStatus::Cancelled {
                        entry.confirmed_at = None;
                    }
                    entry.actual_minutes = None;
                }
                let (start, end) = normalize_span(&entry.start, &entry.end, entry.all_day)?;
                entry.start = start;
                entry.end = end;
                if entry.task_id.is_some() {
                    entry.title.clear();
                } else if entry.title.trim().is_empty() && entry.routine_id.is_none() {
                    bail!("{}", tr("core.agenda.error.schedule_title_required"));
                }
            }
            Kind::Routine => merge!(self.data.routines),
            Kind::Project => merge!(self.data.projects),
            Kind::Countdown => merge!(self.data.countdowns),
        }
        if kind == Kind::Routine
            && clean
                .keys()
                .any(|key| matches!(key.as_str(), "rule" | "start_date" | "until" | "task_id"))
        {
            if let Some(routine) = self.data.routine_mut(id) {
                routine.materialized_through = None;
            }
            let stamp = self.stamp();
            occurrences::reconcile(self.data, self.clock.today(), &stamp)?;
        }
        Ok(())
    }

    fn normalize_field(&self, kind: Kind, key: &str, value: &Value) -> Result<Value> {
        if value.is_null() {
            if matches!(
                key,
                "title" | "name" | "end" | "rule" | "schedule_type" | "repeat"
            ) || (key == "start" && kind != Kind::Task)
                || matches!(key, "recurrence_template")
                || (key == "start_date" && kind != Kind::Goal)
                || (key == "target_date" && kind == Kind::Countdown)
            {
                bail!(
                    "{}",
                    msg(
                        "core.agenda.error.field_cannot_clear",
                        &[("field", key.to_owned())]
                    )
                );
            }
            return Ok(Value::Null);
        }
        let text = value.as_str().map(str::trim);
        Ok(match key {
            "title" | "name" => Value::String(clean_title(text.unwrap_or_default(), "")?),
            "note" | "source" | "location" | "result_note" => {
                Value::String(text.unwrap_or_default().to_owned())
            }
            "due" => opt_due(text)?.map(Value::String).unwrap_or(Value::Null),
            "start" if kind == Kind::Task => {
                opt_due(text)?.map(Value::String).unwrap_or(Value::Null)
            }
            "target_date" if kind == Kind::Countdown => Value::String(
                opt_date(text)?
                    .ok_or_else(|| anyhow!(tr("core.agenda.error.target_date_required")))?,
            ),
            "planned_for" | "target_date" | "until" => {
                opt_date(text)?.map(Value::String).unwrap_or(Value::Null)
            }
            "start_date" if kind == Kind::Goal => {
                opt_date(text)?.map(Value::String).unwrap_or(Value::Null)
            }
            "start_date" => Value::String(
                opt_date(text)?
                    .ok_or_else(|| anyhow!(tr("core.agenda.error.start_date_required")))?,
            ),
            "start" | "end" => {
                let raw = text.unwrap_or_default();
                Value::String(
                    time::normalize_stamp(raw)
                        .or_else(|| time::normalize_date(raw).map(|d| format!("{d}T00:00")))
                        .ok_or_else(|| {
                            localized_error(
                                "core.agenda.error.invalid_datetime",
                                &[("value", raw.to_owned())],
                            )
                        })?,
                )
            }
            "time" => match text.filter(|t| !t.is_empty()) {
                Some(t) => Value::String(time::parse_hm(t).map(time::hm).ok_or_else(|| {
                    localized_error("core.agenda.error.invalid_time", &[("value", t.to_owned())])
                })?),
                None => Value::Null,
            },
            "rule" => Value::String(
                recur::normalize(text.unwrap_or_default())
                    .ok_or_else(|| anyhow!(tr("core.agenda.error.invalid_recurrence")))?,
            ),
            "priority" => Value::String(
                Priority::from_wire(text.unwrap_or_default())
                    .ok_or_else(|| anyhow!(tr("core.agenda.error.invalid_priority")))?
                    .wire()
                    .into(),
            ),
            "tags" => {
                let tags: Vec<String> = serde_json::from_value(value.clone())?;
                serde_json::to_value(clean_tags(&tags))?
            }
            "steps" | "criteria" => {
                // 允许传字符串数组（新建步骤）或完整步骤对象（保留勾选状态）。
                let items = value.as_array().ok_or_else(|| {
                    localized_error(
                        "core.agenda.error.field_requires_array",
                        &[("field", key.to_owned())],
                    )
                })?;
                let steps: Vec<Step> = items
                    .iter()
                    .filter_map(|item| match item {
                        Value::String(s) if !s.trim().is_empty() => Some(Step {
                            id: format!("s{}", crate::paths::random_base36(6)),
                            title: s.trim().to_owned(),
                            done: false,
                        }),
                        Value::Object(_) => serde_json::from_value::<Step>(item.clone())
                            .ok()
                            .filter(|s| !s.title.trim().is_empty())
                            .map(|mut s| {
                                if s.id.is_empty() {
                                    s.id = format!("s{}", crate::paths::random_base36(6));
                                }
                                s
                            }),
                        _ => None,
                    })
                    .collect();
                serde_json::to_value(steps)?
            }
            "goal_id" | "wish_id" | "task_id" | "project_id" => {
                match text.filter(|t| !t.is_empty()) {
                    Some(t) => Value::String(t.to_owned()),
                    None => Value::Null,
                }
            }
            "estimate_minutes" | "duration_minutes" | "actual_minutes" => {
                let minutes = value.as_u64().ok_or_else(|| {
                    localized_error(
                        "core.agenda.error.field_requires_minutes",
                        &[("field", key.to_owned())],
                    )
                })?;
                if minutes == 0 {
                    if key == "duration_minutes" {
                        bail!("{}", tr("core.agenda.error.duration_must_be_positive"));
                    }
                    Value::Null
                } else {
                    Value::from(minutes.min(24 * 60 * 30))
                }
            }
            "reminders" => {
                let minutes: Vec<u32> = serde_json::from_value(value.clone())?;
                serde_json::to_value(minutes)?
            }
            "all_day" | "pinned" => Value::Bool(value.as_bool().unwrap_or(false)),
            "repeat" => Value::String(
                CountdownRepeat::from_wire(text.unwrap_or_default())
                    .ok_or_else(|| {
                        localized_error(
                            "core.agenda.error.invalid_countdown_repeat",
                            &[("value", text.unwrap_or_default().to_owned())],
                        )
                    })?
                    .wire()
                    .into(),
            ),
            "schedule_type" => Value::String(
                ScheduleType::from_wire(text.unwrap_or_default())
                    .ok_or_else(|| anyhow!(tr("core.agenda.error.invalid_schedule_type")))?
                    .wire()
                    .into(),
            ),
            "color" => match text.filter(|t| !t.is_empty()) {
                Some(t) => Value::String(t.to_owned()),
                None => Value::Null,
            },
            _ => {
                let _ = kind;
                value.clone()
            }
        })
    }

    /// 只改关系字段：子项的标题、日期、状态一概不动。`parent` 为空表示解除关联。
    pub fn link(&mut self, child: &str, parent: Option<&str>) -> Result<()> {
        let child_kind = Kind::of_id(child).ok_or_else(|| {
            localized_error(
                "core.agenda.error.unknown_record_id",
                &[("id", child.to_owned())],
            )
        })?;
        let parent_kind = parent.and_then(Kind::of_id);
        let key = match (child_kind, parent_kind, parent) {
            (_, Some(Kind::Project), _) => "project_id",
            (Kind::Goal, Some(Kind::Wish) | None, _) => "wish_id",
            (Kind::Task | Kind::Routine, Some(Kind::Goal) | None, _) => "goal_id",
            (Kind::Entry, Some(Kind::Task) | None, _) => "task_id",
            (c, Some(p), _) => bail!(
                "{}",
                mochi_i18n::message(
                    "core.agenda.error.kind.invalid_parent",
                    &[
                        ("child", c.label().to_owned()),
                        ("parent", p.label().to_owned()),
                    ],
                )
            ),
            (c, None, _) => bail!(
                "{}",
                mochi_i18n::message(
                    "core.agenda.error.kind.no_parent",
                    &[("kind", c.label().to_owned())],
                )
            ),
        };
        let mut patch = Map::new();
        patch.insert(
            key.into(),
            parent
                .map(|p| Value::String(p.to_owned()))
                .unwrap_or(Value::Null),
        );
        if child_kind == Kind::Entry && key == "task_id" && parent.is_none() {
            // 解除关联后成为独立日程：沿用任务标题作为自己的标题，免得变成空白。
            let title = self
                .data
                .entry(child)
                .map(|e| self.data.entry_title(e))
                .unwrap_or_default();
            patch.insert(
                "title".into(),
                Value::String(if title.is_empty() {
                    mochi_i18n::text("ui.agenda.kind.entry").into()
                } else {
                    title
                }),
            );
            let entry = self
                .data
                .entry_mut(child)
                .ok_or_else(|| missing_entity_without_id(Kind::Entry))?;
            entry.detached_task_title = None;
        }
        self.update(child, &patch)
    }

    // ---------------- 状态 ----------------

    pub fn set_wish_status(&mut self, id: &str, status: WishStatus) -> Result<()> {
        let stamp = self.stamp();
        let wish = self
            .data
            .wish_mut(id)
            .ok_or_else(|| missing_entity(Kind::Wish, id))?;
        wish.status = status;
        wish.closed_at = (status != WishStatus::Open).then(|| stamp.clone());
        wish.updated_at = stamp;
        Ok(())
    }

    /// 目标的结果由用户判定。任务完成与否不影响这里。
    pub fn set_goal_status(
        &mut self,
        id: &str,
        status: GoalStatus,
        result_note: Option<&str>,
    ) -> Result<()> {
        let stamp = self.stamp();
        let goal = self
            .data
            .goal_mut(id)
            .ok_or_else(|| missing_entity(Kind::Goal, id))?;
        goal.status = status;
        goal.closed_at = (!status.is_open()).then(|| stamp.clone());
        if let Some(note) = result_note {
            goal.result_note = note.trim().to_owned();
        }
        goal.updated_at = stamp;
        Ok(())
    }

    /// 改任务状态。完成或取消时返回它未来仍在计划中的时间块，由调用方询问用户是否取消；
    /// 这里不会碰任何时间块。重新打开也不会恢复之前取消的块。
    pub fn set_task_status(&mut self, id: &str, status: TaskStatus) -> Result<FutureBlocks> {
        let stamp = self.stamp();
        let task = self
            .data
            .task_mut(id)
            .ok_or_else(|| missing_entity(Kind::Task, id))?;
        if task.deleted_at.is_some() {
            bail!("{}", tr("core.agenda.error.restore_deleted_task_first"));
        }
        task.status = status;
        task.completed_at = (status == TaskStatus::Done).then(|| stamp.clone());
        task.updated_at = stamp;
        Ok(if status.is_open() {
            FutureBlocks::default()
        } else {
            self.future_blocks(id)
        })
    }

    pub fn complete_task(&mut self, id: &str) -> Result<FutureBlocks> {
        self.set_task_status(id, TaskStatus::Done)
    }

    /// 任务还没开始的未来计划块。
    pub fn future_blocks(&self, task_id: &str) -> FutureBlocks {
        let now = self.clock.now;
        FutureBlocks {
            entry_ids: self
                .data
                .entries
                .iter()
                .filter(|e| {
                    e.task_id.as_deref() == Some(task_id) && e.status == EntryStatus::Planned
                })
                .filter(|e| time::parse_stamp(&e.start).is_some_and(|s| s > now))
                .map(|e| e.id.clone())
                .collect(),
        }
    }

    /// 批量取消时间块，但只取消「未来且仍在计划中」的；历史和已处理的原样保留。
    pub fn cancel_future_entries(&mut self, ids: &[String]) -> usize {
        let now = self.clock.now;
        let stamp = self.stamp();
        let mut count = 0;
        for entry in self.data.entries.iter_mut() {
            if !ids.contains(&entry.id) || entry.status != EntryStatus::Planned {
                continue;
            }
            if time::parse_stamp(&entry.start).is_none_or(|s| s <= now) {
                continue;
            }
            entry.status = EntryStatus::Cancelled;
            entry.updated_at = stamp.clone();
            count += 1;
        }
        count
    }

    /// 标记日程执行状态；重复发生同步其事项终态，普通任务块不改变任务生命周期。
    pub fn set_entry_status(
        &mut self,
        id: &str,
        status: EntryStatus,
        actual_minutes: Option<u32>,
    ) -> Result<()> {
        self.ensure_entry_status_allowed(id, status)?;
        let stamp = self.stamp();
        let entry = self
            .data
            .entry_mut(id)
            .ok_or_else(|| missing_entity(Kind::Entry, id))?;
        entry.status = status;
        entry.confirmed_at = (status != EntryStatus::Planned).then(|| stamp.clone());
        if status == EntryStatus::Done {
            if let Some(m) = actual_minutes {
                entry.actual_minutes = Some(m).filter(|m| *m > 0);
            }
        } else {
            entry.actual_minutes = None;
        }
        entry.updated_at = stamp;
        // 一个重复发生本身就是独立事项；处理其日程结果同时处理该发生。
        // 普通任务的执行块仍保持与任务生命周期独立。
        let occurrence_task =
            entry
                .routine_id
                .as_ref()
                .zip(entry.task_id.as_ref())
                .map(|(routine_id, task_id)| {
                    (
                        routine_id.clone(),
                        task_id.clone(),
                        entry.occurrence.clone(),
                    )
                });
        if let Some((routine_id, task_id, occurrence)) = occurrence_task {
            if self.data.task(&task_id).is_some_and(|task| {
                task.routine_id.as_ref() == Some(&routine_id) && task.occurrence == occurrence
            }) {
                let task_status = match status {
                    EntryStatus::Done => TaskStatus::Done,
                    EntryStatus::Skipped => TaskStatus::Failed,
                    EntryStatus::Cancelled => TaskStatus::Cancelled,
                    EntryStatus::Planned => TaskStatus::Todo,
                };
                self.set_task_status(&task_id, task_status)?;
            }
        }
        Ok(())
    }

    /// 显式组合操作：「已执行，并完成任务」。
    pub fn complete_entry_and_task(&mut self, id: &str) -> Result<FutureBlocks> {
        self.ensure_entry_status_allowed(id, EntryStatus::Done)?;
        self.set_entry_status(id, EntryStatus::Done, None)?;
        let task_id = self
            .data
            .entry(id)
            .and_then(|e| e.task_id.clone())
            .ok_or_else(|| anyhow!(tr("core.agenda.error.entry_has_no_task")))?;
        let mut future = self.complete_task(&task_id)?;
        future.entry_ids.retain(|e| e != id);
        Ok(future)
    }

    /// 日常作息只支持计划中 / 已取消状态，不接受执行结果。
    /// 虚拟发生也在落盘前检查，避免失败时留下多余 Entry。
    pub fn ensure_entry_status_allowed(&self, key: &str, status: EntryStatus) -> Result<()> {
        if !matches!(status, EntryStatus::Done | EntryStatus::Skipped) {
            return Ok(());
        }
        let schedule_type = if let Some(entry) = self.data.entry(key) {
            entry.schedule_type
        } else if let Some((routine_id, date)) = key.split_once('@') {
            if time::parse_date(date).is_none() {
                bail!(
                    "{}",
                    msg(
                        "core.agenda.error.invalid_occurrence_date",
                        &[("key", key.to_owned())]
                    )
                );
            }
            let occurrence = time::date_key(time::parse_date(date).expect("checked above"));
            self.data
                .entries
                .iter()
                .find(|entry| {
                    entry.routine_id.as_deref() == Some(routine_id)
                        && entry.occurrence.as_deref() == Some(occurrence.as_str())
                })
                .map(|entry| entry.schedule_type)
                .or_else(|| {
                    self.data
                        .routine(routine_id)
                        .map(|routine| routine.schedule_type)
                })
                .ok_or_else(|| missing_entity(Kind::Routine, routine_id))?
        } else {
            bail!(
                "{}",
                msg(
                    "core.agenda.error.entry_not_found_key",
                    &[("key", key.to_owned())]
                )
            );
        };
        if !schedule_type.tracks_completion() {
            bail!(
                "{}",
                tr("core.agenda.error.daily_life_no_completion_status")
            );
        }
        Ok(())
    }

    pub fn move_entry(&mut self, id: &str, start: NaiveDateTime, end: NaiveDateTime) -> Result<()> {
        let all_day = self
            .data
            .entry(id)
            .ok_or_else(|| missing_entity(Kind::Entry, id))?
            .all_day;
        let (start, end) = normalize_span(&time::stamp(start), &time::stamp(end), all_day)?;
        let stamp = self.stamp();
        let entry = self.data.entry_mut(id).expect("上面查过");
        entry.start = start;
        entry.end = end;
        entry.updated_at = stamp;
        Ok(())
    }

    pub fn set_routine_status(&mut self, id: &str, status: RoutineStatus) -> Result<()> {
        let stamp = self.stamp();
        let routine = self
            .data
            .routine_mut(id)
            .ok_or_else(|| missing_entity(Kind::Routine, id))?;
        routine.status = status;
        routine.updated_at = stamp;
        Ok(())
    }

    /// 把条目键解析成真实日程 ID，虚拟发生会被落地。
    pub fn resolve_entry(&mut self, key: &str) -> Result<String> {
        if self.data.entry(key).is_some() {
            return Ok(key.to_owned());
        }
        if let Some((routine, date)) = key.split_once('@') {
            let date = time::parse_date(date).ok_or_else(|| {
                localized_error(
                    "core.agenda.error.invalid_occurrence_date",
                    &[("key", key.to_owned())],
                )
            })?;
            return self.materialize(routine, date);
        }
        if self.data.entry(key).is_none() {
            bail!(
                "{}",
                msg(
                    "core.agenda.error.entry_not_found_key",
                    &[("key", key.to_owned())]
                )
            );
        }
        Ok(key.to_owned())
    }

    /// 累加专注时长（分钟）：支持任务 `tsk-…`、日程 `ent-…` 或重复发生 `rtn-…@YYYY-MM-DD`。
    pub fn add_focus_minutes(&mut self, key: &str, minutes: u32) -> Result<String> {
        let add = minutes.min(24 * 60 * 30);
        if add == 0 {
            return Ok(key.to_owned());
        }
        let stamp = self.stamp();
        if Kind::of_id(key) == Some(Kind::Task) {
            let task = self
                .data
                .task_mut(key)
                .ok_or_else(|| missing_entity(Kind::Task, key))?;
            task.actual_minutes = Some(task.actual_minutes.unwrap_or(0).saturating_add(add));
            task.updated_at = stamp;
            return Ok(key.to_owned());
        }
        let id = self.resolve_entry(key)?;
        let entry = self
            .data
            .entry_mut(&id)
            .ok_or_else(|| missing_entity(Kind::Entry, &id))?;
        if entry.schedule_type != ScheduleType::DailyLife {
            entry.actual_minutes = Some(entry.actual_minutes.unwrap_or(0).saturating_add(add));
            entry.updated_at = stamp;
        }
        Ok(id)
    }

    pub fn toggle_step(&mut self, id: &str, step_id: &str) -> Result<()> {
        let stamp = self.stamp();
        let steps = match Kind::of_id(id) {
            Some(Kind::Task) => {
                &mut self
                    .data
                    .task_mut(id)
                    .ok_or_else(|| missing_entity_without_id(Kind::Task))?
                    .steps
            }
            Some(Kind::Goal) => {
                &mut self
                    .data
                    .goal_mut(id)
                    .ok_or_else(|| missing_entity_without_id(Kind::Goal))?
                    .criteria
            }
            _ => bail!(
                "{}",
                tr("core.agenda.error.only_task_steps_or_goal_criteria")
            ),
        };
        let step = steps
            .iter_mut()
            .find(|s| s.id == step_id)
            .ok_or_else(|| anyhow!(tr("core.agenda.error.step_not_found")))?;
        step.done = !step.done;
        match Kind::of_id(id) {
            Some(Kind::Task) => self.data.task_mut(id).expect("存在").updated_at = stamp,
            _ => self.data.goal_mut(id).expect("存在").updated_at = stamp,
        }
        Ok(())
    }

    pub fn add_step(&mut self, id: &str, title: &str) -> Result<()> {
        let title = clean_title(title, "")?;
        let stamp = self.stamp();
        let step = Step {
            id: format!("s{}", crate::paths::random_base36(6)),
            title,
            done: false,
        };
        match Kind::of_id(id) {
            Some(Kind::Task) => {
                let t = self
                    .data
                    .task_mut(id)
                    .ok_or_else(|| missing_entity_without_id(Kind::Task))?;
                t.steps.push(step);
                t.updated_at = stamp;
            }
            Some(Kind::Goal) => {
                let g = self
                    .data
                    .goal_mut(id)
                    .ok_or_else(|| missing_entity_without_id(Kind::Goal))?;
                g.criteria.push(step);
                g.updated_at = stamp;
            }
            _ => bail!("{}", tr("core.agenda.error.only_task_or_goal_has_steps")),
        }
        Ok(())
    }

    pub fn remove_step(&mut self, id: &str, step_id: &str) -> Result<()> {
        let stamp = self.stamp();
        match Kind::of_id(id) {
            Some(Kind::Task) => {
                let t = self
                    .data
                    .task_mut(id)
                    .ok_or_else(|| missing_entity_without_id(Kind::Task))?;
                t.steps.retain(|s| s.id != step_id);
                t.updated_at = stamp;
            }
            Some(Kind::Goal) => {
                let g = self
                    .data
                    .goal_mut(id)
                    .ok_or_else(|| missing_entity_without_id(Kind::Goal))?;
                g.criteria.retain(|s| s.id != step_id);
                g.updated_at = stamp;
            }
            _ => bail!("{}", tr("core.agenda.error.only_task_or_goal_has_steps")),
        }
        Ok(())
    }

    // ---------------- 归档 / 删除 ----------------

    pub fn update_settings(&mut self, patch: &Map<String, Value>) -> Result<()> {
        let mut value = serde_json::to_value(&self.data.settings)?;
        let object = value.as_object_mut().expect("设置是对象");
        for (key, v) in patch {
            if !object.contains_key(key) {
                bail!(
                    "{}",
                    msg("core.agenda.error.unknown_setting", &[("key", key.clone())])
                );
            }
            object.insert(key.clone(), v.clone());
        }
        let settings: AgendaSettings = serde_json::from_value(value)?;
        if settings.day_start_hour >= settings.day_end_hour || settings.day_end_hour > 24 {
            bail!("{}", tr("core.agenda.error.invalid_timeline_range"));
        }
        self.data.settings = settings;
        Ok(())
    }
}

/// 重复安排在某天的时间段：有固定时刻用时刻，否则是全天。
pub fn occurrence_span(routine: &Routine, date: NaiveDate) -> (NaiveDateTime, NaiveDateTime, bool) {
    match routine.time.as_deref().and_then(time::parse_hm) {
        Some(t) => {
            let start = date.and_time(t);
            (
                start,
                start + chrono::Duration::minutes(routine.duration_minutes.max(5) as i64),
                false,
            )
        }
        None => (
            date.and_time(NaiveTime::MIN),
            time::add_days(date, 1).and_time(NaiveTime::MIN),
            true,
        ),
    }
}
