//! 检查器：查看、编辑、新建都在主区右侧这一栏里完成。
//!
//! 编辑是就地的：字段失焦、回车或关闭面板时只提交改过的字段；状态、优先级、
//! 上级这些选择项点一下就生效。新建时先在这里填好，再点「创建」。
//!
//! 面板只描述「改了什么」（[`Panel::changes`] / [`Panel::create_op`]），真正写盘由控制器
//! 通过同一套批量操作语言完成。

use chrono::NaiveTime;
use serde_json::{json, Map, Value};

use super::visual::{self, Colors};
use super::*;
use mochi_core::agenda::{GoalStatus, ProjectStatus, RoutineStatus, WishStatus};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    Title,
    Note,
    Due,
    TaskStart,
    Planned,
    Estimate,
    Source,
    Tags,
    Start,
    End,
    Location,
    Actual,
    TargetDate,
    ResultNote,
    Rule,
    Time,
    Duration,
    StartDate,
    Until,
    NewStep,
}

impl Field {
    pub fn multiline(self) -> bool {
        matches!(self, Field::Note | Field::ResultNote)
    }

    fn label(self) -> &'static str {
        match self {
            Field::Title => "ui.agenda.field.title",
            Field::Note => "ui.agenda.field.note",
            Field::Due => "ui.agenda.field.due",
            Field::TaskStart => "agenda_documents.logical_start",
            Field::Planned => "ui.agenda.field.planned",
            Field::Estimate => "ui.agenda.field.estimate",
            Field::Source => "ui.agenda.field.source",
            Field::Tags => "ui.agenda.field.tags",
            Field::Start => "ui.agenda.field.start",
            Field::End => "ui.agenda.field.end",
            Field::Location => "ui.agenda.field.location",
            Field::Actual => "ui.agenda.field.actual",
            Field::TargetDate => "ui.agenda.field.target_date",
            Field::ResultNote => "ui.agenda.field.result_note",
            Field::Rule => "ui.agenda.field.repeat",
            Field::Time => "ui.agenda.field.time",
            Field::Duration => "ui.agenda.field.duration",
            Field::StartDate => "ui.agenda.field.start_date",
            Field::Until => "ui.agenda.field.until",
            Field::NewStep => "",
        }
    }

    fn placeholder(self, kind: Kind) -> &'static str {
        match (self, kind) {
            (Field::Title, Kind::Wish) => "ui.agenda.placeholder.title.wish",
            (Field::Title, Kind::Goal) => "ui.agenda.placeholder.title.goal",
            (Field::Title, Kind::Task) => "ui.agenda.placeholder.title.task",
            (Field::Title, Kind::Entry) => "ui.agenda.placeholder.title.entry",
            (Field::Title, Kind::Routine) => "ui.agenda.placeholder.title.routine",
            (Field::Title, Kind::Project) => "ui.agenda.placeholder.title.project",
            (Field::Title, Kind::Countdown) => "ui.agenda.placeholder.title.countdown",
            (Field::Note, _) => "ui.agenda.placeholder.note",
            (Field::Due, _) => "ui.agenda.placeholder.due",
            (Field::TaskStart, _) => "agenda_documents.logical_start_placeholder",
            (Field::Planned, _) => "ui.agenda.placeholder.planned",
            (Field::Estimate, _) | (Field::Duration, _) | (Field::Actual, _) => "ui.common.minutes",
            (Field::Source, _) => "ui.agenda.placeholder.source",
            (Field::Tags, _) => "ui.agenda.placeholder.tags",
            (Field::Start, _) => "ui.agenda.placeholder.start",
            (Field::End, _) => "ui.agenda.placeholder.end",
            (Field::Location, _) => "ui.common.optional",
            (Field::TargetDate, _) => "ui.agenda.placeholder.target_date",
            (Field::ResultNote, _) => "ui.agenda.placeholder.result_note",
            (Field::Rule, _) => "ui.agenda.placeholder.repeat",
            (Field::Time, _) => "ui.agenda.placeholder.time",
            (Field::StartDate, Kind::Goal) => "ui.agenda.placeholder.start_date_goal",
            (Field::StartDate, _) => "ui.agenda.placeholder.start_date",
            (Field::Until, _) => "ui.common.optional",
            (Field::NewStep, Kind::Goal) => "ui.agenda.placeholder.new_criterion",
            (Field::NewStep, _) => "ui.agenda.placeholder.new_step",
        }
    }
}

fn kind_label(kind: Kind) -> &'static str {
    mochi_i18n::text(match kind {
        Kind::Wish => "ui.agenda.kind.wish",
        Kind::Goal => "ui.agenda.kind.goal",
        Kind::Task => "ui.agenda.kind.task",
        Kind::Entry => "ui.agenda.kind.entry",
        Kind::Routine => "ui.agenda.kind.routine",
        Kind::Project => "ui.agenda.kind.project",
        Kind::Countdown => "ui.agenda.kind.countdown",
    })
}

fn priority_label(priority: Priority) -> &'static str {
    mochi_i18n::text(match priority {
        Priority::Low => "ui.agenda.priority.low",
        Priority::Normal => "ui.agenda.priority.normal",
        Priority::High => "ui.agenda.priority.high",
        Priority::Urgent => "ui.agenda.priority.urgent",
    })
}

fn task_status_label(status: TaskStatus) -> &'static str {
    mochi_i18n::text(match status {
        TaskStatus::Todo => "ui.agenda.task_status.todo",
        TaskStatus::Doing => "ui.agenda.task_status.doing",
        TaskStatus::Done => "ui.agenda.task_status.done",
        TaskStatus::Failed => "ui.agenda.task_status.failed",
        TaskStatus::Cancelled => "ui.agenda.task_status.cancelled",
    })
}

