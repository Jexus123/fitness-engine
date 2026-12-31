use super::*;
use xh_model::model::{date_to_day_number, day_number_to_date};
/// Parse "YYYY-MM-DD[T ]HH:MM:SS" with optional Z or ±HH:MM / ±HHMM offset
/// into epoch seconds (a missing offset is treated as the naive clock).
pub fn parse_timestamp(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.len() < 19 {
        return None;
    }
    let date = &s[..10];
    let day = date_to_day_number(date)?;
    let time = &s[11..19];
    let (hh, mm, ss): (i64, i64, i64) = (
        time.get(0..2)?.parse().ok()?,
        time.get(3..5)?.parse().ok()?,
        time.get(6..8)?.parse().ok()?,
    );
    if !(0..=23).contains(&hh) || !(0..=59).contains(&mm) || !(0..=59).contains(&ss) {
        return None;
    }
    let mut epoch = day * 86400 + hh * 3600 + mm * 60 + ss;
    let rest = s[19..].trim();
    if rest.starts_with('+') || rest.starts_with('-') {
        let sign: i64 = if rest.starts_with('-') { -1 } else { 1 };
        let digits: String = rest[1..].chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.len() >= 4 {
            let oh: i64 = digits[..2].parse().ok()?;
            let om: i64 = digits[2..4].parse().ok()?;
            epoch -= sign * (oh * 3600 + om * 60);
        }
    }
    Some(epoch)
}

/// Local calendar date (YYYY-MM-DD) of a timestamp: the date as written,
/// in the timestamp's own offset — how HealthKit/Health Connect day
/// bucketing works.
pub fn timestamp_date(s: &str) -> Option<String> {
    let d = s.trim().get(..10)?;
    date_to_day_number(d)?;
    Some(d.to_string())
}

pub(crate) fn valid_timestamp(s: &str) -> bool {
    parse_timestamp(s).is_some()
}

// ---------------- kinds ----------------


/// Date arithmetic helper used by servers/tests: add days to YYYY-MM-DD.
pub fn add_days(date: &str, days: i64) -> Option<String> {
    date_to_day_number(date).map(|n| day_number_to_date(n + days))
}

// ---------------- Apple Health export.xml import ----------------

