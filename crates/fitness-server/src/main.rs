use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use fitness_core::{
    all_one_rm_curves, apply_media_base_to_exercise, body_weight_chart, body_weight_stats,
    compute_rings, current_streak, detect_prs, evaluate_awards, generate_plan,
    import_opengym_json, merge_docs, merge_field_level, muscle_map, one_rm_curve,
    parse_strong_hevy_csv, plate_calculator, progression_advice, routine_session, search_catalog,
    seed_catalog, starter_routine, starter_routines, structural_balance, trend_comparison,
    warmup_sets, year_heatmap, AuthError, BodyWeightEntry, BodyWeightGoal, DayActivity, Equipment, Exercise,
    authenticate_account, dummy_password_hash, hash_session_token, iterations_in_hash,
    new_profile_id, register_account, session_expiry, session_is_valid, session_token_from_entropy,
    verify_password, Experience, Goal, GuidedSession, MediaRef, Muscle,
    PlanRequest, ProgressionSystem, RingGoals, Schedule, Session, SyncDoc, UserAccount,
    DEFAULT_PBKDF2_ITERATIONS, LEGACY_PROFILE_ID, SESSION_TTL_SECS,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use rand::RngCore;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

pub struct Db {
    conn: Mutex<Connection>,
}
pub type AppState = Arc<Db>;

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
    let mut stmt = match conn.prepare("SELECT id,email,display_name,password_hash,created_at FROM users ORDER BY email") {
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

fn auth_user(conn: &Connection, headers: &HeaderMap) -> Result<AuthUser, (StatusCode, Json<Value>)> {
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
    let (user_id, expires_at) = found.ok_or_else(|| err(StatusCode::UNAUTHORIZED, "invalid session"))?;
    if !session_is_valid(expires_at.max(0) as u64, now_unix()) {
        let _ = conn.execute("DELETE FROM auth_sessions WHERE token_hash=?1", params![token_hash]);
        return Err(err(StatusCode::UNAUTHORIZED, "session expired"));
    }
    let user = load_user_by_id(conn, &user_id)
        .ok_or_else(|| err(StatusCode::UNAUTHORIZED, "invalid session"))?;
    Ok(AuthUser { id: user.id })
}

fn make_auth_session(conn: &Connection, user_id: &str) -> Result<(String, u64), (StatusCode, Json<Value>)> {
    let token = session_token_from_entropy(&random_bytes(32))
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    let now = now_unix();
    let expires = session_expiry(now, SESSION_TTL_SECS);
    conn.execute(
        "INSERT INTO auth_sessions (token_hash,user_id,created_at,expires_at) VALUES (?1,?2,?3,?4)",
        params![hash_session_token(&token), user_id, now as i64, expires as i64],
    )
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    Ok((token, expires))
}

fn auth_json_response(payload: Value, token: &str, max_age_secs: u64) -> Response {
    let secure = if std::env::var("FITNESS_COOKIE_SECURE").as_deref() == Ok("1") { "; Secure" } else { "" };
    let cookie = if max_age_secs == 0 {
        format!("fitness_session=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0{}", secure)
    } else {
        format!("fitness_session={}; Path=/; HttpOnly; SameSite=Lax; Max-Age={}{}", token, max_age_secs, secure)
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
    conn.query_row("SELECT profile_id FROM sessions WHERE id=?1", params![id], |r| r.get::<_, String>(0))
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

async fn register_handler(State(db): State<AppState>, Json(p): Json<RegisterPayload>) -> Result<Response, (StatusCode, Json<Value>)> {
    let conn = db.conn.lock().unwrap();
    let existing = load_all_users(&conn);
    let profile_id = new_profile_id(&random_bytes(16)).map_err(|e| authz_err(&e))?;
    let account = register_account(
        &existing,
        profile_id,
        &p.email,
        &p.display_name,
        &p.password,
        &random_bytes(16),
        DEFAULT_PBKDF2_ITERATIONS,
        &chrono_today(),
    )
    .map_err(|e| authz_err(&e))?;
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

async fn login_handler(State(db): State<AppState>, Json(p): Json<LoginPayload>) -> Result<Response, (StatusCode, Json<Value>)> {
    let conn = db.conn.lock().unwrap();
    let users = load_all_users(&conn);
    let account = match authenticate_account(&users, &p.email, &p.password) {
        Ok(u) => u.clone(),
        Err(_) => {
            // Unknown email: spend the same PBKDF2 cost against a dummy
            // hash so timing does not reveal which emails exist.
            let email_norm = fitness_core::normalize_email(&p.email).unwrap_or_default();
            if !users.iter().any(|u| u.email == email_norm) {
                let _ = verify_password(&p.password, &dummy_password_hash(DEFAULT_PBKDF2_ITERATIONS));
            }
            return Err(err(StatusCode::UNAUTHORIZED, "invalid email or password"));
        }
    };
    // Transparent cost upgrade for hashes minted at a lower iteration count.
    if let Some(it) = iterations_in_hash(&account.password_hash) {
        if it < DEFAULT_PBKDF2_ITERATIONS {
            let upgraded = fitness_core::hash_password(&p.password, &random_bytes(16), DEFAULT_PBKDF2_ITERATIONS);
            let _ = conn.execute("UPDATE users SET password_hash=?1 WHERE id=?2", params![upgraded, account.id]);
        }
    }
    let (token, expires) = make_auth_session(&conn, &account.id)?;
    Ok(auth_json_response(
        json!({"user": account.public_json(), "token": token, "token_type": "bearer", "expires_at": expires}),
        &token,
        SESSION_TTL_SECS,
    ))
}

async fn logout_handler(State(db): State<AppState>, headers: HeaderMap) -> Result<Response, (StatusCode, Json<Value>)> {
    let conn = db.conn.lock().unwrap();
    let _user = auth_user(&conn, &headers)?;
    if let Some(token) = token_from_headers(&headers) {
        let _ = conn.execute("DELETE FROM auth_sessions WHERE token_hash=?1", params![hash_session_token(&token)]);
    }
    Ok(auth_json_response(json!({"ok": true, "logged_out": true}), "", 0))
}

async fn me_handler(State(db): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.conn.lock().unwrap();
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
        "note": "Password sign-in and session tokens are live. The credential store (credentials table, binds credential id + public key to a profile, sign-count clone detection in fitness-core) is ready, but passkey assertion verification needs platform authenticator integration in the native iOS/Android shells. This server does not accept client-supplied passkey blobs as login proof.",
    }))
}

async fn claim_legacy_handler(State(db): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.conn.lock().unwrap();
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
    let bw = conn.execute("UPDATE body_weights SET profile_id=?1 WHERE profile_id=?2", params![user.id, legacy]).unwrap_or(0);
    let act = conn.execute("UPDATE activities SET profile_id=?1 WHERE profile_id=?2", params![user.id, legacy]).unwrap_or(0);
    let sync = conn.execute("UPDATE sync_docs SET profile_id=?1 WHERE profile_id=?2", params![user.id, legacy]).unwrap_or(0);
    let sess = conn.execute("UPDATE sessions SET profile_id=?1 WHERE profile_id=?2", params![user.id, legacy]).unwrap_or(0);
    Ok(Json(json!({
        "claimed": {"sessions": sess, "body_weights": bw, "activities": act, "sync_docs": sync},
        "profile_id": user.id,
    })))
}

fn upsert_exercise(conn: &Connection, e: &Exercise) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO exercises (id,name,primary_muscle,secondary_json,equipment_json,body_part,category,instructions_json,custom,media_ref,media_json)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
         ON CONFLICT(id) DO UPDATE SET name=excluded.name, primary_muscle=excluded.primary_muscle,
           secondary_json=excluded.secondary_json, equipment_json=excluded.equipment_json,
           body_part=excluded.body_part, category=excluded.category,
           instructions_json=excluded.instructions_json, custom=excluded.custom, media_ref=excluded.media_ref,
           media_json=excluded.media_json",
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
            serde_json::to_string(&e.media).unwrap_or_else(|_| "[]".into())
        ],
    )?;
    Ok(())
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
            let media_str: String = row.get::<_, Option<String>>(10)?.unwrap_or_else(|| "[]".to_string());
            serde_json::from_str::<Vec<MediaRef>>(&media_str).unwrap_or_default()
        },
    })
}