fn entry_status_label(status: EntryStatus) -> &'static str {
    mochi_i18n::text(match status {
        EntryStatus::Planned => "ui.agenda.entry_status.planned",
        EntryStatus::Done => "ui.agenda.entry_status.done",
        EntryStatus::Skipped => "ui.agenda.entry_status.skipped",
        EntryStatus::Cancelled => "ui.agenda.entry_status.cancelled",
    })
}

fn goal_status_label(status: GoalStatus) -> &'static str {
    mochi_i18n::text(match status {
        GoalStatus::Active => "ui.agenda.goal_status.active",
        GoalStatus::Paused => "ui.agenda.goal_status.paused",
        GoalStatus::Achieved => "ui.agenda.goal_status.achieved",
        GoalStatus::Abandoned => "ui.agenda.goal_status.abandoned",
    })
}

fn wish_status_label(status: WishStatus) -> &'static str {
    mochi_i18n::text(match status {
        WishStatus::Open => "ui.agenda.wish_status.open",
        WishStatus::Realized => "ui.agenda.wish_status.realized",
        WishStatus::Dropped => "ui.agenda.wish_status.dropped",
    })
}

fn routine_status_label(status: RoutineStatus) -> &'static str {
    mochi_i18n::text(match status {
        RoutineStatus::Active => "ui.agenda.routine_status.active",
        RoutineStatus::Paused => "ui.agenda.routine_status.paused",
    })
}

fn project_status_label(status: ProjectStatus) -> &'static str {
    mochi_i18n::text(match status {
        ProjectStatus::Active => "ui.agenda.project_status.active",
        ProjectStatus::Done => "ui.agenda.project_status.done",
    })
}

fn invalid_input(key: &str, value: &str) -> String {
    mochi_i18n::message(key, &[("value", value.to_owned())])
}

fn recurrence_preset_label(rule: &str) -> &'static str {
    mochi_i18n::text(match core::recur::normalize(rule).as_deref() {
        Some("FREQ=DAILY") => "ui.agenda.recurrence.daily",
        Some("FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR") => "ui.agenda.recurrence.weekdays",
        Some("FREQ=WEEKLY;BYDAY=SA,SU") => "ui.agenda.recurrence.weekends",
        Some("FREQ=WEEKLY") => "ui.agenda.recurrence.weekly",
        Some("FREQ=WEEKLY;INTERVAL=2") => "ui.agenda.recurrence.biweekly",
        Some("FREQ=MONTHLY") => "ui.agenda.recurrence.monthly",
        Some("FREQ=YEARLY") => "ui.agenda.recurrence.yearly",
        _ => "ui.agenda.recurrence.custom",
    })
}

fn recurrence_description(rule: &str) -> String {
    let Some(parsed) = core::recur::parse(rule) else {
        return mochi_i18n::text("ui.agenda.recurrence.none").to_owned();
    };
    if let Some(label) = core::recur::PRESETS
        .iter()
        .find(|(value, _)| core::recur::parse(value).as_ref() == Some(&parsed))
        .map(|(value, _)| recurrence_preset_label(value))
    {
        return label.to_owned();
    }

    let mut description = match parsed.freq {
        core::recur::Freq::Daily => {
            if parsed.interval == 1 {
                mochi_i18n::text("ui.agenda.recurrence.daily").to_owned()
            } else {
                mochi_i18n::message(
                    "ui.agenda.recurrence.every_n_days",
                    &[("count", parsed.interval.to_string())],
                )
            }
        }
        core::recur::Freq::Weekly if parsed.by_day.is_empty() => {
            if parsed.interval == 1 {
                mochi_i18n::text("ui.agenda.recurrence.weekly").to_owned()
            } else {
                mochi_i18n::message(
                    "ui.agenda.recurrence.every_n_weeks",
                    &[("count", parsed.interval.to_string())],
                )
            }
        }
        core::recur::Freq::Weekly => {
            let days = parsed
                .by_day
                .iter()
                .map(|day| {
                    mochi_i18n::text(match day {
                        0 => "ui.date.weekday.short.sunday",
                        1 => "ui.date.weekday.short.monday",
                        2 => "ui.date.weekday.short.tuesday",
                        3 => "ui.date.weekday.short.wednesday",
                        4 => "ui.date.weekday.short.thursday",
                        5 => "ui.date.weekday.short.friday",
                        _ => "ui.date.weekday.short.saturday",
                    })
                })
                .collect::<Vec<_>>()
                .join(mochi_i18n::text("ui.common.list_separator"));
            mochi_i18n::message(
                if parsed.interval == 1 {
                    "ui.agenda.recurrence.weekly_on_days"
                } else {
                    "ui.agenda.recurrence.every_n_weeks_on_days"
                },
                &[("count", parsed.interval.to_string()), ("days", days)],
            )
        }
        core::recur::Freq::Monthly => match parsed.by_month_day {
            Some(day) => mochi_i18n::message(
                if parsed.interval == 1 {
                    "ui.agenda.recurrence.monthly_on_day"
                } else {
                    "ui.agenda.recurrence.every_n_months_on_day"
                },
                &[
                    ("count", parsed.interval.to_string()),
                    ("day", day.to_string()),
                ],
            ),
            None if parsed.interval == 1 => {
                mochi_i18n::text("ui.agenda.recurrence.monthly").to_owned()
            }
            None => mochi_i18n::message(
                "ui.agenda.recurrence.every_n_months",
                &[("count", parsed.interval.to_string())],
            ),
        },
        core::recur::Freq::Yearly => match (parsed.by_month, parsed.by_month_day) {
            (Some(month), Some(day)) => mochi_i18n::message(
                if parsed.interval == 1 {
                    "ui.agenda.recurrence.yearly_on_month_day"
                } else {
                    "ui.agenda.recurrence.every_n_years_on_month_day"
                },
                &[
                    ("count", parsed.interval.to_string()),
                    ("month", month.to_string()),
                    ("day", day.to_string()),
                ],
            ),
            _ if parsed.interval == 1 => mochi_i18n::text("ui.agenda.recurrence.yearly").to_owned(),
            _ => mochi_i18n::message(
                "ui.agenda.recurrence.every_n_years",
                &[("count", parsed.interval.to_string())],
            ),
        },
    };
    if let Some(until) = parsed.until {
        description = mochi_i18n::message(
            "ui.agenda.recurrence.until",
            &[("rule", description), ("date", at::date_key(until))],
        );
    }
    description
}

