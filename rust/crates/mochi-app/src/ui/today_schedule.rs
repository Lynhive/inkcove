//! 主编辑区处于其他视图时，在右侧边栏展示的紧凑只读今日日程。
//!
//! 本模块仅负责将日程快照转换为行布局与绘制指令；数据加载、滚动状态与点击跳转由宿主维护。

use crate::ui::interaction::{hit_region, ScrollState};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use mochi_core::agenda::{query, time as at, AgendaData, EntryStatus};
use mochi_i18n::text as tr;

use super::draw::{Align, DrawList, TextStyle};
use super::icons::Icon;
use super::layout::Rect;
use super::text;
use super::theme::{self, Palette};

const HEADER_HEIGHT: f32 = 64.0;
const ROW_HEIGHT: f32 = 46.0;
const ROW_GAP: f32 = 6.0;
const TIME_COLUMN_WIDTH: f32 = 90.0;

/// Original record that the host should locate when a row is clicked.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TodayTarget {
    Entry {
        id: String,
    },
    Task {
        id: String,
    },
    /// A recurrence occurrence that has not been materialized as an entry yet.
    RoutineOccurrence {
        routine_id: String,
        key: String,
    },
}

impl TodayTarget {
    /// The source record ID. Virtual occurrences resolve to their routine ID.
    pub fn source_id(&self) -> &str {
        match self {
            Self::Entry { id } | Self::Task { id } => id,
            Self::RoutineOccurrence { routine_id, .. } => routine_id,
        }
    }

    /// Slot key accepted by the agenda's slot lookup. Tasks do not have a slot key.
    pub fn agenda_key(&self) -> Option<&str> {
        match self {
            Self::Entry { id } => Some(id),
            Self::Task { .. } => None,
            Self::RoutineOccurrence { key, .. } => Some(key),
        }
    }

    fn row_id(&self) -> String {
        match self {
            Self::Entry { id } => format!("entry:{id}"),
            Self::Task { id } => format!("task:{id}"),
            Self::RoutineOccurrence { key, .. } => format!("occurrence:{key}"),
        }
    }
}

/// Completion treatment for a compact sidebar row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TodayStatus {
    Open,
    Done,
    Skipped,
    /// Daily-life routines occupy time but do not ask the user to confirm completion.
    NotTracked,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodayRow {
    /// Stable UI identity with a kind prefix; use `target` for the original record.
    pub id: String,
    pub target: TodayTarget,
    pub time_label: String,
    pub title: String,
    pub status: TodayStatus,
    /// 待办所属分组；排期行无需额外标签。
    pub group_label: Option<String>,
}

impl TodayRow {
    fn new(target: TodayTarget, time_label: String, title: String, status: TodayStatus) -> Self {
        let id = target.row_id();
        Self {
            id,
            target,
            time_label,
            title,
            status,
            group_label: None,
        }
    }

    pub fn is_done(&self) -> bool {
        self.status == TodayStatus::Done
    }
}

/// Rows for one local calendar day. Construct this from the same snapshot used by the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodaySchedule {
    pub date: NaiveDate,
    pub date_label: String,
    pub rows: Vec<TodayRow>,
    pub completed_today: usize,
}

