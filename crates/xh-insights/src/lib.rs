#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used)]
//! xh-insights: derived health insights over `xh-health` records plus
//! the XEN sensor/HAL adapter contracts (FND-02) that feed sensor
//! records and health samples from device buses. Pure logic (G-08).

pub mod insights;
pub mod xen_sensor;
