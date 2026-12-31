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
//! xh-mcp: foundation crate created by the FND-02 workspace split so
//! transport-agnostic MCP tool definitions and dispatch have a home with the right licence and dependency rules
//! (G-08). The domain implementation lands in its brief version; until
//! then this crate intentionally exposes only its name.

/// Crate name, for diagnostics and MCP `serverInfo`.
pub const CRATE_NAME: &str = "xh-mcp";
