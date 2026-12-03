//! 日程待办主视图。
//!
//! 两个并列模块共用一个页面：左侧导航选视图，主区是时间轴 / 月历 / 各种清单，
//! 右侧是检查器（查看、编辑、新建都在这里）。绘制是单趟的：一边画一边记录命中区，
//! 控制器（`app/agenda_page.rs`）只和 [`Hit`] 打交道。

use crate::ui::interaction::{HitList, ScrollState};
use chrono::{Datelike, NaiveDate, NaiveDateTime};
use mochi_core::agenda::planner::{self, Placement};
use mochi_core::agenda::time as at;
use mochi_core::agenda::{
    self as core, query, AgendaData, EntryStatus, Kind, LogEntry, Priority, TaskStatus,
};

use super::draw::{Align, DrawList, TextStyle};
use super::icons::Icon;
use super::layout::Rect;
use super::text;
use super::theme::{self, Palette};
use super::widgets::{FieldLook, TextField};

use mochi_i18n::{message as msg, text as tr};

mod compatibility;
pub mod countdown;
pub mod day;
pub mod document_chips;
mod header;
mod metadata;
use header::paint_header;
pub use metadata::{next_free, task_meta, work_minutes};
pub mod goals;
pub mod lists;
pub mod month;
pub mod panel;
#[cfg(debug_assertions)]
pub mod preview;
pub mod side;
pub mod timeline_preview;
pub use timeline_preview::AiReviewState;
pub mod visual;
pub mod week_plan;

#[cfg(test)]
mod compatibility_tests;
#[cfg(test)]
mod daily_life_tests;

/// 主区视图。前三个为主视图，其余为事项与日程的辅助视图。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Day,
    Month,
    Todos,
    Confirm,
    Countdowns,
    Goals,
    Wishes,
    Routines,
    Projects,
    Trash,
    History,
    WeekPlan,
}

impl View {
    pub const ALL: [View; 12] = [
        View::Day,
        View::WeekPlan,
        View::Month,
        View::Confirm,
        View::Countdowns,
        View::Todos,
        View::Goals,
        View::Wishes,
        View::Routines,
        View::Projects,
        View::Trash,
        View::History,
    ];

    pub fn label_key(self) -> &'static str {
        match self {
            View::Day => "ui.agenda.view.day",
            View::WeekPlan => "ui.agenda.view.week_plan",
            View::Month => "ui.agenda.view.month",
            View::Todos => "ui.agenda.view.todos",
            View::Confirm => "ui.agenda.view.confirm",
            View::Countdowns => "ui.agenda.view.countdowns",
            View::Goals => "ui.agenda.view.goals",
            View::Wishes => "ui.agenda.view.wishes",
            View::Routines => "ui.agenda.view.routines",
            View::Projects => "ui.agenda.view.projects",
            View::Trash => "ui.agenda.view.trash",
            View::History => "ui.agenda.view.history",
        }
    }

    pub fn label(self) -> &'static str {
        mochi_i18n::text(self.label_key())
    }

    pub fn icon(self) -> Icon {
        match self {
            View::Day => Icon::CLOCK,
            View::WeekPlan => Icon::CALENDAR_DAYS,
            View::Month => Icon::CALENDAR_DAYS,
            View::Todos => Icon::LIST_TODO,
            View::Confirm => Icon::BELL,
            View::Countdowns => Icon::TIMER,
            View::Goals => Icon::TARGET,
            View::Wishes => Icon::SPARKLES,
            View::Routines => Icon::REPEAT,
            View::Projects => Icon::FOLDER_KANBAN,
            View::Trash => Icon::TRASH2,
            View::History => Icon::HISTORY,
        }
    }

    pub fn wire(self) -> &'static str {
        match self {
            View::Day => "today",
            View::WeekPlan => "week-plan",
            View::Month => "month",
            View::Todos => "todos",
            View::Confirm => "confirm",
            View::Countdowns => "countdowns",
            View::Goals => "goals",
            View::Wishes => "wishes",
            View::Routines => "routines",
            View::Projects => "projects",
            View::Trash => "trash",
            View::History => "history",
        }
    }

    pub fn from_wire(value: &str) -> Option<View> {
        Some(match value.trim().to_ascii_lowercase().as_str() {
            "today" | "day" | "week" | "timeline" | "calendar" => View::Day,
            "month" => View::Month,
            "week-plan" | "week_plan" | "weekly" => View::WeekPlan,
            "todos" | "tasks" | "todo" => View::Todos,
            "confirm" | "review" => View::Confirm,
            "countdowns" | "countdown" | "anniversary" | "倒数日" => View::Countdowns,
            "goals" | "goal" => View::Goals,
            "wishes" | "wish" | "vision" | "visions" => View::Wishes,
            "routines" | "habits" | "routine" => View::Routines,
            "projects" | "project" => View::Projects,
            "trash" | "archive" => View::Trash,
            "history" | "log" => View::History,
            _ => return None,
        })
    }
}