const EX_COLS: &str = "id,name,primary_muscle,secondary_json,equipment_json,body_part,category,instructions_json,custom,media_ref,media_json";

fn load_catalog(conn: &Connection) -> Vec<Exercise> {
    let sql = format!("SELECT {} FROM exercises ORDER BY name", EX_COLS);
    let mut stmt = conn.prepare(&sql).expect("prepare catalog");
    let rows = stmt.query_map([], row_exercise).expect("query catalog");
    rows.filter_map(|r| r.ok()).collect()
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
    let data: Option<String> = match conn.query_row("SELECT data FROM sessions WHERE profile_id=?1 AND id=?2", params![profile_id, id], |r| r.get(0)).optional() {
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
        params![s.id, s.date, s.title, serde_json::to_string(s).unwrap_or_default(), profile_id],
    )?;
    Ok(())
}

async fn health(State(db): State<AppState>) -> Json<Value> {
    let conn = db.conn.lock().unwrap();
    let exercises: i64 = conn.query_row("SELECT COUNT(*) FROM exercises", [], |r| r.get(0)).unwrap_or(0);
    let users: i64 = conn.query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0)).unwrap_or(0);
    Json(json!({
        "ok": true, "service": "fitness", "version": "0.3.0",
        "exercises": exercises, "routines": starter_routines().len(), "users": users,
        "auth": "password accounts required for data APIs; passkey credential store ready (platform verification pending)"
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
    Query(q): Query<ExerciseQuery>,
) -> Json<Value> {
    let conn = db.conn.lock().unwrap();
    let catalog = load_catalog(&conn);
    let muscle = q.muscle.as_deref().map(Muscle::from_loose);
    let equipment = q.equipment.as_deref().map(Equipment::from_loose);
    let eq_ref = equipment.as_ref();
    let found = search_catalog(&catalog, q.q.as_deref().unwrap_or(""), muscle, eq_ref);
    let items: Vec<Exercise> = found.into_iter().map(|e| with_media_base(e.clone())).collect();
    Json(json!({"count": items.len(), "exercises": items}))
}

async fn get_exercise(
    State(db): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.conn.lock().unwrap();
    let sql = format!("SELECT {} FROM exercises WHERE id=?1", EX_COLS);
    let mut stmt = conn.prepare(&sql).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    let found = stmt.query_row(params![id], row_exercise).optional().map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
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
    {
        let conn = db.conn.lock().unwrap();
        auth_user(&conn, &headers)?;
    }
    ex.custom = true;
    if ex.id.trim().is_empty() {
        ex.id = ex.name.to_lowercase().replace(' ', "-");
    }
    let conn = db.conn.lock().unwrap();
    upsert_exercise(&conn, &ex).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    Ok(Json(json!({"saved": ex.id, "exercise": ex})))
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
    let conn = db.conn.lock().unwrap();
    auth_user(&conn, &headers)?;
    let mut imported = 0usize;
    let mut errors: Vec<String> = Vec::new();
    for v in &payload.exercises {
        match import_opengym_json(&v.to_string()) {
            Ok(ex) => {
                if upsert_exercise(&conn, &ex).is_ok() {
                    imported += 1;
                }
            }
            Err(e) => errors.push(e),
        }
    }
    Ok(Json(json!({"imported": imported, "errors": errors})))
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
    let conn = db.conn.lock().unwrap();
    let catalog = load_catalog(&conn);
    let req = PlanRequest {
        goal,
        days_per_week: p.days_per_week,
        session_minutes: p.session_minutes,
        equipment: p.equipment.iter().map(|s| Equipment::from_loose(s)).collect(),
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
    let conn = db.conn.lock().unwrap();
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
    Json(session): Json<Session>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.conn.lock().unwrap();
    let user = auth_user(&conn, &headers)?;
    if let Some(owner) = session_owner(&conn, &session.id) {
        if owner != user.id {
            return Err(err(StatusCode::FORBIDDEN, "session belongs to another profile"));
        }
    }
    let prior: Vec<Session> = load_sessions(&conn, &user.id)
        .into_iter()
        .filter(|s| s.id != session.id)
        .collect();
    let prs = detect_prs(&prior, &session);
    upsert_session(&conn, &user.id, &session).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    Ok(Json(json!({"saved": session.id, "prs": prs})))
}


async fn get_session(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.conn.lock().unwrap();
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
    let conn = db.conn.lock().unwrap();
    let user = auth_user(&conn, &headers)?;
    if load_session_by_id(&conn, &user.id, &id).is_none() {
        return Err(err(StatusCode::NOT_FOUND, "session not found"));
    }
    let prior: Vec<Session> = load_sessions(&conn, &user.id)
        .into_iter()
        .filter(|s| s.id != session.id)
        .collect();
    let prs = detect_prs(&prior, &session);
    upsert_session(&conn, &user.id, &session).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    Ok(Json(json!({"saved": session.id, "prs": prs, "session": session})))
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
    let conn = db.conn.lock().unwrap();
    let user = auth_user(&conn, &headers)?;
    let mut session = load_session_by_id(&conn, &user.id, &id)
        .ok_or_else(|| err(StatusCode::NOT_FOUND, "session not found"))?;
    if let Some(date) = &patch.date {
        if !session.reschedule(date) {
            return Err(err(StatusCode::BAD_REQUEST, "invalid date (expected YYYY-MM-DD)"));
        }
    }
    if let Some(title) = &patch.title {
        session.title = title.clone();
    }
    if let Some(notes) = &patch.notes {
        session.notes = notes.clone();
    }
    upsert_session(&conn, &user.id, &session).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    Ok(Json(json!({"saved": session.id, "session": session})))
}

async fn delete_session(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.conn.lock().unwrap();
    let user = auth_user(&conn, &headers)?;
    let n = conn
        .execute("DELETE FROM sessions WHERE id=?1 AND profile_id=?2", params![id, user.id])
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
    let conn = db.conn.lock().unwrap();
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
    let id = p.id.unwrap_or_else(|| format!("{}-day{}-{}", p.routine_id, p.day_index, p.date));
    let session = routine_session(&p.routine_id, p.day_index, &p.date, id)
        .ok_or_else(|| err(StatusCode::NOT_FOUND, "routine or day not found"))?;
    let conn = db.conn.lock().unwrap();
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
    let sid = p.id.unwrap_or_else(|| format!("{}-day{}-{}", id, p.day_index, p.date));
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
        return Err(err(StatusCode::BAD_REQUEST, "invalid date (expected YYYY-MM-DD)"));
    }
    let conn = db.conn.lock().unwrap();
    let user = auth_user(&conn, &headers)?;
    conn.execute(
        "INSERT INTO body_weights (profile_id,date,weight_kg,note) VALUES (?1,?2,?3,?4)
         ON CONFLICT(profile_id,date) DO UPDATE SET weight_kg=excluded.weight_kg, note=excluded.note",
        params![user.id, entry.date, entry.weight_kg, entry.note],
    )
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    let entries = load_body_weights(&conn, &user.id);
    Ok(Json(json!({"saved": entry.date, "stats": body_weight_stats(&entries), "entries": entries})))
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
    let conn = db.conn.lock().unwrap();
    let user = auth_user(&conn, &headers)?;
    let entries = load_body_weights(&conn, &user.id);
    let goal = match (q.target_kg, q.weekly_rate_kg) {
        (Some(t), Some(r)) => Some(BodyWeightGoal { target_kg: t, weekly_rate_kg: r }),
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
    let conn = db.conn.lock().unwrap();
    let user = auth_user(&conn, &headers)?;
    let cells = year_heatmap(&load_activities(&conn, &user.id), &load_sessions(&conn, &user.id), &end);
    Ok(Json(json!({"end_date": end, "cells": cells})))
}

async fn muscle_map_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<DateQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let date = q.date.unwrap_or_else(|| chrono_today());
    let conn = db.conn.lock().unwrap();
    let user = auth_user(&conn, &headers)?;
    let map = muscle_map(&load_sessions(&conn, &user.id), &load_catalog(&conn), &date);
    Ok(Json(json!({"date": date, "muscle_map": map})))
}

async fn one_rm_all_handler(State(db): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.conn.lock().unwrap();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(json!({"curves": all_one_rm_curves(&load_sessions(&conn, &user.id))})))
}

async fn one_rm_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.conn.lock().unwrap();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(json!({"exercise_id": id, "curve": one_rm_curve(&load_sessions(&conn, &user.id), &id)})))
}

