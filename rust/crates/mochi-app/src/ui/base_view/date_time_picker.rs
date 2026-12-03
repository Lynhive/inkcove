//! 绘制与指针命中测试共用的日历时间选择面板。
use super::*;
use crate::ui::{draw::Align, icons::Icon};

pub(super) const WIDTH: f32 = 320.0;
pub(super) const HEIGHT: f32 = 420.0;

struct Geometry {
    title: Rect,
    summary: Option<Rect>,
    close: Rect,
    previous: Rect,
    next: Rect,
    year: Rect,
    month: Rect,
    weekdays: Rect,
    days: Rect,
    time_label: Rect,
    hour: Rect,
    minute: Rect,
    now: Rect,
    clear: Rect,
    confirm: Rect,
}

impl Geometry {
    fn new(menu: Rect) -> Self {
        let pad = if menu.width() < 280.0 { 12.0 } else { 16.0 };
        let left = menu.left + pad;
        let right = menu.right - pad;
        let center = (left + right) / 2.0;
        let month_top = menu.top + if menu.height() >= 380.0 { 68.0 } else { 44.0 };
        let time_top = menu.bottom - 94.0;
        let footer = menu.bottom - 44.0;
        Self {
            title: Rect::new(left, menu.top + 12.0, right - 30.0, menu.top + 36.0),
            summary: (menu.height() >= 380.0)
                .then(|| Rect::new(left, menu.top + 38.0, right, menu.top + 58.0)),
            close: Rect::new(right - 26.0, menu.top + 11.0, right + 4.0, menu.top + 41.0),
            previous: Rect::new(left - 4.0, month_top, left + 28.0, month_top + 32.0),
            next: Rect::new(right - 28.0, month_top, right + 4.0, month_top + 32.0),
            year: Rect::new(center - 66.0, month_top, center + 8.0, month_top + 32.0),
            month: Rect::new(center + 10.0, month_top, center + 66.0, month_top + 32.0),
            weekdays: Rect::new(left, month_top + 39.0, right, month_top + 59.0),
            days: Rect::new(left, month_top + 62.0, right, menu.bottom - 110.0),
            time_label: Rect::new(left, time_top, right - 138.0, time_top + 38.0),
            hour: Rect::new(right - 128.0, time_top, right - 70.0, time_top + 38.0),
            minute: Rect::new(right - 58.0, time_top, right, time_top + 38.0),
            now: Rect::new(left - 6.0, footer, left + 42.0, footer + 32.0),
            clear: Rect::new(left + 48.0, footer, left + 96.0, footer + 32.0),
            confirm: Rect::new(right - 68.0, footer, right, footer + 32.0),
        }
    }

    fn day_cells(&self, picker: DateTimePicker) -> Vec<(u32, Rect)> {
        let Some(first) = NaiveDate::from_ymd_opt(picker.year, picker.month, 1) else {
            return Vec::new();
        };
        let offset = first.weekday().num_days_from_monday();
        let width = self.days.width() / 7.0;
        let height = self.days.height().max(0.0) / 6.0;
        (1..=DateTimePicker::days_in_month(picker.year, picker.month))
            .map(|day| {
                let slot = offset + day - 1;
                let x = self.days.left + (slot % 7) as f32 * width;
                let y = self.days.top + (slot / 7) as f32 * height;
                (day, Rect::new(x, y, x + width, y + height))
            })
            .collect()
    }
}

fn step_regions(rect: Rect) -> (Rect, Rect, Rect) {
    let middle = (rect.top + rect.bottom) / 2.0;
    (
        Rect::new(rect.left, rect.top, rect.right - 18.0, rect.bottom),
        Rect::new(rect.right - 18.0, rect.top, rect.right, middle),
        Rect::new(rect.right - 18.0, middle, rect.right, rect.bottom),
    )
}

