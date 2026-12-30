//! fitness-core: a pure-rust fitness engine.
//!
//! One engine, no I/O, no UI: exercise catalogue, workout tree model
//! (programs/weeks/days/sessions/blocks/exercises/sets with sequential,
//! superset, circuit, AMRAP and EMOM blocks), weekday + rotation scheduling,
//! plan generation with volume landmarks and deloads, guided-session pacing
//! with auto-fill, PR / 1RM / plate / warm-up / rest-timer performance tools,
//! Apple-Fitness-style activity rings, trends, streaks and awards, and
//! Strong/Hevy + openGym-catalogue importers. The JSON shape is the
//! cross-language contract for future UniFFI native shells (iOS/Android/watch).

pub mod catalog;
pub mod engine;
pub mod import;
pub mod model;
pub mod performance;
pub mod rings;

pub use catalog::{import_opengym_json, search_catalog, seed_catalog};
pub use engine::{
    all_landmarks, generate_plan, volume_landmarks, weekly_volume, Experience, GeneratedPlan,
    Goal, GuidedSession, PlanRequest,
};
pub use import::parse_strong_hevy_csv;
pub use model::{
    date_to_day_number, date_weekday, Block, Equipment, Exercise, ExecutionMode, Muscle, Schedule,
    Session, SetKind, WorkoutSet,
};
pub use performance::{
    brzycki_1rm, detect_prs, epley_1rm, next_weight, plate_calculator, warmup_sets, RestTimer,
};
pub use rings::{
    compute_rings, current_streak, evaluate_awards, kcal_estimate, trend_comparison, Award,
    DayActivity, RingGoals, Rings, Trend,
};
