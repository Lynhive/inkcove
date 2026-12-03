//! 重复规则：RRULE 子集（DAILY / WEEKLY / MONTHLY / YEARLY + INTERVAL、BYDAY、BYMONTH、BYMONTHDAY、UNTIL）。

use std::collections::HashMap;

use chrono::{Datelike, NaiveDate};

use super::time::{add_days, date_key, parse_date, week_start};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub freq: Freq,
    pub interval: i64,
    /// 0 = 周日 … 6 = 周六
    pub by_day: Vec<u32>,
    pub by_month: Option<u32>,
    pub by_month_day: Option<u32>,
    pub until: Option<NaiveDate>,
}

pub const PRESETS: &[(&str, &str)] = &[
    ("FREQ=DAILY", "core.recur.preset.daily"),
    (
        "FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR",
        "core.recur.preset.weekdays",
    ),
    ("FREQ=WEEKLY;BYDAY=SA,SU", "core.recur.preset.weekends"),
    ("FREQ=WEEKLY", "core.recur.preset.weekly"),
    ("FREQ=WEEKLY;INTERVAL=2", "core.recur.preset.biweekly"),
    ("FREQ=MONTHLY", "core.recur.preset.monthly"),
    ("FREQ=YEARLY", "core.recur.preset.yearly"),
];

const DAY_CODES: [&str; 7] = ["SU", "MO", "TU", "WE", "TH", "FR", "SA"];

fn weekday_label(day: u32) -> &'static str {
    mochi_i18n::text(
        [
            "core.agenda.time.weekday.sunday",
            "core.agenda.time.weekday.monday",
            "core.agenda.time.weekday.tuesday",
            "core.agenda.time.weekday.wednesday",
            "core.agenda.time.weekday.thursday",
            "core.agenda.time.weekday.friday",
            "core.agenda.time.weekday.saturday",
        ][day as usize],
    )
}

pub fn parse(rule: &str) -> Option<Rule> {
    let mut parts: HashMap<String, String> = HashMap::new();
    for segment in rule.trim().trim_start_matches("RRULE:").split(';') {
        if let Some((k, v)) = segment.split_once('=') {
            parts.insert(k.trim().to_uppercase(), v.trim().to_uppercase());
        }
    }
    let freq = match parts.get("FREQ")?.as_str() {
        "DAILY" => Freq::Daily,
        "WEEKLY" => Freq::Weekly,
        "MONTHLY" => Freq::Monthly,
        "YEARLY" => Freq::Yearly,
        _ => return None,
    };
    let interval = parts
        .get("INTERVAL")
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(1)
        .clamp(1, 365);
    let by_day = parts
        .get("BYDAY")
        .map(|raw| {
            let mut days: Vec<u32> = raw
                .split(',')
                .filter_map(|c| DAY_CODES.iter().position(|d| *d == c.trim()))
                .map(|d| d as u32)
                .collect();
            days.sort_unstable();
            days.dedup();
            days
        })
        .unwrap_or_default();
    let by_month = parts
        .get("BYMONTH")
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|m| (1..=12).contains(m));
    let by_month_day = parts
        .get("BYMONTHDAY")
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|d| (1..=31).contains(d));
    let until = parts.get("UNTIL").and_then(|raw| {
        let digits: String = raw.chars().filter(char::is_ascii_digit).take(8).collect();
        (digits.len() == 8)
            .then(|| format!("{}-{}-{}", &digits[..4], &digits[4..6], &digits[6..8]))
            .and_then(|v| parse_date(&v))
    });
    Some(Rule {
        freq,
        interval,
        by_day,
        by_month,
        by_month_day,
        until,
    })
}

impl Rule {
    pub fn to_wire(&self) -> String {
        let mut out = String::from(match self.freq {
            Freq::Daily => "FREQ=DAILY",
            Freq::Weekly => "FREQ=WEEKLY",
            Freq::Monthly => "FREQ=MONTHLY",
            Freq::Yearly => "FREQ=YEARLY",
        });
        if self.interval > 1 {
            out.push_str(&format!(";INTERVAL={}", self.interval));
        }
        if !self.by_day.is_empty() && self.freq == Freq::Weekly {
            let codes: Vec<&str> = self.by_day.iter().map(|d| DAY_CODES[*d as usize]).collect();
            out.push_str(&format!(";BYDAY={}", codes.join(",")));
        }
        if let (Some(month), Freq::Yearly) = (self.by_month, self.freq) {
            out.push_str(&format!(";BYMONTH={month}"));
        }
        if let (Some(day), Freq::Monthly | Freq::Yearly) = (self.by_month_day, self.freq) {
            out.push_str(&format!(";BYMONTHDAY={day}"));
        }
        if let Some(until) = self.until {
            out.push_str(&format!(";UNTIL={}", until.format("%Y%m%d")));
        }
        out
    }
}

/// 规范化外部给的规则串；无法识别返回 `None`。
pub fn normalize(rule: &str) -> Option<String> {
    parse(rule).map(|r| r.to_wire())
}

