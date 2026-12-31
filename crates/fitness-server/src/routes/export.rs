use crate::common::{
    batch_item_count, check_batch_len, chrono_today, validate_json_limits, ApiError,
};
use crate::db::exercises::{insert_exercise_new, load_catalog_for};
use crate::db::health_repo::{
    apply_assessment_batch, apply_dose_batch, apply_goal_batch, apply_lab_batch,
    apply_medication_batch, apply_sample_batch, apply_sensor_batch, apply_sleep_batch,
    apply_workout_batch, load_assessments, load_goals, load_health_characteristics,
    load_health_samples, load_health_sleep, load_health_workouts, load_labs, load_medication_doses,
    load_medications, load_sensor_records,
};
use crate::db::sessions::{
    load_activities, load_body_weights, load_sessions, session_owner, upsert_session,
};
use crate::db::AppState;
use crate::middleware::auth::auth_user;
use axum::extract::State;
use axum::http::{header, HeaderMap};
use axum::response::{IntoResponse, Response};
use axum::Json;
use fitness_core::{
    validate_characteristics, BodyWeightEntry, DayActivity, Exercise, HealthCharacteristics,
    Session,
};
use rusqlite::params;
use serde_json::{json, Value};
use std::fmt::Write as _;

pub(crate) async fn export_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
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

pub(crate) fn csv_escape(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

pub(crate) async fn export_sessions_csv(
    State(db): State<AppState>,
    req_headers: HeaderMap,
) -> Result<Response, ApiError> {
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
                    let _ = writeln!(
                        out,
                        "{},{},{},{},{},{},{},{},{},{}",
                        csv_escape(&s.date),
                        csv_escape(&s.title),
                        csv_escape(&e.name),
                        f(set.weight_kg),
                        set.reps.map(|x| x.to_string()).unwrap_or_default(),
                        set.duration_sec.map(|x| x.to_string()).unwrap_or_default(),
                        f(set.rpe),
                        f(set.rir),
                        format!("{:?}", set.kind).to_lowercase(),
                        if set.done { "true" } else { "false" }
                    );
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

pub(crate) async fn import_full_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    validate_json_limits(&v)?;
    check_batch_len(batch_item_count(&v))?;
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
            if session_owner(&conn, &s.id).is_some_and(|o| o != user.id) {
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
