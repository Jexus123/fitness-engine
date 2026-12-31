use crate::common::*;
use crate::db::users::*;
use crate::db::AppState;
use crate::middleware::auth::*;
use crate::middleware::rate_limit::check_auth_rate;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::Json;
use fitness_core::{
    authenticate_account, dummy_argon2_hash, hash_session_token, new_profile_id,
    password_hash_needs_upgrade, verify_password_argon2, UserAccount, LEGACY_PROFILE_ID,
    SESSION_TTL_SECS,
};
use rusqlite::params;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
pub(crate) struct RegisterPayload {
    email: String,
    #[serde(default)]
    display_name: String,
    password: String,
}

#[derive(Deserialize)]
pub(crate) struct LoginPayload {
    email: String,
    password: String,
}

pub(crate) async fn register_handler(
    State(db): State<AppState>,
    peer: PeerIp,
    headers: HeaderMap,
    Json(p): Json<RegisterPayload>,
) -> Result<Response, ApiError> {
    // SEC-07 input limits on auth payloads.
    if p.email.chars().count() > 254 {
        return Err(err(StatusCode::BAD_REQUEST, "email too long"));
    }
    if p.display_name.chars().count() > 100 {
        return Err(err(StatusCode::BAD_REQUEST, "display name too long"));
    }
    let ip = client_ip(&headers, peer.0, db.config.trust_proxy);
    check_auth_rate(&db, &ip, &p.email)?;
    let existing = {
        let conn = db.get();
        load_all_users(&conn)
    };
    let profile_id = new_profile_id(&random_bytes(16)).map_err(|e| authz_err(&e))?;
    let email = fitness_core::normalize_email(&p.email).map_err(|e| authz_err(&e))?;
    fitness_core::validate_password(&p.password).map_err(|e| authz_err(&e))?;
    if existing.iter().any(|u| u.email == email) {
        return Err(err(StatusCode::CONFLICT, "email already registered"));
    }
    // Argon2id (SEC-01) runs on the blocking pool behind a semaphore
    // sized to the CPU count, outside any DB connection, so hashing
    // can neither stall requests nor exhaust the CPU. Test builds use
    // fast parameters via Config (m=256 KiB, t=1), so registration in
    // debug completes in well under a second.
    let argon_params = db.config.argon2_params();
    let semaphore = db.hash_semaphore.clone();
    let permit = semaphore
        .acquire_owned()
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    let password_for_hash = p.password.clone();
    let salt = random_bytes(16);
    let hashed = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        fitness_core::hash_password_argon2(&password_for_hash, &salt, &argon_params)
    })
    .await
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    let password_hash = hashed.map_err(|e| authz_err(&e))?;
    let account = UserAccount {
        id: profile_id,
        email,
        display_name: p.display_name.trim().to_string(),
        password_hash,
        created_at: chrono_today(),
    };
    let conn = db.get();
    conn.execute(
        "INSERT INTO users (id,email,display_name,password_hash,created_at) VALUES (?1,?2,?3,?4,?5)",
        params![account.id, account.email, account.display_name, account.password_hash, account.created_at],
    )
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    // Password credential record in the passkey-ready credential store.
    let _ = conn.execute(
        "INSERT INTO credentials (id,user_id,kind,credential_id,public_key,created_at) VALUES (?1,?2,'password',NULL,'',?3)",
        params![format!("{}-password", account.id), account.id, account.created_at],
    );
    let (token, expires) =
        make_auth_session(&conn, &account.id, &device_label(&headers), &ip_prefix(&ip))?;
    let mut resp = auth_json_response(
        json!({"user": account.public_json(), "token": token, "token_type": "bearer", "expires_at": expires}),
        &token,
        SESSION_TTL_SECS,
        cookie_secure_for(&headers, &db.config),
    );
    *resp.status_mut() = StatusCode::CREATED;
    Ok(resp)
}

