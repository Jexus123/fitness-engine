use axum::body::Bytes;
use axum::{
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use fitness_core::{
    all_kinds, all_one_rm_curves, apply_media_base_to_exercise, authenticate_account,
    body_weight_chart, body_weight_stats, build_insights, compute_rings,
    current_streak_scheduled_as_of, daily_series, day_summary, detect_prs, dummy_password_hash,
    evaluate_awards_scheduled, generate_plan, hash_session_token, import_opengym_json,
    iterations_in_hash, merge_docs, merge_field_level, muscle_map, new_profile_id, one_rm_curve,
    parse_apple_health_xml, parse_strong_hevy_csv, plate_calculator, progression_advice,
    range_flags, routine_session, search_catalog, seed_catalog, session_expiry, session_is_valid,
    session_token_from_entropy, sha256_hex, starter_routine, starter_routines, structural_balance,
    summarize_kind, timestamp_date, trend_comparison, trend_for_kind, validate_assessment,
    validate_characteristics, validate_dose, validate_goal, validate_lab, validate_medication,
    validate_sample, validate_sensor_record, validate_sleep_session, validate_workout,
    verify_password, warmup_sets, year_heatmap, AuthError, BodyWeightEntry, BodyWeightGoal,
    DayActivity, Equipment, Exercise, Experience, Goal, GuidedSession, HealthCharacteristics,
    HealthGoal, HealthKind, HealthSample, HealthWorkout, LabResult, MediaRef, Medication,
    MedicationDose, MentalAssessment, Muscle, PlanRequest, ProgressionSystem, Schedule,
    SensorRecord, Session, SleepSession, SyncDoc, UserAccount, WeeklyRingGoals,
    DEFAULT_PBKDF2_ITERATIONS, LEGACY_PROFILE_ID, SENSOR_PROVENANCES, SENSOR_RECORD_KINDS,
    SESSION_TTL_SECS,
};
use rand::RngCore;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Mutex};

mod xen_mcp;

/// Small SQLite connection pool (v0.10 item 21): replaces the single
/// global Mutex<Connection> that serialised every request. Connections
/// are checked out per handler, returned on drop, and each carries
/// WAL / foreign_keys / busy_timeout pragmas.
pub struct DbPool {
    path: String,
    idle: Mutex<Vec<Connection>>,
}

const POOL_IDLE_MAX: usize = 8;

fn open_conn(path: &str) -> Connection {
    let conn = Connection::open(path).expect("open db connection");
    conn.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;",
    )
    .expect("apply sqlite pragmas");
    conn
}

impl DbPool {
    fn get_conn(&self) -> Connection {
        if let Some(conn) = self.idle.lock().unwrap().pop() {
            return conn;
        }
        open_conn(&self.path)
    }
    fn put_conn(&self, conn: Connection) {
        let mut idle = self.idle.lock().unwrap();
        if idle.len() < POOL_IDLE_MAX {
            idle.push(conn);
        }
    }
}

/// Checked-out pooled connection; derefs to the underlying Connection so
/// every existing `&conn` helper call site works unchanged.
pub struct DbPooled {
    pool: Arc<DbPool>,
    conn: Option<Connection>,
}

impl Deref for DbPooled {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        self.conn.as_ref().expect("pooled connection present")
    }
}

impl DerefMut for DbPooled {
    fn deref_mut(&mut self) -> &mut Connection {
        self.conn.as_mut().expect("pooled connection present")
    }
}

impl Drop for DbPooled {
    fn drop(&mut self) {
        if let Some(conn) = self.conn.take() {
            self.pool.put_conn(conn);
        }
    }
}

pub struct Db {
    pool: Arc<DbPool>,
    /// Auth attempt timestamps (unix secs) keyed by `ip:<ip>` / `email:<email>`
    /// for the login/register rate limit (item 20).
    auth_attempts: Mutex<HashMap<String, Vec<u64>>>,
}
pub type AppState = Arc<Db>;

impl Db {
    pub fn get(&self) -> DbPooled {
        DbPooled {
            pool: self.pool.clone(),
            conn: Some(self.pool.get_conn()),
        }
    }
}

/// Rate limit for auth endpoints (item 20): at most 5 attempts per minute
/// per client IP and per email; the 6th attempt gets 429. Attempts are
/// recorded before password verification so guessing counts.
fn check_auth_rate(
    db: &Db,
    headers: &HeaderMap,
    email: &str,
) -> Result<(), (StatusCode, Json<Value>)> {
    let ip = headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(',').next().unwrap_or(s).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".to_string());
    let email_key = format!(
        "email:{}",
        fitness_core::normalize_email(email).unwrap_or_default()
    );
    let now = now_unix();
    let mut attempts = db.auth_attempts.lock().unwrap();
    for key in [format!("ip:{}", ip), email_key] {
        let stamps = attempts.entry(key).or_default();
        stamps.retain(|s| now.saturating_sub(*s) < 60);
        if stamps.len() >= 5 {
            return Err(err(
                StatusCode::TOO_MANY_REQUESTS,
                "too many authentication attempts; retry shortly",
            ));
        }
        stamps.push(now);
    }
    Ok(())
}

fn err(code: StatusCode, msg: &str) -> (StatusCode, Json<Value>) {
    (code, Json(json!({"error": msg})))
}

// ---------- accounts / auth (v0.3) ----------

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn random_bytes(n: usize) -> Vec<u8> {
    let mut buf = vec![0u8; n];
    rand::rngs::OsRng.fill_bytes(&mut buf);
    buf
}

#[derive(Clone)]
struct AuthUser {
    id: String,
}

fn token_from_headers(headers: &HeaderMap) -> Option<String> {
    if let Some(v) = headers.get(header::AUTHORIZATION) {
        if let Ok(s) = v.to_str() {
            let s = s.trim();
            let rest = s
                .strip_prefix("Bearer ")
                .or_else(|| s.strip_prefix("bearer "))
                .unwrap_or(s);
            if !rest.is_empty() {
                return Some(rest.trim().to_string());
            }
        }
    }
    if let Some(v) = headers.get(header::COOKIE) {
        if let Ok(s) = v.to_str() {
            for part in s.split(';') {
                let part = part.trim();
                if let Some(val) = part.strip_prefix("fitness_session=") {
                    if !val.is_empty() {
                        return Some(val.to_string());
                    }
                }
            }
        }
    }
    None
}

fn row_user(row: &rusqlite::Row) -> rusqlite::Result<UserAccount> {
    Ok(UserAccount {
        id: row.get(0)?,
        email: row.get(1)?,
        display_name: row.get(2)?,
        password_hash: row.get(3)?,
        created_at: row.get(4)?,
    })
}

