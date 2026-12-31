//! XEN sensor adapter endpoints + agent MCP surface (v0.9).
//!
//! Two things live here:
//! 1. REST XEN adapter endpoints (`/api/xen/...`) that feed the v0.8
//!    `SensorRecord` / health-sample contracts through fitness-core's
//!    `xen_sensor` adapter, with capability detection from a HAL probe
//!    (env flags / device nodes on the Linux test server; real XEN HAL
//!    buses later).
//! 2. The Model Context Protocol endpoint (`POST /mcp`, JSON-RPC 2.0) so the
//!    on-device XEN agent can drive the whole engine end to end:
//!    catalogue/routines/plans, guided sessions, sessions/body-weight,
//!    health samples/sleep/workouts/characteristics, insights,
//!    assessments, medications/adherence, labs, goals, sensor records and
//!    export/import — every tool profile-scoped through the same session
//!    auth as REST, with read and write tools separated (and annotated
//!    readOnlyHint/destructiveHint for clients).

use crate::common::{chrono_today, err, ApiError};
use crate::db::health_repo::{apply_sample_batch, apply_sensor_batch};
use crate::db::AppState;
use crate::middleware::auth::auth_user;
use crate::routes::exercises::{
    create_exercise, generate_plan_handler, get_exercise, list_exercises, resolve_schedule,
    ExerciseQuery, PlanPayload, SchedulePayload,
};
use crate::routes::export::{export_handler, import_full_handler};
use crate::routes::health::{
    delete_health_sample, delete_health_sleep, delete_health_workout, get_health_characteristics,
    health_import_json_handler, health_stats_handler, health_summary_handler, health_types_handler,
    list_health_samples, list_health_sleep, list_health_workouts, post_health_samples,
    post_health_sleep, post_health_workouts, put_health_characteristics, HealthDateQuery,
    HealthSamplesQuery,
};
use crate::routes::insights::{
    delete_health_assessment, delete_health_dose, delete_health_goal, delete_health_lab,
    delete_health_medication, delete_health_sensor_record, health_insights_handler,
    health_zones_handler, list_health_assessments, list_health_doses, list_health_goals,
    list_health_labs, list_health_medications, list_health_sensor_records, medications_adherence,
    post_health_assessments, post_health_doses, post_health_goals, post_health_labs,
    post_health_medications, post_health_sensor_records, AdherenceQuery, InsightsQuery, ZonesQuery,
};
use crate::routes::progress::{
    get_ring_goals_handler, landmarks_handler, progress_handler, progression_handler,
    put_ring_goals_handler, rings_handler, save_activity, ActivityPayload, DateQuery,
    ProgressionPayload,
};
use crate::routes::routines::{
    get_routine, list_body_weight, list_routines, routine_session_handler, save_body_weight,
    BodyWeightQuery, RoutineSessionPayload,
};
use crate::routes::sessions::{
    delete_session, get_session, guided_complete, guided_routine, guided_start, list_sessions,
    patch_session, save_session, update_session, GuidedCompletePayload, GuidedRoutinePayload,
    LimitQuery, PatchSessionPayload,
};
use crate::routes::tools::{
    one_rm_tool_handler, plates_handler, warmup_handler, OneRmPayload, PlatesPayload, WarmupPayload,
};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use fitness_core::{
    capability_report, make_health_sample, make_sensor_record, BodyWeightEntry, Exercise,
    HealthCharacteristics, HealthKind, Session, WeeklyRingGoals, XenHalProbe, XenSampleRequest,
    XenSensorRequest,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path as FsPath;

pub mod tools;

fn xen_flag(env_name: &str, device_node: &str) -> bool {
    std::env::var(env_name).as_deref() == Ok("1") || FsPath::new(device_node).exists()
}

/// Build the HAL probe for this process. On a XEN device the driver layer
/// sets these from real buses; on the Linux test server they come from
/// `FITNESS_XEN`_* env flags or /dev/xen/* node presence, so capabilities
/// honestly report unavailable until a XEN HAL backs them.
pub fn xen_probe() -> XenHalProbe {
    let platform = std::env::var("FITNESS_XEN_PLATFORM").unwrap_or_else(|_| {
        if std::env::var("FITNESS_XEN").as_deref() == Ok("1") {
            "xen".to_string()
        } else {
            "linux-server".to_string()
        }
    });
    XenHalProbe {
        platform,
        device_model: std::env::var("FITNESS_XEN_DEVICE_MODEL")
            .unwrap_or_else(|_| "unknown".to_string()),
        ppg: xen_flag("FITNESS_XEN_PPG", "/dev/xen/ppg"),
        ecg: xen_flag("FITNESS_XEN_ECG", "/dev/xen/ecg"),
        spo2: xen_flag("FITNESS_XEN_SPO2", "/dev/xen/spo2"),
        respiratory: xen_flag("FITNESS_XEN_RESPIRATORY", "/dev/xen/respiratory"),
        camera: xen_flag("FITNESS_XEN_CAMERA", "/dev/xen/camera"),
        audiometer: xen_flag("FITNESS_XEN_AUDIOMETER", "/dev/xen/audiometer"),
        clinical: xen_flag("FITNESS_XEN_CLINICAL", "/dev/xen/clinical"),
        ble_hr: xen_flag("FITNESS_XEN_BLE_HR", "/dev/xen/ble-hr"),
        accelerometer: xen_flag("FITNESS_XEN_ACCELEROMETER", "/dev/xen/accelerometer"),
    }
}

// ---------- XEN adapter REST endpoints ----------

pub async fn xen_capabilities_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    {
        let conn = db.get();
        auth_user(&conn, &headers)?;
    }
    Ok(Json(json!(capability_report(&xen_probe()))))
}

