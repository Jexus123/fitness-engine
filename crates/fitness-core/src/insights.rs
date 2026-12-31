//! Derived health insights (v0.8): sleep score/consistency, personal
//! baselines, readiness, training load, blood-pressure home protocol,
//! glucose time-in-range, mobility trends, sleep-associated vitals,
//! coverage, correlations, longevity roll-up, race predictor, hearing
//! dose, body-composition trends, cycle analysis, rule-based insights,
//! per-kind goals — plus the logged domains (mental-health assessments,
//! medications/adherence, manual labs) and the sensor-ready record
//! contracts (ECG waveform, audiogram, clinical records, continuous
//! SpO2/respiratory/PPG, camera movement tests, live-HR streams) that
//! native shells will feed later.
//!
//! Every derived number here is our own transparent formula over records
//! actually stored for the profile. Scores show their contributors,
//! thin data yields "not enough data" instead of a number, and wording is
//! wellness-only: no diagnosis, no treatment advice, no copied
//! coefficients from Apple/Garmin/Oura/Whoop/Samsung. Sensor records are
//! stored verbatim with their provenance; synthetic/test payloads stay
//! labelled synthetic and are never presented as measured.

use crate::auth::sha256_hex;
use crate::health::{
    daily_series, parse_timestamp, timestamp_date, validate_sample, HealthCharacteristics,
    HealthKind, HealthSample, HealthWorkout, SleepSession, SleepStageKind,
};
use crate::model::{date_to_day_number, date_weekday, day_number_to_date};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

// ---------------- helpers ----------------

fn mean(xs: &[f64]) -> Option<f64> {
    if xs.is_empty() {
        None
    } else {
        Some(xs.iter().sum::<f64>() / xs.len() as f64)
    }
}
fn median(xs: &[f64]) -> Option<f64> {
    if xs.is_empty() {
        return None;
    }
    let mut v: Vec<f64> = xs.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = v.len();
    Some(if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    })
}
fn stddev(xs: &[f64]) -> Option<f64> {
    let m = mean(xs)?;
    if xs.len() < 2 {
        return Some(0.0);
    }
    Some((xs.iter().map(|x| (x - m) * (x - m)).sum::<f64>() / xs.len() as f64).sqrt())
}
/// 0..1 ramp: 0 at/below `lo`, 1 at/above `hi` (lo < hi).
fn ramp(x: f64, lo: f64, hi: f64) -> f64 {
    if hi <= lo {
        return 1.0;
    }
    ((x - lo) / (hi - lo)).clamp(0.0, 1.0)
}
/// Inverse ramp: 1 at/below `good`, 0 at/above `bad` (good < bad).
fn inv_ramp(x: f64, good: f64, bad: f64) -> f64 {
    1.0 - ramp(x, good, bad)
}
fn daynum(date: &str) -> Option<i64> {
    date_to_day_number(date)
}
fn daily_map(samples: &[HealthSample], kind: HealthKind) -> BTreeMap<String, f64> {
    daily_series(samples, kind).into_iter().collect()
}
fn window_values(
    map: &BTreeMap<String, f64>,
    end_day: i64,
    from_offset: i64,
    to_offset: i64,
) -> Vec<f64> {
    map.iter()
        .filter_map(|(d, v)| {
            let n = daynum(d)?;
            let off = n - end_day;
            if off >= from_offset && off <= to_offset {
                Some(*v)
            } else {
                None
            }
        })
        .collect()
}
fn latest_data_day(samples: &[HealthSample], sleeps: &[SleepSession]) -> Option<i64> {
    let mut best: Option<i64> = None;
    for s in samples {
        if let Some(d) = s.start_at.get(..10) {
            if let Some(n) = daynum(d) {
                best = Some(best.map_or(n, |b| b.max(n)));
            }
        }
    }
    for s in sleeps {
        if let Some(d) = timestamp_date(&s.end_at) {
            if let Some(n) = daynum(&d) {
                best = Some(best.map_or(n, |b| b.max(n)));
            }
        }
    }
    best
}
fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}
fn dedup_ext(source: &str, external_id: &Option<String>, fallback: String) -> String {
    if let Some(ext) = external_id {
        if !ext.trim().is_empty() {
            let src = if source.trim().is_empty() {
                "unknown"
            } else {
                source.trim()
            };
            return format!("ext:{}:{}", src, sha256_hex(ext.as_bytes()));
        }
    }
    sha256_hex(fallback.as_bytes())
}
fn valid_ts(s: &str) -> bool {
    parse_timestamp(s).is_some()
}

// ---------------- sleep score & consistency ----------------

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SleepScore {
    pub date: String,
    pub is_nap: bool,
    pub score: Option<f64>,
    pub label: String,
    pub duration_points: Option<f64>,
    pub consistency_points: Option<f64>,
    pub efficiency_points: Option<f64>,
    pub asleep_minutes: f64,
    pub awake_minutes: f64,
    pub awakenings: usize,
    pub contributors: Vec<String>,
}

fn bedtime_minutes(s: &SleepSession) -> Option<f64> {
    let t = parse_timestamp(&s.start_at)?;
    // minutes since noon, so bedtimes either side of midnight sit together
    Some(((t - 43200).rem_euclid(86400)) as f64 / 60.0)
}

/// Own transparent sleep score (0-100): duration 50 pts (full at >=450 min
/// asleep, zero at <=240), bedtime consistency 25 pts over the last 13
/// nights (full at stddev <=30 min, zero at >=120), efficiency 25 pts
/// (full at >=90% asleep of time in bed, zero at <=60%). Available
/// components are re-weighted; naps are excluded from scores entirely.
pub fn sleep_score_for(session: &SleepSession, history_incl: &[SleepSession]) -> SleepScore {
    let date = timestamp_date(&session.end_at).unwrap_or_default();
    let asleep = session.asleep_minutes();
    let awake = session.awake_minutes();
    let awakenings = session
        .stages
        .iter()
        .filter(|st| st.stage == SleepStageKind::Awake)
        .count();
    let mut contributors: Vec<String> = Vec::new();
    if session.is_nap {
        return SleepScore {
            date,
            is_nap: true,
            score: None,
            label: "nap (excluded from nightly score)".into(),
            duration_points: None,
            consistency_points: None,
            efficiency_points: None,
            asleep_minutes: asleep,
            awake_minutes: awake,
            awakenings,
            contributors,
        };
    }
    let dpts = ramp(asleep, 240.0, 450.0) * 50.0;
    contributors.push(format!(
        "duration {:.0} min asleep ({:.0}/50 pts)",
        asleep, dpts
    ));
    let mut total_w = 50.0f64;
    let mut acc = dpts;
    let mut cpts: Option<f64> = None;
    let mut nights: Vec<&SleepSession> = history_incl.iter().filter(|s| !s.is_nap).collect();
    nights.sort_by(|a, b| a.start_at.cmp(&b.start_at));
    // Consistency is judged on the LAST 13 non-nap nights ending today,
    // never the oldest 13 (v0.10 fix: sort ascending, then drop the front).
    if nights.len() > 13 {
        nights.drain(..nights.len() - 13);
    }
    let beds: Vec<f64> = nights.iter().filter_map(|s| bedtime_minutes(s)).collect();
    if beds.len() >= 3 {
        if let Some(sd) = stddev(&beds) {
            cpts = Some(inv_ramp(sd, 30.0, 120.0) * 25.0);
            contributors.push(format!(
                "bedtime consistency stddev {:.0} min over {} nights ({:.0}/25 pts)",
                sd,
                beds.len(),
                cpts.unwrap()
            ));
            acc += cpts.unwrap();
            total_w += 25.0;
        }
    } else {
        contributors.push("bedtime consistency: not enough nights logged (needs 3+)".into());
    }
    let mut epts: Option<f64> = None;
    if let Some(eff) = session.efficiency() {
        epts = Some(ramp(eff, 0.60, 0.90) * 25.0);
        contributors.push(format!(
            "efficiency {:.0}% asleep ({:.0}/25 pts)",
            eff * 100.0,
            epts.unwrap()
        ));
        acc += epts.unwrap();
        total_w += 25.0;
    }
    let score = round1(acc / total_w * 100.0);
    let label = if score >= 85.0 {
        "steady night"
    } else if score >= 70.0 {
        "fair night"
    } else if score >= 50.0 {
        "disrupted night"
    } else {
        "poor night"
    };
    SleepScore {
        date,
        is_nap: false,
        score: Some(score),
        label: label.into(),
        duration_points: Some(round1(dpts)),
        consistency_points: cpts.map(round1),
        efficiency_points: epts.map(round1),
        asleep_minutes: asleep,
        awake_minutes: awake,
        awakenings,
        contributors,
    }
}

