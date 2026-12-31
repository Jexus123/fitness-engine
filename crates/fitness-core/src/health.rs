//! Unified health domain (v0.4): one canonical per-profile health record
//! model covering the data types Apple HealthKit, Android Health Connect
//! and Huawei Health Service Kit / OpenHarmony expose — activity intervals
//! (steps, distance, energy, exercise/stand time, flights), vitals (heart
//! rate, resting HR, HRV, respiratory rate, SpO2, blood pressure, blood
//! glucose, body/skin temperature), body measures, fitness measures
//! (VO2 max, walking/running/cycling metrics), sleep sessions with stages,
//! health workouts, mindful minutes, nutrition/hydration, hearing exposure
//! and menstrual-cycle records.
//!
//! The JSON shape of HealthSample / SleepSession / HealthWorkout /
//! HealthCharacteristics is the ingestion contract for future native shells:
//! iOS maps HealthKit samples, Android maps Health Connect records and
//! OpenHarmony maps Health Service Kit data onto these types through
//! `kind_from_external` plus the unit conversion in `validate_sample`.
//!
//! Only records actually measured/logged/imported are stored and computed
//! over. No sensor data is synthesised here and no live-sensor claim is
//! made; live capture belongs to the native shells.

use crate::auth::sha256_hex;
use crate::model::{date_to_day_number, day_number_to_date};
use crate::rings::DayActivity;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

// ---------------- timestamps ----------------

/// Parse "YYYY-MM-DD[T ]HH:MM:SS" with optional Z or ±HH:MM / ±HHMM offset
/// into epoch seconds (a missing offset is treated as the naive clock).
pub fn parse_timestamp(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.len() < 19 {
        return None;
    }
    let date = &s[..10];
    let day = date_to_day_number(date)?;
    let time = &s[11..19];
    let (hh, mm, ss): (i64, i64, i64) = (
        time.get(0..2)?.parse().ok()?,
        time.get(3..5)?.parse().ok()?,
        time.get(6..8)?.parse().ok()?,
    );
    if !(0..=23).contains(&hh) || !(0..=59).contains(&mm) || !(0..=59).contains(&ss) {
        return None;
    }
    let mut epoch = day * 86400 + hh * 3600 + mm * 60 + ss;
    let rest = s[19..].trim();
    if rest.starts_with('+') || rest.starts_with('-') {
        let sign: i64 = if rest.starts_with('-') { -1 } else { 1 };
        let digits: String = rest[1..].chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.len() >= 4 {
            let oh: i64 = digits[..2].parse().ok()?;
            let om: i64 = digits[2..4].parse().ok()?;
            epoch -= sign * (oh * 3600 + om * 60);
        }
    }
    Some(epoch)
}

/// Local calendar date (YYYY-MM-DD) of a timestamp: the date as written,
/// in the timestamp's own offset — how HealthKit/Health Connect day
/// bucketing works.
pub fn timestamp_date(s: &str) -> Option<String> {
    let d = s.trim().get(..10)?;
    date_to_day_number(d)?;
    Some(d.to_string())
}

fn valid_timestamp(s: &str) -> bool {
    parse_timestamp(s).is_some()
}