/// 供完成筛选和事项侧栏共用的计数。
pub(super) fn completion_counts(data: &AgendaData, view: View) -> (usize, usize) {
    match view {
        View::Goals => {
            let visible: Vec<_> = data
                .goals
                .iter()
                .filter(|goal| goal.deleted_at.is_none() && goal.archived_at.is_none())
                .collect();
            let completed = visible
                .iter()
                .filter(|goal| goal.status == core::GoalStatus::Achieved)
                .count();
            (visible.len() - completed, completed)
        }
        View::Wishes => {
            let visible: Vec<_> = data
                .wishes
                .iter()
                .filter(|wish| wish.deleted_at.is_none() && wish.archived_at.is_none())
                .collect();
            let completed = visible
                .iter()
                .filter(|wish| wish.status == core::WishStatus::Realized)
                .count();
            (visible.len() - completed, completed)
        }
        _ => (0, 0),
    }
}

#[derive(Debug, Clone)]
pub struct Toast {
    pub message: String,
    pub undo: bool,
}

/// 时间轴上的拖拽。分钟都是相对 `date` 零点的。
#[derive(Debug, Clone, PartialEq)]
pub enum DragKind {
    /// 在空白处按下拖出一个新日程。
    Create,
    Move {
        key: String,
    },
    Resize {
        key: String,
    },
    /// 把右侧待办拖进时间轴。
    Todo {
        task_id: String,
        minutes: i64,
    },
    /// 拖动微调 AI 待确认日程块的时间。
    AiReviewMove {
        index: usize,
    },
    /// 拉伸微调 AI 待确认日程块的结束时间。
    AiReviewResize {
        index: usize,
    },
}

#[derive(Debug, Clone)]
pub struct Drag {
    pub kind: DragKind,
    pub origin: (f32, f32),
    /// 按下点相对块开始的分钟偏移；调整时长时则相对真实结束。
    pub grab_min: i64,
    pub date: NaiveDate,
    pub start: i64,
    pub end: i64,
    pub moved: bool,
    /// 指针当前在时间轴网格内（拖待办时在网格外松手等于取消）。
    pub inside: bool,
}

pub const SNAP: i64 = 15;

pub fn snap(minute: i64) -> i64 {
    ((minute as f64 / SNAP as f64).round() as i64 * SNAP).clamp(0, 24 * 60)
}

impl Drag {
    /// 指针移动到 `(x, y)` 后更新拖拽范围。
    pub fn update(&mut self, geo: &day::Geo, x: f32, y: f32) {
        if !self.moved && (x - self.origin.0).abs() < 4.0 && (y - self.origin.1).abs() < 4.0 {
            return;
        }
        self.moved = true;
        self.inside = geo.grid.contains(x, y);
        let minute = match &self.kind {
            DragKind::Move { .. }
            | DragKind::Resize { .. }
            | DragKind::AiReviewMove { .. }
            | DragKind::AiReviewResize { .. } => geo.pointer_minute(y),
            _ => geo.minute_at(y),
        };
        if let Some(date) = geo.date_at(x) {
            if !matches!(
                self.kind,
                DragKind::Resize { .. } | DragKind::AiReviewResize { .. } | DragKind::Create
            ) {
                self.date = date;
            }
        }
        match &self.kind {
            DragKind::Create => {
                let anchor = self.grab_min;
                let here = snap(minute);
                let (a, b) = if here >= anchor {
                    (anchor, here.max(anchor + SNAP))
                } else {
                    (here, anchor)
                };
                self.start = a;
                self.end = b.min(24 * 60);
            }
            DragKind::Move { .. } => {
                let len = (self.end - self.start).max(SNAP);
                // A block may span midnight. Keep the full duration and the grab
                // offset even when dragging its continuation on the following day.
                let rounded = ((minute - self.grab_min) as f64 / SNAP as f64).round() as i64 * SNAP;
                let start = rounded.clamp(SNAP - len, 24 * 60 - SNAP);
                self.start = start;
                self.end = start + len;
            }
            DragKind::AiReviewMove { .. } => {
                let len = (self.end - self.start).max(SNAP);
                let start = snap(minute - self.grab_min).clamp(0, 24 * 60 - len);
                self.start = start;
                self.end = start + len;
            }
            DragKind::Todo { .. } => {
                let len = (self.end - self.start).max(SNAP);
                let start = snap(minute - self.grab_min).clamp(0, 24 * 60 - len);
                self.start = start;
                self.end = start + len;
            }
            DragKind::Resize { .. } | DragKind::AiReviewResize { .. } => {
                // The visual minimum height can place the handle beyond the
                // actual end. Preserve the pointer's initial offset from it.
                self.end = snap(minute - self.grab_min)
                    .max(self.start + SNAP)
                    .min(24 * 60);
            }
        }
    }

