#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used)]
//! xh-cardio: heart-rate zone maths (CAR items, FND-02). Tanaka/HUNT
//! HRmax estimates, never 220-age; Karvonen zones on heart-rate
//! reserve. Pure logic (G-08).

pub mod zones;