/// 面板正在展示什么。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// 已有记录（或重复安排的虚拟发生 `rtn-…@日期`）。
    Record(String),
    New(Kind),
}

/// 菜单选择器改的是哪一项。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickSlot {
    Parent,
    Project,
}

/// 新建时还没落盘的选择项。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Picks {
    /// 任务 / 重复安排 → 目标；目标 → 愿景；日程 → 任务。
    pub parent: Option<String>,
    pub project: Option<String>,
    pub priority: Priority,
    pub all_day: bool,
    pub color: Option<String>,
    pub repeat: core::CountdownRepeat,
    pub pinned: bool,
}

/// 需要用户明确选择的后续问题。默认选项永远是「什么都不改」。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FuturePrompt {
    pub task_id: String,
    pub entry_ids: Vec<String>,
    pub reason: String,
}

pub struct Panel {
    pub target: Target,
    pub fields: Vec<(Field, TextField)>,
    /// 字段载入时的文本；提交时只写与它不同的字段。
    pub loaded: Vec<(Field, String)>,
    pub focus: Option<Field>,
    pub scroll: f32,
    pub error: String,
    pub picks: Picks,
    pub prompt: Option<FuturePrompt>,
    pub documents: Vec<super::document_chips::Chip>,
    /// Entry / Routine 的记录类型。日常作息占用时间，但不记录执行状态。
    pub schedule_type: core::ScheduleType,
    loaded_schedule_type: core::ScheduleType,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Hit {
    Close,
    ToggleDocked,
    Create,
    Field(Field),
    Open(String),
    AttachDocuments,
    Document(super::document_chips::Hit),
    NewKind(Kind),
    TaskStatus(TaskStatus),
    GoalStatus(GoalStatus),
    WishStatus(WishStatus),
    EntryStatus(EntryStatus),
    ProjectStatus(ProjectStatus),
    RoutineActive(bool),
    CountdownRepeat(core::CountdownRepeat),
    CountdownPinned(bool),
    ScheduleType(core::ScheduleType),
    DailyLifePreset {
        title: String,
        duration_minutes: u32,
    },
    Priority(Priority),
    AllDay(bool),
    ColorMenu(Option<String>),
    Color(Option<String>),
    Pick(PickSlot),
    Unlink(PickSlot),
    Step(String),
    StepRemove(String),
    /// 给任务再安排一个时间块（每次都是新增）。
    ScheduleTask,
    /// 时间块：已执行并完成任务（显式组合操作）。
    CompleteBlockAndTask,
    /// 以当前记录为上级新建子项。
    NewChild(Kind),
    RulePreset(&'static str),
    Archive(bool),
    Delete,
    Restore,
    KeepFuture,
    CancelFuture,
}

// ---------- 字段文本的读写 ----------

fn show_stamp(value: &str) -> String {
    value.replace('T', " ")
}

fn show_minutes(value: Option<u32>) -> String {
    value.map(|m| m.to_string()).unwrap_or_default()
}

/// 全天日程的结束在数据里是次日零点，展示成包含式的最后一天。
fn show_end(entry: &core::Entry) -> String {
    if entry.all_day {
        at::parse_stamp(&entry.end)
            .map(|e| at::date_key(at::add_days(e.date(), -1)))
            .unwrap_or_default()
    } else {
        show_stamp(&entry.end)
    }
}

/// 宽松的时间输入：`2026-09-28 14:00`、`9/28`、`明天 下午3点`、`14:30`（沿用 `base` 的日期）。
pub fn parse_when(
    text: &str,
    base: NaiveDate,
    today: NaiveDate,
) -> Option<(NaiveDate, Option<NaiveTime>)> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if let Some(stamp) = at::parse_stamp(text) {
        return Some((stamp.date(), Some(stamp.time())));
    }
    if text.len() <= 10 {
        if let Some(date) = at::parse_date(text) {
            return Some((date, None));
        }
    }
    if let Some(t) = at::parse_hm(text) {
        return Some((base, Some(t)));
    }
    let parse = core::parse::parse_quick_add(text, today);
    let time = parse
        .time
        .and_then(|(h, m)| NaiveTime::from_hms_opt(h, m, 0));
    match (parse.date, time) {
        (None, None) => None,
        (date, time) => Some((date.unwrap_or(base), time)),
    }
}

fn when_stamp(
    text: &str,
    base: NaiveDate,
    today: NaiveDate,
    default_time: NaiveTime,
) -> Option<String> {
    parse_when(text, base, today).map(|(d, t)| at::stamp(d.and_time(t.unwrap_or(default_time))))
}

fn when_due(text: &str, today: NaiveDate) -> Option<String> {
    parse_when(text, today, today).map(|(d, t)| match t {
        Some(t) => at::stamp(d.and_time(t)),
        None => at::date_key(d),
    })
}

fn when_date(text: &str, today: NaiveDate) -> Option<String> {
    parse_when(text, today, today).map(|(d, _)| at::date_key(d))
}

fn parse_rule(text: &str) -> Option<String> {
    let text = text.trim();
    core::recur::normalize(text).or_else(|| {
        core::parse::parse_quick_add(text, at::today())
            .recurrence_rule
            .and_then(|r| core::recur::normalize(&r))
    })
}

fn tags_of(text: &str) -> Vec<String> {
    text.split(|c: char| c.is_whitespace() || c == ',' || c == '，')
        .map(|t| t.trim().trim_start_matches('#').to_owned())
        .filter(|t| !t.is_empty())
        .collect()
}

fn minutes_of(text: &str) -> Result<Option<u32>, String> {
    let text = text
        .trim()
        .trim_end_matches("分钟")
        .trim_end_matches('m')
        .trim();
    if text.is_empty() {
        return Ok(None);
    }
    if let Some(hours) = text.strip_suffix('h').or_else(|| text.strip_suffix("小时")) {
        return hours
            .trim()
            .parse::<f32>()
            .map(|h| Some((h * 60.0).round() as u32))
            .map_err(|_| {
                mochi_i18n::message(
                    "ui.agenda.error.invalid_duration",
                    &[("value", text.to_owned())],
                )
            });
    }
    text.parse::<u32>().map(Some).map_err(|_| {
        mochi_i18n::message(
            "ui.agenda.error.invalid_minutes",
            &[("value", text.to_owned())],
        )
    })
}

fn schedule_type_wire(schedule_type: core::ScheduleType) -> &'static str {
    match schedule_type {
        core::ScheduleType::Standard => "standard",
        core::ScheduleType::DailyLife => "daily_life",
    }
}

