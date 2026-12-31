//! Passkey-ready credential store (SEC-05 verification lands later).

use serde::{Deserialize, Serialize};

use super::AuthError;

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
