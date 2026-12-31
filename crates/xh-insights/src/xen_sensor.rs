//! XEN-native sensor/HAL adapter layer (v0.9).
//!
//! fitness-engine runs only on XEN OS, so there are no iOS/Android shells:
//! the XEN HAL is the sensor boundary. This module is the pure-Rust adapter
//! contract between a XEN device's sensor buses and the engine's two ingest
//! shapes — `SensorRecord` (waveforms, streams, test payloads: insights.rs)
//! and `HealthSample` (typed numeric kinds: health.rs).
//!
//! Honesty rules, enforced in code:
//! - Capability detection is explicit: a `XenHalProbe` says which buses the
//!   device layer reports present. Nothing is "available" by assumption.
//! - The `hal` provider may only produce `measured_device` provenance when
//!   the matching capability probed available; otherwise collection is
//!   refused outright. No path labels unmeasured data as measured.
//! - The `synthetic_test` provider exists so the whole pipeline (validation,
//!   dedup, insights, MCP) can be exercised on machines with no sensors. Its
//!   output is always `synthetic_test_payload` provenance / a synthetic
//!   source label, and synthetic records still cannot carry a diagnosis
//!   classification (`validate_sensor_record` enforces that).
//! - The `imported` provider wraps file/imported records as
//!   `imported_record`.
//!
//! On a real XEN device the HAL driver layer fills `XenHalProbe` from the
//! actual buses and feeds real readings through the `hal` provider. On the
//! Linux test server the probe comes from environment flags / device-node
//! presence, so every capability honestly reports unavailable until a XEN
//! HAL backs it.

use crate::insights::{validate_sensor_record, SensorRecord};
use serde::{Deserialize, Serialize};
use xh_health::health::{validate_sample, HealthKind, HealthSample};

/// Providers the XEN adapter can collect through.
pub const XEN_PROVIDERS: &[&str] = &["hal", "synthetic_test", "imported"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XenProvider {
    /// Real XEN HAL buses. Requires the capability to have probed available.
    Hal,
    /// Deterministic test payloads for contract testing. Never measured.
    SyntheticTest,
    /// Records imported from files/other systems.
    Imported,
}

impl XenProvider {
    pub fn parse(s: &str) -> Result<XenProvider, String> {
        match s.trim().to_lowercase().replace('-', "_").as_str() {
            "hal" | "xen_hal" | "measured_device" | "device" => Ok(XenProvider::Hal),
            "synthetic_test" | "synthetic" | "test" | "synthetic_test_payload" => {
                Ok(XenProvider::SyntheticTest)
            }
            "imported" | "import" | "file" | "imported_record" => Ok(XenProvider::Imported),
            other => Err(format!(
                "unknown provider {other:?} (use hal, synthetic_test or imported)"
            )),
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            XenProvider::Hal => "hal",
            XenProvider::SyntheticTest => "synthetic_test",
            XenProvider::Imported => "imported",
        }
    }
    fn provenance(&self) -> &'static str {
        match self {
            XenProvider::Hal => "measured_device",
            XenProvider::SyntheticTest => "synthetic_test_payload",
            XenProvider::Imported => "imported_record",
        }
    }
    fn source_for(&self, capability: &str, given: &str) -> String {
        let given = given.trim();
        match self {
            XenProvider::Hal => format!("xen-hal:{capability}"),
            XenProvider::SyntheticTest => "xen-synthetic-test-provider".to_string(),
            XenProvider::Imported => {
                if given.is_empty() {
                    format!("xen-import:{capability}")
                } else {
                    given.to_string()
                }
            }
        }
    }
}

/// What the XEN device layer reports present. The server builds this from
/// env flags / device nodes; a real XEN HAL build fills it from the buses.
/// All false = no sensors, honestly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct XenHalProbe {
    /// "xen" on a XEN device; anything else (e.g. "linux-server") elsewhere.
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub device_model: String,
    #[serde(default)]
    pub ppg: bool,
    #[serde(default)]
    pub ecg: bool,
    #[serde(default)]
    pub spo2: bool,
    #[serde(default)]
    pub respiratory: bool,
    #[serde(default)]
    pub camera: bool,
    #[serde(default)]
    pub audiometer: bool,
    #[serde(default)]
    pub clinical: bool,
    #[serde(default)]
    pub ble_hr: bool,
    #[serde(default)]
    pub accelerometer: bool,
}