impl Panel {
    fn with(target: Target, fields: Vec<(Field, String)>, picks: Picks) -> Self {
        let kind = match &target {
            Target::New(k) => *k,
            Target::Record(id) => {
                Kind::of_id(id.split('@').next().unwrap_or(id)).unwrap_or(Kind::Entry)
            }
        };
        Self {
            target,
            loaded: fields.clone(),
            fields: fields
                .into_iter()
                .map(|(f, text)| {
                    let mut field = TextField::localized(f.placeholder(kind)).with_text(&text);
                    field.style = if f == Field::Title {
                        TextStyle::Label
                    } else {
                        TextStyle::Small
                    };
                    (f, field)
                })
                .collect(),
            focus: None,
            scroll: 0.0,
            error: String::new(),
            picks,
            prompt: None,
            documents: Vec::new(),
            schedule_type: core::ScheduleType::Standard,
            loaded_schedule_type: core::ScheduleType::Standard,
        }
    }

    /// 新建面板。`date` / `span` 用来预填时间，`parent` 预填上级。
    pub fn new_record(
        kind: Kind,
        date: NaiveDate,
        span: Option<(NaiveDateTime, NaiveDateTime)>,
        parent: Option<String>,
    ) -> Self {
        let mut fields = vec![(Field::Title, String::new())];
        match kind {
            Kind::Task => fields.extend([
                (Field::TaskStart, String::new()),
                (Field::Due, String::new()),
                (Field::Planned, String::new()),
                (Field::Estimate, String::new()),
                (Field::Source, String::new()),
                (Field::Tags, String::new()),
                (Field::Note, String::new()),
            ]),
            Kind::Entry => {
                let (start, end) = span.unwrap_or_else(|| {
                    let start = date.and_time(NaiveTime::from_hms_opt(9, 0, 0).unwrap());
                    (start, start + chrono::Duration::minutes(60))
                });
                fields.extend([
                    (Field::Start, show_stamp(&at::stamp(start))),
                    (Field::End, show_stamp(&at::stamp(end))),
                    (Field::Location, String::new()),
                    (Field::Note, String::new()),
                ]);
            }
            Kind::Goal => fields.extend([
                (Field::StartDate, at::date_key(date)),
                (Field::TargetDate, String::new()),
                (Field::Note, String::new()),
            ]),
            Kind::Wish => fields.push((Field::Note, String::new())),
            Kind::Routine => fields.extend([
                (
                    Field::Rule,
                    mochi_i18n::text("ui.agenda.recurrence.daily").to_owned(),
                ),
                (Field::Time, String::new()),
                (Field::Duration, "30".into()),
                (Field::StartDate, at::date_key(date)),
                (Field::Until, String::new()),
                (Field::Note, String::new()),
            ]),
            Kind::Project => fields.push((Field::Note, String::new())),
            Kind::Countdown => fields.extend([
                (Field::TargetDate, at::date_key(date)),
                (Field::Tags, String::new()),
                (Field::Note, String::new()),
            ]),
        }
        let mut panel = Self::with(
            Target::New(kind),
            fields,
            Picks {
                parent,
                ..Default::default()
            },
        );
        panel.focus = Some(Field::Title);
        panel
    }