impl TodaySchedule {
    /// Build today's rows from real day slots and the existing agenda-side todo groups.
    ///
    /// Ordering is explicit: all-day schedule rows, timed rows by start/end/slot key, then
    /// task rows in agenda todo-group order. A task attached to one of today's slots only
    /// appears through that schedule row.
    pub fn from_agenda(data: &AgendaData, now: NaiveDateTime) -> Self {
        let date = now.date();
        let mut slots: Vec<_> = query::day_slots(data, date, now)
            .into_iter()
            .filter(|slot| slot.status != EntryStatus::Cancelled)
            .filter(|slot| {
                slot.task_id.as_deref().is_none_or(|id| {
                    data.task(id)
                        .is_some_and(|task| query::is_actionable_task(task, now))
                })
            })
            .collect();
        slots.sort_by(|a, b| {
            b.all_day
                .cmp(&a.all_day)
                .then(a.start.cmp(&b.start))
                .then(a.end.cmp(&b.end))
                .then(a.key.cmp(&b.key))
        });

        let mut rows = Vec::with_capacity(slots.len());
        let mut represented_tasks = Vec::new();
        for slot in slots {
            if let Some(task_id) = slot.task_id.as_deref() {
                represented_tasks.push(task_id.to_owned());
            }
            let target = if let Some(id) = slot.entry_id.clone() {
                TodayTarget::Entry { id }
            } else if let Some(routine_id) = slot.routine_id.clone() {
                TodayTarget::RoutineOccurrence {
                    routine_id,
                    key: slot.key.clone(),
                }
            } else {
                // `day_slots` currently returns only entries or routine occurrences. Keeping
                // this fallback as an entry key makes an unexpected future slot actionable.
                TodayTarget::Entry {
                    id: slot.key.clone(),
                }
            };
            let status = if !slot.schedule_type.tracks_completion() {
                TodayStatus::NotTracked
            } else {
                match slot.status {
                    EntryStatus::Done => TodayStatus::Done,
                    EntryStatus::Skipped => TodayStatus::Skipped,
                    EntryStatus::Planned | EntryStatus::Cancelled => TodayStatus::Open,
                }
            };
            rows.push(TodayRow::new(
                target,
                slot_time_label(&slot, date),
                slot.title,
                status,
            ));
        }

        // 首页与日历右栏使用完全相同的已开始、尚未处理待办分组。
        for (group, ids) in crate::ui::agenda::day::todo_groups(data, date, now) {
            for id in ids {
                if represented_tasks
                    .iter()
                    .any(|represented| represented == &id)
                {
                    continue;
                }
                let Some(task) = data.task(&id) else {
                    continue;
                };
                if !query::is_actionable_task(task, now) {
                    continue;
                }
                let mut row = TodayRow::new(
                    TodayTarget::Task { id },
                    crate::ui::agenda::visual::task_time_label(data, task, now)
                        .unwrap_or_else(|| tr("ui.agenda.todo.unscheduled").to_owned()),
                    task.title.clone(),
                    TodayStatus::Open,
                );
                row.group_label = Some(tr(group).to_owned());
                rows.push(row);
            }
        }

        Self {
            date,
            date_label: at::date_label(date),
            rows,
            completed_today: query::day_todos(data, date, now).done.len(),
        }
    }
}

fn slot_time_label(slot: &query::Slot, date: NaiveDate) -> String {
    if slot.all_day {
        return tr("ui.today_schedule.all_day").to_owned();
    }
    let day_start = date.and_time(NaiveTime::MIN);
    let day_end = at::add_days(date, 1).and_time(NaiveTime::MIN);
    let start = slot.start.max(day_start);
    let end = slot.end.min(day_end);
    let end_label = if slot.end >= day_end {
        "24:00".to_owned()
    } else {
        end.format("%H:%M").to_string()
    };
    format!("{}–{}", start.format("%H:%M"), end_label)
}

#[derive(Debug, Clone, PartialEq)]
pub struct TodayRowHit {
    pub rect: Rect,
    pub index: usize,
    pub id: String,
    pub target: TodayTarget,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct TodayLayout {
    /// Scrollable list rectangle. Kept alongside `viewport` for callers that name the
    /// interactive area as a list.
    pub list: Rect,
    pub viewport: Rect,
    pub row_hits: Vec<TodayRowHit>,
    pub content_height: f32,
    pub scroll: f32,
    pub max_scroll: f32,
}

impl TodayLayout {
    pub fn hit(&self, x: f32, y: f32) -> Option<TodayTarget> {
        self.hit_row(x, y).map(|hit| hit.target.clone())
    }

