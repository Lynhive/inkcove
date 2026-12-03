//! 日程展示元数据与空闲时间段计算辅助函数。
use super::*;

/// 工作日时段外的遮罩用到的 `(开始分钟, 结束分钟)`。
pub fn work_minutes(data: &AgendaData) -> (i64, i64) {
    let parse = |s: &str, d: i64| {
        at::parse_hm(s)
            .map(|t| at::minute_of_day(NaiveDate::MIN.and_time(t)) as i64)
            .unwrap_or(d)
    };
    (
        parse(&data.settings.work_start, 9 * 60),
        parse(&data.settings.work_end, 22 * 60),
    )
}

/// 任务一行的元信息：截止、优先级、估时、已排情况、步骤。
pub fn task_meta(
    data: &AgendaData,
    task: &core::Task,
    now: NaiveDateTime,
) -> Vec<(String, Option<u32>)> {
    visual::task_meta(data, task, now)
}

/// 给面板和清单用的空闲时段：下一段可放下 `minutes` 的空闲。
pub fn next_free(
    data: &AgendaData,
    date: NaiveDate,
    now: NaiveDateTime,
    minutes: i64,
) -> Option<(NaiveDateTime, NaiveDateTime)> {
    for offset in 0..14 {
        let day = at::add_days(date, offset);
        if let Some(slot) = planner::free_slots(data, day, now, None, minutes)
            .into_iter()
            .next()
        {
            return Some((slot.start, slot.start + chrono::Duration::minutes(minutes)));
        }
    }
    None
}
