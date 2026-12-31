//! User account record and pure registration/login helpers.

use serde::{Deserialize, Serialize};

use super::argon2::verify_password_any;
use super::pbkdf2::{hash_password, normalize_email, validate_password};
use super::AuthError;

/// Legacy pre-account profile id whose rows are claimable by the first
/// account (see server claim-legacy route).
pub const LEGACY_PROFILE_ID: &str = "local";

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
/// stored account whose `password_hash` is the encoded PBKDF2 form.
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
