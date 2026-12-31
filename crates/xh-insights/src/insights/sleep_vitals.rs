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
pub struct SleepVitals {
    pub session_id: String,
    pub start_at: String,
    pub end_at: String,
    pub heart_rate_avg: Option<f64>,
    pub heart_rate_min: Option<f64>,
    pub spo2_avg: Option<f64>,
    pub spo2_min: Option<f64>,
    pub spo2_below_90_count: usize,
    pub respiratory_rate_avg: Option<f64>,
    pub hrv_sdnn_avg: Option<f64>,
    pub hrv_rmssd_avg: Option<f64>,
    pub note: String,
}

pub(crate) fn overlap_stats(
    samples: &[HealthSample],
    kind: HealthKind,
    a: i64,
    b: i64,
) -> (Option<f64>, Option<f64>, usize) {
    let vals: Vec<f64> = samples
        .iter()
        .filter(|s| s.kind == kind)
        .filter_map(|s| {
            let t = parse_timestamp(&s.start_at)?;
            if t >= a && t < b {
                Some(s.value)
            } else {
                None
            }
        })
        .collect();
    (
        mean(&vals).map(round1),
        vals.iter()
            .copied()
            .fold(None::<f64>, |acc, v| Some(acc.map_or(v, |m| m.min(v)))),
        vals.len(),
    )
}

pub fn sleep_vitals(samples: &[HealthSample], session: &SleepSession) -> SleepVitals {
    let (a, b) = (
        parse_timestamp(&session.start_at).unwrap_or(0),
        parse_timestamp(&session.end_at).unwrap_or(0),
    );
    let (hr_avg, hr_min, _) = overlap_stats(samples, HealthKind::HeartRate, a, b);
    let (spo2_avg, spo2_min, _) = overlap_stats(samples, HealthKind::OxygenSaturation, a, b);
    let dips = samples
        .iter()
        .filter(|s| s.kind == HealthKind::OxygenSaturation)
        .filter(|s| {
            parse_timestamp(&s.start_at)
                .map(|t| t >= a && t < b)
                .unwrap_or(false)
                && s.value < 90.0
        })
        .count();
    let (rr_avg, _, _) = overlap_stats(samples, HealthKind::RespiratoryRate, a, b);
    let (sdnn, _, _) = overlap_stats(samples, HealthKind::HrvSdnn, a, b);
    let (rmssd, _, _) = overlap_stats(samples, HealthKind::HrvRmssd, a, b);
    SleepVitals { session_id: session.id.clone(), start_at: session.start_at.clone(), end_at: session.end_at.clone(),
        heart_rate_avg: hr_avg, heart_rate_min: hr_min, spo2_avg, spo2_min, spo2_below_90_count: dips,
        respiratory_rate_avg: rr_avg, hrv_sdnn_avg: sdnn, hrv_rmssd_avg: rmssd,
        note: "computed from stored samples overlapping this sleep window; dip count is a wellness proxy only, not apnea detection".into() }
}

// ---------------- coverage ----------------