impl Default for XenHalProbe {
    fn default() -> Self {
        XenHalProbe {
            platform: "xen".to_string(),
            device_model: "unknown".to_string(),
            ppg: false,
            ecg: false,
            spo2: false,
            respiratory: false,
            camera: false,
            audiometer: false,
            clinical: false,
            ble_hr: false,
            accelerometer: false,
        }
    }
}

/// One detected (or honestly absent) sensor capability.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SensorCapability {
    /// Stable capability name used by collectors, e.g. "`ppg_heart_rate`".
    pub name: String,
    pub available: bool,
    /// "hal" when available on this device, otherwise "unavailable".
    /// Synthetic collection is always possible for testing and is reported
    /// separately via `synthetic_test_available`.
    pub provider: String,
    pub synthetic_test_available: bool,
    /// The `SensorRecord.record_kind` this capability feeds, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record_kind: Option<String>,
    /// Canonical health-sample kinds this capability can feed.
    #[serde(default)]
    pub health_kinds: Vec<String>,
    /// XEN HAL device path a real driver layer would open.
    pub device_path: String,
    pub note: String,
}

/// Full capability picture for a device, as reported to agents/users.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct XenCapabilityReport {
    pub platform: String,
    pub device_model: String,
    /// True only when at least one real HAL capability probed available.
    pub live_capture_available: bool,
    pub providers: Vec<String>,
    pub capabilities: Vec<SensorCapability>,
    pub note: String,
}

fn cap(
    name: &str,
    available: bool,
    record_kind: Option<&str>,
    health_kinds: &[HealthKind],
    device_path: &str,
    note: &str,
) -> SensorCapability {
    SensorCapability {
        name: name.to_string(),
        available,
        provider: if available {
            "hal".to_string()
        } else {
            "unavailable".to_string()
        },
        synthetic_test_available: true,
        record_kind: record_kind.map(std::string::ToString::to_string),
        health_kinds: health_kinds
            .iter()
            .map(|k| k.as_str().to_string())
            .collect(),
        device_path: device_path.to_string(),
        note: note.to_string(),
    }
}

/// Detect capabilities from a HAL probe. Pure: same probe in, same report out.
pub fn capability_report(probe: &XenHalProbe) -> XenCapabilityReport {
    use HealthKind::{
        Distance, Electrocardiogram, ElevationGained, EnvironmentalAudioExposure, ExerciseTime,
        FlightsClimbed, HeadphoneAudioExposure, HeartRate, HeartRateRecoveryOneMinute, HrvRmssd,
        HrvSdnn, OxygenSaturation, RespiratoryRate, RestingHeartRate, SixMinuteWalkDistance,
        SkinTemperature, SleepingWristTemperature, StandTime, Steps, WalkingSpeed,
        WalkingSteadiness,
    };
    let caps = vec![
        cap(
            "ppg_heart_rate",
            probe.ppg || probe.ble_hr,
            Some("live_hr_stream"),
            &[HeartRate, RestingHeartRate],
            "/dev/xen/ppg",
            "PPG wrist sensor or BLE heart-rate strap feeding live HR and resting HR samples",
        ),
        cap(
            "ppg_derived",
            probe.ppg,
            Some("ppg_derived"),
            &[HrvSdnn, HrvRmssd, HeartRateRecoveryOneMinute],
            "/dev/xen/ppg",
            "PPG-derived HRV (SDNN/RMSSD) and 1-minute recovery metrics",
        ),
        cap(
            "ecg",
            probe.ecg,
            Some("ecg_waveform"),
            &[Electrocardiogram],
            "/dev/xen/ecg",
            "ECG waveform capture; average-HR samples derived from strips",
        ),
        cap(
            "spo2",
            probe.spo2,
            Some("continuous_spo2"),
            &[OxygenSaturation],
            "/dev/xen/spo2",
            "Continuous SpO2 stream plus spot saturation samples",
        ),
        cap(
            "respiratory_rate",
            probe.respiratory,
            Some("continuous_respiratory_rate"),
            &[RespiratoryRate],
            "/dev/xen/respiratory",
            "Continuous respiratory-rate stream plus spot samples",
        ),
        cap(
            "camera_movement",
            probe.camera,
            Some("camera_movement_test"),
            &[WalkingSteadiness, WalkingSpeed, SixMinuteWalkDistance],
            "/dev/xen/camera",
            "Camera-based movement/gait tests and mobility metrics",
        ),
        cap(
            "audiometer",
            probe.audiometer,
            Some("audiogram"),
            &[EnvironmentalAudioExposure, HeadphoneAudioExposure],
            "/dev/xen/audiometer",
            "Audiogram capture and audio-exposure dose samples",
        ),
        cap(
            "clinical_records",
            probe.clinical,
            Some("clinical_record"),
            &[],
            "/dev/xen/clinical",
            "Clinical record/FHIR payloads synced from the device layer",
        ),
        cap(
            "accelerometer_activity",
            probe.accelerometer,
            None,
            &[
                Steps,
                Distance,
                ExerciseTime,
                StandTime,
                FlightsClimbed,
                ElevationGained,
            ],
            "/dev/xen/accelerometer",
            "Accelerometer activity samples (steps, distance, exercise minutes)",
        ),
        cap(
            "wrist_temperature",
            probe.ppg,
            None,
            &[SkinTemperature, SleepingWristTemperature],
            "/dev/xen/ppg",
            "Wrist skin/sleeping temperature from the PPG module thermistor",
        ),
    ];
    let live = caps.iter().any(|c| c.available);
    XenCapabilityReport {
        platform: if probe.platform.trim().is_empty() {
            "xen".to_string()
        } else {
            probe.platform.trim().to_string()
        },
        device_model: if probe.device_model.trim().is_empty() {
            "unknown".to_string()
        } else {
            probe.device_model.trim().to_string()
        },
        live_capture_available: live,
        providers: XEN_PROVIDERS.iter().map(std::string::ToString::to_string).collect(),
        capabilities: caps,
        note: "Capabilities reflect the HAL probe for this device. 'hal' collection is refused for unavailable capabilities; 'synthetic_test' collection always works for contract testing and is labelled synthetic_test_payload, never as a measured reading.".to_string(),
    }
}

