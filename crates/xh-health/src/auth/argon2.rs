//! Argon2id password hashing (SEC-01). The engine never reads process
//! environment (G-11): callers pass [`Argon2Params`] in.

use super::pbkdf2::verify_password;
use super::AuthError;

// ---------- Argon2id password hashing (SEC-01) ----------

/// OWASP 2023 Argon2id parameters for production password hashing:
/// m = 19,456 KiB, t = 2, p = 1. The encoded PHC string is
/// `$argon2id$v=19$m=19456,t=2,p=1$<salt>$<hash>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Argon2Params {
    /// Memory in kibibytes.
    pub m_kib: u32,
    /// Iterations (time cost).
    pub t: u32,
    /// Parallelism (lanes).
    pub p: u32,
}

impl Default for Argon2Params {
    fn default() -> Self {
        Argon2Params {
            m_kib: 19_456,
            t: 2,
            p: 1,
        }
    }
}

/// Fast parameters for tests and debug builds only (m = 256 KiB, t = 1),
/// so the debug register path returns 201 in under a second; release
/// builds never select these unless the operator sets the env override.
/// Formula: none (parameter choice), reference OWASP Password Storage
/// Cheat Sheet 2023.
pub const ARGON2_TEST_PARAMS: Argon2Params = Argon2Params {
    m_kib: 256,
    t: 1,
    p: 1,
};

/// Hash `password` with Argon2id using `salt` (16 random bytes from the
/// caller). Encoded PHC string:
///
/// `$argon2id$v=19$m=<m>,t=<t>,p=<p>$<salt b64>$<hash b64>`.
///
/// Verify legacy `pbkdf2-sha256$...` hashes with [`verify_password`]
/// and [`password_hash_needs_upgrade`] to decide on rehashing.
pub fn hash_password_argon2(
    password: &str,
    salt: &[u8],
    params: &Argon2Params,
) -> Result<String, AuthError> {
    use argon2::password_hash::{PasswordHasher, SaltString};
    use argon2::{Algorithm, Argon2, Params, Version};
    let salt_string = SaltString::encode_b64(salt).map_err(|_| AuthError::MalformedHash)?;
    let argon_params = Params::new(params.m_kib, params.t, params.p, None)
        .map_err(|_| AuthError::MalformedHash)?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, argon_params);
    argon
        .hash_password(password.as_bytes(), &salt_string)
        .map(|h| h.to_string())
        .map_err(|_| AuthError::MalformedHash)
}