fn load_all_users(conn: &Connection) -> Vec<UserAccount> {
    let mut stmt = match conn
        .prepare("SELECT id,email,display_name,password_hash,created_at FROM users ORDER BY email")
    {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let rows = match stmt.query_map([], row_user) {
        Ok(r) => r,
        Err(_) => return Vec::new(),
    };
    rows.filter_map(|r| r.ok()).collect()
}

fn load_user_by_id(conn: &Connection, id: &str) -> Option<UserAccount> {
    conn.query_row(
        "SELECT id,email,display_name,password_hash,created_at FROM users WHERE id=?1",
        params![id],
        row_user,
    )
    .optional()
    .ok()
    .flatten()
}

fn auth_user(
    conn: &Connection,
    headers: &HeaderMap,
) -> Result<AuthUser, (StatusCode, Json<Value>)> {
    let token = token_from_headers(headers)
        .ok_or_else(|| err(StatusCode::UNAUTHORIZED, "authentication required"))?;
    let token_hash = hash_session_token(&token);
    let found: Option<(String, i64)> = conn
        .query_row(
            "SELECT user_id, expires_at FROM auth_sessions WHERE token_hash=?1",
            params![token_hash],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    let (user_id, expires_at) =
        found.ok_or_else(|| err(StatusCode::UNAUTHORIZED, "invalid session"))?;
    if !session_is_valid(expires_at.max(0) as u64, now_unix()) {
        let _ = conn.execute(
            "DELETE FROM auth_sessions WHERE token_hash=?1",
            params![token_hash],
        );
        return Err(err(StatusCode::UNAUTHORIZED, "session expired"));
    }
    let user = load_user_by_id(conn, &user_id)
        .ok_or_else(|| err(StatusCode::UNAUTHORIZED, "invalid session"))?;
    Ok(AuthUser { id: user.id })
}

fn make_auth_session(
    conn: &Connection,
    user_id: &str,
) -> Result<(String, u64), (StatusCode, Json<Value>)> {
    let token = session_token_from_entropy(&random_bytes(32))
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    let now = now_unix();
    let expires = session_expiry(now, SESSION_TTL_SECS);
    conn.execute(
        "INSERT INTO auth_sessions (token_hash,user_id,created_at,expires_at) VALUES (?1,?2,?3,?4)",
        params![
            hash_session_token(&token),
            user_id,
            now as i64,
            expires as i64
        ],
    )
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    Ok((token, expires))
}

fn auth_json_response(payload: Value, token: &str, max_age_secs: u64) -> Response {
    let secure = if std::env::var("FITNESS_COOKIE_SECURE").as_deref() == Ok("1") {
        "; Secure"
    } else {
        ""
    };
    let cookie = if max_age_secs == 0 {
        format!(
            "fitness_session=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0{}",
            secure
        )
    } else {
        format!(
            "fitness_session={}; Path=/; HttpOnly; SameSite=Lax; Max-Age={}{}",
            token, max_age_secs, secure
        )
    };
    let mut headers = HeaderMap::new();
    if let Ok(v) = header::HeaderValue::from_str(&cookie) {
        headers.insert(header::SET_COOKIE, v);
    }
    (headers, Json(payload)).into_response()
}

fn authz_err(e: &AuthError) -> (StatusCode, Json<Value>) {
    let code = match e {
        AuthError::EmailTaken => StatusCode::CONFLICT,
        AuthError::ProfileMismatch => StatusCode::FORBIDDEN,
        AuthError::InvalidEmail | AuthError::WeakPassword(_) => StatusCode::BAD_REQUEST,
        _ => StatusCode::BAD_REQUEST,
    };
    err(code, &e.to_string())
}

fn authorize_doc_profile(user_id: &str, profile_id: &str) -> Result<(), (StatusCode, Json<Value>)> {
    fitness_core::authorize_profile(user_id, profile_id).map_err(|e| authz_err(&e))
}

fn session_owner(conn: &Connection, id: &str) -> Option<String> {
    conn.query_row(
        "SELECT profile_id FROM sessions WHERE id=?1",
        params![id],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
}

fn load_sync_doc(conn: &Connection, profile_id: &str, doc_id: &str) -> Option<SyncDoc> {
    let data: String = conn
        .query_row(
            "SELECT data FROM sync_docs WHERE profile_id=?1 AND doc_id=?2",
            params![profile_id, doc_id],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .ok()
        .flatten()?;
    serde_json::from_str(&data).ok()
}

fn save_sync_doc(conn: &Connection, doc: &SyncDoc) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO sync_docs (profile_id,doc_id,revision,deleted,updated_at,data) VALUES (?1,?2,?3,?4,?5,?6)
         ON CONFLICT(profile_id,doc_id) DO UPDATE SET revision=excluded.revision, deleted=excluded.deleted, updated_at=excluded.updated_at, data=excluded.data",
        params![
            doc.profile_id,
            doc.id,
            doc.revision as i64,
            if doc.deleted { 1 } else { 0 },
            doc.updated_at,
            serde_json::to_string(doc).unwrap_or_default()
        ],
    )?;
    Ok(())
}

fn table_column_names(conn: &Connection, table: &str) -> Vec<String> {
    let mut stmt = match conn.prepare(&format!("PRAGMA table_info({})", table)) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let rows = match stmt.query_map([], |row| row.get::<_, String>(1)) {
        Ok(r) => r,
        Err(_) => return Vec::new(),
    };
    rows.filter_map(|r| r.ok()).collect()
}

#[derive(Deserialize)]
struct RegisterPayload {
    email: String,
    #[serde(default)]
    display_name: String,
    password: String,
}

#[derive(Deserialize)]
struct LoginPayload {
    email: String,
    password: String,
}

async fn register_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(p): Json<RegisterPayload>,
) -> Result<Response, (StatusCode, Json<Value>)> {
    check_auth_rate(&db, &headers, &p.email)?;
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
    // PBKDF2 (210k iterations) runs on the blocking pool, outside any
    // DB connection, so it cannot stall other requests (item 20).
    let password_for_hash = p.password.clone();
    let salt = random_bytes(16);
    let password_hash = tokio::task::spawn_blocking(move || {
        fitness_core::hash_password(&password_for_hash, &salt, DEFAULT_PBKDF2_ITERATIONS)
    })
    .await
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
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
    let (token, expires) = make_auth_session(&conn, &account.id)?;
    let mut resp = auth_json_response(
        json!({"user": account.public_json(), "token": token, "token_type": "bearer", "expires_at": expires}),
        &token,
        SESSION_TTL_SECS,
    );
    *resp.status_mut() = StatusCode::CREATED;
    Ok(resp)
}

async fn login_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(p): Json<LoginPayload>,
) -> Result<Response, (StatusCode, Json<Value>)> {
    check_auth_rate(&db, &headers, &p.email)?;
    let users = {
        let conn = db.get();
        load_all_users(&conn)
    };
    // Password verification (PBKDF2) runs on the blocking pool with no
    // DB connection held, so a slow verify cannot stall requests (item 20).
    let email_for_verify = p.email.clone();
    let password_for_verify = p.password.clone();
    let found = tokio::task::spawn_blocking(move || {
        match authenticate_account(&users, &email_for_verify, &password_for_verify) {
            Ok(u) => Some(u.clone()),
            Err(_) => {
                // Unknown email: spend the same PBKDF2 cost against a dummy
                // hash so timing does not reveal which emails exist.
                let email_norm =
                    fitness_core::normalize_email(&email_for_verify).unwrap_or_default();
                if !users.iter().any(|u| u.email == email_norm) {
                    let _ = verify_password(
                        &password_for_verify,
                        &dummy_password_hash(DEFAULT_PBKDF2_ITERATIONS),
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
    // Transparent cost upgrade for hashes minted at a lower iteration count.
    if let Some(it) = iterations_in_hash(&account.password_hash) {
        if it < DEFAULT_PBKDF2_ITERATIONS {
            let password_for_hash = p.password.clone();
            let salt = random_bytes(16);
            let upgraded = tokio::task::spawn_blocking(move || {
                fitness_core::hash_password(&password_for_hash, &salt, DEFAULT_PBKDF2_ITERATIONS)
            })
            .await
            .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
            let _ = conn.execute(
                "UPDATE users SET password_hash=?1 WHERE id=?2",
                params![upgraded, account.id],
            );
        }
    }
    let (token, expires) = make_auth_session(&conn, &account.id)?;
    Ok(auth_json_response(
        json!({"user": account.public_json(), "token": token, "token_type": "bearer", "expires_at": expires}),
        &token,
        SESSION_TTL_SECS,
    ))
}

async fn logout_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, (StatusCode, Json<Value>)> {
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
    ))
}

async fn me_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let account = load_user_by_id(&conn, &user.id)
        .ok_or_else(|| err(StatusCode::UNAUTHORIZED, "invalid session"))?;
    Ok(Json(json!({"user": account.public_json()})))
}

async fn passkey_status_handler() -> Json<Value> {
    Json(json!({
        "webauthn_available": false,
        "rp_id": std::env::var("FITNESS_WEBAUTHN_RP_ID").ok(),
        "credential_store_ready": true,
        "password_sign_in": true,
        "note": "Password sign-in and session tokens are live. The credential store (credentials table, binds credential id + public key to a profile, sign-count clone detection in fitness-core) is ready, but passkey assertion verification needs the XEN system credential/authenticator service. This server does not accept client-supplied passkey blobs as login proof.",
    }))
}

async fn claim_legacy_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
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

/// Insert an exercise only if the id is free (item 4): seed/catalogue
/// rows (owner "") and other profiles' custom rows can never be
/// overwritten through create/import paths. Returns true if inserted.
fn insert_exercise_new(conn: &Connection, e: &Exercise, owner: &str) -> bool {
    match conn.execute(
        "INSERT OR IGNORE INTO exercises (id,name,primary_muscle,secondary_json,equipment_json,body_part,category,instructions_json,custom,media_ref,media_json,owner_profile_id)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
        params![
            e.id,
            e.name,
            e.primary.as_str(),
            serde_json::to_string(&e.secondary).unwrap_or_else(|_| "[]".into()),
            serde_json::to_string(&e.equipment).unwrap_or_else(|_| "null".into()),
            e.body_part,
            e.category,
            serde_json::to_string(&e.instructions).unwrap_or_else(|_| "[]".into()),
            if e.custom { 1 } else { 0 },
            e.media_ref,
            serde_json::to_string(&e.media).unwrap_or_else(|_| "[]".into()),
            owner,
        ],
    ) {
        Ok(n) => n == 1,
        Err(_) => false,
    }
}

/// Update only the caller's own custom exercise row. Returns true if updated.
fn update_own_exercise(conn: &Connection, e: &Exercise, owner: &str) -> bool {
    match conn.execute(
        "UPDATE exercises SET name=?2, primary_muscle=?3, secondary_json=?4, equipment_json=?5,
           body_part=?6, category=?7, instructions_json=?8, custom=1, media_ref=?9, media_json=?10
         WHERE id=?1 AND owner_profile_id=?11 AND custom=1",
        params![
            e.id,
            e.name,
            e.primary.as_str(),
            serde_json::to_string(&e.secondary).unwrap_or_else(|_| "[]".into()),
            serde_json::to_string(&e.equipment).unwrap_or_else(|_| "null".into()),
            e.body_part,
            e.category,
            serde_json::to_string(&e.instructions).unwrap_or_else(|_| "[]".into()),
            e.media_ref,
            serde_json::to_string(&e.media).unwrap_or_else(|_| "[]".into()),
            owner,
        ],
    ) {
        Ok(n) => n == 1,
        Err(_) => false,
    }
}

/// Owner of an exercise id: None = no such row, Some("") = shared
/// seed/catalogue row, Some(profile) = that profile's custom row.
fn exercise_owner(conn: &Connection, id: &str) -> Option<String> {
    conn.query_row(
        "SELECT owner_profile_id FROM exercises WHERE id=?1",
        params![id],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
}

/// Server-side slug for generated exercise ids (item 4): lowercase
/// alphanumerics joined by single dashes, truncated, never empty.
fn sanitise_exercise_slug(name: &str) -> String {
    let mut out = String::new();
    let mut last_dash = true; // trims leading separators
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash {
            out.push('-');
            last_dash = true;
        }
        if out.len() >= 48 {
            break;
        }
    }
    let slug = out.trim_end_matches('-');
    if slug.is_empty() {
        "custom-exercise".to_string()
    } else {
        slug.to_string()
    }
}

fn row_exercise(row: &rusqlite::Row) -> rusqlite::Result<Exercise> {
    let sec_str: String = row.get(3)?;
    let eq_str: String = row.get(4)?;
    let ins_str: String = row.get(7)?;
    let custom: i64 = row.get(8)?;
    Ok(Exercise {
        id: row.get(0)?,
        name: row.get(1)?,
        primary: Muscle::from_loose(&row.get::<_, String>(2)?),
        secondary: serde_json::from_str(&sec_str).unwrap_or_default(),
        equipment: serde_json::from_str(&eq_str).unwrap_or(Equipment::BodyWeight),
        body_part: row.get(5)?,
        category: row.get(6)?,
        instructions: serde_json::from_str(&ins_str).unwrap_or_default(),
        custom: custom != 0,
        media_ref: row.get(9)?,
        media: {
            let media_str: String = row
                .get::<_, Option<String>>(10)?
                .unwrap_or_else(|| "[]".to_string());
            serde_json::from_str::<Vec<MediaRef>>(&media_str).unwrap_or_default()
        },
    })
}

const EX_COLS: &str = "id,name,primary_muscle,secondary_json,equipment_json,body_part,category,instructions_json,custom,media_ref,media_json,owner_profile_id";

fn load_catalog(conn: &Connection) -> Vec<Exercise> {
    load_catalog_for(conn, None)
}

/// Shared seed/catalogue rows (owner "") plus, when signed in, the
/// caller's own custom exercises. Other profiles' customs stay invisible.
fn load_catalog_for(conn: &Connection, owner: Option<&str>) -> Vec<Exercise> {
    let (sql, rows): (String, Vec<Exercise>) = match owner {
        Some(uid) => {
            let sql = format!("SELECT {} FROM exercises WHERE owner_profile_id='' OR owner_profile_id=?1 ORDER BY name", EX_COLS);
            let mut stmt = conn.prepare(&sql).expect("prepare catalog");
            let rows = stmt
                .query_map(params![uid], row_exercise)
                .expect("query catalog");
            (sql, rows.filter_map(|r| r.ok()).collect())
        }
        None => {
            let sql = format!(
                "SELECT {} FROM exercises WHERE owner_profile_id='' ORDER BY name",
                EX_COLS
            );
            let mut stmt = conn.prepare(&sql).expect("prepare catalog");
            let rows = stmt.query_map([], row_exercise).expect("query catalog");
            (sql, rows.filter_map(|r| r.ok()).collect())
        }
    };
    let _ = sql;
    rows
}

fn load_sessions(conn: &Connection, profile_id: &str) -> Vec<Session> {
    let mut stmt = conn
        .prepare("SELECT data FROM sessions WHERE profile_id=?1 ORDER BY date, id")
        .expect("prepare sessions");
    let rows = stmt
        .query_map(params![profile_id], |row| row.get::<_, String>(0))
        .expect("query sessions");
    rows.filter_map(|r| r.ok())
        .filter_map(|s| serde_json::from_str(&s).ok())
        .collect()
}

fn media_base() -> String {
    std::env::var("FITNESS_MEDIA_BASE_URL").unwrap_or_default()
}

fn with_media_base(mut ex: Exercise) -> Exercise {
    let base = media_base();
    if !base.is_empty() {
        apply_media_base_to_exercise(&mut ex, &base);
    }
    ex
}

fn load_session_by_id(conn: &Connection, profile_id: &str, id: &str) -> Option<Session> {
    let data: Option<String> = match conn
        .query_row(
            "SELECT data FROM sessions WHERE profile_id=?1 AND id=?2",
            params![profile_id, id],
            |r| r.get(0),
        )
        .optional()
    {
        Ok(v) => v,
        Err(_) => None,
    };
    let data = data?;
    serde_json::from_str(&data).ok()
}

fn load_body_weights(conn: &Connection, profile_id: &str) -> Vec<BodyWeightEntry> {
    let mut stmt = conn
        .prepare("SELECT date,weight_kg,note FROM body_weights WHERE profile_id=?1 ORDER BY date")
        .expect("prepare body_weights");
    let rows = stmt
        .query_map(params![profile_id], |row| {
            Ok(BodyWeightEntry {
                date: row.get(0)?,
                weight_kg: row.get(1)?,
                note: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
            })
        })
        .expect("query body_weights");
    rows.filter_map(|r| r.ok()).collect()
}

fn load_activities(conn: &Connection, profile_id: &str) -> Vec<DayActivity> {
    let mut stmt = conn
        .prepare("SELECT date,move_kcal,exercise_min,stand_hours,steps FROM activities WHERE profile_id=?1 ORDER BY date")
        .expect("prepare activities");
    let rows = stmt
        .query_map(params![profile_id], |row| {
            Ok(DayActivity {
                date: row.get(0)?,
                move_kcal: row.get(1)?,
                exercise_min: row.get(2)?,
                stand_hours: row.get(3)?,
                steps: row.get(4)?,
            })
        })
        .expect("query activities");
    rows.filter_map(|r| r.ok()).collect()
}

fn upsert_session(conn: &Connection, profile_id: &str, s: &Session) -> rusqlite::Result<()> {
    if let Some(owner) = session_owner(conn, &s.id) {
        if owner != profile_id {
            return Err(rusqlite::Error::InvalidColumnIndex(0));
        }
    }
    conn.execute(
        "INSERT INTO sessions (id,date,title,data,profile_id) VALUES (?1,?2,?3,?4,?5)
         ON CONFLICT(id) DO UPDATE SET date=excluded.date, title=excluded.title, data=excluded.data
         WHERE sessions.profile_id = excluded.profile_id",
        params![
            s.id,
            s.date,
            s.title,
            serde_json::to_string(s).unwrap_or_default(),
            profile_id
        ],
    )?;
    Ok(())
}

async fn health(State(db): State<AppState>) -> Json<Value> {
    let conn = db.get();
    let exercises: i64 = conn
        .query_row("SELECT COUNT(*) FROM exercises", [], |r| r.get(0))
        .unwrap_or(0);
    let users: i64 = conn
        .query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))
        .unwrap_or(0);
    Json(json!({
        "ok": true, "service": "fitness", "version": "0.10.0",
        "exercises": exercises, "routines": starter_routines().len(), "users": users,
        "health_kinds": all_kinds().len(),
        "health": "unified health engine (samples/sleep/workouts/characteristics per profile); catalogue at GET /api/health/types",
        "auth": "password accounts required for data APIs; passkey credential store ready (platform verification pending)",
        "xen_sensors": "GET /api/xen/capabilities; POST /api/xen/sensor-records/collect; POST /api/xen/health-samples/collect",
        "mcp": "POST /mcp (JSON-RPC tools/list + tools/call; same session auth, profile-scoped)"
    }))
}

#[derive(Deserialize)]
struct ExerciseQuery {
    q: Option<String>,
    muscle: Option<String>,
    equipment: Option<String>,
}

async fn list_exercises(
    State(db): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<ExerciseQuery>,
) -> Json<Value> {
    let conn = db.get();
    let owner = auth_user(&conn, &headers).ok().map(|u| u.id);
    let catalog = load_catalog_for(&conn, owner.as_deref());
    let muscle = q.muscle.as_deref().map(Muscle::from_loose);
    let equipment = q.equipment.as_deref().map(Equipment::from_loose);
    let eq_ref = equipment.as_ref();
    let found = search_catalog(&catalog, q.q.as_deref().unwrap_or(""), muscle, eq_ref);
    let items: Vec<Exercise> = found
        .into_iter()
        .map(|e| with_media_base(e.clone()))
        .collect();
    Json(json!({"count": items.len(), "exercises": items}))
}

async fn get_exercise(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let caller = auth_user(&conn, &headers).ok().map(|u| u.id);
    if let Some(owner) = exercise_owner(&conn, &id) {
        if !owner.is_empty() && caller.as_deref() != Some(owner.as_str()) {
            return Err(err(StatusCode::NOT_FOUND, "exercise not found"));
        }
    }
    let sql = format!("SELECT {} FROM exercises WHERE id=?1", EX_COLS);
    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    let found = stmt
        .query_row(params![id], row_exercise)
        .optional()
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    match found {
        Some(ex) => Ok(Json(json!(with_media_base(ex)))),
        None => Err(err(StatusCode::NOT_FOUND, "exercise not found")),
    }
}

async fn create_exercise(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(mut ex): Json<Exercise>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    ex.custom = true;
    let requested = ex.id.trim().to_string();
    if !requested.is_empty() {
        if let Some(owner) = exercise_owner(&conn, &requested) {
            if owner == user.id {
                // Update own custom exercise by id.
                ex.id = requested;
                if update_own_exercise(&conn, &ex, &user.id) {
                    return Ok(Json(json!({"saved": ex.id, "exercise": ex})));
                }
                return Err(err(StatusCode::CONFLICT, "could not update exercise"));
            }
            // Seed/catalogue row or another profile's exercise: never
            // overwritten (the band-row rename exploit, item 4).
            return Err(err(
                StatusCode::CONFLICT,
                "exercise id already exists in the shared catalogue or another profile",
            ));
        }
    }
    // New custom exercise: id generated server-side from a sanitised
    // slug plus a random suffix; client-supplied ids are not trusted.
    let slug = sanitise_exercise_slug(&ex.name);
    for _ in 0..8 {
        let suffix: String = random_bytes(4)
            .iter()
            .map(|b| format!("{:02x}", b))
            .collect();
        let id = format!("{}-{}", slug, suffix);
        if exercise_owner(&conn, &id).is_none() {
            ex.id = id;
            if insert_exercise_new(&conn, &ex, &user.id) {
                return Ok(Json(json!({"saved": ex.id, "exercise": ex})));
            }
        }
    }
    Err(err(
        StatusCode::CONFLICT,
        "could not allocate a unique exercise id",
    ))
}

#[derive(Deserialize)]
struct ImportCatalogPayload {
    exercises: Vec<Value>,
}

async fn import_catalog(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<ImportCatalogPayload>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let _user = auth_user(&conn, &headers)?;
    let mut imported = 0usize;
    let mut skipped = 0usize;
    let mut errors: Vec<String> = Vec::new();
    for v in &payload.exercises {
        match import_opengym_json(&v.to_string()) {
            Ok(mut ex) => {
                ex.custom = false;
                // Never overwrite an existing row (seed or custom, item 4).
                if insert_exercise_new(&conn, &ex, "") {
                    imported += 1;
                } else {
                    skipped += 1;
                }
            }
            Err(e) => errors.push(e),
        }
    }
    Ok(Json(
        json!({"imported": imported, "skipped": skipped, "errors": errors}),
    ))
}

#[derive(Deserialize)]
struct PlanPayload {
    goal: String,
    days_per_week: u8,
    session_minutes: u32,
    equipment: Vec<String>,
    experience: String,
}

async fn generate_plan_handler(
    State(db): State<AppState>,
    Json(p): Json<PlanPayload>,
) -> Json<Value> {
    let goal = match p.goal.to_lowercase().as_str() {
        "strength" => Goal::Strength,
        "fat_loss" | "fatloss" | "weight_loss" => Goal::FatLoss,
        "general" => Goal::General,
        _ => Goal::Hypertrophy,
    };
    let experience = match p.experience.to_lowercase().as_str() {
        "advanced" => Experience::Advanced,
        "intermediate" => Experience::Intermediate,
        _ => Experience::Beginner,
    };
    let conn = db.get();
    let catalog = load_catalog(&conn);
    let req = PlanRequest {
        goal,
        days_per_week: p.days_per_week,
        session_minutes: p.session_minutes,
        equipment: p
            .equipment
            .iter()
            .map(|s| Equipment::from_loose(s))
            .collect(),
        experience,
    };
    Json(json!(generate_plan(&catalog, &req)))
}

#[derive(Deserialize)]
struct SchedulePayload {
    schedule: Schedule,
    date: String,
    rotation_index: usize,
}

async fn resolve_schedule(Json(p): Json<SchedulePayload>) -> Json<Value> {
    Json(json!({"date": p.date, "resolved": p.schedule.resolve(&p.date, p.rotation_index)}))
}

#[derive(Deserialize)]
struct LimitQuery {
    limit: Option<i64>,
}

async fn list_sessions(
    State(db): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<LimitQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let mut sessions = load_sessions(&conn, &user.id);
    let limit = q.limit.unwrap_or(50).max(1) as usize;
    sessions.reverse();
    sessions.truncate(limit);
    Ok(Json(json!({"count": sessions.len(), "sessions": sessions})))
}

async fn save_session(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(mut session): Json<Session>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    if session.id.trim().is_empty() {
        // Session ids are generated server-side when the caller sends none.
        loop {
            let suffix: String = random_bytes(6)
                .iter()
                .map(|b| format!("{:02x}", b))
                .collect();
            let candidate = format!("session-{}", suffix);
            if session_owner(&conn, &candidate).is_none() {
                session.id = candidate;
                break;
            }
        }
    } else if let Some(owner) = session_owner(&conn, &session.id) {
        if owner != user.id {
            return Err(err(
                StatusCode::FORBIDDEN,
                "session belongs to another profile",
            ));
        }
        // Id clash (item 23): conflict, not a silent overwrite or a 500.
        // Updates go through PUT /api/sessions/{id}.
        return Err(err(
            StatusCode::CONFLICT,
            "session id already exists; use PUT /api/sessions/{id} to update it",
        ));
    }
    let prior: Vec<Session> = load_sessions(&conn, &user.id)
        .into_iter()
        .filter(|s| s.id != session.id)
        .collect();
    let prs = detect_prs(&prior, &session);
    upsert_session(&conn, &user.id, &session)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    Ok(Json(json!({"saved": session.id, "prs": prs})))
}

async fn get_session(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    match load_session_by_id(&conn, &user.id, &id) {
        Some(s) => Ok(Json(json!(s))),
        None => Err(err(StatusCode::NOT_FOUND, "session not found")),
    }
}

async fn update_session(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(mut session): Json<Session>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    session.id = id.clone();
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    if load_session_by_id(&conn, &user.id, &id).is_none() {
        return Err(err(StatusCode::NOT_FOUND, "session not found"));
    }
    let prior: Vec<Session> = load_sessions(&conn, &user.id)
        .into_iter()
        .filter(|s| s.id != session.id)
        .collect();
    let prs = detect_prs(&prior, &session);
    upsert_session(&conn, &user.id, &session)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    Ok(Json(
        json!({"saved": session.id, "prs": prs, "session": session}),
    ))
}

#[derive(Deserialize)]
struct PatchSessionPayload {
    date: Option<String>,
    title: Option<String>,
    notes: Option<String>,
}

async fn patch_session(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(patch): Json<PatchSessionPayload>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let mut session = load_session_by_id(&conn, &user.id, &id)
        .ok_or_else(|| err(StatusCode::NOT_FOUND, "session not found"))?;
    if let Some(date) = &patch.date {
        if !session.reschedule(date) {
            return Err(err(
                StatusCode::BAD_REQUEST,
                "invalid date (expected YYYY-MM-DD)",
            ));
        }
    }
    if let Some(title) = &patch.title {
        session.title = title.clone();
    }
    if let Some(notes) = &patch.notes {
        session.notes = notes.clone();
    }
    upsert_session(&conn, &user.id, &session)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    Ok(Json(json!({"saved": session.id, "session": session})))
}

async fn delete_session(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let n = conn
        .execute(
            "DELETE FROM sessions WHERE id=?1 AND profile_id=?2",
            params![id, user.id],
        )
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    if n == 0 {
        Err(err(StatusCode::NOT_FOUND, "session not found"))
    } else {
        Ok(Json(json!({"deleted": id})))
    }
}

// ---------- Guided sessions ----------

async fn guided_start(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(session): Json<Session>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let history: Vec<Session> = load_sessions(&conn, &user.id)
        .into_iter()
        .filter(|s| s.id != session.id)
        .collect();
    let mut guided = GuidedSession::new(session);
    guided.autofill_from_history(&history);
    Ok(Json(guided.snapshot()))
}

#[derive(Deserialize)]
struct GuidedRoutinePayload {
    routine_id: String,
    #[serde(default)]
    day_index: usize,
    date: String,
    id: Option<String>,
}

async fn guided_routine(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(p): Json<GuidedRoutinePayload>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let id =
        p.id.unwrap_or_else(|| format!("{}-day{}-{}", p.routine_id, p.day_index, p.date));
    let session = routine_session(&p.routine_id, p.day_index, &p.date, id)
        .ok_or_else(|| err(StatusCode::NOT_FOUND, "routine or day not found"))?;
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let history: Vec<Session> = load_sessions(&conn, &user.id)
        .into_iter()
        .filter(|s| s.id != session.id)
        .collect();
    let mut guided = GuidedSession::new(session);
    guided.autofill_from_history(&history);
    Ok(Json(guided.snapshot()))
}

#[derive(Deserialize)]
struct GuidedCompletePayload {
    session: Session,
    index: usize,
    weight_kg: Option<f64>,
    reps: Option<u32>,
    rir: Option<f64>,
    #[serde(default)]
    skip: bool,
}

async fn guided_complete(Json(p): Json<GuidedCompletePayload>) -> Json<Value> {
    let mut guided = GuidedSession::new(p.session);
    guided.index = p.index.min(guided.order.len());
    if p.skip {
        guided.skip_current();
    } else {
        guided.complete_current_full(p.weight_kg, p.reps, p.rir);
    }
    if guided.is_finished() {
        guided.session.completed = true;
    }
    Json(guided.snapshot())
}

// ---------- Starter routines ----------

async fn list_routines() -> Json<Value> {
    Json(json!({"routines": starter_routines()}))
}

async fn get_routine(Path(id): Path<String>) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    match starter_routine(&id) {
        Some(r) => Ok(Json(json!(r))),
        None => Err(err(StatusCode::NOT_FOUND, "routine not found")),
    }
}

