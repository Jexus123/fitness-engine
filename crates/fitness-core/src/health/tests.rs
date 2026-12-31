use super::*;
use HealthKind::*;

fn smp(kind: HealthKind, start: &str, value: f64, unit: &str) -> HealthSample {
    HealthSample {
        id: String::new(),
        kind,
        start_at: start.to_string(),
        end_at: None,
        value,
        value2: None,
        unit: unit.to_string(),
        source: "test".to_string(),
        external_id: None,
        note: String::new(),
    }
}

#[test]
fn kind_mappings_apple_healthconnect_huawei() {
    assert_eq!(
        kind_from_external("apple", "HKQuantityTypeIdentifierStepCount"),
        Some(Steps)
    );
    assert_eq!(kind_from_external("apple", "StepCount"), Some(Steps));
    assert_eq!(
        kind_from_external("apple", "HKQuantityTypeIdentifierOxygenSaturation"),
        Some(OxygenSaturation)
    );
    assert_eq!(
        kind_from_external("health_connect", "StepsRecord"),
        Some(Steps)
    );
    assert_eq!(
        kind_from_external("health_connect", "HeartRateVariabilityRmssdRecord"),
        Some(HrvRmssd)
    );
    assert_eq!(
        kind_from_external("huawei", "com.huawei.continuous.steps.delta"),
        Some(Steps)
    );
    assert_eq!(
        kind_from_external("huawei", "BLOOD_PRESSURE"),
        Some(BloodPressure)
    );
    assert_eq!(
        kind_from_external("apple", "HKQuantityTypeIdentifierNoSuchThing"),
        None
    );
    assert_eq!(
        HealthKind::from_canonical("heart_rate_bpm"),
        Some(HeartRate)
    );
    assert_eq!(
        HealthKind::from_canonical("blood_pressure_mmhg"),
        Some(BloodPressure)
    );
    assert_eq!(HealthKind::from_canonical("body_mass_kg"), Some(BodyMass));
}

#[test]
fn unit_conversions() {
    let d = validate_sample(smp(Distance, "2026-12-30T08:00:00Z", 1.0, "mi")).unwrap();
    assert!((d.value - 1609.344).abs() < 0.001 && d.unit == "m");
    let w = validate_sample(smp(BodyMass, "2026-12-30T08:00:00Z", 154.0, "lb")).unwrap();
    assert!((w.value - 69.853).abs() < 0.01, "{}", w.value);
    let g = validate_sample(smp(BloodGlucose, "2026-12-30T08:00:00Z", 90.0, "mg/dL")).unwrap();
    assert!((g.value - 5.0).abs() < 0.01, "{}", g.value);
    let t =
        validate_sample(smp(BodyTemperature, "2026-12-30T08:00:00Z", 98.6, "degF")).unwrap();
    assert!((t.value - 37.0).abs() < 0.01, "{}", t.value);
    let o = validate_sample(smp(OxygenSaturation, "2026-12-30T08:00:00Z", 0.97, "%")).unwrap();
    assert!((o.value - 97.0).abs() < 0.01, "{}", o.value);
    let mut bp = smp(BloodPressure, "2026-12-30T08:00:00Z", 16.0, "kPa");
    bp.value2 = Some(10.7);
    let bp = validate_sample(bp).unwrap();
    assert!(
        (bp.value - 120.0).abs() < 0.1 && (bp.value2.unwrap() - 80.3).abs() < 0.1,
        "{:?}",
        bp
    );
    let e = validate_sample(smp(ActiveEnergy, "2026-12-30T08:00:00Z", 418.4, "kJ")).unwrap();
    assert!((e.value - 100.0).abs() < 0.01, "{}", e.value);
    assert!(validate_sample(smp(Distance, "2026-12-30T08:00:00Z", 1.0, "furlongs")).is_err());
}

