//! 首页图表：年度热力、每日柱状图与一周节奏格的几何、色阶、命中和绘制。
//!
//! 色阶按非零值的四分位分档（与 GitHub 贡献图同理），单日尖峰不会把其余日子压成一片空白。
use super::*;

/// 图表下方日期或时刻轴的高度。
pub(super) const AXIS_HEIGHT: f32 = 22.0;
/// 年度热力图上方月份行的高度。
const MONTH_ROW: f32 = 18.0;
/// 热力格过小就难以辨认；放不下全年时只显示最近的若干周。
const MIN_HEAT_STEP: f32 = 9.0;

/// 把非零值按四分位映射为 1..=4 档，0 保持 0 档。
pub(super) fn quantile_levels(values: impl Iterator<Item = i64>) -> impl Fn(i64) -> u8 {
    let mut positive: Vec<i64> = values.filter(|v| *v > 0).collect();
    positive.sort_unstable();
    let q = |f: f32| -> i64 {
        if positive.is_empty() {
            0
        } else {
            positive[((positive.len() - 1) as f32 * f).round() as usize]
        }
    };
    let (a, b, c) = (q(0.25), q(0.5), q(0.75));
    move |v: i64| {
        if v <= 0 {
            0
        } else if v <= a {
            1
        } else if v <= b {
            2
        } else if v <= c {
            3
        } else {
            4
        }
    }
}

/// 轴上界取“好看”的整数：1、2、2.5、5 乘以 10 的幂。
pub(super) fn nice_ceiling(peak: i64) -> f32 {
    if peak <= 0 {
        return 0.0;
    }
    let peak = peak as f32;
    let magnitude = 10f32.powf(peak.log10().floor());
    for step in [1.0, 2.0, 2.5, 5.0, 10.0] {
        if peak <= step * magnitude {
            return step * magnitude;
        }
    }
    10.0 * magnitude
}

pub(super) fn year_grid(
    points: &[DailyActivityPoint],
    left: f32,
    right: f32,
    top: f32,
) -> YearGrid {
    let label_w = [1usize, 3, 5]
        .iter()
        .map(|d| text::measure(weekday_label(*d), TextStyle::Caption))
        .fold(0.0, f32::max)
        + 10.0;
    let origin_x = left + label_w;
    let available = (right - origin_x).max(1.0);
    let first_row = points
        .first()
        .and_then(|p| weekday_of(&p.date))
        .map(|w| (w + 6) % 7)
        .unwrap_or(0);
    let total_weeks = (first_row + points.len()).div_ceil(7).max(1);
    let step_max = heat_cell().max(4.0) + heat_gap().max(0.0);
    let mut step = (available / total_weeks as f32).min(step_max);
    let mut weeks = total_weeks;
    if step < MIN_HEAT_STEP {
        weeks = ((available / MIN_HEAT_STEP).floor() as usize).clamp(1, total_weeks);
        step = (available / weeks as f32).min(step_max);
    }
    let skipped = total_weeks - weeks;
    let gap = heat_gap().max(0.0).min(step * 0.25);
    let cell = (step - gap).max(2.0);
    let level = quantile_levels(points.iter().map(|p| p.count));

    let mut cells = Vec::with_capacity(points.len());
    let mut months: Vec<(usize, String)> = Vec::new();
    for (i, point) in points.iter().enumerate() {
        let offset = first_row + i;
        let column = offset / 7;
        if column < skipped {
            continue;
        }
        let column = column - skipped;
        let row = offset % 7;
        cells.push((
            column,
            row,
            level(point.count),
            point.count,
            point.date.clone(),
        ));
        if point.date.get(8..10) == Some("01") {
            if let Some(month) = point.date.get(5..7).and_then(|m| m.parse::<u32>().ok()) {
                // 月初落在周中时，标签放在下一列，避免与上个月最后一列挤在一起。
                let label_column = if row == 0 { column } else { column + 1 };
                let crowded = months.last().is_some_and(|(c, _)| label_column < c + 3);
                if !crowded && label_column < weeks {
                    months.push((label_column, month_label(month)));
                }
            }
        }
    }
    let today = cells.last().map(|(c, r, ..)| (*c, *r));
    let weekdays = [0usize, 2, 4]
        .into_iter()
        .map(|row| (row, weekday_label((row + 1) % 7).to_owned()))
        .collect();
    YearGrid {
        origin: (origin_x, top + MONTH_ROW),
        cell,
        step,
        weeks,
        cells,
        months,
        weekdays,
        today,
    }
}