#[derive(Deserialize)]
struct RoutineSessionPayload {
    #[serde(default)]
    day_index: usize,
    date: String,
    id: Option<String>,
}

async fn routine_session_handler(
    Path(id): Path<String>,
    Json(p): Json<RoutineSessionPayload>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let sid =
        p.id.unwrap_or_else(|| format!("{}-day{}-{}", id, p.day_index, p.date));
    match routine_session(&id, p.day_index, &p.date, sid) {
        Some(s) => Ok(Json(json!(s))),
        None => Err(err(StatusCode::NOT_FOUND, "routine or day not found")),
    }
}

// ---------- Body weight ----------

async fn save_body_weight(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(entry): Json<BodyWeightEntry>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    if fitness_core::date_to_day_number(&entry.date).is_none() {
        return Err(err(
            StatusCode::BAD_REQUEST,
            "invalid date (expected YYYY-MM-DD)",
        ));
    }
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    conn.execute(
        "INSERT INTO body_weights (profile_id,date,weight_kg,note) VALUES (?1,?2,?3,?4)
         ON CONFLICT(profile_id,date) DO UPDATE SET weight_kg=excluded.weight_kg, note=excluded.note",
        params![user.id, entry.date, entry.weight_kg, entry.note],
    )
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    let entries = load_body_weights(&conn, &user.id);
    Ok(Json(
        json!({"saved": entry.date, "stats": body_weight_stats(&entries), "entries": entries}),
    ))
}

#[derive(Deserialize)]
struct BodyWeightQuery {
    target_kg: Option<f64>,
    weekly_rate_kg: Option<f64>,
}

async fn list_body_weight(
    State(db): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<BodyWeightQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let entries = load_body_weights(&conn, &user.id);
    let goal = match (q.target_kg, q.weekly_rate_kg) {
        (Some(t), Some(r)) => Some(BodyWeightGoal {
            target_kg: t,
            weekly_rate_kg: r,
        }),
        _ => None,
    };
    Ok(Json(json!({
        "entries": entries,
        "stats": body_weight_stats(&entries),
        "goal": goal,
        "chart": body_weight_chart(&entries, goal),
    })))
}

// ---------- Progress depth ----------

async fn heatmap_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<DateQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let end = q.date.unwrap_or_else(|| chrono_today());
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let cells = year_heatmap(
        &load_activities(&conn, &user.id),
        &load_sessions(&conn, &user.id),
        &end,
    );
    Ok(Json(json!({"end_date": end, "cells": cells})))
}

async fn muscle_map_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<DateQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let date = q.date.unwrap_or_else(|| chrono_today());
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let map = muscle_map(
        &load_sessions(&conn, &user.id),
        &load_catalog_for(&conn, Some(&user.id)),
        &date,
    );
    Ok(Json(json!({"date": date, "muscle_map": map})))
}

async fn one_rm_all_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(
        json!({"curves": all_one_rm_curves(&load_sessions(&conn, &user.id))}),
    ))
}

async fn one_rm_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(
        json!({"exercise_id": id, "curve": one_rm_curve(&load_sessions(&conn, &user.id), &id)}),
    ))
}

async fn structural_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(
        json!({"rows": structural_balance(&load_sessions(&conn, &user.id), &load_catalog_for(&conn, Some(&user.id)))}),
    ))
}

#[derive(Deserialize)]
struct ProgressionPayload {
    system: String,
    muscle: String,
    weight_kg: f64,
    #[serde(default)]
    performed: Vec<u32>,
    range: (u32, u32),
    #[serde(default)]
    sets: u32,
}

async fn progression_handler(
    Json(p): Json<ProgressionPayload>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let system = match p.system.to_lowercase().as_str() {
        "linear" => ProgressionSystem::Linear,
        "greyskull" | "greyskull_lp" => ProgressionSystem::Greyskull,
        "double" | "double_progression" => ProgressionSystem::Double,
        "triple" | "triple_progression" => ProgressionSystem::Triple,
        "time" => ProgressionSystem::Time,
        _ => {
            return Err(err(
                StatusCode::BAD_REQUEST,
                "unknown progression system (linear|greyskull|double|triple|time)",
            ))
        }
    };
    let sets = if p.sets > 0 {
        p.sets
    } else {
        p.performed.len() as u32
    };
    let advice = progression_advice(
        system,
        Muscle::from_loose(&p.muscle),
        p.weight_kg,
        &p.performed,
        p.range,
        sets,
    );
    Ok(Json(json!(advice)))
}

// ---------- Sync merge + pairing (foundations) ----------

#[derive(Deserialize)]
struct SyncMergePayload {
    local: SyncDoc,
    remote: SyncDoc,
}

async fn sync_merge(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(p): Json<SyncMergePayload>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let uid = {
        let conn = db.get();
        auth_user(&conn, &headers)?.id
    };
    authorize_doc_profile(&uid, &p.local.profile_id)?;
    authorize_doc_profile(&uid, &p.remote.profile_id)?;
    match merge_docs(p.local, p.remote) {
        Ok(merged) => Ok(Json(json!({"merged": merged}))),
        Err(conflict) => Err((StatusCode::CONFLICT, Json(json!({"conflict": conflict})))),
    }
}

#[derive(Deserialize)]
struct SyncFieldMergePayload {
    base: SyncDoc,
    local: SyncDoc,
    remote: SyncDoc,
}

async fn sync_merge_field(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(p): Json<SyncFieldMergePayload>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let uid = {
        let conn = db.get();
        auth_user(&conn, &headers)?.id
    };
    authorize_doc_profile(&uid, &p.local.profile_id)?;
    authorize_doc_profile(&uid, &p.remote.profile_id)?;
    authorize_doc_profile(&uid, &p.base.profile_id)?;
    match merge_field_level(&p.base, p.local, p.remote) {
        Ok(merged) => Ok(Json(json!({"merged": merged}))),
        Err(conflict) => Err((StatusCode::CONFLICT, Json(json!({"conflict": conflict})))),
    }
}

#[derive(Deserialize)]
struct PairingPayload {
    material: String,
    #[serde(default)]
    counter: u64,
}

async fn pairing_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(p): Json<PairingPayload>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    {
        let conn = db.get();
        auth_user(&conn, &headers)?;
    }
    Ok(Json(
        json!({"code": fitness_core::generate_pairing_code(&p.material, p.counter)}),
    ))
}

// Stored per-profile sync docs behind the merge contract: a PUT merges
// against the stored revision (409-style conflict returns both sides),
// a GET returns only the caller's own document.
async fn sync_put_doc(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(mut doc): Json<SyncDoc>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    doc.id = id.clone();
    if doc.profile_id.is_empty() {
        doc.profile_id = user.id.clone();
    }
    authorize_doc_profile(&user.id, &doc.profile_id)?;
    let stored = match load_sync_doc(&conn, &user.id, &id) {
        Some(existing) => match merge_docs(existing, doc) {
            Ok(m) => m,
            Err(conflict) => {
                return Err((StatusCode::CONFLICT, Json(json!({"conflict": conflict}))))
            }
        },
        None => doc,
    };
    save_sync_doc(&conn, &stored)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    Ok(Json(json!({"stored": stored})))
}

async fn sync_get_doc(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    match load_sync_doc(&conn, &user.id, &id) {
        Some(doc) => Ok(Json(json!(doc))),
        None => Err(err(StatusCode::NOT_FOUND, "sync doc not found")),
    }
}

async fn sync_list_docs(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let mut stmt = conn
        .prepare("SELECT data FROM sync_docs WHERE profile_id=?1 ORDER BY doc_id")
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    let rows = stmt
        .query_map(params![user.id], |row| row.get::<_, String>(0))
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    let docs: Vec<SyncDoc> = rows
        .filter_map(|r| r.ok())
        .filter_map(|s| serde_json::from_str(&s).ok())
        .collect();
    Ok(Json(json!({"count": docs.len(), "docs": docs})))
}

// ---------- Export / import ----------

async fn export_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(json!({
        "version": "0.10.0",
        "exported_at": chrono_today(),
        "profile_id": user.id,
        "exercises": load_catalog_for(&conn, Some(&user.id)),
        "sessions": load_sessions(&conn, &user.id),
        "activities": load_activities(&conn, &user.id),
        "body_weights": load_body_weights(&conn, &user.id),
        "health_samples": load_health_samples(&conn, &user.id),
        "sleep_sessions": load_health_sleep(&conn, &user.id),
        "health_workouts": load_health_workouts(&conn, &user.id),
        "characteristics": load_health_characteristics(&conn, &user.id),
        "assessments": load_assessments(&conn, &user.id),
        "medications": load_medications(&conn, &user.id),
        "medication_doses": load_medication_doses(&conn, &user.id),
        "labs": load_labs(&conn, &user.id),
        "sensor_records": load_sensor_records(&conn, &user.id),
        "goals": load_goals(&conn, &user.id),
    })))
}

fn csv_escape(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

async fn export_sessions_csv(
    State(db): State<AppState>,
    req_headers: HeaderMap,
) -> Result<Response, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &req_headers)?;
    let sessions = load_sessions(&conn, &user.id);
    let mut out =
        String::from("date,title,exercise,weight_kg,reps,duration_sec,rpe,rir,kind,done\n");
    for s in &sessions {
        for b in &s.blocks {
            for e in &b.exercises {
                for set in &e.sets {
                    let f = |v: Option<f64>| v.map(|x| x.to_string()).unwrap_or_default();
                    out.push_str(&format!(
                        "{},{},{},{},{},{},{},{},{},{}\n",
                        csv_escape(&s.date),
                        csv_escape(&s.title),
                        csv_escape(&e.name),
                        f(set.weight_kg),
                        set.reps.map(|x| x.to_string()).unwrap_or_default(),
                        set.duration_sec.map(|x| x.to_string()).unwrap_or_default(),
                        f(set.rpe),
                        f(set.rir),
                        format!("{:?}", set.kind).to_lowercase(),
                        if set.done { "true" } else { "false" },
                    ));
                }
            }
        }
    }
    let mut headers = axum::http::HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("text/csv; charset=utf-8"),
    );
    Ok((headers, out).into_response())
}