    pub fn span(&self) -> (NaiveDateTime, NaiveDateTime) {
        (
            at::at_minute(self.date, self.start),
            at::at_minute(self.date, self.end),
        )
    }
}

pub struct State {
    pub data: Option<AgendaData>,
    pub compatibility: core::AgendaCompatibilityReport,
    pub unsupported_records: Vec<core::UnsupportedAgendaRecord>,
    pub compatibility_raw_document: Option<serde_json::Value>,
    pub compatibility_details: bool,
    pub compatibility_record: Option<(String, serde_json::Value)>,
    pub error: String,
    pub toast: Option<Toast>,
    pub view: View,
    /// 时间轴当前日期（周视图时取其所在周）。
    pub date: NaiveDate,
    /// 月历当前月（任意一天）。
    pub month: NaiveDate,
    pub week: bool,
    /// 待办事项用月历展示（否则按截止时间河流展示）。
    pub todo_month: bool,
    pub show_done: bool,
    /// 目标或愿景列表是否只显示已完成记录。
    pub completed_only: bool,
    /// 倒数日列表筛选（全部 / 即将到来 / 已过去）。
    pub countdown_filter: countdown::Filter,
    pub scroll: f32,
    pub todo_scroll: f32,
    pub selected: Option<String>,
    pub quick: TextField,
    pub query: TextField,
    pub drag: Option<Drag>,
    pub pointer: Option<(f32, f32)>,
    pub hovered: Option<Hit>,
    pub pressed: Option<Hit>,
    pub panel: Option<panel::Panel>,
    /// 当前检查器是否停靠在全局右侧栏，而非日程页内。
    pub panel_docked: bool,
    /// Write mode edits in the sidebar; read mode opens a focused modal.
    pub write_mode: bool,
    /// 用户本次会话明确选择的新面板位置；`None` 表示跟随默认设置。
    pub panel_placement_override: Option<bool>,
    /// 外部导航请求打开的记录；绘制时滚动到该记录并清除。
    pub reveal_key: Option<String>,
    /// 自动排入的预览；接受前不写盘。
    pub plan: Option<Vec<Placement>>,
    /// 自动排入预览中被用户取消勾选的条目下标。
    pub plan_unchecked: std::collections::HashSet<usize>,
    /// AI 日程提案在日/周时间轴上的虚线琥珀色待确认预览状态。
    pub ai_review: Option<AiReviewState>,
    pub history: Vec<LogEntry>,
    pub scroll_to_now: bool,
    pub all_day_expanded: bool,
    pub now: NaiveDateTime,
}

impl Default for State {
    fn default() -> Self {
        let now = at::now();
        Self {
            data: None,
            compatibility: Default::default(),
            unsupported_records: Vec::new(),
            compatibility_raw_document: None,
            compatibility_details: false,
            compatibility_record: None,
            error: String::new(),
            toast: None,
            view: View::Day,
            date: now.date(),
            month: now.date(),
            week: false,
            todo_month: false,
            show_done: false,
            completed_only: false,
            countdown_filter: countdown::Filter::All,
            scroll: 0.0,
            todo_scroll: 0.0,
            selected: None,
            quick: TextField::new(""),
            query: TextField::new(""),
            drag: None,
            pointer: None,
            hovered: None,
            pressed: None,
            panel: None,
            panel_docked: false,
            write_mode: false,
            panel_placement_override: None,
            reveal_key: None,
            plan: None,
            plan_unchecked: std::collections::HashSet::new(),
            ai_review: None,
            history: Vec::new(),
            scroll_to_now: true,
            all_day_expanded: false,
            now,
        }
    }
}

impl State {
    pub fn is_read_only(&self) -> bool {
        self.compatibility.is_read_only()
    }

    pub fn close_compatibility_details(&mut self) {
        if self.compatibility_details || self.compatibility_record.is_some() {
            self.compatibility_details = false;
            self.compatibility_record = None;
            self.scroll = 0.0;
        }
    }

    pub fn today(&self) -> NaiveDate {
        self.now.date()
    }

    /// Parse quick-add input using the current page as its default kind.
    /// Explicit kind prefixes still take precedence, and dates remain part of goal/wish titles.
    pub fn parse_quick_input(&self, today: NaiveDate) -> core::parse::QuickParse {
        let input = self.quick.text();
        let parsed = core::parse::parse_quick_add(input, today);
        if parsed.explicit_kind.is_some() {
            return parsed;
        }
        let prefix = match self.view {
            View::Goals => "目标：",
            View::Wishes => "愿景：",
            View::WeekPlan => "日程：",
            View::Countdowns => "倒数日：",
            _ => return parsed,
        };
        core::parse::parse_quick_add(&format!("{prefix}{input}"), today)
    }

