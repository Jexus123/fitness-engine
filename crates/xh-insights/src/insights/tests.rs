use super::*;
use xh_health::health::{
    validate_sample, HealthCharacteristics, HealthWorkout, SleepStage, SleepStageKind,
};
use xh_model::model::day_number_to_date;

pub(crate) fn smp(kind: HealthKind, ts: &str, value: f64, unit: &str) -> HealthSample {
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
pub(crate) fn bp(ts: &str, sys: f64, dia: f64) -> HealthSample {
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
pub(crate) fn night(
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
pub(crate) fn workout(start: &str, end: &str, hr: f64) -> HealthWorkout {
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