async fn import_full_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let arr = |key: &str| -> Vec<Value> {
        v.get(key)
            .and_then(|x| x.as_array())
            .cloned()
            .unwrap_or_default()
    };
    let mut counts = json!({"exercises": 0, "sessions": 0, "activities": 0, "body_weights": 0, "health_samples": 0, "sleep_sessions": 0, "health_workouts": 0, "characteristics": 0, "assessments": 0, "medications": 0, "medication_doses": 0, "labs": 0, "sensor_records": 0, "goals": 0});
    for item in arr("exercises") {
        if let Ok(ex) = serde_json::from_value::<Exercise>(item) {
            let owner = if ex.custom { user.id.as_str() } else { "" };
            if insert_exercise_new(&conn, &ex, owner) {
                counts["exercises"] = json!(counts["exercises"].as_u64().unwrap_or(0) + 1);
            }
        }
    }
    for item in arr("sessions") {
        if let Ok(s) = serde_json::from_value::<Session>(item) {
            if session_owner(&conn, &s.id)
                .map(|o| o != user.id)
                .unwrap_or(false)
            {
                continue;
            }
            if upsert_session(&conn, &user.id, &s).is_ok() {
                counts["sessions"] = json!(counts["sessions"].as_u64().unwrap_or(0) + 1);
            }
        }
    }
    for item in arr("activities") {
        if let Ok(a) = serde_json::from_value::<DayActivity>(item) {
            let _ = conn.execute(
                "INSERT INTO activities (profile_id,date,move_kcal,exercise_min,stand_hours,steps) VALUES (?1,?2,?3,?4,?5,?6)
                 ON CONFLICT(profile_id,date) DO UPDATE SET move_kcal=excluded.move_kcal, exercise_min=excluded.exercise_min,
                   stand_hours=excluded.stand_hours, steps=excluded.steps",
                params![user.id, a.date, a.move_kcal, a.exercise_min, a.stand_hours, a.steps],
            );
            counts["activities"] = json!(counts["activities"].as_u64().unwrap_or(0) + 1);
        }
    }
    for item in arr("body_weights") {
        if let Ok(e) = serde_json::from_value::<BodyWeightEntry>(item) {
            let _ = conn.execute(
                "INSERT INTO body_weights (profile_id,date,weight_kg,note) VALUES (?1,?2,?3,?4)
                 ON CONFLICT(profile_id,date) DO UPDATE SET weight_kg=excluded.weight_kg, note=excluded.note",
                params![user.id, e.date, e.weight_kg, e.note],
            );
            counts["body_weights"] = json!(counts["body_weights"].as_u64().unwrap_or(0) + 1);
        }
    }
    {
        let mut items = arr("health_samples");
        items.extend(arr("samples"));
        let wrap = json!({"samples": items});
        let out = apply_sample_batch(&conn, &user.id, &wrap);
        counts["health_samples"] = json!(out.accepted);
    }
    {
        let out = apply_sleep_batch(
            &conn,
            &user.id,
            &json!({"sleep_sessions": arr("sleep_sessions")}),
        );
        counts["sleep_sessions"] = json!(out.accepted);
    }
    {
        let out = apply_workout_batch(
            &conn,
            &user.id,
            &json!({"health_workouts": arr("health_workouts")}),
        );
        counts["health_workouts"] = json!(out.accepted);
    }
    {
        let out =
            apply_assessment_batch(&conn, &user.id, &json!({"assessments": arr("assessments")}));
        counts["assessments"] = json!(out.accepted);
        let out =
            apply_medication_batch(&conn, &user.id, &json!({"medications": arr("medications")}));
        counts["medications"] = json!(out.accepted);
        let out = apply_dose_batch(
            &conn,
            &user.id,
            &json!({"medication_doses": arr("medication_doses")}),
        );
        counts["medication_doses"] = json!(out.accepted);
        let out = apply_lab_batch(&conn, &user.id, &json!({"labs": arr("labs")}));
        counts["labs"] = json!(out.accepted);
        let out = apply_sensor_batch(
            &conn,
            &user.id,
            &json!({"sensor_records": arr("sensor_records")}),
        );
        counts["sensor_records"] = json!(out.accepted);
        let out = apply_goal_batch(&conn, &user.id, &json!({"goals": arr("goals")}));
        counts["goals"] = json!(out.accepted);
    }
    if let Some(c) = v.get("characteristics") {
        if !c.is_null() {
            if let Ok(raw) = serde_json::from_value::<HealthCharacteristics>(c.clone()) {
                if let Ok(c) = validate_characteristics(raw) {
                    let _ = conn.execute(
                        "INSERT INTO health_characteristics (profile_id,data_json) VALUES (?1,?2) ON CONFLICT(profile_id) DO UPDATE SET data_json=excluded.data_json",
                        params![user.id, serde_json::to_string(&c).unwrap_or_else(|_| "{}".into())],
                    );
                    counts["characteristics"] = json!(1);
                }
            }
        }
    }
    Ok(Json(json!({"imported": counts})))
}

#[derive(Deserialize)]
struct ActivityPayload {
    date: String,
    move_kcal: f64,
    exercise_min: f64,
    stand_hours: f64,
    steps: u32,
}

async fn save_activity(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(a): Json<ActivityPayload>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    conn.execute(
        "INSERT INTO activities (profile_id,date,move_kcal,exercise_min,stand_hours,steps) VALUES (?1,?2,?3,?4,?5,?6)
         ON CONFLICT(profile_id,date) DO UPDATE SET move_kcal=excluded.move_kcal, exercise_min=excluded.exercise_min,
           stand_hours=excluded.stand_hours, steps=excluded.steps",
        params![user.id, a.date, a.move_kcal, a.exercise_min, a.stand_hours, a.steps],
    )
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    Ok(Json(json!({"saved": a.date})))
}

#[derive(Deserialize)]
struct DateQuery {
    date: Option<String>,
}

/// Per-user ring goals (item 18): stored WeeklyRingGoals JSON per
/// profile. `RingGoals::default()` is only the new-user starting point.
fn load_ring_goals(conn: &Connection, profile_id: &str) -> WeeklyRingGoals {
    let data: Option<String> = conn
        .query_row(
            "SELECT data_json FROM ring_goals WHERE profile_id=?1",
            params![profile_id],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten();
    let goals: WeeklyRingGoals = data
        .and_then(|d| serde_json::from_str(&d).ok())
        .unwrap_or_default();
    if goals.validate().is_ok() {
        goals
    } else {
        WeeklyRingGoals::default()
    }
}

fn save_ring_goals(
    conn: &Connection,
    profile_id: &str,
    goals: &WeeklyRingGoals,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO ring_goals (profile_id,data_json) VALUES (?1,?2)
         ON CONFLICT(profile_id) DO UPDATE SET data_json=excluded.data_json",
        params![profile_id, serde_json::to_string(goals).unwrap_or_default()],
    )?;
    Ok(())
}

async fn get_ring_goals_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(json!({"goals": load_ring_goals(&conn, &user.id)})))
}

async fn put_ring_goals_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(goals): Json<WeeklyRingGoals>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    goals
        .validate()
        .map_err(|e| err(StatusCode::BAD_REQUEST, &e))?;
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    save_ring_goals(&conn, &user.id, &goals)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    Ok(Json(json!({"goals": goals})))
}

async fn rings_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<DateQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let date = q.date.unwrap_or_else(|| chrono_today());
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let weekly_goals = load_ring_goals(&conn, &user.id);
    let goals = weekly_goals.for_date(&date);
    let activities = load_activities(&conn, &user.id);
    let day = activities
        .iter()
        .find(|d| d.date == date)
        .cloned()
        .unwrap_or(DayActivity {
            date: date.clone(),
            move_kcal: 0.0,
            exercise_min: 0.0,
            stand_hours: 0.0,
            steps: 0,
        });
    let rings = compute_rings(&day, goals);
    let streak = current_streak_scheduled_as_of(&activities, &weekly_goals, &date);
    Ok(Json(
        json!({"date": date, "goals": goals, "weekly_goals": weekly_goals, "day": day, "rings": rings, "streak": streak}),
    ))
}

// ---------- unified health engine (v0.4) ----------

fn row_health_sample(row: &rusqlite::Row) -> rusqlite::Result<HealthSample> {
    let kind_str: String = row.get(1)?;
    Ok(HealthSample {
        id: row.get(0)?,
        kind: HealthKind::from_canonical(&kind_str).unwrap_or(HealthKind::Steps),
        start_at: row.get(2)?,
        end_at: row.get(3)?,
        value: row.get(4)?,
        value2: row.get(5)?,
        unit: row.get(6)?,
        source: row.get(7)?,
        external_id: row.get(8)?,
        note: row.get(9)?,
    })
}

fn load_health_samples(conn: &Connection, profile_id: &str) -> Vec<HealthSample> {
    let mut stmt = conn
        .prepare("SELECT id,kind,start_at,end_at,value,value2,unit,source,external_id,note FROM health_samples WHERE profile_id=?1 ORDER BY start_at, id")
        .expect("prepare health_samples");
    let rows = stmt
        .query_map(params![profile_id], row_health_sample)
        .expect("query health_samples");
    rows.filter_map(|r| r.ok()).collect()
}

fn load_health_sleep(conn: &Connection, profile_id: &str) -> Vec<SleepSession> {
    let mut stmt = conn
        .prepare("SELECT id,start_at,end_at,source,external_id,note,stages_json,is_nap FROM health_sleep_sessions WHERE profile_id=?1 ORDER BY start_at, id")
        .expect("prepare health_sleep_sessions");
    let rows = stmt
        .query_map(params![profile_id], |row| {
            let stages_json: String = row.get(6)?;
            Ok(SleepSession {
                id: row.get(0)?,
                start_at: row.get(1)?,
                end_at: row.get(2)?,
                stages: serde_json::from_str(&stages_json).unwrap_or_default(),
                is_nap: row.get::<_, i64>(7).unwrap_or(0) != 0,
                source: row.get(3)?,
                external_id: row.get(4)?,
                note: row.get(5)?,
            })
        })
        .expect("query health_sleep_sessions");
    rows.filter_map(|r| r.ok()).collect()
}

fn row_health_workout(row: &rusqlite::Row) -> rusqlite::Result<HealthWorkout> {
    Ok(HealthWorkout {
        id: row.get(0)?,
        activity_type: row.get(1)?,
        start_at: row.get(2)?,
        end_at: row.get(3)?,
        source: row.get(4)?,
        external_id: row.get(5)?,
        energy_kcal: row.get(6)?,
        distance_m: row.get(7)?,
        avg_heart_rate_bpm: row.get(8)?,
        max_heart_rate_bpm: row.get(9)?,
        rpe: row.get(10)?,
        note: row.get(11)?,
    })
}

fn load_health_workouts(conn: &Connection, profile_id: &str) -> Vec<HealthWorkout> {
    let mut stmt = conn
        .prepare("SELECT id,activity_type,start_at,end_at,source,external_id,energy_kcal,distance_m,avg_heart_rate_bpm,max_heart_rate_bpm,rpe,note FROM health_workouts WHERE profile_id=?1 ORDER BY start_at, id")
        .expect("prepare health_workouts");
    let rows = stmt
        .query_map(params![profile_id], row_health_workout)
        .expect("query health_workouts");
    rows.filter_map(|r| r.ok()).collect()
}

fn load_health_characteristics(
    conn: &Connection,
    profile_id: &str,
) -> Option<HealthCharacteristics> {
    let data: Option<String> = conn
        .query_row(
            "SELECT data_json FROM health_characteristics WHERE profile_id=?1",
            params![profile_id],
            |r| r.get(0),
        )
        .optional()
        .ok()?;
    data.and_then(|d| serde_json::from_str(&d).ok())
}

fn health_row_id(prefix: &str, given: &str, dedup: &str) -> String {
    if !given.trim().is_empty() {
        given.trim().to_string()
    } else {
        format!("{}_{}", prefix, &sha256_hex(dedup.as_bytes())[..24])
    }
}

/// Insert one already-validated sample. Returns Ok(true) when inserted,
/// Ok(false) when skipped as a duplicate (same id or dedup key in profile).
fn insert_health_sample(
    conn: &Connection,
    profile_id: &str,
    s: &HealthSample,
) -> Result<bool, String> {
    let dedup = s.dedup_key();
    let id = health_row_id("hs", &s.id, &dedup);
    let dup: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM health_samples WHERE profile_id=?1 AND (id=?2 OR dedup_key=?3)",
            params![profile_id, id, dedup],
            |r| r.get(0),
        )
        .unwrap_or(0);
    if dup > 0 {
        return Ok(false);
    }
    conn.execute(
        "INSERT INTO health_samples (profile_id,id,kind,start_at,end_at,value,value2,unit,source,external_id,note,dedup_key) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
        params![profile_id, id, s.kind.as_str(), s.start_at, s.effective_end(), s.value, s.value2, s.unit, s.source, s.external_id, s.note, dedup],
    )
    .map(|_| true)
    .map_err(|e| e.to_string())
}

fn insert_health_sleep(
    conn: &Connection,
    profile_id: &str,
    s: &SleepSession,
) -> Result<bool, String> {
    let dedup = s.dedup_key();
    let id = health_row_id("hsl", &s.id, &dedup);
    let dup: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM health_sleep_sessions WHERE profile_id=?1 AND (id=?2 OR dedup_key=?3)",
            params![profile_id, id, dedup],
            |r| r.get(0),
        )
        .unwrap_or(0);
    if dup > 0 {
        return Ok(false);
    }
    conn.execute(
        "INSERT INTO health_sleep_sessions (profile_id,id,start_at,end_at,source,external_id,note,stages_json,dedup_key,is_nap) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
        params![profile_id, id, s.start_at, s.end_at, s.source, s.external_id, s.note, serde_json::to_string(&s.stages).unwrap_or_else(|_| "[]".into()), dedup, if s.is_nap { 1 } else { 0 }],
    )
    .map(|_| true)
    .map_err(|e| e.to_string())
}

fn insert_health_workout(
    conn: &Connection,
    profile_id: &str,
    w: &HealthWorkout,
) -> Result<bool, String> {
    let dedup = w.dedup_key();
    let id = health_row_id("hw", &w.id, &dedup);
    let dup: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM health_workouts WHERE profile_id=?1 AND (id=?2 OR dedup_key=?3)",
            params![profile_id, id, dedup],
            |r| r.get(0),
        )
        .unwrap_or(0);
    if dup > 0 {
        return Ok(false);
    }
    conn.execute(
        "INSERT INTO health_workouts (profile_id,id,activity_type,start_at,end_at,source,external_id,energy_kcal,distance_m,avg_heart_rate_bpm,max_heart_rate_bpm,rpe,note,dedup_key) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
        params![profile_id, id, w.activity_type, w.start_at, w.end_at, w.source, w.external_id, w.energy_kcal, w.distance_m, w.avg_heart_rate_bpm, w.max_heart_rate_bpm, w.rpe, w.note, dedup],
    )
    .map(|_| true)
    .map_err(|e| e.to_string())
}

fn batch_items<'a>(v: &'a Value, keys: &[&str]) -> Vec<&'a Value> {
    for k in keys {
        if let Some(arr) = v.get(*k).and_then(|x| x.as_array()) {
            return arr.iter().collect();
        }
    }
    if v.is_array() {
        return v.as_array().unwrap().iter().collect();
    }
    if v.is_object() {
        return vec![v];
    }
    Vec::new()
}

struct BatchOutcome {
    accepted: usize,
    skipped_duplicates: usize,
    rejected: Vec<Value>,
}

fn apply_sample_batch(conn: &Connection, profile_id: &str, v: &Value) -> BatchOutcome {
    let mut out = BatchOutcome {
        accepted: 0,
        skipped_duplicates: 0,
        rejected: Vec::new(),
    };
    for (index, item) in batch_items(v, &["samples", "health_samples"])
        .into_iter()
        .enumerate()
    {
        match serde_json::from_value::<HealthSample>(item.clone()) {
            Ok(raw) => match validate_sample(raw) {
                Ok(s) => match insert_health_sample(conn, profile_id, &s) {
                    Ok(true) => out.accepted += 1,
                    Ok(false) => out.skipped_duplicates += 1,
                    Err(e) => out.rejected.push(json!({"index": index, "error": e})),
                },
                Err(e) => out.rejected.push(json!({"index": index, "error": e})),
            },
            Err(e) => out
                .rejected
                .push(json!({"index": index, "error": e.to_string()})),
        }
    }
    out
}

fn apply_sleep_batch(conn: &Connection, profile_id: &str, v: &Value) -> BatchOutcome {
    let mut out = BatchOutcome {
        accepted: 0,
        skipped_duplicates: 0,
        rejected: Vec::new(),
    };
    for (index, item) in batch_items(v, &["sessions", "sleep_sessions", "sleep"])
        .into_iter()
        .enumerate()
    {
        match serde_json::from_value::<SleepSession>(item.clone()) {
            Ok(raw) => match validate_sleep_session(raw) {
                Ok(s) => match insert_health_sleep(conn, profile_id, &s) {
                    Ok(true) => out.accepted += 1,
                    Ok(false) => out.skipped_duplicates += 1,
                    Err(e) => out.rejected.push(json!({"index": index, "error": e})),
                },
                Err(e) => out.rejected.push(json!({"index": index, "error": e})),
            },
            Err(e) => out
                .rejected
                .push(json!({"index": index, "error": e.to_string()})),
        }
    }
    out
}

