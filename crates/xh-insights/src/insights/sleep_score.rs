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

pub(crate) fn bedtime_minutes(s: &SleepSession) -> Option<f64> {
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

