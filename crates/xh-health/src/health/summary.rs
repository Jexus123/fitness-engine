use super::*;
use crate::auth::sha256_hex;
use xh_model::model::{date_to_day_number, date_weekday, day_number_to_date};
use xh_strength::rings::DayActivity;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct KindSummary {
    pub kind: HealthKind,
    pub unit: String,
    pub count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sum: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avg: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_value: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_value2: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_at: Option<String>,
}

pub(crate) fn sorted_samples(samples: &[HealthSample]) -> Vec<HealthSample> {
    let mut v: Vec<HealthSample> = samples.to_vec();
    v.sort_by(|a, b| a.start_at.cmp(&b.start_at));
    v
}

pub fn summarize_kind(samples: &[HealthSample], kind: HealthKind) -> KindSummary {
    let info = kind.info();
    let mine: Vec<&HealthSample> = samples.iter().filter(|s| s.kind == kind).collect();
    let mut out = KindSummary {
        kind,
        unit: info.unit.clone(),
        count: mine.len(),
        sum: None,
        avg: None,
        min: None,
        max: None,
        latest_value: None,
        latest_value2: None,
        latest_at: None,
        first_at: None,
    };
    if mine.is_empty() {
        return out;
    }
    let vals: Vec<f64> = mine.iter().map(|s| s.value).collect();
    let sum: f64 = vals.iter().sum();
    out.sum = Some(sum);
    out.avg = Some(sum / vals.len() as f64);
    out.min = vals.iter().cloned().reduce(f64::min);
    out.max = vals.iter().cloned().reduce(f64::max);
    let latest = mine
        .iter()
        .max_by(|a, b| a.start_at.cmp(&b.start_at))
        .unwrap();
    out.latest_value = Some(latest.value);
    out.latest_value2 = latest.value2;
    out.latest_at = Some(latest.start_at.clone());
    out.first_at = mine
        .iter()
        .min_by(|a, b| a.start_at.cmp(&b.start_at))
        .map(|s| s.start_at.clone());
    out
}

/// Daily series for one kind: interval kinds sum per local day, average
/// kinds average per day, latest kinds take the day's last reading, and
/// blood pressure averages the systolic pair per day.
pub fn daily_series(samples: &[HealthSample], kind: HealthKind) -> Vec<(String, f64)> {
    let mut by_day: BTreeMap<String, Vec<&HealthSample>> = BTreeMap::new();
    for s in samples.iter().filter(|s| s.kind == kind) {
        if let Some(d) = timestamp_date(&s.start_at) {
            by_day.entry(d).or_default().push(s);
        }
    }
    let agg = kind.info().aggregation;
    by_day
        .into_iter()
        .map(|(date, day)| {
            let value = match agg {
                Aggregation::Sum => day.iter().map(|s| s.value).sum(),
                Aggregation::Average | Aggregation::Pair => {
                    day.iter().map(|s| s.value).sum::<f64>() / day.len() as f64
                }
                Aggregation::Latest => day
                    .iter()
                    .max_by(|a, b| a.start_at.cmp(&b.start_at))
                    .map(|s| s.value)
                    .unwrap_or(0.0),
            };
            (date, value)
        })
        .collect()
}


#[cfg(test)]
mod prop_tests {
    //! FND-05 property test: for Sum-aggregation kinds, the daily
    //! series sums exactly to the sample sum (1,000 cases).
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(1_000))]

        #[test]
        fn daily_series_sum_equals_sample_sum_for_sum_kinds(
            values in proptest::collection::vec(0.0f64..10_000.0, 0..40),
        ) {
            // Steps is a Sum kind; spread samples over a few fixed days.
            let days = ["2026-01-01", "2026-01-02", "2026-01-03"];
            let samples: Vec<HealthSample> = values
                .iter()
                .enumerate()
                .map(|(i, v)| HealthSample {
                    id: format!("p{i}"),
                    kind: HealthKind::Steps,
                    start_at: format!("{}T{:02}:00:00Z", days[i % days.len()], i % 24),
                    end_at: None,
                    value: *v,
                    value2: None,
                    unit: "count".into(),
                    source: "prop".into(),
                    external_id: None,
                    note: String::new(),
                })
                .collect();
            let series = daily_series(&samples, HealthKind::Steps);
            let series_sum: f64 = series.iter().map(|(_, v)| v).sum();
            let sample_sum: f64 = values.iter().sum();
            prop_assert!((series_sum - sample_sum).abs() < 1e-6,
                "{} vs {}", series_sum, sample_sum);
        }
    }
}
