use crate::common::{err, ApiError};
use crate::db::sessions::{session_owner, upsert_session};
use crate::db::AppState;
use crate::middleware::auth::auth_user;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use fitness_core::{parse_strong_hevy_csv, plate_calculator, warmup_sets};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
pub(crate) struct PlatesPayload {
    target_kg: f64,
    bar_kg: f64,
}

pub(crate) async fn plates_handler(Json(p): Json<PlatesPayload>) -> Result<Json<Value>, ApiError> {
    match plate_calculator(p.target_kg, p.bar_kg) {
        Ok(plates) => Ok(Json(json!({"plates_per_side": plates}))),
        Err(e) => Err(err(StatusCode::BAD_REQUEST, &e)),
    }
}

#[derive(Deserialize)]
pub(crate) struct OneRmPayload {
    weight_kg: f64,
    reps: u32,
}

pub(crate) async fn one_rm_tool_handler(Json(p): Json<OneRmPayload>) -> Json<Value> {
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
pub(crate) struct WarmupPayload {
    weight_kg: f64,
}

pub(crate) async fn warmup_handler(Json(p): Json<WarmupPayload>) -> Json<Value> {
    Json(json!({"warmups": warmup_sets(p.weight_kg)}))
}

#[derive(Deserialize)]
pub(crate) struct CsvPayload {
    csv: String,
}

pub(crate) async fn import_csv_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(p): Json<CsvPayload>,
) -> Result<Json<Value>, ApiError> {
    let sessions = parse_strong_hevy_csv(&p.csv)?;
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
