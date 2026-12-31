//! Profile ids and opaque session tokens.

use super::pbkdf2::{hex_encode, sha256_hex};
use super::AuthError;

/// Bytes of entropy required for a new session token.
pub const SESSION_TOKEN_BYTES: usize = 32;
/// Legacy fixed session TTL retained for API compatibility; cookie/session
/// lifetimes in the server use idle and absolute limits below.
pub const SESSION_TTL_SECS: u64 = 30 * 24 * 60 * 60;
/// Session idle timeout (SEC-03): a session dies after 30 days without use.
pub const SESSION_IDLE_TTL_SECS: u64 = 30 * 24 * 60 * 60;
/// Session absolute lifetime (SEC-03): no session outlives 90 days from
/// creation, however active it stays.
pub const SESSION_ABSOLUTE_TTL_SECS: u64 = 90 * 24 * 60 * 60;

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
/// resources whose `profile_id` equals its own. An empty requested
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