pub fn describe(rule: &str) -> String {
    let Some(parsed) = parse(rule) else {
        return mochi_i18n::text("core.recur.none").into();
    };
    for (value, label) in PRESETS {
        if parse(value).as_ref() == Some(&parsed) {
            return mochi_i18n::text(label).into();
        }
    }
    let every = if parsed.interval > 1 {
        mochi_i18n::message(
            "core.recur.every_interval",
            &[("count", parsed.interval.to_string())],
        )
    } else {
        mochi_i18n::text("core.recur.every").to_owned()
    };
    let mut text = match parsed.freq {
        Freq::Daily => mochi_i18n::message("core.recur.daily", &[("every", every.clone())]),
        Freq::Weekly if parsed.by_day.is_empty() => {
            mochi_i18n::message("core.recur.weekly", &[("every", every.clone())])
        }
        Freq::Weekly => {
            let names: Vec<&str> = parsed.by_day.iter().map(|d| weekday_label(*d)).collect();
            mochi_i18n::message(
                "core.recur.weekly_days",
                &[
                    ("every", every.clone()),
                    (
                        "days",
                        names.join(mochi_i18n::text("core.recur.weekday_separator")),
                    ),
                ],
            )
        }
        Freq::Monthly => match parsed.by_month_day {
            Some(day) => mochi_i18n::message(
                "core.recur.monthly_day",
                &[("every", every.clone()), ("day", day.to_string())],
            ),
            None => mochi_i18n::message("core.recur.monthly", &[("every", every.clone())]),
        },
        Freq::Yearly => match (parsed.by_month, parsed.by_month_day) {
            (Some(month), Some(day)) => mochi_i18n::message(
                "core.recur.yearly_month_day",
                &[
                    ("every", every.clone()),
                    ("month", month.to_string()),
                    ("day", day.to_string()),
                ],
            ),
            _ => mochi_i18n::message("core.recur.yearly", &[("every", every.clone())]),
        },
    };
    if let Some(until) = parsed.until {
        text.push_str(&mochi_i18n::message(
            "core.recur.until_suffix",
            &[("date", date_key(until))],
        ));
    }
    text
}

fn weekday0(d: NaiveDate) -> u32 {
    d.weekday().num_days_from_sunday()
}

/// 规则在 `day` 是否发生。`anchor` 是起始日期，早于它的日子一律不发生。
pub fn occurs_on(rule: &Rule, anchor: NaiveDate, day: NaiveDate) -> bool {
    let diff = (day - anchor).num_days();
    if diff < 0 || rule.until.is_some_and(|u| day > u) {
        return false;
    }
    match rule.freq {
        Freq::Daily => diff % rule.interval == 0,
        Freq::Weekly => {
            let weeks = (week_start(day) - week_start(anchor)).num_days() / 7;
            let days = if rule.by_day.is_empty() {
                vec![weekday0(anchor)]
            } else {
                rule.by_day.clone()
            };
            weeks % rule.interval == 0 && days.contains(&weekday0(day))
        }
        Freq::Monthly => {
            let months = (day.year() as i64 - anchor.year() as i64) * 12
                + (day.month() as i64 - anchor.month() as i64);
            let target = rule.by_month_day.unwrap_or_else(|| anchor.day());
            // 31 号的规则在短月落到月末，免得整月消失。
            let last = super::time::days_in_month(day);
            months % rule.interval == 0 && day.day() == target.min(last)
        }
        Freq::Yearly => {
            let years = day.year() as i64 - anchor.year() as i64;
            let target_month = rule.by_month.unwrap_or_else(|| anchor.month());
            let target_day = rule.by_month_day.unwrap_or_else(|| anchor.day());
            // 2 月 29 日的生日或纪念日在平年落到 2 月 28 日，免得整年消失。
            let last = super::time::days_in_month(day);
            years % rule.interval == 0
                && day.month() == target_month
                && day.day() == target_day.min(last)
        }
    }
}

