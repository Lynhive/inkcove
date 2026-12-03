//! 日程待办的颜色语言。
//!
//! - 种类只用色相区分：日程蓝、任务靛、重复绿、愿望琥珀、目标紫；
//! - 状态只用形态区分：已执行变淡带勾、未执行加删除线、待确认琥珀描边、正在进行加粗描边。

use super::*;

#[derive(Debug, Clone, Copy)]
pub struct Colors {
    pub entry: u32,
    pub task: u32,
    pub routine: u32,
    pub wish: u32,
    pub goal: u32,
    pub countdown: u32,
    pub success: u32,
    pub warning: u32,
    pub danger: u32,
    pub muted: u32,
    pub now: u32,
}

pub fn colors(p: &Palette) -> Colors {
    let mut colors = if theme::is_dark(p) {
        Colors {
            entry: 0x60A5FA,
            task: 0x818CF8,
            routine: 0x34D399,
            wish: 0xFBBF24,
            goal: 0xA78BFA,
            countdown: 0x22D3EE,
            success: 0x4ADE80,
            warning: 0xFBBF24,
            danger: 0xF87171,
            muted: 0x94A3B8,
            now: 0xF87171,
        }
    } else {
        Colors {
            entry: 0x2563EB,
            task: 0x4F46E5,
            routine: 0x059669,
            wish: 0xD97706,
            goal: 0x7C3AED,
            countdown: 0x0891B2,
            success: 0x16A34A,
            warning: 0xD97706,
            danger: 0xDC2626,
            muted: 0x64748B,
            now: 0xEF4444,
        }
    };
    colors.entry = crate::ui::settings_values::color("schedule.entryColor", colors.entry);
    colors.task = crate::ui::settings_values::color("schedule.taskColor", colors.task);
    colors.routine = crate::ui::settings_values::color("schedule.routineColor", colors.routine);
    colors.wish = crate::ui::settings_values::color("schedule.wishColor", colors.wish);
    colors.goal = crate::ui::settings_values::color("schedule.goalColor", colors.goal);
    colors.success = crate::ui::settings_values::color("schedule.successColor", colors.success);
    colors.warning = crate::ui::settings_values::color("schedule.warningColor", colors.warning);
    colors.danger = crate::ui::settings_values::color("schedule.dangerColor", colors.danger);
    colors.muted = crate::ui::settings_values::color("schedule.mutedColor", colors.muted);
    colors.now = crate::ui::settings_values::color("schedule.nowColor", colors.now);
    colors
}

pub fn parse_color(value: &str) -> Option<u32> {
    let hex = value.trim().trim_start_matches('#');
    if hex.len() != 6 {
        return None;
    }
    mochi_core::color::parse_hex_rgb6(hex)
}

pub fn kind_color(c: &Colors, kind: Kind) -> u32 {
    match kind {
        Kind::Wish => c.wish,
        Kind::Goal => c.goal,
        Kind::Task => c.task,
        Kind::Entry => c.entry,
        Kind::Routine => c.routine,
        Kind::Project => c.muted,
        Kind::Countdown => c.countdown,
    }
}

pub fn kind_icon(kind: Kind) -> Icon {
    match kind {
        Kind::Wish => Icon::SPARKLES,
        Kind::Goal => Icon::TARGET,
        Kind::Task => Icon::LIST_TODO,
        Kind::Entry => Icon::CALENDAR_DAYS,
        Kind::Routine => Icon::REPEAT,
        Kind::Project => Icon::FOLDER_KANBAN,
        Kind::Countdown => Icon::TIMER,
    }
}

/// 时间块的底色：自定义颜色 > 项目颜色 > 按来源（任务 / 重复 / 独立日程）。
pub fn slot_color(data: &AgendaData, slot: &query::Slot, c: &Colors) -> u32 {
    if let Some(color) = slot.color.as_deref().and_then(parse_color) {
        return color;
    }
    if let Some(color) = slot
        .project_id
        .as_deref()
        .and_then(|id| data.project(id))
        .and_then(|p| p.color.as_deref())
        .and_then(parse_color)
    {
        return color;
    }
    if slot.routine_id.is_some() {
        c.routine
    } else if slot.task_id.is_some() {
        c.task
    } else {
        c.entry
    }
}

