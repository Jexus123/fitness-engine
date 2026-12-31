use crate::common::{err, random_bytes, ApiError};
use crate::db::sessions::{load_session_by_id, load_sessions, session_owner, upsert_session};
use crate::db::AppState;
use crate::middleware::auth::auth_user;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use fitness_core::{detect_prs, routine_session, GuidedSession, Session};
use rusqlite::params;
use serde::Deserialize;
use serde_json::{json, Value};
use std::fmt::Write as _;

#[derive(Deserialize)]
pub(crate) struct LimitQuery {
    pub(crate) limit: Option<i64>,
}

pub(crate) async fn list_sessions(
    State(db): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<LimitQuery>,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let mut sessions = load_sessions(&conn, &user.id);
    let limit = q.limit.unwrap_or(50).max(1) as usize;
    sessions.reverse();
    sessions.truncate(limit);
    Ok(Json(json!({"count": sessions.len(), "sessions": sessions})))
}

pub(crate) async fn save_session(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(mut session): Json<Session>,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    if session.id.trim().is_empty() {
        // Session ids are generated server-side when the caller sends none.
        loop {
            let mut suffix = String::with_capacity(12);
            for b in random_bytes(6) {
                let _ = write!(suffix, "{b:02x}");
            }
            let candidate = format!("session-{suffix}");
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

pub(crate) async fn get_session(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    match load_session_by_id(&conn, &user.id, &id) {
        Some(s) => Ok(Json(json!(s))),
        None => Err(err(StatusCode::NOT_FOUND, "session not found")),
    }
}

pub(crate) async fn update_session(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(mut session): Json<Session>,
) -> Result<Json<Value>, ApiError> {
    session.id.clone_from(&id);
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
pub(crate) struct PatchSessionPayload {
    date: Option<String>,
    title: Option<String>,
    notes: Option<String>,
}

pub(crate) async fn patch_session(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(patch): Json<PatchSessionPayload>,
) -> Result<Json<Value>, ApiError> {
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
        session.title.clone_from(title);
    }
    if let Some(notes) = &patch.notes {
        session.notes.clone_from(notes);
    }
    upsert_session(&conn, &user.id, &session)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    Ok(Json(json!({"saved": session.id, "session": session})))
}

pub(crate) async fn delete_session(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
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

pub(crate) async fn guided_start(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(session): Json<Session>,
) -> Result<Json<Value>, ApiError> {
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
pub(crate) struct GuidedRoutinePayload {
    routine_id: String,
    #[serde(default)]
    day_index: usize,
    date: String,
    id: Option<String>,
}

pub(crate) async fn guided_routine(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(p): Json<GuidedRoutinePayload>,
) -> Result<Json<Value>, ApiError> {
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
pub(crate) struct GuidedCompletePayload {
    session: Session,
    index: usize,
    weight_kg: Option<f64>,
    reps: Option<u32>,
    rir: Option<f64>,
    #[serde(default)]
    skip: bool,
}

pub(crate) async fn guided_complete(Json(p): Json<GuidedCompletePayload>) -> Json<Value> {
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