#[derive(Deserialize)]
pub struct XenSensorCollectPayload {
    #[serde(default)]
    pub capability: Option<String>,
    #[serde(default)]
    pub record_kind: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    pub start_at: String,
    pub end_at: String,
    pub payload: Value,
    #[serde(default)]
    pub classification: Option<String>,
    #[serde(default)]
    pub external_id: Option<String>,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub id: String,
}

pub async fn xen_sensor_collect_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(p): Json<XenSensorCollectPayload>,
) -> Result<Json<Value>, ApiError> {
    let report = capability_report(&xen_probe());
    let capability = p
        .capability
        .clone()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| p.record_kind.clone())
        .unwrap_or_default();
    let req = XenSensorRequest {
        capability,
        provider: p.provider.clone().unwrap_or_else(|| "hal".to_string()),
        start_at: p.start_at,
        end_at: p.end_at,
        payload: p.payload,
        classification: p.classification,
        external_id: p.external_id,
        source: p.source,
        note: p.note,
        id: p.id,
    };
    let record = make_sensor_record(&report, req).map_err(|e| err(StatusCode::BAD_REQUEST, &e))?;
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let out = apply_sensor_batch(
        &conn,
        &user.id,
        &json!({"sensor_records": [serde_json::to_value(&record).unwrap_or(Value::Null)]}),
    );
    Ok(Json(json!({
        "accepted": out.accepted,
        "skipped_duplicates": out.skipped_duplicates,
        "rejected": out.rejected,
        "record": record,
        "provenance": record.provenance,
    })))
}

#[derive(Deserialize)]
pub struct XenSampleCollectPayload {
    #[serde(default)]
    pub capability: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    pub kind: String,
    pub start_at: String,
    #[serde(default)]
    pub end_at: Option<String>,
    pub value: f64,
    #[serde(default)]
    pub value2: Option<f64>,
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(default)]
    pub external_id: Option<String>,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub id: String,
}

