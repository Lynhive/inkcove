//! 校验工作流触发条件，并确定到期的调度时间。
use super::{Result, Trigger};
use chrono::{Datelike, FixedOffset, NaiveTime, TimeZone, Timelike, Utc};

pub(super) fn validate_trigger(trigger: &Trigger) -> Result<()> {
    match trigger {
        Trigger::Manual => Ok(()),
        Trigger::Interval { minutes } if (1..=525600).contains(minutes) => Ok(()),
        Trigger::Daily {
            time,
            utc_offset_minutes,
        }
        | Trigger::Weekly {
            time,
            utc_offset_minutes,
            ..
        } => {
            NaiveTime::parse_from_str(time, "%H:%M").map_err(|_| "时间格式应为 HH:MM")?;
            if !(-720..=840).contains(utc_offset_minutes) {
                return Err("时区偏移无效".into());
            }
            if let Trigger::Weekly { weekdays, .. } = trigger {
                if weekdays.is_empty() || weekdays.iter().any(|d| !(1..=7).contains(d)) {
                    return Err("星期取值为 1–7".into());
                }
            }
            Ok(())
        }
        _ => Err("定时触发配置无效".into()),
    }
}

pub fn due_slot(trigger: &Trigger, millis: i64) -> Option<String> {
    validate_trigger(trigger).ok()?;
    match trigger {
        Trigger::Manual => None,
        Trigger::Interval { minutes } => Some(format!(
            "interval:{}",
            millis.div_euclid(*minutes as i64 * 60000)
        )),
        Trigger::Daily {
            time,
            utc_offset_minutes,
        }
        | Trigger::Weekly {
            time,
            utc_offset_minutes,
            ..
        } => {
            let offset = FixedOffset::east_opt(*utc_offset_minutes * 60)?;
            let at = Utc
                .timestamp_millis_opt(millis)
                .single()?
                .with_timezone(&offset);
            if let Trigger::Weekly { weekdays, .. } = trigger {
                if !weekdays.contains(&at.weekday().number_from_monday()) {
                    return None;
                }
            }
            let time = NaiveTime::parse_from_str(time, "%H:%M").ok()?;
            (at.hour() * 60 + at.minute() >= time.hour() * 60 + time.minute())
                .then(|| format!("day:{}", at.date_naive()))
        }
    }
}

/// First slot boundary strictly after `millis`; missed slots are handled by `due_slot`.
pub(super) fn next_due_at(trigger: &Trigger, millis: i64) -> Option<i64> {
    validate_trigger(trigger).ok()?;
    match trigger {
        Trigger::Manual => None,
        Trigger::Interval { minutes } => {
            let period = i64::from(*minutes) * 60_000;
            millis
                .div_euclid(period)
                .checked_add(1)?
                .checked_mul(period)
        }
        Trigger::Daily {
            time,
            utc_offset_minutes,
        }
        | Trigger::Weekly {
            time,
            utc_offset_minutes,
            ..
        } => {
            let offset = FixedOffset::east_opt(*utc_offset_minutes * 60)?;
            let at = Utc
                .timestamp_millis_opt(millis)
                .single()?
                .with_timezone(&offset);
            let time = NaiveTime::parse_from_str(time, "%H:%M").ok()?;
            for days in 0..=7 {
                let date = at.date_naive().checked_add_days(chrono::Days::new(days))?;
                if let Trigger::Weekly { weekdays, .. } = trigger {
                    if !weekdays.contains(&date.weekday().number_from_monday()) {
                        continue;
                    }
                }
                let candidate = offset
                    .from_local_datetime(&date.and_time(time))
                    .single()?
                    .timestamp_millis();
                if candidate > millis {
                    return Some(candidate);
                }
            }
            None
        }
    }
}

#[cfg(test)]
mod deadline_tests {
    use super::*;

    fn millis(value: &str) -> i64 {
        chrono::DateTime::parse_from_rfc3339(value)
            .unwrap()
            .timestamp_millis()
    }

    #[test]
    fn interval_deadlines_advance_at_exact_boundaries() {
        let trigger = Trigger::Interval { minutes: 2 };
        assert_eq!(next_due_at(&trigger, 119_999), Some(120_000));
        assert_eq!(next_due_at(&trigger, 120_000), Some(240_000));
        assert_eq!(next_due_at(&trigger, -1), Some(0));
        assert_eq!(next_due_at(&Trigger::Interval { minutes: 0 }, 0), None);
        assert_eq!(next_due_at(&Trigger::Manual, 0), None);
    }

    #[test]
    fn daily_deadline_uses_the_configured_fixed_offset() {
        let trigger = Trigger::Daily {
            time: "08:30".into(),
            utc_offset_minutes: 480,
        };
        let due = millis("2026-11-30T00:30:00Z");
        assert_eq!(next_due_at(&trigger, due - 1), Some(due));
        assert_eq!(next_due_at(&trigger, due), Some(due + 86_400_000));
    }

    #[test]
    fn weekly_deadline_skips_disabled_days_and_wraps_the_week() {
        let trigger = Trigger::Weekly {
            time: "08:30".into(),
            utc_offset_minutes: 480,
            weekdays: vec![1, 5],
        };
        let monday = millis("2026-11-30T00:30:00Z");
        let friday = millis("2026-12-04T00:30:00Z");
        assert_eq!(next_due_at(&trigger, monday - 1), Some(monday));
        assert_eq!(next_due_at(&trigger, monday), Some(friday));
        assert_eq!(next_due_at(&trigger, friday), Some(monday + 7 * 86_400_000));
    }
}