async fn structural_handler(State(db): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.conn.lock().unwrap();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(json!({"rows": structural_balance(&load_sessions(&conn, &user.id), &load_catalog(&conn))})))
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
        _ => return Err(err(StatusCode::BAD_REQUEST, "unknown progression system (linear|greyskull|double|triple|time)")),
    };
    let sets = if p.sets > 0 { p.sets } else { p.performed.len() as u32 };
    let advice = progression_advice(system, Muscle::from_loose(&p.muscle), p.weight_kg, &p.performed, p.range, sets);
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
        let conn = db.conn.lock().unwrap();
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
        let conn = db.conn.lock().unwrap();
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
        let conn = db.conn.lock().unwrap();
        auth_user(&conn, &headers)?;
    }
    Ok(Json(json!({"code": fitness_core::generate_pairing_code(&p.material, p.counter)})))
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
    let conn = db.conn.lock().unwrap();
    let user = auth_user(&conn, &headers)?;
    doc.id = id.clone();
    if doc.profile_id.is_empty() {
        doc.profile_id = user.id.clone();
    }
    authorize_doc_profile(&user.id, &doc.profile_id)?;
    let stored = match load_sync_doc(&conn, &user.id, &id) {
        Some(existing) => match merge_docs(existing, doc) {
            Ok(m) => m,
            Err(conflict) => return Err((StatusCode::CONFLICT, Json(json!({"conflict": conflict})))),
        },
        None => doc,
    };
    save_sync_doc(&conn, &stored).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    Ok(Json(json!({"stored": stored})))
}