#[test]
fn validation_rejects_out_of_range() {
    assert!(
        validate_sample(smp(HeartRate, "2026-12-30T08:00:00Z", 999.0, "count/min")).is_err()
    );
    assert!(
        validate_sample(smp(OxygenSaturation, "2026-12-30T08:00:00Z", 140.0, "%")).is_err()
    );
    assert!(validate_sample(smp(Steps, "not-a-date", 100.0, "count")).is_err());
    assert!(validate_sample(smp(Steps, "2026-12-30T08:00:00Z", -5.0, "count")).is_err());
    let mut bp = smp(BloodPressure, "2026-12-30T08:00:00Z", 80.0, "mmHg");
    assert!(validate_sample(bp.clone()).is_err()); // missing diastolic
    bp.value2 = Some(120.0);
    assert!(validate_sample(bp).is_err()); // systolic < diastolic
}

#[test]
fn summarize_and_daily() {
    let samples = vec![
        validate_sample(smp(Steps, "2026-12-30T08:00:00Z", 1000.0, "count")).unwrap(),
        validate_sample(smp(Steps, "2026-12-30T12:00:00Z", 2500.0, "count")).unwrap(),
        validate_sample(smp(HeartRate, "2026-12-30T08:00:00Z", 60.0, "count/min")).unwrap(),
        validate_sample(smp(HeartRate, "2026-12-30T12:00:00Z", 120.0, "count/min")).unwrap(),
    ];
    let s = summarize_kind(&samples, Steps);
    assert_eq!(s.count, 2);
    assert_eq!(s.sum, Some(3500.0));
    assert_eq!(s.latest_value, Some(2500.0));
    let day = day_summary(&samples, &[], &[], "2026-12-30");
    assert_eq!(day.steps, Some(3500.0));
    assert_eq!(day.heart_rate_avg_bpm, Some(90.0));
    assert_eq!(
        daily_series(&samples, Steps),
        vec![("2026-12-30".to_string(), 3500.0)]
    );
    assert_eq!(
        daily_series(&samples, HeartRate),
        vec![("2026-12-30".to_string(), 90.0)]
    );
}

#[test]
fn trend_windows() {
    let mut samples = Vec::new();
    // 500 days back: daily steps 100 in prior window, 150 in recent 90.
    for n in 0..500 {
        let date = add_days("2026-12-30", -(n as i64)).unwrap();
        let v = if n < 90 { 150.0 } else { 100.0 };
        samples.push(
            validate_sample(smp(Steps, &format!("{}T08:00:00Z", date), v, "count")).unwrap(),
        );
    }
    let t = trend_for_kind(&samples, Steps, Some("2026-12-30"));
    assert_eq!(t.recent_days, 90);
    assert_eq!(t.recent_avg, Some(150.0));
    assert_eq!(t.prior_avg, Some(100.0));
    assert!((t.pct_change.unwrap() - 50.0).abs() < 0.001);
    assert!(t.available);
}

#[test]
fn sleep_totals_and_efficiency() {
    let s = SleepSession {
        id: String::new(),
        start_at: "2026-12-29T23:00:00Z".to_string(),
        end_at: "2026-12-30T07:00:00Z".to_string(),
        stages: vec![
            SleepStage {
                stage: SleepStageKind::InBed,
                start_at: "2026-12-29T23:00:00Z".into(),
                end_at: "2026-12-30T07:00:00Z".into(),
            },
            SleepStage {
                stage: SleepStageKind::Core,
                start_at: "2026-12-29T23:10:00Z".into(),
                end_at: "2026-12-30T03:10:00Z".into(),
            },
            SleepStage {
                stage: SleepStageKind::Deep,
                start_at: "2026-12-30T03:10:00Z".into(),
                end_at: "2026-12-30T05:10:00Z".into(),
            },
            SleepStage {
                stage: SleepStageKind::Rem,
                start_at: "2026-12-30T05:10:00Z".into(),
                end_at: "2026-12-30T06:10:00Z".into(),
            },
            SleepStage {
                stage: SleepStageKind::Awake,
                start_at: "2026-12-30T06:10:00Z".into(),
                end_at: "2026-12-30T06:30:00Z".into(),
            },
        ],
        source: "watch".to_string(),
        is_nap: false,
        external_id: None,
        note: String::new(),
    };
    assert_eq!(s.asleep_minutes(), 420.0);
    assert_eq!(s.deep_minutes(), 120.0);
    assert_eq!(s.rem_minutes(), 60.0);
    assert!((s.efficiency().unwrap() - 0.875).abs() < 0.001);
    assert!(validate_sleep_session(s.clone()).is_ok());
    let bad = SleepSession {
        end_at: "2026-12-29T22:00:00Z".into(),
        ..s
    };
    assert!(validate_sleep_session(bad).is_err());
}