// ---------------- kinds ----------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Aggregation {
    /// Interval quantities: daily totals sum the samples (steps, energy…).
    Sum,
    /// Instant readings: daily value is the mean of the samples.
    Average,
    /// Sparse readings whose latest value matters (height, VO2 max…).
    Latest,
    /// Paired readings (blood pressure): daily value is the mean pair.
    Pair,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HealthKind {
    // Activity intervals
    Steps,
    Distance,
    ActiveEnergy,
    BasalEnergy,
    TotalEnergy,
    ExerciseTime,
    StandTime,
    FlightsClimbed,
    PushCount,
    ElevationGained,
    // Vitals
    HeartRate,
    RestingHeartRate,
    HrvSdnn,
    HrvRmssd,
    HeartRateRecoveryOneMinute,
    RespiratoryRate,
    OxygenSaturation,
    BloodPressure,
    BloodGlucose,
    BodyTemperature,
    SkinTemperature,
    SleepingWristTemperature,
    AtrialFibrillationBurden,
    // Body measures
    BodyMass,
    Height,
    BodyMassIndex,
    BodyFatPercent,
    LeanBodyMass,
    BodyWaterMass,
    BoneMass,
    WaistCircumference,
    // Fitness / mobility
    Vo2Max,
    WalkingSpeed,
    WalkingStepLength,
    WalkingAsymmetryPercent,
    WalkingDoubleSupportPercent,
    WalkingSteadiness,
    SixMinuteWalkDistance,
    StairAscentSpeed,
    StairDescentSpeed,
    RunningSpeed,
    RunningPower,
    RunningCadence,
    RunningStrideLength,
    RunningGroundContactTime,
    RunningVerticalOscillation,
    CyclingPower,
    CyclingCadence,
    CyclingSpeed,
    CyclingFunctionalThresholdPower,
    Power,
    Speed,
    SwimmingStrokeCount,
    // Sessions-as-samples & other
    MindfulMinutes,
    Hydration,
    EnvironmentalAudioExposure,
    HeadphoneAudioExposure,
    Electrocardiogram,
    // Nutrition (canonical units in kind_info)
    DietaryEnergy,
    DietaryProtein,
    DietaryCarbohydrates,
    DietaryFat,
    DietaryFiber,
    DietarySugar,
    DietarySodium,
    DietaryCaffeine,
    DietaryCalcium,
    DietaryIron,
    DietaryPotassium,
    DietaryVitaminC,
    // Cycle records (codes)
    MenstruationFlow,
    OvulationTest,
    // v0.8 logged domains: stress/mood, expanded cycle
    Stress,
    StateOfMind,
    BasalBodyTemperature,
    CervicalMucus,
    SexualActivity,
    Contraception,
    PregnancyTest,
    ProgesteroneTest,
    Lactation,
    Perimenopause,
    Menopause,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct KindInfo {
    pub kind: HealthKind,
    pub name: String,
    pub unit: String,
    pub aggregation: Aggregation,
    /// Apple HealthKit identifier, when one exists.
    pub apple: Option<String>,
    /// Android Health Connect record name, when one exists.
    pub health_connect: Option<String>,
    /// Huawei Health Service Kit data-type constant, when one exists.
    pub huawei: Option<String>,
    pub min: f64,
    pub max: f64,
}

fn ki(
    kind: HealthKind,
    name: &str,
    unit: &str,
    agg: Aggregation,
    apple: Option<&str>,
    hc: Option<&str>,
    hw: Option<&str>,
    min: f64,
    max: f64,
) -> KindInfo {
    KindInfo {
        kind,
        name: name.to_string(),
        unit: unit.to_string(),
        aggregation: agg,
        apple: apple.map(|s| s.to_string()),
        health_connect: hc.map(|s| s.to_string()),
        huawei: hw.map(|s| s.to_string()),
        min,
        max,
    }
}

impl HealthKind {
    pub fn as_str(&self) -> &'static str {
        use HealthKind::*;
        match self {
            Steps => "steps",
            Distance => "distance_m",
            ActiveEnergy => "active_energy_kcal",
            BasalEnergy => "basal_energy_kcal",
            TotalEnergy => "total_energy_kcal",
            ExerciseTime => "exercise_time_min",
            StandTime => "stand_time_min",
            FlightsClimbed => "flights_climbed",
            PushCount => "push_count",
            ElevationGained => "elevation_gained_m",
            HeartRate => "heart_rate_bpm",
            RestingHeartRate => "resting_heart_rate_bpm",
            HrvSdnn => "hrv_sdnn_ms",
            HrvRmssd => "hrv_rmssd_ms",
            HeartRateRecoveryOneMinute => "heart_rate_recovery_1min_bpm",
            RespiratoryRate => "respiratory_rate_per_min",
            OxygenSaturation => "spo2_percent",
            BloodPressure => "blood_pressure_mmhg",
            BloodGlucose => "blood_glucose_mmol_l",
            BodyTemperature => "body_temperature_c",
            SkinTemperature => "skin_temperature_c",
            SleepingWristTemperature => "sleeping_wrist_temperature_dev_c",
            AtrialFibrillationBurden => "afib_burden_percent",
            BodyMass => "body_mass_kg",
            Height => "height_m",
            BodyMassIndex => "bmi",
            BodyFatPercent => "body_fat_percent",
            LeanBodyMass => "lean_body_mass_kg",
            BodyWaterMass => "body_water_mass_kg",
            BoneMass => "bone_mass_kg",
            WaistCircumference => "waist_circumference_m",
            Vo2Max => "vo2_max_ml_kg_min",
            WalkingSpeed => "walking_speed_m_s",
            WalkingStepLength => "walking_step_length_m",
            WalkingAsymmetryPercent => "walking_asymmetry_percent",
            WalkingDoubleSupportPercent => "walking_double_support_percent",
            WalkingSteadiness => "walking_steadiness",
            SixMinuteWalkDistance => "six_minute_walk_m",
            StairAscentSpeed => "stair_ascent_speed_m_s",
            StairDescentSpeed => "stair_descent_speed_m_s",
            RunningSpeed => "running_speed_m_s",
            RunningPower => "running_power_w",
            RunningCadence => "running_cadence_spm",
            RunningStrideLength => "running_stride_length_m",
            RunningGroundContactTime => "running_ground_contact_s",
            RunningVerticalOscillation => "running_vertical_oscillation_m",
            CyclingPower => "cycling_power_w",
            CyclingCadence => "cycling_cadence_rpm",
            CyclingSpeed => "cycling_speed_m_s",
            CyclingFunctionalThresholdPower => "cycling_ftp_w",
            Power => "power_w",
            Speed => "speed_m_s",
            SwimmingStrokeCount => "swimming_stroke_count",
            MindfulMinutes => "mindful_minutes",
            Hydration => "hydration_ml",
            EnvironmentalAudioExposure => "environmental_audio_exposure_db",
            HeadphoneAudioExposure => "headphone_audio_exposure_db",
            Electrocardiogram => "ecg_avg_heart_rate_bpm",
            DietaryEnergy => "dietary_energy_kcal",
            DietaryProtein => "dietary_protein_g",
            DietaryCarbohydrates => "dietary_carbohydrates_g",
            DietaryFat => "dietary_fat_g",
            DietaryFiber => "dietary_fiber_g",
            DietarySugar => "dietary_sugar_g",
            DietarySodium => "dietary_sodium_mg",
            DietaryCaffeine => "dietary_caffeine_mg",
            DietaryCalcium => "dietary_calcium_mg",
            DietaryIron => "dietary_iron_mg",
            DietaryPotassium => "dietary_potassium_mg",
            DietaryVitaminC => "dietary_vitamin_c_mg",
            MenstruationFlow => "menstruation_flow",
            OvulationTest => "ovulation_test",
            Stress => "stress_score",
            StateOfMind => "state_of_mind_valence",
            BasalBodyTemperature => "basal_body_temperature_c",
            CervicalMucus => "cervical_mucus",
            SexualActivity => "sexual_activity",
            Contraception => "contraception",
            PregnancyTest => "pregnancy_test",
            ProgesteroneTest => "progesterone_test",
            Lactation => "lactation",
            Perimenopause => "perimenopause",
            Menopause => "menopause",
        }
    }

    pub fn from_canonical(s: &str) -> Option<HealthKind> {
        all_kinds()
            .into_iter()
            .find(|k| k.as_str() == s.trim().to_lowercase().replace(' ', "_"))
    }

    pub fn info(&self) -> KindInfo {
        use Aggregation::*;
        use HealthKind::*;
        match self {
            Steps => ki(
                *self,
                "Steps",
                "count",
                Sum,
                Some("HKQuantityTypeIdentifierStepCount"),
                Some("StepsRecord"),
                Some("com.huawei.continuous.steps.delta"),
                0.0,
                1_000_000.0,
            ),
            Distance => ki(
                *self,
                "Distance",
                "m",
                Sum,
                Some("HKQuantityTypeIdentifierDistanceWalkingRunning"),
                Some("DistanceRecord"),
                None,
                0.0,
                1_000_000.0,
            ),
            ActiveEnergy => ki(
                *self,
                "Active energy",
                "kcal",
                Sum,
                Some("HKQuantityTypeIdentifierActiveEnergyBurned"),
                Some("ActiveCaloriesBurnedRecord"),
                Some("com.huawei.continuous.calories.expend"),
                0.0,
                100_000.0,
            ),
            BasalEnergy => ki(
                *self,
                "Basal energy",
                "kcal",
                Sum,
                Some("HKQuantityTypeIdentifierBasalEnergyBurned"),
                Some("BasalMetabolicRateRecord"),
                None,
                0.0,
                100_000.0,
            ),
            TotalEnergy => ki(
                *self,
                "Total energy",
                "kcal",
                Sum,
                None,
                Some("TotalCaloriesBurnedRecord"),
                None,
                0.0,
                100_000.0,
            ),
            ExerciseTime => ki(
                *self,
                "Exercise time",
                "min",
                Sum,
                Some("HKQuantityTypeIdentifierAppleExerciseTime"),
                None,
                None,
                0.0,
                14400.0,
            ),
            StandTime => ki(
                *self,
                "Stand time",
                "min",
                Sum,
                Some("HKQuantityTypeIdentifierAppleStandTime"),
                None,
                Some("com.huawei.continuous.activity.fragment"),
                0.0,
                14400.0,
            ),
            FlightsClimbed => ki(
                *self,
                "Flights climbed",
                "count",
                Sum,
                Some("HKQuantityTypeIdentifierFlightsClimbed"),
                Some("FloorsClimbedRecord"),
                None,
                0.0,
                100_000.0,
            ),
            PushCount => ki(
                *self,
                "Wheelchair pushes",
                "count",
                Sum,
                Some("HKQuantityTypeIdentifierPushCount"),
                Some("WheelchairPushesRecord"),
                None,
                0.0,
                1_000_000.0,
            ),
            ElevationGained => ki(
                *self,
                "Elevation gained",
                "m",
                Sum,
                None,
                Some("ElevationGainedRecord"),
                None,
                0.0,
                1_000_000.0,
            ),
            HeartRate => ki(
                *self,
                "Heart rate",
                "count/min",
                Average,
                Some("HKQuantityTypeIdentifierHeartRate"),
                Some("HeartRateRecord"),
                Some("com.huawei.instantaneous.heart_rate"),
                20.0,
                250.0,
            ),
            RestingHeartRate => ki(
                *self,
                "Resting heart rate",
                "count/min",
                Latest,
                Some("HKQuantityTypeIdentifierRestingHeartRate"),
                Some("RestingHeartRateRecord"),
                Some("RESTING_HEART_RATE"),
                20.0,
                200.0,
            ),
            HrvSdnn => ki(
                *self,
                "HRV (SDNN)",
                "ms",
                Average,
                Some("HKQuantityTypeIdentifierHeartRateVariabilitySDNN"),
                None,
                Some("HEART_RATE_VARIABILITY"),
                0.0,
                1000.0,
            ),
            HrvRmssd => ki(
                *self,
                "HRV (RMSSD)",
                "ms",
                Average,
                None,
                Some("HeartRateVariabilityRmssdRecord"),
                Some("HEART_RATE_VARIABILITY"),
                0.0,
                1000.0,
            ),
            HeartRateRecoveryOneMinute => ki(
                *self,
                "Heart-rate recovery (1 min)",
                "count/min",
                Average,
                Some("HKQuantityTypeIdentifierHeartRateRecoveryOneMinute"),
                None,
                None,
                0.0,
                100.0,
            ),
            RespiratoryRate => ki(
                *self,
                "Respiratory rate",
                "breaths/min",
                Average,
                Some("HKQuantityTypeIdentifierRespiratoryRate"),
                Some("RespiratoryRateRecord"),
                None,
                1.0,
                80.0,
            ),
            OxygenSaturation => ki(
                *self,
                "Blood oxygen saturation",
                "%",
                Average,
                Some("HKQuantityTypeIdentifierOxygenSaturation"),
                Some("OxygenSaturationRecord"),
                Some("BLOOD_OXYGEN_SATURATION"),
                50.0,
                100.0,
            ),
            BloodPressure => ki(
                *self,
                "Blood pressure",
                "mmHg",
                Pair,
                Some("HKCorrelationTypeIdentifierBloodPressure"),
                Some("BloodPressureRecord"),
                Some("BLOOD_PRESSURE"),
                20.0,
                300.0,
            ),
            BloodGlucose => ki(
                *self,
                "Blood glucose",
                "mmol/L",
                Average,
                Some("HKQuantityTypeIdentifierBloodGlucose"),
                Some("BloodGlucoseRecord"),
                Some("com.huawei.instantaneous.blood_glucose"),
                0.5,
                50.0,
            ),
            BodyTemperature => ki(
                *self,
                "Body temperature",
                "degC",
                Average,
                Some("HKQuantityTypeIdentifierBodyTemperature"),
                Some("BodyTemperatureRecord"),
                Some("BODY_TEMPERATURE"),
                30.0,
                45.0,
            ),
            SkinTemperature => ki(
                *self,
                "Skin temperature",
                "degC",
                Average,
                None,
                Some("SkinTemperatureRecord"),
                Some("SKIN_TEMPERATURE"),
                20.0,
                45.0,
            ),
            SleepingWristTemperature => ki(
                *self,
                "Sleeping wrist temperature deviation",
                "degC",
                Average,
                Some("HKQuantityTypeIdentifierAppleSleepingWristTemperature"),
                None,
                None,
                -5.0,
                5.0,
            ),
            AtrialFibrillationBurden => ki(
                *self,
                "AFib burden",
                "%",
                Average,
                Some("HKQuantityTypeIdentifierAtrialFibrillationBurden"),
                None,
                None,
                0.0,
                100.0,
            ),
            BodyMass => ki(
                *self,
                "Body mass",
                "kg",
                Latest,
                Some("HKQuantityTypeIdentifierBodyMass"),
                Some("WeightRecord"),
                Some("com.huawei.instantaneous.body_weight"),
                1.0,
                500.0,
            ),
            Height => ki(
                *self,
                "Height",
                "m",
                Latest,
                Some("HKQuantityTypeIdentifierHeight"),
                Some("HeightRecord"),
                Some("HEIGHT"),
                0.2,
                3.0,
            ),
            BodyMassIndex => ki(
                *self,
                "Body mass index",
                "kg/m2",
                Latest,
                Some("HKQuantityTypeIdentifierBodyMassIndex"),
                None,
                None,
                5.0,
                100.0,
            ),
            BodyFatPercent => ki(
                *self,
                "Body fat",
                "%",
                Latest,
                Some("HKQuantityTypeIdentifierBodyFatPercentage"),
                Some("BodyFatRecord"),
                None,
                0.0,
                75.0,
            ),
            LeanBodyMass => ki(
                *self,
                "Lean body mass",
                "kg",
                Latest,
                Some("HKQuantityTypeIdentifierLeanBodyMass"),
                Some("LeanBodyMassRecord"),
                None,
                1.0,
                500.0,
            ),
            BodyWaterMass => ki(
                *self,
                "Body water mass",
                "kg",
                Latest,
                None,
                Some("BodyWaterMassRecord"),
                None,
                1.0,
                500.0,
            ),
            BoneMass => ki(
                *self,
                "Bone mass",
                "kg",
                Latest,
                None,
                Some("BoneMassRecord"),
                None,
                0.1,
                50.0,
            ),
            WaistCircumference => ki(
                *self,
                "Waist circumference",
                "m",
                Latest,
                Some("HKQuantityTypeIdentifierWaistCircumference"),
                None,
                None,
                0.2,
                3.0,
            ),
            Vo2Max => ki(
                *self,
                "VO2 max",
                "mL/(kg*min)",
                Latest,
                Some("HKQuantityTypeIdentifierVO2Max"),
                Some("Vo2MaxRecord"),
                None,
                5.0,
                100.0,
            ),
            WalkingSpeed => ki(
                *self,
                "Walking speed",
                "m/s",
                Average,
                Some("HKQuantityTypeIdentifierWalkingSpeed"),
                None,
                None,
                0.0,
                10.0,
            ),
            WalkingStepLength => ki(
                *self,
                "Walking step length",
                "m",
                Average,
                Some("HKQuantityTypeIdentifierWalkingStepLength"),
                None,
                None,
                0.0,
                3.0,
            ),
            WalkingAsymmetryPercent => ki(
                *self,
                "Walking asymmetry",
                "%",
                Average,
                Some("HKQuantityTypeIdentifierWalkingAsymmetryPercentage"),
                None,
                None,
                0.0,
                100.0,
            ),
            WalkingDoubleSupportPercent => ki(
                *self,
                "Walking double support",
                "%",
                Average,
                Some("HKQuantityTypeIdentifierWalkingDoubleSupportPercentage"),
                None,
                None,
                0.0,
                100.0,
            ),
            WalkingSteadiness => ki(
                *self,
                "Walking steadiness",
                "1",
                Average,
                Some("HKQuantityTypeIdentifierAppleWalkingSteadiness"),
                None,
                None,
                0.0,
                1.0,
            ),
            SixMinuteWalkDistance => ki(
                *self,
                "Six-minute walk distance",
                "m",
                Latest,
                Some("HKQuantityTypeIdentifierSixMinuteWalkTestDistance"),
                None,
                None,
                0.0,
                2000.0,
            ),
            StairAscentSpeed => ki(
                *self,
                "Stair ascent speed",
                "m/s",
                Average,
                Some("HKQuantityTypeIdentifierStairAscentSpeed"),
                None,
                None,
                0.0,
                5.0,
            ),
            StairDescentSpeed => ki(
                *self,
                "Stair descent speed",
                "m/s",
                Average,
                Some("HKQuantityTypeIdentifierStairDescentSpeed"),
                None,
                None,
                0.0,
                5.0,
            ),
            RunningSpeed => ki(
                *self,
                "Running speed",
                "m/s",
                Average,
                Some("HKQuantityTypeIdentifierRunningSpeed"),
                Some("SpeedRecord"),
                None,
                0.0,
                15.0,
            ),
            RunningPower => ki(
                *self,
                "Running power",
                "W",
                Average,
                Some("HKQuantityTypeIdentifierRunningPower"),
                Some("PowerRecord"),
                None,
                0.0,
                2000.0,
            ),
            RunningCadence => ki(
                *self,
                "Running cadence",
                "count/min",
                Average,
                Some("HKQuantityTypeIdentifierRunningCadence"),
                None,
                None,
                0.0,
                300.0,
            ),
            RunningStrideLength => ki(
                *self,
                "Running stride length",
                "m",
                Average,
                Some("HKQuantityTypeIdentifierRunningStrideLength"),
                None,
                None,
                0.0,
                4.0,
            ),
            RunningGroundContactTime => ki(
                *self,
                "Running ground contact time",
                "s",
                Average,
                Some("HKQuantityTypeIdentifierRunningGroundContactTime"),
                None,
                None,
                0.0,
                1.0,
            ),
            RunningVerticalOscillation => ki(
                *self,
                "Running vertical oscillation",
                "m",
                Average,
                Some("HKQuantityTypeIdentifierRunningVerticalOscillation"),
                None,
                None,
                0.0,
                0.5,
            ),
            CyclingPower => ki(
                *self,
                "Cycling power",
                "W",
                Average,
                Some("HKQuantityTypeIdentifierCyclingPower"),
                Some("PowerRecord"),
                None,
                0.0,
                3000.0,
            ),
            CyclingCadence => ki(
                *self,
                "Cycling cadence",
                "rpm",
                Average,
                Some("HKQuantityTypeIdentifierCyclingCadence"),
                Some("CyclingPedalingCadenceRecord"),
                None,
                0.0,
                200.0,
            ),
            CyclingSpeed => ki(
                *self,
                "Cycling speed",
                "m/s",
                Average,
                Some("HKQuantityTypeIdentifierCyclingSpeed"),
                Some("SpeedRecord"),
                None,
                0.0,
                40.0,
            ),
            CyclingFunctionalThresholdPower => ki(
                *self,
                "Cycling FTP",
                "W",
                Latest,
                Some("HKQuantityTypeIdentifierCyclingFunctionalThresholdPower"),
                None,
                None,
                0.0,
                1000.0,
            ),
            Power => ki(
                *self,
                "Power",
                "W",
                Average,
                None,
                Some("PowerRecord"),
                None,
                0.0,
                5000.0,
            ),
            Speed => ki(
                *self,
                "Speed",
                "m/s",
                Average,
                None,
                Some("SpeedRecord"),
                None,
                0.0,
                100.0,
            ),
            SwimmingStrokeCount => ki(
                *self,
                "Swimming strokes",
                "count",
                Sum,
                Some("HKQuantityTypeIdentifierSwimmingStrokeCount"),
                None,
                None,
                0.0,
                1_000_000.0,
            ),
            MindfulMinutes => ki(
                *self,
                "Mindful minutes",
                "min",
                Sum,
                Some("HKCategoryTypeIdentifierMindfulSession"),
                Some("MindfulnessSessionRecord"),
                None,
                0.0,
                14400.0,
            ),
            Hydration => ki(
                *self,
                "Hydration",
                "mL",
                Sum,
                None,
                Some("HydrationRecord"),
                None,
                0.0,
                100_000.0,
            ),
            EnvironmentalAudioExposure => ki(
                *self,
                "Environmental audio exposure",
                "dB",
                Average,
                Some("HKQuantityTypeIdentifierEnvironmentalAudioExposure"),
                None,
                None,
                0.0,
                140.0,
            ),
            HeadphoneAudioExposure => ki(
                *self,
                "Headphone audio exposure",
                "dB",
                Average,
                Some("HKQuantityTypeIdentifierHeadphoneAudioExposure"),
                None,
                None,
                0.0,
                140.0,
            ),
            Electrocardiogram => ki(
                *self,
                "ECG average heart rate",
                "count/min",
                Latest,
                None,
                None,
                None,
                20.0,
                250.0,
            ),
            DietaryEnergy => ki(
                *self,
                "Dietary energy",
                "kcal",
                Sum,
                Some("HKQuantityTypeIdentifierDietaryEnergyConsumed"),
                Some("NutritionRecord"),
                None,
                0.0,
                100_000.0,
            ),
            DietaryProtein => ki(
                *self,
                "Protein",
                "g",
                Sum,
                Some("HKQuantityTypeIdentifierDietaryProtein"),
                Some("NutritionRecord"),
                None,
                0.0,
                2000.0,
            ),
            DietaryCarbohydrates => ki(
                *self,
                "Carbohydrates",
                "g",
                Sum,
                Some("HKQuantityTypeIdentifierDietaryCarbohydrates"),
                Some("NutritionRecord"),
                None,
                0.0,
                2000.0,
            ),
            DietaryFat => ki(
                *self,
                "Fat (total)",
                "g",
                Sum,
                Some("HKQuantityTypeIdentifierDietaryFatTotal"),
                Some("NutritionRecord"),
                None,
                0.0,
                2000.0,
            ),
            DietaryFiber => ki(
                *self,
                "Fiber",
                "g",
                Sum,
                Some("HKQuantityTypeIdentifierDietaryFiber"),
                Some("NutritionRecord"),
                None,
                0.0,
                2000.0,
            ),
            DietarySugar => ki(
                *self,
                "Sugar",
                "g",
                Sum,
                Some("HKQuantityTypeIdentifierDietarySugar"),
                Some("NutritionRecord"),
                None,
                0.0,
                2000.0,
            ),
            DietarySodium => ki(
                *self,
                "Sodium",
                "mg",
                Sum,
                Some("HKQuantityTypeIdentifierDietarySodium"),
                Some("NutritionRecord"),
                None,
                0.0,
                100_000.0,
            ),
            DietaryCaffeine => ki(
                *self,
                "Caffeine",
                "mg",
                Sum,
                Some("HKQuantityTypeIdentifierDietaryCaffeine"),
                Some("NutritionRecord"),
                None,
                0.0,
                10_000.0,
            ),
            DietaryCalcium => ki(
                *self,
                "Calcium",
                "mg",
                Sum,
                Some("HKQuantityTypeIdentifierDietaryCalcium"),
                Some("NutritionRecord"),
                None,
                0.0,
                10_000.0,
            ),
            DietaryIron => ki(
                *self,
                "Iron",
                "mg",
                Sum,
                Some("HKQuantityTypeIdentifierDietaryIron"),
                Some("NutritionRecord"),
                None,
                0.0,
                1000.0,
            ),
            DietaryPotassium => ki(
                *self,
                "Potassium",
                "mg",
                Sum,
                Some("HKQuantityTypeIdentifierDietaryPotassium"),
                Some("NutritionRecord"),
                None,
                0.0,
                100_000.0,
            ),
            DietaryVitaminC => ki(
                *self,
                "Vitamin C",
                "mg",
                Sum,
                Some("HKQuantityTypeIdentifierDietaryVitaminC"),
                Some("NutritionRecord"),
                None,
                0.0,
                10_000.0,
            ),
            MenstruationFlow => ki(
                *self,
                "Menstruation flow (1=spotting..4=heavy)",
                "code",
                Latest,
                Some("HKCategoryTypeIdentifierMenstrualFlow"),
                Some("MenstruationFlowRecord"),
                None,
                1.0,
                4.0,
            ),
            OvulationTest => ki(
                *self,
                "Ovulation test (0=negative,1=positive)",
                "code",
                Latest,
                Some("HKCategoryTypeIdentifierOvulationTestResult"),
                Some("OvulationTestRecord"),
                None,
                0.0,
                1.0,
            ),
            Stress => ki(
                *self,
                "Stress score (1-99)",
                "score",
                Average,
                None,
                None,
                Some("STRESS"),
                1.0,
                99.0,
            ),
            StateOfMind => ki(
                *self,
                "State of mind valence (-1..1; label in note)",
                "1",
                Average,
                Some("HKCategoryTypeIdentifierStateOfMind"),
                None,
                Some("EMOTION"),
                -1.0,
                1.0,
            ),
            BasalBodyTemperature => ki(
                *self,
                "Basal body temperature",
                "degC",
                Average,
                None,
                Some("BasalBodyTemperatureRecord"),
                None,
                30.0,
                45.0,
            ),
            CervicalMucus => ki(
                *self,
                "Cervical mucus (1=dry..4=clear)",
                "code",
                Latest,
                Some("HKCategoryTypeIdentifierCervicalMucusQuality"),
                Some("CervicalMucusRecord"),
                None,
                1.0,
                4.0,
            ),
            SexualActivity => ki(
                *self,
                "Sexual activity (0/1)",
                "code",
                Latest,
                Some("HKCategoryTypeIdentifierSexualActivity"),
                Some("SexualActivityRecord"),
                None,
                0.0,
                1.0,
            ),
            Contraception => ki(
                *self,
                "Contraception code",
                "code",
                Latest,
                None,
                None,
                None,
                0.0,
                10.0,
            ),
            PregnancyTest => ki(
                *self,
                "Pregnancy test (0=negative,1=positive,2=not taken)",
                "code",
                Latest,
                None,
                Some("PregnancyTestRecord"),
                None,
                0.0,
                2.0,
            ),
            ProgesteroneTest => ki(
                *self,
                "Progesterone test (0=negative,1=positive)",
                "code",
                Latest,
                None,
                None,
                None,
                0.0,
                1.0,
            ),
            Lactation => ki(
                *self,
                "Lactation (0/1)",
                "code",
                Latest,
                None,
                None,
                None,
                0.0,
                1.0,
            ),
            Perimenopause => ki(
                *self,
                "Perimenopause state (0/1)",
                "code",
                Latest,
                None,
                None,
                None,
                0.0,
                1.0,
            ),
            Menopause => ki(
                *self,
                "Menopause state (0/1)",
                "code",
                Latest,
                None,
                None,
                None,
                0.0,
                1.0,
            ),
        }
    }
}