async fn sync_get_doc(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.conn.lock().unwrap();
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
    let conn = db.conn.lock().unwrap();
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

async fn export_handler(State(db): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.conn.lock().unwrap();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(json!({
        "version": "0.3.0",
        "exported_at": chrono_today(),
        "profile_id": user.id,
        "exercises": load_catalog(&conn),
        "sessions": load_sessions(&conn, &user.id),
        "activities": load_activities(&conn, &user.id),
        "body_weights": load_body_weights(&conn, &user.id),
    })))
}

fn csv_escape(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

async fn export_sessions_csv(State(db): State<AppState>, req_headers: HeaderMap) -> Result<Response, (StatusCode, Json<Value>)> {
    let conn = db.conn.lock().unwrap();
    let user = auth_user(&conn, &req_headers)?;
    let sessions = load_sessions(&conn, &user.id);
    let mut out = String::from("date,title,exercise,weight_kg,reps,duration_sec,rpe,rir,kind,done\n");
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
    headers.insert(header::CONTENT_TYPE, header::HeaderValue::from_static("text/csv; charset=utf-8"));
    Ok((headers, out).into_response())
}

async fn import_full_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.conn.lock().unwrap();
    let user = auth_user(&conn, &headers)?;
    let arr = |key: &str| -> Vec<Value> {
        v.get(key).and_then(|x| x.as_array()).cloned().unwrap_or_default()
    };
    let mut counts = json!({"exercises": 0, "sessions": 0, "activities": 0, "body_weights": 0});
    for item in arr("exercises") {
        if let Ok(ex) = serde_json::from_value::<Exercise>(item) {
            if upsert_exercise(&conn, &ex).is_ok() {
                counts["exercises"] = json!(counts["exercises"].as_u64().unwrap_or(0) + 1);
            }
        }
    }
    for item in arr("sessions") {
        if let Ok(s) = serde_json::from_value::<Session>(item) {
            if session_owner(&conn, &s.id).map(|o| o != user.id).unwrap_or(false) {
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
    let conn = db.conn.lock().unwrap();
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

async fn rings_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<DateQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let goals = RingGoals::default();
    let date = q.date.unwrap_or_else(|| chrono_today());
    let conn = db.conn.lock().unwrap();
    let user = auth_user(&conn, &headers)?;
    let activities = load_activities(&conn, &user.id);
    let day = activities
        .iter()
        .find(|d| d.date == date)
        .cloned()
        .unwrap_or(DayActivity { date: date.clone(), move_kcal: 0.0, exercise_min: 0.0, stand_hours: 0.0, steps: 0 });
    let rings = compute_rings(&day, goals);
    Ok(Json(json!({"date": date, "goals": goals, "day": day, "rings": rings, "streak": current_streak(&activities, goals)})))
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

async fn progress_handler(State(db): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let goals = RingGoals::default();
    let conn = db.conn.lock().unwrap();
    let user = auth_user(&conn, &headers)?;
    let activities = load_activities(&conn, &user.id);
    let sessions = load_sessions(&conn, &user.id);
    let mut total_prs = 0usize;
    for i in 0..sessions.len() {
        total_prs += detect_prs(&sessions[..i], &sessions[i]).len();
    }
    let today = chrono_today();
    let catalog = load_catalog(&conn);
    let body_weights = load_body_weights(&conn, &user.id);
    Ok(Json(json!({
        "trends": trend_comparison(&activities),
        "streak": current_streak(&activities, goals),
        "awards": evaluate_awards(&activities, goals, sessions.len() as u32, total_prs as u32),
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

async fn plates_handler(Json(p): Json<PlatesPayload>) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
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
    Json(json!({
        "epley_1rm_kg": fitness_core::epley_1rm(p.weight_kg, p.reps),
        "brzycki_1rm_kg": fitness_core::brzycki_1rm(p.weight_kg, p.reps),
    }))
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
    let conn = db.conn.lock().unwrap();
    let user = auth_user(&conn, &headers)?;
    for s in &sessions {
        if let Some(owner) = session_owner(&conn, &s.id) {
            if owner != user.id {
                return Err(err(StatusCode::FORBIDDEN, "session belongs to another profile"));
            }
        }
    }
    let mut ids = Vec::new();
    for s in &sessions {
        upsert_session(&conn, &user.id, s).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
        ids.push(s.id.clone());
    }
    Ok(Json(json!({"imported_sessions": sessions.len(), "session_ids": ids})))
}

async fn landmarks_handler() -> Json<Value> {
    Json(json!({"landmarks": fitness_core::all_landmarks()}))
}

fn static_response(body: &'static str, content_type: &str) -> Response {
    (axum::http::HeaderMap::from_iter([(header::CONTENT_TYPE, header::HeaderValue::from_static(match content_type {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        _ => "text/plain; charset=utf-8",
    }))]), body).into_response()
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

#[tokio::main]
async fn main() {
    let db_path = std::env::var("FITNESS_DB").unwrap_or_else(|_| "fitness.db".to_string());
    let conn = Connection::open(&db_path).expect("open db");
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS exercises (
            id TEXT PRIMARY KEY, name TEXT NOT NULL, primary_muscle TEXT NOT NULL,
            secondary_json TEXT NOT NULL DEFAULT '[]', equipment_json TEXT NOT NULL DEFAULT '{\"kind\":\"body_weight\"}',
            body_part TEXT NOT NULL DEFAULT '', category TEXT NOT NULL DEFAULT '',
            instructions_json TEXT NOT NULL DEFAULT '[]', custom INTEGER NOT NULL DEFAULT 0, media_ref TEXT);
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
            updated_at TEXT NOT NULL DEFAULT '', data TEXT NOT NULL, PRIMARY KEY(profile_id, doc_id));",
    )
    .expect("create schema");
    // Migrate DBs created before the media list existed.
    {
        let mut stmt = conn.prepare("PRAGMA table_info(exercises)").expect("pragma");
        let cols: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(1))
            .expect("pragma cols")
            .filter_map(|r| r.ok())
            .collect();
        if !cols.iter().any(|c| c == "media_json") {
            conn.execute("ALTER TABLE exercises ADD COLUMN media_json TEXT NOT NULL DEFAULT '[]'", [])
                .expect("add media_json");
        }
    }
    // v0.3 migrations: pre-account rows keep working under the legacy
    // profile 'local' until an authenticated user claims them
    // (POST /api/auth/claim-legacy). Nothing is dropped or rewritten.
    if !table_column_names(&conn, "sessions").iter().any(|c| c == "profile_id") {
        conn.execute("ALTER TABLE sessions ADD COLUMN profile_id TEXT NOT NULL DEFAULT 'local'", [])
            .expect("add sessions.profile_id");
    }
    let _ = conn.execute("CREATE INDEX IF NOT EXISTS idx_sessions_profile ON sessions(profile_id, date)", []);
    if !table_column_names(&conn, "body_weights").iter().any(|c| c == "profile_id") {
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
    if !table_column_names(&conn, "activities").iter().any(|c| c == "profile_id") {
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
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM exercises", [], |r| r.get(0)).unwrap_or(0);
    if count == 0 {
        for ex in seed_catalog() {
            let _ = upsert_exercise(&conn, &ex);
        }
    }
    let db: AppState = Arc::new(Db { conn: Mutex::new(conn) });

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
        .route("/api/catalog/import-opengym", post(import_catalog))
        .route("/api/plan/generate", post(generate_plan_handler))
        .route("/api/schedule/resolve", post(resolve_schedule))
        .route("/api/sessions", get(list_sessions).post(save_session))
        .route("/api/sessions/{id}", get(get_session).put(update_session).patch(patch_session).delete(delete_session))
        .route("/api/guided/start", post(guided_start))
        .route("/api/guided/routine", post(guided_routine))
        .route("/api/guided/complete", post(guided_complete))
        .route("/api/routines", get(list_routines))
        .route("/api/routines/{id}", get(get_routine))
        .route("/api/routines/{id}/session", post(routine_session_handler))
        .route("/api/body-weight", get(list_body_weight).post(save_body_weight))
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
        .route("/api/progress", get(progress_handler))
        .route("/api/landmarks", get(landmarks_handler))
        .route("/api/tools/plates", post(plates_handler))
        .route("/api/tools/one-rep-max", post(one_rm_tool_handler))
        .route("/api/tools/warmup", post(warmup_handler))
        .route("/api/import/strong-hevy", post(import_csv_handler))
        .with_state(db);

    let port = std::env::var("FITNESS_PORT").unwrap_or_else(|_| "8080".to_string());
    let addr = format!("0.0.0.0:{}", port);
    let listener = tokio::net::TcpListener::bind(&addr).await.expect("bind");
    println!("fitness server listening on http://{}", addr);
    axum::serve(listener, app).await.expect("serve");
    let _ = BTreeMap::<String, String>::new();
}
