use crate::common::{err, ApiError};
use crate::db::sessions::load_body_weights;
use crate::db::AppState;
use crate::middleware::auth::auth_user;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use fitness_core::{
    body_weight_chart, body_weight_stats, routine_session, starter_routine, starter_routines,
    BodyWeightEntry, BodyWeightGoal,
};
use rusqlite::params;
use serde::Deserialize;
use serde_json::{json, Value};

pub(crate) async fn list_routines() -> Json<Value> {
    Json(json!({"routines": starter_routines()}))
}

pub(crate) async fn get_routine(Path(id): Path<String>) -> Result<Json<Value>, ApiError> {
    match starter_routine(&id) {
        Some(r) => Ok(Json(json!(r))),
        None => Err(err(StatusCode::NOT_FOUND, "routine not found")),
    }
}

#[derive(Deserialize)]
pub(crate) struct RoutineSessionPayload {
    #[serde(default)]
    pub(crate) day_index: usize,
    pub(crate) date: String,
    pub(crate) id: Option<String>,
}

pub(crate) async fn routine_session_handler(
    Path(id): Path<String>,
    Json(p): Json<RoutineSessionPayload>,
) -> Result<Json<Value>, ApiError> {
    let sid =
        p.id.unwrap_or_else(|| format!("{}-day{}-{}", id, p.day_index, p.date));
    match routine_session(&id, p.day_index, &p.date, sid) {
        Some(s) => Ok(Json(json!(s))),
        None => Err(err(StatusCode::NOT_FOUND, "routine or day not found")),
    }
}

// ---------- Body weight ----------

pub(crate) async fn save_body_weight(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(entry): Json<BodyWeightEntry>,
) -> Result<Json<Value>, ApiError> {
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
pub(crate) struct BodyWeightQuery {
    pub(crate) target_kg: Option<f64>,
    pub(crate) weekly_rate_kg: Option<f64>,
}

pub(crate) async fn list_body_weight(
    State(db): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<BodyWeightQuery>,
) -> Result<Json<Value>, ApiError> {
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
