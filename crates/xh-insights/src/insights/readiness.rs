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
pub struct ReadinessContributor {
    pub name: String,
    pub score: Option<f64>,
    pub weight: f64,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Readiness {
    pub date: String,
    pub score: Option<f64>,
    pub label: String,
    pub contributors: Vec<ReadinessContributor>,
    pub biggest_drag: Option<String>,
    pub note: String,
}

pub fn readiness(
    samples: &[HealthSample],
    sleeps: &[SleepSession],
    workouts: &[HealthWorkout],
    as_of: &str,
) -> Readiness {
    let as_of_day = daynum(as_of).unwrap_or(0);
    let mut contribs: Vec<ReadinessContributor> = Vec::new();
    // sleep score of the most recent night ending on/before as_of (or starting before it)
    let scores = sleep_scores(sleeps);
    let mut sleep_entry: Option<&SleepScore> = None;
    for sc in scores.iter().filter(|s| !s.is_nap) {
        let end_ok = daynum(&sc.date).map(|n| n <= as_of_day).unwrap_or(false);
        if end_ok {
            sleep_entry = Some(sc);
        }
    }
    if let Some(sc) = sleep_entry {
        contribs.push(ReadinessContributor {
            name: "sleep score".into(),
            score: sc.score,
            weight: 0.35,
            detail: format!("{}: {:.0}/100", sc.label, sc.score.unwrap_or(0.0)),
        });
        let dur = ramp(sc.asleep_minutes, 240.0, 480.0) * 100.0;
        contribs.push(ReadinessContributor {
            name: "last-night duration".into(),
            score: Some(round1(dur)),
            weight: 0.10,
            detail: format!("{:.0} min asleep vs an 8h target", sc.asleep_minutes),
        });
    }
    // HRV vs own 28-day baseline (excluding latest day)
    let (hrv_kind, hrv) = hrv_daily_like_for_like(samples);
    if let Some((ld, lv)) = hrv
        .iter()
        .filter(|(d, _)| daynum(d).map(|n| n <= as_of_day).unwrap_or(false))
        .last()
    {
        if let Some(ln) = daynum(ld) {
            let vals = window_values(&hrv, ln, -28, -1);
            if vals.len() >= 7 {
                if let Some(bm) = median(&vals) {
                    if bm > 0.0 {
                        let dev = (lv - bm) / bm * 100.0;
                        // HRV above baseline is better (v0.10 sign fix, anchored at 75).
                        let s = (75.0 + dev * 2.0).clamp(0.0, 100.0);
                        contribs.push(ReadinessContributor {
                            name: "HRV vs baseline".into(),
                            score: Some(round1(s)),
                            weight: 0.25,
                            detail: format!(
                                "latest {:.1} ms {} vs 28-day median {:.1} ms ({:.1}%)",
                                lv, hrv_kind, bm, dev
                            ),
                        });
                    }
                }
            }
        }
    }
    // resting HR vs own baseline: rise is bad
    let rhr = daily_map(samples, HealthKind::RestingHeartRate);
    if let Some((ld, lv)) = rhr
        .iter()
        .filter(|(d, _)| daynum(d).map(|n| n <= as_of_day).unwrap_or(false))
        .last()
    {
        if let Some(ln) = daynum(ld) {
            let vals = window_values(&rhr, ln, -28, -1);
            if vals.len() >= 7 {
                if let Some(bm) = median(&vals) {
                    if bm > 0.0 {
                        let dev = (lv - bm) / bm * 100.0;
                        // Resting HR above baseline is worse; at baseline scores ~75.
                        let s = (75.0 - dev * 3.0).clamp(0.0, 100.0);
                        contribs.push(ReadinessContributor {
                            name: "resting HR vs baseline".into(),
                            score: Some(round1(s)),
                            weight: 0.20,
                            detail: format!(
                                "latest {:.0} bpm vs 28-day median {:.0} bpm ({:.1}%)",
                                lv, bm, dev
                            ),
                        });
                    }
                }
            }
        }
    }
    // recent load balance
    let load = training_load(workouts, as_of_day);
    if let Some(ratio) = load.ratio {
        let s = if ratio >= 0.8 && ratio <= 1.3 {
            90.0
        } else if ratio < 0.8 {
            70.0
        } else if ratio <= 1.5 {
            60.0
        } else {
            30.0
        };
        contribs.push(ReadinessContributor {
            name: "training load balance".into(),
            score: Some(s),
            weight: 0.10,
            detail: format!("acute:chronic ratio {:.2} ({})", ratio, load.status),
        });
    }
    let usable: Vec<&ReadinessContributor> =
        contribs.iter().filter(|c| c.score.is_some()).collect();
    let (score, label, biggest_drag) = if usable.len() >= 2 {
        let wsum: f64 = usable.iter().map(|c| c.weight).sum();
        let sc = round1(
            usable
                .iter()
                .map(|c| c.score.unwrap() * c.weight)
                .sum::<f64>()
                / wsum,
        );
        let drag = usable
            .iter()
            .min_by(|a, b| {
                a.score
                    .unwrap()
                    .partial_cmp(&b.score.unwrap())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|c| c.name.clone());
        let label = if sc >= 80.0 {
            "ready"
        } else if sc >= 60.0 {
            "steady"
        } else if sc >= 40.0 {
            "take it steady"
        } else {
            "recover first"
        };
        (Some(sc), label.to_string(), drag)
    } else {
        (None, "not enough data".to_string(), None)
    };
    Readiness { date: as_of.to_string(), score, label, contributors: contribs, biggest_drag,
        note: "own transparent wellness estimate from your stored sleep, HRV, resting HR and recent load; contributors shown, weights: sleep .35, HRV .25, resting HR .20, duration .10, load .10. Not a medical score.".into() }
}

// ---------------- training load ----------------

