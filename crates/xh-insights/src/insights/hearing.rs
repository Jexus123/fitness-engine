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

