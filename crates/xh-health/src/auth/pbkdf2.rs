//! Hex, HMAC-SHA256, PBKDF2-HMAC-SHA256, legacy password credentials and email normalisation.

use sha2::{Digest, Sha256};

use super::AuthError;

/// Default PBKDF2 iteration count for legacy hashes.
pub const DEFAULT_PBKDF2_ITERATIONS: u32 = 210_000;
/// Minimum password length in characters.
pub const PASSWORD_MIN_LEN: usize = 8;

// ---------- hex helpers ----------

pub fn hex_encode(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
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
    let (Some(scheme), Some(iter_s), Some(salt_hex), Some(dk_hex)) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    if scheme != "pbkdf2-sha256" || parts.next().is_some() {
        return false;
    }
    let iterations: u32 = match iter_s.parse() {
        Ok(v) if v > 0 => v,
        _ => return false,
    };
    let (Ok(salt), Ok(expected)) = (hex_decode(salt_hex), hex_decode(dk_hex)) else {
        return false;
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
