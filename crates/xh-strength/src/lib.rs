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
    // Structural classes (item 27): error docs live on the error types,
    // long fns are the rule/report engines, sample-count casts are far
    // below 2^52, and bool-heavy structs mirror the wire/record formats.
    clippy::cast_precision_loss,
    clippy::missing_errors_doc,
    clippy::too_many_lines,
    clippy::struct_excessive_bools
)]
//! xh-strength: catalogue, workout engine, importers, performance
//! maths, progress/PRs, activity rings and routines (FND-02). Pure
//! logic over `xh-model` types; no I/O crates (G-08).

pub mod catalog;
pub mod engine;
pub mod import;
pub mod performance;
pub mod progress;
pub mod rings;
pub mod routines;