pub fn entry_status_color(c: &Colors, status: EntryStatus) -> u32 {
    match status {
        EntryStatus::Planned => c.entry,
        EntryStatus::Done => c.success,
        EntryStatus::Skipped => c.danger,
        EntryStatus::Cancelled => c.muted,
    }
}

pub fn priority_color(c: &Colors, priority: Priority) -> Option<u32> {
    match priority {
        Priority::Urgent => Some(c.danger),
        Priority::High => Some(c.warning),
        _ => None,
    }
}

/// 事项时间和排期使用明确文案，避免把日程块的结束当作逻辑截止。
pub fn task_meta(
    data: &AgendaData,
    task: &core::Task,
    now: NaiveDateTime,
) -> Vec<(String, Option<u32>)> {
    let facts = query::task_facts(data, task, now);
    let mut out = Vec::new();
    if let Some(schedule) = query::task_display_schedule(data, task, now) {
        out.push((scheduled_time_label(schedule, now), None));
    }
    if let Some(due) = task.due.as_deref() {
        out.push((
            msg(
                "ui.agenda.experience.timing.due",
                &[("date", at::due_label(due, now.date()))],
            ),
            None,
        ));
    } else if let Some(planned) = task.planned_for.as_deref().and_then(at::parse_date) {
        out.push((
            msg(
                "ui.agenda.experience.timing.planned",
                &[("date", at::relative_date_label(planned, now.date()))],
            ),
            None,
        ));
    }
    if let Some(start) = task.start.as_deref() {
        out.push((
            msg(
                "ui.agenda.experience.timing.start",
                &[("date", at::due_label(start, now.date()))],
            ),
            None,
        ));
    }
    if !task.status.is_open() {
        out.push((task.status.label().to_owned(), None));
    }
    if matches!(task.priority, Priority::High | Priority::Urgent) {
        out.push((task.priority.label().to_owned(), None));
    }
    if let Some(minutes) = task.estimate_minutes {
        out.push((
            msg(
                "ui.agenda.meta.estimated",
                &[("duration", at::duration_short(minutes as i64))],
            ),
            None,
        ));
    }
    if facts.scheduled {
        out.push((
            msg(
                "ui.agenda.meta.scheduled",
                &[
                    ("count", facts.block_count.to_string()),
                    ("duration", at::duration_short(facts.planned_minutes)),
                ],
            ),
            None,
        ));
    }
    if facts.done_minutes > 0 {
        out.push((
            msg(
                "ui.agenda.meta.invested",
                &[("duration", at::duration_short(facts.done_minutes))],
            ),
            None,
        ));
    }
    if facts.steps_total > 0 {
        out.push((
            msg(
                "ui.agenda.meta.steps",
                &[
                    ("done", facts.steps_done.to_string()),
                    ("total", facts.steps_total.to_string()),
                ],
            ),
            None,
        ));
    }
    if task.status == TaskStatus::Doing {
        out.push((task.status.label().to_owned(), None));
    }
    out
}

/// 紧凑列表优先展示实际排期；未排期时展示逻辑截止，其次展示计划意向日。
pub fn task_time_label(data: &AgendaData, task: &core::Task, now: NaiveDateTime) -> Option<String> {
    if let Some(schedule) = query::task_display_schedule(data, task, now) {
        return Some(scheduled_time_label(schedule, now));
    }
    if let Some(due) = task.due.as_deref() {
        return Some(msg(
            "ui.agenda.experience.timing.due",
            &[("date", at::due_label(due, now.date()))],
        ));
    }
    task.planned_for
        .as_deref()
        .and_then(at::parse_date)
        .map(|planned| {
            msg(
                "ui.agenda.experience.timing.planned",
                &[("date", at::relative_date_label(planned, now.date()))],
            )
        })
}

