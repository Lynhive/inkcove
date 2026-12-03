//! Standard-library time conversions shared by platform and application crates.

use std::time::{SystemTime, UNIX_EPOCH};

/// Convert a `SystemTime` to Unix milliseconds, returning `None` before the epoch.
pub fn system_time_millis_u128(time: SystemTime) -> Option<u128> {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_millis())
}

/// Convert a `SystemTime` to Unix milliseconds using the existing signed field width.
pub fn system_time_millis_i64(time: SystemTime) -> Option<i64> {
    system_time_millis_u128(time).map(|millis| millis as i64)
}

/// Convert a `SystemTime` to Unix nanoseconds using the existing signed field width.
pub fn system_time_nanos_i64(time: SystemTime) -> Option<i64> {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_nanos() as i64)
}

/// Convert a `SystemTime` to Unix seconds using the existing signed field width.
pub fn system_time_secs_i64(time: SystemTime) -> Option<i64> {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_secs() as i64)
}

/// Current Unix milliseconds, or zero if the system clock is before the epoch.
pub fn unix_now_millis_i64() -> i64 {
    system_time_millis_i64(SystemTime::now()).unwrap_or_default()
}

/// Current Unix nanoseconds, or zero if the system clock is before the epoch.
pub fn unix_now_nanos_i64() -> i64 {
    system_time_nanos_i64(SystemTime::now()).unwrap_or_default()
}

/// Current Unix seconds, or zero if the system clock is before the epoch.
pub fn unix_now_secs_i64() -> i64 {
    system_time_secs_i64(SystemTime::now()).unwrap_or_default()
}
