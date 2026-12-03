use super::*;
use crate::ui::draw::DrawCmd;

fn render_agenda(
    date: NaiveDate,
    now: NaiveDateTime,
    data: &AgendaData,
    area: Rect,
    week: bool,
    scroll: f32,
    selected: Option<&str>,
) -> (DrawList, Layout) {
    let mut state = State::default();
    state.view = View::Day;
    state.date = date;
    state.now = now;
    state.week = week;
    state.scroll = scroll;
    state.scroll_to_now = false;
    state.selected = selected.map(str::to_owned);
    let mut list = DrawList::default();
    let mut layout = Layout::default();
    paint(
        &mut list,
        area,
        &state,
        data,
        &mut layout,
        true,
        &theme::configured_palette(false),
    );
    (list, layout)
}

fn render_day_at(date: NaiveDate, now: NaiveDateTime, data: &AgendaData) -> (DrawList, Layout) {
    render_day_with_selection(date, now, data, None)
}

fn render_day_with_selection(
    date: NaiveDate,
    now: NaiveDateTime,
    data: &AgendaData,
    selected: Option<&str>,
) -> (DrawList, Layout) {
    render_agenda(
        date,
        now,
        data,
        Rect::new(0.0, 0.0, 900.0, 820.0),
        false,
        0.0,
        selected,
    )
}

fn render_day(date: NaiveDate, data: &AgendaData) -> (DrawList, Layout) {
    let now = date.and_hms_opt(12, 0, 0).expect("fixed test time");
    render_day_at(date, now, data)
}

fn slot_rects(layout: &Layout, key: &str) -> Vec<Rect> {
    layout
        .entries
        .iter()
        .filter_map(|(rect, hit)| (hit == &Hit::Slot(key.to_owned())).then_some(*rect))
        .collect()
}

fn timed_entry(id: &str, title: &str, start: &str, end: &str) -> core::Entry {
    core::Entry {
        id: id.to_owned(),
        title: title.to_owned(),
        start: start.to_owned(),
        end: end.to_owned(),
        status: EntryStatus::Planned,
        ..core::Entry::default()
    }
}

