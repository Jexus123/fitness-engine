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
pub struct TrainingLoad {
    pub acute_load: f64,
    pub last_7d_load: f64,
    pub chronic_weekly_load: Option<f64>,
    pub ratio: Option<f64>,
    pub monotony: Option<f64>,
    pub strain: Option<f64>,
    pub recovery_hint_hours: Option<f64>,
    pub status: String,
    pub workouts_considered: usize,
    pub note: String,
}

/// Per-workout load. With resting HR + HRmax available this is Banister
/// TRIMP: duration_min * HRr * 0.64 * e^(1.92*HRr) (male) or
/// 0.86 * e^(1.67*HRr) (female), HRr = (HRavg - HRrest) / (HRmax - HRrest)
/// clamped to 0..=1. Without heart rate, session-RPE (Foster: RPE 0-10 x
/// minutes) is the fallback. Without either, the legacy duration x
/// intensity-factor estimate is kept only so context-free callers still
/// produce a load; the note on TrainingLoad says which basis was used.
pub(crate) fn workout_load_minutes(
    w: &HealthWorkout,
    resting_hr: Option<f64>,
    hr_max: Option<f64>,
    female: bool,
) -> f64 {
    let dur = w.duration_minutes().max(0.0);
    if dur <= 0.0 {
        return 0.0;
    }
    if let (Some(hr), Some(rest), Some(max)) = (w.avg_heart_rate_bpm, resting_hr, hr_max) {
        if max > rest && rest > 0.0 {
            let hrr = ((hr - rest) / (max - rest)).clamp(0.0, 1.0);
            let factor = if female {
                0.86 * (1.67 * hrr).exp()
            } else {
                0.64 * (1.92 * hrr).exp()
            };
            return dur * hrr * factor;
        }
    }
    if let Some(rpe) = w.rpe {
        return dur * rpe.clamp(0.0, 10.0);
    }
    let intensity = if let Some(hr) = w.avg_heart_rate_bpm {
        ((hr - 55.0) / 50.0).clamp(0.5, 2.5)
    } else if let Some(e) = w.energy_kcal {
        if dur > 0.0 {
            (e / dur / 10.0).clamp(0.4, 2.5)
        } else {
            1.0
        }
    } else {
        1.0
    };
    dur * intensity
}

/// Banister TRIMP load with an acute:chronic workload ratio built from
/// exponentially weighted moving averages (Williams et al. 2017):
/// acute EWMA lambda = 2/(7+1) = 0.25, chronic EWMA lambda = 2/(28+1).
/// ACWR = EWMA_acute / EWMA_chronic. ACWR is a guide only — its predictive
/// value is contested (Impellizzeri et al. 2020) and it is never presented
/// here as an injury prediction. `acute_load` / `chronic_weekly_load` are
/// the EWMAs expressed as weekly-equivalent load (daily EWMA x 7).
/// Monotony/strain follow Foster (population SD over the last 7 days).
pub fn training_load_with_context(
    workouts: &[HealthWorkout],
    as_of_day: i64,
    resting_hr: Option<f64>,
    hr_max: Option<f64>,
    female: bool,
) -> TrainingLoad {
    let mut daily: BTreeMap<i64, f64> = BTreeMap::new();
    let mut considered = 0usize;
    let mut last_load: Option<(i64, f64)> = None;
    for w in workouts {
        if let Some(d) = timestamp_date(&w.start_at) {
            if let Some(n) = daynum(&d) {
                if n <= as_of_day {
                    let l = workout_load_minutes(w, resting_hr, hr_max, female);
                    *daily.entry(n).or_insert(0.0) += l;
                    considered += 1;
                    last_load = Some((n, l));
                }
            }
        }
    }
    let at = |off: i64| daily.get(&(as_of_day + off)).copied().unwrap_or(0.0);
    let last7: Vec<f64> = (-6..=0).map(at).collect();
    let last7_sum: f64 = last7.iter().sum();
    // EWMA over calendar days from the first considered workout to as_of
    // (unlogged days contribute 0). Lambda_a = 0.25, lambda_c = 2/29.
    let (acute_load, chronic_weekly, ratio) = match daily.keys().min() {
        Some(&first) => {
            let (la, lc) = (2.0 / 8.0, 2.0 / 29.0);
            let (mut ea, mut ec) = (0.0f64, 0.0f64);
            let mut n = first;
            while n <= as_of_day {
                let l = daily.get(&n).copied().unwrap_or(0.0);
                ea = la * l + (1.0 - la) * ea;
                ec = lc * l + (1.0 - lc) * ec;
                n += 1;
            }
            let span_days = as_of_day - first;
            let chronic = if span_days >= 14 && ec > 0.0 {
                Some(round1(ec * 7.0))
            } else {
                None
            };
            let ratio = match chronic {
                Some(c) if c > 0.0 => Some(round1((ea / ec) * 100.0) / 100.0),
                _ => None,
            };
            (round1(ea * 7.0), chronic, ratio)
        }
        None => (0.0, None, None),
    };
    let monotony = match (mean(&last7), stddev(&last7)) {
        (Some(m), Some(sd)) if sd > 0.0 => Some(round1(m / sd)),
        _ => None,
    };
    let strain = monotony.map(|m| round1(last7_sum * m));
    let recovery_hint_hours = match last_load {
        Some((n, l)) if as_of_day - n <= 3 && l > 0.0 => Some(round1((l * 0.6).clamp(2.0, 72.0))),
        _ => None,
    };
    let status = if considered == 0 {
        "no data".to_string()
    } else if last7_sum <= 0.0 {
        "deloading / rest week".to_string()
    } else {
        match ratio {
            None => "new load (no baseline yet)".to_string(),
            Some(r) if r < 0.8 => "building".to_string(),
            Some(r) if r <= 1.3 => "steady".to_string(),
            Some(r) if r <= 1.5 => "elevated".to_string(),
            Some(_) => "spike \u{2014} ease off".to_string(),
        }
    };
    let basis = if resting_hr.is_some() && hr_max.is_some() {
        "Banister TRIMP from avg HR + resting HR + HRmax"
    } else {
        "session-RPE where logged, else duration x intensity estimate"
    };
    TrainingLoad { acute_load, last_7d_load: round1(last7_sum), chronic_weekly_load: chronic_weekly,
        ratio, monotony, strain, recovery_hint_hours, status, workouts_considered: considered,
        note: format!("load basis: {}; acute:chronic from EWMA (lambda 0.25 / 0.069) over calendar days; ACWR is a guide only (evidence contested) \u{2014} not an injury prediction. Monotony/strain follow Foster (population SD). An estimate from logged workouts only.", basis) }
}

pub fn training_load(workouts: &[HealthWorkout], as_of_day: i64) -> TrainingLoad {
    training_load_with_context(workouts, as_of_day, None, None, false)
}

/// Resting-HR baseline for TRIMP/zones context: median of daily resting HR
/// over the 28 days before `as_of_day` (excluding as_of itself).
pub fn resting_hr_baseline(samples: &[HealthSample], as_of_day: i64) -> Option<f64> {
    let map = daily_map(samples, HealthKind::RestingHeartRate);
    let vals = window_values(&map, as_of_day, -28, -1);
    if vals.len() >= 3 {
        median(&vals)
    } else {
        None
    }
}

// ---------------- blood pressure 7-day protocol ----------------

