use super::*;
use xh_health::auth::sha256_hex;
use xh_health::health::{
    daily_series, parse_timestamp, timestamp_date, validate_sample, HealthCharacteristics,
    HealthKind, HealthSample, HealthWorkout, SleepSession, SleepStageKind,
};
use xh_model::model::{date_to_day_number, date_weekday, day_number_to_date};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Coverage {
    pub window_days: i64,
    pub days: usize,
    pub sleep_days: usize,
    pub hrv_days: usize,
    pub resting_hr_days: usize,
    pub sleep_percent: f64,
    pub hrv_percent: f64,
    pub resting_hr_percent: f64,
    pub overall_percent: Option<f64>,
}

pub fn coverage_score(
    samples: &[HealthSample],
    sleeps: &[SleepSession],
    as_of_day: i64,
) -> Coverage {
    let window_days = 30i64;
    let in_window = |d: &str| {
        daynum(d)
            .map(|n| n > as_of_day - window_days && n <= as_of_day)
            .unwrap_or(false)
    };
    let mut sleep_dates: Vec<String> = Vec::new();
    for s in sleeps.iter().filter(|s| !s.is_nap) {
        if let Some(d) = timestamp_date(&s.end_at) {
            if in_window(&d) && !sleep_dates.contains(&d) {
                sleep_dates.push(d);
            }
        }
    }
    let hrv = hrv_daily(samples);
    let hrv_days = hrv.keys().filter(|d| in_window(d)).count();
    let rhr = daily_map(samples, HealthKind::RestingHeartRate);
    let resting = rhr.keys().filter(|d| in_window(d)).count();
    let pct = |n: usize| round1(n as f64 / window_days as f64 * 100.0);
    let (sp, hp, rp) = (pct(sleep_dates.len()), pct(hrv_days), pct(resting));
    Coverage {
        window_days,
        days: sleep_dates.len(),
        sleep_days: sleep_dates.len(),
        hrv_days,
        resting_hr_days: resting,
        sleep_percent: sp,
        hrv_percent: hp,
        resting_hr_percent: rp,
        overall_percent: Some(round1((sp + hp + rp) / 3.0)),
    }
}

// ---------------- correlations ----------------

