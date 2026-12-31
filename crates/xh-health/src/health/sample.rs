use super::{parse_timestamp, valid_timestamp, HealthKind};
use crate::auth::sha256_hex;
use serde::{Deserialize, Serialize};
use xh_model::HealthError;
/// One measured/logged health sample. `value2` carries the paired second
/// reading for blood pressure (diastolic, mmHg) and is unused otherwise.
/// `external_id` is the source system's dedup key when known; the server
/// uses it (plus `id`) to make re-imports idempotent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HealthSample {
    #[serde(default)]
    pub id: String,
    pub kind: HealthKind,
    pub start_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_at: Option<String>,
    pub value: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value2: Option<f64>,
    #[serde(default)]
    pub unit: String,
    #[serde(default)]
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    #[serde(default)]
    pub note: String,
}

impl HealthSample {
    pub fn effective_end(&self) -> &str {
        self.end_at.as_deref().unwrap_or(&self.start_at)
    }
    /// Deterministic dedup key for records imported from a source that did
    /// not supply one (e.g. Apple Health export rows have no stable id).
    pub fn dedup_key(&self) -> String {
        if let Some(ext) = &self.external_id {
            if !ext.trim().is_empty() {
                let src = if self.source.is_empty() {
                    "unknown"
                } else {
                    &self.source
                };
                return format!("ext:{}:{}", src, sha256_hex(ext.as_bytes()));
            }
        }
        format!(
            "hash:{}",
            sha256_hex(
                format!(
                    "{:?}|{}|{}|{}|{}|{:?}|{}",
                    self.kind,
                    self.start_at,
                    self.effective_end(),
                    self.source,
                    self.value,
                    self.value2,
                    self.unit
                )
                .as_bytes()
            )
        )
    }
}

