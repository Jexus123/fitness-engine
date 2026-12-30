use axum::{
    extract::{Path, Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use fitness_core::{
    compute_rings, current_streak, detect_prs, evaluate_awards, generate_plan,
    import_opengym_json, parse_strong_hevy_csv, plate_calculator, search_catalog, seed_catalog,
    trend_comparison, warmup_sets, DayActivity, Equipment, Exercise, Experience, Goal, Muscle,
    PlanRequest, RingGoals, Schedule, Session,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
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

fn upsert_exercise(conn: &Connection, e: &Exercise) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO exercises (id,name,primary_muscle,secondary_json,equipment_json,body_part,category,instructions_json,custom,media_ref)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)
         ON CONFLICT(id) DO UPDATE SET name=excluded.name, primary_muscle=excluded.primary_muscle,
           secondary_json=excluded.secondary_json, equipment_json=excluded.equipment_json,
           body_part=excluded.body_part, category=excluded.category,
           instructions_json=excluded.instructions_json, custom=excluded.custom, media_ref=excluded.media_ref",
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
            e.media_ref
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
    })
}

const EX_COLS: &str = "id,name,primary_muscle,secondary_json,equipment_json,body_part,category,instructions_json,custom,media_ref";

fn load_catalog(conn: &Connection) -> Vec<Exercise> {
    let sql = format!("SELECT {} FROM exercises ORDER BY name", EX_COLS);
    let mut stmt = conn.prepare(&sql).expect("prepare catalog");
    let rows = stmt.query_map([], row_exercise).expect("query catalog");
    rows.filter_map(|r| r.ok()).collect()
}

fn load_sessions(conn: &Connection) -> Vec<Session> {
    let mut stmt = conn
        .prepare("SELECT data FROM sessions ORDER BY date, id")
        .expect("prepare sessions");
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .expect("query sessions");
    rows.filter_map(|r| r.ok())
        .filter_map(|s| serde_json::from_str(&s).ok())
        .collect()
}

fn load_activities(conn: &Connection) -> Vec<DayActivity> {
    let mut stmt = conn
        .prepare("SELECT date,move_kcal,exercise_min,stand_hours,steps FROM activities ORDER BY date")
        .expect("prepare activities");
    let rows = stmt
        .query_map([], |row| {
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

fn upsert_session(conn: &Connection, s: &Session) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO sessions (id,date,title,data) VALUES (?1,?2,?3,?4)
         ON CONFLICT(id) DO UPDATE SET date=excluded.date, title=excluded.title, data=excluded.data",
        params![s.id, s.date, s.title, serde_json::to_string(s).unwrap_or_default()],
    )?;
    Ok(())
}

async fn health(State(db): State<AppState>) -> Json<Value> {
    let conn = db.conn.lock().unwrap();
    let exercises: i64 = conn.query_row("SELECT COUNT(*) FROM exercises", [], |r| r.get(0)).unwrap_or(0);
    let sessions: i64 = conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0)).unwrap_or(0);
    Json(json!({"ok": true, "service": "fitness", "version": "0.1.0", "exercises": exercises, "sessions": sessions}))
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
    let items: Vec<Exercise> = found.into_iter().cloned().collect();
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
        Some(ex) => Ok(Json(json!(ex))),
        None => Err(err(StatusCode::NOT_FOUND, "exercise not found")),
    }
}

async fn create_exercise(
    State(db): State<AppState>,
    Json(mut ex): Json<Exercise>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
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
    Json(payload): Json<ImportCatalogPayload>,
) -> Json<Value> {
    let conn = db.conn.lock().unwrap();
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
    Json(json!({"imported": imported, "errors": errors}))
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
    Query(q): Query<LimitQuery>,
) -> Json<Value> {
    let conn = db.conn.lock().unwrap();
    let mut sessions = load_sessions(&conn);
    let limit = q.limit.unwrap_or(50).max(1) as usize;
    sessions.reverse();
    sessions.truncate(limit);
    Json(json!({"count": sessions.len(), "sessions": sessions}))
}