#[test]
fn now_marker_keeps_its_dot_and_line_without_a_numeric_time_label() {
    let date = NaiveDate::from_ymd_opt(2026, 10, 8).expect("fixed test date");
    let now = date.and_hms_opt(12, 34, 0).expect("fixed test time");
    let (list, _) = render_day_at(date, now, &AgendaData::default());
    let labels: Vec<&str> = list
        .cmds()
        .iter()
        .filter_map(|cmd| match cmd {
            DrawCmd::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    let now_color = visual::colors(&theme::configured_palette(false)).now;
    let has_line = list.cmds().iter().any(|cmd| {
        matches!(cmd, DrawCmd::Rect { rect, color }
                if *color == now_color && (rect.bottom - rect.top - 2.0).abs() < 0.01)
    });
    let has_dot = list.cmds().iter().any(|cmd| {
        matches!(cmd, DrawCmd::RoundedRect { rect, color, .. }
                if *color == now_color && (rect.right - rect.left - 8.0).abs() < 0.01)
    });

    assert!(!labels.contains(&"12:34"));
    assert!(has_line);
    assert!(has_dot);
}

#[test]
fn daily_life_timed_slot_keeps_time_and_open_hit_without_completion_marks() {
    let date = NaiveDate::from_ymd_opt(2026, 10, 8).expect("fixed test date");
    let data = AgendaData {
        entries: vec![core::Entry {
            id: "sleep".to_owned(),
            title: "睡觉".to_owned(),
            schedule_type: core::ScheduleType::DailyLife,
            start: "2026-10-08T09:00".to_owned(),
            end: "2026-10-08T10:00".to_owned(),
            status: EntryStatus::Done,
            ..core::Entry::default()
        }],
        ..AgendaData::default()
    };
    let (list, layout) = render_day(date, &data);
    let labels: Vec<&str> = list
        .cmds()
        .iter()
        .filter_map(|cmd| match cmd {
            DrawCmd::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    let icons: Vec<Icon> = list
        .cmds()
        .iter()
        .filter_map(|cmd| match cmd {
            DrawCmd::Icon { icon, .. } => Some(*icon),
            _ => None,
        })
        .collect();

    assert!(labels.contains(&"日常作息"));
    assert!(labels.iter().any(|label| label.contains("睡觉")));
    assert!(icons.contains(&Icon::CLOCK));
    assert!(!icons.contains(&Icon::CHECK));
    assert!(layout
        .entries
        .iter()
        .any(|(_, hit)| hit == &Hit::Slot("sleep".to_owned())));
    assert!(!layout.entries.iter().any(|(_, hit)| {
        matches!(hit, Hit::SlotConfirm(key, _) | Hit::Check(key) if key == "sleep")
    }));
    assert!(layout
        .entries
        .iter()
        .any(|(_, hit)| hit == &Hit::SlotResize("sleep".to_owned())));
}

#[test]
fn standard_done_slot_keeps_its_completion_indicator() {
    let date = NaiveDate::from_ymd_opt(2026, 10, 8).expect("fixed test date");
    let data = AgendaData {
        entries: vec![core::Entry {
            id: "walk".to_owned(),
            title: "晨间散步".to_owned(),
            start: "2026-10-08T09:00".to_owned(),
            end: "2026-10-08T10:00".to_owned(),
            status: EntryStatus::Done,
            ..core::Entry::default()
        }],
        ..AgendaData::default()
    };
    let (list, _) = render_day(date, &data);
    let icons: Vec<Icon> = list
        .cmds()
        .iter()
        .filter_map(|cmd| match cmd {
            DrawCmd::Icon { icon, .. } => Some(*icon),
            _ => None,
        })
        .collect();

    assert!(icons.contains(&Icon::CHECK));
}

#[test]
fn cancelled_slot_is_hidden_unless_selected_then_labeled_clearly() {
    let date = NaiveDate::from_ymd_opt(2026, 10, 8).expect("fixed test date");
    let now = date.and_hms_opt(12, 0, 0).expect("fixed test time");
    let data = AgendaData {
        entries: vec![core::Entry {
            id: "cancelled".to_owned(),
            title: "取消的安排".to_owned(),
            start: "2026-10-08T09:00".to_owned(),
            end: "2026-10-08T10:00".to_owned(),
            status: EntryStatus::Cancelled,
            ..core::Entry::default()
        }],
        ..AgendaData::default()
    };

    let (unselected_list, unselected_layout) = render_day_at(date, now, &data);
    assert!(!unselected_layout
        .entries
        .iter()
        .any(|(_, hit)| hit == &Hit::Slot("cancelled".to_owned())));
    assert!(!unselected_list.cmds().iter().any(|cmd| {
        matches!(cmd, DrawCmd::Text { text, .. } if text.contains("取消的安排"))
    }));

    let (selected_list, selected_layout) =
        render_day_with_selection(date, now, &data, Some("cancelled"));
    assert!(selected_layout
        .entries
        .iter()
        .any(|(_, hit)| hit == &Hit::Slot("cancelled".to_owned())));
    assert!(selected_list.cmds().iter().any(|cmd| {
        matches!(cmd, DrawCmd::Text { text, .. } if text.contains("（已取消）"))
    }));
}

#[test]
fn twenty_seven_hour_slot_and_short_neighbors_get_distinct_display_lanes() {
    let date = NaiveDate::from_ymd_opt(2026, 10, 8).expect("fixed start date");
    let next_day = date.succ_opt().expect("fixed next date");
    let data = AgendaData {
        tasks: vec![core::Task {
            id: "short-task".to_owned(),
            title: "短任务".to_owned(),
            status: TaskStatus::Todo,
            ..core::Task::default()
        }],
        entries: vec![
            timed_entry("long", "连续安排", "2026-10-08T00:00", "2026-10-09T03:00"),
            core::Entry {
                task_id: Some("short-task".to_owned()),
                ..timed_entry(
                    "short-task-slot",
                    "ignored task title",
                    "2026-10-08T09:00",
                    "2026-10-08T09:15",
                )
            },
            timed_entry(
                "neighbor",
                "相邻短块",
                "2026-10-08T09:20",
                "2026-10-08T09:35",
            ),
        ],
        ..AgendaData::default()
    };
    let now = date.and_hms_opt(8, 0, 0).expect("fixed test time");
    let (_, layout) = render_agenda(
        date,
        now,
        &data,
        Rect::new(0.0, 0.0, 2800.0, 1500.0),
        true,
        0.0,
        None,
    );
    let geo = layout.geo.as_ref().expect("week timeline geometry");
    let day_column = geo.column(date).expect("start day column");
    let next_column = geo.column(next_day).expect("continuation day column");
    let long_rects = slot_rects(&layout, "long");
    assert_eq!(long_rects.len(), 2);
    let long_start = long_rects
        .iter()
        .find(|rect| rect.left >= day_column.0 && rect.right <= day_column.1)
        .expect("first-day segment");
    let long_end = long_rects
        .iter()
        .find(|rect| rect.left >= next_column.0 && rect.right <= next_column.1)
        .expect("next-day segment");
    assert!(long_start.height() >= 24.0 * geo.hour_h - 4.0);
    assert!(long_end.height() >= 3.0 * geo.hour_h - 4.0);

    let task_rect = slot_rects(&layout, "short-task-slot")
        .first()
        .copied()
        .expect("task segment");
    let neighbor_rect = slot_rects(&layout, "neighbor")
        .first()
        .copied()
        .expect("neighbor segment");
    assert!(task_rect.left >= day_column.0 && task_rect.right <= day_column.1);
    assert!(neighbor_rect.left >= day_column.0 && neighbor_rect.right <= day_column.1);
    assert!(long_start.intersect(&task_rect).is_empty());
    assert!(long_start.intersect(&neighbor_rect).is_empty());
    assert!(task_rect.intersect(&neighbor_rect).is_empty());

    let task_check = Hit::Check("short-task".to_owned());
    let check_rect = layout.rect_of(&task_check).expect("task checkbox hit");
    assert_eq!(
        layout.hit(
            (check_rect.left + check_rect.right) / 2.0,
            (check_rect.top + check_rect.bottom) / 2.0
        ),
        Some(task_check)
    );
}

#[test]
fn pending_short_task_keeps_checkbox_and_confirmation_actions_inside_its_card() {
    let date = NaiveDate::from_ymd_opt(2026, 10, 8).expect("fixed test date");
    let data = AgendaData {
        tasks: vec![core::Task {
            id: "task".to_owned(),
            title: "短任务标题".to_owned(),
            status: TaskStatus::Todo,
            ..core::Task::default()
        }],
        entries: vec![core::Entry {
            task_id: Some("task".to_owned()),
            ..timed_entry(
                "task-slot",
                "ignored task title",
                "2026-10-08T09:00",
                "2026-10-08T09:15",
            )
        }],
        ..AgendaData::default()
    };
    let now = date.and_hms_opt(10, 30, 0).expect("fixed test time");
    let area = Rect::new(0.0, 0.0, 1400.0, 900.0);
    let palette = theme::configured_palette(false);
    let (list, layout) = render_agenda(date, now, &data, area, false, 8.0 * HOUR_H, None);
    let card = layout
        .rect_of(&Hit::Slot("task-slot".to_owned()))
        .expect("task card");
    let check_hit = Hit::Check("task".to_owned());
    let check = layout.rect_of(&check_hit).expect("task checkbox hit");
    let done_hit = Hit::SlotConfirm("task-slot".to_owned(), EntryStatus::Done);
    let skipped_hit = Hit::SlotConfirm("task-slot".to_owned(), EntryStatus::Skipped);
    let done = layout.rect_of(&done_hit).expect("confirm done hit");
    let skipped = layout.rect_of(&skipped_hit).expect("confirm skipped hit");

    for control in [check, done, skipped] {
        assert!(control.left >= card.left && control.right <= card.right);
        assert!(control.top >= card.top && control.bottom <= card.bottom);
    }
    assert_eq!(
        layout.hit(
            (check.left + check.right) / 2.0,
            (check.top + check.bottom) / 2.0
        ),
        Some(check_hit)
    );
    let title = list
        .cmds()
        .iter()
        .find_map(|cmd| match cmd {
            DrawCmd::Text { rect, text, .. } if text.contains("短任务标题") => Some(*rect),
            _ => None,
        })
        .expect("task title");
    assert!(title.right <= done.left);
    assert!(title.intersect(&done).is_empty());
    assert!(title.intersect(&skipped).is_empty());
    assert!(list.cmds().iter().any(|cmd| matches!(
        cmd,
        DrawCmd::Icon {
            icon: Icon::CHECK,
            ..
        }
    )));
    assert!(list
        .cmds()
        .iter()
        .any(|cmd| matches!(cmd, DrawCmd::Icon { icon: Icon::X, .. })));

    let mut wallpaper_list = list;
    crate::ui::background::apply(
        &mut wallpaper_list,
        "fixture:wallpaper",
        (1400, 900),
        area,
        &palette,
    );
    assert!(wallpaper_list.cmds().iter().any(|cmd| matches!(
        cmd,
        DrawCmd::RoundedRectAlpha { rect, alpha, .. }
            if *rect == card && (*alpha - 1.0).abs() < f32::EPSILON
    )));
}

#[test]
fn narrow_week_has_no_invisible_confirmation_hits() {
    let date = NaiveDate::from_ymd_opt(2026, 10, 8).expect("fixed test date");
    let data = AgendaData {
        entries: vec![timed_entry(
            "pending",
            "待确认安排",
            "2026-10-08T09:00",
            "2026-10-08T09:15",
        )],
        ..AgendaData::default()
    };
    let now = date.and_hms_opt(10, 30, 0).expect("fixed test time");
    let (list, layout) = render_agenda(
        date,
        now,
        &data,
        Rect::new(0.0, 0.0, 900.0, 900.0),
        true,
        0.0,
        None,
    );
    let card = layout
        .rect_of(&Hit::Slot("pending".to_owned()))
        .expect("pending slot");
    assert!(card.width() < 176.0);
    assert!(!layout
        .entries
        .iter()
        .any(|(_, hit)| { matches!(hit, Hit::SlotConfirm(key, _) if key == "pending") }));
    assert!(!list.cmds().iter().any(|cmd| matches!(
        cmd,
        DrawCmd::Icon {
            icon: Icon::CHECK | Icon::X,
            ..
        }
    )));
}

#[test]
fn cross_midnight_slot_uses_full_dates_when_wide_and_segment_metadata_when_compact() {
    let date = NaiveDate::from_ymd_opt(2026, 10, 8).expect("fixed start date");
    let next_day = date.succ_opt().expect("fixed next date");
    let data = AgendaData {
        entries: vec![timed_entry(
            "long",
            "连续安排",
            "2026-10-08T00:00",
            "2026-10-09T03:00",
        )],
        ..AgendaData::default()
    };
    let now = date.and_hms_opt(8, 0, 0).expect("fixed test time");
    let (wide, _) = render_agenda(
        date,
        now,
        &data,
        Rect::new(0.0, 0.0, 4000.0, 1500.0),
        true,
        0.0,
        None,
    );
    let wide_labels: Vec<&str> = wide
        .cmds()
        .iter()
        .filter_map(|cmd| match cmd {
            DrawCmd::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(wide_labels
        .iter()
        .any(|label| label.contains("10.08 00:00–10.09 03:00")));

    let (compact, _) = render_agenda(
        date,
        now,
        &data,
        Rect::new(0.0, 0.0, 900.0, 1500.0),
        true,
        0.0,
        None,
    );
    let compact_labels: Vec<&str> = compact
        .cmds()
        .iter()
        .filter_map(|cmd| match cmd {
            DrawCmd::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(!compact_labels
        .iter()
        .any(|label| label.contains("00:00–24:00")));
    assert!(!compact_labels
        .iter()
        .any(|label| label.contains("00:00–03:00")));
    let slot = query::slot_by_key(&data, "long", now).expect("cross-midnight slot");
    assert_eq!(slot_time_label(&slot, date, 90.0), "00:00–24:00");
    assert_eq!(slot_time_label(&slot, next_day, 90.0), "00:00–03:00");
    let (_, start_day_layout) = render_day_at(date, now, &data);
    let end_day_now = date.and_hms_opt(8, 0, 0).expect("fixed test time");
    let (_, end_day_layout) = render_agenda(
        next_day,
        end_day_now,
        &data,
        Rect::new(0.0, 0.0, 900.0, 1500.0),
        false,
        0.0,
        None,
    );
    assert!(!start_day_layout
        .entries
        .iter()
        .any(|(_, hit)| hit == &Hit::SlotResize("long".to_owned())));
    assert!(end_day_layout
        .entries
        .iter()
        .any(|(_, hit)| hit == &Hit::SlotResize("long".to_owned())));
}

#[test]
fn narrow_week_compact_short_task_cards_share_a_lane_without_overlapping() {
    let date = NaiveDate::from_ymd_opt(2026, 10, 8).expect("fixed test date");
    let data = AgendaData {
        tasks: vec![
            core::Task {
                id: "news".to_owned(),
                title: "阅读科技资讯".to_owned(),
                status: TaskStatus::Todo,
                ..core::Task::default()
            },
            core::Task {
                id: "notes".to_owned(),
                title: "整理阅读笔记".to_owned(),
                status: TaskStatus::Todo,
                ..core::Task::default()
            },
        ],
        entries: vec![
            timed_entry("long", "连续安排", "2026-10-08T00:00", "2026-10-09T03:00"),
            core::Entry {
                task_id: Some("news".to_owned()),
                ..timed_entry(
                    "news-slot",
                    "ignored task title",
                    "2026-10-08T09:00",
                    "2026-10-08T09:15",
                )
            },
            core::Entry {
                task_id: Some("notes".to_owned()),
                ..timed_entry(
                    "notes-slot",
                    "ignored task title",
                    "2026-10-08T09:30",
                    "2026-10-08T09:45",
                )
            },
        ],
        ..AgendaData::default()
    };
    let now = date.and_hms_opt(12, 0, 0).expect("fixed test time");
    let (list, layout) = render_agenda(
        date,
        now,
        &data,
        Rect::new(0.0, 0.0, 680.0, 1000.0),
        true,
        0.0,
        None,
    );
    let column = layout
        .geo
        .as_ref()
        .and_then(|geo| geo.column(date))
        .expect("narrow week day column");
    let first = layout
        .rect_of(&Hit::Slot("news-slot".to_owned()))
        .expect("first compact task card");
    let second = layout
        .rect_of(&Hit::Slot("notes-slot".to_owned()))
        .expect("second compact task card");
    assert!(column.1 - column.0 < 140.0);
    assert!(first.width() < 60.0);
    assert!((first.left - second.left).abs() < f32::EPSILON);
    assert!((first.right - second.right).abs() < f32::EPSILON);
    assert!(second.top >= first.bottom);
    assert!(first.intersect(&second).is_empty());
    assert!(layout
        .entries
        .iter()
        .any(|(_, hit)| hit == &Hit::SlotResize("news-slot".to_owned())));
    assert!(layout
        .entries
        .iter()
        .any(|(_, hit)| hit == &Hit::SlotResize("notes-slot".to_owned())));
    assert!(!list.cmds().iter().any(|cmd| matches!(
        cmd,
        DrawCmd::Icon {
            icon: Icon::CHECK | Icon::X,
            ..
        }
    )));

    for (card, task_id, first_char, slot_key) in [
        (first, "news", '阅', "news-slot"),
        (second, "notes", '整', "notes-slot"),
    ] {
        let title_lines: Vec<(Rect, &str)> = list
            .cmds()
            .iter()
            .filter_map(|cmd| match cmd {
                DrawCmd::Text { rect, text, .. }
                    if rect.left >= card.left
                        && rect.right <= card.right
                        && rect.top >= card.top
                        && rect.bottom <= card.bottom =>
                {
                    Some((*rect, text.as_str()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(title_lines.len(), 1);
        let (title_rect, title) = title_lines[0];
        assert_eq!(title.chars().next(), Some(first_char));
        assert!(!title.contains('\n'));
        assert!(title_rect.height() <= card.height());
        assert!(title_rect.left >= card.left && title_rect.right <= card.right);
        assert!(!list.cmds().iter().any(|cmd| matches!(
            cmd,
            DrawCmd::RoundedBorder { rect, .. }
                if *rect != card
                    && rect.width() <= 20.0
                    && rect.height() <= 20.0
                    && rect.left >= card.left
                    && rect.right <= card.right
                    && rect.top >= card.top
                    && rect.bottom <= card.bottom
        )));
        assert!(!layout.entries.iter().any(|(_, hit)| {
            matches!(hit, Hit::Check(id) if id.as_str() == task_id)
                || matches!(hit, Hit::SlotConfirm(key, _) if key.as_str() == slot_key)
        }));
    }
}

#[test]
fn cross_midnight_slot_resizes_only_from_its_actual_ending_day_segment() {
    let start_day = NaiveDate::from_ymd_opt(2026, 10, 8).expect("fixed start date");
    let end_day = NaiveDate::from_ymd_opt(2026, 10, 9).expect("fixed end date");
    let data = AgendaData {
        entries: vec![timed_entry(
            "long",
            "长安排",
            "2026-10-08T08:00",
            "2026-10-09T11:00",
        )],
        ..AgendaData::default()
    };

    let (_, start_layout) = render_day(start_day, &data);
    let (_, end_layout) = render_day(end_day, &data);
    let resize = Hit::SlotResize("long".to_owned());

    assert!(!start_layout.entries.iter().any(|(_, hit)| hit == &resize));
    assert!(end_layout.entries.iter().any(|(_, hit)| hit == &resize));
}

#[test]
fn overnight_slot_resizes_only_from_its_actual_ending_day_segment() {
    let start_day = NaiveDate::from_ymd_opt(2026, 10, 8).expect("fixed start date");
    let end_day = NaiveDate::from_ymd_opt(2026, 10, 9).expect("fixed end date");
    let data = AgendaData {
        entries: vec![core::Entry {
            id: "sleep".to_owned(),
            title: "睡觉".to_owned(),
            schedule_type: core::ScheduleType::DailyLife,
            start: "2026-10-08T23:00".to_owned(),
            end: "2026-10-09T07:00".to_owned(),
            ..core::Entry::default()
        }],
        ..AgendaData::default()
    };

    let (_, start_layout) = render_day(start_day, &data);
    let (_, end_layout) = render_day(end_day, &data);
    let resize = Hit::SlotResize("sleep".to_owned());

    assert!(!start_layout.entries.iter().any(|(_, hit)| hit == &resize));
    assert!(end_layout.entries.iter().any(|(_, hit)| hit == &resize));
}

fn late_short_slot_data() -> AgendaData {
    AgendaData {
        entries: vec![timed_entry(
            "late",
            "23:45短安排",
            "2026-10-08T23:45",
            "2026-10-09T00:00",
        )],
        ..AgendaData::default()
    }
}

fn late_half_hour_slot_data() -> AgendaData {
    AgendaData {
        entries: vec![timed_entry(
            "late-half-hour",
            "23:30短安排",
            "2026-10-08T23:30",
            "2026-10-09T00:00",
        )],
        ..AgendaData::default()
    }
}

#[test]
fn late_short_slot_keeps_its_real_start_and_scrolls_fully_into_view() {
    let date = NaiveDate::from_ymd_opt(2026, 10, 8).expect("fixed test date");
    let now = date.and_hms_opt(20, 0, 0).expect("fixed test time");
    let data = late_short_slot_data();
    let area = Rect::new(0.0, 0.0, 1400.0, 900.0);
    let (_, initial_layout) = render_agenda(date, now, &data, area, false, 0.0, None);
    let max_scroll = initial_layout.max_scroll();
    assert!(max_scroll > 0.0);
    assert!(initial_layout.content_height > 24.0 * HOUR_H + 16.0);

    let (_, layout) = render_agenda(date, now, &data, area, false, max_scroll, None);
    let geo = layout.geo.as_ref().expect("timeline geometry");
    let card = layout
        .rect_of(&Hit::Slot("late".to_owned()))
        .expect("late slot");
    let start_y = geo.y_of(23 * 60 + 45) + 1.0;

    assert!((card.top - start_y).abs() < 0.01);
    assert!(card.height() >= slot_header_height());
    assert!(card.top >= geo.grid.top);
    assert!(card.bottom <= geo.grid.bottom);
}

#[test]
fn late_resize_uses_raw_pointer_minutes_and_keeps_its_grab_offset_before_midnight() {
    let date = NaiveDate::from_ymd_opt(2026, 10, 8).expect("fixed test date");
    let now = date.and_hms_opt(20, 0, 0).expect("fixed test time");
    let data = late_half_hour_slot_data();
    let area = Rect::new(0.0, 0.0, 1400.0, 900.0);
    let (_, initial_layout) = render_agenda(date, now, &data, area, false, 0.0, None);
    let scroll = initial_layout.max_scroll();
    let (_, layout) = render_agenda(date, now, &data, area, false, scroll, None);
    let geo = layout.geo.as_ref().expect("timeline geometry");
    let resize_hit = Hit::SlotResize("late-half-hour".to_owned());
    let handle = layout.rect_of(&resize_hit).expect("late resize handle");
    let x = (handle.left + handle.right) / 2.0;
    let y = handle.bottom - 0.25;
    assert!(geo.grid.contains(x, y));
    assert_eq!(layout.hit(x, y), Some(resize_hit));

    let pointer_minute = geo.pointer_minute(y);
    assert!(pointer_minute > 24 * 60);
    let mut drag = Drag {
        kind: DragKind::Resize {
            key: "late-half-hour".to_owned(),
        },
        origin: (x, y),
        grab_min: pointer_minute - 24 * 60,
        date,
        start: 23 * 60 + 30,
        end: 24 * 60,
        moved: false,
        inside: true,
    };
    let next_y = y - geo.hour_h * 15.0 / 60.0;
    assert!(geo.grid.contains(x, next_y));
    drag.update(geo, x, next_y);

    assert_eq!(drag.start, 23 * 60 + 30);
    assert_eq!(drag.end, 23 * 60 + 45);
    assert_eq!(
        drag.span().1,
        date.and_hms_opt(23, 45, 0).expect("fixed expected end")
    );
}

#[test]
fn late_move_preserves_its_grab_offset_in_the_visual_padding() {
    let date = NaiveDate::from_ymd_opt(2026, 10, 8).expect("fixed test date");
    let now = date.and_hms_opt(20, 0, 0).expect("fixed test time");
    let data = late_short_slot_data();
    let area = Rect::new(0.0, 0.0, 1400.0, 900.0);
    let (_, initial_layout) = render_agenda(date, now, &data, area, false, 0.0, None);
    let scroll = initial_layout.max_scroll();
    let (_, layout) = render_agenda(date, now, &data, area, false, scroll, None);
    let geo = layout.geo.as_ref().expect("timeline geometry");
    let card = layout
        .rect_of(&Hit::Slot("late".to_owned()))
        .expect("late slot");
    let x = (card.left + card.right) / 2.0;
    let y = geo.y_of(24 * 60 + 10);
    assert!(geo.grid.contains(x, y));
    assert_eq!(layout.hit(x, y), Some(Hit::Slot("late".to_owned())));

    let pointer_minute = geo.pointer_minute(y);
    let mut drag = Drag {
        kind: DragKind::Move {
            key: "late".to_owned(),
        },
        origin: (x, y),
        grab_min: pointer_minute - (23 * 60 + 45),
        date,
        start: 23 * 60 + 45,
        end: 24 * 60,
        moved: false,
        inside: true,
    };
    let next_y = y - geo.hour_h * 15.0 / 60.0;
    assert!(geo.grid.contains(x, next_y));
    drag.update(geo, x, next_y);

    assert_eq!(drag.start, 23 * 60 + 30);
    assert_eq!(drag.end, 23 * 60 + 45);
    assert_eq!(
        drag.span(),
        (
            date.and_hms_opt(23, 30, 0).expect("fixed expected start"),
            date.and_hms_opt(23, 45, 0).expect("fixed expected end")
        )
    );
}

#[test]
fn sequential_short_slots_stay_in_single_column_without_stair_stepping_and_expose_focus_hits() {
    let date = NaiveDate::from_ymd_opt(2026, 10, 8).expect("fixed test date");
    let data = AgendaData {
        entries: vec![
            timed_entry("ent-s1", "晨读 15m", "2026-10-08T09:00", "2026-10-08T09:15"),
            timed_entry("ent-s2", "复盘 15m", "2026-10-08T09:20", "2026-10-08T09:35"),
            timed_entry("ent-s3", "热身 15m", "2026-10-08T09:40", "2026-10-08T09:55"),
            timed_entry("ent-o1", "重叠 A", "2026-10-08T11:00", "2026-10-08T11:30"),
            timed_entry("ent-o2", "重叠 B", "2026-10-08T11:15", "2026-10-08T11:45"),
        ],
        ..AgendaData::default()
    };
    let now = date.and_hms_opt(8, 30, 0).expect("fixed morning time");
    let (_, layout) = render_day_at(date, now, &data);
    let r1 = layout.rect_of(&Hit::Slot("ent-s1".to_owned())).unwrap();
    let r2 = layout.rect_of(&Hit::Slot("ent-s2".to_owned())).unwrap();
    let r3 = layout.rect_of(&Hit::Slot("ent-s3".to_owned())).unwrap();

    // 真实时间不重叠的短事项保持单列全宽紧凑排布，绝不阶梯挤向第 2/3 列。
    assert!((r1.left - r2.left).abs() < 0.5 && (r2.left - r3.left).abs() < 0.5);
    assert!((r1.right - r2.right).abs() < 0.5 && (r2.right - r3.right).abs() < 0.5);
    assert!(r1.bottom <= r2.top + 0.01 && r2.bottom <= r3.top + 0.01);

    // 真实时间重叠的事项仍然正常分列。
    let o1 = layout.rect_of(&Hit::Slot("ent-o1".to_owned())).unwrap();
    let o2 = layout.rect_of(&Hit::Slot("ent-o2".to_owned())).unwrap();
    assert!((o1.left - o2.left).abs() > 10.0);

    // 时间块旁提供 ▶ 开始专注入口。
    assert!(layout
        .entries
        .iter()
        .any(|(_, hit)| matches!(hit, Hit::StartFocus { id, title } if id == "ent-s1" && title == "晨读 15m")));
}
