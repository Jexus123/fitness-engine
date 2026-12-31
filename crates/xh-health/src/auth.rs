//! Real accounts foundation: password credentials (PBKDF2-HMAC-SHA256,
//! salted, iterated - never plaintext), opaque session tokens (only their
//! SHA-256 hash is stored server-side), and a passkey-ready credential
//! store.
//!
//! Honest scope: passwords and session tokens below are genuinely
//! implemented and testable in this single-binary server. Passkeys are
//! *ready* but not faked: the credential store binds a WebAuthn
//! credential id + public key to a profile and tracks sign counts, but
//! verifying a platform authenticator assertion (attestation ceremony,
//! challenge signing, RP ID/origin checks) still needs the native
//! platform authenticator integration (iOS/Android shells). Nothing here
//! accepts a client-supplied "passkey" blob as proof of login.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;

pub const DEFAULT_PBKDF2_ITERATIONS: u32 = 210_000;
pub const PASSWORD_MIN_LEN: usize = 8;
pub const SESSION_TOKEN_BYTES: usize = 32;
pub const SESSION_TTL_SECS: u64 = 30 * 24 * 60 * 60;
/// Session idle timeout (SEC-03): a session dies after 30 days without use.
pub const SESSION_IDLE_TTL_SECS: u64 = 30 * 24 * 60 * 60;
/// Session absolute lifetime (SEC-03): no session outlives 90 days from
/// creation, however active it stays.
pub const SESSION_ABSOLUTE_TTL_SECS: u64 = 90 * 24 * 60 * 60;
pub const LEGACY_PROFILE_ID: &str = "local";

#[derive(Debug, Clone, PartialEq)]
pub enum AuthError {
    InvalidEmail,
    WeakPassword(&'static str),
    EmailTaken,
    InvalidCredentials,
    CredentialTaken,
    UnknownCredential,
    SignCountRollback,
    ProfileMismatch,
    InvalidEntropy,
    MalformedHash,
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            AuthError::InvalidEmail => write!(f, "invalid email address"),
            AuthError::WeakPassword(why) => write!(f, "weak password: {}", why),
            AuthError::EmailTaken => write!(f, "an account with this email already exists"),
            AuthError::InvalidCredentials => write!(f, "invalid email or password"),
            AuthError::CredentialTaken => write!(f, "credential already registered"),
            AuthError::UnknownCredential => write!(f, "unknown credential"),
            AuthError::SignCountRollback => {
                write!(f, "credential sign count did not increase (possible clone)")
            }
            AuthError::ProfileMismatch => write!(f, "resource belongs to a different profile"),
            AuthError::InvalidEntropy => write!(f, "entropy too short"),
            AuthError::MalformedHash => write!(f, "malformed password hash"),
        }
    }
}
impl std::error::Error for AuthError {}

// ---------- hex helpers ----------

pub fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{:02x}", b));
    }
    out
}

pub fn hex_decode(s: &str) -> Result<Vec<u8>, AuthError> {
    let s = s.trim();
    if s.len() % 2 != 0 {
        return Err(AuthError::MalformedHash);
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    let bytes = s.as_bytes();
    let val = |c: u8| -> Result<u8, AuthError> {
        match c {
            b'0'..=b'9' => Ok(c - b'0'),
            b'a'..=b'f' => Ok(c - b'a' + 10),
            b'A'..=b'F' => Ok(c - b'A' + 10),
            _ => Err(AuthError::MalformedHash),
        }
    };
    let mut i = 0;
    while i < bytes.len() {
        out.push((val(bytes[i])? << 4) | val(bytes[i + 1])?);
        i += 2;
    }
    Ok(out)
}

pub fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    hex_encode(&h.finalize())
}

/// Constant-time-ish equality for same-length secrets (hashes/tokens).
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for i in 0..a.len() {
        diff |= a[i] ^ b[i];
    }
    diff == 0
}

// ---------- HMAC-SHA256 / PBKDF2-HMAC-SHA256 ----------

fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut key_block = [0u8; 64];
    if key.len() > 64 {
        let mut h = Sha256::new();
        h.update(key);
        let hashed = h.finalize();
        key_block[..32].copy_from_slice(&hashed);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0u8; 64];
    let mut opad = [0u8; 64];
    for i in 0..64 {
        ipad[i] = key_block[i] ^ 0x36;
        opad[i] = key_block[i] ^ 0x5c;
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(msg);
    let inner_hash = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    let out = outer.finalize();
    let mut arr = [0u8; 32];
    arr.copy_from_slice(&out);
    arr
}

/// PBKDF2-HMAC-SHA256 with a 32-byte derived key (the encoded format and
/// all current uses need exactly one block).
pub fn pbkdf2_sha256(password: &[u8], salt: &[u8], iterations: u32) -> [u8; 32] {
    let iterations = iterations.max(1);
    let mut msg = Vec::with_capacity(salt.len() + 4);
    msg.extend_from_slice(salt);
    msg.extend_from_slice(&1u32.to_be_bytes());
    let mut u = hmac_sha256(password, &msg);
    let mut t = u;
    for _ in 1..iterations {
        u = hmac_sha256(password, &u);
        for i in 0..32 {
            t[i] ^= u[i];
        }
    }
    t
}

// ---------- password credentials ----------

/// Encoded form: `pbkdf2-sha256$<iterations>$<salt_hex>$<dk_hex>`.
/// Iterations are stored so the cost can be raised later without
/// invalidating existing hashes (re-hash on next successful login).
pub fn hash_password(password: &str, salt: &[u8], iterations: u32) -> String {
    let dk = pbkdf2_sha256(password.as_bytes(), salt, iterations);
    format!(
        "pbkdf2-sha256${}${}${}",
        iterations.max(1),
        hex_encode(salt),
        hex_encode(&dk)
    )
}

pub fn verify_password(password: &str, encoded: &str) -> bool {
    let mut parts = encoded.split('$');
    let (scheme, iter_s, salt_hex, dk_hex) =
        match (parts.next(), parts.next(), parts.next(), parts.next()) {
            (Some(a), Some(b), Some(c), Some(d)) => (a, b, c, d),
            _ => return false,
        };
    if scheme != "pbkdf2-sha256" || parts.next().is_some() {
        return false;
    }
    let iterations: u32 = match iter_s.parse() {
        Ok(v) if v > 0 => v,
        _ => return false,
    };
    let (salt, expected) = match (hex_decode(salt_hex), hex_decode(dk_hex)) {
        (Ok(s), Ok(e)) => (s, e),
        _ => return false,
    };
    if expected.len() != 32 {
        return false;
    }
    let dk = pbkdf2_sha256(password.as_bytes(), &salt, iterations);
    constant_time_eq(&dk, &expected)
}

/// A well-formed dummy hash so login can spend the same PBKDF2 cost when
/// the email does not exist (no user-enumeration timing shortcut).
pub fn dummy_password_hash(iterations: u32) -> String {
    hash_password("dummy-password-that-never-matches", &[7u8; 16], iterations)
}

pub fn iterations_in_hash(encoded: &str) -> Option<u32> {
    let mut parts = encoded.split('$');
    let _scheme = parts.next()?;
    parts.next()?.parse().ok()
}

pub fn validate_password(password: &str) -> Result<(), AuthError> {
    if password.chars().count() < PASSWORD_MIN_LEN {
        return Err(AuthError::WeakPassword("use at least 8 characters"));
    }
    if password.len() > 200 {
        return Err(AuthError::WeakPassword("password is too long"));
    }
    Ok(())
}

pub fn normalize_email(email: &str) -> Result<String, AuthError> {
    let e = email.trim().to_lowercase();
    let mut parts = e.split('@');
    let (local, domain) = match (parts.next(), parts.next()) {
        (Some(l), Some(d)) if parts.next().is_none() => (l, d),
        _ => return Err(AuthError::InvalidEmail),
    };
    if local.is_empty()
        || domain.is_empty()
        || !domain.contains('.')
        || domain.starts_with('.')
        || domain.ends_with('.')
        || e.chars().any(|c| c.is_whitespace() || c.is_control())
        || e.len() > 254
    {
        return Err(AuthError::InvalidEmail);
    }
    Ok(e)
}