/// Convert a sample's value(s) from its stated unit into the canonical unit
/// for its kind. Empty unit = already canonical.
pub(crate) fn convert_unit(
    kind: HealthKind,
    value: f64,
    value2: Option<f64>,
    unit: &str,
) -> Option<(f64, Option<f64>)> {
    use HealthKind::{
        ActiveEnergy, AtrialFibrillationBurden, BasalBodyTemperature, BasalEnergy, BloodGlucose,
        BloodPressure, BodyFatPercent, BodyMass, BodyTemperature, BodyWaterMass, BoneMass,
        CyclingSpeed, DietaryEnergy, Distance, ElevationGained, ExerciseTime, Height, Hydration,
        LeanBodyMass, MindfulMinutes, OxygenSaturation, RunningSpeed, RunningStrideLength,
        SixMinuteWalkDistance, SkinTemperature, SleepingWristTemperature, Speed, StairAscentSpeed,
        StairDescentSpeed, StandTime, TotalEnergy, WaistCircumference, WalkingAsymmetryPercent,
        WalkingDoubleSupportPercent, WalkingSpeed, WalkingSteadiness, WalkingStepLength,
    };
    let u = unit.trim().to_lowercase();
    if u.is_empty() {
        return Some((value, value2));
    }
    let v2 = |f: f64| value2.map(|x| x * f);
    let dist = |v: f64, u: &str| match u {
        "m" | "meter" | "meters" | "metre" | "metres" => Some(v),
        "km" | "kilometer" | "kilometers" | "kilometre" | "kilometres" => Some(v * 1000.0),
        "mi" | "mile" | "miles" => Some(v * 1609.344),
        "yd" | "yard" | "yards" => Some(v * 0.9144),
        _ => None,
    };
    let mass = |v: f64, u: &str| match u {
        "kg" | "kilogram" | "kilograms" => Some(v),
        "lb" | "lbs" | "pound" | "pounds" => Some(v * 0.453_592_37),
        "g" | "gram" | "grams" => Some(v / 1000.0),
        _ => None,
    };
    let length = |v: f64, u: &str| match u {
        "m" | "meter" | "meters" | "metre" | "metres" => Some(v),
        "cm" | "centimeter" | "centimeters" => Some(v / 100.0),
        "mm" | "millimeter" | "millimeters" => Some(v / 1000.0),
        "in" | "inch" | "inches" => Some(v * 0.0254),
        "ft" | "foot" | "feet" => Some(v * 0.3048),
        _ => None,
    };
    let energy = |v: f64, u: &str| match u {
        "kcal" | "kilocalorie" | "kilocalories" | "cal" => {
            Some(if u == "cal" { v / 1000.0 } else { v })
        }
        "kj" | "kilojoule" | "kilojoules" => Some(v / 4.184),
        "j" | "joule" | "joules" => Some(v / 4184.0),
        _ => None,
    };
    let speed = |v: f64, u: &str| match u {
        "m/s" | "mps" => Some(v),
        "km/h" | "kmh" | "kph" => Some(v / 3.6),
        "mph" => Some(v * 0.44704),
        "m/min" => Some(v / 60.0),
        _ => None,
    };
    match kind {
        Distance | SixMinuteWalkDistance | ElevationGained => dist(value, &u).map(|v| (v, v2(1.0))),
        BodyMass | LeanBodyMass | BodyWaterMass | BoneMass => mass(value, &u).map(|v| (v, v2(1.0))),
        Height | WaistCircumference | WalkingStepLength | RunningStrideLength => {
            length(value, &u).map(|v| (v, v2(1.0)))
        }
        ActiveEnergy | BasalEnergy | TotalEnergy | DietaryEnergy => {
            energy(value, &u).map(|v| (v, v2(1.0)))
        }
        OxygenSaturation
        | BodyFatPercent
        | AtrialFibrillationBurden
        | WalkingAsymmetryPercent
        | WalkingDoubleSupportPercent => {
            if u == "%" || u == "percent" {
                // HealthKit percent values can arrive as fractions (0.98).
                let conv = |v: f64| if v > 0.0 && v <= 1.0 { v * 100.0 } else { v };
                Some((conv(value), value2.map(conv)))
            } else if u == "fraction" || u == "1" {
                Some((value * 100.0, value2.map(|x| x * 100.0)))
            } else {
                None
            }
        }
        WalkingSteadiness => {
            if u == "%" || u == "percent" {
                Some((value / 100.0, value2.map(|x| x / 100.0)))
            } else {
                Some((value, value2))
            }
        }
        BloodGlucose => match u.as_str() {
            "mmol/l" | "mmol" => Some((value, value2)),
            "mg/dl" | "mg" => Some((value / 18.016, value2.map(|x| x / 18.016))),
            "g/l" => Some((value * 5.55, value2.map(|x| x * 5.55))),
            _ => None,
        },
        BodyTemperature | SkinTemperature | SleepingWristTemperature | BasalBodyTemperature => {
            match u.as_str() {
                "degc" | "c" | "°c" | "celsius" => Some((value, value2)),
                "degf" | "f" | "°f" | "fahrenheit" => {
                    // Sleeping-wrist deviation has no absolute zero shift scale
                    // difference beyond the factor; converted the same way for
                    // absolute temps. For a deviation, treat as plain scaling.
                    if kind == SleepingWristTemperature {
                        Some((value * 5.0 / 9.0, value2.map(|x| x * 5.0 / 9.0)))
                    } else {
                        Some((
                            (value - 32.0) * 5.0 / 9.0,
                            value2.map(|x| (x - 32.0) * 5.0 / 9.0),
                        ))
                    }
                }
                "k" | "kelvin" => Some((value - 273.15, value2.map(|x| x - 273.15))),
                _ => None,
            }
        }
        BloodPressure => match u.as_str() {
            "mmhg" => Some((value, value2)),
            "kpa" => Some((value * 7.50062, value2.map(|x| x * 7.50062))),
            _ => None,
        },
        ExerciseTime | StandTime | MindfulMinutes => match u.as_str() {
            "min" | "mins" | "minute" | "minutes" => Some((value, value2)),
            "hr" | "hrs" | "h" | "hour" | "hours" => Some((value * 60.0, value2.map(|x| x * 60.0))),
            "s" | "sec" | "secs" | "second" | "seconds" => {
                Some((value / 60.0, value2.map(|x| x / 60.0)))
            }
            _ => None,
        },
        WalkingSpeed | StairAscentSpeed | StairDescentSpeed | RunningSpeed | CyclingSpeed
        | Speed => speed(value, &u).map(|v| (v, v2(1.0))),
        Hydration => match u.as_str() {
            "ml" | "milliliter" | "milliliters" | "millilitre" | "millilitres" => {
                Some((value, value2))
            }
            "l" | "liter" | "liters" | "litre" | "litres" => {
                Some((value * 1000.0, value2.map(|x| x * 1000.0)))
            }
            "cl" => Some((value * 10.0, value2.map(|x| x * 10.0))),
            _ => None,
        },
        _ => {
            let canon = kind.info().unit.to_lowercase();
            if u == canon {
                Some((value, value2))
            } else {
                None
            }
        }
    }
}