    pub fn hit_row(&self, x: f32, y: f32) -> Option<&TodayRowHit> {
        hit_region(self.row_hits.iter().rev(), x, y, |hit| hit.rect)
    }
}

/// Compute clipped row hit targets and the legal scroll range without drawing.
pub fn layout(area: Rect, scroll: f32, rows: &[TodayRow]) -> TodayLayout {
    let viewport = Rect::new(
        area.left + 8.0,
        (area.top + HEADER_HEIGHT).min(area.bottom),
        area.right - 8.0,
        (area.bottom - 8.0).max((area.top + HEADER_HEIGHT).min(area.bottom)),
    );
    let content_height = if rows.is_empty() {
        0.0
    } else {
        rows.len() as f32 * ROW_HEIGHT + (rows.len() - 1) as f32 * ROW_GAP
    };
    let max_scroll = ScrollState::new(content_height, viewport.height()).max_offset();
    let scroll = if scroll.is_finite() {
        ScrollState::from_max(max_scroll).clamp(scroll)
    } else {
        0.0
    };
    let mut row_hits = Vec::with_capacity(rows.len());
    for (index, row) in rows.iter().enumerate() {
        let top = viewport.top + index as f32 * (ROW_HEIGHT + ROW_GAP) - scroll;
        let rect = Rect::new(viewport.left, top, viewport.right, top + ROW_HEIGHT);
        let visible = rect.intersect(&viewport);
        if !visible.is_empty() {
            row_hits.push(TodayRowHit {
                rect: visible,
                index,
                id: row.id.clone(),
                target: row.target.clone(),
            });
        }
    }
    TodayLayout {
        list: viewport,
        viewport,
        row_hits,
        content_height,
        scroll,
        max_scroll,
    }
}

/// Paint the compact sidebar and return its clipped hit targets and scroll limit.
pub fn paint(
    list: &mut DrawList,
    area: Rect,
    scroll: f32,
    model: &TodaySchedule,
    p: &Palette,
) -> TodayLayout {
    list.surface(area, theme::mix(p.surface_muted, p.background, 0.45));
    let title = Rect::new(
        area.left + 14.0,
        area.top + 10.0,
        area.right - 12.0,
        area.top + 31.0,
    );
    list.text_aligned(
        title,
        tr("ui.today_schedule.title"),
        TextStyle::Label,
        p.foreground,
        Align::Leading,
    );
    let date = Rect::new(
        area.left + 14.0,
        area.top + 32.0,
        area.right - 12.0,
        area.top + 52.0,
    );
    list.text_aligned(
        date,
        if model.completed_today > 0 {
            format!(
                "{} · {}",
                model.date_label,
                mochi_i18n::message(
                    "ui.agenda.experience.todo.completed_today",
                    &[("count", model.completed_today.to_string())]
                )
            )
        } else {
            model.date_label.clone()
        },
        TextStyle::Caption,
        p.muted,
        Align::Leading,
    );
    list.hline(
        area.left + 10.0,
        area.right - 10.0,
        area.top + HEADER_HEIGHT - 1.0,
        p.border,
    );

    let layout = layout(area, scroll, &model.rows);
    if model.rows.is_empty() {
        let center = (layout.viewport.left + layout.viewport.right) * 0.5;
        let icon = Rect::new(
            center - 11.0,
            layout.viewport.top + 16.0,
            center + 11.0,
            layout.viewport.top + 38.0,
        );
        list.icon_centered(
            icon,
            Icon::CHECK_CIRCLE2,
            18.0,
            theme::mix(p.muted, p.background, 0.5),
        );
        list.text_aligned(
            Rect::new(
                layout.viewport.left + 10.0,
                layout.viewport.top + 42.0,
                layout.viewport.right - 10.0,
                layout.viewport.top + 68.0,
            ),
            tr("ui.today_schedule.empty"),
            TextStyle::Small,
            p.muted,
            Align::Center,
        );
        return layout;
    }

    list.push_clip(layout.viewport);
    for hit in &layout.row_hits {
        let row = &model.rows[hit.index];
        let top = layout.viewport.top + hit.index as f32 * (ROW_HEIGHT + ROW_GAP) - layout.scroll;
        let rect = Rect::new(
            layout.viewport.left,
            top,
            layout.viewport.right,
            top + ROW_HEIGHT,
        );
        list.rounded_surface(rect, 7.0, p.surface);
        list.rounded_border(rect, 7.0, p.border);

        let time_left = rect.left + 7.0;
        let time_right = time_left + TIME_COLUMN_WIDTH;
        let time_rect = Rect::new(time_left, rect.top + 2.0, time_right, rect.bottom - 2.0);
        let time_label = text::ellipsize(&row.time_label, TextStyle::Tiny, time_rect.width());
        list.text_aligned(
            time_rect,
            time_label,
            TextStyle::Tiny,
            p.muted,
            Align::Leading,
        );

        let mark = Rect::new(
            time_right + 8.0,
            rect.top + 15.0,
            time_right + 24.0,
            rect.top + 31.0,
        );
        let mark_color = match row.status {
            TodayStatus::Done => p.accent,
            TodayStatus::Skipped => p.warning,
            TodayStatus::Open | TodayStatus::NotTracked => p.muted,
        };
        list.rounded_border(mark, 8.0, mark_color);
        match row.status {
            TodayStatus::Done => list.icon_centered(mark, Icon::CHECK, 10.0, mark_color),
            TodayStatus::Skipped => list.icon_centered(mark, Icon::X, 9.0, mark_color),
            TodayStatus::Open | TodayStatus::NotTracked => {}
        }

        let title_rect = Rect::new(
            mark.right + 6.0,
            rect.top + if row.group_label.is_some() { 3.0 } else { 2.0 },
            rect.right - 8.0,
            if row.group_label.is_some() {
                rect.top + 25.0
            } else {
                rect.bottom - 2.0
            },
        );
        let shown = text::ellipsize(&row.title, TextStyle::Small, title_rect.width());
        list.text_aligned(
            title_rect,
            shown.clone(),
            TextStyle::Small,
            if row.is_done() { p.muted } else { p.foreground },
            Align::Leading,
        );
        if row.is_done() {
            let width = text::measure(&shown, TextStyle::Small).min(title_rect.width());
            list.hline(
                title_rect.left,
                title_rect.left + width,
                title_rect.top + title_rect.height() * 0.5,
                p.muted,
            );
        }
        if let Some(group) = row.group_label.as_deref() {
            let group_rect = Rect::new(
                title_rect.left,
                rect.top + 25.0,
                title_rect.right,
                rect.bottom - 3.0,
            );
            list.text_aligned(
                group_rect,
                text::ellipsize(group, TextStyle::Tiny, group_rect.width()),
                TextStyle::Tiny,
                p.muted,
                Align::Leading,
            );
        }
    }
    list.pop_clip();
    layout
}

#[cfg(test)]
mod tests {
    use super::*;
    use mochi_core::agenda::{Entry, ScheduleType, Task, TaskStatus};

