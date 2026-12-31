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