pub(super) fn layout(s: &State, menu: Rect, l: &mut Layout) {
    let Some(picker) = s.date_time_picker else {
        return;
    };
    let g = Geometry::new(menu);
    let mut add = |rect: Rect, hit| {
        let rect = Rect::new(
            rect.left.max(menu.left),
            rect.top.max(menu.top),
            rect.right.min(menu.right),
            rect.bottom.min(menu.bottom),
        );
        if !rect.is_empty() {
            l.entries.push((rect, hit));
        }
    };
    add(menu, Hit::DateTimeBody);
    add(g.close, Hit::DateTimeDismiss);
    if picker.year > 1 || picker.month > 1 {
        add(g.previous, Hit::DateTimeShiftMonth(-1));
    }
    if picker.year < 9999 || picker.month < 12 {
        add(g.next, Hit::DateTimeShiftMonth(1));
    }
    add(g.year, Hit::DateTimeFocus(DateTimePart::Year));
    add(g.month, Hit::DateTimeFocus(DateTimePart::Month));
    for (day, rect) in g.day_cells(picker) {
        add(rect, Hit::DateTimeSelectDay(day));
    }
    for (part, rect) in [
        (DateTimePart::Hour, g.hour),
        (DateTimePart::Minute, g.minute),
    ] {
        let (value, up, down) = step_regions(rect);
        add(value, Hit::DateTimeFocus(part));
        add(up, Hit::DateTimeAdjust(part, 1));
        add(down, Hit::DateTimeAdjust(part, -1));
    }
    add(g.now, Hit::DateTimeNow);
    add(g.clear, Hit::DateTimeClear);
    add(g.confirm, Hit::DateTimeConfirm);
}

fn centered(
    list: &mut DrawList,
    rect: Rect,
    label: impl Into<String>,
    style: TextStyle,
    color: u32,
) {
    list.text_aligned(rect, label, style, color, Align::Center);
}

fn hover(list: &mut DrawList, rect: Rect, hit: Hit, s: &State, p: &Palette) {
    if s.pressed == Some(hit) || s.hover == Some(hit) {
        list.rounded_rect(
            rect,
            6.0,
            if s.pressed == Some(hit) {
                theme::mix(p.foreground, p.surface_muted, 0.06)
            } else {
                p.surface_muted
            },
        );
    }
}

fn focus_field(list: &mut DrawList, rect: Rect, part: DateTimePart, s: &State, p: &Palette) {
    hover(list, rect, Hit::DateTimeFocus(part), s, p);
    if s.date_time_picker
        .is_some_and(|picker| picker.focus == part)
    {
        list.rounded_rect(rect, 6.0, p.surface_muted);
        list.rounded_border(rect, 6.0, p.focus_ring());
    }
}