async fn save_session(
    State(db): State<AppState>,
    Json(session): Json<Session>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.conn.lock().unwrap();
    let prior: Vec<Session> = load_sessions(&conn)
        .into_iter()
        .filter(|s| s.id != session.id)
        .collect();
    let prs = detect_prs(&prior, &session);
    upsert_session(&conn, &session).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    Ok(Json(json!({"saved": session.id, "prs": prs})))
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
    Json(a): Json<ActivityPayload>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.conn.lock().unwrap();
    conn.execute(
        "INSERT INTO activities (date,move_kcal,exercise_min,stand_hours,steps) VALUES (?1,?2,?3,?4,?5)
         ON CONFLICT(date) DO UPDATE SET move_kcal=excluded.move_kcal, exercise_min=excluded.exercise_min,
           stand_hours=excluded.stand_hours, steps=excluded.steps",
        params![a.date, a.move_kcal, a.exercise_min, a.stand_hours, a.steps],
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
    Query(q): Query<DateQuery>,
) -> Json<Value> {
    let goals = RingGoals::default();
    let date = q.date.unwrap_or_else(|| chrono_today());
    let conn = db.conn.lock().unwrap();
    let activities = load_activities(&conn);
    let day = activities
        .iter()
        .find(|d| d.date == date)
        .cloned()
        .unwrap_or(DayActivity { date: date.clone(), move_kcal: 0.0, exercise_min: 0.0, stand_hours: 0.0, steps: 0 });
    let rings = compute_rings(&day, goals);
    Json(json!({"date": date, "goals": goals, "day": day, "rings": rings, "streak": current_streak(&activities, goals)}))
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

async fn progress_handler(State(db): State<AppState>) -> Json<Value> {
    let goals = RingGoals::default();
    let conn = db.conn.lock().unwrap();
    let activities = load_activities(&conn);
    let sessions = load_sessions(&conn);
    let mut total_prs = 0usize;
    for i in 0..sessions.len() {
        total_prs += detect_prs(&sessions[..i], &sessions[i]).len();
    }
    Json(json!({
        "trends": trend_comparison(&activities),
        "streak": current_streak(&activities, goals),
        "awards": evaluate_awards(&activities, goals, sessions.len() as u32, total_prs as u32),
        "total_workouts": sessions.len(),
        "total_prs": total_prs,
        "activities": activities,
    }))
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

async fn one_rm_handler(Json(p): Json<OneRmPayload>) -> Json<Value> {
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
    Json(p): Json<CsvPayload>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let sessions = parse_strong_hevy_csv(&p.csv).map_err(|e| err(StatusCode::BAD_REQUEST, &e))?;
    let conn = db.conn.lock().unwrap();
    let mut ids = Vec::new();
    for s in &sessions {
        upsert_session(&conn, s).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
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
            id TEXT PRIMARY KEY, date TEXT NOT NULL, title TEXT NOT NULL, data TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS activities (
            date TEXT PRIMARY KEY, move_kcal REAL NOT NULL DEFAULT 0, exercise_min REAL NOT NULL DEFAULT 0,
            stand_hours REAL NOT NULL DEFAULT 0, steps INTEGER NOT NULL DEFAULT 0);",
    )
    .expect("create schema");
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
        .route("/api/exercises", get(list_exercises).post(create_exercise))
        .route("/api/exercises/{id}", get(get_exercise))
        .route("/api/catalog/import-opengym", post(import_catalog))
        .route("/api/plan/generate", post(generate_plan_handler))
        .route("/api/schedule/resolve", post(resolve_schedule))
        .route("/api/sessions", get(list_sessions).post(save_session))
        .route("/api/activity", post(save_activity))
        .route("/api/rings", get(rings_handler))
        .route("/api/progress", get(progress_handler))
        .route("/api/landmarks", get(landmarks_handler))
        .route("/api/tools/plates", post(plates_handler))
        .route("/api/tools/one-rep-max", post(one_rm_handler))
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