    pub fn set_view(&mut self, view: View) {
        self.close_compatibility_details();
        if self.view != view {
            self.view = view;
            self.scroll = 0.0;
            self.selected = None;
            self.drag = None;
            if view == View::Day {
                self.scroll_to_now = true;
            }
        }
    }

    pub fn goto_day(&mut self, date: NaiveDate) {
        self.date = date;
        self.month = date;
        self.plan = None;
        self.plan_unchecked.clear();
        self.set_view(View::Day);
        self.scroll_to_now = true;
    }

    pub fn select_week_day(&mut self, date: NaiveDate) {
        self.close_compatibility_details();
        self.date = date;
        self.month = date;
        self.scroll = 0.0;
        self.selected = None;
        self.plan = None;
        self.plan_unchecked.clear();
    }

    pub fn goto_today(&mut self) {
        self.close_compatibility_details();
        let today = self.today();
        if self.view == View::WeekPlan {
            self.select_week_day(today);
            return;
        }
        self.date = today;
        self.month = today;
        self.plan = None;
        self.plan_unchecked.clear();
        self.scroll_to_now = true;
    }

    /// ‹ › 翻页：时间轴按天 / 周，月历按月。
    pub fn step(&mut self, forward: bool) {
        self.close_compatibility_details();
        let sign = if forward { 1 } else { -1 };
        match self.view {
            View::Day => {
                self.date = at::add_days(self.date, if self.week { 7 * sign } else { sign });
                self.plan = None;
                self.plan_unchecked.clear();
            }
            View::WeekPlan => self.select_week_day(at::add_days(self.date, 7 * sign)),
            View::Month | View::Todos => self.month = at::add_months(self.month, sign as i32),
            _ => {}
        }
    }

    /// 时间轴展示的日期范围（含）。
    pub fn days(&self) -> Vec<NaiveDate> {
        if self.week || self.view == View::WeekPlan {
            let start = at::week_start(self.date);
            (0..7).map(|i| at::add_days(start, i)).collect()
        } else {
            vec![self.date]
        }
    }

    pub fn title(&self) -> String {
        match self.view {
            View::WeekPlan => {
                let start = at::week_start(self.date);
                let end = at::add_days(start, 6);
                msg(
                    "ui.agenda.title.week_plan_range",
                    &[
                        ("start", start.format("%m.%d").to_string()),
                        ("end", end.format("%m.%d").to_string()),
                    ],
                )
            }
            View::Day if self.week => {
                let start = at::week_start(self.date);
                let end = at::add_days(start, 6);
                msg(
                    "ui.agenda.title.week_range",
                    &[
                        ("start_month", start.month().to_string()),
                        ("start_day", start.day().to_string()),
                        ("end_month", end.month().to_string()),
                        ("end_day", end.day().to_string()),
                    ],
                )
            }
            View::Day => {
                let rel = at::relative_date_label(self.date, self.today());
                let label = at::date_label(self.date);
                let day_delta = (self.date - self.today()).num_days();
                if !(-2..=2).contains(&day_delta) {
                    label
                } else {
                    msg(
                        "ui.agenda.title.relative_date",
                        &[("relative", rel), ("date", label)],
                    )
                }
            }
            View::Month => {
                let month = if mochi_i18n::locale() == "en" {
                    self.month.format("%B").to_string()
                } else {
                    self.month.month().to_string()
                };
                msg(
                    "ui.agenda.title.month",
                    &[("year", self.month.year().to_string()), ("month", month)],
                )
            }
            View::Todos if self.todo_month => {
                let month = if mochi_i18n::locale() == "en" {
                    self.month.format("%B").to_string()
                } else {
                    self.month.month().to_string()
                };
                msg(
                    "ui.agenda.title.todos_month",
                    &[("year", self.month.year().to_string()), ("month", month)],
                )
            }
            view => view.label().to_owned(),
        }
    }
}

/// 当前获得键盘焦点的输入框。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focused {
    Quick,
    Query,
    Field(panel::Field),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Hit {
    Blank,
    CompatibilityDetails,
    CompatibilityClose,
    QuickInput,
    QuickSubmit,
    Query,
    ClearQuery,
    Prev,
    Next,
    Today,
    SetWeek(bool),
    SetTodoMonth(bool),
    ToggleShowDone,
    SetCompletion(bool),
    SetCountdownFilter(countdown::Filter),
    CountdownPin(String),
    AiPlan,
    ToggleWriteMode,
    Summarize,
    AutoPlace,
    PlanAccept,
    PlanDiscard,
    PlanToggle(usize),
    AiReviewToggle(usize),
    AiReviewSlot(usize),
    AiReviewResize(usize),
    AiReviewAccept,
    AiReviewReject,
    AiReviewDismiss,
    StartFocus {
        id: String,
        title: String,
    },
    OpenDailyNote(NaiveDate),
    New(Kind),
    Undo,
    DismissToast,
    /// 时间轴空白处（按下即开始拖拽新建）。
    Grid,
    Slot(String),
    SlotResize(String),
    SlotConfirm(String, EntryStatus),
    DayHead(NaiveDate),
    Todo(String),
    Check(String),
    Day(NaiveDate),
    WeekSelectDay(NaiveDate),
    WeekNew(NaiveDate),
    Open(String),
    Confirm(String, EntryStatus),
    ConfirmAndComplete(String),
    ConfirmAll,
    Restore(String),
    Purge(String),
    RoutineToggle(String),
    ResumeRoutine(String),
    RolloverCarryover,
    ViewSwitch(View),
    AllDayToggle,
    Panel(panel::Hit),
}

