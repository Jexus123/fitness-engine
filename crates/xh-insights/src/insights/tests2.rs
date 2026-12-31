use super::load::workout_load_minutes;
use super::tests::{bp, night, smp, workout};
use super::*;
use xh_model::model::day_number_to_date;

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
                &format!("{d}T08:00:00Z"),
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
            &format!("{d}T06:00:00Z"),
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
    assert!(risky.safety_message.contains("112") && risky.safety_message.contains("0800 800 2000"));
    assert!(risky.safety_message.contains("She Writes Woman"));
    assert_eq!(
        crisis_line_for_locale("us"),
        Some(CRISIS_LINES.iter().find(|(c, _)| *c == "US").unwrap().1)
    );
    assert!(crisis_line_for_locale("US").unwrap().contains("988"));
    assert!(crisis_line_for_locale("NG")
        .unwrap()
        .contains("She Writes Woman"));
    assert!(crisis_line_for_locale("XX").is_none());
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
                taken_at: format!("{d}T08:00:00Z"),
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
        r.external_id = Some(format!("x-{kind}"));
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
        xh_health::health::kind_from_external("huawei", "STRESS"),
        Some(HealthKind::Stress)
    );
    assert_eq!(
        xh_health::health::kind_from_external("apple", "HKCategoryTypeIdentifierStateOfMind"),
        Some(HealthKind::StateOfMind)
    );
    assert_eq!(
        xh_health::health::kind_from_external("health_connect", "BasalBodyTemperatureRecord"),
        Some(HealthKind::BasalBodyTemperature)
    );
    let b = smp(
        HealthKind::BasalBodyTemperature,
        "2026-12-30T06:00:00Z",
        98.6,
        "degF",
    );
    assert!((b.value - 37.0).abs() < 0.01);
    assert_eq!(
        smp(HealthKind::Stress, "2026-12-30T06:00:00Z", 50.0, "score").value,
        50.0
    );
    assert_eq!(xh_health::health::all_kinds().len(), 83);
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
            v.push(smp(kind, &format!("{d}T06:00:00Z"), base, &unit));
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
            &format!("{d}T06:00:00Z"),
            50.0,
            "ms",
        ));
        v.push(smp(
            HealthKind::HrvRmssd,
            &format!("{d}T06:00:00Z"),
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
            &format!("{d}T23:00:00Z"),
            &format!("{next}T07:00:00Z"),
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
            &format!("{d}T04:00:00Z"),
            &format!("{next}T12:00:00Z"),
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
            "{dist}m got {got} expect {expect_min}"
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
            samples.push(bp(&format!("{d}{ts}"), 140.0, 90.0));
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
