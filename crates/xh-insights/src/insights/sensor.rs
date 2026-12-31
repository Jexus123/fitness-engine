use super::*;
use xh_health::auth::sha256_hex;
use xh_health::health::{
    daily_series, parse_timestamp, timestamp_date, validate_sample, HealthCharacteristics,
    HealthKind, HealthSample, HealthWorkout, SleepSession, SleepStageKind,
};
use xh_model::model::{date_to_day_number, date_weekday, day_number_to_date};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
/// Record kinds the native shells will one day feed from real sensors.
/// Stored verbatim with provenance; nothing here claims live capture.
pub const SENSOR_RECORD_KINDS: &[&str] = &[
    "ecg_waveform",
    "audiogram",
    "clinical_record",
    "continuous_spo2",
    "continuous_respiratory_rate",
    "ppg_derived",
    "camera_movement_test",
    "live_hr_stream",
];

/// Where a sensor record came from. Synthetic/test payloads are accepted
/// for contract testing and stay labelled as such forever.
pub const SENSOR_PROVENANCES: &[&str] = &[
    "measured_device",
    "imported_record",
    "manual_entry",
    "synthetic_test_payload",
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SensorRecord {
    #[serde(default)]
    pub id: String,
    /// One of SENSOR_RECORD_KINDS.
    pub record_kind: String,
    pub start_at: String,
    pub end_at: String,
    #[serde(default)]
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    /// One of SENSOR_PROVENANCES — required, never empty.
    pub provenance: String,
    /// Optional downstream classification label (e.g. an ECG rhythm label
    /// produced elsewhere). Stored as supplied; synthetic payloads may not
    /// carry a diagnosis claim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub classification: Option<String>,
    /// The payload itself: waveform samples, audiogram thresholds,
    /// a FHIR resource, movement-test scores, stream events… kept verbatim.
    pub payload: serde_json::Value,
    #[serde(default)]
    pub note: String,
}

impl SensorRecord {
    pub fn dedup_key(&self) -> String {
        dedup_ext(
            &self.source,
            &self.external_id,
            format!(
                "sensor|{}|{}|{}|{}",
                self.record_kind,
                self.start_at,
                self.end_at,
                serde_json::to_string(&self.payload).unwrap_or_default()
            ),
        )
    }
    pub fn is_synthetic(&self) -> bool {
        self.provenance == "synthetic_test_payload"
    }
}

pub fn validate_sensor_record(mut r: SensorRecord) -> Result<SensorRecord, String> {
    r.record_kind = r
        .record_kind
        .trim()
        .to_lowercase()
        .replace('-', "_")
        .replace(' ', "_");
    if !SENSOR_RECORD_KINDS.contains(&r.record_kind.as_str()) {
        return Err(format!(
            "record_kind must be one of {}",
            SENSOR_RECORD_KINDS.join(", ")
        ));
    }
    r.provenance = r.provenance.trim().to_lowercase();
    if r.provenance.is_empty() {
        return Err("provenance is required: measured_device, imported_record, manual_entry or synthetic_test_payload".into());
    }
    if !SENSOR_PROVENANCES.contains(&r.provenance.as_str()) {
        return Err(format!(
            "provenance must be one of {}",
            SENSOR_PROVENANCES.join(", ")
        ));
    }
    if !valid_ts(&r.start_at) || !valid_ts(&r.end_at) {
        return Err("start_at/end_at must be ISO 8601 date-times".into());
    }
    if parse_timestamp(&r.end_at) < parse_timestamp(&r.start_at) {
        return Err("end_at is before start_at".into());
    }
    let empty = r.payload.is_null()
        || (r.payload.is_string()
            && r.payload
                .as_str()
                .map(|s| s.trim().is_empty())
                .unwrap_or(true))
        || (r.payload.is_array() && r.payload.as_array().map(|a| a.is_empty()).unwrap_or(true))
        || (r.payload.is_object() && r.payload.as_object().map(|o| o.is_empty()).unwrap_or(true));
    if empty {
        return Err("payload must not be empty".into());
    }
    if r.is_synthetic() {
        if let Some(c) = &r.classification {
            if c.to_lowercase().contains("diagnos") {
                return Err(
                    "synthetic test payloads may not carry a diagnosis classification".into(),
                );
            }
        }
    }
    r.source = r.source.trim().to_string();
    Ok(r)
}

// ---------------- longevity roll-up (own formula, cautious age-gap) ----------------