pub fn all_kinds() -> Vec<HealthKind> {
    use HealthKind::*;
    vec![
        Steps,
        Distance,
        ActiveEnergy,
        BasalEnergy,
        TotalEnergy,
        ExerciseTime,
        StandTime,
        FlightsClimbed,
        PushCount,
        ElevationGained,
        HeartRate,
        RestingHeartRate,
        HrvSdnn,
        HrvRmssd,
        HeartRateRecoveryOneMinute,
        RespiratoryRate,
        OxygenSaturation,
        BloodPressure,
        BloodGlucose,
        BodyTemperature,
        SkinTemperature,
        SleepingWristTemperature,
        AtrialFibrillationBurden,
        BodyMass,
        Height,
        BodyMassIndex,
        BodyFatPercent,
        LeanBodyMass,
        BodyWaterMass,
        BoneMass,
        WaistCircumference,
        Vo2Max,
        WalkingSpeed,
        WalkingStepLength,
        WalkingAsymmetryPercent,
        WalkingDoubleSupportPercent,
        WalkingSteadiness,
        SixMinuteWalkDistance,
        StairAscentSpeed,
        StairDescentSpeed,
        RunningSpeed,
        RunningPower,
        RunningCadence,
        RunningStrideLength,
        RunningGroundContactTime,
        RunningVerticalOscillation,
        CyclingPower,
        CyclingCadence,
        CyclingSpeed,
        CyclingFunctionalThresholdPower,
        Power,
        Speed,
        SwimmingStrokeCount,
        MindfulMinutes,
        Hydration,
        EnvironmentalAudioExposure,
        HeadphoneAudioExposure,
        Electrocardiogram,
        DietaryEnergy,
        DietaryProtein,
        DietaryCarbohydrates,
        DietaryFat,
        DietaryFiber,
        DietarySugar,
        DietarySodium,
        DietaryCaffeine,
        DietaryCalcium,
        DietaryIron,
        DietaryPotassium,
        DietaryVitaminC,
        MenstruationFlow,
        OvulationTest,
        Stress,
        StateOfMind,
        BasalBodyTemperature,
        CervicalMucus,
        SexualActivity,
        Contraception,
        PregnancyTest,
        ProgesteroneTest,
        Lactation,
        Perimenopause,
        Menopause,
    ]
}

