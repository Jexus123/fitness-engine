use axum::{
    extract::{Path, Query, State},
    http::{header, StatusCode},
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
    warmup_sets, year_heatmap, BodyWeightEntry, BodyWeightGoal, DayActivity, Equipment, Exercise,
    Experience, Goal, GuidedSession, MediaRef, Muscle, PlanRequest, ProgressionSystem, RingGoals,
    Schedule, Session, SyncDoc,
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

fn load_session_by_id(conn: &Connection, id: &str) -> Option<Session> {
    let data: Option<String> = match conn.query_row("SELECT data FROM sessions WHERE id=?1", params![id], |r| r.get(0)).optional() {
        Ok(v) => v,
        Err(_) => None,
    };
    let data = data?;
    serde_json::from_str(&data).ok()
}

fn load_body_weights(conn: &Connection) -> Vec<BodyWeightEntry> {
    let mut stmt = conn
        .prepare("SELECT date,weight_kg,note FROM body_weights ORDER BY date")
        .expect("prepare body_weights");
    let rows = stmt
        .query_map([], |row| {
            Ok(BodyWeightEntry {
                date: row.get(0)?,
                weight_kg: row.get(1)?,
                note: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
            })
        })
        .expect("query body_weights");
    rows.filter_map(|r| r.ok()).collect()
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
    let body_weights: i64 = conn.query_row("SELECT COUNT(*) FROM body_weights", [], |r| r.get(0)).unwrap_or(0);
    Json(json!({"ok": true, "service": "fitness", "version": "0.2.0", "exercises": exercises, "sessions": sessions, "body_weights": body_weights, "routines": starter_routines().len()}))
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


async fn get_session(
    State(db): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.conn.lock().unwrap();
    match load_session_by_id(&conn, &id) {
        Some(s) => Ok(Json(json!(s))),
        None => Err(err(StatusCode::NOT_FOUND, "session not found")),
    }
}

async fn update_session(
    State(db): State<AppState>,
    Path(id): Path<String>,
    Json(mut session): Json<Session>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    session.id = id.clone();
    let conn = db.conn.lock().unwrap();
    if load_session_by_id(&conn, &id).is_none() {
        return Err(err(StatusCode::NOT_FOUND, "session not found"));
    }
    let prior: Vec<Session> = load_sessions(&conn)
        .into_iter()
        .filter(|s| s.id != session.id)
        .collect();
    let prs = detect_prs(&prior, &session);
    upsert_session(&conn, &session).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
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
    Path(id): Path<String>,
    Json(patch): Json<PatchSessionPayload>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.conn.lock().unwrap();
    let mut session = load_session_by_id(&conn, &id)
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
    upsert_session(&conn, &session).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    Ok(Json(json!({"saved": session.id, "session": session})))
}

async fn delete_session(
    State(db): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let conn = db.conn.lock().unwrap();
    let n = conn
        .execute("DELETE FROM sessions WHERE id=?1", params![id])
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
    Json(session): Json<Session>,
) -> Json<Value> {
    let conn = db.conn.lock().unwrap();
    let history: Vec<Session> = load_sessions(&conn)
        .into_iter()
        .filter(|s| s.id != session.id)
        .collect();
    let mut guided = GuidedSession::new(session);
    guided.autofill_from_history(&history);
    Json(guided.snapshot())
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
    Json(p): Json<GuidedRoutinePayload>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let id = p.id.unwrap_or_else(|| format!("{}-day{}-{}", p.routine_id, p.day_index, p.date));
    let session = routine_session(&p.routine_id, p.day_index, &p.date, id)
        .ok_or_else(|| err(StatusCode::NOT_FOUND, "routine or day not found"))?;
    let conn = db.conn.lock().unwrap();
    let history: Vec<Session> = load_sessions(&conn)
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
    Json(entry): Json<BodyWeightEntry>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    if fitness_core::date_to_day_number(&entry.date).is_none() {
        return Err(err(StatusCode::BAD_REQUEST, "invalid date (expected YYYY-MM-DD)"));
    }
    let conn = db.conn.lock().unwrap();
    conn.execute(
        "INSERT INTO body_weights (date,weight_kg,note) VALUES (?1,?2,?3)
         ON CONFLICT(date) DO UPDATE SET weight_kg=excluded.weight_kg, note=excluded.note",
        params![entry.date, entry.weight_kg, entry.note],
    )
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    let entries = load_body_weights(&conn);
    Ok(Json(json!({"saved": entry.date, "stats": body_weight_stats(&entries), "entries": entries})))
}

#[derive(Deserialize)]
struct BodyWeightQuery {
    target_kg: Option<f64>,
    weekly_rate_kg: Option<f64>,
}

async fn list_body_weight(
    State(db): State<AppState>,
    Query(q): Query<BodyWeightQuery>,
) -> Json<Value> {
    let conn = db.conn.lock().unwrap();
    let entries = load_body_weights(&conn);
    let goal = match (q.target_kg, q.weekly_rate_kg) {
        (Some(t), Some(r)) => Some(BodyWeightGoal { target_kg: t, weekly_rate_kg: r }),
        _ => None,
    };
    Json(json!({
        "entries": entries,
        "stats": body_weight_stats(&entries),
        "goal": goal,
        "chart": body_weight_chart(&entries, goal),
    }))
}

// ---------- Progress depth ----------

async fn heatmap_handler(
    State(db): State<AppState>,
    Query(q): Query<DateQuery>,
) -> Json<Value> {
    let end = q.date.unwrap_or_else(|| chrono_today());
    let conn = db.conn.lock().unwrap();
    let cells = year_heatmap(&load_activities(&conn), &load_sessions(&conn), &end);
    Json(json!({"end_date": end, "cells": cells}))
}

async fn muscle_map_handler(
    State(db): State<AppState>,
    Query(q): Query<DateQuery>,
) -> Json<Value> {
    let date = q.date.unwrap_or_else(|| chrono_today());
    let conn = db.conn.lock().unwrap();
    let map = muscle_map(&load_sessions(&conn), &load_catalog(&conn), &date);
    Json(json!({"date": date, "muscle_map": map}))
}

async fn one_rm_all_handler(State(db): State<AppState>) -> Json<Value> {
    let conn = db.conn.lock().unwrap();
    Json(json!({"curves": all_one_rm_curves(&load_sessions(&conn))}))
}

async fn one_rm_handler(
    State(db): State<AppState>,
    Path(id): Path<String>,
) -> Json<Value> {
    let conn = db.conn.lock().unwrap();
    Json(json!({"exercise_id": id, "curve": one_rm_curve(&load_sessions(&conn), &id)}))
}

async fn structural_handler(State(db): State<AppState>) -> Json<Value> {
    let conn = db.conn.lock().unwrap();
    Json(json!({"rows": structural_balance(&load_sessions(&conn), &load_catalog(&conn))}))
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

async fn sync_merge(Json(p): Json<SyncMergePayload>) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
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

async fn sync_merge_field(Json(p): Json<SyncFieldMergePayload>) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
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

async fn pairing_handler(Json(p): Json<PairingPayload>) -> Json<Value> {
    Json(json!({"code": fitness_core::generate_pairing_code(&p.material, p.counter)}))
}

// ---------- Export / import ----------

async fn export_handler(State(db): State<AppState>) -> Json<Value> {
    let conn = db.conn.lock().unwrap();
    Json(json!({
        "version": "0.2.0",
        "exported_at": chrono_today(),
        "exercises": load_catalog(&conn),
        "sessions": load_sessions(&conn),
        "activities": load_activities(&conn),
        "body_weights": load_body_weights(&conn),
    }))
}

fn csv_escape(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

async fn export_sessions_csv(State(db): State<AppState>) -> Response {
    let conn = db.conn.lock().unwrap();
    let sessions = load_sessions(&conn);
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
    (headers, out).into_response()
}

async fn import_full_handler(
    State(db): State<AppState>,
    Json(v): Json<Value>,
) -> Json<Value> {
    let conn = db.conn.lock().unwrap();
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
            if upsert_session(&conn, &s).is_ok() {
                counts["sessions"] = json!(counts["sessions"].as_u64().unwrap_or(0) + 1);
            }
        }
    }
    for item in arr("activities") {
        if let Ok(a) = serde_json::from_value::<DayActivity>(item) {
            let _ = conn.execute(
                "INSERT INTO activities (date,move_kcal,exercise_min,stand_hours,steps) VALUES (?1,?2,?3,?4,?5)
                 ON CONFLICT(date) DO UPDATE SET move_kcal=excluded.move_kcal, exercise_min=excluded.exercise_min,
                   stand_hours=excluded.stand_hours, steps=excluded.steps",
                params![a.date, a.move_kcal, a.exercise_min, a.stand_hours, a.steps],
            );
            counts["activities"] = json!(counts["activities"].as_u64().unwrap_or(0) + 1);
        }
    }
    for item in arr("body_weights") {
        if let Ok(e) = serde_json::from_value::<BodyWeightEntry>(item) {
            let _ = conn.execute(
                "INSERT INTO body_weights (date,weight_kg,note) VALUES (?1,?2,?3)
                 ON CONFLICT(date) DO UPDATE SET weight_kg=excluded.weight_kg, note=excluded.note",
                params![e.date, e.weight_kg, e.note],
            );
            counts["body_weights"] = json!(counts["body_weights"].as_u64().unwrap_or(0) + 1);
        }
    }
    Json(json!({"imported": counts}))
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
    let today = chrono_today();
    let catalog = load_catalog(&conn);
    let body_weights = load_body_weights(&conn);
    Json(json!({
        "trends": trend_comparison(&activities),
        "streak": current_streak(&activities, goals),
        "awards": evaluate_awards(&activities, goals, sessions.len() as u32, total_prs as u32),
        "total_workouts": sessions.len(),
        "total_prs": total_prs,
        "activities": activities,
        "heatmap": year_heatmap(&load_activities(&conn), &sessions, &today),
        "muscle_map": muscle_map(&sessions, &catalog, &today),
        "structural_balance": structural_balance(&sessions, &catalog),
        "body_weight": {
            "entries": body_weights,
            "stats": body_weight_stats(&body_weights),
        },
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
            stand_hours REAL NOT NULL DEFAULT 0, steps INTEGER NOT NULL DEFAULT 0);
         CREATE TABLE IF NOT EXISTS body_weights (
            date TEXT PRIMARY KEY, weight_kg REAL NOT NULL, note TEXT NOT NULL DEFAULT '');",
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
