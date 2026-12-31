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
pub struct Baseline {
    pub kind: String,
    pub unit: String,
    pub latest_date: Option<String>,
    pub latest_value: Option<f64>,
    pub baseline_median: Option<f64>,
    pub baseline_days: usize,
    pub deviation_pct: Option<f64>,
    pub deviation_abs: Option<f64>,
    pub flag: Option<String>,
}

const BASELINE_KINDS: &[HealthKind] = &[
    HealthKind::HrvSdnn,
    HealthKind::HrvRmssd,
    HealthKind::RestingHeartRate,
    HealthKind::RespiratoryRate,
    HealthKind::OxygenSaturation,
    HealthKind::SkinTemperature,
    HealthKind::SleepingWristTemperature,
];

pub(crate) fn baseline_for_kind(samples: &[HealthSample], kind: HealthKind, as_of_day: i64) -> Baseline {
    let info = kind.info();
    let map = daily_map(samples, kind);
    let upto: Vec<(String, f64)> = map
        .iter()
        .filter(|(d, _)| daynum(d).map(|n| n <= as_of_day).unwrap_or(false))
        .map(|(d, v)| (d.clone(), *v))
        .collect();
    let (latest_date, latest_value) = match upto.last() {
        Some((d, v)) => (Some(d.clone()), Some(*v)),
        None => (None, None),
    };
    let (mut baseline_median, mut baseline_days, mut dev_pct, mut dev_abs, mut flag) =
        (None, 0usize, None, None, None);
    if let (Some(ld), Some(lv)) = (&latest_date, latest_value) {
        if let Some(ln) = daynum(ld) {
            let vals = window_values(&map, ln, -28, -1);
            baseline_days = vals.len();
            if vals.len() >= 7 {
                baseline_median = median(&vals);
                if let Some(bm) = baseline_median {
                    dev_abs = Some(round1(lv - bm));
                    if bm.abs() > 1e-9 {
                        dev_pct = Some(round1((lv - bm) / bm.abs() * 100.0));
                    }
                    let pct = dev_pct.unwrap_or(0.0);
                    let abs = dev_abs.unwrap();
                    flag = match kind {
                        HealthKind::HrvSdnn | HealthKind::HrvRmssd if pct <= -10.0 =>
                            Some(format!("{} is {:.1}% below your 28-day baseline ({:.1} {}) — a personal-pattern flag, not a diagnosis", info.name, pct, lv, info.unit)),
                        HealthKind::RestingHeartRate if pct >= 5.0 =>
                            Some(format!("resting heart rate is {:.1}% above your 28-day baseline ({:.1} {}) — a personal-pattern flag, not a diagnosis", pct, lv, info.unit)),
                        HealthKind::RespiratoryRate if abs >= 2.0 =>
                            Some(format!("respiratory rate is {:.1}/min from your 28-day baseline ({:.1} {}) — a personal-pattern flag, not a diagnosis", abs, lv, info.unit)),
                        HealthKind::OxygenSaturation if abs <= -2.0 =>
                            Some(format!("blood oxygen is {:.1} pts below your 28-day baseline ({:.1}%) — a personal-pattern flag, not a diagnosis", abs, lv)),
                        HealthKind::SkinTemperature | HealthKind::SleepingWristTemperature if abs.abs() >= 1.0 =>
                            Some(format!("{} deviates {:.1} degC from your 28-day baseline ({:.1} {}) — a personal-pattern flag, not a diagnosis", info.name, abs, lv, info.unit)),
                        _ => None,
                    };
                }
            }
        }
    }
    Baseline {
        kind: kind.as_str().into(),
        unit: info.unit.clone(),
        latest_date,
        latest_value: latest_value.map(round1),
        baseline_median: baseline_median.map(round1),
        baseline_days,
        deviation_pct: dev_pct,
        deviation_abs: dev_abs,
        flag,
    }
}

pub fn personal_baselines(samples: &[HealthSample], as_of_day: i64) -> Vec<Baseline> {
    BASELINE_KINDS
        .iter()
        .map(|k| baseline_for_kind(samples, *k, as_of_day))
        .collect()
}

/// HRV daily series compared like-for-like only (v0.10): SDNN and RMSSD
/// are different metrics and must never be merged into one series (the
/// old merge let same-day RMSSD silently overwrite SDNN). SDNN is
/// preferred when present (Apple Watch data); otherwise the RMSSD series
/// is used on its own. Returns (kind label, daily map).
pub(crate) fn hrv_daily_like_for_like(samples: &[HealthSample]) -> (&'static str, BTreeMap<String, f64>) {
    let sdnn = daily_map(samples, HealthKind::HrvSdnn);
    if !sdnn.is_empty() {
        return ("SDNN", sdnn);
    }
    ("RMSSD", daily_map(samples, HealthKind::HrvRmssd))
}

pub(crate) fn hrv_daily(samples: &[HealthSample]) -> BTreeMap<String, f64> {
    hrv_daily_like_for_like(samples).1
}

// ---------------- readiness ----------------