fn scheduled_time_label(schedule: query::TaskSchedule, now: NaiveDateTime) -> String {
    let start = at::due_label(&at::stamp(schedule.start), now.date());
    let end = if schedule.start.date() == schedule.end.date() {
        at::hm(schedule.end.time())
    } else {
        at::due_label(&at::stamp(schedule.end), now.date())
    };
    msg(
        "ui.agenda.experience.timing.scheduled_range",
        &[("start", start), ("end", end)],
    )
}

/// 已处理结果具有独立标记，不能显示成仍可勾选的空待办。
pub fn task_marker(list: &mut DrawList, r: Rect, status: TaskStatus, c: &Colors, p: &Palette) {
    match status {
        TaskStatus::Failed | TaskStatus::Cancelled => {
            let color = if status == TaskStatus::Failed {
                c.danger
            } else {
                p.muted
            };
            let size = r.width().min(r.height()).min(16.0);
            let mark = Rect::from_size(
                r.left + (r.width() - size) / 2.0,
                r.top + (r.height() - size) / 2.0,
                size,
                size,
            );
            list.rounded_border(mark, size / 2.0, color);
            list.icon_centered(
                mark,
                if status == TaskStatus::Failed {
                    Icon::X
                } else {
                    Icon::MINUS
                },
                size - 5.0,
                color,
            );
        }
        _ => check_circle(
            list,
            r,
            status == TaskStatus::Done,
            if status == TaskStatus::Done {
                c.success
            } else {
                p.muted
            },
            p,
        ),
    }
}

/// 小胶囊，返回占用的宽度（含右侧间距）。
pub fn badge(list: &mut DrawList, x: f32, y: f32, label: &str, color: u32, p: &Palette) -> f32 {
    let w = text::measure(label, TextStyle::Tiny) + 12.0;
    let r = Rect::new(x, y, x + w, y + 18.0);
    list.rounded_rect(r, 9.0, theme::mix(color, p.surface, 0.16));
    list.text_aligned(r, label, TextStyle::Tiny, color, Align::Center);
    w + 6.0
}

/// 圆形勾选框。
pub fn check_circle(list: &mut DrawList, r: Rect, checked: bool, color: u32, p: &Palette) {
    let size = r.width().min(r.height()).min(16.0);
    let c = Rect::from_size(
        r.left + (r.width() - size) / 2.0,
        r.top + (r.height() - size) / 2.0,
        size,
        size,
    );
    if checked {
        list.rounded_rect(c, size / 2.0, color);
        list.icon_centered(c, Icon::CHECK, size - 5.0, p.background);
    } else {
        list.rounded_border(c, size / 2.0, color);
    }
}

/// Draw a quiet clock marker for schedules that use time without tracking completion.
/// Returns the first x coordinate available for adjacent content.
pub fn daily_life_marker(list: &mut DrawList, rect: Rect, p: &Palette) -> f32 {
    let icon = Rect::new(rect.left, rect.top, rect.left + 12.0, rect.bottom);
    list.icon_centered(icon, Icon::CLOCK, 10.0, p.muted);
    let label = tr("ui.agenda.kind.daily_life");
    let width = text::measure(label, TextStyle::Tiny);
    let label_rect = Rect::new(
        rect.left + 14.0,
        rect.top,
        rect.left + 14.0 + width,
        rect.bottom,
    );
    list.text_aligned(label_rect, label, TextStyle::Tiny, p.muted, Align::Leading);
    label_rect.right + 6.0
}

/// 细进度条。
pub fn progress_bar(list: &mut DrawList, r: Rect, ratio: f32, color: u32, p: &Palette) {
    list.rounded_rect(r, r.height() / 2.0, p.surface_muted);
    let w = r.width() * ratio.clamp(0.0, 1.0);
    if w > 0.5 {
        list.rounded_rect(
            Rect::new(r.left, r.top, r.left + w, r.bottom),
            r.height() / 2.0,
            color,
        );
    }
}