/// Map an external identifier onto a canonical kind. `system` is one of
/// "apple" (HKQuantityTypeIdentifier… or the short name), "health_connect"
/// (Record class names like "StepsRecord") or "huawei"
/// (Health Service Kit constants / com.huawei.* data types).
pub fn kind_from_external(system: &str, external: &str) -> Option<HealthKind> {
    let ext = external.trim();
    let bare = ext
        .strip_prefix("HKQuantityTypeIdentifier")
        .or_else(|| ext.strip_prefix("HKCategoryTypeIdentifier"))
        .or_else(|| ext.strip_prefix("HKCorrelationTypeIdentifier"))
        .unwrap_or(ext);
    for kind in all_kinds() {
        let info = kind.info();
        let matches = match system {
            "apple" => {
                info.apple
                    .as_deref()
                    .map(|a| a == ext || a.ends_with(bare))
                    .unwrap_or(false)
                    && bare.len() > 2
            }
            "health_connect" => info.health_connect.as_deref() == Some(ext),
            "huawei" => info.huawei.as_deref() == Some(ext),
            _ => false,
        };
        if matches {
            return Some(kind);
        }
    }
    // Short-name fallbacks that do not line up with the full identifiers.
    if system == "apple" {
        return match bare {
            "BloodPressureSystolic" | "BloodPressureDiastolic" => Some(HealthKind::BloodPressure),
            _ => None,
        };
    }
    None
}

impl Serialize for HealthKind {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for HealthKind {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        HealthKind::from_canonical(&s)
            .ok_or_else(|| serde::de::Error::unknown_variant(&s, &["see GET /api/health/types"]))
    }
}

// ---------------- records ----------------

/// One measured/logged health sample. `value2` carries the paired second
/// reading for blood pressure (diastolic, mmHg) and is unused otherwise.
/// `external_id` is the source system's dedup key when known; the server
/// uses it (plus `id`) to make re-imports idempotent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HealthSample {
    #[serde(default)]
    pub id: String,
    pub kind: HealthKind,
    pub start_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_at: Option<String>,
    pub value: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value2: Option<f64>,
    #[serde(default)]
    pub unit: String,
    #[serde(default)]
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    #[serde(default)]
    pub note: String,
}

impl HealthSample {
    pub fn effective_end(&self) -> &str {
        self.end_at.as_deref().unwrap_or(&self.start_at)
    }
    /// Deterministic dedup key for records imported from a source that did
    /// not supply one (e.g. Apple Health export rows have no stable id).
    pub fn dedup_key(&self) -> String {
        if let Some(ext) = &self.external_id {
            if !ext.trim().is_empty() {
                let src = if self.source.is_empty() {
                    "unknown"
                } else {
                    &self.source
                };
                return format!("ext:{}:{}", src, sha256_hex(ext.as_bytes()));
            }
        }
        format!(
            "hash:{}",
            sha256_hex(
                format!(
                    "{:?}|{}|{}|{}|{}|{:?}|{}",
                    self.kind,
                    self.start_at,
                    self.effective_end(),
                    self.source,
                    self.value,
                    self.value2,
                    self.unit
                )
                .as_bytes()
            )
        )
    }
}

/// Convert a sample's value(s) from its stated unit into the canonical unit
/// for its kind. Empty unit = already canonical.
fn convert_unit(
    kind: HealthKind,
    value: f64,
    value2: Option<f64>,
    unit: &str,
) -> Option<(f64, Option<f64>)> {
    use HealthKind::*;
    let u = unit.trim().to_lowercase();
    if u.is_empty() {
        return Some((value, value2));
    }
    let v2 = |f: f64| value2.map(|x| x * f);
    let dist = |v: f64, u: &str| match u {
        "m" | "meter" | "meters" | "metre" | "metres" => Some(v),
        "km" | "kilometer" | "kilometers" | "kilometre" | "kilometres" => Some(v * 1000.0),
        "mi" | "mile" | "miles" => Some(v * 1609.344),
        "yd" | "yard" | "yards" => Some(v * 0.9144),
        _ => None,
    };
    let mass = |v: f64, u: &str| match u {
        "kg" | "kilogram" | "kilograms" => Some(v),
        "lb" | "lbs" | "pound" | "pounds" => Some(v * 0.45359237),
        "g" | "gram" | "grams" => Some(v / 1000.0),
        _ => None,
    };
    let length = |v: f64, u: &str| match u {
        "m" | "meter" | "meters" | "metre" | "metres" => Some(v),
        "cm" | "centimeter" | "centimeters" => Some(v / 100.0),
        "mm" | "millimeter" | "millimeters" => Some(v / 1000.0),
        "in" | "inch" | "inches" => Some(v * 0.0254),
        "ft" | "foot" | "feet" => Some(v * 0.3048),
        _ => None,
    };
    let energy = |v: f64, u: &str| match u {
        "kcal" | "kilocalorie" | "kilocalories" | "cal" => {
            Some(if u == "cal" { v / 1000.0 } else { v })
        }
        "kj" | "kilojoule" | "kilojoules" => Some(v / 4.184),
        "j" | "joule" | "joules" => Some(v / 4184.0),
        _ => None,
    };
    let speed = |v: f64, u: &str| match u {
        "m/s" | "mps" => Some(v),
        "km/h" | "kmh" | "kph" => Some(v / 3.6),
        "mph" => Some(v * 0.44704),
        "m/min" => Some(v / 60.0),
        _ => None,
    };
    match kind {
        Distance | SixMinuteWalkDistance | ElevationGained => dist(value, &u).map(|v| (v, v2(1.0))),
        BodyMass | LeanBodyMass | BodyWaterMass | BoneMass => mass(value, &u).map(|v| (v, v2(1.0))),
        Height | WaistCircumference | WalkingStepLength | RunningStrideLength => {
            length(value, &u).map(|v| (v, v2(1.0)))
        }
        ActiveEnergy | BasalEnergy | TotalEnergy | DietaryEnergy => {
            energy(value, &u).map(|v| (v, v2(1.0)))
        }
        OxygenSaturation
        | BodyFatPercent
        | AtrialFibrillationBurden
        | WalkingAsymmetryPercent
        | WalkingDoubleSupportPercent => {
            if u == "%" || u == "percent" {
                // HealthKit percent values can arrive as fractions (0.98).
                let conv = |v: f64| if v > 0.0 && v <= 1.0 { v * 100.0 } else { v };
                Some((conv(value), value2.map(conv)))
            } else if u == "fraction" || u == "1" {
                Some((value * 100.0, value2.map(|x| x * 100.0)))
            } else {
                None
            }
        }
        WalkingSteadiness => {
            if u == "%" || u == "percent" {
                Some((value / 100.0, value2.map(|x| x / 100.0)))
            } else {
                Some((value, value2))
            }
        }
        BloodGlucose => match u.as_str() {
            "mmol/l" | "mmol" => Some((value, value2)),
            "mg/dl" | "mg" => Some((value / 18.016, value2.map(|x| x / 18.016))),
            "g/l" => Some((value * 5.55, value2.map(|x| x * 5.55))),
            _ => None,
        },
        BodyTemperature | SkinTemperature | SleepingWristTemperature | BasalBodyTemperature => {
            match u.as_str() {
                "degc" | "c" | "°c" | "celsius" => Some((value, value2)),
                "degf" | "f" | "°f" | "fahrenheit" => {
                    // Sleeping-wrist deviation has no absolute zero shift scale
                    // difference beyond the factor; converted the same way for
                    // absolute temps. For a deviation, treat as plain scaling.
                    if kind == SleepingWristTemperature {
                        Some((value * 5.0 / 9.0, value2.map(|x| x * 5.0 / 9.0)))
                    } else {
                        Some((
                            (value - 32.0) * 5.0 / 9.0,
                            value2.map(|x| (x - 32.0) * 5.0 / 9.0),
                        ))
                    }
                }
                "k" | "kelvin" => Some((value - 273.15, value2.map(|x| x - 273.15))),
                _ => None,
            }
        }
        BloodPressure => match u.as_str() {
            "mmhg" => Some((value, value2)),
            "kpa" => Some((value * 7.50062, value2.map(|x| x * 7.50062))),
            _ => None,
        },
        ExerciseTime | StandTime | MindfulMinutes => match u.as_str() {
            "min" | "mins" | "minute" | "minutes" => Some((value, value2)),
            "hr" | "hrs" | "h" | "hour" | "hours" => Some((value * 60.0, value2.map(|x| x * 60.0))),
            "s" | "sec" | "secs" | "second" | "seconds" => {
                Some((value / 60.0, value2.map(|x| x / 60.0)))
            }
            _ => None,
        },
        WalkingSpeed | StairAscentSpeed | StairDescentSpeed | RunningSpeed | CyclingSpeed
        | Speed => speed(value, &u).map(|v| (v, v2(1.0))),
        Hydration => match u.as_str() {
            "ml" | "milliliter" | "milliliters" | "millilitre" | "millilitres" => {
                Some((value, value2))
            }
            "l" | "liter" | "liters" | "litre" | "litres" => {
                Some((value * 1000.0, value2.map(|x| x * 1000.0)))
            }
            "cl" => Some((value * 10.0, value2.map(|x| x * 10.0))),
            _ => None,
        },
        _ => {
            let canon = kind.info().unit.to_lowercase();
            if u == canon {
                Some((value, value2))
            } else {
                None
            }
        }
    }
}

/// Validate a sample and rewrite it in canonical units. Returns the
/// canonicalised sample or a human-readable rejection reason.
pub fn validate_sample(mut s: HealthSample) -> Result<HealthSample, String> {
    if !valid_timestamp(&s.start_at) {
        return Err(format!(
            "invalid start_at {:?} (expected ISO 8601 date-time)",
            s.start_at
        ));
    }
    if let Some(end) = &s.end_at {
        if !valid_timestamp(end) {
            return Err(format!(
                "invalid end_at {:?} (expected ISO 8601 date-time)",
                end
            ));
        }
        if parse_timestamp(end) < parse_timestamp(&s.start_at) {
            return Err("end_at is before start_at".to_string());
        }
    }
    if !s.value.is_finite() || s.value2.map(|v| !v.is_finite()).unwrap_or(false) {
        return Err("value must be a finite number".to_string());
    }
    let (v, v2) = convert_unit(s.kind, s.value, s.value2, &s.unit)
        .ok_or_else(|| format!("unsupported unit {:?} for {}", s.unit, s.kind.as_str()))?;
    s.value = v;
    s.value2 = v2;
    s.unit = s.kind.info().unit;
    let info = s.kind.info();
    if s.kind == HealthKind::BloodPressure {
        let dia = s
            .value2
            .ok_or("blood_pressure_mmhg needs value2 (diastolic mmHg)")?;
        if s.value < info.min || s.value > info.max || dia < 20.0 || dia > 200.0 {
            return Err(format!(
                "blood pressure out of range (systolic {}..{}, diastolic 20..200)",
                info.min, info.max
            ));
        }
        if s.value < dia {
            return Err("systolic must be >= diastolic".to_string());
        }
    } else if s.value < info.min || s.value > info.max {
        return Err(format!(
            "{} value {} outside {}..{}",
            s.kind.as_str(),
            s.value,
            info.min,
            info.max
        ));
    }
    s.source = s.source.trim().to_string();
    Ok(s)
}