impl Hit {
    /// Only navigation, filtering and opening read-only record details are
    /// available while the current file contains unsupported data.
    pub fn allowed_when_read_only(&self) -> bool {
        matches!(
            self,
            Self::Blank
                | Self::CompatibilityDetails
                | Self::CompatibilityClose
                | Self::Query
                | Self::ClearQuery
                | Self::Prev
                | Self::Next
                | Self::Today
                | Self::SetWeek(_)
                | Self::SetTodoMonth(_)
                | Self::ToggleShowDone
                | Self::SetCompletion(_)
                | Self::SetCountdownFilter(_)
                | Self::DismissToast
                | Self::Slot(_)
                | Self::DayHead(_)
                | Self::Todo(_)
                | Self::Day(_)
                | Self::WeekSelectDay(_)
                | Self::Open(_)
                | Self::ViewSwitch(_)
                | Self::AllDayToggle
                | Self::OpenDailyNote(_)
                | Self::AiReviewDismiss
        )
    }
}

#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub read_only: bool,
    pub entries: Vec<(Rect, Hit)>,
    pub hovered: Option<Hit>,
    pub pressed: Option<Hit>,
    /// 主区（不含顶栏与检查器）。
    pub body: Rect,
    /// 主滚动区域及其内容高度。
    pub viewport: Rect,
    pub content_height: f32,
    pub geo: Option<day::Geo>,
    pub todo_rect: Rect,
    pub todo_height: f32,
    pub panel_rect: Rect,
    pub panel_height: f32,
    pub panel_viewport: Rect,
    /// 主列表逻辑记录框（可超出 viewport），供外部导航执行显式定位。
    pub record_bounds: Vec<(String, Rect)>,
    pub fields: Vec<(panel::Field, Rect)>,
    pub quick: Rect,
    pub query: Rect,
}

impl Layout {
    pub fn push(&mut self, rect: Rect, hit: Hit) {
        if !rect.is_empty() && (!self.read_only || hit.allowed_when_read_only()) {
            self.entries.push((rect, hit));
        }
    }

    /// 只登记可见部分，避免滚出裁剪区的元素仍被点中。
    pub fn push_clipped(&mut self, rect: Rect, clip: Rect, hit: Hit) {
        let visible = rect.intersect(&clip);
        self.push(visible, hit);
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        HitList::new(&self.entries)
            .last_at(x, y)
            .map(|(_, h)| h.clone())
    }

    pub fn rect_of(&self, hit: &Hit) -> Option<Rect> {
        HitList::new(&self.entries).last_rect(hit)
    }

    pub fn max_scroll(&self) -> f32 {
        ScrollState::new(self.content_height, self.viewport.height()).max_offset()
    }

    pub fn max_todo_scroll(&self) -> f32 {
        (self.todo_height - self.todo_rect.height()).max(0.0)
    }

    pub fn max_panel_scroll(&self) -> f32 {
        (self.panel_height - self.panel_viewport.height()).max(0.0)
    }

    pub fn field(&self, field: panel::Field) -> Option<Rect> {
        self.fields
            .iter()
            .find(|(f, _)| *f == field)
            .map(|(_, r)| *r)
    }
}

pub const PANEL_WIDTH: f32 = 380.0;
fn panel_width() -> f32 {
    crate::ui::settings_values::number("schedule.panelWidth", PANEL_WIDTH)
}
const ROW2: f32 = 44.0;

fn row1_height() -> f32 {
    12.0 + TextStyle::Large.line_height().max(28.0) + 12.0
}

// ---------- 通用小部件 ----------

#[derive(Clone, Copy, PartialEq)]
pub enum Btn {
    Ghost,
    Primary,
    Toggle(bool),
    Danger,
}

pub fn button_width(label: &str, icon: Option<Icon>) -> f32 {
    let mut w = 20.0;
    if !label.is_empty() {
        w += text::measure(label, TextStyle::Small);
    }
    if icon.is_some() {
        w += if label.is_empty() { 8.0 } else { 20.0 };
    }
    w
}

/// Keep focus legible without turning the whole form into an accent-colored outline.
pub fn control_focus_color(p: &Palette) -> u32 {
    theme::mix(p.foreground, p.surface, 0.62)
}

