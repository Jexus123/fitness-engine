//! Unified health domain (v0.4): see submodules time, kinds, sample, sleep,
//! workout, characteristics, summary, trends, flags and apple_xml (FND-01
//! split of the former single health.rs; public API unchanged).

pub mod apple_xml;
pub mod characteristics;
pub mod flags;
pub mod kinds;
pub mod kinds_info;
pub mod kinds_info2;
pub mod sample;
pub mod sleep;
pub mod summary;
pub mod time;
pub mod trends;
pub mod workout;

#[cfg(test)]
mod tests;

pub use apple_xml::{apple_date_to_iso, parse_apple_health_xml, AppleHealthImport};
pub use characteristics::{validate_characteristics, HealthCharacteristics};
pub(crate) use time::valid_timestamp;
pub use flags::{range_flags, HealthFlag};
pub use kinds::{all_kinds, kind_from_external, Aggregation, HealthKind, KindInfo};
pub use sample::{validate_sample, HealthSample};
pub use sleep::{validate_sleep_session, SleepSession, SleepStage, SleepStageKind};
pub use summary::{daily_series, summarize_kind, KindSummary};
pub use time::{add_days, parse_timestamp, timestamp_date};
pub use trends::{all_days, day_summary, trend_for_kind, DayHealthSummary, HealthTrend};
pub use workout::{
    canonical_activity_type, validate_workout, HealthWorkout,
};
