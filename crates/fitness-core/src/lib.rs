#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used)]
// Item 27 pedantic allow-list: #[must_use] candidates are an API-design
// decision made per public fn (doc'd where added), not a per-getter
// lint, and SI unit conversions cast deliberately — every cast site is
// range-checked by its own validation and property tests.
#![allow(
    clippy::must_use_candidate,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_lossless,
    clippy::cast_possible_wrap
)]
//! fitness-core: a pure-rust fitness engine.
//!
//! One engine, no I/O, no UI: exercise catalogue, workout tree model
//! (programs/weeks/days/sessions/blocks/exercises/sets with sequential,
//! superset, circuit, AMRAP and EMOM blocks), weekday + rotation scheduling,
//! plan generation with volume landmarks and deloads, guided-session pacing
//! with auto-fill, PR / 1RM / plate / warm-up / rest-timer performance tools,
//! Apple-Fitness-style activity rings, trends, streaks and awards, and
//! Strong/Hevy + openGym-catalogue importers, password/session accounts with a passkey-ready credential store (auth.rs), the unified health
//! engine with insights (health.rs/insights.rs), and the XEN-native sensor/HAL adapter layer (`xen_sensor.rs`) that feeds sensor records and
//! health samples from XEN device buses. fitness-engine targets XEN OS only; there are no iOS/Android shells.

// FND-02: fitness-core is now a facade crate. The engine logic lives in
// the xh-* crates (xh-model, xh-strength, xh-health, xh-insights,
// xh-cardio, xh-sync); these module declarations keep every historical
// `fitness_core::<module>::<item>` path working unchanged.
pub mod auth {
    pub use xh_health::auth::*;
}
pub mod catalog {
    pub use xh_strength::catalog::*;
}
pub mod engine {
    pub use xh_strength::engine::*;
}
pub mod health {
    pub use xh_health::health::*;
}
pub mod import {
    pub use xh_strength::import::*;
}
pub mod insights {
    pub use xh_insights::insights::*;
}
pub mod model {
    pub use xh_model::model::*;
}
pub mod performance {
    pub use xh_strength::performance::*;
}
pub mod progress {
    pub use xh_strength::progress::*;
}
pub mod rings {
    pub use xh_strength::rings::*;
}
pub mod routines {
    pub use xh_strength::routines::*;
}
pub mod sync {
    pub use xh_sync::sync::*;
}
pub mod xen_sensor {
    pub use xh_insights::xen_sensor::*;
}
pub mod zones {
    pub use xh_cardio::zones::*;
}

pub use xh_model::{new_ulid, Date, HealthError, Timestamp};

