use super::*;
use crate::auth::sha256_hex;
use xh_model::model::{date_to_day_number, date_weekday, day_number_to_date};
use xh_strength::rings::DayActivity;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use super::summary::sorted_samples;
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HealthFlag {
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    pub value: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value2: Option<f64>,
    pub label: String,
    pub note: String,
}

/// Reference-range flags over stored records. These are plain recorded
/// thresholds for a personal health record (the same style of ranges the
/// platform health apps annotate), not a diagnosis.
pub fn range_flags(samples: &[HealthSample], sleeps: &[SleepSession]) -> Vec<HealthFlag> {
    use HealthKind::*;
    let sorted = sorted_samples(samples);
    let mut out = Vec::new();
    let push = |out: &mut Vec<HealthFlag>, s: &HealthSample, label: &str, note: &str| {
        out.push(HealthFlag {
            kind: s.kind.as_str().to_string(),
            at: Some(s.start_at.clone()),
            value: s.value,
            value2: s.value2,
            label: label.to_string(),
            note: note.to_string(),
        });
    };
    for s in &sorted {
        match s.kind {
            RestingHeartRate if s.value > 100.0 => push(
                &mut out,
                s,
                "resting_heart_rate_high",
                "Resting heart rate above 100 bpm.",
            ),
            HeartRate if s.value > 200.0 => push(
                &mut out,
                s,
                "heart_rate_very_high",
                "Heart rate above 200 bpm.",
            ),
            HeartRate if s.value < 40.0 => {
                push(&mut out, s, "heart_rate_low", "Heart rate below 40 bpm.")
            }
            OxygenSaturation if s.value < 90.0 => {
                push(&mut out, s, "spo2_low", "Blood oxygen below 90%.")
            }
            OxygenSaturation if s.value < 95.0 => push(
                &mut out,
                s,
                "spo2_below_typical",
                "Blood oxygen below the typical 95%+ range.",
            ),
            BodyTemperature if s.value >= 38.0 => push(
                &mut out,
                s,
                "temperature_fever_range",
                "Body temperature at or above 38 C.",
            ),
            BodyTemperature if s.value <= 35.0 => push(
                &mut out,
                s,
                "temperature_low",
                "Body temperature at or below 35 C.",
            ),
            BloodGlucose if s.value < 3.9 => push(
                &mut out,
                s,
                "glucose_low",
                "Blood glucose below 3.9 mmol/L.",
            ),
            BloodGlucose if s.value > 10.0 => push(
                &mut out,
                s,
                "glucose_high",
                "Blood glucose above 10 mmol/L.",
            ),
            RespiratoryRate if s.value > 24.0 => push(
                &mut out,
                s,
                "respiratory_rate_high",
                "Respiratory rate above 24/min.",
            ),
            BloodPressure => {
                if let Some(dia) = s.value2 {
                    if s.value >= 180.0 || dia >= 120.0 {
                        push(
                            &mut out,
                            s,
                            "blood_pressure_very_high",
                            "Blood pressure at or above 180/120 mmHg.",
                        );
                    } else if s.value >= 130.0 || dia >= 80.0 {
                        push(
                            &mut out,
                            s,
                            "blood_pressure_elevated_or_high",
                            "Blood pressure at/above 130 systolic or 80 diastolic.",
                        );
                    } else if s.value < 90.0 || dia < 60.0 {
                        push(
                            &mut out,
                            s,
                            "blood_pressure_low",
                            "Blood pressure below 90 systolic or 60 diastolic.",
                        );
                    }
                }
            }
            _ => {}
        }
    }
    for sl in sleeps {
        let mins = sl.asleep_minutes();
        if mins > 0.0 && mins < 240.0 {
            out.push(HealthFlag {
                kind: "sleep".to_string(),
                at: Some(sl.end_at.clone()),
                value: mins,
                value2: None,
                label: "short_sleep".to_string(),
                note: "Under 4 hours asleep in this session.".to_string(),
            });
        }
    }
    out
}