fn apply_workout_batch(conn: &Connection, profile_id: &str, v: &Value) -> BatchOutcome {
    let mut out = BatchOutcome {
        accepted: 0,
        skipped_duplicates: 0,
        rejected: Vec::new(),
    };
    for (index, item) in batch_items(v, &["workouts", "health_workouts"])
        .into_iter()
        .enumerate()
    {
        match serde_json::from_value::<HealthWorkout>(item.clone()) {
            Ok(raw) => match validate_workout(raw) {
                Ok(s) => match insert_health_workout(conn, profile_id, &s) {
                    Ok(true) => out.accepted += 1,
                    Ok(false) => out.skipped_duplicates += 1,
                    Err(e) => out.rejected.push(json!({"index": index, "error": e})),
                },
                Err(e) => out.rejected.push(json!({"index": index, "error": e})),
            },
            Err(e) => out
                .rejected
                .push(json!({"index": index, "error": e.to_string()})),
        }
    }
    out
}

// ---------- v0.8 typed JSON tables (assessments/medications/doses/labs/sensor records/goals) ----------

fn load_typed<T: serde::de::DeserializeOwned>(
    conn: &Connection,
    table: &str,
    profile_id: &str,
) -> Vec<T> {
    let sql = format!(
        "SELECT data_json FROM {} WHERE profile_id=?1 ORDER BY sort_at, id",
        table
    );
    let mut stmt = conn.prepare(&sql).expect("prepare typed table");
    let rows = stmt
        .query_map(params![profile_id], |row| row.get::<_, String>(0))
        .expect("query typed table");
    rows.filter_map(|r| r.ok())
        .filter_map(|d| serde_json::from_str::<T>(&d).ok())
        .collect()
}

fn load_assessments(conn: &Connection, profile_id: &str) -> Vec<MentalAssessment> {
    load_typed(conn, "health_assessments", profile_id)
}
fn load_medications(conn: &Connection, profile_id: &str) -> Vec<Medication> {
    load_typed(conn, "medications", profile_id)
}
fn load_medication_doses(conn: &Connection, profile_id: &str) -> Vec<MedicationDose> {
    load_typed(conn, "medication_doses", profile_id)
}
fn load_labs(conn: &Connection, profile_id: &str) -> Vec<LabResult> {
    load_typed(conn, "health_labs", profile_id)
}
fn load_sensor_records(conn: &Connection, profile_id: &str) -> Vec<SensorRecord> {
    load_typed(conn, "sensor_records", profile_id)
}
fn load_goals(conn: &Connection, profile_id: &str) -> Vec<HealthGoal> {
    load_typed(conn, "health_goals", profile_id)
}

fn insert_typed<T: serde::Serialize>(
    conn: &Connection,
    table: &str,
    profile_id: &str,
    id: &str,
    dedup: &str,
    sort_at: &str,
    value: &T,
) -> Result<bool, String> {
    let dup_sql = format!(
        "SELECT COUNT(*) FROM {} WHERE profile_id=?1 AND (id=?2 OR dedup_key=?3)",
        table
    );
    let dup: i64 = conn
        .query_row(&dup_sql, params![profile_id, id, dedup], |r| r.get(0))
        .unwrap_or(0);
    if dup > 0 {
        return Ok(false);
    }
    let ins_sql = format!(
        "INSERT INTO {} (profile_id,id,dedup_key,sort_at,data_json) VALUES (?1,?2,?3,?4,?5)",
        table
    );
    conn.execute(
        &ins_sql,
        params![
            profile_id,
            id,
            dedup,
            sort_at,
            serde_json::to_string(value).unwrap_or_else(|_| "{}".into())
        ],
    )
    .map(|_| true)
    .map_err(|e| e.to_string())
}

fn apply_typed_batch<T>(
    conn: &Connection,
    profile_id: &str,
    v: &Value,
    keys: &[&str],
    table: &str,
    prefix: &str,
    validate: impl Fn(T) -> Result<T, String>,
    get_id: impl Fn(&T) -> String,
    set_id: impl Fn(&mut T, String),
    dedup_of: impl Fn(&T) -> String,
    sort_of: impl Fn(&T) -> String,
) -> BatchOutcome
where
    T: serde::de::DeserializeOwned + serde::Serialize,
{
    let mut out = BatchOutcome {
        accepted: 0,
        skipped_duplicates: 0,
        rejected: Vec::new(),
    };
    for (index, item) in batch_items(v, keys).into_iter().enumerate() {
        match serde_json::from_value::<T>(item.clone()) {
            Ok(raw) => match validate(raw) {
                Ok(mut rec) => {
                    let dedup = dedup_of(&rec);
                    let id = health_row_id(prefix, &get_id(&rec), &dedup);
                    set_id(&mut rec, id.clone());
                    match insert_typed(conn, table, profile_id, &id, &dedup, &sort_of(&rec), &rec) {
                        Ok(true) => out.accepted += 1,
                        Ok(false) => out.skipped_duplicates += 1,
                        Err(e) => out.rejected.push(json!({"index": index, "error": e})),
                    }
                }
                Err(e) => out.rejected.push(json!({"index": index, "error": e})),
            },
            Err(e) => out
                .rejected
                .push(json!({"index": index, "error": e.to_string()})),
        }
    }
    out
}

fn apply_assessment_batch(conn: &Connection, profile_id: &str, v: &Value) -> BatchOutcome {
    apply_typed_batch(
        conn,
        profile_id,
        v,
        &["assessments", "mental_assessments"],
        "health_assessments",
        "asm",
        validate_assessment,
        |r| r.id.clone(),
        |r, id| r.id = id,
        |r| r.dedup_key(),
        |r| r.taken_at.clone(),
    )
}
fn apply_medication_batch(conn: &Connection, profile_id: &str, v: &Value) -> BatchOutcome {
    apply_typed_batch(
        conn,
        profile_id,
        v,
        &["medications"],
        "medications",
        "med",
        validate_medication,
        |r| r.id.clone(),
        |r, id| r.id = id,
        |r| r.dedup_key(),
        |r| r.name.clone(),
    )
}
fn apply_dose_batch(conn: &Connection, profile_id: &str, v: &Value) -> BatchOutcome {
    apply_typed_batch(
        conn,
        profile_id,
        v,
        &["medication_doses", "doses"],
        "medication_doses",
        "dose",
        validate_dose,
        |r| r.id.clone(),
        |r, id| r.id = id,
        |r| r.dedup_key(),
        |r| r.taken_at.clone(),
    )
}
fn apply_lab_batch(conn: &Connection, profile_id: &str, v: &Value) -> BatchOutcome {
    apply_typed_batch(
        conn,
        profile_id,
        v,
        &["labs", "lab_results"],
        "health_labs",
        "lab",
        validate_lab,
        |r| r.id.clone(),
        |r, id| r.id = id,
        |r| r.dedup_key(),
        |r| r.taken_at.clone(),
    )
}
fn apply_sensor_batch(conn: &Connection, profile_id: &str, v: &Value) -> BatchOutcome {
    apply_typed_batch(
        conn,
        profile_id,
        v,
        &["sensor_records", "records"],
        "sensor_records",
        "sen",
        validate_sensor_record,
        |r| r.id.clone(),
        |r, id| r.id = id,
        |r| r.dedup_key(),
        |r| r.start_at.clone(),
    )
}
fn apply_goal_batch(conn: &Connection, profile_id: &str, v: &Value) -> BatchOutcome {
    apply_typed_batch(
        conn,
        profile_id,
        v,
        &["goals", "health_goals"],
        "health_goals",
        "goal",
        validate_goal,
        |r| r.id.clone(),
        |r, id| r.id = id,
        |r| r.dedup_key(),
        |r| r.kind.clone(),
    )
}

fn delete_typed(
    conn: &Connection,
    table: &str,
    profile_id: &str,
    id: &str,
) -> Result<bool, (StatusCode, Json<Value>)> {
    let sql = format!("DELETE FROM {} WHERE profile_id=?1 AND id=?2", table);
    match conn.execute(&sql, params![profile_id, id]) {
        Ok(n) if n > 0 => Ok(true),
        Ok(_) => Ok(false),
        Err(e) => Err(err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string())),
    }
}

fn batch_json(out: &BatchOutcome) -> Json<Value> {
    Json(
        json!({"accepted": out.accepted, "skipped_duplicates": out.skipped_duplicates, "rejected": out.rejected}),
    )
}

async fn post_health_assessments(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(batch_json(&apply_assessment_batch(&conn, &user.id, &v)))
}
async fn list_health_assessments(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(
        json!({"assessments": load_assessments(&conn, &user.id)}),
    ))
}
async fn delete_health_assessment(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    if !delete_typed(&conn, "health_assessments", &user.id, &id)? {
        return Err(err(StatusCode::NOT_FOUND, "assessment not found"));
    }
    Ok(Json(json!({"deleted": id})))
}

async fn post_health_medications(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(batch_json(&apply_medication_batch(&conn, &user.id, &v)))
}
async fn list_health_medications(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(
        json!({"medications": load_medications(&conn, &user.id)}),
    ))
}
async fn delete_health_medication(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    if !delete_typed(&conn, "medications", &user.id, &id)? {
        return Err(err(StatusCode::NOT_FOUND, "medication not found"));
    }
    Ok(Json(json!({"deleted": id})))
}

#[derive(Deserialize)]
struct AdherenceQuery {
    days: Option<i64>,
}

async fn medications_adherence(
    State(db): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<AdherenceQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let days = q.days.unwrap_or(30).clamp(1, 366);
    let today = chrono_today();
    let as_of = fitness_core::model::date_to_day_number(&today).unwrap_or(0);
    let ad = fitness_core::adherence(
        &load_medications(&conn, &user.id),
        &load_medication_doses(&conn, &user.id),
        as_of,
        days,
    );
    Ok(Json(json!({"days": days, "as_of": today, "adherence": ad})))
}

async fn post_health_doses(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(batch_json(&apply_dose_batch(&conn, &user.id, &v)))
}
async fn list_health_doses(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(
        json!({"medication_doses": load_medication_doses(&conn, &user.id)}),
    ))
}
async fn delete_health_dose(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    if !delete_typed(&conn, "medication_doses", &user.id, &id)? {
        return Err(err(StatusCode::NOT_FOUND, "dose not found"));
    }
    Ok(Json(json!({"deleted": id})))
}

async fn post_health_labs(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(batch_json(&apply_lab_batch(&conn, &user.id, &v)))
}
async fn list_health_labs(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let mut labs = load_labs(&conn, &user.id);
    for l in &mut labs {
        l.note = if l.note.is_empty() {
            l.flag().unwrap_or_default()
        } else {
            l.note.clone()
        };
    }
    Ok(Json(json!({"labs": labs})))
}
async fn delete_health_lab(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    if !delete_typed(&conn, "health_labs", &user.id, &id)? {
        return Err(err(StatusCode::NOT_FOUND, "lab not found"));
    }
    Ok(Json(json!({"deleted": id})))
}

async fn post_health_sensor_records(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(batch_json(&apply_sensor_batch(&conn, &user.id, &v)))
}
async fn list_health_sensor_records(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(json!({
        "sensor_records": load_sensor_records(&conn, &user.id),
        "record_kinds": SENSOR_RECORD_KINDS,
        "provenances": SENSOR_PROVENANCES,
        "note": "records are stored verbatim with their provenance; synthetic_test_payload entries are test data, never measured readings",
    })))
}
async fn delete_health_sensor_record(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    if !delete_typed(&conn, "sensor_records", &user.id, &id)? {
        return Err(err(StatusCode::NOT_FOUND, "sensor record not found"));
    }
    Ok(Json(json!({"deleted": id})))
}

async fn post_health_goals(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(batch_json(&apply_goal_batch(&conn, &user.id, &v)))
}
async fn list_health_goals(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(json!({"goals": load_goals(&conn, &user.id)})))
}
async fn delete_health_goal(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    if !delete_typed(&conn, "health_goals", &user.id, &id)? {
        return Err(err(StatusCode::NOT_FOUND, "goal not found"));
    }
    Ok(Json(json!({"deleted": id})))
}

#[derive(Deserialize)]
struct ZonesQuery {
    age: Option<f64>,
    hr_max: Option<f64>,
    formula: Option<String>,
    workout_id: Option<String>,
    date: Option<String>,
}

/// Minutes in each HR zone for one stored workout: heart-rate samples
/// inside the workout window, each weighted by the minutes until the
/// next sample (capped at 10 min so gaps do not inflate totals). Falls
/// back to the workout's average HR over its whole duration.
fn workout_time_in_zones(
    samples: &[HealthSample],
    w: &HealthWorkout,
    zones: &fitness_core::HeartZones,
) -> Vec<Value> {
    let mut in_window: Vec<&HealthSample> = samples
        .iter()
        .filter(|s| {
            s.kind == HealthKind::HeartRate && s.start_at >= w.start_at && s.start_at <= w.end_at
        })
        .collect();
    in_window.sort_by(|a, b| a.start_at.cmp(&b.start_at));
    let parse_min = |ts: &str| fitness_core::parse_timestamp(ts).map(|v| v as f64);
    let mut pairs: Vec<(f64, f64)> = Vec::new();
    for (i, s) in in_window.iter().enumerate() {
        let start = parse_min(&s.start_at).unwrap_or(0.0);
        let next = if i + 1 < in_window.len() {
            parse_min(&in_window[i + 1].start_at).unwrap_or(start)
        } else {
            parse_min(&w.end_at).unwrap_or(start)
        };
        let minutes = ((next - start) / 60.0).clamp(0.0, 10.0);
        if minutes > 0.0 {
            pairs.push((s.value, minutes));
        }
    }
    if pairs.is_empty() {
        if let Some(avg) = w.avg_heart_rate_bpm {
            let dur_min = ((parse_min(&w.end_at).unwrap_or(0.0)
                - parse_min(&w.start_at).unwrap_or(0.0))
                / 60.0)
                .max(0.0);
            if dur_min > 0.0 {
                pairs.push((avg, dur_min));
            }
        }
    }
    fitness_core::time_in_zones(&pairs, zones)
        .into_iter()
        .map(|(zone, minutes)| json!({"zone": zone, "minutes": minutes}))
        .collect()
}

/// Heart-rate zones (item 10): HRmax from Tanaka (default) or HUNT by
/// age (stored date of birth, or ?age=), with a ?hr_max= user override
/// winning; resting HR from the stored resting-HR baseline. Optional
/// ?workout_id= adds that workout's time-in-zone from stored HR samples.
async fn health_zones_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<ZonesQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let as_of = q.date.clone().unwrap_or_else(chrono_today);
    let as_of_day = fitness_core::timestamp_date(&format!("{}T00:00:00Z", as_of))
        .and_then(|d| fitness_core::date_to_day_number(&d))
        .unwrap_or(0);
    let chars = load_health_characteristics(&conn, &user.id);
    let age = q.age.filter(|a| a.is_finite() && *a > 0.0).or_else(|| {
        chars
            .as_ref()
            .and_then(|c| c.date_of_birth.as_deref())
            .and_then(|dob| fitness_core::date_to_day_number(dob))
            .map(|born| (as_of_day - born) as f64 / 365.25)
            .filter(|a| *a > 0.0)
    });
    let samples = load_health_samples(&conn, &user.id);
    let resting = fitness_core::resting_hr_baseline(&samples, as_of_day);
    let formula = q
        .formula
        .as_deref()
        .and_then(fitness_core::HrMaxFormula::parse)
        .unwrap_or(fitness_core::HrMaxFormula::Tanaka);
    let zones = fitness_core::heart_rate_zones(age, resting, formula, q.hr_max)
        .map_err(|e| err(StatusCode::BAD_REQUEST, &e))?;
    let mut v = serde_json::to_value(&zones).unwrap_or(Value::Null);
    if let Some(wid) = &q.workout_id {
        let workouts = load_health_workouts(&conn, &user.id);
        let workout = workouts
            .iter()
            .find(|w| &w.id == wid)
            .ok_or_else(|| err(StatusCode::NOT_FOUND, "workout not found"))?;
        let tiz = workout_time_in_zones(&samples, workout, &zones);
        if let Some(obj) = v.as_object_mut() {
            obj.insert("workout_id".into(), json!(wid));
            obj.insert("time_in_zones".into(), json!(tiz));
            obj.insert(
                "workout".into(),
                serde_json::to_value(workout).unwrap_or(Value::Null),
            );
        }
    }
    Ok(Json(v))
}

#[derive(Deserialize)]
struct InsightsQuery {
    date: Option<String>,
}

