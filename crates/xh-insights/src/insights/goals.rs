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
pub struct HealthGoal {
    #[serde(default)]
    pub id: String,
    pub kind: String,
    pub target: f64,
    /// "at_least" | "at_most" | "within"
    pub direction: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alert_low: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alert_high: Option<f64>,
    #[serde(default)]
    pub note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    #[serde(default)]
    pub source: String,
}

impl HealthGoal {
    pub fn dedup_key(&self) -> String {
        dedup_ext(
            &self.source,
            &self.external_id,
            format!(
                "goal|{}|{}|{}|{:?}|{:?}",
                self.kind, self.target, self.direction, self.alert_low, self.alert_high
            ),
        )
    }
}

pub fn validate_goal(mut g: HealthGoal) -> Result<HealthGoal, String> {
    let kind = HealthKind::from_canonical(&g.kind).ok_or("unknown kind (see /api/health/types)")?;
    g.kind = kind.as_str().to_string();
    if !g.target.is_finite() {
        return Err("target must be a finite number".into());
    }
    g.direction = g.direction.trim().to_lowercase().replace(' ', "_");
    if !["at_least", "at_most", "within"].contains(&g.direction.as_str()) {
        return Err("direction must be at_least, at_most or within".into());
    }
    if let (Some(lo), Some(hi)) = (g.alert_low, g.alert_high) {
        if lo > hi {
            return Err("alert_low must be <= alert_high".into());
        }
    }
    Ok(g)
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GoalStatus {
    pub kind: String,
    pub unit: String,
    pub current: Option<f64>,
    pub target: f64,
    pub direction: String,
    pub met: Option<bool>,
    pub alert: Option<String>,
}

pub fn evaluate_goals(goals: &[HealthGoal], samples: &[HealthSample]) -> Vec<GoalStatus> {
    let mut out = Vec::new();
    for g in goals {
        let kind = match HealthKind::from_canonical(&g.kind) {
            Some(k) => k,
            None => continue,
        };
        let info = kind.info();
        let cur = daily_map(samples, kind)
            .values()
            .last()
            .copied()
            .map(round1);
        let met = cur.map(|c| match g.direction.as_str() {
            "at_least" => c >= g.target,
            "at_most" => c <= g.target,
            _ => (c - g.target).abs() <= (g.target.abs() * 0.05).max(0.05),
        });
        let alert = cur.and_then(|c| {
            if let Some(hi) = g.alert_high {
                if c > hi {
                    return Some(format!(
                        "{} {:.2} {} is above your personal alert high {:.2}",
                        info.name, c, info.unit, hi
                    ));
                }
            }
            if let Some(lo) = g.alert_low {
                if c < lo {
                    return Some(format!(
                        "{} {:.2} {} is below your personal alert low {:.2}",
                        info.name, c, info.unit, lo
                    ));
                }
            }
            None
        });
        out.push(GoalStatus {
            kind: g.kind.clone(),
            unit: info.unit.clone(),
            current: cur,
            target: g.target,
            direction: g.direction.clone(),
            met,
            alert,
        });
    }
    out
}

// ---------------- sensor-ready records ----------------