// ---------------- sleep ----------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SleepStageKind {
    InBed,
    Awake,
    Core,
    Deep,
    Rem,
    Unspecified,
    Unknown,
}

impl SleepStageKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            SleepStageKind::InBed => "in_bed",
            SleepStageKind::Awake => "awake",
            SleepStageKind::Core => "core",
            SleepStageKind::Deep => "deep",
            SleepStageKind::Rem => "rem",
            SleepStageKind::Unspecified => "unspecified",
            SleepStageKind::Unknown => "unknown",
        }
    }
    pub fn from_canonical(s: &str) -> SleepStageKind {
        match s
            .trim()
            .to_lowercase()
            .replace(' ', "_")
            .replace('-', "_")
            .as_str()
        {
            "in_bed" | "inbed" => SleepStageKind::InBed,
            "awake" => SleepStageKind::Awake,
            "core" | "asleep_core" | "light" => SleepStageKind::Core,
            "deep" | "asleep_deep" => SleepStageKind::Deep,
            "rem" | "asleep_rem" => SleepStageKind::Rem,
            "unspecified" | "asleep" | "asleep_unspecified" => SleepStageKind::Unspecified,
            _ => SleepStageKind::Unknown,
        }
    }
    pub fn is_asleep(&self) -> bool {
        matches!(
            self,
            SleepStageKind::Core
                | SleepStageKind::Deep
                | SleepStageKind::Rem
                | SleepStageKind::Unspecified
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SleepStage {
    pub stage: SleepStageKind,
    pub start_at: String,
    pub end_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SleepSession {
    #[serde(default)]
    pub id: String,
    pub start_at: String,
    pub end_at: String,
    #[serde(default)]
    pub stages: Vec<SleepStage>,
    /// v0.8: true for daytime naps; naps are excluded from nightly sleep scores.
    #[serde(default)]
    pub is_nap: bool,
    #[serde(default)]
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    #[serde(default)]
    pub note: String,
}

impl SleepSession {
    pub fn dedup_key(&self) -> String {
        if let Some(ext) = &self.external_id {
            if !ext.trim().is_empty() {
                return format!(
                    "ext:{}:{}",
                    if self.source.is_empty() {
                        "unknown"
                    } else {
                        &self.source
                    },
                    sha256_hex(ext.as_bytes())
                );
            }
        }
        sha256_hex(
            format!(
                "{}|{}|{}|{}|{}",
                self.start_at,
                self.end_at,
                self.source,
                self.stages.len(),
                self.is_nap
            )
            .as_bytes(),
        )
    }

    pub fn minutes_for(&self, kinds: &[SleepStageKind]) -> f64 {
        let mut total = 0.0;
        for st in &self.stages {
            if kinds.contains(&st.stage) {
                if let (Some(a), Some(b)) =
                    (parse_timestamp(&st.start_at), parse_timestamp(&st.end_at))
                {
                    total += ((b - a).max(0) as f64) / 60.0;
                }
            }
        }
        total
    }

    /// Minutes asleep: sum of asleep stages, or the whole session span when
    /// no stages were recorded.
    pub fn asleep_minutes(&self) -> f64 {
        let staged = self.minutes_for(&[
            SleepStageKind::Core,
            SleepStageKind::Deep,
            SleepStageKind::Rem,
            SleepStageKind::Unspecified,
        ]);
        if staged > 0.0 {
            return staged;
        }
        match (
            parse_timestamp(&self.start_at),
            parse_timestamp(&self.end_at),
        ) {
            (Some(a), Some(b)) if b > a => (b - a) as f64 / 60.0,
            _ => 0.0,
        }
    }
    pub fn deep_minutes(&self) -> f64 {
        self.minutes_for(&[SleepStageKind::Deep])
    }
    pub fn rem_minutes(&self) -> f64 {
        self.minutes_for(&[SleepStageKind::Rem])
    }
    pub fn core_minutes(&self) -> f64 {
        self.minutes_for(&[SleepStageKind::Core])
    }
    pub fn awake_minutes(&self) -> f64 {
        self.minutes_for(&[SleepStageKind::Awake])
    }
    /// Asleep minutes / time in bed (in-bed span if present, else session span).
    pub fn efficiency(&self) -> Option<f64> {
        let in_bed = self.minutes_for(&[SleepStageKind::InBed]);
        let span = if in_bed > 0.0 {
            in_bed
        } else {
            match (
                parse_timestamp(&self.start_at),
                parse_timestamp(&self.end_at),
            ) {
                (Some(a), Some(b)) if b > a => (b - a) as f64 / 60.0,
                _ => 0.0,
            }
        };
        if span > 0.0 {
            Some((self.asleep_minutes() / span).clamp(0.0, 1.0))
        } else {
            None
        }
    }
}

pub fn validate_sleep_session(mut s: SleepSession) -> Result<SleepSession, String> {
    if !valid_timestamp(&s.start_at) || !valid_timestamp(&s.end_at) {
        return Err("sleep session start_at/end_at must be ISO 8601 date-times".to_string());
    }
    let (a, b) = (
        parse_timestamp(&s.start_at).unwrap(),
        parse_timestamp(&s.end_at).unwrap(),
    );
    if b <= a {
        return Err("sleep end_at must be after start_at".to_string());
    }
    if (b - a) > 48 * 3600 {
        return Err("sleep session longer than 48 hours".to_string());
    }
    for st in &s.stages {
        if !valid_timestamp(&st.start_at) || !valid_timestamp(&st.end_at) {
            return Err("sleep stage timestamps must be ISO 8601 date-times".to_string());
        }
        if parse_timestamp(&st.end_at) < parse_timestamp(&st.start_at) {
            return Err("sleep stage end_at is before its start_at".to_string());
        }
    }
    s.stages.sort_by(|x, y| x.start_at.cmp(&y.start_at));
    s.source = s.source.trim().to_string();
    Ok(s)
}

// ---------------- health workouts ----------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HealthWorkout {
    #[serde(default)]
    pub id: String,
    /// Canonical activity name, e.g. "running", "cycling", "strength_training".
    pub activity_type: String,
    pub start_at: String,
    pub end_at: String,
    #[serde(default)]
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub energy_kcal: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distance_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avg_heart_rate_bpm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_heart_rate_bpm: Option<f64>,
    /// Session rating of perceived exertion, 0-10 (Foster). Used as the
    /// training-load fallback when no average heart rate is available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rpe: Option<f64>,
    #[serde(default)]
    pub note: String,
}

impl HealthWorkout {
    pub fn dedup_key(&self) -> String {
        if let Some(ext) = &self.external_id {
            if !ext.trim().is_empty() {
                return format!(
                    "ext:{}:{}",
                    if self.source.is_empty() {
                        "unknown"
                    } else {
                        &self.source
                    },
                    sha256_hex(ext.as_bytes())
                );
            }
        }
        sha256_hex(
            format!(
                "{}|{}|{}|{}",
                self.activity_type, self.start_at, self.end_at, self.source
            )
            .as_bytes(),
        )
    }
    pub fn duration_minutes(&self) -> f64 {
        match (
            parse_timestamp(&self.start_at),
            parse_timestamp(&self.end_at),
        ) {
            (Some(a), Some(b)) if b > a => (b - a) as f64 / 60.0,
            _ => 0.0,
        }
    }
}

/// Normalise an external workout activity name (HealthKit
/// HKWorkoutActivityTypeRunning, Health Connect "running", Huawei enum…)
/// onto a lowercase snake_case canonical name.
pub fn canonical_activity_type(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    for prefix in [
        "HKWorkoutActivityType",
        "HKWorkoutActivityType",
        "workoutActivityType",
    ] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.to_string();
            break;
        }
    }
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if ch.is_uppercase() && i > 0 {
            out.push('_');
        }
        out.push(ch.to_ascii_lowercase());
    }
    out.trim_matches('_').replace(' ', "_")
}

pub fn validate_workout(mut w: HealthWorkout) -> Result<HealthWorkout, String> {
    if !valid_timestamp(&w.start_at) || !valid_timestamp(&w.end_at) {
        return Err("workout start_at/end_at must be ISO 8601 date-times".to_string());
    }
    if parse_timestamp(&w.end_at) <= parse_timestamp(&w.start_at) {
        return Err("workout end_at must be after start_at".to_string());
    }
    w.activity_type = canonical_activity_type(&w.activity_type);
    if w.activity_type.is_empty() {
        return Err("workout activity_type is required".to_string());
    }
    if let Some(e) = w.energy_kcal {
        if !e.is_finite() || e < 0.0 {
            return Err("energy_kcal must be >= 0".to_string());
        }
    }
    if let Some(d) = w.distance_m {
        if !d.is_finite() || d < 0.0 {
            return Err("distance_m must be >= 0".to_string());
        }
    }
    if let Some(rpe) = w.rpe {
        if !rpe.is_finite() || !(0.0..=10.0).contains(&rpe) {
            return Err("rpe must be within 0..=10".to_string());
        }
    }
    for hr in [w.avg_heart_rate_bpm, w.max_heart_rate_bpm]
        .into_iter()
        .flatten()
    {
        if !hr.is_finite() || !(20.0..=250.0).contains(&hr) {
            return Err("heart rate outside 20..250 bpm".to_string());
        }
    }
    w.source = w.source.trim().to_string();
    Ok(w)
}

// ---------------- characteristics ----------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct HealthCharacteristics {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date_of_birth: Option<String>,
    /// "female" | "male" | "other" | "not_set"
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub biological_sex: Option<String>,
    /// A+/A-/B+/B-/AB+/AB-/O+/O-/not_set
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blood_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wheelchair_use: Option<bool>,
    /// "active_energy" | "move_time" (Apple activity-move mode)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity_move_mode: Option<String>,
    #[serde(default)]
    pub note: String,
}

pub fn validate_characteristics(
    mut c: HealthCharacteristics,
) -> Result<HealthCharacteristics, String> {
    if let Some(dob) = &c.date_of_birth {
        if date_to_day_number(dob.trim()).is_none() {
            return Err("date_of_birth must be YYYY-MM-DD".to_string());
        }
        c.date_of_birth = Some(dob.trim().to_string());
    }
    if let Some(sex) = &c.biological_sex {
        let s = sex.trim().to_lowercase();
        if !["female", "male", "other", "not_set"].contains(&s.as_str()) {
            return Err("biological_sex must be female|male|other|not_set".to_string());
        }
        c.biological_sex = Some(s);
    }
    if let Some(bt) = &c.blood_type {
        let s = bt.trim().to_uppercase().replace(' ', "");
        let norm = if s == "NOTSET" || s == "NOT_SET" {
            "not_set".to_string()
        } else {
            s
        };
        if !["A+", "A-", "B+", "B-", "AB+", "AB-", "O+", "O-", "not_set"].contains(&norm.as_str()) {
            return Err("blood_type must be A+/A-/B+/B-/AB+/AB-/O+/O-/not_set".to_string());
        }
        c.blood_type = Some(norm);
    }
    if let Some(mode) = &c.activity_move_mode {
        let s = mode.trim().to_lowercase().replace(' ', "_");
        if !["active_energy", "move_time"].contains(&s.as_str()) {
            return Err("activity_move_mode must be active_energy|move_time".to_string());
        }
        c.activity_move_mode = Some(s);
    }
    Ok(c)
}

