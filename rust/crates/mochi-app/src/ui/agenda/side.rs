//! 日程待办的左侧栏：此刻卡片、视图导航（带计数与待确认角标）、迷你月历。

use super::visual;
use super::*;
use crate::ui::interaction::HitList;

#[derive(Debug, Clone, PartialEq)]
pub enum SideHit {
    View(View),
    Day(NaiveDate),
    MonthPrev,
    MonthNext,
    New,
    Open(String),
}

#[derive(Debug, Clone, Default)]
pub struct SideLayout {
    pub entries: Vec<(Rect, SideHit)>,
}

impl SideLayout {
    fn push(&mut self, r: Rect, hit: SideHit) {
        self.entries.push((r, hit));
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<SideHit> {
        HitList::new(&self.entries)
            .last_at(x, y)
            .map(|(_, h)| h.clone())
    }
}

/// 每个视图旁边显示的数字：`(数量, 是否需要提醒)`。
fn count(
    data: &AgendaData,
    view: View,
    now: NaiveDateTime,
    completed_only: bool,
) -> Option<(usize, bool)> {
    let n = match view {
        View::Day => query::day_slots(data, now.date(), now)
            .iter()
            .filter(|s| s.status != EntryStatus::Cancelled)
            .count(),
        View::Confirm => {
            return Some((query::confirm_queue(data, now).len(), true)).filter(|(n, _)| *n > 0)
        }
        View::Countdowns => data
            .countdowns
            .iter()
            .filter(|c| core::countdown::is_live(c))
            .count(),
        View::Todos => {
            let open: Vec<&core::Task> = data
                .tasks
                .iter()
                .filter(|t| query::is_visible_task(t) && t.status.is_open())
                .collect();
            let overdue = open.iter().filter(|t| query::is_overdue(t, now)).count();
            if overdue > 0 {
                return Some((overdue, true));
            }
            open.len()
        }
        View::Goals | View::Wishes => {
            let (open, completed) = super::completion_counts(data, view);
            if completed_only {
                completed
            } else {
                open
            }
        }
        View::Routines => data
            .routines
            .iter()
            .filter(|r| {
                r.deleted_at.is_none()
                    && r.archived_at.is_none()
                    && r.status == core::RoutineStatus::Active
            })
            .count(),
        View::Projects => data
            .projects
            .iter()
            .filter(|p| p.deleted_at.is_none() && p.archived_at.is_none())
            .count(),
        View::Trash => query::trash(data).len(),
        _ => 0,
    };
    (n > 0).then_some((n, false))
}

pub fn paint(list: &mut DrawList, area: Rect, st: &State, p: &Palette) -> SideLayout {
    let mut lay = SideLayout::default();
    let c = visual::colors(p);
    let left = area.left + 12.0;
    let right = area.right - 12.0;
    let mut y = area.top + 12.0;
    let show_title = crate::ui::settings_values::boolean("sidebar.top.agendaTitle", true);
    let show_new =
        !st.is_read_only() && crate::ui::settings_values::boolean("sidebar.top.agendaNew", true);
    if show_title || show_new {
        if show_title {
            let title_right = if show_new { right - 30.0 } else { right };
            list.text_aligned(
                Rect::new(left + 4.0, y, title_right, y + 26.0),
                tr("ui.agenda.title"),
                TextStyle::Label,
                p.foreground,
                Align::Leading,
            );
        }
        if show_new {
            let plus = Rect::new(right - 26.0, y, right, y + 26.0);
            list.rounded_border(plus, 6.0, p.border);
            list.icon_centered(plus, Icon::PLUS, 13.0, p.foreground);
            lay.push(plus, SideHit::New);
        }
        y += 36.0;
    }

    let Some(data) = st.data.as_ref() else {
        list.text(
            Rect::new(left, y, right, y + 20.0),
            tr("ui.agenda.loading"),
            TextStyle::Small,
            p.muted,
        );
        return lay;
    };

    // 此刻：正在进行 / 下一个。
    let show_now = crate::ui::settings_values::boolean("sidebar.top.agendaNow", true);
    let (current, next) = query::now_and_next(data, st.now);
    if show_now {
        let overdue_count = data
            .tasks
            .iter()
            .filter(|t| {
                query::is_visible_task(t) && t.status.is_open() && query::is_overdue(t, st.now)
            })
            .count();
        // 按实际字号的行高计算卡片高度，避免大字号下发生行重叠。
        let line = TextStyle::Tiny.line_height();
        let title_line = TextStyle::Small.line_height();
        let pad = 10.0;
        let current_h = title_line + 10.0 + line;
        let next_h = match (&current, &next) {
            // 正在进行时，“下一个”需要两行：标题与倒计时。
            (Some(_), Some(_)) => 6.0 + line * 2.0,
            // 没有进行中的日程时，首行已写明倒计时，“下一个”只需标题一行。
            (None, Some(_)) => line,
            (None, None) => line,
            (Some(_), None) => 0.0,
        };
        let overdue_h = if overdue_count > 0 { 9.0 + line } else { 0.0 };
        let card_h =
            pad * 2.0 + if current.is_some() { current_h } else { line } + next_h + overdue_h;
        let card = Rect::new(left, y, right, y + card_h);
        list.rounded_surface(card, 10.0, theme::mix(p.surface_muted, p.background, 0.4));
        list.rounded_border(card, 10.0, p.border);
        let inner_l = card.left + 12.0;
        let inner_r = card.right - 10.0;
        let mut cy = card.top + pad;
        match &current {
            Some(slot) => {
                let color = visual::slot_color(data, slot, &c);
                let dot_top = cy + (title_line - 8.0) / 2.0;
                list.rounded_rect(
                    Rect::new(inner_l, dot_top, inner_l + 8.0, dot_top + 8.0),
                    4.0,
                    color,
                );
                list.text_aligned(
                    Rect::new(inner_l + 14.0, cy, inner_r, cy + title_line),
                    text::ellipsize(&slot.title, TextStyle::Small, inner_r - inner_l - 14.0),
                    TextStyle::Small,
                    p.foreground,
                    Align::Leading,
                );
                cy += title_line;
                let total = slot.minutes().max(1);
                let passed = at::minutes_between(slot.start, st.now).clamp(0, total);
                visual::progress_bar(
                    list,
                    Rect::new(inner_l, cy + 3.0, inner_r, cy + 7.0),
                    passed as f32 / total as f32,
                    color,
                    p,
                );
                cy += 10.0;
                list.text(
                    Rect::new(inner_l, cy, inner_r, cy + line),
                    msg(
                        "ui.agenda.side.now.remaining",
                        &[("duration", at::duration_label(total - passed))],
                    ),
                    TextStyle::Tiny,
                    p.muted,
                );
                lay.push(
                    Rect::new(card.left, card.top, card.right, cy + line),
                    SideHit::Open(slot.key.clone()),
                );
                cy += line;
            }
            None => {
                let headline = match &next {
                    Some(slot) => msg(
                        "ui.agenda.side.next.in",
                        &[(
                            "duration",
                            at::duration_label(at::minutes_between(st.now, slot.start)),
                        )],
                    ),
                    None => tr("ui.agenda.side.now.empty").to_owned(),
                };
                list.text(
                    Rect::new(inner_l, cy, inner_r, cy + line),
                    text::ellipsize(&headline, TextStyle::Tiny, inner_r - inner_l),
                    TextStyle::Tiny,
                    if next.is_some() {
                        p.foreground
                    } else {
                        p.muted
                    },
                );
                cy += line;
            }
        }
        match &next {
            Some(slot) => {
                if current.is_some() {
                    cy += 6.0;
                }
                let label = msg(
                    "ui.agenda.side.next.title",
                    &[
                        ("time", at::hm(slot.start.time())),
                        ("title", slot.title.clone()),
                    ],
                );
                list.text(
                    Rect::new(inner_l, cy, inner_r, cy + line),
                    text::ellipsize(&label, TextStyle::Tiny, inner_r - inner_l),
                    TextStyle::Tiny,
                    if current.is_some() {
                        p.foreground
                    } else {
                        p.muted
                    },
                );
                let mut bottom = cy + line;
                if current.is_some() {
                    let wait = at::minutes_between(st.now, slot.start);
                    list.text(
                        Rect::new(inner_l, bottom, inner_r, bottom + line),
                        msg(
                            "ui.agenda.side.next.starts_in",
                            &[("duration", at::duration_label(wait))],
                        ),
                        TextStyle::Tiny,
                        p.muted,
                    );
                    bottom += line;
                }
                // 没有进行中的日程时，倒计时首行也属于“下一个”，一并可点。
                let hit_top = if current.is_some() { cy } else { card.top };
                lay.push(
                    Rect::new(card.left, hit_top, card.right, bottom),
                    SideHit::Open(slot.key.clone()),
                );
            }
            None if current.is_none() => {
                list.text(
                    Rect::new(inner_l, cy, inner_r, cy + line),
                    tr("ui.agenda.side.today.empty"),
                    TextStyle::Tiny,
                    p.muted,
                );
            }
            None => {}
        }
        if overdue_count > 0 {
            let oy = card.bottom - pad - line - 4.0;
            list.hline(
                inner_l,
                inner_r,
                oy,
                theme::mix(c.danger, p.background, 0.3),
            );
            list.text(
                Rect::new(inner_l, oy + 4.0, inner_r, oy + 4.0 + line),
                msg(
                    "ui.agenda.side.overdue",
                    &[("count", overdue_count.to_string())],
                ),
                TextStyle::Tiny,
                c.danger,
            );
            lay.push(
                Rect::new(card.left, oy, card.right, card.bottom),
                SideHit::View(View::Todos),
            );
        }
        y = card.bottom + 14.0;
    }

    let groups: [(&str, &[View], &str); 3] = [
        (
            "ui.agenda.side.group.schedule",
            &[
                View::Day,
                View::WeekPlan,
                View::Month,
                View::Confirm,
                View::Countdowns,
            ],
            "sidebar.top.agendaSchedule",
        ),
        (
            "ui.agenda.side.group.items",
            &[
                View::Todos,
                View::Goals,
                View::Wishes,
                View::Routines,
                View::Projects,
            ],
            "sidebar.top.agendaTasks",
        ),
        (
            "",
            &[View::Trash, View::History],
            "sidebar.top.agendaArchive",
        ),
    ];
    for (title, views, setting) in groups {
        if !crate::ui::settings_values::boolean(setting, true) {
            continue;
        }
        if title.is_empty() {
            list.hline(left + 4.0, right - 4.0, y + 4.0, p.border);
            y += 10.0;
        } else {
            list.text(
                Rect::new(left + 6.0, y, right, y + 18.0),
                tr(title),
                TextStyle::Caption,
                p.muted,
            );
            y += 22.0;
        }
        for view in views {
            let r = Rect::new(left, y, right, y + 32.0);
            let active = st.view == *view && st.query.is_empty();
            if active {
                list.rounded_rect(r, 7.0, p.surface_muted);
            }
            let fg = if active {
                p.foreground
            } else {
                theme::mix(p.foreground, p.muted, 0.35)
            };
            list.icon_centered(
                Rect::new(r.left + 6.0, r.top, r.left + 28.0, r.bottom),
                view.icon(),
                15.0,
                if active { p.accent } else { p.muted },
            );
            list.text_aligned(
                Rect::new(r.left + 34.0, r.top, r.right - 44.0, r.bottom),
                view.label(),
                TextStyle::Small,
                fg,
                Align::Leading,
            );
            if let Some((n, alert)) = count(data, *view, st.now, st.completed_only) {
                let label = n.to_string();
                let w = text::measure(&label, TextStyle::Tiny) + 12.0;
                let br = Rect::new(
                    r.right - 8.0 - w,
                    r.top + 7.0,
                    r.right - 8.0,
                    r.bottom - 7.0,
                );
                if alert {
                    let color = if *view == View::Todos {
                        c.danger
                    } else {
                        c.warning
                    };
                    list.rounded_rect(br, 9.0, color);
                    list.text_aligned(br, label, TextStyle::Tiny, 0xFFFFFF, Align::Center);
                } else {
                    list.text_aligned(br, label, TextStyle::Tiny, p.muted, Align::Center);
                }
            }
            lay.push(r, SideHit::View(*view));
            y += 34.0;
        }
        y += 6.0;
    }

    // 迷你月历：有安排的日子加一个点，点日期直接跳到那天的时间轴。
    let cal_h = 26.0 + 22.0 + 6.0 * 26.0;
    if crate::ui::settings_values::boolean("sidebar.top.agendaCalendar", true)
        && area.bottom - y > cal_h + 40.0
    {
        y += 4.0;
        let month = st.month;
        list.text_aligned(
            Rect::new(left + 6.0, y, right - 60.0, y + 22.0),
            msg(
                "ui.agenda.side.year_month",
                &[
                    ("year", month.year().to_string()),
                    ("month", month.month().to_string()),
                ],
            ),
            TextStyle::Small,
            p.foreground,
            Align::Leading,
        );
        let prev = Rect::new(right - 52.0, y, right - 28.0, y + 22.0);
        let next = Rect::new(right - 24.0, y, right, y + 22.0);
        list.icon_centered(prev, Icon::CHEVRON_LEFT, 12.0, p.muted);
        list.icon_centered(next, Icon::CHEVRON_RIGHT, 12.0, p.muted);
        lay.push(prev, SideHit::MonthPrev);
        lay.push(next, SideHit::MonthNext);
        y += 26.0;
        let col = (right - left) / 7.0;
        for (i, key) in [
            "ui.agenda.weekday.mon_short",
            "ui.agenda.weekday.tue_short",
            "ui.agenda.weekday.wed_short",
            "ui.agenda.weekday.thu_short",
            "ui.agenda.weekday.fri_short",
            "ui.agenda.weekday.sat_short",
            "ui.agenda.weekday.sun_short",
        ]
        .iter()
        .enumerate()
        {
            let r = Rect::new(
                left + i as f32 * col,
                y,
                left + (i + 1) as f32 * col,
                y + 20.0,
            );
            list.text_aligned(r, tr(key), TextStyle::Tiny, p.muted, Align::Center);
        }
        y += 22.0;
        let first = at::week_start(at::month_start(month));
        let summaries = query::range_summary(data, first, at::add_days(first, 41), st.now);
        for (index, sum) in summaries.iter().enumerate().take(42) {
            let date = at::add_days(first, index as i64);
            let row = (index / 7) as f32;
            let cl = (index % 7) as f32;
            let cell = Rect::new(
                left + cl * col,
                y + row * 26.0,
                left + (cl + 1.0) * col,
                y + (row + 1.0) * 26.0,
            );
            let dot = Rect::new(
                cell.left + (col - 22.0) / 2.0,
                cell.top + 1.0,
                cell.left + (col + 22.0) / 2.0,
                cell.top + 23.0,
            );
            let today = date == st.today();
            let chosen = date == st.date && matches!(st.view, View::Day | View::WeekPlan);
            if chosen {
                list.rounded_rect(dot, 11.0, p.selection_background_on(p.background));
                list.rounded_border(dot, 11.0, p.selection_border());
            }
            let fg = if today {
                p.accent_text()
            } else if date.month() == month.month() {
                p.foreground
            } else {
                theme::mix(p.muted, p.background, 0.4)
            };
            list.text_aligned(
                Rect::new(dot.left, dot.top, dot.right, dot.bottom - 3.0),
                date.day().to_string(),
                TextStyle::Tiny,
                fg,
                Align::Center,
            );
            let mark = if sum.needs_confirm > 0 {
                Some(c.warning)
            } else if sum.overdue_tasks > 0 {
                Some(c.danger)
            } else if today {
                Some(p.accent_text())
            } else if sum.slots > 0 || sum.due_tasks > 0 {
                Some(p.muted)
            } else {
                None
            };
            if let Some(color) = mark {
                let cx = (dot.left + dot.right) / 2.0;
                list.rounded_rect(
                    Rect::new(cx - 1.5, dot.bottom - 5.0, cx + 1.5, dot.bottom - 2.0),
                    1.5,
                    color,
                );
            }
            lay.push(cell, SideHit::Day(date));
        }
    }
    lay
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agenda_sidebar_sections_can_be_hidden_without_stale_hits() {
        use mochi_core::app_settings::{self, AppSettings, SettingValue};

        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                crate::ui::settings_values::reset();
            }
        }

        let _reset = Reset;
        let fixture = crate::test_support::SettingsFixture::new();
        let settings = AppSettings::new(fixture.service());
        for key in [
            "sidebar.top.agendaTitle",
            "sidebar.top.agendaNew",
            "sidebar.top.agendaNow",
            "sidebar.top.agendaSchedule",
            "sidebar.top.agendaTasks",
            "sidebar.top.agendaArchive",
            "sidebar.top.agendaCalendar",
        ] {
            settings.write(
                app_settings::descriptor(key).unwrap(),
                &SettingValue::Bool(false),
            );
        }
        crate::ui::settings_values::load(&settings);

        let mut state = State::default();
        state.data = Some(Default::default());
        let area = Rect::new(0.0, 0.0, 280.0, 800.0);
        let palette = crate::ui::theme::tokens().palette(false);
        let mut draw = DrawList::new();
        let layout = paint(&mut draw, area, &state, palette);
        assert!(layout.entries.is_empty());
        assert_eq!(layout.hit(20.0, 20.0), None);
    }
}
