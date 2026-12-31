//! MCP + XEN adapter routes (FND-07 layout): the implementation lives
//! in `crate::xen_mcp` (split into mod/handlers and tools), this module
//! is the route-facing surface used by `app::build_app`.

pub use crate::xen_mcp::{
    mcp_handler, mcp_info_handler, xen_capabilities_handler, xen_health_sample_collect_handler,
    xen_sensor_collect_handler,
};
