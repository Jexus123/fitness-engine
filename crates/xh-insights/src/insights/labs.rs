use super::*;
use xh_health::auth::sha256_hex;
use xh_health::health::{
    daily_series, parse_timestamp, timestamp_date, validate_sample, HealthCharacteristics,
    HealthKind, HealthSample, HealthWorkout, SleepSession, SleepStageKind,
};
use xh_model::model::{date_to_day_number, date_weekday, day_number_to_date};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LabResult {
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub value: f64,
    #[serde(default)]
    pub unit: String,
    pub taken_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_max: Option<f64>,
    #[serde(default)]
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    #[serde(default)]
    pub note: String,
}

impl LabResult {
    pub fn dedup_key(&self) -> String {
        dedup_ext(
            &self.source,
            &self.external_id,
            format!(
                "lab|{}|{}|{}|{}",
                self.name.trim().to_lowercase(),
                self.taken_at,
                self.value,
                self.unit.trim().to_lowercase()
            ),
        )
    }
    /// Flag against the reference range supplied with the result itself;
    /// never against an invented range.
    pub fn flag(&self) -> Option<String> {
        if let Some(hi) = self.reference_max {
            if self.value > hi {
                return Some(format!(
                    "{} {:.3} {} is above the supplied reference max {:.3}",
                    self.name, self.value, self.unit, hi
                ));
            }
        }
        if let Some(lo) = self.reference_min {
            if self.value < lo {
                return Some(format!(
                    "{} {:.3} {} is below the supplied reference min {:.3}",
                    self.name, self.value, self.unit, lo
                ));
            }
        }
        None
    }
}

pub fn validate_lab(mut l: LabResult) -> Result<LabResult, String> {
    if l.name.trim().is_empty() {
        return Err("lab name is required".into());
    }
    if !l.value.is_finite() {
        return Err("lab value must be a finite number".into());
    }
    if !valid_ts(&l.taken_at) {
        return Err("taken_at must be an ISO 8601 date-time".into());
    }
    if let (Some(lo), Some(hi)) = (l.reference_min, l.reference_max) {
        if lo > hi {
            return Err("reference_min must be <= reference_max".into());
        }
    }
    l.name = l.name.trim().to_string();
    l.source = l.source.trim().to_string();
    Ok(l)
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LabTrend {
    pub name: String,
    pub unit: String,
    pub latest: Option<f64>,
    pub latest_at: Option<String>,
    pub previous: Option<f64>,
    pub delta: Option<f64>,
    pub flag: Option<String>,
}

pub fn lab_trends(labs: &[LabResult]) -> Vec<LabTrend> {
    let mut by_name: BTreeMap<String, Vec<&LabResult>> = BTreeMap::new();
    for l in labs {
        by_name
            .entry(l.name.trim().to_lowercase())
            .or_default()
            .push(l);
    }
    let mut out = Vec::new();
    for (name, mut items) in by_name {
        items.sort_by(|a, b| a.taken_at.cmp(&b.taken_at));
        let latest = items.last().copied();
        let prev = if items.len() >= 2 {
            Some(items[items.len() - 2])
        } else {
            None
        };
        out.push(LabTrend {
            name,
            unit: latest.map(|l| l.unit.clone()).unwrap_or_default(),
            latest: latest.map(|l| round1(l.value * 1000.0) / 1000.0),
            latest_at: latest.map(|l| l.taken_at.clone()),
            previous: prev.map(|p| round1(p.value * 1000.0) / 1000.0),
            delta: match (latest, prev) {
                (Some(a), Some(b)) => Some(round1((a.value - b.value) * 1000.0) / 1000.0),
                _ => None,
            },
            flag: latest.and_then(|l| l.flag()),
        });
    }
    out
}

// ---------------- per-kind goals ----------------

