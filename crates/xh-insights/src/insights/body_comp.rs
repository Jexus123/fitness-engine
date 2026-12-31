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
pub struct BodyCompTrend {
    pub kind: String,
    pub unit: String,
    pub latest_7d_avg: Option<f64>,
    pub prior_7d_avg: Option<f64>,
    pub delta: Option<f64>,
}

pub fn body_comp_trends(samples: &[HealthSample]) -> Vec<BodyCompTrend> {
    let mut out = Vec::new();
    for kind in [
        HealthKind::BodyMass,
        HealthKind::BodyFatPercent,
        HealthKind::WaistCircumference,
    ] {
        let map = daily_map(samples, kind);
        let info = kind.info();
        let last_day = map.keys().filter_map(|d| daynum(d)).max();
        let (mut latest, mut prior, mut delta) = (None, None, None);
        if let Some(ln) = last_day {
            let recent = window_values(&map, ln, -6, 0);
            let before = window_values(&map, ln, -34, -7);
            if !recent.is_empty() {
                latest = mean(&recent).map(round1);
            }
            if before.len() >= 2 {
                prior = mean(&before).map(round1);
            }
            if let (Some(a), Some(b)) = (latest, prior) {
                delta = Some(round1(a - b));
            }
        }
        out.push(BodyCompTrend {
            kind: kind.as_str().into(),
            unit: info.unit.clone(),
            latest_7d_avg: latest,
            prior_7d_avg: prior,
            delta,
        });
    }
    out
}

// ---------------- race predictor (Daniels-Gilbert + Riegel) ----------------

