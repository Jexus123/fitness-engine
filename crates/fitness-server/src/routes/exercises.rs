use crate::common::{err, random_bytes, ApiError};
use crate::db::exercises::{
    exercise_owner, insert_exercise_new, load_catalog, load_catalog_for, row_exercise,
    sanitise_exercise_slug, update_own_exercise, with_media_base_url, EX_COLS,
};
use crate::db::AppState;
use crate::middleware::auth::auth_user;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use fitness_core::{
    generate_plan, import_opengym_json, search_catalog, Equipment, Exercise, Experience, Goal,
    Muscle, PlanRequest, Schedule,
};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::fmt::Write as _;

#[derive(Deserialize)]
pub(crate) struct ExerciseQuery {
    pub(crate) q: Option<String>,
    pub(crate) muscle: Option<String>,
    pub(crate) equipment: Option<String>,
}

pub(crate) async fn list_exercises(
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
        .map(|e| with_media_base_url(e.clone(), &db.config.media_base_url))
        .collect();
    Json(json!({"count": items.len(), "exercises": items}))
}

pub(crate) async fn get_exercise(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let caller = auth_user(&conn, &headers).ok().map(|u| u.id);
    if let Some(owner) = exercise_owner(&conn, &id) {
        if !owner.is_empty() && caller.as_deref() != Some(owner.as_str()) {
            return Err(err(StatusCode::NOT_FOUND, "exercise not found"));
        }
    }
    let sql = format!("SELECT {EX_COLS} FROM exercises WHERE id=?1");
    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    let found = stmt
        .query_row(params![id], row_exercise)
        .optional()
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    match found {
        Some(ex) => Ok(Json(json!(with_media_base_url(
            ex,
            &db.config.media_base_url
        )))),
        None => Err(err(StatusCode::NOT_FOUND, "exercise not found")),
    }
}

pub(crate) async fn create_exercise(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(mut ex): Json<Exercise>,
) -> Result<Json<Value>, ApiError> {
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
        let mut suffix = String::with_capacity(8);
        for b in random_bytes(4) {
            let _ = write!(suffix, "{b:02x}");
        }
        let id = format!("{slug}-{suffix}");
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
pub(crate) struct ImportCatalogPayload {
    exercises: Vec<Value>,
}

pub(crate) async fn import_catalog(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<ImportCatalogPayload>,
) -> Result<Json<Value>, ApiError> {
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
            Err(e) => errors.push(e.to_string()),
        }
    }
    Ok(Json(
        json!({"imported": imported, "skipped": skipped, "errors": errors}),
    ))
}

#[derive(Deserialize)]
pub(crate) struct PlanPayload {
    pub(crate) goal: String,
    pub(crate) days_per_week: u8,
    pub(crate) session_minutes: u32,
    pub(crate) equipment: Vec<String>,
    pub(crate) experience: String,
}

pub(crate) async fn generate_plan_handler(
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
pub(crate) struct SchedulePayload {
    schedule: Schedule,
    date: String,
    rotation_index: usize,
}

pub(crate) async fn resolve_schedule(Json(p): Json<SchedulePayload>) -> Json<Value> {
    Json(json!({"date": p.date, "resolved": p.schedule.resolve(&p.date, p.rotation_index)}))
}
