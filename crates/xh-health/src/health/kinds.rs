use serde::{Deserialize, Serialize};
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
    /// Apple `HealthKit` identifier, when one exists.
    pub apple: Option<String>,
    /// Android Health Connect record name, when one exists.
    pub health_connect: Option<String>,
    /// Huawei Health Service Kit data-type constant, when one exists.
    pub huawei: Option<String>,
    pub min: f64,
    pub max: f64,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn ki(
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
        apple: apple.map(std::string::ToString::to_string),
        health_connect: hc.map(std::string::ToString::to_string),
        huawei: hw.map(std::string::ToString::to_string),
        min,
        max,
    }
}

impl HealthKind {
    pub fn as_str(&self) -> &'static str {
        use HealthKind::{
            ActiveEnergy, AtrialFibrillationBurden, BasalBodyTemperature, BasalEnergy,
            BloodGlucose, BloodPressure, BodyFatPercent, BodyMass, BodyMassIndex, BodyTemperature,
            BodyWaterMass, BoneMass, CervicalMucus, Contraception, CyclingCadence,
            CyclingFunctionalThresholdPower, CyclingPower, CyclingSpeed, DietaryCaffeine,
            DietaryCalcium, DietaryCarbohydrates, DietaryEnergy, DietaryFat, DietaryFiber,
            DietaryIron, DietaryPotassium, DietaryProtein, DietarySodium, DietarySugar,
            DietaryVitaminC, Distance, Electrocardiogram, ElevationGained,
            EnvironmentalAudioExposure, ExerciseTime, FlightsClimbed, HeadphoneAudioExposure,
            HeartRate, HeartRateRecoveryOneMinute, Height, HrvRmssd, HrvSdnn, Hydration, Lactation,
            LeanBodyMass, Menopause, MenstruationFlow, MindfulMinutes, OvulationTest,
            OxygenSaturation, Perimenopause, Power, PregnancyTest, ProgesteroneTest, PushCount,
            RespiratoryRate, RestingHeartRate, RunningCadence, RunningGroundContactTime,
            RunningPower, RunningSpeed, RunningStrideLength, RunningVerticalOscillation,
            SexualActivity, SixMinuteWalkDistance, SkinTemperature, SleepingWristTemperature,
            Speed, StairAscentSpeed, StairDescentSpeed, StandTime, StateOfMind, Steps, Stress,
            SwimmingStrokeCount, TotalEnergy, Vo2Max, WaistCircumference, WalkingAsymmetryPercent,
            WalkingDoubleSupportPercent, WalkingSpeed, WalkingSteadiness, WalkingStepLength,
        };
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
        super::kinds_info::info_first(self)
            .or_else(|| super::kinds_info2::info_second(self))
            .unwrap_or_else(|| {
                ki(
                    *self,
                    self.as_str(),
                    "",
                    Aggregation::Latest,
                    None,
                    None,
                    None,
                    0.0,
                    0.0,
                )
            })
    }
}

pub fn all_kinds() -> Vec<HealthKind> {
    use HealthKind::{
        ActiveEnergy, AtrialFibrillationBurden, BasalBodyTemperature, BasalEnergy, BloodGlucose,
        BloodPressure, BodyFatPercent, BodyMass, BodyMassIndex, BodyTemperature, BodyWaterMass,
        BoneMass, CervicalMucus, Contraception, CyclingCadence, CyclingFunctionalThresholdPower,
        CyclingPower, CyclingSpeed, DietaryCaffeine, DietaryCalcium, DietaryCarbohydrates,
        DietaryEnergy, DietaryFat, DietaryFiber, DietaryIron, DietaryPotassium, DietaryProtein,
        DietarySodium, DietarySugar, DietaryVitaminC, Distance, Electrocardiogram, ElevationGained,
        EnvironmentalAudioExposure, ExerciseTime, FlightsClimbed, HeadphoneAudioExposure,
        HeartRate, HeartRateRecoveryOneMinute, Height, HrvRmssd, HrvSdnn, Hydration, Lactation,
        LeanBodyMass, Menopause, MenstruationFlow, MindfulMinutes, OvulationTest, OxygenSaturation,
        Perimenopause, Power, PregnancyTest, ProgesteroneTest, PushCount, RespiratoryRate,
        RestingHeartRate, RunningCadence, RunningGroundContactTime, RunningPower, RunningSpeed,
        RunningStrideLength, RunningVerticalOscillation, SexualActivity, SixMinuteWalkDistance,
        SkinTemperature, SleepingWristTemperature, Speed, StairAscentSpeed, StairDescentSpeed,
        StandTime, StateOfMind, Steps, Stress, SwimmingStrokeCount, TotalEnergy, Vo2Max,
        WaistCircumference, WalkingAsymmetryPercent, WalkingDoubleSupportPercent, WalkingSpeed,
        WalkingSteadiness, WalkingStepLength,
    };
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
/// "apple" (`HKQuantityTypeIdentifier`… or the short name), "`health_connect`"
/// (Record class names like "`StepsRecord`") or "huawei"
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
                    .is_some_and(|a| a == ext || a.ends_with(bare))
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
