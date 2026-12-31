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
pub struct Medication {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub dose_text: String,
    /// Daily clock times "HH:MM" the dose is scheduled for.
    #[serde(default)]
    pub schedule: Vec<String>,
    #[serde(default = "default_true")]
    pub active: bool,
    #[serde(default)]
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    #[serde(default)]
    pub note: String,
}
pub(crate) fn default_true() -> bool {
    true
}

impl Medication {
    pub fn dedup_key(&self) -> String {
        dedup_ext(
            &self.source,
            &self.external_id,
            format!(
                "medication|{}|{}|{}",
                self.name.trim().to_lowercase(),
                self.dose_text.trim().to_lowercase(),
                self.schedule.join(",")
            ),
        )
    }
}

pub(crate) fn valid_clock(s: &str) -> bool {
    let p: Vec<&str> = s.trim().split(':').collect();
    if p.len() != 2 {
        return false;
    }
    match (p[0].parse::<i64>(), p[1].parse::<i64>()) {
        (Ok(h), Ok(m)) => (0..=23).contains(&h) && (0..=59).contains(&m),
        _ => false,
    }
}

pub fn validate_medication(mut m: Medication) -> Result<Medication, String> {
    if m.name.trim().is_empty() {
        return Err("medication name is required".into());
    }
    m.name = m.name.trim().to_string();
    for t in &m.schedule {
        if !valid_clock(t) {
            return Err(format!("schedule entry {:?} must be HH:MM", t));
        }
    }
    if m.schedule.len() > 12 {
        return Err("schedule has too many daily times (max 12)".into());
    }
    m.source = m.source.trim().to_string();
    Ok(m)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MedicationDose {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub medication_id: String,
    #[serde(default)]
    pub medication_name: String,
    pub taken_at: String,
    pub taken: bool,
    #[serde(default)]
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    #[serde(default)]
    pub note: String,
}

impl MedicationDose {
    pub fn dedup_key(&self) -> String {
        dedup_ext(
            &self.source,
            &self.external_id,
            format!(
                "dose|{}|{}|{}|{}",
                self.medication_id,
                self.medication_name.to_lowercase(),
                self.taken_at,
                self.taken
            ),
        )
    }
}

pub fn validate_dose(mut d: MedicationDose) -> Result<MedicationDose, String> {
    if !valid_ts(&d.taken_at) {
        return Err("taken_at must be an ISO 8601 date-time".into());
    }
    if d.medication_id.trim().is_empty() && d.medication_name.trim().is_empty() {
        return Err("medication_id or medication_name is required".into());
    }
    d.source = d.source.trim().to_string();
    Ok(d)
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Adherence {
    pub medication: String,
    pub days: i64,
    pub expected_doses: usize,
    pub taken_doses: usize,
    pub percent: Option<f64>,
}

pub fn adherence(
    meds: &[Medication],
    doses: &[MedicationDose],
    as_of_day: i64,
    days: i64,
) -> Vec<Adherence> {
    let mut out = Vec::new();
    for m in meds.iter().filter(|m| m.active) {
        let expected = m.schedule.len() * days.max(0) as usize;
        let taken = doses
            .iter()
            .filter(|d| d.taken)
            .filter(|d| {
                (d.medication_id.is_empty() || d.medication_id == m.id)
                    && (m.id.is_empty()
                        || d.medication_id == m.id
                        || d.medication_name.trim().eq_ignore_ascii_case(&m.name))
            })
            .filter(|d| {
                timestamp_date(&d.taken_at)
                    .and_then(|x| daynum(&x))
                    .map(|n| n > as_of_day - days && n <= as_of_day)
                    .unwrap_or(false)
            })
            .count();
        let percent = if expected > 0 {
            Some(round1(taken.min(expected) as f64 / expected as f64 * 100.0))
        } else {
            None
        };
        out.push(Adherence {
            medication: m.name.clone(),
            days,
            expected_doses: expected,
            taken_doses: taken,
            percent,
        });
    }
    out
}