pub(super) fn paint(list: &mut DrawList, s: &State, menu: Rect, p: &Palette) {
    let Some(picker) = s.date_time_picker else {
        return;
    };
    let g = Geometry::new(menu);
    // A small neutral shadow separates the picker from a busy table without a colored panel.
    list.elevation(menu, 12.0, crate::ui::draw::Elevation::Popover, p);
    list.rounded_rect(menu, 12.0, p.surface_elevated);
    list.rounded_border(menu, 12.0, p.border);
    list.push_clip(menu);
    list.text(
        g.title,
        mochi_i18n::text("ui.base_view.datetime.title"),
        TextStyle::Body16,
        p.foreground,
    );
    if let Some(summary) = g.summary {
        list.text(summary, picker.display(), TextStyle::Caption, p.muted);
    }
    hover(list, g.close, Hit::DateTimeDismiss, s, p);
    list.icon_centered(g.close, Icon::X, 15.0, p.muted);
    for (rect, delta, icon, enabled) in [
        (
            g.previous,
            -1,
            Icon::CHEVRON_LEFT,
            picker.year > 1 || picker.month > 1,
        ),
        (
            g.next,
            1,
            Icon::CHEVRON_RIGHT,
            picker.year < 9999 || picker.month < 12,
        ),
    ] {
        if enabled {
            hover(list, rect, Hit::DateTimeShiftMonth(delta), s, p);
        }
        list.icon_centered(
            rect,
            icon,
            17.0,
            if enabled { p.foreground } else { p.border },
        );
    }
    focus_field(list, g.year, DateTimePart::Year, s, p);
    focus_field(list, g.month, DateTimePart::Month, s, p);
    centered(
        list,
        g.year,
        mochi_i18n::message(
            "ui.base_view.datetime.year",
            &[("year", picker.part_value(DateTimePart::Year).to_string())],
        ),
        TextStyle::Label,
        p.foreground,
    );
    centered(
        list,
        g.month,
        mochi_i18n::message(
            "ui.base_view.datetime.month",
            &[("month", picker.part_value(DateTimePart::Month).to_string())],
        ),
        TextStyle::Label,
        p.foreground,
    );
    let width = g.weekdays.width() / 7.0;
    for (index, name) in [
        "ui.base_view.datetime.weekday.mon",
        "ui.base_view.datetime.weekday.tue",
        "ui.base_view.datetime.weekday.wed",
        "ui.base_view.datetime.weekday.thu",
        "ui.base_view.datetime.weekday.fri",
        "ui.base_view.datetime.weekday.sat",
        "ui.base_view.datetime.weekday.sun",
    ]
    .iter()
    .enumerate()
    {
        let x = g.weekdays.left + index as f32 * width;
        centered(
            list,
            Rect::new(x, g.weekdays.top, x + width, g.weekdays.bottom),
            mochi_i18n::text(name),
            TextStyle::Caption,
            p.muted,
        );
    }
    let today = Local::now().date_naive();
    for (day, rect) in g.day_cells(picker) {
        let selected = day == picker.day;
        let size = (rect.height() - 2.0).min(rect.width() - 4.0).max(0.0);
        let x = (rect.left + rect.right - size) / 2.0;
        let y = (rect.top + rect.bottom - size) / 2.0;
        let tile = Rect::new(x, y, x + size, y + size);
        if selected {
            list.rounded_rect(tile, 8.0, p.selection_background());
            hover(list, tile, Hit::DateTimeSelectDay(day), s, p);
            list.rounded_border(
                tile,
                8.0,
                if picker.focus == DateTimePart::Day {
                    p.border_strong()
                } else {
                    p.selection_border()
                },
            );
        } else {
            hover(list, tile, Hit::DateTimeSelectDay(day), s, p);
        }
        centered(
            list,
            rect,
            day.to_string(),
            TextStyle::Label,
            if selected {
                p.accent_text()
            } else {
                p.foreground
            },
        );
        if (picker.year, picker.month, day) == (today.year(), today.month(), today.day())
            && !selected
        {
            let center = (rect.left + rect.right) / 2.0;
            list.rounded_rect(
                Rect::new(
                    center - 1.5,
                    rect.bottom - 4.0,
                    center + 1.5,
                    rect.bottom - 1.0,
                ),
                1.5,
                p.accent_text(),
            );
        }
    }
    list.hline(
        menu.left + 16.0,
        menu.right - 16.0,
        menu.bottom - 103.0,
        p.border,
    );
    list.icon_centered(
        Rect::new(
            g.time_label.left,
            g.time_label.top,
            g.time_label.left + 18.0,
            g.time_label.bottom,
        ),
        Icon::CLOCK,
        16.0,
        p.muted,
    );
    list.text(
        Rect::new(
            g.time_label.left + 26.0,
            g.time_label.top,
            g.time_label.right,
            g.time_label.bottom,
        ),
        mochi_i18n::text("ui.base_view.datetime.time"),
        TextStyle::Caption,
        p.muted,
    );
    for (part, rect) in [
        (DateTimePart::Hour, g.hour),
        (DateTimePart::Minute, g.minute),
    ] {
        list.rounded_rect(rect, 7.0, p.surface_muted);
        let (value_rect, up, down) = step_regions(rect);
        focus_field(list, rect, part, s, p);
        centered(
            list,
            value_rect,
            picker.part_value(part),
            TextStyle::Large,
            p.foreground,
        );
        for (arrow, delta) in [(up, 1), (down, -1)] {
            hover(list, arrow, Hit::DateTimeAdjust(part, delta), s, p);
            let x = (arrow.left + arrow.right) / 2.0;
            let y = (arrow.top + arrow.bottom) / 2.0;
            let sign = delta as f32;
            list.polyline(
                vec![
                    (x - 3.0, y + sign * 1.5),
                    (x, y - sign * 1.5),
                    (x + 3.0, y + sign * 1.5),
                ],
                p.muted,
                1.2,
            );
        }
    }
    centered(
        list,
        Rect::new(g.hour.right, g.hour.top, g.minute.left, g.hour.bottom),
        ":",
        TextStyle::Label,
        p.muted,
    );
    for (rect, hit, label) in [
        (
            g.now,
            Hit::DateTimeNow,
            mochi_i18n::text("ui.base_view.datetime.now"),
        ),
        (
            g.clear,
            Hit::DateTimeClear,
            mochi_i18n::text("ui.base_view.datetime.clear"),
        ),
    ] {
        hover(list, rect, hit, s, p);
        centered(list, rect, label, TextStyle::Caption, p.muted);
    }
    let fill = if s.hover == Some(Hit::DateTimeConfirm) {
        theme::mix(p.foreground, p.surface_elevated, 0.86)
    } else {
        p.foreground
    };
    list.rounded_rect(g.confirm, 7.0, fill);
    centered(
        list,
        g.confirm,
        mochi_i18n::text("ui.base_view.common.confirm"),
        TextStyle::Caption,
        p.surface_elevated,
    );
    list.pop_clip();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> State {
        let mut s =
            State::parse(serialize_base_document(&create_base_document()).unwrap()).unwrap();
        s.editing = true;
        s.submit(Edit::NewField(FieldType::DateTime), "时间点")
            .unwrap();
        s.activate(Hit::NewRecord);
        s.activate(Hit::Cell(0, 1));
        let picker = s.date_time_picker.as_mut().unwrap();
        picker.year = 2026;
        picker.month = 10;
        picker.day = 6;
        s
    }

    #[test]
    fn calendar_dates_are_clickable_and_blank_surface_preserves_the_draft() {
        let mut s = state();
        let menu = Rect::new(40.0, 60.0, 360.0, 480.0);
        let mut l = Layout::default();
        layout(&s, menu, &mut l);
        assert_eq!(
            l.entries
                .iter()
                .filter(|(_, hit)| matches!(hit, Hit::DateTimeSelectDay(_)))
                .count(),
            31
        );
        let day = l.rect_of(Hit::DateTimeSelectDay(15)).unwrap();
        assert_eq!(
            l.hit((day.left + day.right) / 2.0, (day.top + day.bottom) / 2.0),
            Some(Hit::DateTimeSelectDay(15))
        );
        let original = s.document.clone();
        s.activate(Hit::DateTimeSelectDay(15));
        s.activate(Hit::DateTimeBody);
        assert_eq!(s.date_time_picker.unwrap().day, 15);
        assert_eq!(
            s.document, original,
            "calendar selection must remain a draft until confirmed"
        );
        assert_eq!(
            l.hit(menu.left + 3.0, menu.top + 60.0),
            Some(Hit::DateTimeBody)
        );
    }

    #[test]
    fn narrow_picker_keeps_each_action_inside_its_surface() {
        let s = state();
        for menu in [
            Rect::new(0.0, 0.0, 288.0, 344.0),
            Rect::new(200.0, 50.0, 520.0, 470.0),
        ] {
            let mut l = Layout::default();
            layout(&s, menu, &mut l);
            for (rect, hit) in &l.entries {
                assert!(
                    rect.left >= menu.left
                        && rect.top >= menu.top
                        && rect.right <= menu.right
                        && rect.bottom <= menu.bottom,
                    "{hit:?} escaped {menu:?}: {rect:?}"
                );
                if *hit != Hit::DateTimeBody {
                    assert_eq!(
                        l.hit(
                            (rect.left + rect.right) / 2.0,
                            (rect.top + rect.bottom) / 2.0
                        ),
                        Some(*hit),
                        "{hit:?} is covered by another action"
                    );
                }
            }
            assert!(l.rect_of(Hit::DateTimeConfirm).unwrap().width() <= 72.0);
        }
    }

    #[test]
    fn month_navigation_cannot_leave_the_supported_year_range() {
        let mut s = state();
        let menu = Rect::new(0.0, 0.0, WIDTH, HEIGHT);
        for (year, month, forbidden) in [(1, 1, -1), (9999, 12, 1)] {
            let picker = s.date_time_picker.as_mut().unwrap();
            picker.year = year;
            picker.month = month;
            let mut l = Layout::default();
            layout(&s, menu, &mut l);
            assert!(l.rect_of(Hit::DateTimeShiftMonth(forbidden)).is_none());
        }
    }
}