pub use auth::{
    argon2_params_in_hash, authenticate_account, authorize_profile, constant_time_eq,
    dummy_argon2_hash, dummy_password_hash, hash_password, hash_password_argon2,
    hash_session_token, hex_decode, hex_encode, iterations_in_hash, new_profile_id,
    normalize_email, password_hash_needs_upgrade, pbkdf2_sha256, register_account, session_expiry,
    session_is_valid, session_token_from_entropy, sha256_hex, validate_password, verify_password,
    verify_password_any, verify_password_argon2, Argon2Params, AuthError, Credential,
    CredentialStore, UserAccount, ARGON2_TEST_PARAMS, DEFAULT_PBKDF2_ITERATIONS, LEGACY_PROFILE_ID,
    PASSWORD_MIN_LEN, SESSION_ABSOLUTE_TTL_SECS, SESSION_IDLE_TTL_SECS, SESSION_TTL_SECS,
};
pub use catalog::{
    apply_media_base, apply_media_base_to_exercise, exercise_media_urls, import_opengym_json,
    opengym_media_refs, search_catalog, seed_catalog,
};
pub use engine::{
    all_landmarks, generate_plan, volume_landmarks, weekly_volume, Experience, GeneratedPlan, Goal,
    GuidedSession, PlanRequest,
};
pub use health::{
    add_days as health_add_days, all_days, all_kinds, apple_date_to_iso, canonical_activity_type,
    daily_series, day_summary, kind_from_external, parse_apple_health_xml, parse_timestamp,
    range_flags, summarize_kind, timestamp_date, trend_for_kind, validate_characteristics,
    validate_sample, validate_sleep_session, validate_workout, Aggregation, AppleHealthImport,
    DayHealthSummary, HealthCharacteristics, HealthFlag, HealthKind, HealthSample, HealthTrend,
    HealthWorkout, KindInfo, KindSummary, SleepSession, SleepStage, SleepStageKind,
};
pub use import::parse_strong_hevy_csv;
pub use model::{
    date_to_day_number, date_weekday, day_number_to_date, Block, Equipment, ExecutionMode,
    Exercise, ExerciseEntry, MediaRef, Muscle, Schedule, Session, SetKind, WorkoutSet,
};
pub use performance::{
    brzycki_1rm, detect_prs, epley_1rm, next_weight, plate_calculator, progression_advice,
    progression_jump, warmup_sets, ProgressionAdvice, ProgressionSystem, RestTimer,
    ONE_RM_TOO_MANY_REPS_NOTE,
};
pub use rings::{
    active_kcal_estimate, compute_rings, current_streak, current_streak_as_of,
    current_streak_scheduled_as_of, evaluate_awards, evaluate_awards_scheduled, kcal_estimate,
    trend_comparison, Award, DayActivity, RingGoals, Rings, Trend, WeeklyRingGoals,
};

pub use progress::{
    all_one_rm_curves, body_weight_chart, body_weight_stats, muscle_map, one_rm_curve,
    structural_balance, year_heatmap, BodyWeightEntry, BodyWeightGoal, BodyWeightPoint,
    BodyWeightStats, HeatCell, MuscleMap, MuscleMapEntry, OneRmPoint, StructuralBalanceRow,
};
pub use routines::{
    routine_session, starter_routine, starter_routines, RoutineDay, StarterRoutine,
};
pub use sync::{
    generate_pairing_code, merge_docs, merge_field_level, merge_json, pairing_code_matches,
    SyncConflict, SyncDoc,
};

pub use insights::{
    adherence, assessment_band, bp_protocol, build_insights, correlations, crisis_line_for_locale,
    cycle_analysis, daniels_gilbert_cost_ml_kg_min, daniels_gilbert_pct, daniels_gilbert_time_min,
    evaluate_goals, glucose_tir, hearing_dose, lab_trends, longevity, mobility_trends,
    personal_baselines, race_predictor, race_predictor_from_workouts, readiness,
    resting_hr_baseline, riegel_time_min, rule_insights, sleep_consistency, sleep_score_for,
    sleep_scores, sleep_vitals, training_load, training_load_with_context, validate_assessment,
    validate_dose, validate_goal, validate_lab, validate_medication, validate_sensor_record,
    Adherence, Baseline, BodyCompTrend, BpProtocol, Correlation, Coverage, CycleAnalysis,
    GlucoseTir, GoalStatus, HealthGoal, HearingDose, Insight, InsightsReport, LabResult, LabTrend,
    LongevityCategory, LongevityReport, Medication, MedicationDose, MentalAssessment,
    MobilityTrend, OvulationEstimate, RacePrediction, RacePredictor, Readiness,
    ReadinessContributor, SensorRecord, SleepConsistency, SleepScore, SleepVitals, TrainingLoad,
    CRISIS_LINES, PHQ9_SAFETY_MESSAGE, SENSOR_PROVENANCES, SENSOR_RECORD_KINDS,
};
pub use zones::{
    heart_rate_zones, hr_max_estimate, time_in_zones, zone_for_hr, HeartRateZone, HeartZones,
    HrMaxFormula,
};

pub use xen_sensor::{
    capability_report, make_health_sample, make_sensor_record, SensorCapability,
    XenCapabilityReport, XenHalProbe, XenProvider, XenSampleRequest, XenSensorRequest,
    XEN_PROVIDERS,
};