    /// 打开一条已有记录。虚拟发生没有可编辑字段。
    pub fn open(data: &AgendaData, key: &str) -> Option<Self> {
        let target = Target::Record(key.to_owned());
        if key.contains('@') {
            return Some(Self::with(target, Vec::new(), Picks::default()));
        }
        let fields = match Kind::of_id(key)? {
            Kind::Task => {
                let t = data.task(key)?;
                vec![
                    (Field::Title, t.title.clone()),
                    (
                        Field::TaskStart,
                        t.start.as_deref().map(show_stamp).unwrap_or_default(),
                    ),
                    (
                        Field::Due,
                        t.due.as_deref().map(show_stamp).unwrap_or_default(),
                    ),
                    (Field::Planned, t.planned_for.clone().unwrap_or_default()),
                    (Field::Estimate, show_minutes(t.estimate_minutes)),
                    (Field::Source, t.source.clone()),
                    (Field::Tags, t.tags.join(" ")),
                    (Field::NewStep, String::new()),
                    (Field::Note, t.note.clone()),
                ]
            }
            Kind::Entry => {
                let e = data.entry(key)?;
                let mut fields = Vec::new();
                if e.task_id.is_none() {
                    fields.push((Field::Title, e.title.clone()));
                }
                let start = if e.all_day {
                    e.start.get(..10).unwrap_or(&e.start).to_owned()
                } else {
                    show_stamp(&e.start)
                };
                fields.extend([
                    (Field::Start, start),
                    (Field::End, show_end(e)),
                    (Field::Location, e.location.clone()),
                ]);
                if e.schedule_type.tracks_completion() && e.status == EntryStatus::Done {
                    fields.push((Field::Actual, show_minutes(e.actual_minutes)));
                }
                fields.push((Field::Note, e.note.clone()));
                fields
            }
            Kind::Goal => {
                let g = data.goal(key)?;
                vec![
                    (Field::Title, g.title.clone()),
                    (Field::StartDate, g.start_date.clone().unwrap_or_default()),
                    (Field::TargetDate, g.target_date.clone().unwrap_or_default()),
                    (Field::Tags, g.tags.join(" ")),
                    (Field::NewStep, String::new()),
                    (Field::Note, g.note.clone()),
                    (Field::ResultNote, g.result_note.clone()),
                ]
            }
            Kind::Wish => {
                let w = data.wish(key)?;
                vec![
                    (Field::Title, w.title.clone()),
                    (Field::Tags, w.tags.join(" ")),
                    (Field::Note, w.note.clone()),
                ]
            }
            Kind::Routine => {
                let r = data.routine(key)?;
                vec![
                    (Field::Title, r.title.clone()),
                    (Field::Rule, recurrence_description(&r.rule)),
                    (Field::Time, r.time.clone().unwrap_or_default()),
                    (Field::Duration, r.duration_minutes.to_string()),
                    (Field::StartDate, r.start_date.clone()),
                    (Field::Until, r.until.clone().unwrap_or_default()),
                    (Field::Note, r.note.clone()),
                ]
            }
            Kind::Project => {
                let p = data.project(key)?;
                vec![
                    (Field::Title, p.name.clone()),
                    (Field::Note, p.note.clone()),
                ]
            }
            Kind::Countdown => {
                let c = data.countdown(key)?;
                vec![
                    (Field::Title, c.title.clone()),
                    (Field::TargetDate, c.target_date.clone()),
                    (Field::Tags, c.tags.join(" ")),
                    (Field::Note, c.note.clone()),
                ]
            }
        };
        let mut panel = Self::with(target, fields, Picks::default());
        panel.schedule_type = match Kind::of_id(key)? {
            Kind::Entry => data.entry(key)?.schedule_type,
            Kind::Routine => data.routine(key)?.schedule_type,
            _ => core::ScheduleType::Standard,
        };
        panel.loaded_schedule_type = panel.schedule_type;
        Some(panel)
    }

    pub fn kind(&self) -> Kind {
        match &self.target {
            Target::New(kind) => *kind,
            Target::Record(id) => {
                Kind::of_id(id.split('@').next().unwrap_or(id)).unwrap_or(Kind::Entry)
            }
        }
    }

    pub fn record_id(&self) -> Option<&str> {
        match &self.target {
            Target::Record(id) => Some(id),
            Target::New(_) => None,
        }
    }

    pub fn is_new(&self) -> bool {
        matches!(self.target, Target::New(_))
    }

    pub fn field(&self, field: Field) -> Option<&TextField> {
        self.fields
            .iter()
            .find(|(f, _)| *f == field)
            .map(|(_, t)| t)
    }

    pub fn field_mut(&mut self, field: Field) -> Option<&mut TextField> {
        self.fields
            .iter_mut()
            .find(|(f, _)| *f == field)
            .map(|(_, t)| t)
    }

    pub fn has(&self, field: Field) -> bool {
        self.field(field).is_some()
    }

    fn text(&self, field: Field) -> &str {
        self.field(field).map(TextField::text).unwrap_or("")
    }

    fn changed(&self, field: Field) -> bool {
        let loaded = self
            .loaded
            .iter()
            .find(|(f, _)| *f == field)
            .map(|(_, t)| t.as_str());
        self.field(field).is_some_and(|t| Some(t.text()) != loaded)
    }

    pub fn dirty(&self) -> bool {
        !self.is_new()
            && ((matches!(self.kind(), Kind::Entry | Kind::Routine)
                && self.schedule_type != self.loaded_schedule_type)
                || self
                    .fields
                    .iter()
                    .any(|(f, _)| *f != Field::NewStep && self.changed(*f)))
    }

    /// 新建草稿里是否已经输入了内容（与载入时的预填不同）。
    pub fn has_draft_input(&self) -> bool {
        self.is_new() && self.fields.iter().any(|(f, _)| self.changed(*f))
    }

