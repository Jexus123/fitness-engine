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

