use super::{daily_series, timestamp_date, HealthKind, HealthSample, HealthWorkout, SleepSession};
use serde::Serialize;
use std::collections::BTreeSet;
use xh_model::model::date_to_day_number;
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HealthTrend {
    pub kind: HealthKind,
    /// Apple-style window: mean of daily values over the last 90 days.
    pub recent_avg: Option<f64>,
    pub recent_days: usize,
    /// Mean of daily values over the 365 days before that window.
    pub prior_avg: Option<f64>,
    pub prior_days: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pct_change: Option<f64>,
    /// Apple only surfaces trends after ~180 days of history; mirrored here
    /// so callers do not present noise as a coaching insight.
    pub available: bool,
}

/// Trend over daily values with Apple-like windows (90 days vs the prior
/// 365 days), anchored at `end_date` (defaults to the latest sample day).
pub fn trend_for_kind(
    samples: &[HealthSample],
    kind: HealthKind,
    end_date: Option<&str>,
) -> HealthTrend {
    let series = daily_series(samples, kind);
    let end_n = end_date
        .and_then(date_to_day_number)
        .or_else(|| series.last().and_then(|(d, _)| date_to_day_number(d)));
    let (mut recent, mut prior) = (Vec::new(), Vec::new());
    if let Some(end) = end_n {
        for (date, v) in &series {
            let Some(n) = date_to_day_number(date) else {
                continue;
            };
            if n > end {
                continue;
            }
            if n > end - 90 {
                recent.push(*v);
            } else if n > end - 90 - 365 {
                prior.push(*v);
            }
        }
    }
    let mean = |xs: &[f64]| {
        if xs.is_empty() {
            None
        } else {
            Some(xs.iter().sum::<f64>() / xs.len() as f64)
        }
    };
    let (ra, pa) = (mean(&recent), mean(&prior));
    let pct = match (ra, pa) {
        (Some(r), Some(p)) if p != 0.0 => Some((r - p) / p.abs() * 100.0),
        _ => None,
    };
    HealthTrend {
        kind,
        recent_avg: ra,
        recent_days: recent.len(),
        prior_avg: pa,
        prior_days: prior.len(),
        pct_change: pct,
        available: recent.len() + prior.len() >= 180 || (recent.len() >= 28 && prior.len() >= 28),
    }
}

/// Per-day rollup across kinds, plus the latest sleep session ending that
/// day. Interval kinds sum; vitals average (latest reading also kept).
#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct DayHealthSummary {
    pub date: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub steps: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub distance_m: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_energy_kcal: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub basal_energy_kcal: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exercise_min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stand_min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flights_climbed: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub push_count: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mindful_min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heart_rate_avg_bpm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resting_heart_rate_bpm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hrv_sdnn_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hrv_rmssd_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub respiratory_rate_per_min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spo2_percent_avg: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spo2_percent_latest: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blood_pressure_systolic_avg: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blood_pressure_diastolic_avg: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blood_glucose_mmol_l_avg: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blood_glucose_mmol_l_latest: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body_temperature_c_latest: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skin_temperature_c_avg: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body_mass_kg_latest: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body_fat_percent_latest: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vo2_max_latest: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dietary_energy_kcal: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hydration_ml: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub elevation_gained_m: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sleep_minutes: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sleep_deep_minutes: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sleep_rem_minutes: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sleep_core_minutes: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sleep_efficiency: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workouts: Option<usize>,
}

pub(crate) fn avg_of(samples: &[HealthSample], kind: HealthKind, date: &str) -> Option<f64> {
    let vals: Vec<f64> = samples
        .iter()
        .filter(|s| s.kind == kind && timestamp_date(&s.start_at).as_deref() == Some(date))
        .map(|s| s.value)
        .collect();
    if vals.is_empty() {
        None
    } else {
        Some(vals.iter().sum::<f64>() / vals.len() as f64)
    }
}
pub(crate) fn sum_of(samples: &[HealthSample], kind: HealthKind, date: &str) -> Option<f64> {
    let vals: Vec<f64> = samples
        .iter()
        .filter(|s| s.kind == kind && timestamp_date(&s.start_at).as_deref() == Some(date))
        .map(|s| s.value)
        .collect();
    if vals.is_empty() {
        None
    } else {
        Some(vals.iter().sum())
    }
}
pub(crate) fn latest_of(
    samples: &[HealthSample],
    kind: HealthKind,
    date: Option<&str>,
) -> Option<f64> {
    samples
        .iter()
        .filter(|s| {
            s.kind == kind && date.is_none_or(|d| timestamp_date(&s.start_at).as_deref() == Some(d))
        })
        .max_by(|a, b| a.start_at.cmp(&b.start_at))
        .map(|s| s.value)
}