#[test]
fn range_flags_detects_reference_ranges() {
    let samples = vec![
        validate_sample(smp(OxygenSaturation, "2026-12-30T08:00:00Z", 88.0, "%")).unwrap(),
        validate_sample(smp(BodyTemperature, "2026-12-30T08:00:00Z", 38.4, "degC")).unwrap(),
        validate_sample(smp(HeartRate, "2026-12-30T08:00:00Z", 72.0, "count/min")).unwrap(),
    ];
    let flags = range_flags(&samples, &[]);
    let labels: Vec<&str> = flags.iter().map(|f| f.label.as_str()).collect();
    assert!(labels.contains(&"spo2_low"), "{:?}", labels);
    assert!(labels.contains(&"temperature_fever_range"), "{:?}", labels);
    assert!(!labels.iter().any(|l| l.contains("heart_rate")));
}

#[test]
fn characteristics_validation() {
    let c = HealthCharacteristics {
        date_of_birth: Some("2002-09-24".into()),
        biological_sex: Some("Male".into()),
        blood_type: Some("o+".into()),
        wheelchair_use: Some(false),
        activity_move_mode: Some("active energy".into()),
        note: String::new(),
    };
    let c = validate_characteristics(c).unwrap();
    assert_eq!(c.blood_type.as_deref(), Some("O+"));
    assert_eq!(c.biological_sex.as_deref(), Some("male"));
    let bad = HealthCharacteristics {
        blood_type: Some("Z+".into()),
        ..Default::default()
    };
    assert!(validate_characteristics(bad).is_err());
}

