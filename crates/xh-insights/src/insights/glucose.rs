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
pub struct GlucoseTir {
    pub readings: usize,
    pub in_range_percent: Option<f64>,
    pub below_percent: Option<f64>,
    pub above_percent: Option<f64>,
    /// % of readings below 3.0 mmol/L (Battelino 2019 target < 1%).
    pub below_3_percent: Option<f64>,
    /// % of readings above 13.9 mmol/L (Battelino 2019 target < 5%).
    pub above_13_9_percent: Option<f64>,
    pub mean_mmol_l: Option<f64>,
    pub cv_percent: Option<f64>,
    /// True when CV exceeds 36% (Battelino 2019 stability target).
    pub cv_above_36_flag: bool,
    pub enough_data: bool,
    pub note: String,
}

/// Time-in-range over stored glucose readings (mmol/L): target range
/// 3.9-10.0 (>70%), below 3.9, above 10.0, plus the Battelino 2019 bands
/// below 3.0 (target <1%) and above 13.9 (target <5%), and a CV >36% flag.
/// These are percentages of readings, not CGM wear time.
pub fn glucose_tir(samples: &[HealthSample]) -> GlucoseTir {
    let vals: Vec<f64> = samples
        .iter()
        .filter(|s| s.kind == HealthKind::BloodGlucose)
        .map(|s| s.value)
        .collect();
    let n = vals.len();
    let pct = |c: usize| Some(round1(c as f64 / n as f64 * 100.0));
    if n < 5 {
        return GlucoseTir {
            readings: n,
            in_range_percent: None,
            below_percent: None,
            above_percent: None,
            below_3_percent: None,
            above_13_9_percent: None,
            mean_mmol_l: mean(&vals).map(round1),
            cv_percent: None,
            cv_above_36_flag: false,
            enough_data: false,
            note: "not enough glucose readings yet (needs 5+)".into(),
        };
    }
    let below = vals.iter().filter(|v| **v < 3.9).count();
    let above = vals.iter().filter(|v| **v > 10.0).count();
    let inside = vals.iter().filter(|v| **v >= 3.9 && **v <= 10.0).count();
    let below3 = vals.iter().filter(|v| **v < 3.0).count();
    let above139 = vals.iter().filter(|v| **v > 13.9).count();
    let m = mean(&vals).unwrap_or(0.0);
    let cv = match stddev(&vals) {
        Some(sd) if m > 0.0 => Some(round1(sd / m * 100.0)),
        _ => None,
    };
    let cv_above_36_flag = matches!(cv, Some(c) if c > 36.0);
    GlucoseTir { readings: n, in_range_percent: pct(inside),
        below_percent: pct(below), above_percent: pct(above),
        below_3_percent: pct(below3), above_13_9_percent: pct(above139),
        mean_mmol_l: Some(round1(m)), cv_percent: cv, cv_above_36_flag, enough_data: true,
        note: "time-in-range 3.9-10.0 mmol/L target >70% (Battelino 2019); <3.0 target <1%, >13.9 target <5%, CV flag >36%. Percentages are over stored readings; samples are readings, not continuous wear time".into() }
}

// ---------------- mobility trends ----------------

