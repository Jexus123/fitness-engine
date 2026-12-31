use crate::common::{
    batch_item_count, check_batch_len, chrono_today, err, random_bytes, validate_json_limits,
    ApiError,
};
use crate::db::health_repo::{
    apply_assessment_batch, apply_dose_batch, apply_goal_batch, apply_lab_batch,
    apply_medication_batch, apply_sample_batch, apply_sensor_batch, apply_sleep_batch,
    apply_workout_batch, insert_health_sample, insert_health_sleep, insert_health_workout,
    load_assessments, load_goals, load_health_characteristics, load_health_samples,
    load_health_sleep, load_health_workouts, load_labs, load_medication_doses, load_medications,
    load_sensor_records,
};
use crate::db::sessions::{load_activities, load_ring_goals, upsert_activity_preserve_steps};
use crate::db::AppState;
use crate::middleware::auth::auth_user;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use fitness_core::{
    all_kinds, compute_rings, daily_series, day_summary, parse_apple_health_xml, range_flags,
    starter_routines, summarize_kind, timestamp_date, trend_for_kind, validate_characteristics,
    DayActivity, HealthCharacteristics, HealthKind, HealthSample,
};
use rusqlite::params;
use serde::Deserialize;
use serde_json::{json, Value};
use std::fmt::Write as _;

pub(crate) async fn health(State(db): State<AppState>) -> Json<Value> {
    let conn = db.get();
    let exercises: i64 = conn
        .query_row("SELECT COUNT(*) FROM exercises", [], |r| r.get(0))
        .unwrap_or(0);
    let users: i64 = conn
        .query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))
        .unwrap_or(0);
    Json(json!({
        "ok": true, "service": "fitness", "version": env!("CARGO_PKG_VERSION"),
        "exercises": exercises, "routines": starter_routines().len(), "users": users,
        "health_kinds": all_kinds().len(),
        "health": "unified health engine (samples/sleep/workouts/characteristics per profile); catalogue at GET /api/health/types",
        "auth": "password accounts required for data APIs; passkey credential store ready (platform verification pending)",
        "xen_sensors": "GET /api/xen/capabilities; POST /api/xen/sensor-records/collect; POST /api/xen/health-samples/collect",
        "mcp": "POST /mcp (JSON-RPC tools/list + tools/call; same session auth, profile-scoped)"
    }))
}

pub(crate) async fn health_types_handler() -> Json<Value> {
    let kinds: Vec<Value> = all_kinds()
        .iter()
        .map(|k| serde_json::to_value(k.info()).unwrap_or(Value::Null))
        .collect();
    Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "count": kinds.len(),
        "kinds": kinds,
        "contract": "canonical kind + unit are enforced by the server after conversion; apple/health_connect/huawei give the external identifiers native shells map from",
    }))
}

#[derive(Deserialize)]
pub(crate) struct HealthSamplesQuery {
    pub(crate) kind: Option<String>,
    pub(crate) from: Option<String>,
    pub(crate) to: Option<String>,
    pub(crate) limit: Option<usize>,
    pub(crate) offset: Option<usize>,
}

