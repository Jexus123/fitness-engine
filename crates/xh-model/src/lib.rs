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
//! xh-model: shared types (FND-02/03/04/09). The workout tree model,
//! typed SI units, typed timestamps, the typed `HealthError` enum and
//! ULID generation. No I/O, no async, no unsafe (G-01/G-02/G-12).

pub mod error;
pub mod ids;
pub mod model;
pub mod time;
pub mod units;

pub use error::HealthError;
pub use ids::new_ulid;
pub use time::{civil_from_days, days_from_civil, days_in_month, Date, Timestamp};
pub use units::{
    celsius_to_fahrenheit, fahrenheit_to_celsius, kg_to_lb, lb_to_kg, meters_to_miles,
    mg_dl_to_mmol_l, miles_to_meters, mmol_l_to_mg_dl, Bpm, Celsius, Kcal, Kg, Meters,
    MetersPerSecond, Millis, MmolL, Seconds, Watts,
};