    /// 提交后以当前文本为新的基准。
    pub fn mark_saved(&mut self) {
        self.loaded = self
            .fields
            .iter()
            .filter(|(f, _)| *f != Field::NewStep)
            .map(|(f, t)| (*f, t.text().to_owned()))
            .collect();
        self.loaded_schedule_type = self.schedule_type;
    }

    pub fn set_schedule_type(&mut self, schedule_type: core::ScheduleType) {
        self.schedule_type = schedule_type;
        if schedule_type == core::ScheduleType::DailyLife {
            self.fields.retain(|(field, _)| *field != Field::Actual);
            self.loaded.retain(|(field, _)| *field != Field::Actual);
            if self.focus == Some(Field::Actual) {
                self.focus = None;
            }
        }
        self.error.clear();
    }

    /// 选择一项常用日常作息。Entry 的时长由结束时刻表示，Routine 则使用时长字段。
    pub fn apply_daily_life_preset(
        &mut self,
        title: &str,
        duration_minutes: u32,
        today: NaiveDate,
    ) {
        self.set_schedule_type(core::ScheduleType::DailyLife);
        self.picks.all_day = false;
        if let Some(field) = self.field_mut(Field::Title) {
            field.set_text(title);
        }
        match self.kind() {
            Kind::Entry => {
                let start_text = self.text(Field::Start).to_owned();
                let (date, time) = parse_when(&start_text, today, today)
                    .unwrap_or((today, Some(NaiveTime::from_hms_opt(9, 0, 0).unwrap())));
                let start =
                    date.and_time(time.unwrap_or(NaiveTime::from_hms_opt(9, 0, 0).unwrap()));
                let end = start + chrono::Duration::minutes(duration_minutes.max(1) as i64);
                if let Some(field) = self.field_mut(Field::Start) {
                    field.set_text(&show_stamp(&at::stamp(start)));
                }
                if let Some(field) = self.field_mut(Field::End) {
                    field.set_text(&show_stamp(&at::stamp(end)));
                }
            }
            Kind::Routine => {
                if self.text(Field::Time).trim().is_empty() {
                    if let Some(field) = self.field_mut(Field::Time) {
                        field.set_text("09:00");
                    }
                }
                if let Some(field) = self.field_mut(Field::Duration) {
                    field.set_text(&duration_minutes.max(1).to_string());
                }
            }
            _ => {}
        }
        self.error.clear();
    }

