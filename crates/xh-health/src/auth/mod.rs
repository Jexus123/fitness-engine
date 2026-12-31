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

pub mod account;
pub mod argon2;
pub mod credential;
pub mod pbkdf2;
pub mod session;

use std::fmt;

pub use account::{authenticate_account, register_account, UserAccount, LEGACY_PROFILE_ID};
pub use argon2::{
    argon2_params_in_hash, dummy_argon2_hash, hash_password_argon2, password_hash_needs_upgrade,
    verify_password_any, verify_password_argon2, Argon2Params, ARGON2_TEST_PARAMS,
};
pub use credential::{Credential, CredentialStore};
pub use pbkdf2::{
    constant_time_eq, dummy_password_hash, hash_password, hex_decode, hex_encode,
    iterations_in_hash, normalize_email, pbkdf2_sha256, sha256_hex, validate_password,
    verify_password, DEFAULT_PBKDF2_ITERATIONS, PASSWORD_MIN_LEN,
};
pub use session::{
    authorize_profile, hash_session_token, new_profile_id, session_expiry, session_is_valid,
    session_token_from_entropy, SESSION_ABSOLUTE_TTL_SECS, SESSION_IDLE_TTL_SECS,
    SESSION_TOKEN_BYTES, SESSION_TTL_SECS,
};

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
            AuthError::WeakPassword(why) => write!(f, "weak password: {why}"),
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
        assert_eq!(store.credentials_for_profile("u_bob").len(), 0);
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
            assert_eq!(normalize_email(bad), Err(AuthError::InvalidEmail), "{bad}");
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