// ---------- profiles & session tokens ----------

/// Profile id for a new account from caller-supplied entropy
/// (server passes OS-random bytes; tests pass fixed bytes).
pub fn new_profile_id(entropy: &[u8]) -> Result<String, AuthError> {
    if entropy.len() < 16 {
        return Err(AuthError::InvalidEntropy);
    }
    Ok(format!("u_{}", hex_encode(&entropy[..16])))
}

/// Opaque session token: hex of at least 32 random bytes supplied by the
/// caller. Only `hash_session_token` of this is ever stored.
pub fn session_token_from_entropy(entropy: &[u8]) -> Result<String, AuthError> {
    if entropy.len() < SESSION_TOKEN_BYTES {
        return Err(AuthError::InvalidEntropy);
    }
    Ok(hex_encode(&entropy[..SESSION_TOKEN_BYTES]))
}

pub fn hash_session_token(token: &str) -> String {
    sha256_hex(token.as_bytes())
}

pub fn session_expiry(now_unix: u64, ttl_secs: u64) -> u64 {
    now_unix.saturating_add(ttl_secs)
}

pub fn session_is_valid(expires_at_unix: u64, now_unix: u64) -> bool {
    expires_at_unix > now_unix
}

/// Per-profile isolation guard: an authenticated profile may only touch
/// resources whose profile_id equals its own. An empty requested
/// profile means "my own".
pub fn authorize_profile(
    auth_profile_id: &str,
    requested_profile_id: &str,
) -> Result<(), AuthError> {
    if auth_profile_id.is_empty() {
        return Err(AuthError::ProfileMismatch);
    }
    if requested_profile_id.is_empty() || requested_profile_id == auth_profile_id {
        Ok(())
    } else {
        Err(AuthError::ProfileMismatch)
    }
}

// ---------- user account (record + pure registration/login helpers) ----------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UserAccount {
    pub id: String,
    pub email: String,
    #[serde(default)]
    pub display_name: String,
    pub password_hash: String,
    pub created_at: String,
}

impl UserAccount {
    pub fn public_json(&self) -> serde_json::Value {
        serde_json::json!({
            "id": self.id,
            "email": self.email,
            "display_name": self.display_name,
            "created_at": self.created_at,
        })
    }
}

/// Pure registration check used by the server store: validates email and
/// password, rejects a duplicate email case-insensitively, and returns a
/// stored account whose password_hash is the encoded PBKDF2 form.
/// `salt` must be fresh random bytes per account (server: OS RNG).
#[allow(clippy::too_many_arguments)]
pub fn register_account(
    existing: &[UserAccount],
    profile_id: String,
    email: &str,
    display_name: &str,
    password: &str,
    salt: &[u8],
    iterations: u32,
    created_at: &str,
) -> Result<UserAccount, AuthError> {
    let email = normalize_email(email)?;
    validate_password(password)?;
    if salt.len() < 16 {
        return Err(AuthError::InvalidEntropy);
    }
    if existing.iter().any(|u| u.email == email) {
        return Err(AuthError::EmailTaken);
    }
    Ok(UserAccount {
        id: profile_id,
        email,
        display_name: display_name.trim().to_string(),
        password_hash: hash_password(password, salt, iterations),
        created_at: created_at.to_string(),
    })
}

/// Pure login check: unknown email and wrong password both return the
/// same `InvalidCredentials` error.
pub fn authenticate_account<'a>(
    existing: &'a [UserAccount],
    email: &str,
    password: &str,
) -> Result<&'a UserAccount, AuthError> {
    let email = normalize_email(email).map_err(|_| AuthError::InvalidCredentials)?;
    match existing.iter().find(|u| u.email == email) {
        Some(u) if verify_password_any(password, &u.password_hash) => Ok(u),
        _ => Err(AuthError::InvalidCredentials),
    }
}

