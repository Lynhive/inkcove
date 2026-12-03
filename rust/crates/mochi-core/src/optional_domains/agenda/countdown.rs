//! 倒数日计算、排序与月历日期匹配。

use std::cmp::Ordering;

use chrono::{Datelike, NaiveDate};
use serde::Serialize;

use super::model::{AgendaData, Countdown, CountdownRepeat};
use super::time;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CountdownPhase {
    Today,
    Upcoming,
    Elapsed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CountdownSummary {
    /// 原始设定日期。
    pub origin_date: NaiveDate,
    /// 本次生效的目标日期（重复倒数日为最近一次未过的周期日）。
    pub effective_date: NaiveDate,
    /// `effective_date - today`：正数表示剩余天数，0 表示就是今天，负数表示已过去天数。
    pub delta_days: i64,
    pub phase: CountdownPhase,
    /// 按年重复且晚于原始年份时的周年数（例如第 3 周年）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anniversary_years: Option<u32>,
}

impl CountdownSummary {
    pub fn abs_days(&self) -> u64 {
        self.delta_days.unsigned_abs()
    }
}

pub fn clamp_ymd(year: i32, month: u32, day: u32) -> Option<NaiveDate> {
    let first = NaiveDate::from_ymd_opt(year, month, 1)?;
    let max_day = time::days_in_month(first);
    NaiveDate::from_ymd_opt(year, month, day.clamp(1, max_day))
}

pub fn next_occurrence(origin: NaiveDate, repeat: CountdownRepeat, today: NaiveDate) -> NaiveDate {
    if origin >= today {
        return origin;
    }
    match repeat {
        CountdownRepeat::Once => origin,
        CountdownRepeat::Yearly => {
            let this_year = clamp_ymd(today.year(), origin.month(), origin.day()).unwrap_or(origin);
            if this_year >= today {
                this_year
            } else {
                clamp_ymd(today.year() + 1, origin.month(), origin.day()).unwrap_or(this_year)
            }
        }
        CountdownRepeat::Monthly => {
            let this_month = clamp_ymd(today.year(), today.month(), origin.day()).unwrap_or(origin);
            if this_month >= today {
                this_month
            } else {
                let (next_year, next_month) = if today.month() == 12 {
                    (today.year() + 1, 1)
                } else {
                    (today.year(), today.month() + 1)
                };
                clamp_ymd(next_year, next_month, origin.day()).unwrap_or(this_month)
            }
        }
    }
}

pub fn evaluate(countdown: &Countdown, today: NaiveDate) -> Option<CountdownSummary> {
    let origin_date = time::parse_date(&countdown.target_date)?;
    let effective_date = next_occurrence(origin_date, countdown.repeat, today);
    let delta_days = (effective_date - today).num_days();
    let phase = match delta_days.cmp(&0) {
        Ordering::Equal => CountdownPhase::Today,
        Ordering::Greater => CountdownPhase::Upcoming,
        Ordering::Less => CountdownPhase::Elapsed,
    };
    let anniversary_years = (countdown.repeat == CountdownRepeat::Yearly
        && effective_date.year() > origin_date.year())
    .then(|| (effective_date.year() - origin_date.year()) as u32);
    Some(CountdownSummary {
        origin_date,
        effective_date,
        delta_days,
        phase,
        anniversary_years,
    })
}

pub fn is_live(countdown: &Countdown) -> bool {
    countdown.deleted_at.is_none() && countdown.archived_at.is_none()
}

pub fn occurs_on(countdown: &Countdown, date: NaiveDate) -> bool {
    let Some(origin) = time::parse_date(&countdown.target_date) else {
        return false;
    };
    match countdown.repeat {
        CountdownRepeat::Once => date == origin,
        CountdownRepeat::Yearly => {
            date >= origin && clamp_ymd(date.year(), origin.month(), origin.day()) == Some(date)
        }
        CountdownRepeat::Monthly => {
            date >= origin && clamp_ymd(date.year(), date.month(), origin.day()) == Some(date)
        }
    }
}

fn phase_rank(phase: CountdownPhase) -> u8 {
    match phase {
        CountdownPhase::Today => 0,
        CountdownPhase::Upcoming => 1,
        CountdownPhase::Elapsed => 2,
    }
}

pub fn compare_entries(
    a: (&Countdown, &CountdownSummary),
    b: (&Countdown, &CountdownSummary),
) -> Ordering {
    b.0.pinned
        .cmp(&a.0.pinned)
        .then_with(|| phase_rank(a.1.phase).cmp(&phase_rank(b.1.phase)))
        .then_with(|| a.1.abs_days().cmp(&b.1.abs_days()))
        .then_with(|| a.0.title.cmp(&b.0.title))
        .then_with(|| a.0.id.cmp(&b.0.id))
}

pub fn sorted_live(data: &AgendaData, today: NaiveDate) -> Vec<(&Countdown, CountdownSummary)> {
    let mut items: Vec<(&Countdown, CountdownSummary)> = data
        .countdowns
        .iter()
        .filter(|countdown| is_live(countdown))
        .filter_map(|countdown| evaluate(countdown, today).map(|summary| (countdown, summary)))
        .collect();
    items.sort_by(|a, b| compare_entries((a.0, &a.1), (b.0, &b.1)));
    items
}

pub fn featured(data: &AgendaData, today: NaiveDate) -> Option<(&Countdown, CountdownSummary)> {
    sorted_live(data, today).into_iter().next()
}

pub fn on_date(
    data: &AgendaData,
    date: NaiveDate,
    today: NaiveDate,
) -> Vec<(&Countdown, CountdownSummary)> {
    let mut items: Vec<(&Countdown, CountdownSummary)> = data
        .countdowns
        .iter()
        .filter(|countdown| is_live(countdown) && occurs_on(countdown, date))
        .filter_map(|countdown| evaluate(countdown, today).map(|summary| (countdown, summary)))
        .collect();
    items.sort_by(|a, b| compare_entries((a.0, &a.1), (b.0, &b.1)));
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(value: &str) -> NaiveDate {
        time::parse_date(value).unwrap()
    }

    fn make(
        id: &str,
        title: &str,
        target_date: &str,
        repeat: CountdownRepeat,
        pinned: bool,
    ) -> Countdown {
        Countdown {
            id: id.into(),
            title: title.into(),
            target_date: target_date.into(),
            repeat,
            pinned,
            ..Default::default()
        }
    }

    #[test]
    fn one_time_countdown_handles_upcoming_today_and_elapsed() {
        let today = day("2026-11-23");
        let upcoming = evaluate(
            &make("cd-1", "圣诞", "2026-12-25", CountdownRepeat::Once, false),
            today,
        )
        .unwrap();
        assert_eq!(upcoming.phase, CountdownPhase::Upcoming);
        assert_eq!(upcoming.delta_days, 32);
        assert_eq!(upcoming.anniversary_years, None);

        let now = evaluate(
            &make("cd-2", "发布日", "2026-11-23", CountdownRepeat::Once, false),
            today,
        )
        .unwrap();
        assert_eq!(now.phase, CountdownPhase::Today);
        assert_eq!(now.delta_days, 0);

        let elapsed = evaluate(
            &make("cd-3", "毕业", "2026-06-30", CountdownRepeat::Once, false),
            today,
        )
        .unwrap();
        assert_eq!(elapsed.phase, CountdownPhase::Elapsed);
        assert_eq!(elapsed.delta_days, -146);
        assert_eq!(elapsed.abs_days(), 146);
    }

    #[test]
    fn yearly_and_monthly_repeats_roll_over_and_clamp_leap_or_short_months() {
        let today = day("2026-03-01");
        let leap = evaluate(
            &make(
                "cd-leap",
                "闰日纪念",
                "2024-02-29",
                CountdownRepeat::Yearly,
                false,
            ),
            today,
        )
        .unwrap();
        assert_eq!(leap.effective_date, day("2027-02-28"));
        assert_eq!(leap.phase, CountdownPhase::Upcoming);
        assert_eq!(leap.anniversary_years, Some(3));

        let monthly = evaluate(
            &make(
                "cd-rent",
                "月底结算",
                "2026-01-31",
                CountdownRepeat::Monthly,
                false,
            ),
            day("2026-02-15"),
        )
        .unwrap();
        assert_eq!(monthly.effective_date, day("2026-02-28"));
        assert_eq!(monthly.delta_days, 13);

        let monthly_next = evaluate(
            &make(
                "cd-rent",
                "月底结算",
                "2026-01-31",
                CountdownRepeat::Monthly,
                false,
            ),
            day("2026-12-31"),
        )
        .unwrap();
        assert_eq!(monthly_next.phase, CountdownPhase::Today);

        let roll_year = evaluate(
            &make(
                "cd-bill",
                "账单日",
                "2026-01-10",
                CountdownRepeat::Monthly,
                false,
            ),
            day("2026-12-15"),
        )
        .unwrap();
        assert_eq!(roll_year.effective_date, day("2027-01-10"));
    }

    #[test]
    fn sorted_live_orders_pinned_then_today_upcoming_elapsed() {
        let today = day("2026-11-23");
        let data = AgendaData {
            countdowns: vec![
                make(
                    "cd-past",
                    "过去",
                    "2026-11-10",
                    CountdownRepeat::Once,
                    false,
                ),
                make("cd-far", "较远", "2026-12-30", CountdownRepeat::Once, false),
                make(
                    "cd-near",
                    "较近",
                    "2026-11-26",
                    CountdownRepeat::Once,
                    false,
                ),
                make(
                    "cd-today",
                    "今天",
                    "2026-11-23",
                    CountdownRepeat::Once,
                    false,
                ),
                make("cd-pin", "置顶", "2027-06-07", CountdownRepeat::Once, true),
                Countdown {
                    id: "cd-del".into(),
                    title: "已删除".into(),
                    target_date: "2026-11-24".into(),
                    deleted_at: Some("2026-11-20T00:00:00Z".into()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let ids: Vec<&str> = sorted_live(&data, today)
            .into_iter()
            .map(|(c, _)| c.id.as_str())
            .collect();
        assert_eq!(
            ids,
            vec!["cd-pin", "cd-today", "cd-near", "cd-far", "cd-past"]
        );
        assert_eq!(featured(&data, today).unwrap().0.id, "cd-pin");
    }

    #[test]
    fn occurs_on_matches_once_monthly_and_yearly_for_calendar() {
        let once = make("cd-1", "考研", "2026-12-20", CountdownRepeat::Once, false);
        assert!(occurs_on(&once, day("2026-12-20")));
        assert!(!occurs_on(&once, day("2027-12-20")));

        let bday = make("cd-2", "生日", "2000-05-20", CountdownRepeat::Yearly, false);
        assert!(occurs_on(&bday, day("2026-05-20")));
        assert!(!occurs_on(&bday, day("1999-05-20")));

        let pay = make(
            "cd-3",
            "发薪",
            "2026-01-31",
            CountdownRepeat::Monthly,
            false,
        );
        assert!(occurs_on(&pay, day("2026-02-28")));
        assert!(occurs_on(&pay, day("2026-04-30")));
        assert!(!occurs_on(&pay, day("2026-03-30")));
    }
}