/// Only the painted surface moves; hit targets stay fixed while a control is held.
pub fn control_rect(lay: &Layout, r: Rect, hit: &Hit) -> Rect {
    if lay.pressed.as_ref() == Some(hit) && lay.hovered.as_ref() == Some(hit) {
        Rect::new(r.left + 0.75, r.top + 1.0, r.right - 0.75, r.bottom)
    } else {
        r
    }
}

/// 画一个按钮并登记命中。
#[allow(clippy::too_many_arguments)]
pub fn button(
    list: &mut DrawList,
    lay: &mut Layout,
    r: Rect,
    label: &str,
    icon: Option<Icon>,
    style: Btn,
    hit: Hit,
    p: &Palette,
) {
    let enabled = !lay.read_only || hit.allowed_when_read_only();
    let target = r;
    let hovered = enabled && lay.hovered.as_ref() == Some(&hit);
    let pressed = hovered && lay.pressed.as_ref() == Some(&hit);
    let r = control_rect(lay, r, &hit);
    let (mut bg, mut fg) = match style {
        Btn::Primary => (
            Some(theme::mix(
                p.foreground,
                p.surface,
                if pressed {
                    0.76
                } else if hovered {
                    0.86
                } else {
                    0.94
                },
            )),
            p.background,
        ),
        Btn::Toggle(true) => (Some(p.surface_elevated), p.foreground),
        Btn::Toggle(false) => (None, p.muted),
        Btn::Ghost => (None, p.foreground),
        Btn::Danger => (Some(theme::mix(p.danger, p.surface, 0.14)), p.danger),
    };
    if !enabled {
        bg = bg.map(|color| theme::mix(color, p.surface, 0.18));
        fg = theme::mix(p.muted, p.background, 0.6);
    }
    if let Some(bg) = bg {
        if matches!(style, Btn::Primary) && !pressed {
            list.rounded_rect_alpha(
                Rect::new(r.left, r.top + 1.0, r.right, r.bottom + 1.0),
                7.0,
                p.foreground,
                0.12,
            );
        }
        list.rounded_rect(r, 7.0, bg);
        if hovered && !matches!(style, Btn::Primary) {
            list.rounded_rect_alpha(r, 7.0, p.foreground, if pressed { 0.09 } else { 0.04 });
        }
    } else if hovered {
        list.rounded_rect(
            r,
            7.0,
            theme::mix(p.foreground, p.surface, if pressed { 0.09 } else { 0.04 }),
        );
    }
    if matches!(style, Btn::Ghost | Btn::Toggle(true)) {
        list.rounded_border(
            r,
            7.0,
            if hovered {
                theme::mix(p.foreground, p.border, 0.18)
            } else {
                p.border
            },
        );
    }
    let mut x = r.left + 10.0;
    if let Some(icon) = icon {
        let ir = if label.is_empty() {
            r
        } else {
            Rect::new(x, r.top, x + 16.0, r.bottom)
        };
        list.icon_centered(ir, icon, 14.0, fg);
        x += 20.0;
    }
    if !label.is_empty() {
        list.text_aligned(
            Rect::new(x, r.top, r.right - 8.0, r.bottom),
            label,
            TextStyle::Small,
            fg,
            Align::Leading,
        );
    }
    lay.push(target, hit);
}

/// 分段切换（日 / 周 这类）。
pub fn segmented(
    list: &mut DrawList,
    lay: &mut Layout,
    right: f32,
    y: f32,
    options: &[(&str, bool, Hit)],
    p: &Palette,
) -> f32 {
    let widths: Vec<f32> = options
        .iter()
        .map(|(l, _, _)| text::measure(l, TextStyle::Small) + 20.0)
        .collect();
    let total: f32 = widths.iter().sum::<f32>() + 4.0;
    let outer = Rect::new(right - total, y, right, y + 28.0);
    list.rounded_rect(outer, 7.0, p.surface_muted);
    let mut x = outer.left + 2.0;
    for ((label, active, hit), w) in options.iter().zip(widths) {
        let r = Rect::new(x, y + 2.0, x + w, y + 26.0);
        let painted = control_rect(lay, r, hit);
        if *active {
            list.rounded_rect(painted, 5.0, p.background);
            list.rounded_border(painted, 5.0, p.border);
        } else if lay.hovered.as_ref() == Some(hit) {
            list.rounded_rect(
                painted,
                5.0,
                theme::mix(p.foreground, p.surface_muted, 0.05),
            );
        }
        list.text_aligned(
            painted,
            *label,
            TextStyle::Small,
            if *active { p.foreground } else { p.muted },
            Align::Center,
        );
        lay.push(r, hit.clone());
        x += w;
    }
    outer.left
}

