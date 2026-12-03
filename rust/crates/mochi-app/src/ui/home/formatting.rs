//! 格式化首页展示的日期、统计值和活动热度数据。
use super::*;

/// `YYYY-MM-DD` → 星期几（0 = 周日，与 JS 的 `getDay()` 同口径）。
///
/// `DailyActivityPoint.date` 格式由上游固定且此处仅需计算星期几，
/// 因此直接使用蔡勒公式解析，避免引入 chrono 依赖。
pub(super) fn weekday_of(date: &str) -> Option<usize> {
    let mut parts = date.split('-');
    let y: i32 = parts.next()?.parse().ok()?;
    let m: i32 = parts.next()?.parse().ok()?;
    let d: i32 = parts.next()?.parse().ok()?;
    let (y, m) = if m < 3 { (y - 1, m + 12) } else { (y, m) };
    let k = y % 100;
    let j = y / 100;
    let h = (d + 13 * (m + 1) / 5 + k + k / 4 + j / 4 + 5 * j) % 7;
    // 蔡勒的 0 是周六，换算成 0 = 周日
    Some(((h + 6) % 7) as usize)
}

pub(super) fn signed(v: i64) -> String {
    if v > 0 {
        format!("+{v}")
    } else {
        v.to_string()
    }
}

/// 大数字压缩成易读的千位单位。
pub(super) fn compact(v: i64) -> String {
    let abs = v.abs();
    if mochi_i18n::locale() == "zh-CN" && abs >= 10_000 {
        return format!("{:.1}w", v as f64 / 10_000.0);
    }
    if abs >= 1_000 {
        format!("{:.1}k", v as f64 / 1_000.0)
    } else {
        v.to_string()
    }
}

pub(super) fn duration(minutes: i64) -> String {
    if minutes < 60 {
        msg(
            "ui.time.duration.minutes",
            &[("count", minutes.to_string())],
        )
    } else {
        msg(
            "ui.time.duration.hours_minutes",
            &[
                ("hours", (minutes / 60).to_string()),
                ("minutes", (minutes % 60).to_string()),
            ],
        )
    }
}

pub(super) fn now_ms() -> i64 {
    mochi_core::jstime::now_millis()
}

pub(super) fn relative_time(timestamp_ms: i64, now: i64) -> String {
    if timestamp_ms <= 0 {
        return tr("ui.time.unknown").to_owned();
    }
    let elapsed = now.saturating_sub(timestamp_ms);
    if elapsed < 60_000 {
        tr("ui.time.just_now").to_owned()
    } else if elapsed < 3_600_000 {
        msg(
            "ui.time.relative.minutes_ago",
            &[("count", (elapsed / 60_000).to_string())],
        )
    } else if elapsed < 86_400_000 {
        msg(
            "ui.time.relative.hours_ago",
            &[("count", (elapsed / 3_600_000).to_string())],
        )
    } else if elapsed < 7 * 86_400_000 {
        msg(
            "ui.time.relative.days_ago",
            &[("count", (elapsed / 86_400_000).to_string())],
        )
    } else {
        // 不依赖本地时区解析，供给侧也可以传入将来的时间戳；这种情况下直接显示未知。
        let days = elapsed / 86_400_000;
        if days > 0 {
            msg("ui.time.relative.days_ago", &[("count", days.to_string())])
        } else {
            tr("ui.time.unknown").to_owned()
        }
    }
}

pub(super) fn chronotype_label(c: &mochi_core::analytics::Chronotype) -> &'static str {
    use mochi_core::analytics::Chronotype::*;
    match c {
        EarlyBird => tr("ui.home.chronotype.early_bird"),
        DayWorker => tr("ui.home.chronotype.day_worker"),
        NightOwl => tr("ui.home.chronotype.night_owl"),
        Irregular => tr("ui.home.chronotype.irregular"),
    }
}

pub(super) fn weekday_label(d: usize) -> &'static str {
    tr([
        "ui.date.weekday.short.sunday",
        "ui.date.weekday.short.monday",
        "ui.date.weekday.short.tuesday",
        "ui.date.weekday.short.wednesday",
        "ui.date.weekday.short.thursday",
        "ui.date.weekday.short.friday",
        "ui.date.weekday.short.saturday",
    ][d.min(6)])
}

pub(super) fn today_narrative(d: &mochi_core::analytics::DaySummary, streak: i64) -> String {
    let mut parts = Vec::new();
    if d.words_added > 0 {
        parts.push(msg(
            "ui.home.narrative.words_added",
            &[("count", compact(d.words_added))],
        ));
    }
    if d.notes_edited > 0 {
        parts.push(msg(
            "ui.home.narrative.notes_edited",
            &[("count", d.notes_edited.to_string())],
        ));
    }
    if d.ai_messages > 0 {
        parts.push(msg(
            "ui.home.narrative.ai_messages",
            &[("count", d.ai_messages.to_string())],
        ));
    }
    if d.focus_minutes > 0 {
        parts.push(msg(
            "ui.home.narrative.focus",
            &[("duration", duration(d.focus_minutes))],
        ));
    }
    let mut narrative = if parts.is_empty() {
        String::new()
    } else {
        msg(
            "ui.home.narrative.today_summary",
            &[("items", parts.join(tr("ui.common.list_separator")))],
        )
    };
    if streak >= 3 {
        if !narrative.is_empty() {
            narrative.push(' ');
        }
        narrative.push_str(&msg(
            "ui.home.narrative.streak",
            &[("count", streak.to_string())],
        ));
    }
    narrative
}

pub(super) fn schedule_status_label(status: &str) -> &'static str {
    match status {
        "done" | "completed" => tr("ui.home.schedule_status.done"),
        "in_progress" => tr("ui.home.schedule_status.in_progress"),
        "scheduled" => tr("ui.home.schedule_status.scheduled"),
        "time_passed" => tr("ui.home.schedule_status.time_passed"),
        "cancelled" | "canceled" => tr("ui.home.schedule_status.cancelled"),
        "archived" => tr("ui.home.schedule_status.archived"),
        _ => tr("ui.home.schedule_status.pending"),
    }
}

pub(super) fn schedule_kind_label(kind: &str) -> String {
    match kind {
        "event" => tr("ui.agenda.kind.entry").to_owned(),
        "task" => tr("ui.agenda.kind.task").to_owned(),
        _ => kind.to_owned(),
    }
}

/// 千位分组：`48200` → `48,200`。用于需要精确数值的地方（悬停说明、里程碑差距）。
pub(super) fn grouped(v: i64) -> String {
    let digits = v.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    if v < 0 {
        out.insert(0, '-');
    }
    out
}

/// `YYYY-MM-DD` → 坐标轴上的短日期 `10/03`。
pub(super) fn short_date(date: &str) -> String {
    match (date.get(5..7), date.get(8..10)) {
        (Some(month), Some(day)) => format!("{month}/{day}"),
        _ => date.to_owned(),
    }
}

/// `YYYY-MM-DD` → 悬停说明里的完整日期，例如「10月3日 周五」。
pub(super) fn long_date(date: &str) -> String {
    let month = date.get(5..7).and_then(|m| m.parse::<u32>().ok());
    let day = date.get(8..10).and_then(|d| d.parse::<u32>().ok());
    match (month, day, weekday_of(date)) {
        (Some(month), Some(day), Some(weekday)) => msg(
            "ui.home.date.long",
            &[
                ("month", month.to_string()),
                ("day", day.to_string()),
                ("weekday", weekday_label(weekday).to_owned()),
            ],
        ),
        _ => date.to_owned(),
    }
}