/// Verify `password` against an Argon2id PHC string. The cost parameters
/// come from the encoded hash itself, so hashes minted at older defaults
/// still verify (and can then be upgraded).
pub fn verify_password_argon2(password: &str, encoded: &str) -> bool {
    use argon2::password_hash::{PasswordHash, PasswordVerifier};
    use argon2::Argon2;
    let Ok(parsed) = PasswordHash::new(encoded) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

/// Verify a password against either supported hash format: Argon2id PHC
/// strings (current) or legacy `pbkdf2-sha256$...` strings (pre-v0.11
/// accounts). This is what login uses; [`hash_password`] still mints
/// PBKDF2 for the unit-tested core account helpers.
pub fn verify_password_any(password: &str, encoded: &str) -> bool {
    if encoded.starts_with("$argon2id$") {
        verify_password_argon2(password, encoded)
    } else {
        verify_password(password, encoded)
    }
}

/// Parse `(m_kib, t, p)` out of an Argon2id PHC string such as
/// `$argon2id$v=19$m=19456,t=2,p=1$...`. Returns `None` when malformed.
pub fn argon2_params_in_hash(encoded: &str) -> Option<(u32, u32, u32)> {
    let rest = encoded.strip_prefix("$argon2id$")?;
    let mut found: Option<(u32, u32, u32)> = None;
    for seg in rest.split('$') {
        if seg.starts_with("m=") {
            let mut m = None;
            let mut t = None;
            let mut p = None;
            for part in seg.split(',') {
                let (k, v) = part.split_once('=')?;
                let n: u32 = v.parse().ok()?;
                match k {
                    "m" => m = Some(n),
                    "t" => t = Some(n),
                    "p" => p = Some(n),
                    _ => {}
                }
            }
            found = Some((m?, t?, p.unwrap_or(1)));
        }
    }
    found
}

/// True when `encoded` should be replaced on next successful login:
/// any legacy PBKDF2 (or unrecognized) hash, or an Argon2id hash whose
/// memory `m` or time `t` (or lanes `p`) is below the caller-configured
/// parameters. Comparing against the configured parameters — not the
/// production defaults — means a deliberately lowered server config is
/// stable (no rehash on every login) while a hash minted with a lower
/// `t` than configured is still upgraded.
pub fn password_hash_needs_upgrade(encoded: &str, configured: &Argon2Params) -> bool {
    match argon2_params_in_hash(encoded) {
        Some((m, t, p)) => m < configured.m_kib || t < configured.t || p < configured.p,
        None => true,
    }
}

/// A well-formed dummy Argon2id hash so login can spend the same
/// Argon2id cost when the email does not exist (timing defence parity
/// with `dummy_password_hash`). Servers compute this once at startup
/// and reuse the stored value rather than rehashing per request.
pub fn dummy_argon2_hash(params: &Argon2Params) -> String {
    hash_password_argon2("dummy-password-that-never-matches", &[7u8; 16], params)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::pbkdf2::{hash_password, DEFAULT_PBKDF2_ITERATIONS};

    #[test]
    fn argon2_round_trip_and_legacy_upgrade_detection() {
        let params = ARGON2_TEST_PARAMS;
        let encoded = hash_password_argon2("correct horse battery", &[42u8; 16], &params).unwrap();
        assert!(
            encoded.starts_with("$argon2id$v=19$m=256,t=1,p=1$"),
            "{}",
            encoded
        );
        assert!(verify_password_argon2("correct horse battery", &encoded));
        assert!(verify_password_any("correct horse battery", &encoded));
        assert!(!verify_password_any("wrong horse", &encoded));
        // Below the production floor and below configured production params: upgrade.
        assert!(password_hash_needs_upgrade(
            &encoded,
            &Argon2Params::default()
        ));
        // At (or above) the configured parameters: no upgrade. This is the
        // lowered-config stability case — no rehash on every login.
        assert!(!password_hash_needs_upgrade(&encoded, &params));
        // Production-parameter hash vs production config: no upgrade.
        let prod = hash_password_argon2(
            "correct horse battery",
            &[43u8; 16],
            &Argon2Params::default(),
        )
        .unwrap();
        assert!(!password_hash_needs_upgrade(
            &prod,
            &Argon2Params::default()
        ));
        // Same memory but lower t than configured must upgrade.
        let low_t = hash_password_argon2(
            "correct horse battery",
            &[46u8; 16],
            &Argon2Params {
                m_kib: 19_456,
                t: 1,
                p: 1,
            },
        )
        .unwrap();
        assert!(password_hash_needs_upgrade(
            &low_t,
            &Argon2Params::default()
        ));
        assert_eq!(argon2_params_in_hash(&prod), Some((19_456, 2, 1)));
        // Legacy PBKDF2 still verifies via the any-format path and upgrades.
        let legacy = hash_password(
            "correct horse battery",
            &[44u8; 16],
            DEFAULT_PBKDF2_ITERATIONS,
        );
        assert!(verify_password_any("correct horse battery", &legacy));
        assert!(password_hash_needs_upgrade(&legacy, &params));
        let weak = hash_password("correct horse battery", &[45u8; 16], 1_000);
        assert!(password_hash_needs_upgrade(&weak, &params));
        assert!(dummy_argon2_hash(&params).starts_with("$argon2id$"));
        assert!(!verify_password_any("anything", "not-a-hash"));
        assert!(password_hash_needs_upgrade("not-a-hash", &params));
    }
}

/// Item 10 / G-05 release perf budget: one Argon2id hash at the
/// production parameters (m=19,456 KiB, t=2) takes 30-120 ms in a
/// release build. Ignored by default; the release perf job runs it:
/// `cargo test --release -- --ignored perf_`.
#[test]
#[ignore = "release perf budget (G-05); run with --release --ignored"]
fn perf_argon2_release_hash_30_to_120ms() {
    let start = std::time::Instant::now();
    let encoded =
        hash_password_argon2("perf budget password", &[7u8; 16], &Argon2Params::default())
            .expect("hash at production params");
    let elapsed = start.elapsed();
    assert!(encoded.starts_with("$argon2id$"));
    assert!(
        elapsed.as_millis() >= 30 && elapsed.as_millis() <= 120,
        "argon2id default hash took {elapsed:?}, outside the 30-120ms release budget"
    );
}
