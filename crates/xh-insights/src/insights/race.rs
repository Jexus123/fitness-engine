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
pub struct RacePrediction {
    pub label: String,
    pub distance_m: f64,
    pub minutes: f64,
    pub speed_m_s: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RacePredictor {
    pub vo2_max: Option<f64>,
    pub predictions: Vec<RacePrediction>,
    /// "daniels_gilbert_vo2_estimate" or "riegel_from_race".
    pub basis: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_distance_m: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_minutes: Option<f64>,
    pub note: String,
}

/// Daniels-Gilbert oxygen cost of running at v metres/minute:
/// cost(v) = -4.60 + 0.182258v + 0.000104v^2  (mL/kg/min).
pub fn daniels_gilbert_cost_ml_kg_min(v_m_min: f64) -> f64 {
    -4.60 + 0.182258 * v_m_min + 0.000104 * v_m_min * v_m_min
}

/// Fraction of VO2max sustainable for a race lasting t minutes:
/// pct(t) = 0.8 + 0.1894393 e^(-0.012778t) + 0.2989558 e^(-0.1932605t).
pub fn daniels_gilbert_pct(t_min: f64) -> f64 {
    0.8 + 0.1894393 * (-0.012778 * t_min).exp() + 0.2989558 * (-0.1932605 * t_min).exp()
}

/// Predicted race time (minutes) for `distance_m` at the given VO2max, by
/// bisection on t so cost(D/t) / pct(t) = VO2max. Reference check at
/// VDOT/VO2 50: 5K ~19:57, 10K ~41:21, HM ~1:31:35, marathon ~3:10:49.
pub fn daniels_gilbert_time_min(distance_m: f64, vo2_max: f64) -> Option<f64> {
    if distance_m <= 0.0 || vo2_max <= 0.0 {
        return None;
    }
    let f =
        |t: f64| daniels_gilbert_cost_ml_kg_min(distance_m / t) / daniels_gilbert_pct(t) - vo2_max;
    let mut lo = 0.1f64;
    let mut hi = 1.0f64;
    while f(hi) > 0.0 && hi < 1_000_000.0 {
        hi *= 2.0;
    }
    if f(hi) > 0.0 {
        return None;
    }
    for _ in 0..100 {
        let mid = (lo + hi) / 2.0;
        if f(mid) > 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Some((lo + hi) / 2.0)
}

/// Riegel race-time equivalence: T2 = T1 * (D2/D1)^1.06.
pub fn riegel_time_min(source_min: f64, source_m: f64, target_m: f64) -> Option<f64> {
    if source_min <= 0.0 || source_m <= 0.0 || target_m <= 0.0 {
        return None;
    }
    Some(source_min * (target_m / source_m).powf(1.06))
}

const RACE_DISTANCES: [(&str, f64); 4] = [
    ("5K", 5000.0),
    ("10K", 10000.0),
    ("Half marathon", 21097.5),
    ("Marathon", 42195.0),
];

pub fn race_predictor(samples: &[HealthSample]) -> RacePredictor {
    let map = daily_map(samples, HealthKind::Vo2Max);
    let vo2 = map.values().last().copied();
    let mut preds = Vec::new();
    if let Some(v) = vo2 {
        if v >= 20.0 {
            for (label, dist) in RACE_DISTANCES {
                if let Some(mins) = daniels_gilbert_time_min(dist, v) {
                    preds.push(RacePrediction {
                        label: label.into(),
                        distance_m: dist,
                        minutes: round1(mins),
                        speed_m_s: round1(dist / (mins * 60.0) * 100.0) / 100.0,
                    });
                }
            }
        }
    }
    RacePredictor { vo2_max: vo2.map(round1), predictions: preds,
        basis: "daniels_gilbert_vo2_estimate".into(),
        source_distance_m: None, source_minutes: None,
        note: "Daniels-Gilbert estimate from your latest VO2 max treated as VDOT; VO2max is not VDOT, so treat this as an estimate. Weather, elevation, terrain and pacing change real race times".into() }
}

/// Race predictions from a real recorded run via Riegel equivalence.
/// Uses the most recent running workout with a known distance >= 1 km.
pub fn race_predictor_from_workouts(workouts: &[HealthWorkout]) -> Option<RacePredictor> {
    let race = workouts
        .iter()
        .filter(|w| w.activity_type == "running")
        .filter_map(|w| match w.distance_m {
            Some(d) if d >= 1000.0 => {
                let mins = w.duration_minutes();
                if mins > 0.0 {
                    Some((w.start_at.clone(), d, mins))
                } else {
                    None
                }
            }
            _ => None,
        })
        .max_by(|a, b| a.0.cmp(&b.0))?;
    let (_, src_m, src_min) = race;
    let preds = RACE_DISTANCES
        .iter()
        .filter_map(|(label, dist)| {
            riegel_time_min(src_min, src_m, *dist).map(|mins| RacePrediction {
                label: label.to_string(),
                distance_m: *dist,
                minutes: round1(mins),
                speed_m_s: round1(dist / (mins * 60.0) * 100.0) / 100.0,
            })
        })
        .collect();
    Some(RacePredictor { vo2_max: None, predictions: preds,
        basis: "riegel_from_race".into(),
        source_distance_m: Some(src_m), source_minutes: Some(round1(src_min)),
        note: "Riegel equivalence (T2 = T1 x (D2/D1)^1.06) from your most recent recorded run with distance; an estimate, affected by fatigue, course and conditions".into() })
}

// ---------------- logged domains: assessments, medications, labs, goals, sensor records ----------------

