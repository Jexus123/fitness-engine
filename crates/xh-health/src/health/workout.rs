use super::*;
use crate::auth::sha256_hex;
use xh_model::model::{date_to_day_number, date_weekday, day_number_to_date};
use xh_strength::rings::DayActivity;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HealthWorkout {
    #[serde(default)]
    pub id: String,
    /// Canonical activity name, e.g. "running", "cycling", "strength_training".
    pub activity_type: String,
    pub start_at: String,
    pub end_at: String,
    #[serde(default)]
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub energy_kcal: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distance_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avg_heart_rate_bpm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_heart_rate_bpm: Option<f64>,
    /// Session rating of perceived exertion, 0-10 (Foster). Used as the
    /// training-load fallback when no average heart rate is available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rpe: Option<f64>,
    #[serde(default)]
    pub note: String,
}

impl HealthWorkout {
    pub fn dedup_key(&self) -> String {
        if let Some(ext) = &self.external_id {
            if !ext.trim().is_empty() {
                return format!(
                    "ext:{}:{}",
                    if self.source.is_empty() {
                        "unknown"
                    } else {
                        &self.source
                    },
                    sha256_hex(ext.as_bytes())
                );
            }
        }
        sha256_hex(
            format!(
                "{}|{}|{}|{}",
                self.activity_type, self.start_at, self.end_at, self.source
            )
            .as_bytes(),
        )
    }
    pub fn duration_minutes(&self) -> f64 {
        match (
            parse_timestamp(&self.start_at),
            parse_timestamp(&self.end_at),
        ) {
            (Some(a), Some(b)) if b > a => (b - a) as f64 / 60.0,
            _ => 0.0,
        }
    }
}

/// Normalise an external workout activity name (HealthKit
/// HKWorkoutActivityTypeRunning, Health Connect "running", Huawei enum…)
/// onto a lowercase snake_case canonical name.
pub fn canonical_activity_type(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    for prefix in [
        "HKWorkoutActivityType",
        "HKWorkoutActivityType",
        "workoutActivityType",
    ] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.to_string();
            break;
        }
    }
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if ch.is_uppercase() && i > 0 {
            out.push('_');
        }
        out.push(ch.to_ascii_lowercase());
    }
    out.trim_matches('_').replace(' ', "_")
}

pub fn validate_workout(mut w: HealthWorkout) -> Result<HealthWorkout, String> {
    if !valid_timestamp(&w.start_at) || !valid_timestamp(&w.end_at) {
        return Err("workout start_at/end_at must be ISO 8601 date-times".to_string());
    }
    if parse_timestamp(&w.end_at) <= parse_timestamp(&w.start_at) {
        return Err("workout end_at must be after start_at".to_string());
    }
    w.activity_type = canonical_activity_type(&w.activity_type);
    if w.activity_type.is_empty() {
        return Err("workout activity_type is required".to_string());
    }
    if let Some(e) = w.energy_kcal {
        if !e.is_finite() || e < 0.0 {
            return Err("energy_kcal must be >= 0".to_string());
        }
    }
    if let Some(d) = w.distance_m {
        if !d.is_finite() || d < 0.0 {
            return Err("distance_m must be >= 0".to_string());
        }
    }
    if let Some(rpe) = w.rpe {
        if !rpe.is_finite() || !(0.0..=10.0).contains(&rpe) {
            return Err("rpe must be within 0..=10".to_string());
        }
    }
    for hr in [w.avg_heart_rate_bpm, w.max_heart_rate_bpm]
        .into_iter()
        .flatten()
    {
        if !hr.is_finite() || !(20.0..=250.0).contains(&hr) {
            return Err("heart rate outside 20..250 bpm".to_string());
        }
    }
    w.source = w.source.trim().to_string();
    Ok(w)
}

// ---------------- characteristics ----------------