fn month_label(month: u32) -> String {
    tr(&format!("ui.home.month.{month}")).to_owned()
}

pub(super) fn legend_width() -> f32 {
    text::measure(tr("ui.home.legend.less"), TextStyle::Caption)
        + text::measure(tr("ui.home.legend.more"), TextStyle::Caption)
        + 5.0 * 13.0
        + 12.0
}

/// 近 N 天每日新增字数。`ticks` 为真时在左侧留出刻度。
pub(super) fn daily_columns(
    days: &[WritingTrendPoint],
    left: f32,
    right: f32,
    top: f32,
    height: f32,
    ticks: bool,
) -> Columns {
    let values: Vec<i64> = days.iter().map(|p| p.words_added.max(0)).collect();
    let peak = values.iter().copied().max().unwrap_or(0);
    let max = nice_ceiling(peak);
    let gutter = if ticks && max > 0.0 {
        text::measure(&compact(max as i64), TextStyle::Caption) + 10.0
    } else {
        0.0
    };
    let plot = Rect::new(
        left + gutter,
        top + 6.0,
        right,
        top + 6.0 + height.max(48.0),
    );
    let tick_values = if ticks && max > 0.0 {
        vec![
            (max * 0.5, compact((max * 0.5) as i64)),
            (max, compact(max as i64)),
        ]
    } else {
        Vec::new()
    };
    let last = days.len().saturating_sub(1);
    let mut axis = Vec::new();
    if let Some(first) = days.first() {
        axis.push((0, short_date(&first.key)));
    }
    if days.len() > 8 {
        axis.push((days.len() / 2, short_date(&days[days.len() / 2].key)));
    }
    if days.len() > 1 {
        axis.push((last, tr("ui.home.today_short").to_owned()));
    }
    let total: i64 = values.iter().sum();
    let average = (total > 0 && !days.is_empty()).then(|| total as f32 / days.len() as f32);
    Columns {
        plot,
        details: days.iter().map(writing_detail).collect(),
        slots: values.len(),
        values,
        max,
        ticks: tick_values,
        axis,
        average,
        today_last: true,
    }
}

/// 本周一到周日的每日新增字数；今天之后的槽位留空。
pub(super) fn week_columns(
    points: &[WritingTrendPoint],
    left: f32,
    right: f32,
    top: f32,
    height: f32,
) -> Columns {
    let today = points
        .last()
        .and_then(|p| weekday_of(&p.key))
        .map(|w| (w + 6) % 7)
        .unwrap_or(6);
    let start = points.len().saturating_sub(today + 1);
    let days = &points[start..];
    let values: Vec<i64> = days.iter().map(|p| p.words_added.max(0)).collect();
    let max = nice_ceiling(values.iter().copied().max().unwrap_or(0));
    Columns {
        plot: Rect::new(left, top + 4.0, right, top + 4.0 + height),
        details: days.iter().map(writing_detail).collect(),
        slots: 7,
        values,
        max,
        ticks: Vec::new(),
        axis: (0..7)
            .map(|i| (i, weekday_label((i + 1) % 7).to_owned()))
            .collect(),
        average: None,
        today_last: true,
    }
}

fn writing_detail(p: &WritingTrendPoint) -> (String, String) {
    (
        msg(
            "ui.home.value.words",
            &[("count", grouped(p.words_added.max(0)))],
        ),
        if p.note_count > 0 {
            msg(
                "ui.home.writing.detail",
                &[
                    ("date", long_date(&p.key)),
                    ("notes", p.note_count.to_string()),
                ],
            )
        } else {
            long_date(&p.key)
        },
    )
}

pub(super) fn rhythm_grid(
    hourly: &[HourlyActivityPoint],
    left: f32,
    right: f32,
    top: f32,
) -> RhythmGrid {
    let label_w = (0..7)
        .map(|d| text::measure(weekday_label(d), TextStyle::Caption))
        .fold(0.0, f32::max)
        + 10.0;
    let origin_x = left + label_w;
    let step_x = ((right - origin_x) / 24.0).max(4.0);
    let gap = (step_x * 0.14).clamp(1.0, 3.0);
    let cell_w = step_x - gap;
    let cell_h = cell_w.clamp(10.0, 15.0);
    let step_y = cell_h + gap;
    let level = quantile_levels(hourly.iter().map(|p| p.weight));
    let mut cells = vec![[(0u8, 0i64); 24]; 7];
    for point in hourly {
        let row = (point.day as usize + 6) % 7;
        let hour = (point.hour as usize).min(23);
        cells[row][hour] = (level(point.weight), point.count);
    }
    RhythmGrid {
        origin: (origin_x, top),
        cell_w,
        cell_h,
        step_x,
        step_y,
        cells,
    }
}