async fn health_insights_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<InsightsQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let samples = load_health_samples(&conn, &user.id);
    let sleeps = load_health_sleep(&conn, &user.id);
    let workouts = load_health_workouts(&conn, &user.id);
    let chars = load_health_characteristics(&conn, &user.id);
    let today = chrono_today();
    let report = build_insights(
        &samples,
        &sleeps,
        &workouts,
        chars.as_ref(),
        &load_assessments(&conn, &user.id),
        &load_medications(&conn, &user.id),
        &load_medication_doses(&conn, &user.id),
        &load_labs(&conn, &user.id),
        &load_goals(&conn, &user.id),
        Some(q.date.as_deref().unwrap_or(&today)),
    );
    let mut v = serde_json::to_value(&report).unwrap_or(Value::Null);
    let sensors = load_sensor_records(&conn, &user.id);
    let mut by_kind: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_prov: BTreeMap<String, usize> = BTreeMap::new();
    let mut synthetic = 0usize;
    for r in &sensors {
        *by_kind.entry(r.record_kind.clone()).or_insert(0) += 1;
        *by_prov.entry(r.provenance.clone()).or_insert(0) += 1;
        if r.is_synthetic() {
            synthetic += 1;
        }
    }
    if let Some(obj) = v.as_object_mut() {
        obj.insert("version".into(), json!("0.10.0"));
        obj.insert("sensor_records".into(), json!({
            "total": sensors.len(),
            "by_kind": by_kind,
            "by_provenance": by_prov,
            "synthetic_count": synthetic,
            "note": "sensor-contract records stored with provenance; synthetic entries are test payloads, not measured readings",
        }));
    }
    Ok(Json(v))
}

#[derive(Deserialize)]
struct ClinicianQuery {
    from: Option<String>,
    to: Option<String>,
    days: Option<i64>,
}

async fn clinician_report_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<ClinicianQuery>,
) -> Result<Response, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let to_date = q.to.clone().unwrap_or_else(chrono_today);
    let to_day = fitness_core::model::date_to_day_number(&to_date).unwrap_or(0);
    let days = q.days.unwrap_or(30).clamp(1, 366);
    let from_date = q
        .from
        .clone()
        .unwrap_or_else(|| fitness_core::model::day_number_to_date(to_day - days + 1));
    let in_range = |d: &str| d >= from_date.as_str() && d <= to_date.as_str();
    let samples: Vec<HealthSample> = load_health_samples(&conn, &user.id)
        .into_iter()
        .filter(|s| s.start_at.get(..10).map(|d| in_range(d)).unwrap_or(false))
        .collect();
    let sleeps: Vec<SleepSession> = load_health_sleep(&conn, &user.id)
        .into_iter()
        .filter(|s| {
            timestamp_date(&s.end_at)
                .map(|d| in_range(&d))
                .unwrap_or(false)
        })
        .collect();
    let workouts: Vec<HealthWorkout> = load_health_workouts(&conn, &user.id)
        .into_iter()
        .filter(|w| w.start_at.get(..10).map(|d| in_range(d)).unwrap_or(false))
        .collect();
    let assessments = load_assessments(&conn, &user.id);
    let meds = load_medications(&conn, &user.id);
    let doses = load_medication_doses(&conn, &user.id);
    let labs: Vec<LabResult> = load_labs(&conn, &user.id)
        .into_iter()
        .filter(|l| l.taken_at.get(..10).map(|d| in_range(d)).unwrap_or(false))
        .collect();
    let goals = load_goals(&conn, &user.id);
    let bp = fitness_core::bp_protocol(&samples);
    let tir = fitness_core::glucose_tir(&samples);
    let scores = fitness_core::sleep_scores(&sleeps);
    let ad = fitness_core::adherence(&meds, &doses, to_day, days);
    let mut out = String::new();
    out.push_str("# Clinician health report\n\n");
    out.push_str(&format!("Period: {} to {} ({} days)\nProfile: {}\nGenerated by fitness-engine v0.10.0 from stored records. Wellness summaries only — not a diagnosis.\n\n", from_date, to_date, days, user.id));
    out.push_str("## Vitals summary (stored samples)\n\n");
    let mut by_kind: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    for s in &samples {
        by_kind
            .entry(s.kind.as_str().to_string())
            .or_default()
            .push(s.value);
    }
    if by_kind.is_empty() {
        out.push_str("- no samples in period\n\n");
    }
    for (k, vals) in &by_kind {
        let avg = vals.iter().sum::<f64>() / vals.len() as f64;
        let mn = vals.iter().copied().fold(f64::MAX, f64::min);
        let mx = vals.iter().copied().fold(f64::MIN, f64::max);
        out.push_str(&format!(
            "- {}: n={}, avg {:.2}, min {:.2}, max {:.2}\n",
            k,
            vals.len(),
            avg,
            mn,
            mx
        ));
    }
    out.push_str("\n## Blood pressure (7-day home protocol from stored cuff readings)\n\n");
    out.push_str(&format!("- days with readings: {}\n- protocol 7-day average (day 1 discarded): {:?}/{:?} mmHg\n- last 7d avg: {:?}/{:?}\n- last 30d avg: {:?}/{:?}\n- morning avg systolic: {:?}, evening: {:?}\n",
        bp.days_with_readings, bp.protocol_7d_avg_systolic, bp.protocol_7d_avg_diastolic,
        bp.avg_last_7d_systolic, bp.avg_last_7d_diastolic, bp.avg_last_30d_systolic, bp.avg_last_30d_diastolic,
        bp.morning_avg_systolic, bp.evening_avg_systolic));
    out.push_str("\n## Glucose\n\n");
    out.push_str(&format!("- readings: {}, time-in-range 3.9-10.0 mmol/L: {:?}% (below {:?}%, above {:?}%), mean {:?} mmol/L, CV {:?}%\n",
        tir.readings, tir.in_range_percent, tir.below_percent, tir.above_percent, tir.mean_mmol_l, tir.cv_percent));
    out.push_str("\n## Sleep\n\n");
    if scores.is_empty() {
        out.push_str("- no sleep sessions in period\n");
    }
    for sc in &scores {
        if sc.is_nap {
            out.push_str(&format!(
                "- {} nap: {:.0} min asleep\n",
                sc.date, sc.asleep_minutes
            ));
        } else {
            out.push_str(&format!(
                "- {} {}: score {:?}/100 ({}, {:.0} min asleep, {:.0} min awake)\n",
                sc.date, sc.date, sc.score, sc.label, sc.asleep_minutes, sc.awake_minutes
            ));
        }
    }
    out.push_str("\n## Workouts\n\n");
    if workouts.is_empty() {
        out.push_str("- none logged in period\n");
    }
    for w in &workouts {
        out.push_str(&format!(
            "- {} {} {}..{} avg HR {:?}\n",
            w.start_at, w.activity_type, w.start_at, w.end_at, w.avg_heart_rate_bpm
        ));
    }
    out.push_str("\n## Mental-health screening assessments (screening, not diagnosis)\n\n");
    if assessments.is_empty() {
        out.push_str("- none recorded\n");
    }
    for a in &assessments {
        out.push_str(&format!(
            "- {} {}: total {}/{} ({})\n",
            a.taken_at,
            a.kind.to_uppercase(),
            a.total,
            if a.kind == "phq9" { 27 } else { 21 },
            a.band
        ));
    }
    out.push_str("\n## Medications and adherence\n\n");
    if meds.is_empty() {
        out.push_str("- no medications recorded\n");
    }
    for a in &ad {
        out.push_str(&format!(
            "- {}: taken {} of {} scheduled doses in {} days ({:?}%)\n",
            a.medication, a.taken_doses, a.expected_doses, a.days, a.percent
        ));
    }
    out.push_str("\n## Lab results\n\n");
    if labs.is_empty() {
        out.push_str("- none in period\n");
    }
    for l in &labs {
        let flag = l.flag().map(|f| format!(" — {}", f)).unwrap_or_default();
        out.push_str(&format!(
            "- {} {}: {:.3} {}{}\n",
            l.taken_at, l.name, l.value, l.unit, flag
        ));
    }
    out.push_str("\n## Goals and alerts\n\n");
    let statuses = fitness_core::evaluate_goals(&goals, &samples);
    if goals.is_empty() {
        out.push_str("- no per-kind goals set\n");
    }
    for st in &statuses {
        out.push_str(&format!(
            "- {} {} target {} {}: current {:?}, met {:?}{}\n",
            st.kind,
            st.direction,
            st.target,
            st.unit,
            st.current,
            st.met,
            st.alert
                .as_ref()
                .map(|a| format!(" — ALERT: {}", a))
                .unwrap_or_default()
        ));
    }
    let mut headers = axum::http::HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("text/markdown; charset=utf-8"),
    );
    headers.insert(
        header::CONTENT_DISPOSITION,
        header::HeaderValue::from_static("attachment; filename=clinician-report.md"),
    );
    Ok((headers, out).into_response())
}

async fn health_types_handler() -> Json<Value> {
    let kinds: Vec<Value> = all_kinds()
        .iter()
        .map(|k| serde_json::to_value(k.info()).unwrap_or(Value::Null))
        .collect();
    Json(json!({
        "version": "0.10.0",
        "count": kinds.len(),
        "kinds": kinds,
        "contract": "canonical kind + unit are enforced by the server after conversion; apple/health_connect/huawei give the external identifiers native shells map from",
    }))
}

#[derive(Deserialize)]
struct HealthSamplesQuery {
    kind: Option<String>,
    from: Option<String>,
    to: Option<String>,
    limit: Option<usize>,
    offset: Option<usize>,
}

async fn list_health_samples(
    State(db): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<HealthSamplesQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let kind = match &q.kind {
        Some(k) => Some(HealthKind::from_canonical(k).ok_or_else(|| {
            err(
                StatusCode::BAD_REQUEST,
                "unknown kind (see /api/health/types)",
            )
        })?),
        None => None,
    };
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let mut samples = load_health_samples(&conn, &user.id);
    if let Some(kind) = kind {
        samples.retain(|s| s.kind == kind);
    }
    if let Some(from) = &q.from {
        samples.retain(|s| s.start_at >= *from);
    }
    if let Some(to) = &q.to {
        samples.retain(|s| s.start_at <= *to);
    }
    let total = samples.len();
    let offset = q.offset.unwrap_or(0);
    let limit = q.limit.unwrap_or(500).min(5000);
    let page: Vec<HealthSample> = samples.into_iter().skip(offset).take(limit).collect();
    Ok(Json(
        json!({"samples": page, "count": page.len(), "total": total}),
    ))
}

async fn post_health_samples(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let out = apply_sample_batch(&conn, &user.id, &v);
    Ok(Json(
        json!({"accepted": out.accepted, "skipped_duplicates": out.skipped_duplicates, "rejected": out.rejected}),
    ))
}

async fn delete_health_sample(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let n = conn
        .execute(
            "DELETE FROM health_samples WHERE profile_id=?1 AND id=?2",
            params![user.id, id],
        )
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    if n == 0 {
        return Err(err(StatusCode::NOT_FOUND, "sample not found"));
    }
    Ok(Json(json!({"deleted": id})))
}

async fn post_health_sleep(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let out = apply_sleep_batch(&conn, &user.id, &v);
    Ok(Json(
        json!({"accepted": out.accepted, "skipped_duplicates": out.skipped_duplicates, "rejected": out.rejected}),
    ))
}

async fn list_health_sleep(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(
        json!({"sleep_sessions": load_health_sleep(&conn, &user.id)}),
    ))
}

async fn delete_health_sleep(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let n = conn
        .execute(
            "DELETE FROM health_sleep_sessions WHERE profile_id=?1 AND id=?2",
            params![user.id, id],
        )
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    if n == 0 {
        return Err(err(StatusCode::NOT_FOUND, "sleep session not found"));
    }
    Ok(Json(json!({"deleted": id})))
}

async fn post_health_workouts(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let out = apply_workout_batch(&conn, &user.id, &v);
    Ok(Json(
        json!({"accepted": out.accepted, "skipped_duplicates": out.skipped_duplicates, "rejected": out.rejected}),
    ))
}

async fn list_health_workouts(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(
        json!({"workouts": load_health_workouts(&conn, &user.id)}),
    ))
}

async fn delete_health_workout(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let n = conn
        .execute(
            "DELETE FROM health_workouts WHERE profile_id=?1 AND id=?2",
            params![user.id, id],
        )
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    if n == 0 {
        return Err(err(StatusCode::NOT_FOUND, "workout not found"));
    }
    Ok(Json(json!({"deleted": id})))
}

async fn get_health_characteristics(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(
        json!({"characteristics": load_health_characteristics(&conn, &user.id)}),
    ))
}

async fn put_health_characteristics(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(c): Json<HealthCharacteristics>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let c = validate_characteristics(c).map_err(|e| err(StatusCode::BAD_REQUEST, &e))?;
    conn.execute(
        "INSERT INTO health_characteristics (profile_id,data_json) VALUES (?1,?2) ON CONFLICT(profile_id) DO UPDATE SET data_json=excluded.data_json",
        params![user.id, serde_json::to_string(&c).unwrap_or_else(|_| "{}".into())],
    )
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    Ok(Json(json!({"characteristics": c})))
}

#[derive(Deserialize)]
struct HealthDateQuery {
    date: Option<String>,
    kind: Option<String>,
    end_date: Option<String>,
}

async fn health_summary_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<HealthDateQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let date = q.date.unwrap_or_else(chrono_today);
    if timestamp_date(&format!("{}T00:00:00Z", date)).is_none() {
        return Err(err(StatusCode::BAD_REQUEST, "date must be YYYY-MM-DD"));
    }
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let samples = load_health_samples(&conn, &user.id);
    let sleeps = load_health_sleep(&conn, &user.id);
    let workouts = load_health_workouts(&conn, &user.id);
    let activities = load_activities(&conn, &user.id);
    let derived = day_summary(&samples, &sleeps, &workouts, &date);
    let logged = activities.iter().find(|a| a.date == date).cloned();
    let day_for_rings = logged.clone().unwrap_or_else(|| DayActivity {
        date: date.clone(),
        move_kcal: derived.active_energy_kcal.unwrap_or(0.0),
        exercise_min: derived.exercise_min.unwrap_or(0.0),
        stand_hours: derived.stand_min.map(|m| m / 60.0).unwrap_or(0.0),
        steps: derived.steps.map(|s| s as u32).unwrap_or(0),
    });
    let weekly_goals = load_ring_goals(&conn, &user.id);
    let goals = weekly_goals.for_date(&date);
    let rings = compute_rings(&day_for_rings, goals);
    let latest: Vec<Value> = [
        HealthKind::RestingHeartRate,
        HealthKind::HrvSdnn,
        HealthKind::HrvRmssd,
        HealthKind::OxygenSaturation,
        HealthKind::BloodGlucose,
        HealthKind::BodyTemperature,
        HealthKind::BodyMass,
        HealthKind::BodyFatPercent,
        HealthKind::Vo2Max,
        HealthKind::BloodPressure,
    ]
    .iter()
    .map(|k| serde_json::to_value(summarize_kind(&samples, *k)).unwrap_or(Value::Null))
    .collect();
    let last_sleep = sleeps
        .iter()
        .max_by(|a, b| a.end_at.cmp(&b.end_at))
        .map(|s| {
            json!({
                "session": s,
                "asleep_minutes": s.asleep_minutes(),
                "deep_minutes": s.deep_minutes(),
                "rem_minutes": s.rem_minutes(),
                "core_minutes": s.core_minutes(),
                "awake_minutes": s.awake_minutes(),
                "efficiency": s.efficiency(),
            })
        });
    Ok(Json(json!({
        "date": date,
        "derived": derived,
        "logged_activity": logged,
        "rings_day": day_for_rings,
        "rings": rings,
        "goals": goals,
        "weekly_goals": weekly_goals,
        "latest": latest,
        "last_sleep": last_sleep,
        "flags": range_flags(&samples, &sleeps),
        "note": "derived totals come from stored health samples; logged_activity is the manually logged ring day (POST /api/activity) — both are shown, neither silently overwrites the other",
    })))
}

