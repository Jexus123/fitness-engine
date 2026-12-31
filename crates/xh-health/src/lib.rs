#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used)]
//! xh-health: password/session accounts (Argon2id + legacy PBKDF2
//! verify), the unified health domain (kinds, samples, sleep, workouts,
//! characteristics, summaries/trends/flags, Apple XML import) (FND-02).
//! No I/O beyond hashing; storage stays in the server.

pub mod auth;
pub mod health;