#[test]
fn apple_xml_parse_fixture() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<HealthData locale="en_US">
<Record type="HKQuantityTypeIdentifierStepCount" sourceName="iPhone" sourceVersion="17" unit="count" creationDate="2026-12-30 09:00:00 +0100" startDate="2026-12-30 08:00:00 +0100" endDate="2026-12-30 08:05:00 +0100" value="500"/>
<Record type="HKQuantityTypeIdentifierHeartRate" sourceName="Watch" unit="count/min" creationDate="2026-12-30 09:00:00 +0100" startDate="2026-12-30 08:10:00 +0100" endDate="2026-12-30 08:10:00 +0100" value="72"/>
<Record type="HKQuantityTypeIdentifierOxygenSaturation" sourceName="Watch" unit="%" creationDate="2026-12-30 09:00:00 +0100" startDate="2026-12-30 08:20:00 +0100" endDate="2026-12-30 08:20:00 +0100" value="0.97"/>
<Correlation type="HKCorrelationTypeIdentifierBloodPressure" sourceName="Watch" startDate="2026-12-30 08:30:00 +0100" endDate="2026-12-30 08:30:00 +0100">
<Record type="HKQuantityTypeIdentifierBloodPressureSystolic" sourceName="Watch" unit="mmHg" startDate="2026-12-30 08:30:00 +0100" endDate="2026-12-30 08:30:00 +0100" value="118"/>
<Record type="HKQuantityTypeIdentifierBloodPressureDiastolic" sourceName="Watch" unit="mmHg" startDate="2026-12-30 08:30:00 +0100" endDate="2026-12-30 08:30:00 +0100" value="76"/>
</Correlation>
<Record type="HKCategoryTypeIdentifierSleepAnalysis" sourceName="Watch" startDate="2026-12-29 23:05:00 +0100" endDate="2026-12-30 03:05:00 +0100" value="HKCategoryValueSleepAnalysisAsleepCore"/>
<Record type="HKCategoryTypeIdentifierSleepAnalysis" sourceName="Watch" startDate="2026-12-30 03:05:00 +0100" endDate="2026-12-30 05:05:00 +0100" value="HKCategoryValueSleepAnalysisAsleepDeep"/>
<Record type="HKCategoryTypeIdentifierSleepAnalysis" sourceName="Watch" startDate="2026-12-30 05:05:00 +0100" endDate="2026-12-30 07:00:00 +0100" value="HKCategoryValueSleepAnalysisAsleepREM"/>
<Record type="HKQuantityTypeIdentifierMadeUpThing" sourceName="X" unit="count" startDate="2026-12-30 08:00:00 +0100" endDate="2026-12-30 08:00:00 +0100" value="3"/>
<Workout workoutActivityType="HKWorkoutActivityTypeRunning" duration="30" durationUnit="min" totalDistance="5" totalDistanceUnit="km" totalEnergyBurned="300" totalEnergyBurnedUnit="kcal" sourceName="Watch" creationDate="2026-12-30 09:00:00 +0100" startDate="2026-12-30 08:00:00 +0100" endDate="2026-12-30 08:30:00 +0100">
<WorkoutStatistics type="HKQuantityTypeIdentifierHeartRate" unit="count/min" startDate="2026-12-30 08:00:00 +0100" endDate="2026-12-30 08:30:00 +0100" average="150" minimum="120" maximum="172" sum="0"/>
</Workout>
<ActivitySummary dateComponents="2026-12-30" activeEnergyBurned="450" activeEnergyBurnedGoal="600" activeEnergyBurnedUnit="kcal" appleExerciseTime="38" appleExerciseTimeGoal="30" appleStandHours="9" appleStandHoursGoal="12"/>
</HealthData>"#;
    let parsed = parse_apple_health_xml(xml);
    // steps, heart rate, spo2(fraction->97), blood pressure pair = 4 samples
    assert_eq!(
        parsed.samples.len(),
        4,
        "{:?}",
        parsed.samples.iter().map(|s| s.kind).collect::<Vec<_>>()
    );
    let spo2 = parsed
        .samples
        .iter()
        .find(|s| s.kind == OxygenSaturation)
        .unwrap();
    assert!((spo2.value - 97.0).abs() < 0.01, "{}", spo2.value);
    let bp = parsed
        .samples
        .iter()
        .find(|s| s.kind == BloodPressure)
        .unwrap();
    assert_eq!((bp.value, bp.value2), (118.0, Some(76.0)));
    assert_eq!(parsed.sleep_sessions.len(), 1);
    assert_eq!(parsed.sleep_sessions[0].asleep_minutes(), 475.0);
    assert_eq!(parsed.workouts.len(), 1);
    let w = &parsed.workouts[0];
    assert_eq!(w.activity_type, "running");
    assert_eq!(w.distance_m, Some(5000.0));
    assert_eq!(w.avg_heart_rate_bpm, Some(150.0));
    assert_eq!(w.max_heart_rate_bpm, Some(172.0));
    assert_eq!(parsed.activity_summaries.len(), 1);
    assert_eq!(parsed.activity_summaries[0].move_kcal, 450.0);
    assert_eq!(parsed.activity_summaries[0].exercise_min, 38.0);
    assert_eq!(parsed.activity_summaries[0].stand_hours, 9.0);
    assert_eq!(
        parsed
            .skipped_types
            .get("HKQuantityTypeIdentifierMadeUpThing"),
        Some(&1)
    );
    // Deterministic dedup: parsing again yields identical external ids.
    let again = parse_apple_health_xml(xml);
    let ids_a: Vec<_> = parsed
        .samples
        .iter()
        .filter_map(|s| s.external_id.clone())
        .collect();
    let ids_b: Vec<_> = again
        .samples
        .iter()
        .filter_map(|s| s.external_id.clone())
        .collect();
    assert_eq!(ids_a, ids_b);
}

#[test]
fn apple_dates_and_workout_names() {
    assert_eq!(
        apple_date_to_iso("2026-08-04 08:12:31 -0400"),
        "2026-08-04T08:12:31-04:00"
    );
    assert_eq!(canonical_activity_type("HKWorkoutActivityTypeYoga"), "yoga");
    assert_eq!(
        canonical_activity_type("traditionalStrengthTraining"),
        "traditional_strength_training"
    );
}
