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
    clippy::cast_possible_wrap,
    // Structural pedantic classes for this crate (item 27): error docs are
    // carried by the HealthError/AuthError types themselves, long fns here
    // are the XML/import parsers split only by FND-01 file layout, count ->
    // f64 casts are over in-memory sample counts far below 2^52, and the
    // remaining classes are single-site judgement calls.
    clippy::missing_errors_doc,
    clippy::too_many_lines,
    clippy::cast_precision_loss,
    clippy::trivially_copy_pass_by_ref,
    clippy::many_single_char_names
)]
//! xh-health: password/session accounts (Argon2id + legacy PBKDF2
//! verify), the unified health domain (kinds, samples, sleep, workouts,
//! characteristics, summaries/trends/flags, Apple XML import) (FND-02).
//! No I/O beyond hashing; storage stays in the server.

pub mod auth;
pub mod health;