fn find_capability<'a>(
    report: &'a XenCapabilityReport,
    capability: &str,
) -> Result<&'a SensorCapability, String> {
    let want = capability.trim().to_lowercase().replace(['-', ' '], "_");
    if want.is_empty() {
        return Err("capability is required (see GET /api/xen/capabilities)".to_string());
    }
    report
        .capabilities
        .iter()
        .find(|c| c.name == want || c.record_kind.as_deref() == Some(want.as_str()))
        .ok_or_else(|| {
            format!(
                "unknown capability {:?} (known: {})",
                capability,
                report
                    .capabilities
                    .iter()
                    .map(|c| c.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })
}

/// Feed one sensor record through the XEN adapter.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct XenSensorRequest {
    /// Capability name (e.g. "ecg") or record kind (e.g. "`ecg_waveform`").
    pub capability: String,
    #[serde(default = "default_provider")]
    pub provider: String,
    pub start_at: String,
    pub end_at: String,
    pub payload: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub classification: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub id: String,
}

fn default_provider() -> String {
    "hal".to_string()
}

/// Build a validated `SensorRecord` via the adapter. The HAL provider is
/// refused unless the capability probed available; synthetic output is
/// always labelled synthetic.
pub fn make_sensor_record(
    report: &XenCapabilityReport,
    req: XenSensorRequest,
) -> Result<SensorRecord, String> {
    let cap = find_capability(report, &req.capability)?;
    let record_kind = cap
        .record_kind
        .clone()
        .ok_or_else(|| format!("capability {} feeds health samples, not sensor records; use the health-sample collector", cap.name))?;
    let provider = XenProvider::parse(&req.provider)?;
    if provider == XenProvider::Hal && !cap.available {
        return Err(format!(
            "capability {} is not available on this device (HAL probe reports it absent); refusing to collect as measured_device — use synthetic_test for contract testing",
            cap.name
        ));
    }
    let record = SensorRecord {
        id: req.id,
        record_kind,
        start_at: req.start_at,
        end_at: req.end_at,
        source: provider.source_for(&cap.name, &req.source),
        external_id: req.external_id,
        provenance: provider.provenance().to_string(),
        classification: req.classification,
        payload: req.payload,
        note: req.note,
    };
    validate_sensor_record(record)
}