// ---------- passkey-ready credential store ----------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Credential {
    pub id: String,
    pub profile_id: String,
    /// "password" for the PBKDF2 credential record, "webauthn-passkey"
    /// for a platform authenticator credential (Once verified by the
    /// platform layer - see module docs).
    pub kind: String,
    pub credential_id: String,
    #[serde(default)]
    pub public_key: String,
    #[serde(default)]
    pub sign_count: u64,
    #[serde(default)]
    pub transports: Vec<String>,
    pub created_at: String,
    #[serde(default)]
    pub last_used_at: Option<String>,
}

impl Credential {
    pub fn new_passkey(
        id: String,
        profile_id: String,
        credential_id: String,
        public_key: String,
        transports: Vec<String>,
        created_at: &str,
    ) -> Result<Credential, AuthError> {
        if credential_id.trim().is_empty()
            || public_key.trim().is_empty()
            || profile_id.trim().is_empty()
        {
            return Err(AuthError::InvalidCredentials);
        }
        Ok(Credential {
            id,
            profile_id,
            kind: "webauthn-passkey".to_string(),
            credential_id,
            public_key,
            sign_count: 0,
            transports,
            created_at: created_at.to_string(),
            last_used_at: None,
        })
    }

    pub fn password_credential(id: String, profile_id: String, created_at: &str) -> Credential {
        Credential {
            id,
            profile_id,
            kind: "password".to_string(),
            credential_id: String::new(),
            public_key: String::new(),
            sign_count: 0,
            transports: Vec::new(),
            created_at: created_at.to_string(),
            last_used_at: None,
        }
    }
}

/// In-memory credential store mirroring the server `credentials` table:
/// a credential id belongs to exactly one profile, forever.
#[derive(Debug, Clone, Default)]
pub struct CredentialStore {
    credentials: Vec<Credential>,
}

impl CredentialStore {
    pub fn new() -> CredentialStore {
        CredentialStore {
            credentials: Vec::new(),
        }
    }

    pub fn add(&mut self, credential: Credential) -> Result<(), AuthError> {
        if credential.kind != "password"
            && self.credentials.iter().any(|c| {
                c.credential_id == credential.credential_id && !credential.credential_id.is_empty()
            })
        {
            return Err(AuthError::CredentialTaken);
        }
        self.credentials.push(credential);
        Ok(())
    }

    pub fn credential_owner(&self, credential_id: &str) -> Option<String> {
        self.credentials
            .iter()
            .find(|c| c.credential_id == credential_id && !credential_id.is_empty())
            .map(|c| c.profile_id.clone())
    }

    pub fn credentials_for_profile(&self, profile_id: &str) -> Vec<&Credential> {
        self.credentials
            .iter()
            .filter(|c| c.profile_id == profile_id)
            .collect()
    }

    /// WebAuthn clone detection input: once a credential has reported a
    /// non-zero sign count, later assertions must strictly increase it.
    pub fn update_sign_count(
        &mut self,
        credential_id: &str,
        new_count: u64,
        used_at: &str,
    ) -> Result<(), AuthError> {
        let cred = self
            .credentials
            .iter_mut()
            .find(|c| c.credential_id == credential_id && !credential_id.is_empty())
            .ok_or(AuthError::UnknownCredential)?;
        if cred.sign_count != 0 && new_count <= cred.sign_count {
            return Err(AuthError::SignCountRollback);
        }
        cred.sign_count = new_count;
        cred.last_used_at = Some(used_at.to_string());
        Ok(())
    }
}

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

