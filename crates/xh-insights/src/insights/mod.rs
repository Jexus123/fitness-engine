//! Derived health insights (v0.8, FND-01 split): sleep score, baselines,
//! readiness, load, bp, glucose, mobility, sleep vitals, coverage,
//! correlations, hearing, body comp, race, mental, meds, labs, goals,
//! sensor, longevity, cycle, rules and report submodules. Public API
//! unchanged (re-exports below). PHQ-9 safety rule (G-07) lives in
//! mental.rs / MHL-01 and is guarded by tests.

use xh_health::auth::sha256_hex;
use xh_health::health::{
    daily_series, parse_timestamp, timestamp_date, validate_sample, HealthCharacteristics,
    HealthKind, HealthSample, HealthWorkout, SleepSession, SleepStageKind,
};
use xh_model::model::{date_to_day_number, date_weekday, day_number_to_date};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub mod baselines;
pub mod body_comp;
pub mod bp;
pub mod correlations;
pub mod coverage;
pub mod cycle;
pub mod glucose;
pub mod goals;
pub mod hearing;
pub mod labs;
pub mod load;
pub mod longevity;
pub mod meds;
pub mod mental;
pub mod mobility;
pub mod race;
pub mod readiness;
pub mod report;
pub mod rules;
pub mod sensor;
pub mod sleep_score;
pub mod sleep_vitals;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests2;

fn mean(xs: &[f64]) -> Option<f64> {
    if xs.is_empty() {
        None
    } else {
        Some(xs.iter().sum::<f64>() / xs.len() as f64)
    }
}
fn median(xs: &[f64]) -> Option<f64> {
    if xs.is_empty() {
        return None;
    }
    let mut v: Vec<f64> = xs.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = v.len();
    Some(if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    })
}
fn stddev(xs: &[f64]) -> Option<f64> {
    let m = mean(xs)?;
    if xs.len() < 2 {
        return Some(0.0);
    }
    Some((xs.iter().map(|x| (x - m) * (x - m)).sum::<f64>() / xs.len() as f64).sqrt())
}
/// 0..1 ramp: 0 at/below `lo`, 1 at/above `hi` (lo < hi).
fn ramp(x: f64, lo: f64, hi: f64) -> f64 {
    if hi <= lo {
        return 1.0;
    }
    ((x - lo) / (hi - lo)).clamp(0.0, 1.0)
}
/// Inverse ramp: 1 at/below `good`, 0 at/above `bad` (good < bad).
fn inv_ramp(x: f64, good: f64, bad: f64) -> f64 {
    1.0 - ramp(x, good, bad)
}
fn daynum(date: &str) -> Option<i64> {
    date_to_day_number(date)
}
fn daily_map(samples: &[HealthSample], kind: HealthKind) -> BTreeMap<String, f64> {
    daily_series(samples, kind).into_iter().collect()
}
fn window_values(
    map: &BTreeMap<String, f64>,
    end_day: i64,
    from_offset: i64,
    to_offset: i64,
) -> Vec<f64> {
    map.iter()
        .filter_map(|(d, v)| {
            let n = daynum(d)?;
            let off = n - end_day;
            if off >= from_offset && off <= to_offset {
                Some(*v)
            } else {
                None
            }
        })
        .collect()
}
fn latest_data_day(samples: &[HealthSample], sleeps: &[SleepSession]) -> Option<i64> {
    let mut best: Option<i64> = None;
    for s in samples {
        if let Some(d) = s.start_at.get(..10) {
            if let Some(n) = daynum(d) {
                best = Some(best.map_or(n, |b| b.max(n)));
            }
        }
    }
    for s in sleeps {
        if let Some(d) = timestamp_date(&s.end_at) {
            if let Some(n) = daynum(&d) {
                best = Some(best.map_or(n, |b| b.max(n)));
            }
        }
    }
    best
}
fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}
fn dedup_ext(source: &str, external_id: &Option<String>, fallback: String) -> String {
    if let Some(ext) = external_id {
        if !ext.trim().is_empty() {
            let src = if source.trim().is_empty() {
                "unknown"
            } else {
                source.trim()
            };
            return format!("ext:{}:{}", src, sha256_hex(ext.as_bytes()));
        }
    }
    sha256_hex(fallback.as_bytes())
}
fn valid_ts(s: &str) -> bool {
    parse_timestamp(s).is_some()
}

// ---------------- sleep score & consistency ----------------


pub(crate) use baselines::{hrv_daily, hrv_daily_like_for_like};
pub(crate) use load::workout_load_minutes;
pub use baselines::{personal_baselines, Baseline};
pub use body_comp::{body_comp_trends, BodyCompTrend};
pub use bp::{bp_protocol, BpProtocol};
pub use correlations::{correlations, Correlation};
pub use coverage::{coverage_score, Coverage};
pub use cycle::{cycle_analysis, CycleAnalysis, OvulationEstimate};
pub use glucose::{glucose_tir, GlucoseTir};
pub use goals::{evaluate_goals, validate_goal, GoalStatus, HealthGoal};
pub use hearing::{hearing_dose, HearingDose};
pub use labs::{lab_trends, validate_lab, LabResult, LabTrend};
pub use load::{
    resting_hr_baseline, training_load, training_load_with_context, TrainingLoad,
};
pub use longevity::{longevity, LongevityCategory, LongevityReport};
pub use meds::{
    adherence, validate_dose, validate_medication, Adherence, Medication, MedicationDose,
};
pub use mental::{
    assessment_band, validate_assessment, MentalAssessment, PHQ9_SAFETY_MESSAGE,
};
pub use mobility::{mobility_trends, MobilityTrend};
pub use race::{
    daniels_gilbert_cost_ml_kg_min, daniels_gilbert_pct, daniels_gilbert_time_min,
    race_predictor, race_predictor_from_workouts, riegel_time_min, RacePrediction,
    RacePredictor,
};
pub use readiness::{readiness, Readiness, ReadinessContributor};
pub use report::{build_insights, validate_health_sample, InsightsReport};
pub use rules::{rule_insights, Insight};
pub use sensor::{
    validate_sensor_record, SensorRecord, SENSOR_PROVENANCES, SENSOR_RECORD_KINDS,
};
pub use sleep_score::{
    sleep_consistency, sleep_score_for, sleep_scores, SleepConsistency, SleepScore,
};
pub use sleep_vitals::{sleep_vitals, SleepVitals};