/// Feed one typed numeric sample through the XEN adapter.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct XenSampleRequest {
    /// Capability name; may be empty when `kind` maps to exactly one capability.
    #[serde(default)]
    pub capability: String,
    #[serde(default = "default_provider")]
    pub provider: String,
    pub kind: HealthKind,
    pub start_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_at: Option<String>,
    pub value: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value2: Option<f64>,
    #[serde(default)]
    pub unit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub id: String,
}

/// Build a validated `HealthSample` via the adapter. Same honesty rules as
/// `make_sensor_record`: HAL requires an available capability, synthetic
/// samples carry the synthetic source label.
pub fn make_health_sample(
    report: &XenCapabilityReport,
    req: XenSampleRequest,
) -> Result<HealthSample, String> {
    let cap = if req.capability.trim().is_empty() {
        let kind_s = req.kind.as_str();
        report
            .capabilities
            .iter()
            .find(|c| c.health_kinds.iter().any(|k| k == kind_s))
            .ok_or_else(|| format!("no XEN capability feeds kind {kind_s}"))?
    } else {
        find_capability(report, &req.capability)?
    };
    if !cap.health_kinds.iter().any(|k| k == req.kind.as_str()) {
        return Err(format!(
            "capability {} does not feed kind {} (it feeds: {})",
            cap.name,
            req.kind.as_str(),
            cap.health_kinds.join(", ")
        ));
    }
    let provider = XenProvider::parse(&req.provider)?;
    if provider == XenProvider::Hal && !cap.available {
        return Err(format!(
            "capability {} is not available on this device (HAL probe reports it absent); refusing HAL collection — use synthetic_test for contract testing",
            cap.name
        ));
    }
    let sample = HealthSample {
        id: req.id,
        kind: req.kind,
        start_at: req.start_at,
        end_at: req.end_at,
        value: req.value,
        value2: req.value2,
        unit: req.unit,
        source: provider.source_for(&cap.name, &req.source),
        external_id: req.external_id,
        note: req.note,
    };
    validate_sample(sample).map_err(|e| e.to_string())
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;
    use serde_json::json;

    fn no_sensor_report() -> XenCapabilityReport {
        capability_report(&XenHalProbe::default())
    }

    fn sensor_req(cap: &str, provider: &str) -> XenSensorRequest {
        XenSensorRequest {
            capability: cap.to_string(),
            provider: provider.to_string(),
            start_at: "2026-12-30T08:00:00Z".to_string(),
            end_at: "2026-12-30T08:01:00Z".to_string(),
            payload: json!({"samples": [0.1, 0.2, 0.3]}),
            classification: None,
            external_id: None,
            source: String::new(),
            note: String::new(),
            id: String::new(),
        }
    }

    #[test]
    fn empty_probe_reports_nothing_live_but_synthetic_available() {
        let r = no_sensor_report();
        assert!(!r.live_capture_available);
        assert!(r
            .capabilities
            .iter()
            .all(|c| !c.available && c.provider == "unavailable"));
        assert!(r.capabilities.iter().all(|c| c.synthetic_test_available));
        assert!(r
            .capabilities
            .iter()
            .any(|c| c.name == "ecg" && c.record_kind.as_deref() == Some("ecg_waveform")));
    }

    #[test]
    fn probe_flips_matching_capabilities_and_live_flag() {
        let mut p = XenHalProbe::default();
        p.ppg = true;
        p.device_model = "xen-one".to_string();
        let r = capability_report(&p);
        assert!(r.live_capture_available);
        assert_eq!(r.device_model, "xen-one");
        assert!(
            r.capabilities
                .iter()
                .find(|c| c.name == "ppg_heart_rate")
                .unwrap()
                .available
        );
        assert!(
            r.capabilities
                .iter()
                .find(|c| c.name == "wrist_temperature")
                .unwrap()
                .available
        );
        assert!(
            !r.capabilities
                .iter()
                .find(|c| c.name == "ecg")
                .unwrap()
                .available
        );
        // BLE HR alone also enables heart-rate capability.
        let mut p2 = XenHalProbe::default();
        p2.ble_hr = true;
        let r2 = capability_report(&p2);
        assert!(
            r2.capabilities
                .iter()
                .find(|c| c.name == "ppg_heart_rate")
                .unwrap()
                .available
        );
        assert!(
            !r2.capabilities
                .iter()
                .find(|c| c.name == "ppg_derived")
                .unwrap()
                .available
        );
    }

    #[test]
    fn synthetic_sensor_record_is_labelled_synthetic() {
        let r = no_sensor_report();
        let rec = make_sensor_record(&r, sensor_req("ecg", "synthetic_test")).unwrap();
        assert_eq!(rec.provenance, "synthetic_test_payload");
        assert_eq!(rec.source, "xen-synthetic-test-provider");
        assert_eq!(rec.record_kind, "ecg_waveform");
        assert!(rec.is_synthetic());
    }

    #[test]
    fn hal_sensor_record_refused_when_capability_absent() {
        let r = no_sensor_report();
        let err = make_sensor_record(&r, sensor_req("ecg", "hal")).unwrap_err();
        assert!(err.contains("not available"), "{}", err);
        assert!(err.contains("refusing"), "{}", err);
    }

    #[test]
    fn hal_sensor_record_accepted_as_measured_when_available() {
        let mut p = XenHalProbe::default();
        p.ecg = true;
        let r = capability_report(&p);
        let rec = make_sensor_record(&r, sensor_req("ecg_waveform", "hal")).unwrap();
        assert_eq!(rec.provenance, "measured_device");
        assert_eq!(rec.source, "xen-hal:ecg");
        assert_eq!(rec.record_kind, "ecg_waveform");
    }

    #[test]
    fn synthetic_cannot_carry_diagnosis_classification_through_adapter() {
        let r = no_sensor_report();
        let mut req = sensor_req("ecg", "synthetic_test");
        req.classification = Some("diagnosis: atrial fibrillation".to_string());
        let err = make_sensor_record(&r, req).unwrap_err();
        assert!(err.contains("synthetic"), "{}", err);
    }

    #[test]
    fn imported_sensor_record_keeps_provenance() {
        let r = no_sensor_report();
        let mut req = sensor_req("clinical_records", "imported");
        req.source = "hospital-export".to_string();
        let rec = make_sensor_record(&r, req).unwrap();
        assert_eq!(rec.provenance, "imported_record");
        assert_eq!(rec.source, "hospital-export");
    }

    #[test]
    fn unknown_capability_and_provider_are_errors() {
        let r = no_sensor_report();
        assert!(make_sensor_record(&r, sensor_req("lidar", "hal")).is_err());
        assert!(make_sensor_record(&r, sensor_req("ecg", "magic")).is_err());
        assert!(XenProvider::parse("synthetic-test").is_ok());
    }

    fn sample_req(provider: &str, value: f64) -> XenSampleRequest {
        XenSampleRequest {
            capability: "ppg_heart_rate".to_string(),
            provider: provider.to_string(),
            kind: HealthKind::HeartRate,
            start_at: "2026-12-30T08:00:00Z".to_string(),
            end_at: None,
            value,
            value2: None,
            unit: String::new(),
            external_id: None,
            source: String::new(),
            note: String::new(),
            id: String::new(),
        }
    }

    #[test]
    fn hal_sample_refused_when_absent_and_accepted_when_present() {
        let absent = no_sensor_report();
        assert!(make_health_sample(&absent, sample_req("hal", 72.0)).is_err());
        let mut p = XenHalProbe::default();
        p.ppg = true;
        let present = capability_report(&p);
        let s = make_health_sample(&present, sample_req("hal", 72.0)).unwrap();
        assert_eq!(s.source, "xen-hal:ppg_heart_rate");
        assert_eq!(s.value, 72.0);
    }

    #[test]
    fn synthetic_sample_labelled_and_still_range_validated() {
        let r = no_sensor_report();
        let s = make_health_sample(&r, sample_req("synthetic_test", 80.0)).unwrap();
        assert_eq!(s.source, "xen-synthetic-test-provider");
        // 999 bpm is outside the heart-rate range and must be rejected
        // even from the synthetic provider.
        assert!(make_health_sample(&r, sample_req("synthetic_test", 999.0)).is_err());
    }

    #[test]
    fn sample_kind_must_match_capability() {
        let r = no_sensor_report();
        let mut req = sample_req("synthetic_test", 98.0);
        req.kind = HealthKind::OxygenSaturation; // spo2 cap, not ppg_heart_rate
        assert!(make_health_sample(&r, req).is_err());
        // Empty capability infers the feeding capability from the kind.
        let mut req2 = sample_req("synthetic_test", 98.0);
        req2.capability = String::new();
        req2.kind = HealthKind::OxygenSaturation;
        assert!(make_health_sample(&r, req2).is_ok());
    }
}