// ── 命中 ───────────────────────────────────────────────────────────

pub(super) fn year_hit(grid: &YearGrid, x: f32, y: f32) -> Option<(usize, Rect, String, String)> {
    let column = ((x - grid.origin.0) / grid.step).floor();
    let row = ((y - grid.origin.1) / grid.step).floor();
    if column < 0.0 || !(0.0..7.0).contains(&row) {
        return None;
    }
    let (column, row) = (column as usize, row as usize);
    let index = grid
        .cells
        .iter()
        .position(|(c, r, ..)| *c == column && *r == row)?;
    let (_, _, _, count, date) = &grid.cells[index];
    let detail = if *count > 0 {
        msg("ui.home.heat.count", &[("count", count.to_string())])
    } else {
        tr("ui.home.heat.none").to_owned()
    };
    Some((index, grid.cell_rect(column, row), long_date(date), detail))
}

pub(super) fn columns_hit(
    chart: &Columns,
    x: f32,
    y: f32,
) -> Option<(usize, Rect, String, String)> {
    if y < chart.plot.top - 4.0 || y > chart.plot.bottom + AXIS_HEIGHT || x < chart.plot.left {
        return None;
    }
    let step = chart.plot.width() / chart.slots.max(1) as f32;
    let i = ((x - chart.plot.left) / step).floor() as usize;
    if i >= chart.values.len() {
        return None;
    }
    let anchor = chart.bar_rect(i).unwrap_or_else(|| {
        let slot = chart.slot_rect(i);
        Rect::new(slot.left, slot.bottom - 2.0, slot.right, slot.bottom)
    });
    let (title, detail) = chart.details.get(i).cloned().unwrap_or_default();
    Some((i, anchor, title, detail))
}

pub(super) fn rhythm_hit(
    grid: &RhythmGrid,
    x: f32,
    y: f32,
) -> Option<(usize, Rect, String, String)> {
    let hour = ((x - grid.origin.0) / grid.step_x).floor();
    let row = ((y - grid.origin.1) / grid.step_y).floor();
    if !(0.0..24.0).contains(&hour) || !(0.0..7.0).contains(&row) {
        return None;
    }
    let (hour, row) = (hour as usize, row as usize);
    let count = grid.cells[row][hour].1;
    let title = msg(
        "ui.home.rhythm.slot",
        &[
            ("weekday", weekday_label((row + 1) % 7).to_owned()),
            ("from", format!("{hour:02}:00")),
            ("to", format!("{:02}:00", hour + 1)),
        ],
    );
    let detail = if count > 0 {
        msg("ui.home.heat.count", &[("count", count.to_string())])
    } else {
        tr("ui.home.heat.none").to_owned()
    };
    Some((row * 24 + hour, grid.cell_rect(row, hour), title, detail))
}

// ── 色彩 ───────────────────────────────────────────────────────────

/// 热力色阶：0 档是贴近底色的中性格，1..=4 档是强调色由浅到深。
pub(super) fn heat_color(level: u8, p: &Palette) -> u32 {
    let dark = theme::is_dark(p);
    match level {
        0 => theme::mix(p.foreground, p.surface, if dark { 0.07 } else { 0.06 }),
        1 => theme::mix(p.accent, p.surface, if dark { 0.30 } else { 0.22 }),
        2 => theme::mix(p.accent, p.surface, if dark { 0.50 } else { 0.44 }),
        3 => theme::mix(p.accent, p.surface, if dark { 0.72 } else { 0.70 }),
        _ => p.accent,
    }
}

fn bar_color(p: &Palette) -> u32 {
    theme::mix(
        p.foreground,
        p.surface,
        if theme::is_dark(p) { 0.26 } else { 0.17 },
    )
}

fn bar_hover_color(p: &Palette) -> u32 {
    theme::mix(p.foreground, p.surface, 0.55)
}

fn grid_line(p: &Palette) -> u32 {
    theme::mix(p.border, p.surface, 0.55)
}

// ── 绘制 ───────────────────────────────────────────────────────────

fn moved(r: Rect, dy: f32) -> Rect {
    shift(r, dy)
}