pub fn day_summary(
    samples: &[HealthSample],
    sleeps: &[SleepSession],
    workouts: &[HealthWorkout],
    date: &str,
) -> DayHealthSummary {
    use HealthKind::{
        ActiveEnergy, BasalEnergy, BloodGlucose, BloodPressure, BodyFatPercent, BodyMass,
        BodyTemperature, DietaryEnergy, Distance, ElevationGained, ExerciseTime, FlightsClimbed,
        HeartRate, HrvRmssd, HrvSdnn, Hydration, MindfulMinutes, OxygenSaturation, PushCount,
        RespiratoryRate, RestingHeartRate, SkinTemperature, StandTime, Steps, Vo2Max,
    };
    let bp: Vec<&HealthSample> = samples
        .iter()
        .filter(|s| s.kind == BloodPressure && timestamp_date(&s.start_at).as_deref() == Some(date))
        .collect();
    let (sys_avg, dia_avg) = if bp.is_empty() {
        (None, None)
    } else {
        let n = bp.len() as f64;
        (
            Some(bp.iter().map(|s| s.value).sum::<f64>() / n),
            Some(
                bp.iter().filter_map(|s| s.value2).sum::<f64>()
                    / bp.iter().filter(|s| s.value2.is_some()).count().max(1) as f64,
            ),
        )
    };
    // Sleep belongs to the local day it ends on (the morning of waking).
    let todays_sleeps: Vec<&SleepSession> = sleeps
        .iter()
        .filter(|s| timestamp_date(&s.end_at).as_deref() == Some(date))
        .collect();
    let sleep_minutes = if todays_sleeps.is_empty() {
        None
    } else {
        Some(todays_sleeps.iter().map(|s| s.asleep_minutes()).sum())
    };
    DayHealthSummary {
        date: date.to_string(),
        steps: sum_of(samples, Steps, date),
        distance_m: sum_of(samples, Distance, date),
        active_energy_kcal: sum_of(samples, ActiveEnergy, date),
        basal_energy_kcal: sum_of(samples, BasalEnergy, date),
        exercise_min: sum_of(samples, ExerciseTime, date),
        stand_min: sum_of(samples, StandTime, date),
        flights_climbed: sum_of(samples, FlightsClimbed, date),
        push_count: sum_of(samples, PushCount, date),
        mindful_min: sum_of(samples, MindfulMinutes, date),
        heart_rate_avg_bpm: avg_of(samples, HeartRate, date),
        resting_heart_rate_bpm: latest_of(samples, RestingHeartRate, Some(date)),
        hrv_sdnn_ms: avg_of(samples, HrvSdnn, date),
        hrv_rmssd_ms: avg_of(samples, HrvRmssd, date),
        respiratory_rate_per_min: avg_of(samples, RespiratoryRate, date),
        spo2_percent_avg: avg_of(samples, OxygenSaturation, date),
        spo2_percent_latest: latest_of(samples, OxygenSaturation, Some(date)),
        blood_pressure_systolic_avg: sys_avg,
        blood_pressure_diastolic_avg: dia_avg,
        blood_glucose_mmol_l_avg: avg_of(samples, BloodGlucose, date),
        blood_glucose_mmol_l_latest: latest_of(samples, BloodGlucose, Some(date)),
        body_temperature_c_latest: latest_of(samples, BodyTemperature, Some(date)),
        skin_temperature_c_avg: avg_of(samples, SkinTemperature, date),
        body_mass_kg_latest: latest_of(samples, BodyMass, Some(date)),
        body_fat_percent_latest: latest_of(samples, BodyFatPercent, Some(date)),
        vo2_max_latest: latest_of(samples, Vo2Max, Some(date)),
        dietary_energy_kcal: sum_of(samples, DietaryEnergy, date),
        hydration_ml: sum_of(samples, Hydration, date),
        elevation_gained_m: sum_of(samples, ElevationGained, date),
        sleep_minutes,
        sleep_deep_minutes: if todays_sleeps.is_empty() {
            None
        } else {
            Some(todays_sleeps.iter().map(|s| s.deep_minutes()).sum())
        },
        sleep_rem_minutes: if todays_sleeps.is_empty() {
            None
        } else {
            Some(todays_sleeps.iter().map(|s| s.rem_minutes()).sum())
        },
        sleep_core_minutes: if todays_sleeps.is_empty() {
            None
        } else {
            Some(todays_sleeps.iter().map(|s| s.core_minutes()).sum())
        },
        sleep_efficiency: todays_sleeps.iter().find_map(|s| s.efficiency()),
        workouts: Some(
            workouts
                .iter()
                .filter(|w| timestamp_date(&w.start_at).as_deref() == Some(date))
                .count(),
        ),
    }
}

/// All days present in the samples/sleeps/workouts, oldest first.
pub fn all_days(
    samples: &[HealthSample],
    sleeps: &[SleepSession],
    workouts: &[HealthWorkout],
) -> Vec<DayHealthSummary> {
    let mut days = BTreeSet::<String>::new();
    for s in samples {
        if let Some(d) = timestamp_date(&s.start_at) {
            days.insert(d);
        }
    }
    for s in sleeps {
        if let Some(d) = timestamp_date(&s.end_at) {
            days.insert(d);
        }
    }
    for w in workouts {
        if let Some(d) = timestamp_date(&w.start_at) {
            days.insert(d);
        }
    }
    days.iter()
        .map(|d| day_summary(samples, sleeps, workouts, d))
        .collect()
}