/// 按字符折行（中文没有空格可断）。
pub fn wrap_plain(text: &str, style: TextStyle, width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for ch in paragraph.chars() {
            line.push(ch);
            if text::measure(&line, style) > width && line.chars().count() > 1 {
                line.pop();
                lines.push(std::mem::take(&mut line));
                line.push(ch);
            }
        }
        lines.push(line);
    }
    lines
}

pub fn empty_state(list: &mut DrawList, r: Rect, title: &str, hint: &str, p: &Palette) {
    let mid = r.top + (r.height() / 2.0).min(160.0);
    let title_top = if hint.is_empty() {
        mid - 12.0
    } else {
        mid - 28.0
    };
    list.text_aligned(
        Rect::new(r.left, title_top, r.right, title_top + 24.0),
        title,
        TextStyle::Label,
        p.foreground,
        Align::Center,
    );
    if hint.is_empty() {
        return;
    }
    let width = (r.width() - 40.0).clamp(0.0, 460.0);
    let left = r.left + (r.width() - width) / 2.0;
    let line_height = TextStyle::Small.line_height() + 2.0;
    for (i, line) in wrap_plain(hint, TextStyle::Small, width).iter().enumerate() {
        let y = mid + i as f32 * line_height;
        list.text_aligned(
            Rect::new(left, y, left + width, y + line_height),
            line,
            TextStyle::Small,
            p.muted,
            Align::Center,
        );
    }
}

pub fn section_title(
    list: &mut DrawList,
    r: Rect,
    title: &str,
    count: Option<usize>,
    color: u32,
    p: &Palette,
) {
    let label = match count {
        Some(n) => format!("{title} · {n}"),
        None => title.to_owned(),
    };
    list.text(r, label, TextStyle::Caption, color);
    let _ = p;
}

// ---------- 顶栏 ----------

fn paint_input_surface(list: &mut DrawList, r: Rect, focused: bool, hovered: bool, p: &Palette) {
    list.rounded_rect(
        r,
        8.0,
        if focused {
            p.background
        } else {
            p.surface_muted
        },
    );
    if focused || hovered {
        list.rounded_border(
            r,
            8.0,
            if focused {
                control_focus_color(p)
            } else {
                p.border
            },
        );
    }
}

/// 画整个主区，返回这一帧的布局。滚动越界由控制器在下一帧前夹紧。
pub fn paint(
    list: &mut DrawList,
    area: Rect,
    st: &mut State,
    focus: Option<Focused>,
    p: &Palette,
) -> Layout {
    let mut lay = Layout {
        read_only: st.is_read_only(),
        hovered: st.hovered.clone(),
        pressed: st.pressed.clone(),
        ..Layout::default()
    };
    list.rect(area, p.background);
    lay.push(area, Hit::Blank);
    let header_bottom = paint_header(list, area, st, &mut lay, focus, p);
    let body = Rect::new(area.left, header_bottom, area.right, area.bottom);
    let body = if st.is_read_only() {
        compatibility::paint_banner(list, &mut lay, body, st, p)
    } else {
        body
    };
    let inline_panel = !st.is_read_only()
        && st.data.is_some()
        && st.panel.is_some()
        && !st.panel_docked
        && st.write_mode;
    let reserve_inline_panel = inline_panel && area.width() >= (panel_width() + 600.0).max(980.0);
    let main = if reserve_inline_panel {
        Rect::new(body.left, body.top, body.right - panel_width(), body.bottom)
    } else {
        body
    };
    lay.body = main;
    lay.viewport = main;
    if st.is_read_only() && (st.compatibility_details || st.compatibility_record.is_some()) {
        compatibility::paint_details(list, &mut lay, main, st, p);
        lay.entries.retain(|(_, hit)| hit.allowed_when_read_only());
        return lay;
    }
    // 面板里的输入框要 `&mut` 画，先把它和数据拿出来，画完放回。
    let mut pn = st.panel.take();
    let data = st.data.take();
    let view: &State = st;
    match &data {
        None => empty_state(
            list,
            main,
            if view.error.is_empty() {
                tr("ui.agenda.empty.loading")
            } else {
                tr("ui.agenda.empty.load_failed")
            },
            &view.error,
            p,
        ),
        Some(data) => {
            if !view.query.is_empty() {
                lists::paint_search(list, main, view, data, &mut lay, p);
            } else {
                match view.view {
                    View::Day => day::paint(list, main, view, data, &mut lay, inline_panel, p),
                    View::WeekPlan => week_plan::paint(list, main, view, data, &mut lay, p),
                    View::Month => month::paint(list, main, view, data, &mut lay, false, p),
                    View::Todos if view.todo_month => {
                        month::paint(list, main, view, data, &mut lay, true, p)
                    }
                    View::Todos => lists::paint_river(list, main, view, data, &mut lay, p),
                    View::Confirm => lists::paint_confirm(list, main, view, data, &mut lay, p),
                    View::Countdowns => countdown::paint(list, main, view, data, &mut lay, p),
                    View::Goals => goals::paint_goals(list, main, view, data, &mut lay, p),
                    View::Wishes => goals::paint_wishes(list, main, view, data, &mut lay, p),
                    View::Routines => lists::paint_routines(list, main, view, data, &mut lay, p),
                    View::Projects => lists::paint_projects(list, main, view, data, &mut lay, p),
                    View::Trash => lists::paint_trash(list, main, view, data, &mut lay, p),
                    View::History => lists::paint_history(list, main, view, &mut lay, p),
                }
            }
            if let Some(pn) = pn.as_mut().filter(|_| inline_panel) {
                let r = Rect::new(
                    (body.right - panel_width()).max(body.left),
                    body.top,
                    body.right,
                    body.bottom,
                );
                panel::paint(list, r, view, pn, data, &mut lay, focus, p);
            }
        }
    }
    st.data = data;
    st.panel = pn;
    if lay.read_only {
        // Some existing rows register hand-painted controls directly.
        lay.entries.retain(|(_, hit)| hit.allowed_when_read_only());
        lay.fields.clear();
    }
    lay
}

