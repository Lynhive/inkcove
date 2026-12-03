//! 多维表格日历视图（Calendar）与画廊视图（Gallery）的布局与绘制。
use super::*;
use crate::ui::interaction::ScrollState;
use chrono::{Datelike, NaiveDate};

pub(super) fn add_calendar_hits(l: &mut Layout, s: &State) {
    let body = l.body;
    let header_h = 40.0;
    let prev = Rect::new(
        body.left + 16.0,
        body.top + 6.0,
        body.left + 44.0,
        body.top + 34.0,
    );
    let next = Rect::new(
        body.left + 156.0,
        body.top + 6.0,
        body.left + 184.0,
        body.top + 34.0,
    );
    l.entries.push((prev, Hit::CalendarPrevMonth));
    l.entries.push((next, Hit::CalendarNextMonth));

    let (year, month) = s.calendar_month;
    let Some(first_day) = NaiveDate::from_ymd_opt(year, month, 1) else {
        return;
    };
    let offset = first_day.weekday().num_days_from_monday() as i32;
    let days_in_month = DateTimePicker::days_in_month(year, month) as i32;
    let grid_top = body.top + header_h + 26.0;
    let cell_w = ((body.width() - 24.0) / 7.0).max(40.0);
    let cell_h = ((body.bottom - grid_top - 10.0) / 6.0).max(52.0);
    let by_day = bucket_records_for_month(s, year, month);

    for day in 1..=days_in_month {
        let slot = offset + day - 1;
        let col = slot % 7;
        let row = slot / 7;
        let x = body.left + 12.0 + col as f32 * cell_w;
        let y = grid_top + row as f32 * cell_h;
        let mut pill_y = y + 22.0;
        for &r in &by_day[day as usize] {
            if pill_y + 20.0 > y + cell_h - 4.0 {
                break;
            }
            l.entries.push((
                Rect::new(x + 4.0, pill_y, x + cell_w - 4.0, pill_y + 18.0),
                Hit::Record(r),
            ));
            pill_y += 20.0;
        }
    }
}