/// Production defaults now, test parameters under `cfg(test)`, with
/// `FITNESS_ARGON2_M_KIB` / `FITNESS_ARGON2_T` env overrides winning
/// when set (operator/test choice, same pattern as `FITNESS_PORT`).
pub fn argon2_params_for_env() -> Argon2Params {
    let mut params = if cfg!(test) {
        ARGON2_TEST_PARAMS
    } else {
        Argon2Params::default()
    };
    if let Ok(v) = std::env::var("FITNESS_ARGON2_M_KIB") {
        if let Ok(m) = v.trim().parse::<u32>() {
            if m > 0 {
                params.m_kib = m;
            }
        }
    }
    if let Ok(v) = std::env::var("FITNESS_ARGON2_T") {
        if let Ok(t) = v.trim().parse::<u32>() {
            if t > 0 {
                params.t = t;
            }
        }
    }
    params
}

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
    let parsed = match PasswordHash::new(encoded) {
        Ok(p) => p,
        Err(_) => return false,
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

/// True when `encoded` should be replaced on next successful login:
/// any legacy PBKDF2 hash, any Argon2id hash below the production
/// memory floor (19,456 KiB), or anything unrecognized.
pub fn password_hash_needs_upgrade(encoded: &str) -> bool {
    if let Some(rest) = encoded.strip_prefix("$argon2id$") {
        // PHC params segment looks like v=19$m=19456,t=2,p=1$...
        for seg in rest.split('$') {
            if let Some(m) = seg
                .strip_prefix("v=19$m=")
                .or_else(|| seg.strip_prefix("m="))
            {
                let digits: String = m.chars().take_while(|c| c.is_ascii_digit()).collect();
                if let Ok(mem) = digits.parse::<u32>() {
                    return mem < Argon2Params::default().m_kib;
                }
            }
            if let Some(rest) = seg.strip_prefix("m=") {
                let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                if let Ok(mem) = digits.parse::<u32>() {
                    return mem < Argon2Params::default().m_kib;
                }
            }
        }
        false
    } else {
        // Any non-Argon2id hash (including a full-cost legacy PBKDF2
        // hash) is upgraded to Argon2id on next successful login.
        true
    }
}

/// A well-formed dummy Argon2id hash so login can spend the same
/// Argon2id cost when the email does not exist (timing defence parity
/// with [`dummy_password_hash`]).
pub fn dummy_argon2_hash(params: &Argon2Params) -> String {
    hash_password_argon2("dummy-password-that-never-matches", &[7u8; 16], params)
        .unwrap_or_default()
}

#[cfg(test)]
mod argon2_tests {
    use super::*;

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
        // Test-parameter hashes are below the production floor: upgrade.
        assert!(password_hash_needs_upgrade(&encoded));
        // Production-parameter hash: no upgrade needed.
        let prod = hash_password_argon2(
            "correct horse battery",
            &[43u8; 16],
            &Argon2Params::default(),
        )
        .unwrap();
        assert!(!password_hash_needs_upgrade(&prod));
        // Legacy PBKDF2 at 210k still verifies via the any-format path
        // and is flagged for upgrade; a low-iteration PBKDF2 also is.
        let legacy = hash_password(
            "correct horse battery",
            &[44u8; 16],
            DEFAULT_PBKDF2_ITERATIONS,
        );
        assert!(verify_password_any("correct horse battery", &legacy));
        assert!(password_hash_needs_upgrade(&legacy));
        let weak = hash_password("correct horse battery", &[45u8; 16], 1_000);
        assert!(password_hash_needs_upgrade(&weak));
        // Dummy hashes are well-formed.
        assert!(dummy_argon2_hash(&params).starts_with("$argon2id$"));
        assert!(!verify_password_any("anything", "not-a-hash"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_known_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn pbkdf2_known_vectors() {
        // RFC-style vectors for PBKDF2-HMAC-SHA256 ("password"/"salt"),
        // cross-checked with Python hashlib.pbkdf2_hmac.
        assert_eq!(
            hex_encode(&pbkdf2_sha256(b"password", b"salt", 1)),
            "120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b"
        );
        assert_eq!(
            hex_encode(&pbkdf2_sha256(b"password", b"salt", 2)),
            "ae4d0c95af6b46d32d0adff928f06dd02a303f8ef3c251dfd6e2d85a95474c43"
        );
        assert_eq!(
            hex_encode(&pbkdf2_sha256(b"password", b"salt", 4096)),
            "c5e478d59288c841aa530db6845c4c8d962893a001ce4e11a4963873aa98134a"
        );
    }

    #[test]
    fn password_hash_roundtrip_and_rejects() {
        let encoded = hash_password("correct horse battery", &[42u8; 16], 1_000);
        assert!(encoded.starts_with("pbkdf2-sha256$1000$"));
        assert!(!encoded.contains("correct horse"));
        assert_eq!(iterations_in_hash(&encoded), Some(1_000));
        assert!(verify_password("correct horse battery", &encoded));
        assert!(!verify_password("correct horse batterx", &encoded));
        assert!(!verify_password("correct horse battery", "not-a-hash"));
        // Tampered derived key fails.
        let mut tampered = encoded.clone();
        tampered.replace_range(
            tampered.len() - 1..,
            if tampered.ends_with('0') { "1" } else { "0" },
        );
        assert!(!verify_password("correct horse battery", &tampered));
        // Different salt -> different hash for the same password.
        assert_ne!(
            encoded,
            hash_password("correct horse battery", &[43u8; 16], 1_000)
        );
    }

    #[test]
    fn register_login_and_duplicate_rules() {
        let mut users: Vec<UserAccount> = Vec::new();
        let u = register_account(
            &users,
            "u_test1".into(),
            "  Fedrick@Example.COM ",
            "Fedrick",
            "hunter2-hunter2",
            &[1u8; 16],
            1_000,
            "2026-12-30",
        )
        .expect("register");
        assert_eq!(u.email, "fedrick@example.com");
        assert!(!u.password_hash.contains("hunter2"));
        users.push(u.clone());
        // Duplicate email (any case) is rejected.
        assert_eq!(
            register_account(
                &users,
                "u_test2".into(),
                "FEDRICK@example.com",
                "Copy",
                "another-password",
                &[2u8; 16],
                1_000,
                "2026-12-30"
            ),
            Err(AuthError::EmailTaken)
        );
        // Bad email and weak password are rejected.
        assert_eq!(
            register_account(
                &users,
                "u_test3".into(),
                "not-an-email",
                "X",
                "another-password",
                &[2u8; 16],
                1_000,
                "2026-12-30"
            ),
            Err(AuthError::InvalidEmail)
        );
        assert!(matches!(
            register_account(
                &users,
                "u_test4".into(),
                "new@example.com",
                "X",
                "short",
                &[2u8; 16],
                1_000,
                "2026-12-30"
            ),
            Err(AuthError::WeakPassword(_))
        ));
        // Login works with the right password; unknown email and wrong
        // password produce the identical error.
        assert_eq!(
            authenticate_account(&users, "fedrick@example.com", "hunter2-hunter2")
                .expect("login")
                .id,
            "u_test1"
        );
        let wrong =
            authenticate_account(&users, "fedrick@example.com", "wrong-password").unwrap_err();
        let unknown =
            authenticate_account(&users, "ghost@example.com", "hunter2-hunter2").unwrap_err();
        assert_eq!(wrong, AuthError::InvalidCredentials);
        assert_eq!(wrong, unknown);
    }

    #[test]
    fn session_tokens_are_hashed_and_expire() {
        let token = session_token_from_entropy(&[9u8; 32]).expect("token");
        assert_eq!(token.len(), 64);
        assert!(token.chars().all(|c| c.is_ascii_hexdigit()));
        let hashed = hash_session_token(&token);
        assert_ne!(hashed, token);
        assert_eq!(hashed.len(), 64);
        assert_eq!(hash_session_token(&token), hashed);
        assert!(constant_time_eq(
            hashed.as_bytes(),
            hash_session_token(&token).as_bytes()
        ));
        assert!(!constant_time_eq(hashed.as_bytes(), token.as_bytes()));
        // Short entropy is refused rather than stretched into a token.
        assert_eq!(
            session_token_from_entropy(&[1u8; 8]),
            Err(AuthError::InvalidEntropy)
        );
        let exp = session_expiry(1_000, SESSION_TTL_SECS);
        assert!(session_is_valid(exp, 1_000));
        assert!(!session_is_valid(exp, exp));
        assert!(!session_is_valid(exp, exp + 1));
    }

    #[test]
    fn profile_isolation_guard() {
        assert!(authorize_profile("u_alice", "u_alice").is_ok());
        assert!(authorize_profile("u_alice", "").is_ok());
        assert_eq!(
            authorize_profile("u_alice", "u_bob"),
            Err(AuthError::ProfileMismatch)
        );
        assert_eq!(
            authorize_profile("", "u_alice"),
            Err(AuthError::ProfileMismatch)
        );
    }

    #[test]
    fn passkey_credential_store_binds_and_detects_rollback() {
        let mut store = CredentialStore::new();
        let cred = Credential::new_passkey(
            "cred-row-1".into(),
            "u_alice".into(),
            "credential-abc".into(),
            "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAE".into(),
            vec!["internal".to_string()],
            "2026-12-30",
        )
        .expect("passkey credential");
        assert_eq!(cred.kind, "webauthn-passkey");
        store.add(cred).expect("add");
        assert_eq!(
            store.credential_owner("credential-abc"),
            Some("u_alice".to_string())
        );
        assert_eq!(store.credentials_for_profile("u_alice").len(), 1);
        assert!(store.credentials_for_profile("u_bob").is_empty());
        // The same credential id cannot be bound to a second profile.
        let dupe = Credential::new_passkey(
            "cred-row-2".into(),
            "u_bob".into(),
            "credential-abc".into(),
            "other-key".into(),
            vec![],
            "2026-12-30",
        )
        .unwrap();
        assert_eq!(store.add(dupe), Err(AuthError::CredentialTaken));
        // Sign count must increase once non-zero (clone detection).
        store
            .update_sign_count("credential-abc", 7, "2026-12-30T10:00:00Z")
            .expect("first count");
        assert_eq!(
            store.update_sign_count("credential-abc", 7, "2026-12-30T10:01:00Z"),
            Err(AuthError::SignCountRollback)
        );
        assert_eq!(
            store.update_sign_count("credential-abc", 3, "2026-12-30T10:01:00Z"),
            Err(AuthError::SignCountRollback)
        );
        store
            .update_sign_count("credential-abc", 8, "2026-12-30T10:02:00Z")
            .expect("increased count");
        assert_eq!(
            store.update_sign_count("missing", 1, "2026-12-30"),
            Err(AuthError::UnknownCredential)
        );
        // A password credential row coexists without a credential id.
        store
            .add(Credential::password_credential(
                "cred-row-3".into(),
                "u_alice".into(),
                "2026-12-30",
            ))
            .expect("password cred");
        assert_eq!(store.credentials_for_profile("u_alice").len(), 2);
    }

    #[test]
    fn email_normalization_rules() {
        assert_eq!(
            normalize_email("  A.B@Example.co ").expect("ok"),
            "a.b@example.co"
        );
        for bad in [
            "",
            "no-at-sign",
            "a@b",
            "a@.com",
            "a b@c.com",
            "@c.com",
            "a@",
            "a@@c.com",
            "a@c.",
        ] {
            assert_eq!(
                normalize_email(bad),
                Err(AuthError::InvalidEmail),
                "{}",
                bad
            );
        }
    }

    #[test]
    fn dummy_hash_verifies_false_but_costs_the_same() {
        let dummy = dummy_password_hash(1_000);
        assert!(dummy.starts_with("pbkdf2-sha256$1000$"));
        assert!(!verify_password("anything-at-all", &dummy));
        // Profile ids from entropy are stable and shaped.
        let pid = new_profile_id(&[5u8; 16]).expect("pid");
        assert_eq!(pid, format!("u_{}", "05".repeat(16)));
        assert_eq!(new_profile_id(&[5u8; 4]), Err(AuthError::InvalidEntropy));
    }
}