pub(crate) async fn login_handler(
    State(db): State<AppState>,
    peer: PeerIp,
    headers: HeaderMap,
    Json(p): Json<LoginPayload>,
) -> Result<Response, ApiError> {
    if p.email.chars().count() > 254 {
        return Err(err(StatusCode::BAD_REQUEST, "email too long"));
    }
    let ip = client_ip(&headers, peer.0, db.config.trust_proxy);
    check_auth_rate(&db, &ip, &p.email)?;
    let users = {
        let conn = db.get();
        load_all_users(&conn)
    };
    // Password verification (PBKDF2) runs on the blocking pool with no
    // DB connection held, so a slow verify cannot stall requests (item 20).
    let email_for_verify = p.email.clone();
    let password_for_verify = p.password.clone();
    let argon_params = db.config.argon2_params();
    let semaphore = db.hash_semaphore.clone();
    let permit = semaphore
        .acquire_owned()
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    // Verification accepts both Argon2id and legacy PBKDF2 hashes
    // (SEC-01); unknown emails spend the same Argon2id cost against a
    // dummy hash so timing does not reveal which emails exist.
    let found = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        match authenticate_account(&users, &email_for_verify, &password_for_verify) {
            Ok(u) => Some(u.clone()),
            Err(_) => {
                let email_norm =
                    fitness_core::normalize_email(&email_for_verify).unwrap_or_default();
                if !users.iter().any(|u| u.email == email_norm) {
                    let _ = verify_password_argon2(
                        &password_for_verify,
                        &dummy_argon2_hash(&argon_params),
                    );
                }
                None
            }
        }
    })
    .await
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    let account =
        found.ok_or_else(|| err(StatusCode::UNAUTHORIZED, "invalid email or password"))?;
    let conn = db.get();
    // SEC-01 upgrade path: any legacy PBKDF2 hash (or sub-floor
    // Argon2id) is transparently rehashed to Argon2id on login.
    if password_hash_needs_upgrade(&account.password_hash) {
        let argon_params = db.config.argon2_params();
        let semaphore = db.hash_semaphore.clone();
        if let Ok(permit) = semaphore.acquire_owned().await {
            let password_for_hash = p.password.clone();
            let salt = random_bytes(16);
            let rehashed = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                fitness_core::hash_password_argon2(&password_for_hash, &salt, &argon_params)
            })
            .await;
            if let Ok(Ok(upgraded)) = rehashed {
                let _ = conn.execute(
                    "UPDATE users SET password_hash=?1 WHERE id=?2",
                    params![upgraded, account.id],
                );
            }
        }
    }
    // SEC-03: rotate the session — a fresh token is issued and any
    // token the caller presented for this account is retired.
    if let Some(old_token) = token_from_headers(&headers) {
        let _ = conn.execute(
            "DELETE FROM auth_sessions WHERE token_hash=?1 AND user_id=?2",
            params![hash_session_token(&old_token), account.id],
        );
    }
    let (token, expires) =
        make_auth_session(&conn, &account.id, &device_label(&headers), &ip_prefix(&ip))?;
    Ok(auth_json_response(
        json!({"user": account.public_json(), "token": token, "token_type": "bearer", "expires_at": expires}),
        &token,
        SESSION_TTL_SECS,
        cookie_secure_for(&headers, &db.config),
    ))
}

pub(crate) async fn logout_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let conn = db.get();
    let _user = auth_user(&conn, &headers)?;
    if let Some(token) = token_from_headers(&headers) {
        let _ = conn.execute(
            "DELETE FROM auth_sessions WHERE token_hash=?1",
            params![hash_session_token(&token)],
        );
    }
    Ok(auth_json_response(
        json!({"ok": true, "logged_out": true}),
        "",
        0,
        cookie_secure_for(&headers, &db.config),
    ))
}

pub(crate) async fn me_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let account = load_user_by_id(&conn, &user.id)
        .ok_or_else(|| err(StatusCode::UNAUTHORIZED, "invalid session"))?;
    Ok(Json(json!({"user": account.public_json()})))
}

pub(crate) async fn passkey_status_handler() -> Json<Value> {
    Json(json!({
        "webauthn_available": false,
        "rp_id": std::env::var("FITNESS_WEBAUTHN_RP_ID").ok(),
        "credential_store_ready": true,
        "password_sign_in": true,
        "note": "Password sign-in and session tokens are live. The credential store (credentials table, binds credential id + public key to a profile, sign-count clone detection in fitness-core) is ready, but passkey assertion verification needs the XEN system credential/authenticator service. This server does not accept client-supplied passkey blobs as login proof.",
    }))
}