pub(super) fn paint_calendar(list: &mut DrawList, s: &State, l: &Layout, p: &Palette) {
    let body = l.body;
    list.rect(body, p.background);
    let (year, month) = s.calendar_month;
    let prev = Rect::new(
        body.left + 16.0,
        body.top + 6.0,
        body.left + 44.0,
        body.top + 34.0,
    );
    let next = Rect::new(
        body.left + 156.0,
        body.top + 6.0,
        body.left + 184.0,
        body.top + 34.0,
    );
    for (r, label, hit) in [
        (prev, "‹", Hit::CalendarPrevMonth),
        (next, "›", Hit::CalendarNextMonth),
    ] {
        if s.hover == Some(hit) {
            list.hover_fill(r, 6.0, p);
        }
        list.rounded_border(r, 6.0, p.border);
        list.text(r, label, TextStyle::Caption, p.foreground);
    }
    list.text(
        Rect::new(
            body.left + 50.0,
            body.top + 6.0,
            body.left + 150.0,
            body.top + 34.0,
        ),
        mochi_i18n::message(
            "ui.base_view.views.year_month",
            &[
                ("year", format!("{year:04}")),
                ("month", format!("{month:02}")),
            ],
        ),
        TextStyle::Label,
        p.foreground,
    );

    let grid_top = body.top + 40.0 + 26.0;
    let cell_w = ((body.width() - 24.0) / 7.0).max(40.0);
    let cell_h = ((body.bottom - grid_top - 10.0) / 6.0).max(52.0);
    for (col, wd) in [
        mochi_i18n::text("ui.base_view.views.weekday.mon"),
        mochi_i18n::text("ui.base_view.views.weekday.tue"),
        mochi_i18n::text("ui.base_view.views.weekday.wed"),
        mochi_i18n::text("ui.base_view.views.weekday.thu"),
        mochi_i18n::text("ui.base_view.views.weekday.fri"),
        mochi_i18n::text("ui.base_view.views.weekday.sat"),
        mochi_i18n::text("ui.base_view.views.weekday.sun"),
    ]
    .iter()
    .enumerate()
    {
        let x = body.left + 12.0 + col as f32 * cell_w;
        list.text(
            Rect::new(x + 6.0, body.top + 40.0, x + cell_w - 6.0, grid_top),
            *wd,
            TextStyle::Tiny,
            p.muted,
        );
    }

    let Some(first_day) = NaiveDate::from_ymd_opt(year, month, 1) else {
        return;
    };
    let offset = first_day.weekday().num_days_from_monday() as i32;
    let days_in_month = DateTimePicker::days_in_month(year, month) as i32;
    let by_day = bucket_records_for_month(s, year, month);
    let title_field = s.table().fields.first();

    for slot in 0..42 {
        let col = slot % 7;
        let row = slot / 7;
        let x = body.left + 12.0 + col as f32 * cell_w;
        let y = grid_top + row as f32 * cell_h;
        let cell_rect = Rect::new(x, y, x + cell_w, y + cell_h);
        super::table_border(list, cell_rect, theme::mix(p.border, p.background, 0.45));
        let day = slot - offset + 1;
        if day < 1 || day > days_in_month {
            list.rect(cell_rect, theme::mix(p.surface_muted, p.background, 0.35));
            continue;
        }
        list.text(
            Rect::new(x + 6.0, y + 3.0, x + 32.0, y + 20.0),
            day.to_string(),
            TextStyle::Tiny,
            p.muted,
        );
        let mut pill_y = y + 22.0;
        for &r in &by_day[day as usize] {
            let rec = &s.table().records[r];
            if pill_y + 20.0 > y + cell_h - 4.0 {
                break;
            }
            let pill = Rect::new(x + 4.0, pill_y, x + cell_w - 4.0, pill_y + 18.0);
            let bg = if s.hover == Some(Hit::Record(r)) {
                p.accent_subtle()
            } else {
                theme::mix(p.accent, p.background, 0.14)
            };
            list.rounded_rect(pill, 4.0, bg);
            let title = title_field
                .map(|f| {
                    format_cell_value(f, &mochi_core::base::resolved_cell_value(s.table(), rec, f))
                })
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| mochi_i18n::text("ui.base_view.views.untitled_record").into());
            list.text(
                Rect::new(pill.left + 5.0, pill.top, pill.right - 4.0, pill.bottom),
                text::ellipsize(&title, TextStyle::Tiny, (pill.width() - 9.0).max(0.0)),
                TextStyle::Tiny,
                p.accent_text(),
            );
            pill_y += 20.0;
        }
    }
}

pub(super) fn add_gallery_hits(l: &mut Layout, s: &State) {
    let body = l.body;
    let records = s.visible_records();
    let cols = ((body.width() - 24.0) / 248.0).floor().max(1.0) as usize;
    let card_w =
        ((body.width() - 24.0 - (cols.saturating_sub(1) as f32) * 14.0) / cols as f32).max(180.0);
    let card_h = 164.0;
    let rows = records.len().div_ceil(cols);
    l.max_x = 0.0;
    l.max_y = ScrollState::new(rows as f32 * (card_h + 14.0) + 24.0, body.height()).max_offset();
    let sy = s.scroll_y.min(l.max_y);

    for (idx, &r) in records.iter().enumerate() {
        let col = idx % cols;
        let row = idx / cols;
        let x = body.left + 12.0 + col as f32 * (card_w + 14.0);
        let y = body.top + 12.0 + row as f32 * (card_h + 14.0) - sy;
        if y + card_h < body.top || y > body.bottom {
            continue;
        }
        let rect = Rect::new(
            x.max(body.left),
            y.max(body.top),
            (x + card_w).min(body.right),
            (y + card_h).min(body.bottom),
        );
        if !rect.is_empty() {
            l.entries.push((rect, Hit::Record(r)));
        }
    }
}

