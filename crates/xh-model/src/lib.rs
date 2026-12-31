#![forbid(unsafe_code)]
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
    celsius_to_fahrenheit, fahrenheit_to_celsius, kg_to_lb, lb_to_kg, mg_dl_to_mmol_l,
    meters_to_miles, miles_to_meters, mmol_l_to_mg_dl, Bpm, Celsius, Kcal, Kg, Meters,
    MetersPerSecond, Millis, MmolL, Seconds, Watts,
};