pub(crate) async fn claim_legacy_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let legacy = LEGACY_PROFILE_ID;
    // Caller wins date/doc collisions; legacy rows then move to the caller.
    let _ = conn.execute(
        "DELETE FROM body_weights WHERE profile_id=?1 AND date IN (SELECT date FROM body_weights WHERE profile_id=?2)",
        params![user.id, legacy],
    );
    let _ = conn.execute(
        "DELETE FROM activities WHERE profile_id=?1 AND date IN (SELECT date FROM activities WHERE profile_id=?2)",
        params![user.id, legacy],
    );
    let _ = conn.execute(
        "DELETE FROM sync_docs WHERE profile_id=?1 AND doc_id IN (SELECT doc_id FROM sync_docs WHERE profile_id=?2)",
        params![user.id, legacy],
    );
    let _ = conn.execute(
        "DELETE FROM sessions WHERE profile_id=?1 AND id IN (SELECT id FROM sessions WHERE profile_id=?2)",
        params![user.id, legacy],
    );
    let _ = conn.execute(
        "DELETE FROM health_samples WHERE profile_id=?1 AND id IN (SELECT id FROM health_samples WHERE profile_id=?2)",
        params![user.id, legacy],
    );
    let _ = conn.execute(
        "DELETE FROM health_sleep_sessions WHERE profile_id=?1 AND id IN (SELECT id FROM health_sleep_sessions WHERE profile_id=?2)",
        params![user.id, legacy],
    );
    let _ = conn.execute(
        "DELETE FROM health_workouts WHERE profile_id=?1 AND id IN (SELECT id FROM health_workouts WHERE profile_id=?2)",
        params![user.id, legacy],
    );
    let _ = conn.execute(
        "DELETE FROM health_characteristics WHERE profile_id=?1 AND EXISTS (SELECT 1 FROM health_characteristics WHERE profile_id=?2)",
        params![user.id, legacy],
    );
    for t in [
        "health_assessments",
        "medications",
        "medication_doses",
        "health_labs",
        "sensor_records",
        "health_goals",
    ] {
        let sql = format!(
            "DELETE FROM {} WHERE profile_id=?1 AND id IN (SELECT id FROM {} WHERE profile_id=?2)",
            t, t
        );
        let _ = conn.execute(&sql, params![user.id, legacy]);
    }
    let bw = conn
        .execute(
            "UPDATE body_weights SET profile_id=?1 WHERE profile_id=?2",
            params![user.id, legacy],
        )
        .unwrap_or(0);
    let act = conn
        .execute(
            "UPDATE activities SET profile_id=?1 WHERE profile_id=?2",
            params![user.id, legacy],
        )
        .unwrap_or(0);
    let sync = conn
        .execute(
            "UPDATE sync_docs SET profile_id=?1 WHERE profile_id=?2",
            params![user.id, legacy],
        )
        .unwrap_or(0);
    let sess = conn
        .execute(
            "UPDATE sessions SET profile_id=?1 WHERE profile_id=?2",
            params![user.id, legacy],
        )
        .unwrap_or(0);
    let hsamples = conn
        .execute(
            "UPDATE health_samples SET profile_id=?1 WHERE profile_id=?2",
            params![user.id, legacy],
        )
        .unwrap_or(0);
    let hsleeps = conn
        .execute(
            "UPDATE health_sleep_sessions SET profile_id=?1 WHERE profile_id=?2",
            params![user.id, legacy],
        )
        .unwrap_or(0);
    let hworkouts = conn
        .execute(
            "UPDATE health_workouts SET profile_id=?1 WHERE profile_id=?2",
            params![user.id, legacy],
        )
        .unwrap_or(0);
    let hchars = conn
        .execute(
            "UPDATE health_characteristics SET profile_id=?1 WHERE profile_id=?2",
            params![user.id, legacy],
        )
        .unwrap_or(0);
    let mut claimed_extra = json!({});
    for t in [
        "health_assessments",
        "medications",
        "medication_doses",
        "health_labs",
        "sensor_records",
        "health_goals",
    ] {
        let sql = format!("UPDATE {} SET profile_id=?1 WHERE profile_id=?2", t);
        claimed_extra[t] = json!(conn.execute(&sql, params![user.id, legacy]).unwrap_or(0));
    }
    Ok(Json(json!({
        "claimed": {"sessions": sess, "body_weights": bw, "activities": act, "sync_docs": sync,
                    "health_samples": hsamples, "sleep_sessions": hsleeps, "health_workouts": hworkouts, "characteristics": hchars,
                    "assessments": claimed_extra["health_assessments"], "medications": claimed_extra["medications"],
                    "medication_doses": claimed_extra["medication_doses"], "labs": claimed_extra["health_labs"],
                    "sensor_records": claimed_extra["sensor_records"], "goals": claimed_extra["health_goals"]},
        "profile_id": user.id,
    })))
}

/// SEC-03: revoke every session for the current account.
pub(crate) async fn logout_all_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    conn.execute(
        "DELETE FROM auth_sessions WHERE user_id=?1",
        params![user.id],
    )
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    Ok(auth_json_response(
        json!({"ok": true, "logged_out_all": true}),
        "",
        0,
        cookie_secure_for(&headers, &db.config),
    ))
}

/// SEC-03: list the current account's sessions (device label, created,
/// last seen, IP prefix). Token hashes are never exposed; the row for
/// the presenting token is flagged `current`.
pub(crate) async fn list_auth_sessions_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let current_hash = token_from_headers(&headers).map(|t| hash_session_token(&t));
    let mut stmt = conn
        .prepare(
            "SELECT token_hash, created_at, expires_at, last_seen_at, device_label, ip_prefix
             FROM auth_sessions WHERE user_id=?1 ORDER BY created_at DESC",
        )
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    let rows = stmt
        .query_map(params![user.id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3).unwrap_or(0),
                row.get::<_, String>(4).unwrap_or_default(),
                row.get::<_, String>(5).unwrap_or_default(),
            ))
        })
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    let mut sessions = Vec::new();
    for row in rows {
        let (token_hash, created_at, expires_at, last_seen_at, device_label, ip_prefix) =
            row.map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
        sessions.push(json!({
            "device_label": device_label,
            "created_at": created_at,
            "expires_at": expires_at,
            "last_seen_at": last_seen_at,
            "ip_prefix": ip_prefix,
            "current": current_hash.as_deref() == Some(token_hash.as_str()),
        }));
    }
    Ok(Json(json!({"sessions": sessions})))
}
