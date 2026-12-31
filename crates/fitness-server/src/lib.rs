//! fitness-server library (FND-07): the HTTP server split into
//! `config`, `common`, `db` (pool/migrations/repositories),
//! `middleware` (auth/CSRF, rate limiting, security headers),
//! `routes`, `xen_mcp` (XEN adapters + MCP), and `app::build_app`.
//! The binary in `main.rs` is a thin wrapper around this library.

#![forbid(unsafe_code)]
// FND-04 gating decision (v0.11, documented in CHANGELOG): the engine
// crates deny clippy::unwrap_used/expect_used in lib code (tests exempt
// via clippy.toml). This server lib is explicitly allow-listed for
// v0.11: the FND-07 split carried ~39 legacy unwrap/expect sites in
// DB/session plumbing; removing them is tracked follow-up work, not
// attempted inside the split slice.
#![allow(clippy::unwrap_used, clippy::expect_used)]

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
