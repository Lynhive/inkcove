use super::*;

fn date() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 10, 8).unwrap()
}

fn geo() -> day::Geo {
    day::Geo {
        grid: Rect::new(0.0, 0.0, 300.0, 1440.0),
        top: 0.0,
        hour_h: 60.0,
        days: vec![(date(), 0.0, 300.0)],
    }
}

#[test]
fn moving_sleep_preserves_eight_hours_across_midnight() {
    let mut drag = Drag {
        kind: DragKind::Move {
            key: "ent-sleep".into(),
        },
        origin: (100.0, 1390.0),
        grab_min: 10,
        date: date(),
        start: 1380,
        end: 1860,
        moved: false,
        inside: true,
    };
    drag.update(&geo(), 100.0, 1405.0);
    let (start, end) = drag.span();
    assert_eq!(at::stamp(start), "2026-10-08T23:15");
    assert_eq!(at::stamp(end), "2026-10-09T07:15");
    assert_eq!((end - start).num_minutes(), 480);
}

#[test]
fn moving_and_resizing_continuation_uses_the_visible_day() {
    let mut drag = Drag {
        kind: DragKind::Move {
            key: "ent-sleep".into(),
        },
        origin: (100.0, 120.0),
        grab_min: 180,
        date: date(),
        start: -60,
        end: 420,
        moved: false,
        inside: true,
    };
    drag.update(&geo(), 100.0, 105.0);
    let (start, end) = drag.span();
    assert_eq!(at::stamp(start), "2026-10-07T22:45");
    assert_eq!(at::stamp(end), "2026-10-08T06:45");
    drag.kind = DragKind::Resize {
        key: "ent-sleep".into(),
    };
    // A new resize gesture grabs the real end without an offset.
    drag.grab_min = 0;
    drag.update(&geo(), 100.0, 480.0);
    let (resized_start, resized_end) = drag.span();
    assert_eq!(resized_start, start);
    assert_eq!(at::stamp(resized_end), "2026-10-08T08:00");
}

#[test]
fn explicit_daily_life_prefix_wins_over_current_page_default() {
    for view in [View::WeekPlan, View::Goals, View::Wishes] {
        let mut state = State::default();
        state.view = view;
        state.quick.set_text("作息：每天 23:00 睡觉 8小时");
        let parsed = state.parse_quick_input(date());
        assert_eq!(parsed.kind(), Kind::Routine);
        assert_eq!(parsed.schedule_type, core::ScheduleType::DailyLife);
    }
}