    /// 已有记录改过的字段 → `update` 的 patch。
    pub fn changes(
        &self,
        data: &AgendaData,
        today: NaiveDate,
    ) -> Result<Map<String, Value>, String> {
        let mut patch = Map::new();
        let Some(id) = self.record_id() else {
            return Ok(patch);
        };
        let kind = self.kind();
        let base = data
            .entry(id)
            .and_then(|e| at::parse_stamp(&e.start))
            .map(|s| s.date())
            .unwrap_or(today);
        for (field, _) in &self.fields {
            if *field == Field::NewStep || !self.changed(*field) {
                continue;
            }
            let text = self.text(*field).trim();
            let key = match (*field, kind) {
                (Field::Title, Kind::Project) => "name",
                (Field::Title, _) => "title",
                (Field::Note, _) => "note",
                (Field::Due, _) => "due",
                (Field::TaskStart, _) => "start",
                (Field::Planned, _) => "planned_for",
                (Field::Estimate, _) => "estimate_minutes",
                (Field::Source, _) => "source",
                (Field::Tags, _) => "tags",
                (Field::Start, _) => "start",
                (Field::End, _) => "end",
                (Field::Location, _) => "location",
                (Field::Actual, _) => "actual_minutes",
                (Field::TargetDate, _) => "target_date",
                (Field::ResultNote, _) => "result_note",
                (Field::Rule, _) => "rule",
                (Field::Time, _) => "time",
                (Field::Duration, _) => "duration_minutes",
                (Field::StartDate, _) => "start_date",
                (Field::Until, _) => "until",
                (Field::NewStep, _) => continue,
            };
            let value = match *field {
                Field::Title => {
                    if text.is_empty() {
                        return Err(mochi_i18n::text("ui.agenda.error.title_required").into());
                    }
                    json!(text)
                }
                Field::Note | Field::Source | Field::Location | Field::ResultNote => json!(text),
                Field::Tags => json!(tags_of(text)),
                Field::Estimate | Field::Duration | Field::Actual => match minutes_of(text)? {
                    Some(m) => json!(m),
                    None if *field == Field::Duration => {
                        return Err(mochi_i18n::text("ui.agenda.error.duration_required").into())
                    }
                    None => json!(0),
                },
                Field::Due | Field::TaskStart => match text {
                    "" => Value::Null,
                    t => json!(when_due(t, today)
                        .ok_or_else(|| invalid_input("ui.agenda.error.invalid_due", t))?),
                },
                Field::TargetDate if kind == Kind::Countdown => {
                    if text.is_empty() {
                        return Err(mochi_i18n::text(
                            "ui.agenda.countdown.error.target_date_required",
                        )
                        .into());
                    }
                    json!(when_date(text, today)
                        .ok_or_else(|| invalid_input("ui.agenda.error.invalid_date", text))?)
                }
                Field::Planned | Field::TargetDate | Field::Until => match text {
                    "" => Value::Null,
                    t => json!(when_date(t, today)
                        .ok_or_else(|| invalid_input("ui.agenda.error.invalid_date", t))?),
                },
                Field::StartDate if kind == Kind::Goal && text.is_empty() => Value::Null,
                Field::StartDate => {
                    json!(when_date(text, today)
                        .ok_or_else(|| invalid_input("ui.agenda.error.invalid_date", text))?)
                }
                Field::Start | Field::End => {
                    let entry = data
                        .entry(id)
                        .ok_or_else(|| mochi_i18n::text("ui.agenda.error.entry_deleted"))?;
                    if entry.all_day && self.schedule_type == core::ScheduleType::Standard {
                        let date = when_date(text, today)
                            .ok_or_else(|| invalid_input("ui.agenda.error.invalid_date", text))?;
                        if *field == Field::End {
                            let d = at::parse_date(&date)
                                .map(|d| at::add_days(d, 1))
                                .ok_or_else(|| {
                                    mochi_i18n::text("ui.agenda.error.invalid_date_value")
                                })?;
                            json!(format!("{}T00:00", at::date_key(d)))
                        } else {
                            json!(format!("{date}T00:00"))
                        }
                    } else {
                        let fallback = at::parse_stamp(if *field == Field::Start {
                            &entry.start
                        } else {
                            &entry.end
                        })
                        .map(|s| s.time())
                        .unwrap_or(NaiveTime::MIN);
                        json!(when_stamp(text, base, today, fallback)
                            .ok_or_else(|| invalid_input("ui.agenda.error.invalid_time", text))?)
                    }
                }
                Field::Time => match text {
                    "" => Value::Null,
                    t => json!(at::parse_hm(t)
                        .map(at::hm)
                        .or_else(|| parse_when(t, today, today).and_then(|(_, t)| t).map(at::hm))
                        .ok_or_else(|| invalid_input("ui.agenda.error.invalid_clock", t))?),
                },
                Field::Rule => {
                    json!(parse_rule(text)
                        .ok_or_else(|| invalid_input("ui.agenda.error.invalid_repeat", text))?)
                }
                Field::NewStep => continue,
            };
            patch.insert(key.into(), value);
        }
        // 移动开始时保持时长：只改开始没改结束时，结束跟着平移。
        if kind == Kind::Entry && patch.contains_key("start") && !patch.contains_key("end") {
            if let (Some(entry), Some(new_start)) = (
                data.entry(id),
                patch
                    .get("start")
                    .and_then(Value::as_str)
                    .and_then(at::parse_stamp),
            ) {
                if let (Some(s), Some(e)) =
                    (at::parse_stamp(&entry.start), at::parse_stamp(&entry.end))
                {
                    patch.insert("end".into(), json!(at::stamp(new_start + (e - s))));
                }
            }
        }
        if matches!(kind, Kind::Entry | Kind::Routine)
            && self.schedule_type != self.loaded_schedule_type
        {
            patch.insert(
                "schedule_type".into(),
                json!(schedule_type_wire(self.schedule_type)),
            );
            if kind == Kind::Entry
                && self.schedule_type == core::ScheduleType::DailyLife
                && data.entry(id).is_some_and(|entry| entry.all_day)
            {
                patch.insert("all_day".into(), json!(false));
            }
        }
        Ok(patch)
    }