pub async fn xen_health_sample_collect_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(p): Json<XenSampleCollectPayload>,
) -> Result<Json<Value>, ApiError> {
    let kind = HealthKind::from_canonical(&p.kind).ok_or_else(|| {
        err(
            StatusCode::BAD_REQUEST,
            "unknown kind (see /api/health/types)",
        )
    })?;
    let report = capability_report(&xen_probe());
    let req = XenSampleRequest {
        capability: p.capability.unwrap_or_default(),
        provider: p.provider.unwrap_or_else(|| "hal".to_string()),
        kind,
        start_at: p.start_at,
        end_at: p.end_at,
        value: p.value,
        value2: p.value2,
        unit: p.unit.unwrap_or_default(),
        external_id: p.external_id,
        source: p.source,
        note: p.note,
        id: p.id,
    };
    let sample = make_health_sample(&report, req).map_err(|e| err(StatusCode::BAD_REQUEST, &e))?;
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let out = apply_sample_batch(
        &conn,
        &user.id,
        &json!({"samples": [serde_json::to_value(&sample).unwrap_or(Value::Null)]}),
    );
    Ok(Json(json!({
        "accepted": out.accepted,
        "skipped_duplicates": out.skipped_duplicates,
        "rejected": out.rejected,
        "sample": sample,
    })))
}

// ---------- MCP: tool catalogue ----------

pub async fn mcp_info_handler() -> Json<Value> {
    Json(json!({
        "name": "fitness-engine",
        "title": "XEN Fitness Engine",
        "version": env!("CARGO_PKG_VERSION"),
        "transport": "streamable-http (POST JSON-RPC 2.0 to /mcp)",
        "auth": "same session Bearer token / fitness_session cookie as the REST API; every tool is profile-scoped",
        "methods": ["initialize", "ping", "tools/list", "tools/call"],
        "tools": tools::mcp_tools().len(),
        "xen_sensors": "GET /api/xen/capabilities, POST /api/xen/sensor-records/collect, POST /api/xen/health-samples/collect",
    }))
}

pub async fn mcp_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    // Auth enforced for every MCP method, same session tokens as REST.
    {
        let conn = db.get();
        auth_user(&conn, &headers)?;
    }
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let method = req
        .get("method")
        .and_then(|m| m.as_str())
        .unwrap_or("")
        .to_string();
    let params = req.get("params").cloned().unwrap_or(Value::Null);
    let ok = |result: Value| Json(json!({"jsonrpc": "2.0", "id": id, "result": result}));
    match method.as_str() {
        "initialize" => {
            let protocol = params
                .get("protocolVersion")
                .and_then(|v| v.as_str())
                .unwrap_or("2025-06-18")
                .to_string();
            Ok(ok(json!({
                "protocolVersion": protocol,
                "capabilities": {"tools": {"listChanged": false}},
                "serverInfo": {"name": "fitness-engine", "title": "XEN Fitness Engine", "version": env!("CARGO_PKG_VERSION")},
                "instructions": "Profile-scoped fitness/health engine for the on-device XEN agent. Use tools/list for the catalogue; read tools (readOnlyHint) never mutate stored data, write tools do. Xen sensor collection goes through fitness.xen_sensor_collect / fitness.xen_health_sample_collect so provenance stays honest.",
            })))
        }
        "notifications/initialized" | "notifications/cancelled" | "ping" => Ok(ok(json!({}))),
        "tools/list" => Ok(ok(json!({"tools": tools::mcp_tools()}))),
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match tools::mcp_call(&db, &headers, &name, &args).await {
                Ok(v) => Ok(ok(json!({
                    "content": [{"type": "text", "text": serde_json::to_string(&v).unwrap_or_default()}],
                    "structuredContent": v,
                    "isError": false,
                }))),
                Err(e) => Ok(ok(json!({
                    "content": [{"type": "text", "text": e}],
                    "isError": true,
                }))),
            }
        }
        other => Ok(Json(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {"code": -32601, "message": format!("method not found: {}", other)},
        }))),
    }
}
