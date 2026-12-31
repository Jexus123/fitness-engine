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

pub(crate) fn age_at(dob: &str, as_of_day: i64) -> Option<f64> {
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