    /// 新建面板 → 一条 `create` 操作。
    pub fn create_op(&self, today: NaiveDate) -> Result<Value, String> {
        let kind = self.kind();
        let title = self.text(Field::Title).trim().to_owned();
        if title.is_empty() {
            return Err(mochi_i18n::message(
                "ui.agenda.error.title_required_for_kind",
                &[("kind", kind_label(kind).to_owned())],
            ));
        }
        let mut op = json!({"op": "create", "kind": kind.wire()});
        let o = op.as_object_mut().expect("对象");
        o.insert(
            if kind == Kind::Project {
                "name"
            } else {
                "title"
            }
            .into(),
            json!(title),
        );
        let note = self.text(Field::Note).trim();
        if !note.is_empty() {
            o.insert("note".into(), json!(note));
        }
        if let Some(project) = &self.picks.project {
            o.insert("project_id".into(), json!(project));
        }
        if let Some(color) = &self.picks.color {
            o.insert("color".into(), json!(color));
        }
        let tags = tags_of(self.text(Field::Tags));
        if !tags.is_empty() {
            o.insert("tags".into(), json!(tags));
        }
        match kind {
            Kind::Task => {
                if let Some(goal) = &self.picks.parent {
                    o.insert("goal_id".into(), json!(goal));
                }
                o.insert("priority".into(), json!(self.picks.priority.wire()));
                let start = self.text(Field::TaskStart).trim();
                if !start.is_empty() {
                    o.insert(
                        "start".into(),
                        json!(when_due(start, today).ok_or_else(|| invalid_input(
                            "ui.agenda.error.invalid_start_time",
                            start
                        ))?),
                    );
                }
                let due = self.text(Field::Due).trim();
                if !due.is_empty() {
                    o.insert(
                        "due".into(),
                        json!(when_due(due, today)
                            .ok_or_else(|| invalid_input("ui.agenda.error.invalid_due", due))?),
                    );
                }
                let planned = self.text(Field::Planned).trim();
                if !planned.is_empty() {
                    o.insert(
                        "planned_for".into(),
                        json!(when_date(planned, today).ok_or_else(|| invalid_input(
                            "ui.agenda.error.invalid_date",
                            planned
                        ))?),
                    );
                }
                if let Some(m) = minutes_of(self.text(Field::Estimate))? {
                    o.insert("estimate_minutes".into(), json!(m));
                }
                let source = self.text(Field::Source).trim();
                if !source.is_empty() {
                    o.insert("source".into(), json!(source));
                }
            }
            Kind::Entry => {
                o.insert(
                    "schedule_type".into(),
                    json!(schedule_type_wire(self.schedule_type)),
                );
                if self.schedule_type == core::ScheduleType::DailyLife
                    && self.picks.parent.is_some()
                {
                    return Err(mochi_i18n::text("ui.agenda.error.daily_life_task_link").into());
                }
                let all_day = self.picks.all_day;
                let start_text = self.text(Field::Start);
                let (start_date, start_time) =
                    parse_when(start_text, today, today).ok_or_else(|| {
                        invalid_input("ui.agenda.error.invalid_start_time", start_text)
                    })?;
                let start = start_date
                    .and_time(start_time.unwrap_or(NaiveTime::from_hms_opt(9, 0, 0).unwrap()));
                let end_text = self.text(Field::End);
                let end = match parse_when(end_text, start_date, today) {
                    Some((d, Some(t))) => d.and_time(t),
                    Some((d, None)) if all_day => at::add_days(d, 1).and_time(NaiveTime::MIN),
                    Some((d, None)) => d.and_time(start.time()) + chrono::Duration::minutes(60),
                    None => start + chrono::Duration::minutes(60),
                };
                if all_day && self.schedule_type == core::ScheduleType::Standard {
                    o.insert("start".into(), json!(at::date_key(start_date)));
                    o.insert(
                        "end".into(),
                        json!(at::date_key(at::add_days(end.date(), -1).max(start_date))),
                    );
                } else {
                    o.insert("start".into(), json!(at::stamp(start)));
                    o.insert("end".into(), json!(at::stamp(end)));
                }
                o.insert(
                    "all_day".into(),
                    json!(all_day && self.schedule_type == core::ScheduleType::Standard),
                );
                if let Some(task) = &self.picks.parent {
                    o.insert("task_id".into(), json!(task));
                }
                let location = self.text(Field::Location).trim();
                if !location.is_empty() {
                    o.insert("location".into(), json!(location));
                }
            }
            Kind::Goal => {
                if let Some(wish) = &self.picks.parent {
                    o.insert("wish_id".into(), json!(wish));
                }
                let start = self.text(Field::StartDate).trim();
                if !start.is_empty() {
                    o.insert(
                        "start_date".into(),
                        json!(when_date(start, today)
                            .ok_or_else(|| invalid_input("ui.agenda.error.invalid_date", start))?),
                    );
                }
                let target = self.text(Field::TargetDate).trim();
                if !target.is_empty() {
                    o.insert(
                        "target_date".into(),
                        json!(when_date(target, today).ok_or_else(|| invalid_input(
                            "ui.agenda.error.invalid_date",
                            target
                        ))?),
                    );
                }
            }
            Kind::Routine => {
                o.insert(
                    "schedule_type".into(),
                    json!(schedule_type_wire(self.schedule_type)),
                );
                if let Some(goal) = &self.picks.parent {
                    o.insert("goal_id".into(), json!(goal));
                }
                let rule = self.text(Field::Rule);
                o.insert(
                    "rule".into(),
                    json!(parse_rule(rule)
                        .ok_or_else(|| invalid_input("ui.agenda.error.invalid_repeat", rule))?),
                );
                let time = self.text(Field::Time).trim();
                if self.schedule_type == core::ScheduleType::DailyLife && time.is_empty() {
                    return Err(mochi_i18n::text("ui.agenda.error.daily_life_time_required").into());
                }
                if !time.is_empty() {
                    let t = at::parse_hm(time)
                        .or_else(|| parse_when(time, today, today).and_then(|(_, t)| t))
                        .ok_or_else(|| invalid_input("ui.agenda.error.invalid_clock", time))?;
                    o.insert("time".into(), json!(at::hm(t)));
                }
                if let Some(m) = minutes_of(self.text(Field::Duration))? {
                    o.insert("duration_minutes".into(), json!(m));
                }
                let start = self.text(Field::StartDate).trim();
                if !start.is_empty() {
                    o.insert(
                        "start_date".into(),
                        json!(when_date(start, today).ok_or_else(|| {
                            mochi_i18n::text("ui.agenda.error.invalid_start_date")
                        })?),
                    );
                }
                let until = self.text(Field::Until).trim();
                if !until.is_empty() {
                    o.insert(
                        "until".into(),
                        json!(when_date(until, today).ok_or_else(|| {
                            mochi_i18n::text("ui.agenda.error.invalid_until_date")
                        })?),
                    );
                }
            }
            Kind::Countdown => {
                let target = self.text(Field::TargetDate).trim();
                if target.is_empty() {
                    return Err(
                        mochi_i18n::text("ui.agenda.countdown.error.target_date_required").into(),
                    );
                }
                o.insert(
                    "target_date".into(),
                    json!(when_date(target, today)
                        .ok_or_else(|| invalid_input("ui.agenda.error.invalid_date", target))?),
                );
                o.insert("repeat".into(), json!(self.picks.repeat.wire()));
                if self.picks.pinned {
                    o.insert("pinned".into(), json!(true));
                }
            }
            Kind::Wish | Kind::Project => {}
        }
        Ok(op)
    }

    /// 可以用 Tab 切换的字段顺序。
    pub fn tab_order(&self) -> Vec<Field> {
        self.fields.iter().map(|(f, _)| *f).collect()
    }
}

// ---------- 绘制 ----------

mod painting;
pub use painting::{field_padding, paint};

#[cfg(test)]
#[path = "panel_tests.rs"]
mod tests;