pub(super) fn paint_year(
    list: &mut DrawList,
    grid: &YearGrid,
    dy: f32,
    p: &Palette,
    hovered: Option<usize>,
) {
    let label_h = TextStyle::Caption.line_height();
    for (row, label) in &grid.weekdays {
        let y = grid.origin.1 + *row as f32 * grid.step + grid.cell * 0.5 + dy;
        list.text_aligned(
            Rect::new(
                grid.origin.0 - 60.0,
                y - label_h * 0.5,
                grid.origin.0 - 8.0,
                y + label_h * 0.5,
            ),
            label.clone(),
            TextStyle::Caption,
            p.muted,
            Align::Trailing,
        );
    }
    for (column, label) in &grid.months {
        let x = grid.origin.0 + *column as f32 * grid.step;
        list.text(
            Rect::new(
                x,
                grid.origin.1 - MONTH_ROW - 2.0 + dy,
                x + 60.0,
                grid.origin.1 - 2.0 + dy,
            ),
            label.clone(),
            TextStyle::Caption,
            p.muted,
        );
    }
    let radius = (grid.cell * 0.22).clamp(1.5, 3.0);
    for (column, row, level, ..) in &grid.cells {
        let r = moved(grid.cell_rect(*column, *row), dy);
        list.rounded_rect(r, radius, heat_color(*level, p));
    }
    if let Some((column, row)) = grid.today {
        let r = moved(grid.cell_rect(column, row), dy);
        list.rounded_border(
            r.inset(Edges::xy(-1.5, -1.5)),
            radius + 1.5,
            theme::mix(p.foreground, p.surface, 0.55),
        );
    }
    if let Some((column, row, ..)) = hovered.and_then(|i| grid.cells.get(i)) {
        let r = moved(grid.cell_rect(*column, *row), dy);
        list.rounded_border(r.inset(Edges::xy(-1.5, -1.5)), radius + 1.5, p.foreground);
    }
}

pub(super) fn paint_legend(list: &mut DrawList, r: Rect, p: &Palette) {
    let less = tr("ui.home.legend.less");
    let more = tr("ui.home.legend.more");
    let more_w = text::measure(more, TextStyle::Caption);
    let mut x = r.right - more_w;
    list.text(
        Rect::new(x, r.top, r.right, r.bottom),
        more,
        TextStyle::Caption,
        p.muted,
    );
    x -= 6.0;
    for level in (0..=4u8).rev() {
        x -= 10.0;
        let cy = (r.top + r.bottom) * 0.5;
        list.rounded_rect(
            Rect::new(x, cy - 5.0, x + 10.0, cy + 5.0),
            2.0,
            heat_color(level, p),
        );
        x -= 3.0;
    }
    x -= 3.0;
    let less_w = text::measure(less, TextStyle::Caption);
    list.text(
        Rect::new(x - less_w, r.top, x, r.bottom),
        less,
        TextStyle::Caption,
        p.muted,
    );
}