pub(super) fn paint_gallery(list: &mut DrawList, s: &State, l: &Layout, p: &Palette) {
    let body = l.body;
    list.rect(body, p.surface_muted);
    let records = s.visible_records();
    if records.is_empty() {
        list.text(
            Rect::new(
                body.left + 24.0,
                body.top + 24.0,
                body.right - 24.0,
                body.top + 60.0,
            ),
            mochi_i18n::text("ui.base_view.grid.no_filter_results"),
            TextStyle::Label,
            p.muted,
        );
        return;
    }
    let cols = ((body.width() - 24.0) / 248.0).floor().max(1.0) as usize;
    let card_w =
        ((body.width() - 24.0 - (cols.saturating_sub(1) as f32) * 14.0) / cols as f32).max(180.0);
    let card_h = 164.0;
    let sy = s.scroll_y.min(l.max_y);
    let fields = s.visible_fields();

    for (idx, &r) in records.iter().enumerate() {
        let col = idx % cols;
        let row = idx / cols;
        let x = body.left + 12.0 + col as f32 * (card_w + 14.0);
        let y = body.top + 12.0 + row as f32 * (card_h + 14.0) - sy;
        if y + card_h < body.top || y > body.bottom {
            continue;
        }
        let card = Rect::new(x, y, x + card_w, y + card_h);
        list.rounded_rect(card, 10.0, p.background);
        list.rounded_border(
            card,
            10.0,
            if s.hover == Some(Hit::Record(r)) {
                p.focus_ring()
            } else {
                p.border
            },
        );
        let cover = Rect::new(
            card.left + 1.0,
            card.top + 1.0,
            card.right - 1.0,
            card.top + 48.0,
        );
        list.rounded_rect(cover, 9.0, theme::mix(p.accent, p.background, 0.08));
        let rec = &s.table().records[r];
        let title = s
            .table()
            .fields
            .first()
            .map(|f| {
                format_cell_value(f, &mochi_core::base::resolved_cell_value(s.table(), rec, f))
            })
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| mochi_i18n::text("ui.base_view.views.untitled_record").into());
        list.text(
            Rect::new(
                cover.left + 12.0,
                cover.top + 10.0,
                cover.right - 12.0,
                cover.bottom - 6.0,
            ),
            text::ellipsize(&title, TextStyle::Label, (cover.width() - 24.0).max(0.0)),
            TextStyle::Label,
            p.foreground,
        );
        for (slot, &f_idx) in fields.iter().skip(1).take(3).enumerate() {
            let field = &s.table().fields[f_idx];
            let fy = card.top + 58.0 + slot as f32 * 32.0;
            list.text(
                Rect::new(card.left + 12.0, fy, card.left + 84.0, fy + 28.0),
                text::ellipsize(&field.name, TextStyle::Tiny, 68.0),
                TextStyle::Tiny,
                p.muted,
            );
            let val = mochi_core::base::resolved_cell_value(s.table(), rec, field);
            painting::cell(
                list,
                Rect::new(card.left + 86.0, fy, card.right - 10.0, fy + 28.0),
                field,
                &val,
                p,
            );
        }
    }
}

fn calendar_date_field(table: &BaseTable) -> Option<&BaseField> {
    table.fields.iter().find(|f| {
        matches!(
            f.field_type,
            FieldType::Date
                | FieldType::DateTime
                | FieldType::DateRange
                | FieldType::CreatedTime
                | FieldType::UpdatedTime
        )
    })
}

fn bucket_records_for_month(s: &State, year: i32, month: u32) -> [Vec<usize>; 32] {
    let mut buckets: [Vec<usize>; 32] = std::array::from_fn(|_| Vec::new());
    let Some(df) = calendar_date_field(s.table()) else {
        return buckets;
    };
    let ym_prefix = format!("{year:04}-{month:02}-");
    let days_in_month = DateTimePicker::days_in_month(year, month);
    let table = s.table();
    for r in s.visible_records() {
        let Some(rec) = table.records.get(r) else {
            continue;
        };
        let val = mochi_core::base::resolved_cell_value(table, rec, df);
        let raw_date = match df.field_type {
            FieldType::DateRange => val
                .as_array()
                .and_then(|arr| arr.first())
                .and_then(Value::as_str),
            _ => val.as_str(),
        };
        if let Some(rest) = raw_date.and_then(|raw| raw.strip_prefix(&ym_prefix)) {
            if let Some(day_str) = rest
                .get(..2)
                .filter(|d| d.bytes().all(|b| b.is_ascii_digit()))
            {
                if let Ok(day) = day_str.parse::<u32>() {
                    if (1..=days_in_month).contains(&day) {
                        buckets[day as usize].push(r);
                    }
                }
            }
        }
    }
    buckets
}
