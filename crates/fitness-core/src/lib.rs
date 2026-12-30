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
pub mod progress;
pub mod rings;
pub mod routines;
pub mod sync;

pub use catalog::{
    apply_media_base, apply_media_base_to_exercise, exercise_media_urls, import_opengym_json,
    opengym_media_refs, search_catalog, seed_catalog,
};
pub use engine::{
    all_landmarks, generate_plan, volume_landmarks, weekly_volume, Experience, GeneratedPlan,
    Goal, GuidedSession, PlanRequest,
};
pub use import::parse_strong_hevy_csv;
pub use model::{
    date_to_day_number, date_weekday, day_number_to_date, Block, Equipment, Exercise,
    ExerciseEntry, ExecutionMode, MediaRef, Muscle, Schedule, Session, SetKind, WorkoutSet,
};
pub use performance::{
    brzycki_1rm, detect_prs, epley_1rm, next_weight, plate_calculator, progression_advice,
    progression_jump, warmup_sets, ProgressionAdvice, ProgressionSystem, RestTimer,
};
pub use rings::{
    compute_rings, current_streak, evaluate_awards, kcal_estimate, trend_comparison, Award,
    DayActivity, RingGoals, Rings, Trend,
};

pub use progress::{
    all_one_rm_curves, body_weight_chart, body_weight_stats, muscle_map, one_rm_curve,
    structural_balance, year_heatmap, BodyWeightEntry, BodyWeightGoal, BodyWeightPoint,
    BodyWeightStats, HeatCell, MuscleMap, MuscleMapEntry, OneRmPoint, StructuralBalanceRow,
};
pub use routines::{routine_session, starter_routine, starter_routines, RoutineDay, StarterRoutine};
pub use sync::{
    generate_pairing_code, merge_docs, merge_field_level, merge_json, pairing_code_matches,
    SyncConflict, SyncDoc,
};
