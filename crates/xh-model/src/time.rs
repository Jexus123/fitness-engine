//! Typed timestamps (FND-03). [`Timestamp`] is an instant (`unix_ms`)
//! plus the fixed offset (`offset_min`) it was written with, so
//! `local_date` is deterministic across DST and offsets. Parsing is
//! civil-date arithmetic (Howard Hinnant's days-from-civil algorithms),
//! no clock reads inside core (G-11): callers pass time in.

use crate::error::HealthError;
use serde::{Deserialize, Serialize};

/// A calendar date (proleptic Gregorian).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Date {
    /// Full year, e.g. 2026.
    pub y: i32,
    /// Month 1..=12.
    pub m: u8,
    /// Day of month 1..=31.
    pub d: u8,
}

impl Date {
    /// True when the date exists on the Gregorian calendar.
    pub fn is_valid(&self) -> bool {
        if !(1..=12).contains(&self.m) || self.d == 0 {
            return false;
        }
        self.d <= days_in_month(self.y, self.m)
    }

    /// Days since 1970-01-01 (can be negative).
    pub fn to_day_number(&self) -> i64 {
        days_from_civil(self.y, self.m as i64, self.d as i64)
    }

    /// The date `n` days after this one (negative `n` goes backwards).
    #[must_use]
    pub fn add_days(&self, n: i64) -> Date {
        civil_from_days(self.to_day_number() + n)
    }
}

/// Days in a Gregorian month (February honours leap years).
pub fn days_in_month(y: i32, m: u8) -> u8 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// Days from civil date (Hinnant), days since 1970-01-01.
pub fn days_from_civil(y: i32, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y as i64 - 1 } else { y as i64 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Inverse of [`days_from_civil`].
pub fn civil_from_days(z: i64) -> Date {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    Date {
        y: (if m <= 2 { y + 1 } else { y }) as i32,
        m: m as u8,
        d: d as u8,
    }
}

/// An instant with its writing offset. `unix_ms` is milliseconds since
/// 1970-01-01T00:00:00Z; `offset_min` is minutes east of UTC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Timestamp {
    /// Milliseconds since the Unix epoch (UTC).
    pub unix_ms: i64,
    /// Fixed UTC offset in minutes (e.g. +60 for Lagos, -300 for EST).
    pub offset_min: i16,
}

fn parse_err(at: u64, msg: &str) -> HealthError {
    HealthError::Parse {
        format: "rfc3339",
        at,
        msg: msg.to_string(),
    }
}

impl Timestamp {
    /// Parse `YYYY-MM-DD[T| ]HH:MM:SS[.fff][Z|±HH:MM|±HHMM]`.
    /// A missing offset is treated as UTC (offset 0), matching the
    /// legacy `parse_timestamp` naive-clock convention.
    ///
    /// Formula: days via [`days_from_civil`], then
    /// `unix = days*86_400 + h*3600 + min*60 + s - offset`.
    ///
    /// # Errors
    ///
    /// Returns [`HealthError::Parse`] when the input is not a valid
    /// RFC 3339 date-time in an accepted shape.
    pub fn parse_rfc3339(s: &str) -> Result<Timestamp, HealthError> {
        let b = s.as_bytes();
        let digit = |i: usize| -> Result<i64, HealthError> {
            match b.get(i) {
                Some(c) if c.is_ascii_digit() => Ok((c - b'0') as i64),
                _ => Err(parse_err(i as u64, "expected digit")),
            }
        };
        let two = |i: usize| -> Result<i64, HealthError> { Ok(digit(i)? * 10 + digit(i + 1)?) };
        if b.len() < 19 {
            return Err(parse_err(b.len() as u64, "timestamp too short"));
        }
        let year = (digit(0)? * 1000 + digit(1)? * 100 + digit(2)? * 10 + digit(3)?) as i32;
        if b[4] != b'-'
            || b[7] != b'-'
            || (b[10] != b'T' && b[10] != b' ')
            || b[13] != b':'
            || b[16] != b':'
        {
            return Err(parse_err(4, "expected YYYY-MM-DD HH:MM:SS layout"));
        }
        let (month, day) = (two(5)? as u8, two(8)? as u8);
        let date = Date {
            y: year,
            m: month,
            d: day,
        };
        if !date.is_valid() {
            return Err(parse_err(0, "invalid calendar date"));
        }
        let (hh, mm, ss) = (two(11)?, two(14)?, two(17)?);
        if hh > 23 || mm > 59 || ss > 60 {
            return Err(parse_err(11, "time of day out of range"));
        }
        let mut idx = 19usize;
        let mut frac_ms: i64 = 0;
        if b.get(idx) == Some(&b'.') {
            idx += 1;
            let mut digits = 0;
            let mut scale: i64 = 100;
            while let Some(c) = b.get(idx) {
                if !c.is_ascii_digit() {
                    break;
                }
                if digits < 3 {
                    frac_ms += (c - b'0') as i64 * scale;
                    scale /= 10;
                }
                digits += 1;
                idx += 1;
            }
            if digits == 0 {
                return Err(parse_err(idx as u64, "empty fractional seconds"));
            }
        }
        let mut offset_min: i16 = 0;
        match b.get(idx) {
            None => {}
            Some(b'Z' | b'z') => {
                idx += 1;
            }
            Some(b'+' | b'-') => {
                let sign: i64 = if b[idx] == b'-' { -1 } else { 1 };
                idx += 1;
                let oh = two(idx)?;
                idx += 2;
                if b.get(idx) == Some(&b':') {
                    idx += 1;
                }
                let om = two(idx)?;
                idx += 2;
                if oh > 23 || om > 59 {
                    return Err(parse_err(idx as u64, "offset out of range"));
                }
                offset_min = (sign * (oh * 60 + om)) as i16;
            }
            Some(_) => return Err(parse_err(idx as u64, "unexpected trailing characters")),
        }
        if idx != b.len() {
            return Err(parse_err(idx as u64, "trailing characters after timestamp"));
        }
        let local_secs = date.to_day_number() * 86_400 + hh * 3600 + mm * 60 + ss;
        let unix_secs = local_secs - offset_min as i64 * 60;
        Ok(Timestamp {
            unix_ms: unix_secs * 1000 + frac_ms,
            offset_min,
        })
    }