// ---------------- summaries, series, trends, flags ----------------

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

fn sorted_samples(samples: &[HealthSample]) -> Vec<HealthSample> {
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

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HealthTrend {
    pub kind: HealthKind,
    /// Apple-style window: mean of daily values over the last 90 days.
    pub recent_avg: Option<f64>,
    pub recent_days: usize,
    /// Mean of daily values over the 365 days before that window.
    pub prior_avg: Option<f64>,
    pub prior_days: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pct_change: Option<f64>,
    /// Apple only surfaces trends after ~180 days of history; mirrored here
    /// so callers do not present noise as a coaching insight.
    pub available: bool,
}

/// Trend over daily values with Apple-like windows (90 days vs the prior
/// 365 days), anchored at `end_date` (defaults to the latest sample day).
pub fn trend_for_kind(
    samples: &[HealthSample],
    kind: HealthKind,
    end_date: Option<&str>,
) -> HealthTrend {
    let series = daily_series(samples, kind);
    let end_n = end_date
        .and_then(date_to_day_number)
        .or_else(|| series.last().and_then(|(d, _)| date_to_day_number(d)));
    let (mut recent, mut prior) = (Vec::new(), Vec::new());
    if let Some(end) = end_n {
        for (date, v) in &series {
            let Some(n) = date_to_day_number(date) else {
                continue;
            };
            if n > end {
                continue;
            }
            if n > end - 90 {
                recent.push(*v);
            } else if n > end - 90 - 365 {
                prior.push(*v);
            }
        }
    }
    let mean = |xs: &[f64]| {
        if xs.is_empty() {
            None
        } else {
            Some(xs.iter().sum::<f64>() / xs.len() as f64)
        }
    };
    let (ra, pa) = (mean(&recent), mean(&prior));
    let pct = match (ra, pa) {
        (Some(r), Some(p)) if p != 0.0 => Some((r - p) / p.abs() * 100.0),
        _ => None,
    };
    HealthTrend {
        kind,
        recent_avg: ra,
        recent_days: recent.len(),
        prior_avg: pa,
        prior_days: prior.len(),
        pct_change: pct,
        available: recent.len() + prior.len() >= 180 || (recent.len() >= 28 && prior.len() >= 28),
    }
}

/// Per-day rollup across kinds, plus the latest sleep session ending that
/// day. Interval kinds sum; vitals average (latest reading also kept).
#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct DayHealthSummary {
    pub date: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub steps: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub distance_m: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_energy_kcal: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub basal_energy_kcal: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exercise_min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stand_min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flights_climbed: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub push_count: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mindful_min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heart_rate_avg_bpm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resting_heart_rate_bpm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hrv_sdnn_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hrv_rmssd_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub respiratory_rate_per_min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spo2_percent_avg: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spo2_percent_latest: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blood_pressure_systolic_avg: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blood_pressure_diastolic_avg: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blood_glucose_mmol_l_avg: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blood_glucose_mmol_l_latest: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body_temperature_c_latest: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skin_temperature_c_avg: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body_mass_kg_latest: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body_fat_percent_latest: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vo2_max_latest: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dietary_energy_kcal: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hydration_ml: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub elevation_gained_m: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sleep_minutes: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sleep_deep_minutes: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sleep_rem_minutes: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sleep_core_minutes: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sleep_efficiency: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workouts: Option<usize>,
}

fn avg_of(samples: &[HealthSample], kind: HealthKind, date: &str) -> Option<f64> {
    let vals: Vec<f64> = samples
        .iter()
        .filter(|s| s.kind == kind && timestamp_date(&s.start_at).as_deref() == Some(date))
        .map(|s| s.value)
        .collect();
    if vals.is_empty() {
        None
    } else {
        Some(vals.iter().sum::<f64>() / vals.len() as f64)
    }
}
fn sum_of(samples: &[HealthSample], kind: HealthKind, date: &str) -> Option<f64> {
    let vals: Vec<f64> = samples
        .iter()
        .filter(|s| s.kind == kind && timestamp_date(&s.start_at).as_deref() == Some(date))
        .map(|s| s.value)
        .collect();
    if vals.is_empty() {
        None
    } else {
        Some(vals.iter().sum())
    }
}
fn latest_of(samples: &[HealthSample], kind: HealthKind, date: Option<&str>) -> Option<f64> {
    samples
        .iter()
        .filter(|s| {
            s.kind == kind
                && date
                    .map(|d| timestamp_date(&s.start_at).as_deref() == Some(d))
                    .unwrap_or(true)
        })
        .max_by(|a, b| a.start_at.cmp(&b.start_at))
        .map(|s| s.value)
}

pub fn day_summary(
    samples: &[HealthSample],
    sleeps: &[SleepSession],
    workouts: &[HealthWorkout],
    date: &str,
) -> DayHealthSummary {
    use HealthKind::*;
    let bp: Vec<&HealthSample> = samples
        .iter()
        .filter(|s| s.kind == BloodPressure && timestamp_date(&s.start_at).as_deref() == Some(date))
        .collect();
    let (sys_avg, dia_avg) = if bp.is_empty() {
        (None, None)
    } else {
        let n = bp.len() as f64;
        (
            Some(bp.iter().map(|s| s.value).sum::<f64>() / n),
            Some(
                bp.iter().filter_map(|s| s.value2).sum::<f64>()
                    / bp.iter().filter(|s| s.value2.is_some()).count().max(1) as f64,
            ),
        )
    };
    // Sleep belongs to the local day it ends on (the morning of waking).
    let todays_sleeps: Vec<&SleepSession> = sleeps
        .iter()
        .filter(|s| timestamp_date(&s.end_at).as_deref() == Some(date))
        .collect();
    let sleep_minutes = if todays_sleeps.is_empty() {
        None
    } else {
        Some(todays_sleeps.iter().map(|s| s.asleep_minutes()).sum())
    };
    DayHealthSummary {
        date: date.to_string(),
        steps: sum_of(samples, Steps, date),
        distance_m: sum_of(samples, Distance, date),
        active_energy_kcal: sum_of(samples, ActiveEnergy, date),
        basal_energy_kcal: sum_of(samples, BasalEnergy, date),
        exercise_min: sum_of(samples, ExerciseTime, date),
        stand_min: sum_of(samples, StandTime, date),
        flights_climbed: sum_of(samples, FlightsClimbed, date),
        push_count: sum_of(samples, PushCount, date),
        mindful_min: sum_of(samples, MindfulMinutes, date),
        heart_rate_avg_bpm: avg_of(samples, HeartRate, date),
        resting_heart_rate_bpm: latest_of(samples, RestingHeartRate, Some(date)),
        hrv_sdnn_ms: avg_of(samples, HrvSdnn, date),
        hrv_rmssd_ms: avg_of(samples, HrvRmssd, date),
        respiratory_rate_per_min: avg_of(samples, RespiratoryRate, date),
        spo2_percent_avg: avg_of(samples, OxygenSaturation, date),
        spo2_percent_latest: latest_of(samples, OxygenSaturation, Some(date)),
        blood_pressure_systolic_avg: sys_avg,
        blood_pressure_diastolic_avg: dia_avg,
        blood_glucose_mmol_l_avg: avg_of(samples, BloodGlucose, date),
        blood_glucose_mmol_l_latest: latest_of(samples, BloodGlucose, Some(date)),
        body_temperature_c_latest: latest_of(samples, BodyTemperature, Some(date)),
        skin_temperature_c_avg: avg_of(samples, SkinTemperature, date),
        body_mass_kg_latest: latest_of(samples, BodyMass, Some(date)),
        body_fat_percent_latest: latest_of(samples, BodyFatPercent, Some(date)),
        vo2_max_latest: latest_of(samples, Vo2Max, Some(date)),
        dietary_energy_kcal: sum_of(samples, DietaryEnergy, date),
        hydration_ml: sum_of(samples, Hydration, date),
        elevation_gained_m: sum_of(samples, ElevationGained, date),
        sleep_minutes,
        sleep_deep_minutes: if todays_sleeps.is_empty() {
            None
        } else {
            Some(todays_sleeps.iter().map(|s| s.deep_minutes()).sum())
        },
        sleep_rem_minutes: if todays_sleeps.is_empty() {
            None
        } else {
            Some(todays_sleeps.iter().map(|s| s.rem_minutes()).sum())
        },
        sleep_core_minutes: if todays_sleeps.is_empty() {
            None
        } else {
            Some(todays_sleeps.iter().map(|s| s.core_minutes()).sum())
        },
        sleep_efficiency: todays_sleeps.iter().filter_map(|s| s.efficiency()).next(),
        workouts: Some(
            workouts
                .iter()
                .filter(|w| timestamp_date(&w.start_at).as_deref() == Some(date))
                .count(),
        ),
    }
}