async fn health_stats_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<HealthDateQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let kind_str = q.kind.clone().unwrap_or_default();
    let kind = HealthKind::from_canonical(&kind_str).ok_or_else(|| {
        err(
            StatusCode::BAD_REQUEST,
            "kind query param required (see /api/health/types)",
        )
    })?;
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let samples = load_health_samples(&conn, &user.id);
    let sleeps = load_health_sleep(&conn, &user.id);
    let series: Vec<Value> = daily_series(&samples, kind)
        .into_iter()
        .map(|(date, value)| json!({"date": date, "value": value}))
        .collect();
    let flags: Vec<Value> = range_flags(&samples, &sleeps)
        .into_iter()
        .filter(|f| f.kind == kind.as_str())
        .map(|f| serde_json::to_value(f).unwrap_or(Value::Null))
        .collect();
    Ok(Json(json!({
        "kind": kind.as_str(),
        "summary": summarize_kind(&samples, kind),
        "daily_series": series,
        "trend": trend_for_kind(&samples, kind, q.end_date.as_deref()),
        "flags": flags,
        "note": "flags are reference-range annotations on stored records, not a diagnosis",
    })))
}

async fn health_export_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(json!({
        "version": "0.10.0",
        "exported_at": chrono_today(),
        "profile_id": user.id,
        "health_samples": load_health_samples(&conn, &user.id),
        "sleep_sessions": load_health_sleep(&conn, &user.id),
        "health_workouts": load_health_workouts(&conn, &user.id),
        "characteristics": load_health_characteristics(&conn, &user.id),
        "assessments": load_assessments(&conn, &user.id),
        "medications": load_medications(&conn, &user.id),
        "medication_doses": load_medication_doses(&conn, &user.id),
        "labs": load_labs(&conn, &user.id),
        "sensor_records": load_sensor_records(&conn, &user.id),
        "goals": load_goals(&conn, &user.id),
    })))
}

async fn health_import_json_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let samples = apply_sample_batch(&conn, &user.id, &v);
    let sleeps = apply_sleep_batch(&conn, &user.id, &v);
    let workouts = apply_workout_batch(&conn, &user.id, &v);
    let assessments = apply_assessment_batch(&conn, &user.id, &v);
    let medications = apply_medication_batch(&conn, &user.id, &v);
    let doses = apply_dose_batch(&conn, &user.id, &v);
    let labs = apply_lab_batch(&conn, &user.id, &v);
    let sensors = apply_sensor_batch(&conn, &user.id, &v);
    let goals = apply_goal_batch(&conn, &user.id, &v);
    let characteristics_saved = match v.get("characteristics") {
        Some(c) if !c.is_null() => match serde_json::from_value::<HealthCharacteristics>(c.clone())
            .and_then(|raw| {
                validate_characteristics(raw).map_err(|e| {
                    serde_json::Error::io(std::io::Error::new(std::io::ErrorKind::InvalidData, e))
                })
            }) {
            Ok(c) => {
                let _ = conn.execute(
                    "INSERT INTO health_characteristics (profile_id,data_json) VALUES (?1,?2) ON CONFLICT(profile_id) DO UPDATE SET data_json=excluded.data_json",
                    params![user.id, serde_json::to_string(&c).unwrap_or_else(|_| "{}".into())],
                );
                true
            }
            Err(_) => false,
        },
        _ => false,
    };
    Ok(Json(json!({
        "samples": {"accepted": samples.accepted, "skipped_duplicates": samples.skipped_duplicates, "rejected": samples.rejected},
        "sleep_sessions": {"accepted": sleeps.accepted, "skipped_duplicates": sleeps.skipped_duplicates, "rejected": sleeps.rejected},
        "workouts": {"accepted": workouts.accepted, "skipped_duplicates": workouts.skipped_duplicates, "rejected": workouts.rejected},
        "characteristics_saved": characteristics_saved,
        "assessments": {"accepted": assessments.accepted, "skipped_duplicates": assessments.skipped_duplicates, "rejected": assessments.rejected},
        "medications": {"accepted": medications.accepted, "skipped_duplicates": medications.skipped_duplicates, "rejected": medications.rejected},
        "medication_doses": {"accepted": doses.accepted, "skipped_duplicates": doses.skipped_duplicates, "rejected": doses.rejected},
        "labs": {"accepted": labs.accepted, "skipped_duplicates": labs.skipped_duplicates, "rejected": labs.rejected},
        "sensor_records": {"accepted": sensors.accepted, "skipped_duplicates": sensors.skipped_duplicates, "rejected": sensors.rejected},
        "goals": {"accepted": goals.accepted, "skipped_duplicates": goals.skipped_duplicates, "rejected": goals.rejected},
    })))
}

fn upsert_activity_preserve_steps(conn: &Connection, profile_id: &str, a: &DayActivity) {
    let existing_steps: Option<u32> = conn
        .query_row(
            "SELECT steps FROM activities WHERE profile_id=?1 AND date=?2",
            params![profile_id, a.date],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten();
    let steps = if a.steps == 0 {
        existing_steps.unwrap_or(0)
    } else {
        a.steps
    };
    let _ = conn.execute(
        "INSERT INTO activities (profile_id,date,move_kcal,exercise_min,stand_hours,steps) VALUES (?1,?2,?3,?4,?5,?6)
         ON CONFLICT(profile_id,date) DO UPDATE SET move_kcal=excluded.move_kcal, exercise_min=excluded.exercise_min, stand_hours=excluded.stand_hours, steps=excluded.steps",
        params![profile_id, a.date, a.move_kcal, a.exercise_min, a.stand_hours, steps],
    );
}

async fn apple_xml_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let text = String::from_utf8_lossy(&body);
    let xml_text: String = if text.trim_start().starts_with('{') {
        match serde_json::from_slice::<Value>(&body) {
            Ok(v) => v
                .get("xml")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            Err(_) => text.into_owned(),
        }
    } else {
        text.into_owned()
    };
    if xml_text.trim().is_empty() {
        return Err(err(
            StatusCode::BAD_REQUEST,
            "empty Apple Health XML (send raw XML or JSON {\"xml\": \"...\"})",
        ));
    }
    let parsed = parse_apple_health_xml(&xml_text);
    let mut samples_inserted = 0usize;
    let mut samples_skipped = 0usize;
    for s in &parsed.samples {
        match insert_health_sample(&conn, &user.id, s) {
            Ok(true) => samples_inserted += 1,
            Ok(false) => samples_skipped += 1,
            Err(_) => samples_skipped += 1,
        }
    }
    let mut sleeps_inserted = 0usize;
    let mut sleeps_skipped = 0usize;
    for s in &parsed.sleep_sessions {
        match insert_health_sleep(&conn, &user.id, s) {
            Ok(true) => sleeps_inserted += 1,
            _ => sleeps_skipped += 1,
        }
    }
    let mut workouts_inserted = 0usize;
    let mut workouts_skipped = 0usize;
    for w in &parsed.workouts {
        match insert_health_workout(&conn, &user.id, w) {
            Ok(true) => workouts_inserted += 1,
            _ => workouts_skipped += 1,
        }
    }
    let mut activities_applied = 0usize;
    for a in &parsed.activity_summaries {
        upsert_activity_preserve_steps(&conn, &user.id, a);
        activities_applied += 1;
    }
    Ok(Json(json!({
        "samples_inserted": samples_inserted,
        "samples_skipped_duplicates": samples_skipped,
        "sleep_sessions_inserted": sleeps_inserted,
        "sleep_sessions_skipped_duplicates": sleeps_skipped,
        "workouts_inserted": workouts_inserted,
        "workouts_skipped_duplicates": workouts_skipped,
        "activity_summaries_applied": activities_applied,
        "skipped_unknown_types": parsed.skipped_types,
        "skipped_records": parsed.skipped_records,
        "note": "re-importing the same export is idempotent: duplicates are counted, not re-inserted",
    })))
}

fn chrono_today() -> String {
    // No date crate dependency: derive from unix time via civil-from-days.
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86400);
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{:04}-{:02}-{:02}", y, m, d)
}

async fn progress_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let weekly_goals = load_ring_goals(&conn, &user.id);
    let activities = load_activities(&conn, &user.id);
    let sessions = load_sessions(&conn, &user.id);
    let mut total_prs = 0usize;
    for i in 0..sessions.len() {
        total_prs += detect_prs(&sessions[..i], &sessions[i]).len();
    }
    let today = chrono_today();
    let catalog = load_catalog_for(&conn, Some(&user.id));
    let body_weights = load_body_weights(&conn, &user.id);
    Ok(Json(json!({
        "trends": trend_comparison(&activities),
        "weekly_goals": weekly_goals,
        "streak": current_streak_scheduled_as_of(&activities, &weekly_goals, &today),
        "awards": evaluate_awards_scheduled(&activities, &weekly_goals, sessions.len() as u32, total_prs as u32),
        "total_workouts": sessions.len(),
        "total_prs": total_prs,
        "activities": activities,
        "heatmap": year_heatmap(&load_activities(&conn, &user.id), &sessions, &today),
        "muscle_map": muscle_map(&sessions, &catalog, &today),
        "structural_balance": structural_balance(&sessions, &catalog),
        "body_weight": {
            "entries": body_weights,
            "stats": body_weight_stats(&body_weights),
        },
    })))
}

#[derive(Deserialize)]
struct PlatesPayload {
    target_kg: f64,
    bar_kg: f64,
}

async fn plates_handler(
    Json(p): Json<PlatesPayload>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    match plate_calculator(p.target_kg, p.bar_kg) {
        Ok(plates) => Ok(Json(json!({"plates_per_side": plates}))),
        Err(e) => Err(err(StatusCode::BAD_REQUEST, &e)),
    }
}

#[derive(Deserialize)]
struct OneRmPayload {
    weight_kg: f64,
    reps: u32,
}

async fn one_rm_tool_handler(Json(p): Json<OneRmPayload>) -> Json<Value> {
    let epley = fitness_core::epley_1rm(p.weight_kg, p.reps);
    let brzycki = fitness_core::brzycki_1rm(p.weight_kg, p.reps);
    let mut out = json!({
        "weight_kg": p.weight_kg,
        "reps": p.reps,
        "epley_1rm_kg": epley,
        "brzycki_1rm_kg": brzycki,
    });
    // Out-of-range reps estimate nothing (item 3): nulls, never a
    // plausible-looking number like 2000 kg from 100 kg x 40.
    if epley.is_none() || brzycki.is_none() {
        out["note"] = json!(fitness_core::ONE_RM_TOO_MANY_REPS_NOTE);
    }
    Json(out)
}

#[derive(Deserialize)]
struct WarmupPayload {
    weight_kg: f64,
}

async fn warmup_handler(Json(p): Json<WarmupPayload>) -> Json<Value> {
    Json(json!({"warmups": warmup_sets(p.weight_kg)}))
}

#[derive(Deserialize)]
struct CsvPayload {
    csv: String,
}

async fn import_csv_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(p): Json<CsvPayload>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let sessions = parse_strong_hevy_csv(&p.csv).map_err(|e| err(StatusCode::BAD_REQUEST, &e))?;
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    for s in &sessions {
        if let Some(owner) = session_owner(&conn, &s.id) {
            if owner != user.id {
                return Err(err(
                    StatusCode::FORBIDDEN,
                    "session belongs to another profile",
                ));
            }
        }
    }
    let mut ids = Vec::new();
    for s in &sessions {
        upsert_session(&conn, &user.id, s)
            .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
        ids.push(s.id.clone());
    }
    Ok(Json(
        json!({"imported_sessions": sessions.len(), "session_ids": ids}),
    ))
}

async fn landmarks_handler() -> Json<Value> {
    Json(json!({"landmarks": fitness_core::all_landmarks()}))
}

fn static_response(body: &'static str, content_type: &str) -> Response {
    (
        axum::http::HeaderMap::from_iter([(
            header::CONTENT_TYPE,
            header::HeaderValue::from_static(match content_type {
                "html" => "text/html; charset=utf-8",
                "js" => "text/javascript; charset=utf-8",
                "css" => "text/css; charset=utf-8",
                "json" => "application/json",
                _ => "text/plain; charset=utf-8",
            }),
        )]),
        body,
    )
        .into_response()
}

async fn index_handler() -> Response {
    static_response(include_str!("../web/index.html"), "html")
}
async fn app_js_handler() -> Response {
    static_response(include_str!("../web/app.js"), "js")
}
async fn style_handler() -> Response {
    static_response(include_str!("../web/style.css"), "css")
}
async fn manifest_handler() -> Response {
    static_response(include_str!("../web/manifest.webmanifest"), "json")
}
async fn sw_handler() -> Response {
    static_response(include_str!("../web/sw.js"), "js")
}

/// Security headers on every response (item 22).
async fn security_headers(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let mut resp = next.run(req).await;
    let headers = resp.headers_mut();
    headers.insert(
        header::HeaderName::from_static("x-content-type-options"),
        header::HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::HeaderName::from_static("referrer-policy"),
        header::HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::HeaderName::from_static("x-frame-options"),
        header::HeaderValue::from_static("DENY"),
    );
    headers.insert(
        header::HeaderName::from_static("content-security-policy"),
        header::HeaderValue::from_static("default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data: https:; connect-src 'self'; object-src 'none'; base-uri 'self'; frame-ancestors 'none'"),
    );
    resp
}