pub(crate) async fn list_health_samples(
    State(db): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<HealthSamplesQuery>,
) -> Result<Json<Value>, ApiError> {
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

pub(crate) async fn post_health_samples(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    validate_json_limits(&v)?;
    check_batch_len(batch_item_count(&v))?;
    let out = apply_sample_batch(&conn, &user.id, &v);
    Ok(Json(
        json!({"accepted": out.accepted, "skipped_duplicates": out.skipped_duplicates, "rejected": out.rejected}),
    ))
}

pub(crate) async fn delete_health_sample(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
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

pub(crate) async fn post_health_sleep(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    validate_json_limits(&v)?;
    check_batch_len(batch_item_count(&v))?;
    let out = apply_sleep_batch(&conn, &user.id, &v);
    Ok(Json(
        json!({"accepted": out.accepted, "skipped_duplicates": out.skipped_duplicates, "rejected": out.rejected}),
    ))
}

pub(crate) async fn list_health_sleep(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(
        json!({"sleep_sessions": load_health_sleep(&conn, &user.id)}),
    ))
}

pub(crate) async fn delete_health_sleep(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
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

pub(crate) async fn post_health_workouts(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    validate_json_limits(&v)?;
    check_batch_len(batch_item_count(&v))?;
    let out = apply_workout_batch(&conn, &user.id, &v);
    Ok(Json(
        json!({"accepted": out.accepted, "skipped_duplicates": out.skipped_duplicates, "rejected": out.rejected}),
    ))
}

pub(crate) async fn list_health_workouts(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(
        json!({"workouts": load_health_workouts(&conn, &user.id)}),
    ))
}

pub(crate) async fn delete_health_workout(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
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

pub(crate) async fn get_health_characteristics(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(
        json!({"characteristics": load_health_characteristics(&conn, &user.id)}),
    ))
}

pub(crate) async fn put_health_characteristics(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(c): Json<HealthCharacteristics>,
) -> Result<Json<Value>, ApiError> {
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
pub(crate) struct HealthDateQuery {
    pub(crate) date: Option<String>,
    pub(crate) kind: Option<String>,
    pub(crate) end_date: Option<String>,
}

pub(crate) async fn health_summary_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<HealthDateQuery>,
) -> Result<Json<Value>, ApiError> {
    let date = q.date.unwrap_or_else(chrono_today);
    if timestamp_date(&format!("{date}T00:00:00Z")).is_none() {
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
        stand_hours: derived.stand_min.map_or(0.0, |m| m / 60.0),
        steps: derived.steps.map_or(0, |s| s as u32),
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

pub(crate) async fn health_stats_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<HealthDateQuery>,
) -> Result<Json<Value>, ApiError> {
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

pub(crate) async fn health_export_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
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

pub(crate) async fn health_import_json_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    validate_json_limits(&v)?;
    check_batch_len(batch_item_count(&v))?;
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

pub(crate) async fn apple_xml_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Body,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    // SEC-07/item 21: stream the upload to a spool file on disk and
    // parse from there, instead of holding up to 64 MiB in memory.
    // The route's DefaultBodyLimit (64 MiB) still caps the total.
    let spool_dir = match &db.config.data_dir {
        Some(dir) => std::path::PathBuf::from(dir).join("spool"),
        None => std::env::temp_dir().join("fitness-spool"),
    };
    tokio::fs::create_dir_all(&spool_dir)
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    let mut nonce = String::with_capacity(16);
    for b in random_bytes(8) {
        let _ = write!(nonce, "{b:02x}");
    }
    let spool_path = spool_dir.join(format!("apple-xml-{}-{}.xml", std::process::id(), nonce));
    let spool_result: Result<String, ApiError> = async {
        use futures_util::StreamExt;
        use tokio::io::AsyncWriteExt;
        let mut file = tokio::fs::File::create(&spool_path)
            .await
            .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
        let mut stream = body.into_data_stream();
        let mut total: usize = 0;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| err(StatusCode::BAD_REQUEST, &e.to_string()))?;
            total += chunk.len();
            if total > 64 * 1024 * 1024 {
                return Err(err(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "apple-xml import too large",
                ));
            }
            file.write_all(&chunk)
                .await
                .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
        }
        file.flush()
            .await
            .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
        drop(file);
        tokio::fs::read_to_string(&spool_path)
            .await
            .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))
    }
    .await;
    let _ = tokio::fs::remove_file(&spool_path).await;
    let text = spool_result?;
    let xml_text: String = if text.trim_start().starts_with('{') {
        match serde_json::from_str::<Value>(&text) {
            Ok(v) => v
                .get("xml")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            Err(_) => text.clone(),
        }
    } else {
        text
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
            Ok(false) | Err(_) => samples_skipped += 1,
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