pub(super) fn paint_columns(
    list: &mut DrawList,
    chart: &Columns,
    dy: f32,
    p: &Palette,
    hovered: Option<usize>,
) {
    let plot = moved(chart.plot, dy);
    let label_h = TextStyle::Caption.line_height();
    for (value, label) in &chart.ticks {
        if chart.max <= 0.0 {
            break;
        }
        let y = (plot.bottom - value / chart.max * plot.height()).round();
        list.hline(plot.left, plot.right, y, grid_line(p));
        list.text_aligned(
            Rect::new(
                plot.left - 60.0,
                y - label_h * 0.5,
                plot.left - 8.0,
                y + label_h * 0.5,
            ),
            label.clone(),
            TextStyle::Caption,
            p.muted,
            Align::Trailing,
        );
    }
    list.hline(plot.left, plot.right, plot.bottom.round(), p.border);

    if chart.max <= 0.0 {
        list.text_aligned(
            Rect::new(plot.left, plot.top, plot.right, plot.bottom - 4.0),
            tr("ui.home.writing.empty"),
            TextStyle::Caption,
            p.muted,
            Align::Center,
        );
    }
    let last = chart.values.len().saturating_sub(1);
    for i in 0..chart.slots {
        if i >= chart.values.len() {
            // 尚未到来的日子：基线上一道浅痕，保留一周的完整节奏。
            let slot = moved(chart.slot_rect(i), dy);
            list.rounded_rect(
                Rect::new(slot.left, slot.bottom - 2.0, slot.right, slot.bottom),
                1.0,
                theme::mix(p.foreground, p.surface, 0.08),
            );
            continue;
        }
        let Some(bar) = chart.bar_rect(i) else {
            continue;
        };
        let bar = moved(bar, dy);
        let is_today = chart.today_last && i == last;
        let color = match (is_today, hovered == Some(i)) {
            (true, true) => p.accent_hover,
            (true, false) => p.accent,
            (false, true) => bar_hover_color(p),
            (false, false) => bar_color(p),
        };
        let radius = (bar.width() * 0.5).min(3.0).min(bar.height() * 0.5);
        list.rounded_rect(bar, radius, color);
        if bar.height() > radius * 2.0 {
            // 只圆顶部：底部压在基线上保持平直。
            list.rect(
                Rect::new(bar.left, bar.bottom - radius, bar.right, bar.bottom),
                color,
            );
        }
    }
    if let Some(value) = chart.average {
        let y = (plot.bottom - value / chart.max.max(1.0) * plot.height()).round();
        let color = theme::mix(p.foreground, p.surface, 0.42);
        // 平均值已写在卡片说明里，这里只留一条不抢眼的虚线作参照。
        let mut x = plot.left;
        while x < plot.right {
            list.hline(x, (x + 4.0).min(plot.right), y, color);
            x += 7.0;
        }
    }
    let axis_top = plot.bottom + 4.0;
    for (slot, label) in &chart.axis {
        let s = moved(chart.slot_rect(*slot), dy);
        let center = (s.left + s.right) * 0.5;
        let w = text::measure(label, TextStyle::Caption) + 2.0;
        let (left, align) = if chart.slots > 8 && *slot == 0 {
            (s.left, Align::Leading)
        } else if chart.slots > 8 && *slot + 1 == chart.slots {
            (s.right - w, Align::Trailing)
        } else {
            (center - w * 0.5, Align::Center)
        };
        let is_today = chart.today_last && *slot == last && chart.slots <= 8;
        list.text_aligned(
            Rect::new(left, axis_top, left + w, axis_top + AXIS_HEIGHT - 4.0),
            label.clone(),
            TextStyle::Caption,
            if is_today { p.foreground } else { p.muted },
            align,
        );
    }
}

pub(super) fn paint_rhythm(
    list: &mut DrawList,
    grid: &RhythmGrid,
    dy: f32,
    p: &Palette,
    hovered: Option<usize>,
) {
    let label_h = TextStyle::Caption.line_height();
    // 行距小于文字高度时隔行标注，避免星期标签互相压住。
    let every = if grid.step_y < 16.0 { 2 } else { 1 };
    for row in (0..7).step_by(every) {
        let y = grid.origin.1 + row as f32 * grid.step_y + grid.cell_h * 0.5 + dy;
        list.text_aligned(
            Rect::new(
                grid.origin.0 - 60.0,
                y - label_h * 0.5,
                grid.origin.0 - 8.0,
                y + label_h * 0.5,
            ),
            weekday_label((row + 1) % 7),
            TextStyle::Caption,
            p.muted,
            Align::Trailing,
        );
    }
    let radius = (grid.cell_w.min(grid.cell_h) * 0.22).clamp(1.5, 3.0);
    for (row, hours) in grid.cells.iter().enumerate() {
        for (hour, (level, _)) in hours.iter().enumerate() {
            let r = moved(grid.cell_rect(row, hour), dy);
            list.rounded_rect(r, radius, heat_color(*level, p));
        }
    }
    if let Some(i) = hovered {
        let r = moved(grid.cell_rect(i / 24, i % 24), dy);
        list.rounded_border(r.inset(Edges::xy(-1.5, -1.5)), radius + 1.5, p.foreground);
    }
    let axis_top = grid.origin.1 + 7.0 * grid.step_y + 2.0 + dy;
    for hour in [0usize, 6, 12, 18, 24] {
        let x = grid.origin.0 + hour as f32 * grid.step_x
            - if hour == 24 {
                grid.step_x - grid.cell_w
            } else {
                0.0
            };
        let label = hour.to_string();
        let w = text::measure(&label, TextStyle::Caption) + 2.0;
        let left = if hour == 24 {
            x - w
        } else if hour == 0 {
            x
        } else {
            x - w * 0.5
        };
        list.text_aligned(
            Rect::new(left, axis_top, left + w, axis_top + AXIS_HEIGHT - 4.0),
            label,
            TextStyle::Caption,
            p.muted,
            Align::Center,
        );
    }
}