#[cfg(test)]
mod quick_input_tests {
    use super::{Kind, State, View};
    use chrono::NaiveDate;

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 10, 6).expect("fixed test date")
    }

    #[test]
    fn weekly_plan_quick_add_defaults_to_entry_and_preserves_explicit_kinds() {
        let mut state = State::default();
        state.set_view(View::WeekPlan);
        state.quick.set_text("读书");
        assert_eq!(state.parse_quick_input(today()).kind(), Kind::Entry);
        state.quick.set_text("待办：整理笔记");
        assert_eq!(state.parse_quick_input(today()).kind(), Kind::Task);
        assert_eq!(View::from_wire(View::WeekPlan.wire()), Some(View::WeekPlan));
        state.select_week_day(NaiveDate::from_ymd_opt(2026, 12, 31).unwrap());
        assert_eq!(state.days().len(), 7);
        state.step(true);
        assert_eq!(state.date, NaiveDate::from_ymd_opt(2027, 1, 7).unwrap());
        assert_eq!(state.view, View::WeekPlan);
    }

    #[test]
    fn goals_and_wishes_default_to_the_current_page_kind_and_keep_date_words() {
        let mut state = State::default();
        state.view = View::Goals;
        state.quick.set_text("明年掌握常见算法");
        let goal = state.parse_quick_input(today());
        assert_eq!(goal.kind(), Kind::Goal);
        assert_eq!(goal.explicit_kind, Some(Kind::Goal));
        assert_eq!(goal.title, "明年掌握常见算法");
        assert_eq!(goal.date, None);

        state.view = View::Wishes;
        state.quick.set_text("十年后成为独立开发者");
        let wish = state.parse_quick_input(today());
        assert_eq!(wish.kind(), Kind::Wish);
        assert_eq!(wish.explicit_kind, Some(Kind::Wish));
        assert_eq!(wish.title, "十年后成为独立开发者");
        assert_eq!(wish.date, None);
    }

    #[test]
    fn explicit_kind_prefix_and_non_goal_page_parsing_are_preserved() {
        let mut state = State::default();
        state.view = View::Goals;
        state.quick.set_text("任务：明天写周报");
        let explicit_task = state.parse_quick_input(today());
        assert_eq!(explicit_task.kind(), Kind::Task);
        assert_eq!(explicit_task.explicit_kind, Some(Kind::Task));
        assert!(explicit_task.date.is_some());

        state.view = View::Todos;
        state.quick.set_text("明天写周报");
        let ordinary_task = state.parse_quick_input(today());
        assert_eq!(ordinary_task.kind(), Kind::Task);
        assert_eq!(ordinary_task.explicit_kind, None);
        assert!(ordinary_task.date.is_some());
    }

    #[test]
    fn view_all_matches_visual_sidebar_shortcut_order() {
        assert_eq!(
            View::ALL,
            [
                View::Day,
                View::WeekPlan,
                View::Month,
                View::Confirm,
                View::Countdowns,
                View::Todos,
                View::Goals,
                View::Wishes,
                View::Routines,
                View::Projects,
                View::Trash,
                View::History,
            ]
        );
    }

    #[test]
    fn countdown_view_quick_add_defaults_to_countdown_with_date_and_repeat() {
        let mut state = State::default();
        state.set_view(View::Countdowns);
        state.quick.set_text("2026-12-25 圣诞节 每年 #节日");
        let parsed = state.parse_quick_input(today());
        assert_eq!(parsed.kind(), Kind::Countdown);
        assert_eq!(parsed.title, "圣诞节");
        assert_eq!(parsed.date, NaiveDate::from_ymd_opt(2026, 12, 25));
        assert_eq!(parsed.recurrence_rule.as_deref(), Some("FREQ=YEARLY"));
        assert_eq!(parsed.tags, vec!["节日"]);
    }
}
