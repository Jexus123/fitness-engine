use crate::common::{chrono_today, err, ApiError};
use crate::db::exercises::load_catalog_for;
use crate::db::sessions::{
    load_activities, load_body_weights, load_ring_goals, load_sessions, save_ring_goals,
};
use crate::db::AppState;
use crate::middleware::auth::auth_user;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use fitness_core::{
    all_one_rm_curves, body_weight_stats, compute_rings, current_streak_scheduled_as_of,
    detect_prs, evaluate_awards_scheduled, muscle_map, one_rm_curve, progression_advice,
    structural_balance, trend_comparison, year_heatmap, DayActivity, Muscle, ProgressionSystem,
    WeeklyRingGoals,
};
use rusqlite::params;
use serde::Deserialize;
use serde_json::{json, Value};

pub(crate) async fn heatmap_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<DateQuery>,
) -> Result<Json<Value>, ApiError> {
    let end = q.date.unwrap_or_else(chrono_today);
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let cells = year_heatmap(
        &load_activities(&conn, &user.id),
        &load_sessions(&conn, &user.id),
        &end,
    );
    Ok(Json(json!({"end_date": end, "cells": cells})))
}

pub(crate) async fn muscle_map_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<DateQuery>,
) -> Result<Json<Value>, ApiError> {
    let date = q.date.unwrap_or_else(chrono_today);
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let map = muscle_map(
        &load_sessions(&conn, &user.id),
        &load_catalog_for(&conn, Some(&user.id)),
        &date,
    );
    Ok(Json(json!({"date": date, "muscle_map": map})))
}

pub(crate) async fn one_rm_all_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(
        json!({"curves": all_one_rm_curves(&load_sessions(&conn, &user.id))}),
    ))
}

pub(crate) async fn one_rm_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(
        json!({"exercise_id": id, "curve": one_rm_curve(&load_sessions(&conn, &user.id), &id)}),
    ))
}

pub(crate) async fn structural_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(
        json!({"rows": structural_balance(&load_sessions(&conn, &user.id), &load_catalog_for(&conn, Some(&user.id)))}),
    ))
}

#[derive(Deserialize)]
pub(crate) struct ProgressionPayload {
    system: String,
    muscle: String,
    weight_kg: f64,
    #[serde(default)]
    performed: Vec<u32>,
    range: (u32, u32),
    #[serde(default)]
    sets: u32,
}

pub(crate) async fn progression_handler(
    Json(p): Json<ProgressionPayload>,
) -> Result<Json<Value>, ApiError> {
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
pub(crate) struct ActivityPayload {
    date: String,
    move_kcal: f64,
    exercise_min: f64,
    stand_hours: f64,
    steps: u32,
}

pub(crate) async fn save_activity(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(a): Json<ActivityPayload>,
) -> Result<Json<Value>, ApiError> {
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
pub(crate) struct DateQuery {
    pub(crate) date: Option<String>,
}

pub(crate) async fn get_ring_goals_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(json!({"goals": load_ring_goals(&conn, &user.id)})))
}

pub(crate) async fn put_ring_goals_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(goals): Json<WeeklyRingGoals>,
) -> Result<Json<Value>, ApiError> {
    goals
        .validate()
        .map_err(|e| err(StatusCode::BAD_REQUEST, &e))?;
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    save_ring_goals(&conn, &user.id, &goals)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    Ok(Json(json!({"goals": goals})))
}

pub(crate) async fn rings_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<DateQuery>,
) -> Result<Json<Value>, ApiError> {
    let date = q.date.unwrap_or_else(chrono_today);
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

pub(crate) async fn progress_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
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

pub(crate) async fn landmarks_handler() -> Json<Value> {
    Json(json!({"landmarks": fitness_core::all_landmarks()}))
}
