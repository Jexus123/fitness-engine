use super::*;
use crate::auth::sha256_hex;
use xh_model::model::{date_to_day_number, date_weekday, day_number_to_date};
use xh_strength::rings::DayActivity;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct HealthCharacteristics {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date_of_birth: Option<String>,
    /// "female" | "male" | "other" | "not_set"
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub biological_sex: Option<String>,
    /// A+/A-/B+/B-/AB+/AB-/O+/O-/not_set
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blood_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wheelchair_use: Option<bool>,
    /// "active_energy" | "move_time" (Apple activity-move mode)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity_move_mode: Option<String>,
    #[serde(default)]
    pub note: String,
}

pub fn validate_characteristics(
    mut c: HealthCharacteristics,
) -> Result<HealthCharacteristics, String> {
    if let Some(dob) = &c.date_of_birth {
        if date_to_day_number(dob.trim()).is_none() {
            return Err("date_of_birth must be YYYY-MM-DD".to_string());
        }
        c.date_of_birth = Some(dob.trim().to_string());
    }
    if let Some(sex) = &c.biological_sex {
        let s = sex.trim().to_lowercase();
        if !["female", "male", "other", "not_set"].contains(&s.as_str()) {
            return Err("biological_sex must be female|male|other|not_set".to_string());
        }
        c.biological_sex = Some(s);
    }
    if let Some(bt) = &c.blood_type {
        let s = bt.trim().to_uppercase().replace(' ', "");
        let norm = if s == "NOTSET" || s == "NOT_SET" {
            "not_set".to_string()
        } else {
            s
        };
        if !["A+", "A-", "B+", "B-", "AB+", "AB-", "O+", "O-", "not_set"].contains(&norm.as_str()) {
            return Err("blood_type must be A+/A-/B+/B-/AB+/AB-/O+/O-/not_set".to_string());
        }
        c.blood_type = Some(norm);
    }
    if let Some(mode) = &c.activity_move_mode {
        let s = mode.trim().to_lowercase().replace(' ', "_");
        if !["active_energy", "move_time"].contains(&s.as_str()) {
            return Err("activity_move_mode must be active_energy|move_time".to_string());
        }
        c.activity_move_mode = Some(s);
    }
    Ok(c)
}

// ---------------- summaries, series, trends, flags ----------------

