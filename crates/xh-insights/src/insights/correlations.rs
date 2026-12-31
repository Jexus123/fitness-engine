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
pub struct Correlation {
    pub pair: String,
    pub x_label: String,
    pub y_label: String,
    pub n: usize,
    pub r: Option<f64>,
    pub note: String,
}

pub(crate) fn pearson(pairs: &[(f64, f64)]) -> Option<f64> {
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

pub(crate) fn corr_entry(pair: &str, xl: &str, yl: &str, pairs: &[(f64, f64)]) -> Correlation {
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