/// 直接定位下一个发生日期，避免对几十年的历史逐日扫描或一次分配无限列表。
pub fn next_on_or_after(rule: &Rule, anchor: NaiveDate, from: NaiveDate) -> Option<NaiveDate> {
    let from = from.max(anchor);
    let next = match rule.freq {
        Freq::Daily => {
            let days = (from - anchor).num_days();
            let offset = (days + rule.interval - 1) / rule.interval * rule.interval;
            anchor.checked_add_days(chrono::Days::new(offset as u64))?
        }
        Freq::Weekly => {
            let anchor_week = week_start(anchor);
            let weeks = (week_start(from) - anchor_week).num_days() / 7;
            let mut active = weeks + (rule.interval - weeks % rule.interval) % rule.interval;
            let mut candidate = None;
            for _ in 0..2 {
                let week = anchor_week.checked_add_days(chrono::Days::new((active * 7) as u64))?;
                for offset in 0..7 {
                    let day = week.checked_add_days(chrono::Days::new(offset))?;
                    if day >= from && occurs_on(rule, anchor, day) {
                        candidate = Some(day);
                        break;
                    }
                }
                if candidate.is_some() {
                    break;
                }
                active += rule.interval;
            }
            candidate?
        }
        Freq::Monthly => {
            let anchor_month = anchor.year() as i64 * 12 + anchor.month0() as i64;
            let from_month = from.year() as i64 * 12 + from.month0() as i64;
            let elapsed = from_month - anchor_month;
            let mut active = elapsed + (rule.interval - elapsed % rule.interval) % rule.interval;
            let mut candidate = None;
            for _ in 0..2 {
                let month = anchor_month + active;
                let year = i32::try_from(month.div_euclid(12)).ok()?;
                let month_number = month.rem_euclid(12) as u32 + 1;
                let first = NaiveDate::from_ymd_opt(year, month_number, 1)?;
                let mut target = rule.by_month_day.unwrap_or_else(|| anchor.day());
                while NaiveDate::from_ymd_opt(year, month_number, target).is_none() {
                    target = target.checked_sub(1)?;
                }
                let day = first.with_day(target)?;
                if day >= from {
                    candidate = Some(day);
                    break;
                }
                active += rule.interval;
            }
            candidate?
        }
        Freq::Yearly => {
            let anchor_year = anchor.year() as i64;
            let elapsed = from.year() as i64 - anchor_year;
            let mut active = elapsed + (rule.interval - elapsed % rule.interval) % rule.interval;
            let target_month = rule.by_month.unwrap_or_else(|| anchor.month());
            let raw_day = rule.by_month_day.unwrap_or_else(|| anchor.day());
            let mut candidate = None;
            for _ in 0..2 {
                let year = i32::try_from(anchor_year + active).ok()?;
                let first = NaiveDate::from_ymd_opt(year, target_month, 1)?;
                let last = super::time::days_in_month(first);
                let day = first.with_day(raw_day.min(last))?;
                if day >= from {
                    candidate = Some(day);
                    break;
                }
                active += rule.interval;
            }
            candidate?
        }
    };
    rule.until.is_none_or(|until| next <= until).then_some(next)
}

/// `[from, to]` 闭区间内的发生日期。
pub fn dates_between(
    rule: &Rule,
    anchor: NaiveDate,
    from: NaiveDate,
    to: NaiveDate,
) -> Vec<NaiveDate> {
    let mut out = Vec::new();
    let mut day = from.max(anchor);
    while day <= to {
        if occurs_on(rule, anchor, day) {
            out.push(day);
        }
        day = add_days(day, 1);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        parse_date(s).unwrap()
    }

    #[test]
    fn weekly_by_day_and_interval() {
        let rule = parse("FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE").unwrap();
        let dates = dates_between(&rule, d("2026-09-21"), d("2026-09-21"), d("2026-10-04"));
        let keys: Vec<String> = dates.into_iter().map(date_key).collect();
        assert_eq!(keys, ["2026-09-21", "2026-09-23"]);
        assert_eq!(rule.to_wire(), "FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE");
    }

    #[test]
    fn monthly_31_falls_on_month_end() {
        let rule = parse("FREQ=MONTHLY;BYMONTHDAY=31").unwrap();
        assert!(occurs_on(&rule, d("2026-01-31"), d("2026-02-28")));
        assert!(!occurs_on(&rule, d("2026-01-31"), d("2026-02-27")));
    }

    #[test]
    fn describe_presets() {
        assert_eq!(describe("FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR"), "工作日");
        assert_eq!(describe("FREQ=DAILY;INTERVAL=3"), "每3天");
        assert_eq!(describe("FREQ=YEARLY"), "每年");
        assert_eq!(
            describe("FREQ=YEARLY;BYMONTH=5;BYMONTHDAY=20"),
            "每年 5 月 20 日"
        );
    }

    #[test]
    fn yearly_supports_anniversaries_and_leap_day_birthdays() {
        let plain = parse("FREQ=YEARLY").unwrap();
        assert_eq!(plain.to_wire(), "FREQ=YEARLY");
        assert!(occurs_on(&plain, d("2026-05-20"), d("2027-05-20")));
        assert!(!occurs_on(&plain, d("2026-05-20"), d("2027-05-21")));
        assert_eq!(
            next_on_or_after(&plain, d("2026-05-20"), d("2026-11-15")),
            Some(d("2027-05-20"))
        );

        let leap_bday = parse("FREQ=YEARLY").unwrap();
        assert!(occurs_on(&leap_bday, d("2024-02-29"), d("2026-02-28")));
        assert!(occurs_on(&leap_bday, d("2024-02-29"), d("2028-02-29")));
        assert!(!occurs_on(&leap_bday, d("2024-02-29"), d("2028-02-28")));
        assert_eq!(
            next_on_or_after(&leap_bday, d("2024-02-29"), d("2026-01-01")),
            Some(d("2026-02-28"))
        );
        assert_eq!(
            next_on_or_after(&leap_bday, d("2024-02-29"), d("2028-01-01")),
            Some(d("2028-02-29"))
        );
    }
}