/// All days present in the samples/sleeps/workouts, oldest first.
pub fn all_days(
    samples: &[HealthSample],
    sleeps: &[SleepSession],
    workouts: &[HealthWorkout],
) -> Vec<DayHealthSummary> {
    let mut days = BTreeSet::<String>::new();
    for s in samples {
        if let Some(d) = timestamp_date(&s.start_at) {
            days.insert(d);
        }
    }
    for s in sleeps {
        if let Some(d) = timestamp_date(&s.end_at) {
            days.insert(d);
        }
    }
    for w in workouts {
        if let Some(d) = timestamp_date(&w.start_at) {
            days.insert(d);
        }
    }
    days.iter()
        .map(|d| day_summary(samples, sleeps, workouts, d))
        .collect()
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HealthFlag {
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    pub value: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value2: Option<f64>,
    pub label: String,
    pub note: String,
}

/// Reference-range flags over stored records. These are plain recorded
/// thresholds for a personal health record (the same style of ranges the
/// platform health apps annotate), not a diagnosis.
pub fn range_flags(samples: &[HealthSample], sleeps: &[SleepSession]) -> Vec<HealthFlag> {
    use HealthKind::*;
    let sorted = sorted_samples(samples);
    let mut out = Vec::new();
    let push = |out: &mut Vec<HealthFlag>, s: &HealthSample, label: &str, note: &str| {
        out.push(HealthFlag {
            kind: s.kind.as_str().to_string(),
            at: Some(s.start_at.clone()),
            value: s.value,
            value2: s.value2,
            label: label.to_string(),
            note: note.to_string(),
        });
    };
    for s in &sorted {
        match s.kind {
            RestingHeartRate if s.value > 100.0 => push(
                &mut out,
                s,
                "resting_heart_rate_high",
                "Resting heart rate above 100 bpm.",
            ),
            HeartRate if s.value > 200.0 => push(
                &mut out,
                s,
                "heart_rate_very_high",
                "Heart rate above 200 bpm.",
            ),
            HeartRate if s.value < 40.0 => {
                push(&mut out, s, "heart_rate_low", "Heart rate below 40 bpm.")
            }
            OxygenSaturation if s.value < 90.0 => {
                push(&mut out, s, "spo2_low", "Blood oxygen below 90%.")
            }
            OxygenSaturation if s.value < 95.0 => push(
                &mut out,
                s,
                "spo2_below_typical",
                "Blood oxygen below the typical 95%+ range.",
            ),
            BodyTemperature if s.value >= 38.0 => push(
                &mut out,
                s,
                "temperature_fever_range",
                "Body temperature at or above 38 C.",
            ),
            BodyTemperature if s.value <= 35.0 => push(
                &mut out,
                s,
                "temperature_low",
                "Body temperature at or below 35 C.",
            ),
            BloodGlucose if s.value < 3.9 => push(
                &mut out,
                s,
                "glucose_low",
                "Blood glucose below 3.9 mmol/L.",
            ),
            BloodGlucose if s.value > 10.0 => push(
                &mut out,
                s,
                "glucose_high",
                "Blood glucose above 10 mmol/L.",
            ),
            RespiratoryRate if s.value > 24.0 => push(
                &mut out,
                s,
                "respiratory_rate_high",
                "Respiratory rate above 24/min.",
            ),
            BloodPressure => {
                if let Some(dia) = s.value2 {
                    if s.value >= 180.0 || dia >= 120.0 {
                        push(
                            &mut out,
                            s,
                            "blood_pressure_very_high",
                            "Blood pressure at or above 180/120 mmHg.",
                        );
                    } else if s.value >= 130.0 || dia >= 80.0 {
                        push(
                            &mut out,
                            s,
                            "blood_pressure_elevated_or_high",
                            "Blood pressure at/above 130 systolic or 80 diastolic.",
                        );
                    } else if s.value < 90.0 || dia < 60.0 {
                        push(
                            &mut out,
                            s,
                            "blood_pressure_low",
                            "Blood pressure below 90 systolic or 60 diastolic.",
                        );
                    }
                }
            }
            _ => {}
        }
    }
    for sl in sleeps {
        let mins = sl.asleep_minutes();
        if mins > 0.0 && mins < 240.0 {
            out.push(HealthFlag {
                kind: "sleep".to_string(),
                at: Some(sl.end_at.clone()),
                value: mins,
                value2: None,
                label: "short_sleep".to_string(),
                note: "Under 4 hours asleep in this session.".to_string(),
            });
        }
    }
    out
}

/// Date arithmetic helper used by servers/tests: add days to YYYY-MM-DD.
pub fn add_days(date: &str, days: i64) -> Option<String> {
    date_to_day_number(date).map(|n| day_number_to_date(n + days))
}

// ---------------- Apple Health export.xml import ----------------

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct AppleHealthImport {
    pub samples: Vec<HealthSample>,
    pub sleep_sessions: Vec<SleepSession>,
    pub workouts: Vec<HealthWorkout>,
    pub activity_summaries: Vec<DayActivity>,
    pub skipped_types: BTreeMap<String, u64>,
    pub skipped_records: u64,
}

/// "2026-08-04 08:12:31 -0400" -> "2026-08-04T08:12:31-04:00".
/// Already-ISO inputs pass through trimmed.
pub fn apple_date_to_iso(s: &str) -> String {
    let t = s.trim();
    if t.len() < 19 {
        return t.to_string();
    }
    let mut out = format!("{}T{}", &t[..10], &t[11..19]);
    let rest = t[19..].trim();
    if rest == "Z" || rest == "z" {
        out.push('Z');
    } else if (rest.starts_with('+') || rest.starts_with('-')) && rest.len() >= 5 {
        let digits: String = rest[1..].chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.len() >= 4 {
            out.push_str(&format!("{}{}:{}", &rest[..1], &digits[..2], &digits[2..4]));
        } else {
            out.push_str(rest);
        }
    }
    out
}

fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

struct XmlTag {
    name: String,
    attrs: BTreeMap<String, String>,
    closing: bool,
    self_closing: bool,
}

fn parse_attrs(s: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        let start = i;
        while i < chars.len() && chars[i] != '=' && !chars[i].is_whitespace() {
            i += 1;
        }
        let key: String = chars[start..i].iter().collect();
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i < chars.len() && chars[i] == '=' {
            i += 1;
            while i < chars.len() && chars[i].is_whitespace() {
                i += 1;
            }
            if i < chars.len() && (chars[i] == '"' || chars[i] == '\'') {
                let q = chars[i];
                i += 1;
                let vstart = i;
                while i < chars.len() && chars[i] != q {
                    i += 1;
                }
                let val: String = chars[vstart..i].iter().collect();
                if i < chars.len() {
                    i += 1;
                }
                if !key.is_empty() {
                    map.insert(key, xml_unescape(&val));
                }
            }
        } else if !key.is_empty() {
            map.insert(key, String::new());
        }
    }
    map
}

fn xml_tags(xml: &str) -> Vec<XmlTag> {
    let bytes = xml.as_bytes();
    let mut tags = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        // find closing '>' respecting quotes
        let mut j = i + 1;
        let (mut in_s, mut in_d) = (false, false);
        while j < bytes.len() {
            match bytes[j] {
                b'\'' if !in_d => in_s = !in_s,
                b'"' if !in_s => in_d = !in_d,
                b'>' if !in_s && !in_d => break,
                _ => {}
            }
            j += 1;
        }
        if j >= bytes.len() {
            break;
        }
        let inner = xml[i + 1..j].trim();
        i = j + 1;
        if inner.is_empty() || inner.starts_with('?') || inner.starts_with('!') {
            continue;
        }
        let closing = inner.starts_with('/');
        let body = if closing { inner[1..].trim() } else { inner };
        let self_closing = !closing && body.ends_with('/');
        let body = if self_closing {
            body[..body.len() - 1].trim()
        } else {
            body
        };
        let mut split = body.splitn(2, |c: char| c.is_whitespace());
        let name = split.next().unwrap_or("").to_string();
        if name.is_empty() {
            continue;
        }
        let rest = split.next().unwrap_or("");
        tags.push(XmlTag {
            name,
            attrs: parse_attrs(rest),
            closing,
            self_closing,
        });
    }
    tags
}

#[derive(Clone)]
struct RawStage {
    stage: SleepStageKind,
    start_at: String,
    end_at: String,
    source: String,
}

#[derive(Clone)]
struct BpPart {
    systolic: bool,
    value: f64,
    start_at: String,
    end_at: String,
    source: String,
    unit: String,
    raw_value: String,
}

impl BpPart {
    fn key(&self) -> String {
        format!(
            "{}|{}|{}|{}",
            if self.systolic { "sys" } else { "dia" },
            self.start_at,
            self.source,
            self.raw_value
        )
    }
}

struct WorkoutBuilder {
    attrs: BTreeMap<String, String>,
    avg_hr: Option<f64>,
    max_hr: Option<f64>,
    energy_kcal: Option<f64>,
    distance_m: Option<f64>,
}

fn attr<'a>(attrs: &'a BTreeMap<String, String>, key: &str) -> &'a str {
    attrs.get(key).map(|s| s.as_str()).unwrap_or("")
}