pub fn sleep_scores(sessions: &[SleepSession]) -> Vec<SleepScore> {
    let mut sorted: Vec<SleepSession> = sessions.to_vec();
    sorted.sort_by(|a, b| a.end_at.cmp(&b.end_at));
    let mut out = Vec::new();
    for (i, s) in sorted.iter().enumerate() {
        let hist: Vec<SleepSession> = sorted[..=i].to_vec();
        out.push(sleep_score_for(s, &hist));
    }
    out
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SleepConsistency {
    pub nights: usize,
    pub target_minutes: f64,
    pub bedtime_stddev_min: Option<f64>,
    pub sleep_debt_7d_min: Option<f64>,
    pub sleep_debt_14d_min: Option<f64>,
    pub avg_awakenings: Option<f64>,
    pub avg_waso_min: Option<f64>,
    pub weekend_weekday_midpoint_shift_min: Option<f64>,
    pub note: String,
}

pub fn sleep_consistency(sessions: &[SleepSession]) -> SleepConsistency {
    let target_minutes = 480.0;
    let mut nights: Vec<&SleepSession> = sessions.iter().filter(|s| !s.is_nap).collect();
    nights.sort_by(|a, b| a.start_at.cmp(&b.start_at));
    let n = nights.len();
    if n == 0 {
        return SleepConsistency {
            nights: 0,
            target_minutes,
            bedtime_stddev_min: None,
            sleep_debt_7d_min: None,
            sleep_debt_14d_min: None,
            avg_awakenings: None,
            avg_waso_min: None,
            weekend_weekday_midpoint_shift_min: None,
            note: "not enough sleep logged yet".into(),
        };
    }
    let beds: Vec<f64> = nights
        .iter()
        .rev()
        .take(13)
        .filter_map(|s| bedtime_minutes(s))
        .collect();
    let bedtime_stddev_min = if beds.len() >= 3 {
        stddev(&beds).map(round1)
    } else {
        None
    };
    let debt = |take: usize| -> Option<f64> {
        let part: Vec<f64> = nights
            .iter()
            .rev()
            .take(take)
            .map(|s| (target_minutes - s.asleep_minutes()).max(0.0))
            .collect();
        if part.is_empty() {
            None
        } else {
            Some(round1(part.iter().sum()))
        }
    };
    let awks: Vec<f64> = nights
        .iter()
        .rev()
        .take(14)
        .map(|s| {
            s.stages
                .iter()
                .filter(|st| st.stage == SleepStageKind::Awake)
                .count() as f64
        })
        .collect();
    let waso: Vec<f64> = nights
        .iter()
        .rev()
        .take(14)
        .map(|s| s.awake_minutes())
        .collect();
    let midpoint = |s: &SleepSession| -> Option<(bool, f64)> {
        let a = parse_timestamp(&s.start_at)?;
        let b = parse_timestamp(&s.end_at)?;
        let mid = (a + b) / 2;
        let d = day_number_to_date(mid.div_euclid(86400));
        let wd = date_weekday(&d)?;
        Some((wd >= 6, (mid.rem_euclid(86400)) as f64 / 60.0))
    };
    let mut wk: Vec<f64> = Vec::new();
    let mut wd: Vec<f64> = Vec::new();
    for s in nights.iter().rev().take(28) {
        if let Some((is_wknd, mins)) = midpoint(s) {
            if is_wknd {
                wk.push(mins);
            } else {
                wd.push(mins);
            }
        }
    }
    let shift = match (mean(&wk), mean(&wd)) {
        (Some(a), Some(b)) => {
            let mut d = (a - b).abs();
            if d > 720.0 {
                d = 1440.0 - d;
            }
            Some(round1(d))
        }
        _ => None,
    };
    SleepConsistency { nights: n, target_minutes,
        bedtime_stddev_min, sleep_debt_7d_min: debt(7), sleep_debt_14d_min: debt(14),
        avg_awakenings: mean(&awks).map(round1), avg_waso_min: mean(&waso).map(round1),
        weekend_weekday_midpoint_shift_min: shift,
        note: "debt is minutes below an 8h personal target over the nights logged; WASO is awake time inside logged sleep".into() }
}

// ---------------- personal baselines ----------------

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Baseline {
    pub kind: String,
    pub unit: String,
    pub latest_date: Option<String>,
    pub latest_value: Option<f64>,
    pub baseline_median: Option<f64>,
    pub baseline_days: usize,
    pub deviation_pct: Option<f64>,
    pub deviation_abs: Option<f64>,
    pub flag: Option<String>,
}

const BASELINE_KINDS: &[HealthKind] = &[
    HealthKind::HrvSdnn,
    HealthKind::HrvRmssd,
    HealthKind::RestingHeartRate,
    HealthKind::RespiratoryRate,
    HealthKind::OxygenSaturation,
    HealthKind::SkinTemperature,
    HealthKind::SleepingWristTemperature,
];

fn baseline_for_kind(samples: &[HealthSample], kind: HealthKind, as_of_day: i64) -> Baseline {
    let info = kind.info();
    let map = daily_map(samples, kind);
    let upto: Vec<(String, f64)> = map
        .iter()
        .filter(|(d, _)| daynum(d).map(|n| n <= as_of_day).unwrap_or(false))
        .map(|(d, v)| (d.clone(), *v))
        .collect();
    let (latest_date, latest_value) = match upto.last() {
        Some((d, v)) => (Some(d.clone()), Some(*v)),
        None => (None, None),
    };
    let (mut baseline_median, mut baseline_days, mut dev_pct, mut dev_abs, mut flag) =
        (None, 0usize, None, None, None);
    if let (Some(ld), Some(lv)) = (&latest_date, latest_value) {
        if let Some(ln) = daynum(ld) {
            let vals = window_values(&map, ln, -28, -1);
            baseline_days = vals.len();
            if vals.len() >= 7 {
                baseline_median = median(&vals);
                if let Some(bm) = baseline_median {
                    dev_abs = Some(round1(lv - bm));
                    if bm.abs() > 1e-9 {
                        dev_pct = Some(round1((lv - bm) / bm.abs() * 100.0));
                    }
                    let pct = dev_pct.unwrap_or(0.0);
                    let abs = dev_abs.unwrap();
                    flag = match kind {
                        HealthKind::HrvSdnn | HealthKind::HrvRmssd if pct <= -10.0 =>
                            Some(format!("{} is {:.1}% below your 28-day baseline ({:.1} {}) — a personal-pattern flag, not a diagnosis", info.name, pct, lv, info.unit)),
                        HealthKind::RestingHeartRate if pct >= 5.0 =>
                            Some(format!("resting heart rate is {:.1}% above your 28-day baseline ({:.1} {}) — a personal-pattern flag, not a diagnosis", pct, lv, info.unit)),
                        HealthKind::RespiratoryRate if abs >= 2.0 =>
                            Some(format!("respiratory rate is {:.1}/min from your 28-day baseline ({:.1} {}) — a personal-pattern flag, not a diagnosis", abs, lv, info.unit)),
                        HealthKind::OxygenSaturation if abs <= -2.0 =>
                            Some(format!("blood oxygen is {:.1} pts below your 28-day baseline ({:.1}%) — a personal-pattern flag, not a diagnosis", abs, lv)),
                        HealthKind::SkinTemperature | HealthKind::SleepingWristTemperature if abs.abs() >= 1.0 =>
                            Some(format!("{} deviates {:.1} degC from your 28-day baseline ({:.1} {}) — a personal-pattern flag, not a diagnosis", info.name, abs, lv, info.unit)),
                        _ => None,
                    };
                }
            }
        }
    }
    Baseline {
        kind: kind.as_str().into(),
        unit: info.unit.clone(),
        latest_date,
        latest_value: latest_value.map(round1),
        baseline_median: baseline_median.map(round1),
        baseline_days,
        deviation_pct: dev_pct,
        deviation_abs: dev_abs,
        flag,
    }
}

pub fn personal_baselines(samples: &[HealthSample], as_of_day: i64) -> Vec<Baseline> {
    BASELINE_KINDS
        .iter()
        .map(|k| baseline_for_kind(samples, *k, as_of_day))
        .collect()
}

/// HRV daily series compared like-for-like only (v0.10): SDNN and RMSSD
/// are different metrics and must never be merged into one series (the
/// old merge let same-day RMSSD silently overwrite SDNN). SDNN is
/// preferred when present (Apple Watch data); otherwise the RMSSD series
/// is used on its own. Returns (kind label, daily map).
fn hrv_daily_like_for_like(samples: &[HealthSample]) -> (&'static str, BTreeMap<String, f64>) {
    let sdnn = daily_map(samples, HealthKind::HrvSdnn);
    if !sdnn.is_empty() {
        return ("SDNN", sdnn);
    }
    ("RMSSD", daily_map(samples, HealthKind::HrvRmssd))
}

fn hrv_daily(samples: &[HealthSample]) -> BTreeMap<String, f64> {
    hrv_daily_like_for_like(samples).1
}

// ---------------- readiness ----------------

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

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TrainingLoad {
    pub acute_load: f64,
    pub last_7d_load: f64,
    pub chronic_weekly_load: Option<f64>,
    pub ratio: Option<f64>,
    pub monotony: Option<f64>,
    pub strain: Option<f64>,
    pub recovery_hint_hours: Option<f64>,
    pub status: String,
    pub workouts_considered: usize,
    pub note: String,
}

/// Per-workout load. With resting HR + HRmax available this is Banister
/// TRIMP: duration_min * HRr * 0.64 * e^(1.92*HRr) (male) or
/// 0.86 * e^(1.67*HRr) (female), HRr = (HRavg - HRrest) / (HRmax - HRrest)
/// clamped to 0..=1. Without heart rate, session-RPE (Foster: RPE 0-10 x
/// minutes) is the fallback. Without either, the legacy duration x
/// intensity-factor estimate is kept only so context-free callers still
/// produce a load; the note on TrainingLoad says which basis was used.
fn workout_load_minutes(
    w: &HealthWorkout,
    resting_hr: Option<f64>,
    hr_max: Option<f64>,
    female: bool,
) -> f64 {
    let dur = w.duration_minutes().max(0.0);
    if dur <= 0.0 {
        return 0.0;
    }
    if let (Some(hr), Some(rest), Some(max)) = (w.avg_heart_rate_bpm, resting_hr, hr_max) {
        if max > rest && rest > 0.0 {
            let hrr = ((hr - rest) / (max - rest)).clamp(0.0, 1.0);
            let factor = if female {
                0.86 * (1.67 * hrr).exp()
            } else {
                0.64 * (1.92 * hrr).exp()
            };
            return dur * hrr * factor;
        }
    }
    if let Some(rpe) = w.rpe {
        return dur * rpe.clamp(0.0, 10.0);
    }
    let intensity = if let Some(hr) = w.avg_heart_rate_bpm {
        ((hr - 55.0) / 50.0).clamp(0.5, 2.5)
    } else if let Some(e) = w.energy_kcal {
        if dur > 0.0 {
            (e / dur / 10.0).clamp(0.4, 2.5)
        } else {
            1.0
        }
    } else {
        1.0
    };
    dur * intensity
}

/// Banister TRIMP load with an acute:chronic workload ratio built from
/// exponentially weighted moving averages (Williams et al. 2017):
/// acute EWMA lambda = 2/(7+1) = 0.25, chronic EWMA lambda = 2/(28+1).
/// ACWR = EWMA_acute / EWMA_chronic. ACWR is a guide only — its predictive
/// value is contested (Impellizzeri et al. 2020) and it is never presented
/// here as an injury prediction. `acute_load` / `chronic_weekly_load` are
/// the EWMAs expressed as weekly-equivalent load (daily EWMA x 7).
/// Monotony/strain follow Foster (population SD over the last 7 days).
pub fn training_load_with_context(
    workouts: &[HealthWorkout],
    as_of_day: i64,
    resting_hr: Option<f64>,
    hr_max: Option<f64>,
    female: bool,
) -> TrainingLoad {
    let mut daily: BTreeMap<i64, f64> = BTreeMap::new();
    let mut considered = 0usize;
    let mut last_load: Option<(i64, f64)> = None;
    for w in workouts {
        if let Some(d) = timestamp_date(&w.start_at) {
            if let Some(n) = daynum(&d) {
                if n <= as_of_day {
                    let l = workout_load_minutes(w, resting_hr, hr_max, female);
                    *daily.entry(n).or_insert(0.0) += l;
                    considered += 1;
                    last_load = Some((n, l));
                }
            }
        }
    }
    let at = |off: i64| daily.get(&(as_of_day + off)).copied().unwrap_or(0.0);
    let last7: Vec<f64> = (-6..=0).map(at).collect();
    let last7_sum: f64 = last7.iter().sum();
    // EWMA over calendar days from the first considered workout to as_of
    // (unlogged days contribute 0). Lambda_a = 0.25, lambda_c = 2/29.
    let (acute_load, chronic_weekly, ratio) = match daily.keys().min() {
        Some(&first) => {
            let (la, lc) = (2.0 / 8.0, 2.0 / 29.0);
            let (mut ea, mut ec) = (0.0f64, 0.0f64);
            let mut n = first;
            while n <= as_of_day {
                let l = daily.get(&n).copied().unwrap_or(0.0);
                ea = la * l + (1.0 - la) * ea;
                ec = lc * l + (1.0 - lc) * ec;
                n += 1;
            }
            let span_days = as_of_day - first;
            let chronic = if span_days >= 14 && ec > 0.0 {
                Some(round1(ec * 7.0))
            } else {
                None
            };
            let ratio = match chronic {
                Some(c) if c > 0.0 => Some(round1((ea / ec) * 100.0) / 100.0),
                _ => None,
            };
            (round1(ea * 7.0), chronic, ratio)
        }
        None => (0.0, None, None),
    };
    let monotony = match (mean(&last7), stddev(&last7)) {
        (Some(m), Some(sd)) if sd > 0.0 => Some(round1(m / sd)),
        _ => None,
    };
    let strain = monotony.map(|m| round1(last7_sum * m));
    let recovery_hint_hours = match last_load {
        Some((n, l)) if as_of_day - n <= 3 && l > 0.0 => Some(round1((l * 0.6).clamp(2.0, 72.0))),
        _ => None,
    };
    let status = if considered == 0 {
        "no data".to_string()
    } else if last7_sum <= 0.0 {
        "deloading / rest week".to_string()
    } else {
        match ratio {
            None => "new load (no baseline yet)".to_string(),
            Some(r) if r < 0.8 => "building".to_string(),
            Some(r) if r <= 1.3 => "steady".to_string(),
            Some(r) if r <= 1.5 => "elevated".to_string(),
            Some(_) => "spike \u{2014} ease off".to_string(),
        }
    };
    let basis = if resting_hr.is_some() && hr_max.is_some() {
        "Banister TRIMP from avg HR + resting HR + HRmax"
    } else {
        "session-RPE where logged, else duration x intensity estimate"
    };
    TrainingLoad { acute_load, last_7d_load: round1(last7_sum), chronic_weekly_load: chronic_weekly,
        ratio, monotony, strain, recovery_hint_hours, status, workouts_considered: considered,
        note: format!("load basis: {}; acute:chronic from EWMA (lambda 0.25 / 0.069) over calendar days; ACWR is a guide only (evidence contested) \u{2014} not an injury prediction. Monotony/strain follow Foster (population SD). An estimate from logged workouts only.", basis) }
}

pub fn training_load(workouts: &[HealthWorkout], as_of_day: i64) -> TrainingLoad {
    training_load_with_context(workouts, as_of_day, None, None, false)
}

/// Resting-HR baseline for TRIMP/zones context: median of daily resting HR
/// over the 28 days before `as_of_day` (excluding as_of itself).
pub fn resting_hr_baseline(samples: &[HealthSample], as_of_day: i64) -> Option<f64> {
    let map = daily_map(samples, HealthKind::RestingHeartRate);
    let vals = window_values(&map, as_of_day, -28, -1);
    if vals.len() >= 3 {
        median(&vals)
    } else {
        None
    }
}

// ---------------- blood pressure 7-day protocol ----------------

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BpProtocol {
    pub days_with_readings: usize,
    pub readings: usize,
    pub protocol_7d_avg_systolic: Option<f64>,
    pub protocol_7d_avg_diastolic: Option<f64>,
    pub protocol_first_day_excluded: Option<String>,
    pub avg_last_7d_systolic: Option<f64>,
    pub avg_last_7d_diastolic: Option<f64>,
    pub avg_last_30d_systolic: Option<f64>,
    pub avg_last_30d_diastolic: Option<f64>,
    pub morning_avg_systolic: Option<f64>,
    pub evening_avg_systolic: Option<f64>,
    pub complete_protocol: bool,
    /// True only for a full ESH/AHA home protocol in the window used:
    /// 7 consecutive days, AM+PM pairs (2 readings 1 min apart), day 1 discarded.
    pub protocol_window_complete: bool,
    /// days in the protocol window that have both an AM pair and a PM pair.
    pub protocol_complete_days: usize,
    /// ESH 2023 home threshold: avg >= 135/85.
    pub flag_esh_135_85: bool,
    /// AHA 2017 home threshold (option): avg >= 130/80.
    pub flag_aha_130_80: bool,
    pub note: String,
}

pub fn bp_protocol(samples: &[HealthSample]) -> BpProtocol {
    let mut bps: Vec<&HealthSample> = samples
        .iter()
        .filter(|s| s.kind == HealthKind::BloodPressure && s.value2.is_some())
        .collect();
    bps.sort_by(|a, b| a.start_at.cmp(&b.start_at));
    let readings = bps.len();
    let mut days: Vec<String> = Vec::new();
    for s in &bps {
        if let Some(d) = timestamp_date(&s.start_at) {
            if !days.contains(&d) {
                days.push(d);
            }
        }
    }
    days.sort();
    let days_with_readings = days.len();
    let avg_pair = |list: &[&HealthSample]| -> (Option<f64>, Option<f64>) {
        if list.is_empty() {
            (None, None)
        } else {
            (
                Some(round1(
                    list.iter().map(|s| s.value).sum::<f64>() / list.len() as f64,
                )),
                Some(round1(
                    list.iter().filter_map(|s| s.value2).sum::<f64>() / list.len() as f64,
                )),
            )
        }
    };
    let (mut p_sys, mut p_dia, mut p_excluded) = (None, None, None);
    let mut protocol_window_complete = false;
    let mut protocol_complete_days = 0usize;
    if days_with_readings >= 2 {
        // ESH 2023 / AHA home protocol: the most recent 7 CONSECUTIVE
        // calendar days ending at the latest reading day; day 1 discarded.
        let latest_n = days.last().and_then(|d| daynum(d));
        let window: Vec<String> = match latest_n {
            Some(ln) => (0..7)
                .map(|i| day_number_to_date(ln - 6 + i))
                .filter(|d| days.contains(d))
                .collect(),
            None => Vec::new(),
        };
        let consecutive7 = window.len() == 7;
        // A day is protocol-complete with an AM pair and a PM pair: pairs are
        // readings 1 minute apart (same minute or the next minute).
        let ts_of = |s: &HealthSample| parse_timestamp(&s.start_at);
        let has_pair = |list: &[&HealthSample]| -> bool {
            let mut secs: Vec<i64> = list.iter().filter_map(|s| ts_of(s)).collect();
            secs.sort();
            secs.windows(2)
                .any(|w| w[1] - w[0] >= 30 && w[1] - w[0] <= 90)
        };
        let hour_of = |s: &HealthSample| -> i64 {
            s.start_at
                .get(11..13)
                .and_then(|h| h.parse::<i64>().ok())
                .unwrap_or(12)
        };
        for d in &window {
            let day_list: Vec<&HealthSample> = bps
                .iter()
                .copied()
                .filter(|s| timestamp_date(&s.start_at).as_deref() == Some(d.as_str()))
                .collect();
            let am: Vec<&HealthSample> = day_list
                .iter()
                .copied()
                .filter(|s| {
                    let h = hour_of(s);
                    h >= 5 && h < 12
                })
                .collect();
            let pm: Vec<&HealthSample> = day_list
                .iter()
                .copied()
                .filter(|s| hour_of(s) >= 17)
                .collect();
            if has_pair(&am) && has_pair(&pm) {
                protocol_complete_days += 1;
            }
        }
        protocol_window_complete = consecutive7 && protocol_complete_days == 7;
        let mut sorted_days = window.clone();
        sorted_days.sort();
        p_excluded = sorted_days.first().cloned();
        let kept_days: Vec<String> = sorted_days.iter().skip(1).cloned().collect();
        let kept: Vec<&HealthSample> = bps
            .iter()
            .copied()
            .filter(|s| {
                timestamp_date(&s.start_at)
                    .map(|d| kept_days.contains(&d))
                    .unwrap_or(false)
            })
            .collect();
        let (a, b) = avg_pair(&kept);
        p_sys = a;
        p_dia = b;
    }
    let flag_esh = matches!((p_sys, p_dia), (Some(s), Some(d)) if s >= 135.0 || d >= 85.0);
    let flag_aha = matches!((p_sys, p_dia), (Some(s), Some(d)) if s >= 130.0 || d >= 80.0);
    let latest_day = days.last().and_then(|d| daynum(d));
    let (mut a7s, mut a7d, mut a30s, mut a30d) = (None, None, None, None);
    if let Some(ln) = latest_day {
        let in_cal = |back: i64| -> Vec<&HealthSample> {
            bps.iter()
                .copied()
                .filter(|s| {
                    timestamp_date(&s.start_at)
                        .and_then(|d| daynum(&d))
                        .map(|n| n >= ln - back && n <= ln)
                        .unwrap_or(false)
                })
                .collect()
        };
        let (a, b) = avg_pair(&in_cal(6));
        a7s = a;
        a7d = b;
        let (a, b) = avg_pair(&in_cal(29));
        a30s = a;
        a30d = b;
    }
    let hour_of = |s: &HealthSample| -> i64 {
        s.start_at
            .get(11..13)
            .and_then(|h| h.parse::<i64>().ok())
            .unwrap_or(12)
    };
    let (m_sys, _) = avg_pair(
        &bps.iter()
            .copied()
            .filter(|s| {
                let h = hour_of(s);
                h >= 5 && h < 12
            })
            .collect::<Vec<_>>(),
    );
    let (e_sys, _) = avg_pair(
        &bps.iter()
            .copied()
            .filter(|s| hour_of(s) >= 17)
            .collect::<Vec<_>>(),
    );
    BpProtocol { days_with_readings, readings, protocol_7d_avg_systolic: p_sys, protocol_7d_avg_diastolic: p_dia,
        protocol_first_day_excluded: p_excluded, avg_last_7d_systolic: a7s, avg_last_7d_diastolic: a7d,
        avg_last_30d_systolic: a30s, avg_last_30d_diastolic: a30d, morning_avg_systolic: m_sys, evening_avg_systolic: e_sys,
        complete_protocol: protocol_window_complete,
        protocol_window_complete,
        protocol_complete_days,
        flag_esh_135_85: flag_esh,
        flag_aha_130_80: flag_aha,
        note: "ESH 2023/AHA home protocol: 7 consecutive days, AM+PM pairs 1 minute apart, day 1 discarded; the protocol average uses kept days of the most recent such window. Flags: >=135/85 (ESH), >=130/80 (AHA option). For review with a clinician — not a diagnosis.".into() }
}

// ---------------- glucose time-in-range ----------------

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GlucoseTir {
    pub readings: usize,
    pub in_range_percent: Option<f64>,
    pub below_percent: Option<f64>,
    pub above_percent: Option<f64>,
    /// % of readings below 3.0 mmol/L (Battelino 2019 target < 1%).
    pub below_3_percent: Option<f64>,
    /// % of readings above 13.9 mmol/L (Battelino 2019 target < 5%).
    pub above_13_9_percent: Option<f64>,
    pub mean_mmol_l: Option<f64>,
    pub cv_percent: Option<f64>,
    /// True when CV exceeds 36% (Battelino 2019 stability target).
    pub cv_above_36_flag: bool,
    pub enough_data: bool,
    pub note: String,
}

/// Time-in-range over stored glucose readings (mmol/L): target range
/// 3.9-10.0 (>70%), below 3.9, above 10.0, plus the Battelino 2019 bands
/// below 3.0 (target <1%) and above 13.9 (target <5%), and a CV >36% flag.
/// These are percentages of readings, not CGM wear time.
pub fn glucose_tir(samples: &[HealthSample]) -> GlucoseTir {
    let vals: Vec<f64> = samples
        .iter()
        .filter(|s| s.kind == HealthKind::BloodGlucose)
        .map(|s| s.value)
        .collect();
    let n = vals.len();
    let pct = |c: usize| Some(round1(c as f64 / n as f64 * 100.0));
    if n < 5 {
        return GlucoseTir {
            readings: n,
            in_range_percent: None,
            below_percent: None,
            above_percent: None,
            below_3_percent: None,
            above_13_9_percent: None,
            mean_mmol_l: mean(&vals).map(round1),
            cv_percent: None,
            cv_above_36_flag: false,
            enough_data: false,
            note: "not enough glucose readings yet (needs 5+)".into(),
        };
    }
    let below = vals.iter().filter(|v| **v < 3.9).count();
    let above = vals.iter().filter(|v| **v > 10.0).count();
    let inside = vals.iter().filter(|v| **v >= 3.9 && **v <= 10.0).count();
    let below3 = vals.iter().filter(|v| **v < 3.0).count();
    let above139 = vals.iter().filter(|v| **v > 13.9).count();
    let m = mean(&vals).unwrap_or(0.0);
    let cv = match stddev(&vals) {
        Some(sd) if m > 0.0 => Some(round1(sd / m * 100.0)),
        _ => None,
    };
    let cv_above_36_flag = matches!(cv, Some(c) if c > 36.0);
    GlucoseTir { readings: n, in_range_percent: pct(inside),
        below_percent: pct(below), above_percent: pct(above),
        below_3_percent: pct(below3), above_13_9_percent: pct(above139),
        mean_mmol_l: Some(round1(m)), cv_percent: cv, cv_above_36_flag, enough_data: true,
        note: "time-in-range 3.9-10.0 mmol/L target >70% (Battelino 2019); <3.0 target <1%, >13.9 target <5%, CV flag >36%. Percentages are over stored readings; samples are readings, not continuous wear time".into() }
}

// ---------------- mobility trends ----------------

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

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SleepVitals {
    pub session_id: String,
    pub start_at: String,
    pub end_at: String,
    pub heart_rate_avg: Option<f64>,
    pub heart_rate_min: Option<f64>,
    pub spo2_avg: Option<f64>,
    pub spo2_min: Option<f64>,
    pub spo2_below_90_count: usize,
    pub respiratory_rate_avg: Option<f64>,
    pub hrv_sdnn_avg: Option<f64>,
    pub hrv_rmssd_avg: Option<f64>,
    pub note: String,
}

fn overlap_stats(
    samples: &[HealthSample],
    kind: HealthKind,
    a: i64,
    b: i64,
) -> (Option<f64>, Option<f64>, usize) {
    let vals: Vec<f64> = samples
        .iter()
        .filter(|s| s.kind == kind)
        .filter_map(|s| {
            let t = parse_timestamp(&s.start_at)?;
            if t >= a && t < b {
                Some(s.value)
            } else {
                None
            }
        })
        .collect();
    (
        mean(&vals).map(round1),
        vals.iter()
            .copied()
            .fold(None::<f64>, |acc, v| Some(acc.map_or(v, |m| m.min(v)))),
        vals.len(),
    )
}

pub fn sleep_vitals(samples: &[HealthSample], session: &SleepSession) -> SleepVitals {
    let (a, b) = (
        parse_timestamp(&session.start_at).unwrap_or(0),
        parse_timestamp(&session.end_at).unwrap_or(0),
    );
    let (hr_avg, hr_min, _) = overlap_stats(samples, HealthKind::HeartRate, a, b);
    let (spo2_avg, spo2_min, _) = overlap_stats(samples, HealthKind::OxygenSaturation, a, b);
    let dips = samples
        .iter()
        .filter(|s| s.kind == HealthKind::OxygenSaturation)
        .filter(|s| {
            parse_timestamp(&s.start_at)
                .map(|t| t >= a && t < b)
                .unwrap_or(false)
                && s.value < 90.0
        })
        .count();
    let (rr_avg, _, _) = overlap_stats(samples, HealthKind::RespiratoryRate, a, b);
    let (sdnn, _, _) = overlap_stats(samples, HealthKind::HrvSdnn, a, b);
    let (rmssd, _, _) = overlap_stats(samples, HealthKind::HrvRmssd, a, b);
    SleepVitals { session_id: session.id.clone(), start_at: session.start_at.clone(), end_at: session.end_at.clone(),
        heart_rate_avg: hr_avg, heart_rate_min: hr_min, spo2_avg, spo2_min, spo2_below_90_count: dips,
        respiratory_rate_avg: rr_avg, hrv_sdnn_avg: sdnn, hrv_rmssd_avg: rmssd,
        note: "computed from stored samples overlapping this sleep window; dip count is a wellness proxy only, not apnea detection".into() }
}

// ---------------- coverage ----------------

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Coverage {
    pub window_days: i64,
    pub days: usize,
    pub sleep_days: usize,
    pub hrv_days: usize,
    pub resting_hr_days: usize,
    pub sleep_percent: f64,
    pub hrv_percent: f64,
    pub resting_hr_percent: f64,
    pub overall_percent: Option<f64>,
}

pub fn coverage_score(
    samples: &[HealthSample],
    sleeps: &[SleepSession],
    as_of_day: i64,
) -> Coverage {
    let window_days = 30i64;
    let in_window = |d: &str| {
        daynum(d)
            .map(|n| n > as_of_day - window_days && n <= as_of_day)
            .unwrap_or(false)
    };
    let mut sleep_dates: Vec<String> = Vec::new();
    for s in sleeps.iter().filter(|s| !s.is_nap) {
        if let Some(d) = timestamp_date(&s.end_at) {
            if in_window(&d) && !sleep_dates.contains(&d) {
                sleep_dates.push(d);
            }
        }
    }
    let hrv = hrv_daily(samples);
    let hrv_days = hrv.keys().filter(|d| in_window(d)).count();
    let rhr = daily_map(samples, HealthKind::RestingHeartRate);
    let resting = rhr.keys().filter(|d| in_window(d)).count();
    let pct = |n: usize| round1(n as f64 / window_days as f64 * 100.0);
    let (sp, hp, rp) = (pct(sleep_dates.len()), pct(hrv_days), pct(resting));
    Coverage {
        window_days,
        days: sleep_dates.len(),
        sleep_days: sleep_dates.len(),
        hrv_days,
        resting_hr_days: resting,
        sleep_percent: sp,
        hrv_percent: hp,
        resting_hr_percent: rp,
        overall_percent: Some(round1((sp + hp + rp) / 3.0)),
    }
}

// ---------------- correlations ----------------

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Correlation {
    pub pair: String,
    pub x_label: String,
    pub y_label: String,
    pub n: usize,
    pub r: Option<f64>,
    pub note: String,
}

fn pearson(pairs: &[(f64, f64)]) -> Option<f64> {
    if pairs.len() < 8 {
        return None;
    }
    let xs: Vec<f64> = pairs.iter().map(|p| p.0).collect();
    let ys: Vec<f64> = pairs.iter().map(|p| p.1).collect();
    let (mx, my) = (mean(&xs)?, mean(&ys)?);
    let (mut num, mut dx, mut dy) = (0.0, 0.0, 0.0);
    for (x, y) in pairs {
        num += (x - mx) * (y - my);
        dx += (x - mx) * (x - mx);
        dy += (y - my) * (y - my);
    }
    if dx <= 0.0 || dy <= 0.0 {
        return None;
    }
    Some(round1(num / (dx.sqrt() * dy.sqrt()) * 100.0) / 100.0)
}

fn corr_entry(pair: &str, xl: &str, yl: &str, pairs: &[(f64, f64)]) -> Correlation {
    let r = pearson(pairs);
    let note = match r {
        Some(v) if v.abs() >= 0.5 => {
            "moderate correlation in your stored data — correlation is not causation".into()
        }
        Some(v) if v.abs() >= 0.3 => {
            "weak-moderate correlation in your stored data — correlation is not causation".into()
        }
        Some(_) => "weak correlation in your stored data — likely noise at this sample size".into(),
        None => "not enough paired data yet (needs 8+ pairs)".into(),
    };
    Correlation {
        pair: pair.into(),
        x_label: xl.into(),
        y_label: yl.into(),
        n: pairs.len(),
        r,
        note,
    }
}

pub fn correlations(samples: &[HealthSample], sleeps: &[SleepSession]) -> Vec<Correlation> {
    let mut out = Vec::new();
    let rhr = daily_map(samples, HealthKind::RestingHeartRate);
    let hrv = hrv_daily(samples);
    let exercise = daily_map(samples, HealthKind::ExerciseTime);
    let glucose = daily_map(samples, HealthKind::BloodGlucose);
    let stress = daily_map(samples, HealthKind::Stress);
    let mut p_sleep_rhr: Vec<(f64, f64)> = Vec::new();
    let mut p_sleep_hrv: Vec<(f64, f64)> = Vec::new();
    let mut p_caffeine_latency: Vec<(f64, f64)> = Vec::new();
    let mut nights: Vec<&SleepSession> = sleeps.iter().filter(|s| !s.is_nap).collect();
    nights.sort_by(|a, b| a.end_at.cmp(&b.end_at));
    for s in &nights {
        if let Some(wake) = timestamp_date(&s.end_at) {
            if let Some(v) = rhr.get(&wake) {
                p_sleep_rhr.push((s.asleep_minutes(), *v));
            }
            if let Some(v) = hrv.get(&wake) {
                p_sleep_hrv.push((s.asleep_minutes(), *v));
            }
            // late caffeine: logged on the calendar date the sleep started
            if let Some(start_date) = timestamp_date(&s.start_at) {
                let late: f64 = samples
                    .iter()
                    .filter(|x| x.kind == HealthKind::DietaryCaffeine)
                    .filter(|x| {
                        timestamp_date(&x.start_at)
                            .map(|d| d == start_date)
                            .unwrap_or(false)
                    })
                    .filter(|x| {
                        x.start_at
                            .get(11..13)
                            .and_then(|h| h.parse::<i64>().ok())
                            .map(|h| h >= 12)
                            .unwrap_or(false)
                    })
                    .map(|x| x.value)
                    .sum();
                if late > 0.0 {
                    let start = parse_timestamp(&s.start_at).unwrap_or(0);
                    let first_asleep = s
                        .stages
                        .iter()
                        .filter(|st| st.stage.is_asleep())
                        .map(|st| parse_timestamp(&st.start_at).unwrap_or(start))
                        .min();
                    if let Some(fa) = first_asleep {
                        p_caffeine_latency.push((late, ((fa - start).max(0) as f64) / 60.0));
                    }
                }
            }
        }
    }
    out.push(corr_entry(
        "sleep_duration_vs_next_day_resting_hr",
        "minutes asleep",
        "resting HR next day (bpm)",
        &p_sleep_rhr,
    ));
    out.push(corr_entry(
        "sleep_duration_vs_next_day_hrv",
        "minutes asleep",
        "HRV next day (ms)",
        &p_sleep_hrv,
    ));
    out.push(corr_entry(
        "late_caffeine_vs_sleep_latency",
        "caffeine mg after noon",
        "minutes to fall asleep",
        &p_caffeine_latency,
    ));
    let mut p_ex_glu: Vec<(f64, f64)> = Vec::new();
    for (d, ex) in &exercise {
        if let Some(n) = daynum(d) {
            let next = day_number_to_date(n + 1);
            if let Some(g) = glucose.get(&next) {
                p_ex_glu.push((*ex, *g));
            }
        }
    }
    out.push(corr_entry(
        "exercise_vs_next_day_glucose",
        "exercise minutes",
        "next-day glucose avg (mmol/L)",
        &p_ex_glu,
    ));
    let mut p_stress_hrv: Vec<(f64, f64)> = Vec::new();
    for (d, sv) in &stress {
        if let Some(hv) = hrv.get(d) {
            p_stress_hrv.push((*sv, *hv));
        }
    }
    out.push(corr_entry(
        "stress_vs_same_day_hrv",
        "stress score",
        "HRV same day (ms)",
        &p_stress_hrv,
    ));
    out
}

// ---------------- hearing dose & body composition ----------------

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HearingDose {
    pub kind: String,
    pub days: usize,
    /// Energy-equivalent level Leq = 10*log10(mean(10^(L/10))) over the
    /// window's daily values with readings (dB scale this kind stores).
    pub avg_db: Option<f64>,
    pub max_daily_db: Option<f64>,
    /// NIOSH dose % = sum(t_i / T_allowed(L_i)) * 100 over the window,
    /// T_allowed from 85 dBA/8h with a 3 dB exchange rate. Flagged >=100%.
    pub niosh_dose_percent: Option<f64>,
    /// WHO weekly guidance reference: <=80 dB(A) over 40 h for adults
    /// (<=75 dB for children) \u{2014} noted, not converted from daily values.
    pub who_note: String,
    pub flag: Option<String>,
}

pub fn hearing_dose(samples: &[HealthSample]) -> Vec<HearingDose> {
    let mut out = Vec::new();
    for kind in [
        HealthKind::HeadphoneAudioExposure,
        HealthKind::EnvironmentalAudioExposure,
    ] {
        let map = daily_map(samples, kind);
        let last_day = map.keys().filter_map(|d| daynum(d)).max();
        let (mut days, mut avg, mut mx, mut dose, mut flag) = (0usize, None, None, None, None);
        if let Some(ln) = last_day {
            let vals = window_values(&map, ln, -6, 0);
            days = vals.len();
            // Energy average (Leq), never an arithmetic mean of dB values.
            if !vals.is_empty() {
                let mean_pow =
                    vals.iter().map(|l| 10f64.powf(l / 10.0)).sum::<f64>() / vals.len() as f64;
                if mean_pow > 0.0 {
                    avg = Some(round1(10.0 * mean_pow.log10()));
                }
            }
            mx = vals
                .iter()
                .copied()
                .fold(None::<f64>, |a, v| Some(a.map_or(v, |m| m.max(v))))
                .map(round1);
            // NIOSH: allowed duration T = 8 / 2^((L-85)/3) hours per day;
            // each logged day contributes 1/T of a day's exposure (daily
            // values are day-level exposure readings in this engine).
            if !vals.is_empty() {
                let mut d = 0.0f64;
                for l in &vals {
                    let allowed_h = 8.0 / 2f64.powf((l - 85.0) / 3.0);
                    if allowed_h > 0.0 {
                        d += 1.0 / allowed_h;
                    }
                }
                dose = Some(round1(d * 100.0));
            }
            if kind == HealthKind::HeadphoneAudioExposure {
                if matches!(dose, Some(d) if d >= 100.0) {
                    flag = Some("NIOSH dose at or above 100% in the last 7 days with readings (85 dBA/8h, 3 dB exchange) \u{2014} consider lower volume and listening breaks (wellness guidance, not a hearing test)".into());
                } else if matches!(avg, Some(a) if a >= 85.0) {
                    flag = Some("energy-average stored headphone level at or above 85 dB over the last 7 days with readings \u{2014} consider lower volume and listening breaks (wellness guidance, not a hearing test)".into());
                }
            }
        }
        out.push(HearingDose { kind: kind.as_str().into(), days, avg_db: avg, max_daily_db: mx,
            niosh_dose_percent: dose,
            who_note: "WHO: keep weekly exposure at or below 80 dB(A) over 40 h for adults (75 dB for children); daily values here are not converted to a weekly dose".into(),
            flag });
    }
    out
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BodyCompTrend {
    pub kind: String,
    pub unit: String,
    pub latest_7d_avg: Option<f64>,
    pub prior_7d_avg: Option<f64>,
    pub delta: Option<f64>,
}

pub fn body_comp_trends(samples: &[HealthSample]) -> Vec<BodyCompTrend> {
    let mut out = Vec::new();
    for kind in [
        HealthKind::BodyMass,
        HealthKind::BodyFatPercent,
        HealthKind::WaistCircumference,
    ] {
        let map = daily_map(samples, kind);
        let info = kind.info();
        let last_day = map.keys().filter_map(|d| daynum(d)).max();
        let (mut latest, mut prior, mut delta) = (None, None, None);
        if let Some(ln) = last_day {
            let recent = window_values(&map, ln, -6, 0);
            let before = window_values(&map, ln, -34, -7);
            if !recent.is_empty() {
                latest = mean(&recent).map(round1);
            }
            if before.len() >= 2 {
                prior = mean(&before).map(round1);
            }
            if let (Some(a), Some(b)) = (latest, prior) {
                delta = Some(round1(a - b));
            }
        }
        out.push(BodyCompTrend {
            kind: kind.as_str().into(),
            unit: info.unit.clone(),
            latest_7d_avg: latest,
            prior_7d_avg: prior,
            delta,
        });
    }
    out
}

// ---------------- race predictor (Daniels-Gilbert + Riegel) ----------------

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RacePrediction {
    pub label: String,
    pub distance_m: f64,
    pub minutes: f64,
    pub speed_m_s: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RacePredictor {
    pub vo2_max: Option<f64>,
    pub predictions: Vec<RacePrediction>,
    /// "daniels_gilbert_vo2_estimate" or "riegel_from_race".
    pub basis: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_distance_m: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_minutes: Option<f64>,
    pub note: String,
}

/// Daniels-Gilbert oxygen cost of running at v metres/minute:
/// cost(v) = -4.60 + 0.182258v + 0.000104v^2  (mL/kg/min).
pub fn daniels_gilbert_cost_ml_kg_min(v_m_min: f64) -> f64 {
    -4.60 + 0.182258 * v_m_min + 0.000104 * v_m_min * v_m_min
}

/// Fraction of VO2max sustainable for a race lasting t minutes:
/// pct(t) = 0.8 + 0.1894393 e^(-0.012778t) + 0.2989558 e^(-0.1932605t).
pub fn daniels_gilbert_pct(t_min: f64) -> f64 {
    0.8 + 0.1894393 * (-0.012778 * t_min).exp() + 0.2989558 * (-0.1932605 * t_min).exp()
}

/// Predicted race time (minutes) for `distance_m` at the given VO2max, by
/// bisection on t so cost(D/t) / pct(t) = VO2max. Reference check at
/// VDOT/VO2 50: 5K ~19:57, 10K ~41:21, HM ~1:31:35, marathon ~3:10:49.
pub fn daniels_gilbert_time_min(distance_m: f64, vo2_max: f64) -> Option<f64> {
    if distance_m <= 0.0 || vo2_max <= 0.0 {
        return None;
    }
    let f =
        |t: f64| daniels_gilbert_cost_ml_kg_min(distance_m / t) / daniels_gilbert_pct(t) - vo2_max;
    let mut lo = 0.1f64;
    let mut hi = 1.0f64;
    while f(hi) > 0.0 && hi < 1_000_000.0 {
        hi *= 2.0;
    }
    if f(hi) > 0.0 {
        return None;
    }
    for _ in 0..100 {
        let mid = (lo + hi) / 2.0;
        if f(mid) > 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Some((lo + hi) / 2.0)
}

/// Riegel race-time equivalence: T2 = T1 * (D2/D1)^1.06.
pub fn riegel_time_min(source_min: f64, source_m: f64, target_m: f64) -> Option<f64> {
    if source_min <= 0.0 || source_m <= 0.0 || target_m <= 0.0 {
        return None;
    }
    Some(source_min * (target_m / source_m).powf(1.06))
}

const RACE_DISTANCES: [(&str, f64); 4] = [
    ("5K", 5000.0),
    ("10K", 10000.0),
    ("Half marathon", 21097.5),
    ("Marathon", 42195.0),
];

pub fn race_predictor(samples: &[HealthSample]) -> RacePredictor {
    let map = daily_map(samples, HealthKind::Vo2Max);
    let vo2 = map.values().last().copied();
    let mut preds = Vec::new();
    if let Some(v) = vo2 {
        if v >= 20.0 {
            for (label, dist) in RACE_DISTANCES {
                if let Some(mins) = daniels_gilbert_time_min(dist, v) {
                    preds.push(RacePrediction {
                        label: label.into(),
                        distance_m: dist,
                        minutes: round1(mins),
                        speed_m_s: round1(dist / (mins * 60.0) * 100.0) / 100.0,
                    });
                }
            }
        }
    }
    RacePredictor { vo2_max: vo2.map(round1), predictions: preds,
        basis: "daniels_gilbert_vo2_estimate".into(),
        source_distance_m: None, source_minutes: None,
        note: "Daniels-Gilbert estimate from your latest VO2 max treated as VDOT; VO2max is not VDOT, so treat this as an estimate. Weather, elevation, terrain and pacing change real race times".into() }
}

/// Race predictions from a real recorded run via Riegel equivalence.
/// Uses the most recent running workout with a known distance >= 1 km.
pub fn race_predictor_from_workouts(workouts: &[HealthWorkout]) -> Option<RacePredictor> {
    let race = workouts
        .iter()
        .filter(|w| w.activity_type == "running")
        .filter_map(|w| match w.distance_m {
            Some(d) if d >= 1000.0 => {
                let mins = w.duration_minutes();
                if mins > 0.0 {
                    Some((w.start_at.clone(), d, mins))
                } else {
                    None
                }
            }
            _ => None,
        })
        .max_by(|a, b| a.0.cmp(&b.0))?;
    let (_, src_m, src_min) = race;
    let preds = RACE_DISTANCES
        .iter()
        .filter_map(|(label, dist)| {
            riegel_time_min(src_min, src_m, *dist).map(|mins| RacePrediction {
                label: label.to_string(),
                distance_m: *dist,
                minutes: round1(mins),
                speed_m_s: round1(dist / (mins * 60.0) * 100.0) / 100.0,
            })
        })
        .collect();
    Some(RacePredictor { vo2_max: None, predictions: preds,
        basis: "riegel_from_race".into(),
        source_distance_m: Some(src_m), source_minutes: Some(round1(src_min)),
        note: "Riegel equivalence (T2 = T1 x (D2/D1)^1.06) from your most recent recorded run with distance; an estimate, affected by fatigue, course and conditions".into() })
}

// ---------------- logged domains: assessments, medications, labs, goals, sensor records ----------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MentalAssessment {
    #[serde(default)]
    pub id: String,
    /// "gad7" | "phq9"
    pub kind: String,
    pub taken_at: String,
    pub answers: Vec<u8>,
    #[serde(default)]
    pub total: u32,
    #[serde(default)]
    pub band: String,
    /// PHQ-9 item 9 (thoughts of self-harm) above 0: true on the stored
    /// record and on every serialisation, so any client can surface it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub safety_flag: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub safety_message: String,
    #[serde(default)]
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    #[serde(default)]
    pub note: String,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// Crisis resources shown whenever a PHQ-9 item 9 is above 0 (Nigeria).
pub const PHQ9_SAFETY_MESSAGE: &str = "This PHQ-9 includes thoughts of harming yourself. Please reach out now: Nigeria emergency 112, or SURPIN (Suicide Research and Prevention Initiative) 0800-800-2000. If you can, tell a trusted person near you right away.";

impl MentalAssessment {
    /// True = PHQ-9 with item 9 (index 8) answered above 0.
    pub fn phq9_item9_positive(&self) -> bool {
        self.kind == "phq9" && self.answers.get(8).copied().unwrap_or(0) > 0
    }
    pub fn dedup_key(&self) -> String {
        dedup_ext(
            &self.source,
            &self.external_id,
            format!(
                "assessment|{}|{}|{}",
                self.kind,
                self.taken_at,
                self.answers
                    .iter()
                    .map(|a| a.to_string())
                    .collect::<Vec<_>>()
                    .join(",")
            ),
        )
    }
}

pub fn assessment_band(kind: &str, total: u32) -> String {
    // PHQ-9 bands (Kroenke 2001): 0-4 minimal, 5-9 mild, 10-14 moderate,
    // 15-19 moderately severe, 20-27 severe. GAD-7: 0-4 minimal, 5-9 mild,
    // 10-14 moderate, 15-21 severe.
    if kind == "phq9" {
        return match total {
            0..=4 => "minimal screening range".into(),
            5..=9 => "mild screening range".into(),
            10..=14 => "moderate screening range".into(),
            15..=19 => "moderately severe screening range".into(),
            _ => "severe screening range".into(),
        };
    }
    match total {
        0..=4 => "minimal screening range".into(),
        5..=9 => "mild screening range".into(),
        10..=14 => "moderate screening range".into(),
        _ => "severe screening range".into(),
    }
}

/// Validate a GAD-7 (7 items) or PHQ-9 (9 items) record; each answer 0..=3.
/// Total and band are recomputed here. Wording is screening-only.
pub fn validate_assessment(mut a: MentalAssessment) -> Result<MentalAssessment, String> {
    a.kind = a.kind.trim().to_lowercase().replace('-', "");
    let need = match a.kind.as_str() {
        "gad7" => 7,
        "phq9" => 9,
        _ => return Err("kind must be gad7 or phq9".into()),
    };
    if !valid_ts(&a.taken_at) {
        return Err("taken_at must be an ISO 8601 date-time".into());
    }
    if a.answers.len() != need {
        return Err(format!(
            "{} needs {} answers, got {}",
            a.kind,
            need,
            a.answers.len()
        ));
    }
    if a.answers.iter().any(|x| *x > 3) {
        return Err("each answer must be 0..=3".into());
    }
    a.total = a.answers.iter().map(|x| *x as u32).sum();
    a.band = assessment_band(&a.kind, a.total);
    if a.phq9_item9_positive() {
        a.safety_flag = true;
        a.safety_message = PHQ9_SAFETY_MESSAGE.into();
    } else {
        a.safety_flag = false;
        a.safety_message = String::new();
    }
    a.note = if a.note.trim().is_empty() {
        "screening questionnaire score — not a diagnosis".into()
    } else {
        a.note.trim().to_string()
    };
    a.source = a.source.trim().to_string();
    Ok(a)
}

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
fn default_true() -> bool {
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

fn valid_clock(s: &str) -> bool {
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

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LongevityCategory {
    pub name: String,
    pub status: String,
    pub score: Option<f64>,
    pub drivers: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LongevityReport {
    pub categories: Vec<LongevityCategory>,
    pub age_years: Option<f64>,
    pub health_age_gap: Option<f64>,
    pub health_age_estimate: Option<f64>,
    pub gap_label: String,
    pub gap_contributors: Vec<String>,
    pub disclaimer: String,
}

fn age_at(dob: &str, as_of_day: i64) -> Option<f64> {
    let born = daynum(dob)?;
    if as_of_day < born {
        return None;
    }
    Some(round1((as_of_day - born) as f64 / 365.25))
}

pub fn longevity(
    samples: &[HealthSample],
    sleeps: &[SleepSession],
    characteristics: Option<&HealthCharacteristics>,
    assessments: &[MentalAssessment],
    labs: &[LabResult],
    as_of_day: i64,
) -> LongevityReport {
    let mut cats: Vec<LongevityCategory> = Vec::new();
    let mut push_cat = |name: &str, parts: Vec<(f64, String)>| {
        if parts.is_empty() {
            cats.push(LongevityCategory {
                name: name.into(),
                status: "not enough data".into(),
                score: None,
                drivers: Vec::new(),
            });
        } else {
            let score = round1(parts.iter().map(|p| p.0).sum::<f64>() / parts.len() as f64);
            let status = if score >= 75.0 {
                "strong"
            } else if score >= 55.0 {
                "building"
            } else if score >= 35.0 {
                "attention"
            } else {
                "needs attention"
            }
            .to_string();
            cats.push(LongevityCategory {
                name: name.into(),
                status,
                score: Some(score),
                drivers: parts.into_iter().map(|p| p.1).collect(),
            });
        }
    };
    // Movement: steps + exercise minutes (30d averages)
    {
        let steps = daily_map(samples, HealthKind::Steps);
        let ex = daily_map(samples, HealthKind::ExerciseTime);
        let mut parts = Vec::new();
        let sv = window_values(&steps, as_of_day, -29, 0);
        if sv.len() >= 5 {
            if let Some(m) = mean(&sv) {
                parts.push((
                    ramp(m, 2000.0, 9000.0) * 100.0,
                    format!("avg steps {:.0}/day (30d)", m),
                ));
            }
        }
        let ev = window_values(&ex, as_of_day, -29, 0);
        if ev.len() >= 3 {
            if let Some(m) = mean(&ev) {
                parts.push((
                    ramp(m, 5.0, 30.0) * 100.0,
                    format!("avg exercise {:.0} min/day (30d)", m),
                ));
            }
        }
        push_cat("Movement", parts);
    }
    // Heart: RHR baseline deviation, HRV baseline deviation, 30d BP average
    {
        let mut parts = Vec::new();
        for b in personal_baselines(samples, as_of_day) {
            if let Some(pct) = b.deviation_pct {
                if b.kind == "resting_heart_rate_bpm" {
                    parts.push((
                        (50.0 - pct * 3.0).clamp(0.0, 100.0),
                        format!("resting HR {:.1}% vs own baseline", pct),
                    ));
                }
                if b.kind == "hrv_sdnn_ms" || b.kind == "hrv_rmssd_ms" {
                    parts.push((
                        (50.0 + pct * 2.0).clamp(0.0, 100.0),
                        format!("{} {:.1}% vs own baseline", b.kind, pct),
                    ));
                }
            }
        }
        let bp = bp_protocol(samples);
        if let (Some(s), Some(d)) = (bp.avg_last_30d_systolic, bp.avg_last_30d_diastolic) {
            let s_score = inv_ramp(s, 115.0, 140.0) * 100.0;
            let d_score = inv_ramp(d, 75.0, 90.0) * 100.0;
            parts.push((
                (s_score + d_score) / 2.0,
                format!("30-day home BP average {:.0}/{:.0} mmHg", s, d),
            ));
        }
        push_cat("Heart", parts);
    }
    // Sleep: average score of last 14 nights
    {
        let scores = sleep_scores(sleeps);
        let recent: Vec<f64> = scores
            .iter()
            .filter(|s| s.score.is_some())
            .rev()
            .take(14)
            .filter_map(|s| s.score)
            .collect();
        let mut parts = Vec::new();
        if recent.len() >= 3 {
            if let Some(m) = mean(&recent) {
                parts.push((
                    m.clamp(0.0, 100.0),
                    format!("avg sleep score {:.0} over last {} nights", m, recent.len()),
                ));
            }
        }
        push_cat("Sleep", parts);
    }
    // Mental wellbeing: stress, state of mind, latest assessment totals
    {
        let mut parts = Vec::new();
        let st = daily_map(samples, HealthKind::Stress);
        let sv = window_values(&st, as_of_day, -29, 0);
        if sv.len() >= 3 {
            if let Some(m) = mean(&sv) {
                parts.push((
                    inv_ramp(m, 35.0, 75.0) * 100.0,
                    format!("avg stress {:.0}/99 (30d)", m),
                ));
            }
        }
        let som = daily_map(samples, HealthKind::StateOfMind);
        let mv = window_values(&som, as_of_day, -29, 0);
        if mv.len() >= 3 {
            if let Some(m) = mean(&mv) {
                parts.push((
                    (m.clamp(-1.0, 1.0) + 1.0) / 2.0 * 100.0,
                    format!("avg state-of-mind valence {:.2} (30d)", m),
                ));
            }
        }
        for kind in ["gad7", "phq9"] {
            if let Some(a) = assessments
                .iter()
                .filter(|a| a.kind == kind)
                .max_by(|x, y| x.taken_at.cmp(&y.taken_at))
            {
                let max = if kind == "phq9" { 27.0 } else { 21.0 };
                parts.push((
                    100.0 - a.total as f64 / max * 100.0,
                    format!(
                        "latest {} total {} ({})",
                        kind.to_uppercase(),
                        a.total,
                        a.band
                    ),
                ));
            }
        }
        push_cat("Mental Wellbeing", parts);
    }
    // Nutrition: logging consistency of energy/protein (data-presence based, labelled)
    {
        let mut parts = Vec::new();
        for kind in [HealthKind::DietaryEnergy, HealthKind::DietaryProtein] {
            let m = daily_map(samples, kind);
            let n = window_values(&m, as_of_day, -29, 0).len();
            if n >= 3 {
                parts.push((
                    n as f64 / 30.0 * 100.0,
                    format!("{} logged on {} of last 30 days", kind.info().name, n),
                ));
            }
        }
        push_cat("Nutrition", parts);
    }
    // Metabolic: glucose time-in-range, labs vs their own supplied ranges, waist presence
    {
        let mut parts = Vec::new();
        let tir = glucose_tir(samples);
        if tir.enough_data {
            if let Some(p) = tir.in_range_percent {
                parts.push((
                    p,
                    format!(
                        "glucose time-in-range {:.0}% of {} readings",
                        p, tir.readings
                    ),
                ));
            }
        }
        for t in lab_trends(labs) {
            if t.name.contains("a1c") {
                if let Some(v) = t.latest {
                    parts.push((
                        inv_ramp(v, 5.7, 7.0) * 100.0,
                        format!("latest A1c {:.1}", v),
                    ));
                }
            } else if t.flag.is_none() {
                if let Some(v) = t.latest {
                    parts.push((
                        75.0,
                        format!(
                            "latest {} {:.3} within its supplied reference range",
                            t.name, v
                        ),
                    ));
                }
            }
        }
        let waists = window_values(
            &daily_map(samples, HealthKind::WaistCircumference),
            as_of_day,
            -29,
            0,
        );
        if waists.len() >= 2 {
            parts.push((65.0, "waist circumference being tracked".into()));
        }
        push_cat("Metabolic Health", parts);
    }
    // Hearing: stored exposure averages
    {
        let mut parts = Vec::new();
        for h in hearing_dose(samples) {
            if h.days >= 3 {
                if let Some(a) = h.avg_db {
                    let s = if h.flag.is_some() {
                        45.0
                    } else {
                        inv_ramp(a, 75.0, 90.0) * 100.0
                    };
                    parts.push((
                        s,
                        format!("{} avg {:.0} dB over {} days (7d)", h.kind, a, h.days),
                    ));
                }
            }
        }
        push_cat("Hearing", parts);
    }
    // Own unvalidated age-gap experiment: bounded habit-pattern adjustments,
    // shown with contributors, never presented as lifespan prediction.
    let mut gap_contributors: Vec<String> = Vec::new();
    let mut gap_total = 0.0f64;
    {
        let cons = sleep_consistency(sleeps);
        if let Some(debt) = cons.sleep_debt_7d_min {
            if cons.nights >= 7 {
                let adj = if debt >= 600.0 {
                    1.5
                } else if debt >= 300.0 {
                    0.5
                } else {
                    0.0
                };
                if adj != 0.0 {
                    gap_total += adj;
                    gap_contributors.push(format!(
                        "sleep debt {:.0} min over last 7 logged nights ({:+.1} y)",
                        debt, adj
                    ));
                }
            }
        }
        let steps = window_values(&daily_map(samples, HealthKind::Steps), as_of_day, -29, 0);
        if steps.len() >= 7 {
            if let Some(m) = mean(&steps) {
                let adj = if m < 5000.0 {
                    1.0
                } else if m >= 9000.0 {
                    -0.5
                } else {
                    0.0
                };
                if adj != 0.0 {
                    gap_total += adj;
                    gap_contributors.push(format!("avg steps {:.0}/day ({:+.1} y)", m, adj));
                }
            }
        }
        let ex = window_values(
            &daily_map(samples, HealthKind::ExerciseTime),
            as_of_day,
            -29,
            0,
        );
        if ex.len() >= 7 {
            if let Some(m) = mean(&ex) {
                let weekly = m * 7.0;
                let adj = if weekly < 60.0 {
                    1.0
                } else if weekly >= 150.0 {
                    -0.5
                } else {
                    0.0
                };
                if adj != 0.0 {
                    gap_total += adj;
                    gap_contributors.push(format!(
                        "exercise {:.0} min/week avg ({:+.1} y)",
                        weekly, adj
                    ));
                }
            }
        }
        for b in personal_baselines(samples, as_of_day) {
            if let Some(pct) = b.deviation_pct {
                if b.kind == "resting_heart_rate_bpm" && pct >= 5.0 {
                    gap_total += 0.5;
                    gap_contributors.push(format!(
                        "resting HR {:.1}% above own baseline (+0.5 y)",
                        pct
                    ));
                }
                if (b.kind == "hrv_sdnn_ms" || b.kind == "hrv_rmssd_ms") && pct <= -15.0 {
                    gap_total += 0.5;
                    gap_contributors.push(format!("HRV {:.1}% below own baseline (+0.5 y)", pct));
                }
            }
        }
        if let Some(tir_pct) = glucose_tir(samples).in_range_percent {
            if tir_pct < 70.0 {
                gap_total += 0.5;
                gap_contributors.push(format!("glucose time-in-range {:.0}% (+0.5 y)", tir_pct));
            }
        }
    }
    let age_years = characteristics
        .and_then(|c| c.date_of_birth.as_deref())
        .and_then(|dob| age_at(dob, as_of_day));
    let (gap, est) = if age_years.map(|a| a >= 18.0).unwrap_or(false) && gap_contributors.len() >= 3
    {
        let g = round1(gap_total.clamp(-4.0, 5.0));
        (Some(g), age_years.map(|a| round1(a + g)))
    } else {
        (None, None)
    };
    LongevityReport { categories: cats, age_years, health_age_gap: gap, health_age_estimate: est,
        gap_label: "own unvalidated wellness experiment — not a medical or lifespan prediction".into(),
        gap_contributors,
        disclaimer: "category roll-ups from your stored records with our own transparent formulas; drivers shown per category".into() }
}

// ---------------- cycle analysis ----------------

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OvulationEstimate {
    pub date: String,
    pub cycle_day: usize,
    pub confidence: String,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CycleAnalysis {
    pub cycles_observed: usize,
    pub cycle_lengths: Vec<f64>,
    pub median_cycle_days: Option<f64>,
    pub last_cycle_days: Option<f64>,
    pub perimenopause_latest: Option<f64>,
    pub menopause_latest: Option<f64>,
    pub bleeding_after_menopause: bool,
    pub retrospective_ovulation: Option<OvulationEstimate>,
    pub notices: Vec<String>,
}

pub fn cycle_analysis(samples: &[HealthSample]) -> CycleAnalysis {
    let mut flow: Vec<(String, f64)> = samples
        .iter()
        .filter(|s| s.kind == HealthKind::MenstruationFlow)
        .filter_map(|s| timestamp_date(&s.start_at).map(|d| (d, s.value)))
        .collect();
    flow.sort_by(|a, b| a.0.cmp(&b.0));
    flow.dedup_by(|a, b| {
        if a.0 == b.0 {
            if b.1 > a.1 {
                *a = b.clone();
            }
            true
        } else {
            false
        }
    });
    let bleeding_days: Vec<String> = flow
        .iter()
        .filter(|(_, v)| *v >= 2.0)
        .map(|(d, _)| d.clone())
        .collect();
    let latest_state = |kind: HealthKind| -> Option<(String, f64)> {
        samples
            .iter()
            .filter(|s| s.kind == kind)
            .max_by(|a, b| a.start_at.cmp(&b.start_at))
            .and_then(|s| timestamp_date(&s.start_at).map(|d| (d, s.value)))
    };
    let peri = latest_state(HealthKind::Perimenopause);
    let meno = latest_state(HealthKind::Menopause);
    let mut notices: Vec<String> = Vec::new();
    let mut bleeding_after_menopause = false;
    if let Some((md, mv)) = &meno {
        if *mv >= 1.0 {
            let after: Vec<String> = flow
                .iter()
                .filter(|(d, v)| d > md && *v >= 1.0)
                .map(|(d, _)| d.clone())
                .collect();
            if !after.is_empty() {
                bleeding_after_menopause = true;
                notices.push("bleeding logged after a menopause state was recorded — seek prompt medical review".into());
            }
        }
    }
    // cluster bleeding days into cycles: new cluster when gap > 3 days
    let mut starts: Vec<String> = Vec::new();
    let mut prev: Option<i64> = None;
    for d in &bleeding_days {
        if let Some(n) = daynum(d) {
            match prev {
                None => starts.push(d.clone()),
                Some(p) if n - p > 3 => starts.push(d.clone()),
                _ => {}
            }
            prev = Some(n);
        }
    }
    let mut lengths: Vec<f64> = Vec::new();
    for w in starts.windows(2) {
        if let (Some(a), Some(b)) = (daynum(&w[0]), daynum(&w[1])) {
            lengths.push((b - a) as f64);
        }
    }
    let med = median(&lengths).map(round1);
    let last_len = lengths.last().copied();
    if lengths.len() >= 3 {
        if let (Some(m), Some(l)) = (med, last_len) {
            if (l - m).abs() >= 5.0 {
                notices.push(format!("last cycle {:.0} days differs from your median {:.0} days by 5+ days — deviation notice from your own logs", l, m));
            }
        }
        let mx = lengths.iter().copied().fold(f64::MIN, f64::max);
        let mn = lengths.iter().copied().fold(f64::MAX, f64::min);
        if mx - mn > 10.0 {
            notices.push("your logged cycle lengths vary by more than 10 days — irregular pattern in stored data".into());
        }
    }
    for l in &lengths {
        if *l < 21.0 || *l > 35.0 {
            notices.push(format!("a logged cycle of {:.0} days sits outside the typical 21-35 day range — mention it to a clinician if it persists", l));
            break;
        }
    }
    // retrospective ovulation estimate from logged basal temperature
    let mut ovulation: Option<OvulationEstimate> = None;
    let basal = daily_map(samples, HealthKind::BasalBodyTemperature);
    if !starts.is_empty() && !basal.is_empty() {
        let cycle_start = if starts.len() >= 2 {
            starts[starts.len() - 2].clone()
        } else {
            starts[0].clone()
        };
        let cycle_end_day = if starts.len() >= 2 {
            daynum(&starts[starts.len() - 1]).unwrap_or(0)
        } else {
            basal.keys().filter_map(|d| daynum(d)).max().unwrap_or(0)
        };
        if let Some(cs) = daynum(&cycle_start) {
            let in_cycle: Vec<(i64, f64)> = basal
                .iter()
                .filter_map(|(d, v)| daynum(d).map(|n| (n - cs, *v)))
                .filter(|(off, _)| *off >= 0 && cs + *off < cycle_end_day)
                .collect();
            let early: Vec<f64> = in_cycle
                .iter()
                .filter(|(o, _)| *o <= 4)
                .map(|(_, v)| *v)
                .collect();
            if early.len() >= 3 {
                if let Some(base) = median(&early) {
                    let mut idx = 0;
                    while idx < in_cycle.len() {
                        let (off, v) = in_cycle[idx];
                        if off >= 8 && v >= base + 0.2 {
                            let next_ok = in_cycle
                                .iter()
                                .filter(|(o, _)| *o > off && *o <= off + 2)
                                .take(2)
                                .count()
                                == 2
                                && in_cycle
                                    .iter()
                                    .filter(|(o, v2)| {
                                        *o > off && *o <= off + 2 && *v2 >= base + 0.15
                                    })
                                    .count()
                                    == 2;
                            if next_ok {
                                ovulation = Some(OvulationEstimate { date: day_number_to_date(cs + off), cycle_day: (off + 1) as usize,
                                    confidence: "low — logged-data estimate only".into(),
                                    note: "retrospective estimate from a sustained basal-temperature rise in your logs; not contraception or medical advice".into() });
                                break;
                            }
                        }
                        idx += 1;
                    }
                }
            }
        }
    }
    CycleAnalysis {
        cycles_observed: lengths.len(),
        cycle_lengths: lengths,
        median_cycle_days: med,
        last_cycle_days: last_len,
        perimenopause_latest: peri.map(|(_, v)| v),
        menopause_latest: meno.map(|(_, v)| v),
        bleeding_after_menopause,
        retrospective_ovulation: ovulation,
        notices,
    }
}

// ---------------- rule-based insights ----------------

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Insight {
    pub kind: String,
    pub severity: String,
    pub text: String,
}

pub fn rule_insights(
    samples: &[HealthSample],
    sleeps: &[SleepSession],
    workouts: &[HealthWorkout],
    as_of_day: i64,
) -> Vec<Insight> {
    let mut out: Vec<Insight> = Vec::new();
    // resting HR up over 7 days vs previous 7
    {
        let m = daily_map(samples, HealthKind::RestingHeartRate);
        let last = window_values(&m, as_of_day, -6, 0);
        let prior = window_values(&m, as_of_day, -13, -7);
        if last.len() >= 4 && prior.len() >= 4 {
            if let (Some(a), Some(b)) = (mean(&last), mean(&prior)) {
                if a - b >= 3.0 {
                    out.push(Insight { kind: "resting_hr_trend".into(), severity: "watch".into(),
                    text: format!("Resting heart rate averaging {:.0} bpm over the last 7 days, {:.0} bpm higher than the week before — recovery may be lagging.", a, a - b) });
                } else if b - a >= 3.0 {
                    out.push(Insight { kind: "resting_hr_trend".into(), severity: "positive".into(),
                    text: format!("Resting heart rate averaging {:.0} bpm over the last 7 days, {:.0} bpm lower than the week before.", a, b - a) });
                }
            }
        }
    }
    // HRV below baseline 3+ consecutive-ish recent days
    {
        let hrv = hrv_daily(samples);
        let mut days: Vec<(i64, f64)> = hrv
            .iter()
            .filter_map(|(d, v)| daynum(d).map(|n| (n, *v)))
            .collect();
        days.sort_by(|a, b| a.0.cmp(&b.0));
        if days.len() >= 17 {
            let latest3: Vec<f64> = days.iter().rev().take(3).map(|x| x.1).collect();
            let base_vals: Vec<f64> = days
                .iter()
                .filter(|(n, _)| {
                    *n <= days.last().unwrap().0 - 3 && *n > days.last().unwrap().0 - 31
                })
                .map(|x| x.1)
                .collect();
            if let Some(bm) = median(&base_vals) {
                if bm > 0.0 && latest3.iter().all(|v| *v < bm * 0.9) {
                    out.push(Insight { kind: "hrv_below_baseline".into(), severity: "watch".into(),
                        text: "HRV has sat below 90% of your 28-day baseline for the last 3 logged days — a good day for an easier session.".into() });
                }
            }
        }
    }
    // sleep debt accumulating
    {
        let cons = sleep_consistency(sleeps);
        if let Some(debt) = cons.sleep_debt_7d_min {
            if debt >= 300.0 {
                out.push(Insight { kind: "sleep_debt".into(), severity: "watch".into(),
                text: format!("Sleep debt over the last 7 logged nights is about {:.0} minutes against an 8h target — an earlier night would pay it back.", debt) });
            }
        }
    }
    // VO2 max trend
    {
        let m = daily_map(samples, HealthKind::Vo2Max);
        let last = window_values(&m, as_of_day, -29, 0);
        let prior = window_values(&m, as_of_day, -59, -30);
        if last.len() >= 2 && prior.len() >= 2 {
            if let (Some(a), Some(b)) = (mean(&last), mean(&prior)) {
                if a - b >= 1.0 {
                    out.push(Insight {
                        kind: "vo2_trend".into(),
                        severity: "positive".into(),
                        text: format!("VO2 max trending up: {:.1} vs {:.1} last month.", a, b),
                    });
                } else if b - a >= 1.0 {
                    out.push(Insight {
                        kind: "vo2_trend".into(),
                        severity: "watch".into(),
                        text: format!("VO2 max trending down: {:.1} vs {:.1} last month.", a, b),
                    });
                }
            }
        }
    }
    // exercise minutes vs last month
    {
        let m = daily_map(samples, HealthKind::ExerciseTime);
        let last: f64 = window_values(&m, as_of_day, -29, 0).iter().sum();
        let prior: f64 = window_values(&m, as_of_day, -59, -30).iter().sum();
        if prior > 0.0 && last > 0.0 {
            let ratio = last / prior;
            if ratio >= 1.2 {
                out.push(Insight {
                    kind: "exercise_trend".into(),
                    severity: "positive".into(),
                    text: format!(
                        "Exercise minutes up {:.0}% vs last month ({:.0} min).",
                        (ratio - 1.0) * 100.0,
                        last
                    ),
                });
            } else if ratio <= 0.8 {
                out.push(Insight { kind: "exercise_trend".into(), severity: "watch".into(), text: format!("Exercise minutes down {:.0}% vs last month ({:.0} min) — a small session restarts the habit.", (1.0 - ratio) * 100.0, last) });
            }
        }
    }
    // BP protocol in progress
    {
        let bp = bp_protocol(samples);
        if bp.days_with_readings >= 2
            && bp.days_with_readings < 7
            && bp.avg_last_7d_systolic.is_some()
        {
            out.push(Insight { kind: "bp_protocol".into(), severity: "info".into(),
                text: format!("Home BP protocol: readings on {} of 7 days so far — morning and evening pairs complete the 7-day average.", bp.days_with_readings) });
        }
    }
    // glucose below-range pattern
    {
        let tir = glucose_tir(samples);
        if let Some(below) = tir.below_percent {
            if tir.readings >= 20 && below >= 4.0 {
                out.push(Insight { kind: "glucose_below_range".into(), severity: "watch".into(),
                    text: format!("{:.0}% of stored glucose readings are below 3.9 mmol/L — worth reviewing the pattern with your clinician.", below) });
            }
        }
    }
    // stress rising
    {
        let m = daily_map(samples, HealthKind::Stress);
        let last = window_values(&m, as_of_day, -6, 0);
        let prior = window_values(&m, as_of_day, -13, -7);
        if last.len() >= 3 && prior.len() >= 3 {
            if let (Some(a), Some(b)) = (mean(&last), mean(&prior)) {
                if a - b >= 10.0 {
                    out.push(Insight {
                        kind: "stress_trend".into(),
                        severity: "watch".into(),
                        text: format!(
                            "Logged stress averaging {:.0}/99 this week vs {:.0}/99 last week.",
                            a, b
                        ),
                    });
                }
            }
        }
    }
    // readiness low
    {
        let r = readiness(samples, sleeps, workouts, &day_number_to_date(as_of_day));
        if let Some(s) = r.score {
            if s < 40.0 {
                out.push(Insight {
                    kind: "readiness_low".into(),
                    severity: "watch".into(),
                    text: format!(
                        "Readiness is low today ({:.0}/100, biggest drag: {}) — recovery first.",
                        s,
                        r.biggest_drag
                            .clone()
                            .unwrap_or_else(|| "multiple contributors".into())
                    ),
                });
            }
        }
    }
    out
}

// ---------------- aggregate report ----------------

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct InsightsReport {
    pub date: String,
    pub sleep_score_latest: Option<SleepScore>,
    pub sleep_scores: Vec<SleepScore>,
    pub sleep_consistency: SleepConsistency,
    pub baselines: Vec<Baseline>,
    pub readiness: Readiness,
    pub training_load: TrainingLoad,
    pub bp_protocol: BpProtocol,
    pub glucose: GlucoseTir,
    pub mobility: Vec<MobilityTrend>,
    pub sleep_vitals_latest: Option<SleepVitals>,
    pub coverage: Coverage,
    pub correlations: Vec<Correlation>,
    pub longevity: LongevityReport,
    pub race: RacePredictor,
    pub hearing: Vec<HearingDose>,
    pub body_comp: Vec<BodyCompTrend>,
    pub cycle: CycleAnalysis,
    pub insights: Vec<Insight>,
    pub goals_status: Vec<GoalStatus>,
    pub adherence: Vec<Adherence>,
    pub lab_trends: Vec<LabTrend>,
    pub disclaimer: String,
}

#[allow(clippy::too_many_arguments)]
pub fn build_insights(
    samples: &[HealthSample],
    sleeps: &[SleepSession],
    workouts: &[HealthWorkout],
    characteristics: Option<&HealthCharacteristics>,
    assessments: &[MentalAssessment],
    medications: &[Medication],
    doses: &[MedicationDose],
    labs: &[LabResult],
    goals: &[HealthGoal],
    as_of: Option<&str>,
) -> InsightsReport {
    let as_of_day = as_of
        .and_then(daynum)
        .or_else(|| latest_data_day(samples, sleeps))
        .unwrap_or(0);
    let date = as_of
        .map(|s| s.to_string())
        .unwrap_or_else(|| day_number_to_date(as_of_day));
    let scores = sleep_scores(sleeps);
    let latest_score = scores.iter().filter(|s| !s.is_nap).last().cloned();
    let last30: Vec<SleepScore> = scores
        .iter()
        .rev()
        .take(30)
        .cloned()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let latest_sleep = sleeps
        .iter()
        .filter(|s| !s.is_nap)
        .max_by(|a, b| a.end_at.cmp(&b.end_at));
    InsightsReport {
        date: date.clone(),
        sleep_score_latest: latest_score,
        sleep_scores: last30,
        sleep_consistency: sleep_consistency(sleeps),
        baselines: personal_baselines(samples, as_of_day),
        readiness: readiness(samples, sleeps, workouts, &date),
        training_load: training_load_with_context(workouts, as_of_day,
            resting_hr_baseline(samples, as_of_day),
            characteristics.and_then(|c| c.date_of_birth.as_deref()).and_then(|dob| age_at(dob, as_of_day)).map(|age| 208.0 - 0.7 * age),
            matches!(characteristics.and_then(|c| c.biological_sex.as_deref()), Some("female"))),
        bp_protocol: bp_protocol(samples),
        glucose: glucose_tir(samples),
        mobility: mobility_trends(samples),
        sleep_vitals_latest: latest_sleep.map(|s| sleep_vitals(samples, s)),
        coverage: coverage_score(samples, sleeps, as_of_day),
        correlations: correlations(samples, sleeps),
        longevity: longevity(samples, sleeps, characteristics, assessments, labs, as_of_day),
        race: race_predictor_from_workouts(workouts).unwrap_or_else(|| race_predictor(samples)),
        hearing: hearing_dose(samples),
        body_comp: body_comp_trends(samples),
        cycle: cycle_analysis(samples),
        insights: rule_insights(samples, sleeps, workouts, as_of_day),
        goals_status: evaluate_goals(goals, samples),
        adherence: adherence(medications, doses, as_of_day, 30),
        lab_trends: lab_trends(labs),
        disclaimer: "wellness estimates from your stored records only, with transparent formulas and contributors; not medical advice or diagnosis".into(),
    }
}

/// Re-exported so callers can validate raw incoming samples for goals etc.
pub fn validate_health_sample(s: HealthSample) -> Result<HealthSample, String> {
    validate_sample(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::health::{SleepStage, SleepStageKind};

    fn smp(kind: HealthKind, ts: &str, value: f64, unit: &str) -> HealthSample {
        validate_sample(HealthSample {
            id: String::new(),
            kind,
            start_at: ts.into(),
            end_at: None,
            value,
            value2: None,
            unit: unit.into(),
            source: "test".into(),
            external_id: None,
            note: String::new(),
        })
        .unwrap()
    }
    fn bp(ts: &str, sys: f64, dia: f64) -> HealthSample {
        validate_sample(HealthSample {
            id: String::new(),
            kind: HealthKind::BloodPressure,
            start_at: ts.into(),
            end_at: None,
            value: sys,
            value2: Some(dia),
            unit: "mmHg".into(),
            source: "test".into(),
            external_id: None,
            note: String::new(),
        })
        .unwrap()
    }
    fn night(
        start: &str,
        end: &str,
        asleep_min_from_start: f64,
        deep_min: f64,
        rem_min: f64,
        awake_at_end_min: f64,
    ) -> SleepSession {
        let t0 = parse_timestamp(start).unwrap();
        let fmt = |off_min: f64| {
            let t = t0 + (off_min * 60.0) as i64;
            let d = day_number_to_date(t.div_euclid(86400));
            let secs = t.rem_euclid(86400);
            format!(
                "{}T{:02}:{:02}:{:02}Z",
                d,
                secs / 3600,
                (secs % 3600) / 60,
                secs % 60
            )
        };
        let rem_start = asleep_min_from_start - rem_min;
        let deep_start = rem_start - deep_min;
        SleepSession {
            id: String::new(),
            start_at: start.into(),
            end_at: end.into(),
            stages: vec![
                SleepStage {
                    stage: SleepStageKind::Core,
                    start_at: fmt(0.0),
                    end_at: fmt(deep_start),
                },
                SleepStage {
                    stage: SleepStageKind::Deep,
                    start_at: fmt(deep_start),
                    end_at: fmt(rem_start),
                },
                SleepStage {
                    stage: SleepStageKind::Rem,
                    start_at: fmt(rem_start),
                    end_at: fmt(asleep_min_from_start),
                },
                SleepStage {
                    stage: SleepStageKind::Awake,
                    start_at: fmt(asleep_min_from_start),
                    end_at: fmt(awake_at_end_min),
                },
            ],
            is_nap: false,
            source: "test".into(),
            external_id: None,
            note: String::new(),
        }
    }
    fn workout(start: &str, end: &str, hr: f64) -> HealthWorkout {
        HealthWorkout {
            id: String::new(),
            activity_type: "running".into(),
            start_at: start.into(),
            end_at: end.into(),
            source: "test".into(),
            external_id: None,
            energy_kcal: None,
            distance_m: None,
            avg_heart_rate_bpm: Some(hr),
            max_heart_rate_bpm: None,
            rpe: None,
            note: String::new(),
        }
    }

    #[test]
    fn sleep_score_high_for_long_consistent_night_and_naps_excluded() {
        let mut sessions = Vec::new();
        for i in 0..5 {
            let d = day_number_to_date(daynum("2026-12-20").unwrap() + i);
            let next = day_number_to_date(daynum("2026-12-20").unwrap() + i + 1);
            sessions.push(night(
                &format!("{}T23:00:00Z", d),
                &format!("{}T07:00:00Z", next),
                420.0,
                100.0,
                80.0,
                440.0,
            ));
        }
        let scores = sleep_scores(&sessions);
        let last = scores.last().unwrap();
        assert!(last.score.unwrap() >= 85.0, "score {}", last.score.unwrap());
        assert!(last.contributors.iter().any(|c| c.contains("duration")));
        // nap scored as excluded
        let mut nap = sessions[0].clone();
        nap.is_nap = true;
        nap.id = "nap".into();
        let ns = sleep_score_for(&nap, &sessions);
        assert!(ns.is_nap && ns.score.is_none());
        let cons = sleep_consistency(&sessions);
        assert!(cons.sleep_debt_7d_min.unwrap() < 400.0);
        assert!(cons.bedtime_stddev_min.unwrap() < 5.0);
    }

    #[test]
    fn baselines_flag_personal_deviation() {
        let mut samples = Vec::new();
        for i in 0..20 {
            let d = day_number_to_date(daynum("2026-12-01").unwrap() + i);
            samples.push(smp(
                HealthKind::HrvRmssd,
                &format!("{}T08:00:00Z", d),
                50.0,
                "ms",
            ));
        }
        samples.push(smp(
            HealthKind::HrvRmssd,
            "2026-12-21T08:00:00Z",
            35.0,
            "ms",
        ));
        let bases = personal_baselines(&samples, daynum("2026-12-21").unwrap());
        let hrv = bases.iter().find(|b| b.kind == "hrv_rmssd_ms").unwrap();
        assert_eq!(hrv.latest_value, Some(35.0));
        assert!(
            hrv.flag
                .as_ref()
                .map(|f| f.contains("below your 28-day baseline"))
                .unwrap_or(false),
            "{:?}",
            hrv.flag
        );
        // thin data: no baseline, no flag, no panic
        let thin = personal_baselines(
            &[smp(
                HealthKind::HrvRmssd,
                "2026-12-21T08:00:00Z",
                35.0,
                "ms",
            )],
            daynum("2026-12-21").unwrap(),
        );
        let t = thin.iter().find(|b| b.kind == "hrv_rmssd_ms").unwrap();
        assert!(t.baseline_median.is_none() && t.flag.is_none());
    }

    #[test]
    fn readiness_needs_two_contributors_and_names_drag() {
        let r = readiness(&[], &[], &[], "2026-12-30");
        assert!(r.score.is_none() && r.label == "not enough data");
        let mut samples = Vec::new();
        for i in 0..14 {
            let d = day_number_to_date(daynum("2026-12-10").unwrap() + i);
            samples.push(smp(
                HealthKind::HrvRmssd,
                &format!("{}T08:00:00Z", d),
                50.0,
                "ms",
            ));
            samples.push(smp(
                HealthKind::RestingHeartRate,
                &format!("{}T08:00:00Z", d),
                60.0,
                "count/min",
            ));
        }
        let s = night(
            "2026-12-29T23:00:00Z",
            "2026-12-30T07:00:00Z",
            420.0,
            100.0,
            80.0,
            440.0,
        );
        let r2 = readiness(&samples, &[s], &[], "2026-12-30");
        assert!(r2.score.is_some(), "{:?}", r2.contributors);
        assert!(!r2.contributors.is_empty());
    }

    #[test]
    fn training_load_ratio_spike_status() {
        let mut ws = Vec::new();
        for i in 0..4 {
            let d = day_number_to_date(daynum("2026-11-30").unwrap() + i * 7);
            ws.push(workout(
                &format!("{}T08:00:00Z", d),
                &format!("{}T09:00:00Z", d),
                130.0,
            ));
        }
        for i in 0..5 {
            let d = day_number_to_date(daynum("2026-12-24").unwrap() + i);
            ws.push(workout(
                &format!("{}T08:00:00Z", d),
                &format!("{}T09:30:00Z", d),
                160.0,
            ));
        }
        let load = training_load(&ws, daynum("2026-12-28").unwrap());
        assert!(load.ratio.unwrap() > 1.5, "ratio {:?}", load.ratio);
        assert!(load.status.contains("spike"));
        assert!(load.recovery_hint_hours.is_some());
    }

    #[test]
    fn bp_protocol_discards_day_one() {
        let mut samples = Vec::new();
        for i in 0..7 {
            let d = day_number_to_date(daynum("2026-12-20").unwrap() + i);
            let sys = if i == 0 { 180.0 } else { 120.0 };
            samples.push(bp(&format!("{}T08:00:00Z", d), sys, 80.0));
            samples.push(bp(&format!("{}T08:01:00Z", d), sys, 80.0));
            samples.push(bp(&format!("{}T19:00:00Z", d), sys, 80.0));
            samples.push(bp(&format!("{}T19:01:00Z", d), sys, 80.0));
        }
        let p = bp_protocol(&samples);
        assert!(p.complete_protocol);
        assert_eq!(p.protocol_7d_avg_systolic, Some(120.0));
        assert_eq!(p.protocol_first_day_excluded.as_deref(), Some("2026-12-20"));
        assert_eq!(p.morning_avg_systolic, Some(128.6));
    }

    #[test]
    fn glucose_tir_and_guards() {
        let mut samples = Vec::new();
        for i in 0..8 {
            samples.push(smp(
                HealthKind::BloodGlucose,
                &format!("2026-12-{:02}T08:00:00Z", i + 1),
                5.0,
                "mmol/L",
            ));
        }
        samples.push(smp(
            HealthKind::BloodGlucose,
            "2026-12-09T08:00:00Z",
            12.0,
            "mmol/L",
        ));
        samples.push(smp(
            HealthKind::BloodGlucose,
            "2026-12-10T08:00:00Z",
            2.5,
            "mmol/L",
        ));
        let t = glucose_tir(&samples);
        assert!(t.enough_data);
        assert_eq!(t.in_range_percent, Some(80.0));
        assert_eq!(t.below_percent, Some(10.0));
        assert_eq!(t.above_percent, Some(10.0));
        let thin = glucose_tir(&samples[..2]);
        assert!(!thin.enough_data && thin.in_range_percent.is_none());
        // v0.10 bands: the 3.0 reading is below 3.0 (10%), the 12.0 is not
        // above 13.9 (0%); CV over [5x8,12,3] is >36% -> flag set.
        assert_eq!(t.below_3_percent, Some(10.0));
        assert_eq!(t.above_13_9_percent, Some(0.0));
        assert!(t.cv_percent.unwrap() > 36.0 && t.cv_above_36_flag);
    }

    #[test]
    fn mobility_and_sleep_vitals_and_coverage() {
        let mut samples = Vec::new();
        for i in 0..90 {
            let d = day_number_to_date(daynum("2026-10-01").unwrap() + i);
            let speed = if i < 60 { 1.4 } else { 1.2 };
            samples.push(smp(
                HealthKind::WalkingSpeed,
                &format!("{}T10:00:00Z", d),
                speed,
                "m/s",
            ));
        }
        let trends = mobility_trends(&samples);
        let ws = trends
            .iter()
            .find(|t| t.kind == "walking_speed_m_s")
            .unwrap();
        assert!(ws.alert.is_some(), "{:?}", ws);
        // sleep vitals overlap
        for h in 0..8 {
            samples.push(smp(
                HealthKind::HeartRate,
                &format!("2026-12-30T{:02}:00:00Z", h),
                60.0 + h as f64,
                "count/min",
            ));
        }
        samples.push(smp(
            HealthKind::OxygenSaturation,
            "2026-12-30T03:00:00Z",
            88.0,
            "%",
        ));
        let s = night(
            "2026-12-29T23:00:00Z",
            "2026-12-30T07:00:00Z",
            420.0,
            100.0,
            80.0,
            440.0,
        );
        let v = sleep_vitals(&samples, &s);
        assert!(v.heart_rate_avg.is_some() && v.spo2_below_90_count >= 1);
        let cov = coverage_score(&samples, &[s], daynum("2026-12-30").unwrap());
        assert!(cov.sleep_days >= 1 && cov.overall_percent.is_some());
    }

    #[test]
    fn correlations_guard_and_value() {
        let mut samples = Vec::new();
        let mut sleeps = Vec::new();
        for i in 0..12 {
            let d0 = day_number_to_date(daynum("2026-12-01").unwrap() + i);
            let d1 = day_number_to_date(daynum("2026-12-01").unwrap() + i + 1);
            let asleep = 300.0 + i as f64 * 15.0;
            sleeps.push(night(
                &format!("{}T23:00:00Z", d0),
                &format!("{}T07:00:00Z", d1),
                asleep,
                60.0,
                60.0,
                asleep + 20.0,
            ));
            samples.push(smp(
                HealthKind::RestingHeartRate,
                &format!("{}T08:00:00Z", d1),
                75.0 - i as f64 * 1.5,
                "count/min",
            ));
        }
        let cs = correlations(&samples, &sleeps);
        let c = cs
            .iter()
            .find(|c| c.pair == "sleep_duration_vs_next_day_resting_hr")
            .unwrap();
        assert!(c.n >= 8 && c.r.is_some() && c.r.unwrap() < -0.5, "{:?}", c);
        let empty = correlations(&[], &[]);
        assert!(empty.iter().all(|c| c.r.is_none()));
    }

    #[test]
    fn longevity_categories_and_age_gap_guards() {
        let chars = HealthCharacteristics {
            date_of_birth: Some("1996-06-15".into()),
            ..Default::default()
        };
        let empty = longevity(
            &[],
            &[],
            Some(&chars),
            &[],
            &[],
            daynum("2026-12-30").unwrap(),
        );
        assert!(empty.health_age_gap.is_none());
        assert!(empty.categories.iter().all(|c| c.score.is_none()));
        let mut samples = Vec::new();
        for i in 0..30 {
            let d = day_number_to_date(daynum("2026-12-01").unwrap() + i);
            samples.push(smp(
                HealthKind::Steps,
                &format!("{}T10:00:00Z", d),
                4000.0,
                "count",
            ));
            samples.push(smp(
                HealthKind::ExerciseTime,
                &format!("{}T11:00:00Z", d),
                10.0,
                "min",
            ));
            samples.push(smp(
                HealthKind::BloodGlucose,
                &format!("{}T12:00:00Z", d),
                6.0,
                "mmol/L",
            ));
        }
        let mut sleeps = Vec::new();
        for i in 0..10 {
            let d0 = day_number_to_date(daynum("2026-12-20").unwrap() + i);
            let d1 = day_number_to_date(daynum("2026-12-20").unwrap() + i + 1);
            sleeps.push(night(
                &format!("{}T23:00:00Z", d0),
                &format!("{}T07:00:00Z", d1),
                330.0,
                60.0,
                60.0,
                350.0,
            ));
        }
        let rep = longevity(
            &samples,
            &sleeps,
            Some(&chars),
            &[],
            &[],
            daynum("2026-12-30").unwrap(),
        );
        assert!(rep.age_years.unwrap() > 30.0);
        assert!(rep
            .categories
            .iter()
            .any(|c| c.name == "Movement" && c.score.is_some()));
        if rep.health_age_gap.is_some() {
            assert!(rep.gap_label.contains("unvalidated"));
            assert!(rep.gap_contributors.len() >= 3);
        }
    }

    #[test]
    fn race_hearing_bodycomp() {
        let mut samples = vec![smp(
            HealthKind::Vo2Max,
            "2026-12-20T08:00:00Z",
            50.0,
            "mL/(kg*min)",
        )];
        for i in 0..7 {
            let d = day_number_to_date(daynum("2026-12-20").unwrap() + i);
            samples.push(smp(
                HealthKind::HeadphoneAudioExposure,
                &format!("{}T12:00:00Z", d),
                88.0,
                "dB",
            ));
            samples.push(smp(
                HealthKind::BodyMass,
                &format!("{}T08:00:00Z", d),
                80.0 - i as f64 * 0.1,
                "kg",
            ));
        }
        let race = race_predictor(&samples);
        assert_eq!(race.predictions.len(), 4);
        assert!(race.predictions[0].minutes < race.predictions[3].minutes);
        let h = hearing_dose(&samples);
        assert!(h.iter().any(|x| x.flag.is_some()));
        let bc = body_comp_trends(&samples);
        assert!(bc
            .iter()
            .any(|t| t.kind == "body_mass_kg" && t.latest_7d_avg.is_some()));
    }

    #[test]
    fn cycle_deviation_ovulation_and_menopause_notice() {
        let mut samples = Vec::new();
        // cycles starting Dec 1, Dec 29, Jan 26 (28, 28 days), then a 40-day cycle to Mar 7
        for start in ["2026-12-01", "2026-12-29", "2027-01-26", "2027-03-07"] {
            let base = daynum(start).unwrap();
            for k in 0..4 {
                let d = day_number_to_date(base + k);
                samples.push(smp(
                    HealthKind::MenstruationFlow,
                    &format!("{}T08:00:00Z", d),
                    3.0,
                    "code",
                ));
            }
        }
        // basal temps in the Jan 26 cycle: 36.4 until day 14, then 36.7 sustained
        let cs = daynum("2027-01-26").unwrap();
        for k in 0..28 {
            let d = day_number_to_date(cs + k);
            let v = if k >= 14 { 36.7 } else { 36.4 };
            samples.push(smp(
                HealthKind::BasalBodyTemperature,
                &format!("{}T06:00:00Z", d),
                v,
                "degC",
            ));
        }
        let a = cycle_analysis(&samples);
        assert!(a.cycles_observed >= 2);
        let ov = a.retrospective_ovulation.expect("ovulation estimate");
        assert_eq!(ov.cycle_day, 15);
        // menopause + bleeding after
        let mut s2 = samples.clone();
        s2.push(smp(
            HealthKind::Menopause,
            "2027-03-20T08:00:00Z",
            1.0,
            "code",
        ));
        s2.push(smp(
            HealthKind::MenstruationFlow,
            "2027-04-01T08:00:00Z",
            2.0,
            "code",
        ));
        let a2 = cycle_analysis(&s2);
        assert!(a2.bleeding_after_menopause);
        assert!(a2.notices.iter().any(|n| n.contains("menopause")));
    }

    #[test]
    fn assessments_validate_and_band() {
        let a = validate_assessment(MentalAssessment {
            id: String::new(),
            kind: "gad7".into(),
            taken_at: "2026-12-30T08:00:00Z".into(),
            answers: vec![1, 1, 0, 2, 0, 1, 0],
            total: 0,
            band: String::new(),
            safety_flag: false,
            safety_message: String::new(),
            source: "manual".into(),
            external_id: None,
            note: String::new(),
        })
        .unwrap();
        assert_eq!(a.total, 5);
        assert!(a.band.contains("mild"));
        assert!(validate_assessment(MentalAssessment {
            kind: "gad7".into(),
            taken_at: "2026-12-30T08:00:00Z".into(),
            answers: vec![1, 2],
            ..a.clone()
        })
        .is_err());
        let mut bad = a.clone();
        bad.answers[0] = 4;
        assert!(validate_assessment(bad).is_err());
        assert_eq!(assessment_band("phq9", 22), "severe screening range");
        assert_eq!(assessment_band("phq9", 4), "minimal screening range");
        assert_eq!(assessment_band("phq9", 7), "mild screening range");
        assert_eq!(assessment_band("phq9", 12), "moderate screening range");
        assert_eq!(
            assessment_band("phq9", 17),
            "moderately severe screening range"
        );
        assert_eq!(assessment_band("phq9", 20), "severe screening range");
        assert_eq!(assessment_band("gad7", 18), "severe screening range");
        // PHQ-9 item 9 = 3 must raise the safety flag with crisis lines.
        let risky = validate_assessment(MentalAssessment {
            id: String::new(),
            kind: "phq9".into(),
            taken_at: "2026-12-30T08:00:00Z".into(),
            answers: vec![1, 1, 1, 1, 1, 1, 1, 1, 3],
            total: 0,
            band: String::new(),
            safety_flag: false,
            safety_message: String::new(),
            source: "manual".into(),
            external_id: None,
            note: String::new(),
        })
        .unwrap();
        assert!(risky.safety_flag);
        assert!(
            risky.safety_message.contains("112") && risky.safety_message.contains("0800-800-2000")
        );
        let calm = validate_assessment(MentalAssessment {
            kind: "phq9".into(),
            taken_at: "2026-12-30T08:00:00Z".into(),
            answers: vec![1, 1, 1, 1, 1, 1, 1, 1, 0],
            ..risky.clone()
        })
        .unwrap();
        assert!(!calm.safety_flag && calm.safety_message.is_empty());
    }

    #[test]
    fn medication_adherence_and_labs() {
        let meds = vec![validate_medication(Medication {
            id: "m1".into(),
            name: "Metformin".into(),
            dose_text: "500mg".into(),
            schedule: vec!["08:00".into(), "20:00".into()],
            active: true,
            source: "manual".into(),
            external_id: None,
            note: String::new(),
        })
        .unwrap()];
        assert!(validate_medication(Medication {
            name: "X".into(),
            dose_text: String::new(),
            schedule: vec!["25:00".into()],
            ..meds[0].clone()
        })
        .is_err());
        let mut doses = Vec::new();
        for i in 0..5 {
            let d = day_number_to_date(daynum("2026-12-26").unwrap() + i);
            doses.push(
                validate_dose(MedicationDose {
                    id: String::new(),
                    medication_id: "m1".into(),
                    medication_name: "Metformin".into(),
                    taken_at: format!("{}T08:00:00Z", d),
                    taken: true,
                    source: "manual".into(),
                    external_id: None,
                    note: String::new(),
                })
                .unwrap(),
            );
        }
        let ad = adherence(&meds, &doses, daynum("2026-12-30").unwrap(), 5);
        assert_eq!(ad[0].expected_doses, 10);
        assert_eq!(ad[0].taken_doses, 5);
        assert_eq!(ad[0].percent, Some(50.0));
        let lab = validate_lab(LabResult {
            id: String::new(),
            name: "HbA1c".into(),
            value: 7.8,
            unit: "%".into(),
            taken_at: "2026-12-01T08:00:00Z".into(),
            reference_min: Some(4.0),
            reference_max: Some(5.6),
            source: "manual".into(),
            external_id: None,
            note: String::new(),
        })
        .unwrap();
        assert!(lab.flag().unwrap().contains("above"));
        assert!(validate_lab(LabResult {
            reference_min: Some(6.0),
            reference_max: Some(5.0),
            ..lab.clone()
        })
        .is_err());
    }

    #[test]
    fn sensor_records_contract() {
        let base = SensorRecord {
            id: String::new(),
            record_kind: "ecg_waveform".into(),
            start_at: "2026-12-30T08:00:00Z".into(),
            end_at: "2026-12-30T08:00:30Z".into(),
            source: "test_import".into(),
            external_id: Some("ecg-1".into()),
            provenance: "synthetic_test_payload".into(),
            classification: Some("test_rhythm_label".into()),
            payload: serde_json::json!({"sampling_hz": 500, "samples": [0.1, 0.2]}),
            note: String::new(),
        };
        let ok = validate_sensor_record(base.clone()).unwrap();
        assert!(ok.is_synthetic());
        assert_eq!(ok.dedup_key(), base.dedup_key());
        let mut no_prov = base.clone();
        no_prov.provenance = String::new();
        assert!(validate_sensor_record(no_prov).is_err());
        let mut bad_kind = base.clone();
        bad_kind.record_kind = "xray".into();
        assert!(validate_sensor_record(bad_kind).is_err());
        let mut empty_payload = base.clone();
        empty_payload.payload = serde_json::json!({});
        assert!(validate_sensor_record(empty_payload).is_err());
        let mut diag = base.clone();
        diag.classification = Some("diagnosed afib".into());
        assert!(validate_sensor_record(diag).is_err());
        for kind in SENSOR_RECORD_KINDS {
            let mut r = base.clone();
            r.record_kind = kind.to_string();
            r.external_id = Some(format!("x-{}", kind));
            assert!(validate_sensor_record(r).is_ok(), "{}", kind);
        }
    }

    #[test]
    fn goals_validate_and_evaluate() {
        let g = validate_goal(HealthGoal {
            id: String::new(),
            kind: "steps".into(),
            target: 8000.0,
            direction: "at_least".into(),
            alert_low: Some(3000.0),
            alert_high: None,
            note: String::new(),
            external_id: None,
            source: String::new(),
        })
        .unwrap();
        assert_eq!(g.kind, "steps");
        assert!(validate_goal(HealthGoal {
            direction: "sideways".into(),
            ..g.clone()
        })
        .is_err());
        let samples = vec![smp(
            HealthKind::Steps,
            "2026-12-30T10:00:00Z",
            2500.0,
            "count",
        )];
        let st = evaluate_goals(&[g], &samples);
        assert_eq!(st[0].met, Some(false));
        assert!(st[0].alert.is_some());
    }

    #[test]
    fn new_kinds_map_and_convert() {
        assert_eq!(
            HealthKind::from_canonical("stress_score"),
            Some(HealthKind::Stress)
        );
        assert_eq!(
            crate::health::kind_from_external("huawei", "STRESS"),
            Some(HealthKind::Stress)
        );
        assert_eq!(
            crate::health::kind_from_external("apple", "HKCategoryTypeIdentifierStateOfMind"),
            Some(HealthKind::StateOfMind)
        );
        assert_eq!(
            crate::health::kind_from_external("health_connect", "BasalBodyTemperatureRecord"),
            Some(HealthKind::BasalBodyTemperature)
        );
        let b = smp(
            HealthKind::BasalBodyTemperature,
            "2026-12-30T06:00:00Z",
            98.6,
            "degF",
        );
        assert!((b.value - 37.0).abs() < 0.01);
        assert!(smp(HealthKind::Stress, "2026-12-30T06:00:00Z", 50.0, "score").value == 50.0);
        assert_eq!(crate::health::all_kinds().len(), 83);
    }
    #[test]
    fn readiness_signs_at_baseline_and_both_directions() {
        let contrib = |samples: &[HealthSample], name: &str| -> f64 {
            let r = readiness(samples, &[], &[], "2026-12-29");
            r.contributors
                .iter()
                .find(|c| c.name == name)
                .and_then(|c| c.score)
                .expect(name)
        };
        let series = |kind: HealthKind, unit: &str, base: f64, latest: f64| -> Vec<HealthSample> {
            let _ = unit;
            let unit = kind.info().unit.clone();
            let mut v = Vec::new();
            for i in 0..14 {
                let d = day_number_to_date(daynum("2026-12-15").unwrap() + i);
                v.push(smp(kind, &format!("{}T06:00:00Z", d), base, &unit));
            }
            v.push(smp(kind, "2026-12-29T06:00:00Z", latest, &unit));
            v
        };
        // At baseline both score ~75 (never 50).
        assert!(
            (contrib(
                &series(HealthKind::HrvSdnn, "ms", 50.0, 50.0),
                "HRV vs baseline"
            ) - 75.0)
                .abs()
                < 0.2
        );
        assert!(
            (contrib(
                &series(HealthKind::RestingHeartRate, "bpm", 60.0, 60.0),
                "resting HR vs baseline"
            ) - 75.0)
                .abs()
                < 0.2
        );
        // HRV +20% better -> 75+40 clamped 100; HRV -20% -> 75-40=35.
        assert_eq!(
            contrib(
                &series(HealthKind::HrvSdnn, "ms", 50.0, 60.0),
                "HRV vs baseline"
            ),
            100.0
        );
        assert!(
            (contrib(
                &series(HealthKind::HrvSdnn, "ms", 50.0, 40.0),
                "HRV vs baseline"
            ) - 35.0)
                .abs()
                < 0.2
        );
        // RHR +20% worse -> 75-60=15; RHR -20% better -> 100 (clamped).
        assert!(
            (contrib(
                &series(HealthKind::RestingHeartRate, "bpm", 60.0, 72.0),
                "resting HR vs baseline"
            ) - 15.0)
                .abs()
                < 0.2
        );
        assert_eq!(
            contrib(
                &series(HealthKind::RestingHeartRate, "bpm", 60.0, 48.0),
                "resting HR vs baseline"
            ),
            100.0
        );
    }

    #[test]
    fn hrv_series_never_merges_sdnn_and_rmssd() {
        // Same day has SDNN 50 and RMSSD 90: readiness must use SDNN only.
        let mut v = Vec::new();
        for i in 0..10 {
            let d = day_number_to_date(daynum("2026-12-19").unwrap() + i);
            v.push(smp(
                HealthKind::HrvSdnn,
                &format!("{}T06:00:00Z", d),
                50.0,
                "ms",
            ));
            v.push(smp(
                HealthKind::HrvRmssd,
                &format!("{}T06:00:00Z", d),
                90.0,
                "ms",
            ));
        }
        v.push(smp(HealthKind::HrvSdnn, "2026-12-29T06:00:00Z", 50.0, "ms"));
        let r = readiness(&v, &[], &[], "2026-12-29");
        let c = r
            .contributors
            .iter()
            .find(|c| c.name == "HRV vs baseline")
            .expect("hrv contrib");
        assert!(c.detail.contains("SDNN"), "{}", c.detail);
        assert!((c.score.unwrap() - 75.0).abs() < 0.2);
    }

    #[test]
    fn sleep_score_uses_last_13_nights() {
        let mut sessions = Vec::new();
        for i in 0..13 {
            let d = day_number_to_date(daynum("2026-12-01").unwrap() + i);
            let next = day_number_to_date(daynum("2026-12-01").unwrap() + i + 1);
            sessions.push(night(
                &format!("{}T23:00:00Z", d),
                &format!("{}T07:00:00Z", next),
                420.0,
                100.0,
                80.0,
                440.0,
            ));
        }
        for i in 13..15 {
            let d = day_number_to_date(daynum("2026-12-01").unwrap() + i);
            let next = day_number_to_date(daynum("2026-12-01").unwrap() + i + 1);
            sessions.push(night(
                &format!("{}T04:00:00Z", d),
                &format!("{}T12:00:00Z", next),
                420.0,
                100.0,
                80.0,
                440.0,
            ));
        }
        let scores = sleep_scores(&sessions);
        let at13 = &scores[12];
        let last = scores.last().unwrap();
        // With the oldest-13 bug the consistency points would stay 25/25;
        // judged on the last 13 nights they must drop once 04:00 nights enter.
        assert_eq!(at13.consistency_points, Some(25.0));
        assert!(
            last.consistency_points.unwrap() < 25.0,
            "last {:?}",
            last.consistency_points
        );
        assert!(last.score.unwrap() < at13.score.unwrap());
    }

    #[test]
    fn race_predictor_daniels_gilbert_vdot50() {
        let check = |dist: f64, expect_min: f64| {
            let got = daniels_gilbert_time_min(dist, 50.0).unwrap();
            assert!(
                (got - expect_min).abs() / expect_min < 0.01,
                "{}m got {} expect {}",
                dist,
                got,
                expect_min
            );
        };
        check(5000.0, 19.0 + 57.0 / 60.0);
        check(10000.0, 41.0 + 21.0 / 60.0);
        check(21097.5, 91.0 + 35.0 / 60.0);
        check(42195.0, 190.0 + 49.0 / 60.0);
        // Riegel from a real 5K in 25:00 -> 10K = 25 * 2^1.06 ≈ 52:08.
        let t2 = riegel_time_min(25.0, 5000.0, 10000.0).unwrap();
        assert!((t2 - 52.13).abs() < 0.05, "{}", t2);
    }

    #[test]
    fn hearing_uses_energy_average_and_niosh_dose() {
        // Two days: 80 dB and 100 dB. Arithmetic mean would be 90;
        // Leq = 10log10((10^8 + 10^10)/2) ≈ 97.03. NIOSH dose: T(80)=
        // 8/2^(-5/3)=25.4h -> 1/25.4; T(100)=8/2^5=0.25h -> 4.0; dose≈404%.
        let samples = vec![
            smp(
                HealthKind::HeadphoneAudioExposure,
                "2026-12-29T10:00:00Z",
                80.0,
                "dB",
            ),
            smp(
                HealthKind::HeadphoneAudioExposure,
                "2026-12-30T10:00:00Z",
                100.0,
                "dB",
            ),
        ];
        let h = hearing_dose(&samples)[0].clone();
        assert!((h.avg_db.unwrap() - 97.0).abs() < 0.1, "{:?}", h.avg_db);
        assert!(
            h.niosh_dose_percent.unwrap() >= 100.0,
            "{:?}",
            h.niosh_dose_percent
        );
        assert!(h.flag.is_some());
        // A week at 80 dB: dose ≈ 27.6% (7/25.4), no flag.
        let calm: Vec<_> = (0..7)
            .map(|i| {
                smp(
                    HealthKind::HeadphoneAudioExposure,
                    &format!("2026-12-{:02}T10:00:00Z", 24 + i),
                    80.0,
                    "dB",
                )
            })
            .collect();
        let h2 = hearing_dose(&calm)[0].clone();
        assert!(h2.niosh_dose_percent.unwrap() < 100.0);
        assert!(h2.flag.is_none());
    }

    #[test]
    fn training_load_trimp_and_rpe_fallback() {
        let mut w = workout("2026-12-29T08:00:00Z", "2026-12-29T09:00:00Z", 150.0);
        // Male TRIMP with rest 60, max 190: HRr=(150-60)/130=0.6923;
        // load = 60 * 0.6923 * 0.64 * e^(1.92*0.6923) ≈ 60*0.6923*0.64*3.777 ≈ 100.4.
        let load = workout_load_minutes(&w, Some(60.0), Some(190.0), false);
        assert!((load - 100.4).abs() < 1.5, "{}", load);
        // Female factor differs: 0.86 * e^(1.67*HRr).
        let load_f = workout_load_minutes(&w, Some(60.0), Some(190.0), true);
        assert!(load_f > load);
        // Session-RPE fallback when no HR: RPE 7 x 60 min = 420.
        w.avg_heart_rate_bpm = None;
        w.rpe = Some(7.0);
        assert_eq!(
            workout_load_minutes(&w, Some(60.0), Some(190.0), false),
            420.0
        );
    }

    #[test]
    fn bp_protocol_pairs_and_flags() {
        let mut samples = Vec::new();
        // 7 consecutive days, AM+PM pairs at sys 140/dia 90 -> ESH+AHA flags.
        for i in 0..7 {
            let d = day_number_to_date(daynum("2026-12-20").unwrap() + i);
            for ts in ["T08:00:00Z", "T08:01:00Z", "T19:00:00Z", "T19:01:00Z"] {
                samples.push(bp(&format!("{}{}", d, ts), 140.0, 90.0));
            }
        }
        let p = bp_protocol(&samples);
        assert!(p.complete_protocol && p.protocol_window_complete);
        assert_eq!(p.protocol_complete_days, 7);
        assert!(p.flag_esh_135_85 && p.flag_aha_130_80);
        // A missing PM pair on one kept day breaks protocol completeness.
        let holed: Vec<_> = samples
            .iter()
            .filter(|s| !s.start_at.contains("2026-12-24T19"))
            .cloned()
            .collect();
        let p2 = bp_protocol(&holed);
        assert!(!p2.complete_protocol);
        assert_eq!(p2.protocol_complete_days, 6);
    }
}
