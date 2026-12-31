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