    fn date() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 10, 8).expect("fixed date")
    }

    fn at(hour: u32, minute: u32) -> NaiveDateTime {
        date().and_hms_opt(hour, minute, 0).expect("fixed time")
    }

    fn entry(
        id: &str,
        title: &str,
        start: &str,
        end: &str,
        status: EntryStatus,
        all_day: bool,
        task_id: Option<&str>,
    ) -> Entry {
        Entry {
            id: id.to_owned(),
            title: title.to_owned(),
            start: start.to_owned(),
            end: end.to_owned(),
            status,
            all_day,
            task_id: task_id.map(str::to_owned),
            ..Entry::default()
        }
    }

    fn row(index: usize) -> TodayRow {
        TodayRow::new(
            TodayTarget::Task {
                id: format!("task-{index}"),
            },
            "To do".into(),
            format!("Task {index}"),
            TodayStatus::Open,
        )
    }

    #[test]
    fn agenda_rows_filter_cancelled_deduplicate_scheduled_tasks_and_sort_by_day_order() {
        let mut data = AgendaData::default();
        data.entries = vec![
            entry(
                "ent-late",
                "Late",
                "2026-10-08T14:00",
                "2026-10-08T15:00",
                EntryStatus::Planned,
                false,
                None,
            ),
            entry(
                "ent-cancelled",
                "Cancelled",
                "2026-10-08T08:00",
                "2026-10-08T09:00",
                EntryStatus::Cancelled,
                false,
                None,
            ),
            entry(
                "ent-allday",
                "All day",
                "2026-10-08T00:00",
                "2026-10-09T00:00",
                EntryStatus::Done,
                true,
                None,
            ),
            entry(
                "ent-early",
                "Early",
                "2026-10-08T09:00",
                "2026-10-08T10:00",
                EntryStatus::Planned,
                false,
                Some("task-scheduled"),
            ),
        ];
        data.tasks = vec![Task {
            id: "task-scheduled".into(),
            title: "Attached task".into(),
            status: TaskStatus::Todo,
            ..Task::default()
        }];

        let model = TodaySchedule::from_agenda(&data, at(8, 0));
        let ids: Vec<&str> = model
            .rows
            .iter()
            .map(|row| row.target.source_id())
            .collect();
        assert_eq!(ids, ["ent-allday", "ent-early", "ent-late"]);
        assert!(model.rows[0].is_done());
        assert_eq!(model.rows[0].time_label, tr("ui.today_schedule.all_day"));
        assert_eq!(model.rows[1].time_label, "09:00–10:00");
    }

    #[test]
    fn task_rows_match_started_todos_and_hide_future_logical_windows() {
        let mut data = AgendaData::default();
        data.tasks = vec![
            Task {
                id: "task-today-due".into(),
                title: "Due today".into(),
                due: Some("2026-10-08".into()),
                status: TaskStatus::Todo,
                ..Task::default()
            },
            Task {
                id: "task-today-planned".into(),
                title: "Planned today".into(),
                planned_for: Some("2026-10-08".into()),
                status: TaskStatus::Todo,
                ..Task::default()
            },
            Task {
                id: "task-undated".into(),
                title: "Unscheduled backlog".into(),
                status: TaskStatus::Todo,
                ..Task::default()
            },
            Task {
                id: "task-future-due".into(),
                title: "Due tomorrow".into(),
                due: Some("2026-10-09".into()),
                start: Some("2026-10-09T00:00".into()),
                status: TaskStatus::Todo,
                ..Task::default()
            },
            Task {
                id: "task-future-planned".into(),
                title: "Planned tomorrow".into(),
                planned_for: Some("2026-10-09".into()),
                start: Some("2026-10-09T00:00".into()),
                status: TaskStatus::Todo,
                ..Task::default()
            },
            Task {
                id: "task-doing-undated".into(),
                title: "Undated in progress".into(),
                status: TaskStatus::Doing,
                ..Task::default()
            },
        ];

        let model = TodaySchedule::from_agenda(&data, at(8, 0));
        let ids: Vec<&str> = model
            .rows
            .iter()
            .map(|row| row.target.source_id())
            .collect();
        assert_eq!(
            ids,
            [
                "task-today-due",
                "task-today-planned",
                "task-doing-undated",
                "task-undated"
            ]
        );
        assert!(model.rows.iter().all(|row| {
            !matches!(
                row.target.source_id(),
                "task-future-due" | "task-future-planned"
            )
        }));
    }

    #[test]
    fn layout_clamps_scroll_and_exposes_only_visible_target_hits() {
        let rows: Vec<TodayRow> = (0..8).map(row).collect();
        let area = Rect::new(20.0, 30.0, 280.0, 190.0);
        let top = layout(area, -20.0, &rows);
        assert_eq!(top.scroll, 0.0);
        assert_eq!(top.row_hits[0].id, "task:task-0");
        assert_eq!(
            top.hit_row(
                top.row_hits[0].rect.left + 2.0,
                top.row_hits[0].rect.top + 2.0
            )
            .unwrap()
            .index,
            0
        );
        assert_eq!(
            top.hit(
                top.row_hits[0].rect.left + 2.0,
                top.row_hits[0].rect.top + 2.0
            ),
            Some(TodayTarget::Task {
                id: "task-0".into()
            })
        );

        let bottom = layout(area, 10_000.0, &rows);
        assert_eq!(bottom.scroll, bottom.max_scroll);
        assert!(bottom
            .row_hits
            .iter()
            .all(|hit| hit.rect.top >= bottom.viewport.top));
        assert!(bottom
            .row_hits
            .iter()
            .all(|hit| hit.rect.bottom <= bottom.viewport.bottom));
        assert!(bottom.max_scroll > 0.0);
    }

    #[test]
    fn layout_has_an_empty_default_for_panel_state() {
        let layout = TodayLayout::default();
        assert_eq!(layout.list, Rect::default());
        assert!(layout.row_hits.is_empty());
        assert_eq!(layout.max_scroll, 0.0);
    }

    #[test]
    fn virtual_recurrence_target_preserves_slot_lookup_key() {
        let target = TodayTarget::RoutineOccurrence {
            routine_id: "rtn-morning".into(),
            key: "rtn-morning@2026-10-08".into(),
        };
        assert_eq!(target.source_id(), "rtn-morning");
        assert_eq!(target.agenda_key(), Some("rtn-morning@2026-10-08"));
    }

    #[test]
    fn daily_life_slot_does_not_claim_completion_tracking() {
        let mut data = AgendaData::default();
        data.entries.push(Entry {
            id: "ent-walk".into(),
            title: "Walk".into(),
            schedule_type: ScheduleType::DailyLife,
            start: "2026-10-08T07:00".into(),
            end: "2026-10-08T07:30".into(),
            status: EntryStatus::Done,
            ..Entry::default()
        });
        let model = TodaySchedule::from_agenda(&data, at(8, 0));
        assert_eq!(model.rows[0].status, TodayStatus::NotTracked);
    }
}