    /// The calendar date at this timestamp's own offset.
    pub fn local_date(&self) -> Date {
        let local_ms = self.unix_ms + self.offset_min as i64 * 60_000;
        civil_from_days(local_ms.div_euclid(86_400_000))
    }

    /// Milliseconds since the Unix epoch (UTC).
    pub fn unix_ms(&self) -> i64 {
        self.unix_ms
    }

    /// Build from epoch milliseconds and a fixed offset.
    pub fn from_unix_ms(unix_ms: i64, offset_min: i16) -> Timestamp {
        Timestamp {
            unix_ms,
            offset_min,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_offsets_and_local_dates() {
        let lagos = Timestamp::parse_rfc3339("2026-01-01T00:30:00+01:00").unwrap();
        assert_eq!(lagos.offset_min, 60);
        assert_eq!(
            lagos.local_date(),
            Date {
                y: 2026,
                m: 1,
                d: 1
            }
        );
        // Same instant written in UTC falls on the previous local day.
        let utc = Timestamp::parse_rfc3339("2025-12-31T23:30:00Z").unwrap();
        assert_eq!(lagos.unix_ms, utc.unix_ms);
        assert_eq!(
            utc.local_date(),
            Date {
                y: 2025,
                m: 12,
                d: 31
            }
        );
        let est = Timestamp::parse_rfc3339("2026-07-01T12:00:00-05:00").unwrap();
        assert_eq!(est.offset_min, -300);
        assert_eq!(est.local_date().d, 1);
        let naive = Timestamp::parse_rfc3339("2026-07-01 12:00:00").unwrap();
        assert_eq!(naive.offset_min, 0);
        let frac = Timestamp::parse_rfc3339("2026-07-01T12:00:00.250+01:00").unwrap();
        assert_eq!(frac.unix_ms % 1000, 250);
        let compact = Timestamp::parse_rfc3339("2026-07-01T12:00:00+0100").unwrap();
        assert_eq!(compact.offset_min, 60);
    }

    #[test]
    fn dst_offsets_give_correct_instant_and_local_date() {
        // Same local wall clock, summer (-04:00) vs winter (-05:00):
        // local_date follows the written date in both cases, and the
        // UTC instants differ by exactly the one-hour offset gap.
        let summer = Timestamp::parse_rfc3339("2026-07-01T01:30:00-04:00").unwrap();
        let winter = Timestamp::parse_rfc3339("2026-01-01T01:30:00-05:00").unwrap();
        assert_eq!(summer.offset_min, -240);
        assert_eq!(winter.offset_min, -300);
        assert_eq!(
            summer.local_date(),
            Date {
                y: 2026,
                m: 7,
                d: 1
            }
        );
        assert_eq!(
            winter.local_date(),
            Date {
                y: 2026,
                m: 1,
                d: 1
            }
        );
        let summer_same_wall_winter_offset =
            Timestamp::parse_rfc3339("2026-07-01T01:30:00-05:00").unwrap();
        assert_eq!(
            summer.unix_ms - summer_same_wall_winter_offset.unix_ms,
            -3_600_000
        );
        assert_eq!(
            summer_same_wall_winter_offset.local_date(),
            summer.local_date()
        );
    }

    #[test]
    fn rejects_garbage() {
        assert!(Timestamp::parse_rfc3339("2026-02-30T00:00:00Z").is_err());
        assert!(Timestamp::parse_rfc3339("not a timestamp").is_err());
        assert!(Timestamp::parse_rfc3339("2026-01-01T25:00:00Z").is_err());
        assert!(Timestamp::parse_rfc3339("2026-01-01T00:00:00Zjunk").is_err());
        assert!(Timestamp::parse_rfc3339("2026-01-01").is_err());
    }

    #[test]
    fn civil_round_trip_and_add_days() {
        for (y, m, d) in [(1970, 1, 1), (2026, 12, 31), (2000, 2, 29), (1900, 3, 1)] {
            let date = Date { y, m, d };
            assert!(date.is_valid());
            assert_eq!(civil_from_days(date.to_day_number()), date);
        }
        let nye = Date {
            y: 2026,
            m: 12,
            d: 31,
        };
        assert_eq!(
            nye.add_days(1),
            Date {
                y: 2027,
                m: 1,
                d: 1
            }
        );
        assert_eq!(
            Date {
                y: 2027,
                m: 1,
                d: 1
            }
            .add_days(-1),
            nye
        );
        assert!(!Date {
            y: 2026,
            m: 2,
            d: 29
        }
        .is_valid());
    }
}