/// Validate a sample and rewrite it in canonical units. Returns the
/// canonicalised sample or a typed [`HealthError`] (FND-04): invalid
/// timestamps/units/values are `Invalid`, out-of-range magnitudes are
/// `OutOfRange` (422 at the server boundary).
pub fn validate_sample(mut s: HealthSample) -> Result<HealthSample, HealthError> {
    if !valid_timestamp(&s.start_at) {
        return Err(HealthError::Invalid {
            field: "start_at",
            reason: format!(
                "invalid start_at {:?} (expected ISO 8601 date-time)",
                s.start_at
            ),
        });
    }
    if let Some(end) = &s.end_at {
        if !valid_timestamp(end) {
            return Err(HealthError::Invalid {
                field: "end_at",
                reason: format!("invalid end_at {end:?} (expected ISO 8601 date-time)"),
            });
        }
        if parse_timestamp(end) < parse_timestamp(&s.start_at) {
            return Err(HealthError::Invalid {
                field: "end_at",
                reason: "end_at is before start_at".to_string(),
            });
        }
    }
    if !s.value.is_finite() || s.value2.is_some_and(|v| !v.is_finite()) {
        return Err(HealthError::Invalid {
            field: "value",
            reason: "value must be a finite number".to_string(),
        });
    }
    let (v, v2) =
        convert_unit(s.kind, s.value, s.value2, &s.unit).ok_or_else(|| HealthError::Invalid {
            field: "unit",
            reason: format!("unsupported unit {:?} for {}", s.unit, s.kind.as_str()),
        })?;
    s.value = v;
    s.value2 = v2;
    s.unit = s.kind.info().unit;
    let info = s.kind.info();
    if s.kind == HealthKind::BloodPressure {
        let dia = s.value2.ok_or_else(|| HealthError::Invalid {
            field: "value2",
            reason: "blood_pressure_mmhg needs value2 (diastolic mmHg)".to_string(),
        })?;
        if s.value < info.min || s.value > info.max || dia < 20.0 || dia > 200.0 {
            return Err(HealthError::Invalid {
                field: "blood_pressure",
                reason: format!(
                    "blood pressure out of range (systolic {}..{}, diastolic 20..200)",
                    info.min, info.max
                ),
            });
        }
        if s.value < dia {
            return Err(HealthError::Invalid {
                field: "value",
                reason: "systolic must be >= diastolic".to_string(),
            });
        }
    } else if s.value < info.min || s.value > info.max {
        return Err(HealthError::OutOfRange {
            field: s.kind.as_str(),
            min: info.min,
            max: info.max,
            got: s.value,
        });
    }
    s.source = s.source.trim().to_string();
    Ok(s)
}

// ---------------- sleep ----------------
