#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used)]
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