/// Parse an Apple Health `export.xml` document (already loaded as text).
/// Handles Record quantity/category rows, blood-pressure Correlations,
/// sleep-analysis stages (grouped into sessions), MindfulSession rows,
/// Workout elements with WorkoutStatistics, and ActivitySummary rows.
/// Types with no canonical mapping are counted in `skipped_types`, never
/// silently invented. Real exports can be hundreds of MB: callers should
/// feed this bounded chunks/files — the HTTP endpoint accepts the text the
/// client sends and reports counts; it does not claim to stream gigabytes.
pub fn parse_apple_health_xml(xml: &str) -> AppleHealthImport {
    let mut out = AppleHealthImport::default();
    let mut raw_stages: Vec<RawStage> = Vec::new();
    let mut bp_parts: Vec<BpPart> = Vec::new();
    let mut correlated_keys: BTreeSet<String> = BTreeSet::new();
    let mut correlation: Option<(BTreeMap<String, String>, Vec<BpPart>)> = None;
    let mut workout: Option<WorkoutBuilder> = None;

    let emit_bp = |out: &mut AppleHealthImport, part: &BpPart, pair: &BpPart, correlated: bool| {
        let (sys, dia) = if part.systolic {
            (part, pair)
        } else {
            (pair, part)
        };
        let ext = format!(
            "apple:bp:{}:{}:{}:{}:{}",
            sys.start_at,
            sys.source,
            sys.raw_value,
            dia.raw_value,
            if correlated { "corr" } else { "" }
        );
        let sample = HealthSample {
            id: String::new(),
            kind: HealthKind::BloodPressure,
            start_at: sys.start_at.clone(),
            end_at: Some(sys.end_at.clone()),
            value: sys.value,
            value2: Some(dia.value),
            unit: sys.unit.clone(),
            source: sys.source.clone(),
            external_id: Some(ext),
            note: String::new(),
        };
        match validate_sample(sample) {
            Ok(v) => out.samples.push(v),
            Err(_) => out.skipped_records += 1,
        }
    };

    for tag in xml_tags(xml) {
        match tag.name.as_str() {
            "Record" if !tag.closing => {
                let typ = attr(&tag.attrs, "type").to_string();
                let start_at = apple_date_to_iso(attr(&tag.attrs, "startDate"));
                let end_at = apple_date_to_iso(attr(&tag.attrs, "endDate"));
                let source = attr(&tag.attrs, "sourceName").to_string();
                let unit = attr(&tag.attrs, "unit").to_string();
                let raw_value = attr(&tag.attrs, "value").to_string();
                if typ.contains("BloodPressureSystolic") || typ.contains("BloodPressureDiastolic") {
                    if let Ok(v) = raw_value.trim().parse::<f64>() {
                        let part = BpPart {
                            systolic: typ.contains("Systolic"),
                            value: v,
                            start_at: start_at.clone(),
                            end_at: if end_at.is_empty() {
                                start_at.clone()
                            } else {
                                end_at
                            },
                            source,
                            unit,
                            raw_value: raw_value.clone(),
                        };
                        if let Some((_, parts)) = &mut correlation {
                            parts.push(part);
                        } else {
                            bp_parts.push(part);
                        }
                    } else {
                        out.skipped_records += 1;
                    }
                    continue;
                }
                if typ.contains("SleepAnalysis") {
                    let stage = match raw_value.as_str() {
                        v if v.contains("AsleepCore") || v.ends_with("Core") => {
                            SleepStageKind::Core
                        }
                        v if v.contains("AsleepDeep") || v.ends_with("Deep") => {
                            SleepStageKind::Deep
                        }
                        v if v.contains("AsleepREM") || v.contains("Rem") => SleepStageKind::Rem,
                        v if v.contains("Awake") => SleepStageKind::Awake,
                        v if v.contains("InBed") => SleepStageKind::InBed,
                        v if v.contains("Asleep") => SleepStageKind::Unspecified,
                        _ => SleepStageKind::Unknown,
                    };
                    if valid_timestamp(&start_at) && valid_timestamp(&end_at) {
                        raw_stages.push(RawStage {
                            stage,
                            start_at,
                            end_at,
                            source,
                        });
                    } else {
                        out.skipped_records += 1;
                    }
                    continue;
                }
                if typ.contains("MindfulSession") {
                    if let (Some(a), Some(b)) =
                        (parse_timestamp(&start_at), parse_timestamp(&end_at))
                    {
                        if b > a {
                            let ext = format!("apple:mindful:{}:{}:{}", start_at, end_at, source);
                            let sample = HealthSample {
                                id: String::new(),
                                kind: HealthKind::MindfulMinutes,
                                start_at: start_at.clone(),
                                end_at: Some(end_at),
                                value: (b - a) as f64 / 60.0,
                                value2: None,
                                unit: "min".to_string(),
                                source,
                                external_id: Some(ext),
                                note: String::new(),
                            };
                            match validate_sample(sample) {
                                Ok(v) => out.samples.push(v),
                                Err(_) => out.skipped_records += 1,
                            }
                        }
                    }
                    continue;
                }
                let Some(kind) = kind_from_external("apple", &typ) else {
                    *out.skipped_types.entry(typ.clone()).or_insert(0) += 1;
                    continue;
                };
                let Ok(v) = raw_value.trim().parse::<f64>() else {
                    out.skipped_records += 1;
                    continue;
                };
                let end_eff = if end_at.is_empty() {
                    start_at.clone()
                } else {
                    end_at.clone()
                };
                let sample = HealthSample {
                    id: String::new(),
                    kind,
                    start_at: start_at.clone(),
                    end_at: Some(end_eff),
                    value: v,
                    value2: None,
                    unit: unit.clone(),
                    source: source.clone(),
                    external_id: Some(format!(
                        "apple:{}:{}:{}:{}:{}:{}",
                        typ, start_at, end_at, source, raw_value, unit
                    )),
                    note: String::new(),
                };
                match validate_sample(sample) {
                    Ok(v) => out.samples.push(v),
                    Err(_) => out.skipped_records += 1,
                }
            }
            "Correlation" => {
                if tag.closing {
                    if let Some((attrs, parts)) = correlation.take() {
                        let is_bp = attr(&attrs, "type").contains("BloodPressure");
                        if is_bp {
                            let sys = parts.iter().find(|p| p.systolic);
                            let dia = parts.iter().find(|p| !p.systolic);
                            if let (Some(s), Some(d)) = (sys, dia) {
                                correlated_keys.insert(s.key());
                                correlated_keys.insert(d.key());
                                emit_bp(&mut out, s, d, true);
                            } else {
                                out.skipped_records += 1;
                            }
                        }
                    }
                } else if !tag.self_closing {
                    correlation = Some((tag.attrs.clone(), Vec::new()));
                }
            }
            "Workout" => {
                if tag.closing {
                    if let Some(w) = workout.take() {
                        finish_workout(&mut out, &w);
                    }
                } else if tag.self_closing {
                    let w = WorkoutBuilder {
                        attrs: tag.attrs.clone(),
                        avg_hr: None,
                        max_hr: None,
                        energy_kcal: None,
                        distance_m: None,
                    };
                    finish_workout(&mut out, &w);
                } else {
                    workout = Some(WorkoutBuilder {
                        attrs: tag.attrs.clone(),
                        avg_hr: None,
                        max_hr: None,
                        energy_kcal: None,
                        distance_m: None,
                    });
                }
            }
            "WorkoutStatistics" if !tag.closing => {
                if let Some(w) = &mut workout {
                    let styp = attr(&tag.attrs, "type");
                    let unit = attr(&tag.attrs, "unit").to_string();
                    let num = |key: &str| attr(&tag.attrs, key).trim().parse::<f64>().ok();
                    if styp.contains("HeartRate") {
                        if w.avg_hr.is_none() {
                            w.avg_hr = num("average");
                        }
                        if w.max_hr.is_none() {
                            w.max_hr = num("maximum");
                        }
                    } else if styp.contains("ActiveEnergyBurned")
                        || styp.contains("TotalEnergyBurned")
                    {
                        if let Some(v) = num("sum") {
                            if let Ok(conv) = validate_sample(HealthSample {
                                id: String::new(),
                                kind: HealthKind::ActiveEnergy,
                                start_at: "2020-01-01T00:00:00Z".to_string(),
                                end_at: None,
                                value: v,
                                value2: None,
                                unit: unit.clone(),
                                source: String::new(),
                                external_id: None,
                                note: String::new(),
                            }) {
                                w.energy_kcal = Some(conv.value);
                            }
                        }
                    } else if styp.contains("Distance") {
                        if let Some(v) = num("sum") {
                            if let Ok(conv) = validate_sample(HealthSample {
                                id: String::new(),
                                kind: HealthKind::Distance,
                                start_at: "2020-01-01T00:00:00Z".to_string(),
                                end_at: None,
                                value: v,
                                value2: None,
                                unit: unit.clone(),
                                source: String::new(),
                                external_id: None,
                                note: String::new(),
                            }) {
                                w.distance_m = Some(conv.value);
                            }
                        }
                    }
                }
            }
            "ActivitySummary" if !tag.closing => {
                let date_raw = attr(&tag.attrs, "dateComponents");
                let date = if date_raw.len() >= 10 {
                    &date_raw[..10]
                } else {
                    attr(&tag.attrs, "startDate")
                };
                let date = timestamp_date(date).unwrap_or_else(|| date.to_string());
                let f = |key: &str| attr(&tag.attrs, key).trim().parse::<f64>().unwrap_or(0.0);
                if date_to_day_number(&date).is_some() {
                    out.activity_summaries.push(DayActivity {
                        date,
                        move_kcal: f("activeEnergyBurned"),
                        exercise_min: f("appleExerciseTime"),
                        stand_hours: f("appleStandHours"),
                        steps: 0,
                    });
                } else {
                    out.skipped_records += 1;
                }
            }
            name if !tag.closing
                && [
                    "Electrocardiogram",
                    "ECG",
                    "Audiogram",
                    "ClinicalRecord",
                    "VisionPrescription",
                    "Me",
                ]
                .contains(&name) =>
            {
                *out.skipped_types.entry(format!("<{}>", name)).or_insert(0) += 1;
            }
            _ => {}
        }
    }
    if let Some(w) = workout.take() {
        finish_workout(&mut out, &w);
    }

    // Pair standalone systolic/diastolic rows (same start+source) that were
    // not already emitted through a Correlation.
    let mut used = vec![false; bp_parts.len()];
    for i in 0..bp_parts.len() {
        if used[i] || !bp_parts[i].systolic {
            continue;
        }
        if correlated_keys.contains(&bp_parts[i].key()) {
            used[i] = true;
            continue;
        }
        if let Some(j) = bp_parts
            .iter()
            .enumerate()
            .find(|(j, p)| {
                !used[*j]
                    && !p.systolic
                    && p.start_at == bp_parts[i].start_at
                    && p.source == bp_parts[i].source
            })
            .map(|(j, _)| j)
        {
            if correlated_keys.contains(&bp_parts[j].key()) {
                used[i] = true;
                used[j] = true;
                continue;
            }
            used[i] = true;
            used[j] = true;
            let (s, d) = (bp_parts[i].clone(), bp_parts[j].clone());
            emit_bp(&mut out, &s, &d, false);
        }
    }
    out.skipped_records += used.iter().filter(|u| !**u).count() as u64;

    // Group sleep stages into sessions: a new session starts when the next
    // stage begins more than 3 hours after the current group's last end.
    raw_stages.sort_by(|a, b| a.start_at.cmp(&b.start_at));
    let mut group: Vec<RawStage> = Vec::new();
    let flush = |group: &mut Vec<RawStage>, out: &mut AppleHealthImport| {
        if group.is_empty() {
            return;
        }
        let start_at = group.first().unwrap().start_at.clone();
        let end_at = group
            .iter()
            .map(|s| s.end_at.clone())
            .max()
            .unwrap_or_else(|| start_at.clone());
        let source = group.first().map(|s| s.source.clone()).unwrap_or_default();
        let stages: Vec<SleepStage> = group
            .iter()
            .map(|s| SleepStage {
                stage: s.stage,
                start_at: s.start_at.clone(),
                end_at: s.end_at.clone(),
            })
            .collect();
        let session = SleepSession {
            id: String::new(),
            start_at,
            end_at,
            stages,
            source,
            is_nap: false,
            external_id: None,
            note: String::new(),
        };
        let mut session = session;
        session.external_id = Some(format!(
            "apple:sleep:{}:{}:{}",
            session.start_at,
            session.end_at,
            session.stages.len()
        ));
        if validate_sleep_session(session.clone()).is_ok() {
            out.sleep_sessions.push(session);
        } else {
            out.skipped_records += 1;
        }
        group.clear();
    };
    for st in raw_stages {
        let new_group = match group.last() {
            None => false,
            Some(last) => {
                let (a, b) = (parse_timestamp(&last.end_at), parse_timestamp(&st.start_at));
                matches!((a, b), (Some(x), Some(y)) if y > x + 3 * 3600)
            }
        };
        if new_group {
            flush(&mut group, &mut out);
        }
        group.push(st);
    }
    flush(&mut group, &mut out);
    out
}

fn finish_workout(out: &mut AppleHealthImport, w: &WorkoutBuilder) {
    let start_at = apple_date_to_iso(attr(&w.attrs, "startDate"));
    let end_at = apple_date_to_iso(attr(&w.attrs, "endDate"));
    if !valid_timestamp(&start_at) || !valid_timestamp(&end_at) {
        out.skipped_records += 1;
        return;
    }
    let activity_type = canonical_activity_type(attr(&w.attrs, "workoutActivityType"));
    let source = attr(&w.attrs, "sourceName").to_string();
    let mut distance_m = w.distance_m;
    if distance_m.is_none() {
        if let Ok(v) = attr(&w.attrs, "totalDistance").trim().parse::<f64>() {
            let unit = attr(&w.attrs, "totalDistanceUnit");
            if let Ok(conv) = validate_sample(HealthSample {
                id: String::new(),
                kind: HealthKind::Distance,
                start_at: "2020-01-01T00:00:00Z".to_string(),
                end_at: None,
                value: v,
                value2: None,
                unit: unit.to_string(),
                source: String::new(),
                external_id: None,
                note: String::new(),
            }) {
                distance_m = Some(conv.value);
            }
        }
    }
    let mut energy_kcal = w.energy_kcal;
    if energy_kcal.is_none() {
        if let Ok(v) = attr(&w.attrs, "totalEnergyBurned").trim().parse::<f64>() {
            let unit = attr(&w.attrs, "totalEnergyBurnedUnit");
            if let Ok(conv) = validate_sample(HealthSample {
                id: String::new(),
                kind: HealthKind::ActiveEnergy,
                start_at: "2020-01-01T00:00:00Z".to_string(),
                end_at: None,
                value: v,
                value2: None,
                unit: if unit.is_empty() {
                    "kcal".to_string()
                } else {
                    unit.to_string()
                },
                source: String::new(),
                external_id: None,
                note: String::new(),
            }) {
                energy_kcal = Some(conv.value);
            }
        }
    }
    let workout = HealthWorkout {
        id: String::new(),
        activity_type: if activity_type.is_empty() {
            "workout".to_string()
        } else {
            activity_type
        },
        start_at: start_at.clone(),
        end_at,
        source: source.clone(),
        external_id: Some(format!(
            "apple:workout:{}:{}:{}:{}",
            start_at,
            end_at_unused(&w.attrs),
            source,
            attr(&w.attrs, "workoutActivityType")
        )),
        energy_kcal,
        distance_m,
        avg_heart_rate_bpm: w.avg_hr,
        max_heart_rate_bpm: w.max_hr,
        rpe: None,
        note: String::new(),
    };
    match validate_workout(workout) {
        Ok(v) => out.workouts.push(v),
        Err(_) => out.skipped_records += 1,
    }
}

fn end_at_unused(attrs: &BTreeMap<String, String>) -> String {
    apple_date_to_iso(attr(attrs, "endDate"))
}

// ---------------- tests ----------------
#[cfg(test)]
mod tests {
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
}
