#![forbid(unsafe_code)]
//! xh-health: password/session accounts (Argon2id + legacy PBKDF2
//! verify), the unified health domain (kinds, samples, sleep, workouts,
//! characteristics, summaries/trends/flags, Apple XML import) (FND-02).
//! No I/O beyond hashing; storage stays in the server.

pub mod auth;
pub mod health;
