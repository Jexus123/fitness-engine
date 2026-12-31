//! fitness-server library (FND-07): the HTTP server split into
//! `config`, `common`, `db` (pool/migrations/repositories),
//! `middleware` (auth/CSRF, rate limiting, security headers),
//! `routes`, `xen_mcp` (XEN adapters + MCP), and `app::build_app`.
//! The binary in `main.rs` is a thin wrapper around this library.

#![forbid(unsafe_code)]
// FND-04 (fix item 3): unwrap/expect are denied in server lib code too
// (tests exempt via clippy.toml; only `main.rs` may expect()).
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
    // long fns are the route handlers and MCP tool dispatchers, and
    // count -> f64 casts are over in-memory row counts far below 2^52.
    clippy::missing_errors_doc,
    clippy::too_many_lines,
    clippy::cast_precision_loss
)]

pub mod app;
pub mod common;
pub mod config;
pub mod db;
pub mod middleware;
pub mod routes;
pub mod xen_mcp;

pub use app::build_app;
pub use config::Config;
pub use db::AppState;
