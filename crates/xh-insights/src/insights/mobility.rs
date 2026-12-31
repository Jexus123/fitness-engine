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
pub struct MobilityTrend {
    pub kind: String,
    pub unit: String,
    pub recent_avg: Option<f64>,
    pub baseline_avg: Option<f64>,
    pub pct_change: Option<f64>,
    pub alert: Option<String>,
}

pub fn mobility_trends(samples: &[HealthSample]) -> Vec<MobilityTrend> {
    // (kind, worse_when_down, alert threshold in pct terms handled per kind below)
    let kinds: &[(HealthKind, bool, &str)] = &[
        (HealthKind::WalkingSpeed, true, "walking speed"),
        (HealthKind::WalkingStepLength, true, "step length"),
        (
            HealthKind::WalkingAsymmetryPercent,
            false,
            "walking asymmetry",
        ),
        (
            HealthKind::WalkingDoubleSupportPercent,
            false,
            "double-support time",
        ),
        (HealthKind::WalkingSteadiness, true, "walking steadiness"),
        (
            HealthKind::SixMinuteWalkDistance,
            true,
            "six-minute walk distance",
        ),
        (HealthKind::StairAscentSpeed, true, "stair ascent speed"),
        (HealthKind::StairDescentSpeed, true, "stair descent speed"),
    ];
    let mut out = Vec::new();
    for (kind, worse_down, label) in kinds {
        let map = daily_map(samples, *kind);
        let info = kind.info();
        let last_day = map.keys().filter_map(|d| daynum(d)).max();
        let (mut recent, mut baseline, mut pct, mut alert) = (None, None, None, None);
        if let Some(ln) = last_day {
            let rec = window_values(&map, ln, -29, 0);
            let base = window_values(&map, ln, -119, -30);
            if rec.len() >= 3 {
                recent = mean(&rec).map(round1);
            }
            if base.len() >= 5 {
                baseline = mean(&base).map(round1);
            }
            if let (Some(r), Some(b)) = (recent, baseline) {
                if b.abs() > 1e-9 {
                    pct = Some(round1((r - b) / b.abs() * 100.0));
                    let p = pct.unwrap();
                    let thresh = match kind {
                        HealthKind::StairAscentSpeed | HealthKind::StairDescentSpeed => 10.0,
                        HealthKind::WalkingAsymmetryPercent => 20.0,
                        HealthKind::WalkingDoubleSupportPercent => 10.0,
                        HealthKind::WalkingSteadiness => 3.0,
                        _ => 5.0,
                    };
                    let bad = if *worse_down {
                        p <= -thresh
                    } else {
                        p >= thresh
                    };
                    if bad {
                        alert = Some(format!("{} drifting down/up vs your 90-day baseline ({:+.1}%) — worth watching; trend only, not an event classification", label, p));
                        alert = Some(
                            alert
                                .unwrap()
                                .replace("down/up", if *worse_down { "down" } else { "up" }),
                        );
                    }
                }
            }
        }
        out.push(MobilityTrend {
            kind: kind.as_str().into(),
            unit: info.unit.clone(),
            recent_avg: recent,
            baseline_avg: baseline,
            pct_change: pct,
            alert,
        });
    }
    out
}

// ---------------- sleep-associated vitals ----------------