#[tokio::main]
async fn main() {
    let db_path = std::env::var("FITNESS_DB").unwrap_or_else(|_| "fitness.db".to_string());
    let conn = Connection::open(&db_path).expect("open db");
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS exercises (
            id TEXT PRIMARY KEY, name TEXT NOT NULL, primary_muscle TEXT NOT NULL,
            secondary_json TEXT NOT NULL DEFAULT '[]', equipment_json TEXT NOT NULL DEFAULT '{\"kind\":\"body_weight\"}',
            body_part TEXT NOT NULL DEFAULT '', category TEXT NOT NULL DEFAULT '',
            instructions_json TEXT NOT NULL DEFAULT '[]', custom INTEGER NOT NULL DEFAULT 0, media_ref TEXT, owner_profile_id TEXT NOT NULL DEFAULT '');
         CREATE TABLE IF NOT EXISTS sessions (
            id TEXT PRIMARY KEY, date TEXT NOT NULL, title TEXT NOT NULL, data TEXT NOT NULL,
            profile_id TEXT NOT NULL DEFAULT 'local');
         CREATE TABLE IF NOT EXISTS activities (
            profile_id TEXT NOT NULL DEFAULT 'local', date TEXT NOT NULL, move_kcal REAL NOT NULL DEFAULT 0, exercise_min REAL NOT NULL DEFAULT 0,
            stand_hours REAL NOT NULL DEFAULT 0, steps INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(profile_id, date));
         CREATE TABLE IF NOT EXISTS body_weights (
            profile_id TEXT NOT NULL DEFAULT 'local', date TEXT NOT NULL, weight_kg REAL NOT NULL, note TEXT NOT NULL DEFAULT '',
            PRIMARY KEY(profile_id, date));
         CREATE TABLE IF NOT EXISTS users (
            id TEXT PRIMARY KEY, email TEXT NOT NULL UNIQUE, display_name TEXT NOT NULL DEFAULT '',
            password_hash TEXT NOT NULL, created_at TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS credentials (
            id TEXT PRIMARY KEY, user_id TEXT NOT NULL, kind TEXT NOT NULL, credential_id TEXT UNIQUE,
            public_key TEXT NOT NULL DEFAULT '', sign_count INTEGER NOT NULL DEFAULT 0,
            transports_json TEXT NOT NULL DEFAULT '[]', created_at TEXT NOT NULL, last_used_at TEXT);
         CREATE TABLE IF NOT EXISTS auth_sessions (
            token_hash TEXT PRIMARY KEY, user_id TEXT NOT NULL, created_at INTEGER NOT NULL, expires_at INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS sync_docs (
            profile_id TEXT NOT NULL, doc_id TEXT NOT NULL, revision INTEGER NOT NULL, deleted INTEGER NOT NULL DEFAULT 0,
            updated_at TEXT NOT NULL DEFAULT '', data TEXT NOT NULL, PRIMARY KEY(profile_id, doc_id));
         CREATE TABLE IF NOT EXISTS health_samples (
            profile_id TEXT NOT NULL DEFAULT 'local', id TEXT NOT NULL,
            kind TEXT NOT NULL, start_at TEXT NOT NULL, end_at TEXT NOT NULL,
            value REAL NOT NULL, value2 REAL, unit TEXT NOT NULL DEFAULT '',
            source TEXT NOT NULL DEFAULT '', external_id TEXT, note TEXT NOT NULL DEFAULT '',
            dedup_key TEXT NOT NULL DEFAULT '', PRIMARY KEY(profile_id, id));
         CREATE INDEX IF NOT EXISTS idx_health_samples_profile ON health_samples(profile_id, kind, start_at);
         CREATE INDEX IF NOT EXISTS idx_health_samples_dedup ON health_samples(profile_id, dedup_key);
         CREATE TABLE IF NOT EXISTS health_sleep_sessions (
            profile_id TEXT NOT NULL DEFAULT 'local', id TEXT NOT NULL,
            start_at TEXT NOT NULL, end_at TEXT NOT NULL,
            source TEXT NOT NULL DEFAULT '', external_id TEXT, note TEXT NOT NULL DEFAULT '',
            stages_json TEXT NOT NULL DEFAULT '[]', dedup_key TEXT NOT NULL DEFAULT '',
            is_nap INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY(profile_id, id));
         CREATE INDEX IF NOT EXISTS idx_health_sleep_profile ON health_sleep_sessions(profile_id, start_at);
         CREATE TABLE IF NOT EXISTS health_workouts (
            profile_id TEXT NOT NULL DEFAULT 'local', id TEXT NOT NULL,
            activity_type TEXT NOT NULL, start_at TEXT NOT NULL, end_at TEXT NOT NULL,
            source TEXT NOT NULL DEFAULT '', external_id TEXT,
            energy_kcal REAL, distance_m REAL, avg_heart_rate_bpm REAL, max_heart_rate_bpm REAL, rpe REAL,
            note TEXT NOT NULL DEFAULT '', dedup_key TEXT NOT NULL DEFAULT '',
            PRIMARY KEY(profile_id, id));
         CREATE INDEX IF NOT EXISTS idx_health_workouts_profile ON health_workouts(profile_id, start_at);
         CREATE TABLE IF NOT EXISTS health_characteristics (
            profile_id TEXT PRIMARY KEY, data_json TEXT NOT NULL DEFAULT '{}');
         CREATE TABLE IF NOT EXISTS health_assessments (
            profile_id TEXT NOT NULL DEFAULT 'local', id TEXT NOT NULL, dedup_key TEXT NOT NULL DEFAULT '',
            sort_at TEXT NOT NULL DEFAULT '', data_json TEXT NOT NULL DEFAULT '{}', PRIMARY KEY(profile_id, id));
         CREATE INDEX IF NOT EXISTS idx_health_assessments_profile ON health_assessments(profile_id, sort_at);
         CREATE TABLE IF NOT EXISTS medications (
            profile_id TEXT NOT NULL DEFAULT 'local', id TEXT NOT NULL, dedup_key TEXT NOT NULL DEFAULT '',
            sort_at TEXT NOT NULL DEFAULT '', data_json TEXT NOT NULL DEFAULT '{}', PRIMARY KEY(profile_id, id));
         CREATE INDEX IF NOT EXISTS idx_medications_profile ON medications(profile_id, sort_at);
         CREATE TABLE IF NOT EXISTS medication_doses (
            profile_id TEXT NOT NULL DEFAULT 'local', id TEXT NOT NULL, dedup_key TEXT NOT NULL DEFAULT '',
            sort_at TEXT NOT NULL DEFAULT '', data_json TEXT NOT NULL DEFAULT '{}', PRIMARY KEY(profile_id, id));
         CREATE INDEX IF NOT EXISTS idx_medication_doses_profile ON medication_doses(profile_id, sort_at);
         CREATE TABLE IF NOT EXISTS health_labs (
            profile_id TEXT NOT NULL DEFAULT 'local', id TEXT NOT NULL, dedup_key TEXT NOT NULL DEFAULT '',
            sort_at TEXT NOT NULL DEFAULT '', data_json TEXT NOT NULL DEFAULT '{}', PRIMARY KEY(profile_id, id));
         CREATE INDEX IF NOT EXISTS idx_health_labs_profile ON health_labs(profile_id, sort_at);
         CREATE TABLE IF NOT EXISTS sensor_records (
            profile_id TEXT NOT NULL DEFAULT 'local', id TEXT NOT NULL, dedup_key TEXT NOT NULL DEFAULT '',
            sort_at TEXT NOT NULL DEFAULT '', data_json TEXT NOT NULL DEFAULT '{}', PRIMARY KEY(profile_id, id));
         CREATE INDEX IF NOT EXISTS idx_sensor_records_profile ON sensor_records(profile_id, sort_at);
         CREATE TABLE IF NOT EXISTS health_goals (
            profile_id TEXT NOT NULL DEFAULT 'local', id TEXT NOT NULL, dedup_key TEXT NOT NULL DEFAULT '',
            sort_at TEXT NOT NULL DEFAULT '', data_json TEXT NOT NULL DEFAULT '{}', PRIMARY KEY(profile_id, id));
         CREATE INDEX IF NOT EXISTS idx_health_goals_profile ON health_goals(profile_id, sort_at);
         CREATE TABLE IF NOT EXISTS ring_goals (
            profile_id TEXT PRIMARY KEY, data_json TEXT NOT NULL DEFAULT '{}');",
    )
    .expect("create schema");
    // Migrate DBs created before the media list existed.
    {
        let mut stmt = conn
            .prepare("PRAGMA table_info(exercises)")
            .expect("pragma");
        let cols: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(1))
            .expect("pragma cols")
            .filter_map(|r| r.ok())
            .collect();
        if !cols.iter().any(|c| c == "media_json") {
            conn.execute(
                "ALTER TABLE exercises ADD COLUMN media_json TEXT NOT NULL DEFAULT '[]'",
                [],
            )
            .expect("add media_json");
        }
        if !cols.iter().any(|c| c == "owner_profile_id") {
            conn.execute(
                "ALTER TABLE exercises ADD COLUMN owner_profile_id TEXT NOT NULL DEFAULT ''",
                [],
            )
            .expect("add owner_profile_id");
        }
    }
    // v0.10 migration: session-RPE on health workouts (TRIMP fallback).
    if !table_column_names(&conn, "health_workouts")
        .iter()
        .any(|c| c == "rpe")
    {
        conn.execute("ALTER TABLE health_workouts ADD COLUMN rpe REAL", [])
            .expect("add health_workouts.rpe");
    }
    // v0.3 migrations: pre-account rows keep working under the legacy
    // profile 'local' until an authenticated user claims them
    // (POST /api/auth/claim-legacy). Nothing is dropped or rewritten.
    if !table_column_names(&conn, "sessions")
        .iter()
        .any(|c| c == "profile_id")
    {
        conn.execute(
            "ALTER TABLE sessions ADD COLUMN profile_id TEXT NOT NULL DEFAULT 'local'",
            [],
        )
        .expect("add sessions.profile_id");
    }
    let _ = conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_sessions_profile ON sessions(profile_id, date)",
        [],
    );
    if !table_column_names(&conn, "body_weights")
        .iter()
        .any(|c| c == "profile_id")
    {
        conn.execute_batch(
            "CREATE TABLE body_weights_new (
                profile_id TEXT NOT NULL DEFAULT 'local', date TEXT NOT NULL, weight_kg REAL NOT NULL,
                note TEXT NOT NULL DEFAULT '', PRIMARY KEY(profile_id, date));
             INSERT OR IGNORE INTO body_weights_new (profile_id,date,weight_kg,note)
                SELECT 'local', date, weight_kg, note FROM body_weights;
             DROP TABLE body_weights;
             ALTER TABLE body_weights_new RENAME TO body_weights;",
        )
        .expect("migrate body_weights to per-profile PK");
    }
    if !table_column_names(&conn, "activities")
        .iter()
        .any(|c| c == "profile_id")
    {
        conn.execute_batch(
            "CREATE TABLE activities_new (
                profile_id TEXT NOT NULL DEFAULT 'local', date TEXT NOT NULL, move_kcal REAL NOT NULL DEFAULT 0,
                exercise_min REAL NOT NULL DEFAULT 0, stand_hours REAL NOT NULL DEFAULT 0, steps INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY(profile_id, date));
             INSERT OR IGNORE INTO activities_new (profile_id,date,move_kcal,exercise_min,stand_hours,steps)
                SELECT 'local', date, move_kcal, exercise_min, stand_hours, steps FROM activities;
             DROP TABLE activities;
             ALTER TABLE activities_new RENAME TO activities;",
        )
        .expect("migrate activities to per-profile PK");
    }
    // v0.8 migration: sleep nap flag on pre-v0.8 databases.
    if !table_column_names(&conn, "health_sleep_sessions")
        .iter()
        .any(|c| c == "is_nap")
    {
        conn.execute(
            "ALTER TABLE health_sleep_sessions ADD COLUMN is_nap INTEGER NOT NULL DEFAULT 0",
            [],
        )
        .expect("add health_sleep_sessions.is_nap");
    }
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM exercises", [], |r| r.get(0))
        .unwrap_or(0);
    if count == 0 {
        for ex in seed_catalog() {
            let _ = insert_exercise_new(&conn, &ex, "");
        }
    }
    let db: AppState = Arc::new(Db {
        pool: Arc::new(DbPool {
            path: db_path.clone(),
            idle: Mutex::new(vec![conn]),
        }),
        auth_attempts: Mutex::new(HashMap::new()),
    });

    let app = Router::new()
        .route("/", get(index_handler))
        .route("/index.html", get(index_handler))
        .route("/app.js", get(app_js_handler))
        .route("/style.css", get(style_handler))
        .route("/manifest.webmanifest", get(manifest_handler))
        .route("/sw.js", get(sw_handler))
        .route("/api/health", get(health))
        .route("/api/auth/register", post(register_handler))
        .route("/api/auth/login", post(login_handler))
        .route("/api/auth/logout", post(logout_handler))
        .route("/api/auth/me", get(me_handler))
        .route("/api/auth/claim-legacy", post(claim_legacy_handler))
        .route("/api/auth/passkey/status", get(passkey_status_handler))
        .route("/api/exercises", get(list_exercises).post(create_exercise))
        .route("/api/exercises/{id}", get(get_exercise))
        .route(
            "/api/catalog/import-opengym",
            post(import_catalog).layer(DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route("/api/plan/generate", post(generate_plan_handler))
        .route("/api/schedule/resolve", post(resolve_schedule))
        .route("/api/sessions", get(list_sessions).post(save_session))
        .route(
            "/api/sessions/{id}",
            get(get_session)
                .put(update_session)
                .patch(patch_session)
                .delete(delete_session),
        )
        .route("/api/guided/start", post(guided_start))
        .route("/api/guided/routine", post(guided_routine))
        .route("/api/guided/complete", post(guided_complete))
        .route("/api/routines", get(list_routines))
        .route("/api/routines/{id}", get(get_routine))
        .route("/api/routines/{id}/session", post(routine_session_handler))
        .route(
            "/api/body-weight",
            get(list_body_weight).post(save_body_weight),
        )
        .route("/api/progress/heatmap", get(heatmap_handler))
        .route("/api/progress/muscle-map", get(muscle_map_handler))
        .route("/api/progress/one-rm", get(one_rm_all_handler))
        .route("/api/progress/one-rm/{exercise_id}", get(one_rm_handler))
        .route("/api/progress/structural-balance", get(structural_handler))
        .route("/api/progression/advice", post(progression_handler))
        .route("/api/sync/merge", post(sync_merge))
        .route("/api/sync/merge-field", post(sync_merge_field))
        .route("/api/sync/pairing-code", post(pairing_handler))
        .route("/api/sync/docs", get(sync_list_docs))
        .route("/api/sync/docs/{id}", get(sync_get_doc).put(sync_put_doc))
        .route("/api/export", get(export_handler))
        .route("/api/export/sessions.csv", get(export_sessions_csv))
        .route("/api/import/full", post(import_full_handler))
        .route("/api/activity", post(save_activity))
        .route("/api/rings", get(rings_handler))
        .route(
            "/api/rings/goals",
            get(get_ring_goals_handler).put(put_ring_goals_handler),
        )
        .route("/api/progress", get(progress_handler))
        .route("/api/landmarks", get(landmarks_handler))
        .route("/api/tools/plates", post(plates_handler))
        .route("/api/tools/one-rep-max", post(one_rm_tool_handler))
        .route("/api/tools/warmup", post(warmup_handler))
        .route("/api/import/strong-hevy", post(import_csv_handler))
        .route("/api/health/types", get(health_types_handler))
        .route(
            "/api/health/samples",
            get(list_health_samples).post(post_health_samples),
        )
        .route("/api/health/samples/{id}", delete(delete_health_sample))
        .route(
            "/api/health/sleep",
            get(list_health_sleep).post(post_health_sleep),
        )
        .route("/api/health/sleep/{id}", delete(delete_health_sleep))
        .route(
            "/api/health/workouts",
            get(list_health_workouts).post(post_health_workouts),
        )
        .route("/api/health/workouts/{id}", delete(delete_health_workout))
        .route(
            "/api/health/characteristics",
            get(get_health_characteristics).put(put_health_characteristics),
        )
        .route("/api/health/summary", get(health_summary_handler))
        .route("/api/health/stats", get(health_stats_handler))
        .route("/api/health/export", get(health_export_handler))
        .route("/api/health/import/json", post(health_import_json_handler))
        .route(
            "/api/health/import/apple-xml",
            post(apple_xml_handler).layer(DefaultBodyLimit::max(64 * 1024 * 1024)),
        )
        .route("/api/health/insights", get(health_insights_handler))
        .route("/api/health/zones", get(health_zones_handler))
        .route(
            "/api/health/clinician-report",
            get(clinician_report_handler),
        )
        .route(
            "/api/health/assessments",
            get(list_health_assessments).post(post_health_assessments),
        )
        .route(
            "/api/health/assessments/{id}",
            delete(delete_health_assessment),
        )
        .route(
            "/api/health/medications/adherence",
            get(medications_adherence),
        )
        .route(
            "/api/health/medications",
            get(list_health_medications).post(post_health_medications),
        )
        .route(
            "/api/health/medications/{id}",
            delete(delete_health_medication),
        )
        .route(
            "/api/health/medication-doses",
            get(list_health_doses).post(post_health_doses),
        )
        .route(
            "/api/health/medication-doses/{id}",
            delete(delete_health_dose),
        )
        .route(
            "/api/health/labs",
            get(list_health_labs).post(post_health_labs),
        )
        .route("/api/health/labs/{id}", delete(delete_health_lab))
        .route(
            "/api/health/sensor-records",
            get(list_health_sensor_records).post(post_health_sensor_records),
        )
        .route(
            "/api/health/sensor-records/{id}",
            delete(delete_health_sensor_record),
        )
        .route(
            "/api/health/goals",
            get(list_health_goals).post(post_health_goals),
        )
        .route("/api/health/goals/{id}", delete(delete_health_goal))
        .route(
            "/api/xen/capabilities",
            get(xen_mcp::xen_capabilities_handler),
        )
        .route(
            "/api/xen/sensor-records/collect",
            post(xen_mcp::xen_sensor_collect_handler),
        )
        .route(
            "/api/xen/health-samples/collect",
            post(xen_mcp::xen_health_sample_collect_handler),
        )
        .route(
            "/mcp",
            get(xen_mcp::mcp_info_handler).post(xen_mcp::mcp_handler),
        )
        .with_state(db)
        .layer(axum::middleware::from_fn(security_headers));

    // Default bind is loopback only (item 22); set FITNESS_BIND=0.0.0.0
    // (optionally host:port) to expose the server intentionally.
    let port = std::env::var("FITNESS_PORT").unwrap_or_else(|_| "8080".to_string());
    let bind = std::env::var("FITNESS_BIND").unwrap_or_else(|_| "127.0.0.1".to_string());
    let addr = if bind.contains(':') {
        bind
    } else {
        format!("{}:{}", bind, port)
    };
    let listener = tokio::net::TcpListener::bind(&addr).await.expect("bind");
    println!("fitness server listening on http://{}", addr);
    axum::serve(listener, app).await.expect("serve");
    let _ = BTreeMap::<String, String>::new();
}
