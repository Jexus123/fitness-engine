#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used)]
//! xh-coach: foundation crate created by the FND-02 workspace split so
//! on-device coach/AI items have a home with the right licence and dependency rules
//! (G-08). The domain implementation lands in its brief version; until
//! then this crate intentionally exposes only its name.

/// Crate name, for diagnostics and MCP `serverInfo`.
pub const CRATE_NAME: &str = "xh-coach";
