//! XEN sensor adapter endpoints + agent MCP surface (v0.9).
//!
//! Two things live here:
//! 1. REST XEN adapter endpoints (`/api/xen/...`) that feed the v0.8
//!    SensorRecord / health-sample contracts through fitness-core's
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

use super::*;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use fitness_core::{
    capability_report, make_health_sample, make_sensor_record, HealthKind, XenHalProbe,
    XenSampleRequest, XenSensorRequest,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path as FsPath;

// ---------- XEN HAL probe (capability detection) ----------

fn xen_flag(env_name: &str, device_node: &str) -> bool {
    std::env::var(env_name).as_deref() == Ok("1") || FsPath::new(device_node).exists()
}

/// Build the HAL probe for this process. On a XEN device the driver layer
/// sets these from real buses; on the Linux test server they come from
/// FITNESS_XEN_* env flags or /dev/xen/* node presence, so capabilities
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
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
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
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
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
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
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

fn tool(name: &str, description: &str, schema: Value, read_only: bool, destructive: bool) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": schema,
        "annotations": {
            "readOnlyHint": read_only,
            "destructiveHint": destructive,
            "idempotentHint": !destructive,
        },
    })
}

fn obj(props: Value) -> Value {
    json!({"type": "object", "properties": props, "additionalProperties": true})
}

fn any_obj() -> Value {
    json!({"type": "object", "additionalProperties": true})
}

pub fn mcp_tools() -> Vec<Value> {
    let id_prop = json!({"id": {"type": "string"}});
    let batch = |singular: &str, plural: &str, item_desc: &str| {
        obj(json!({
            plural: {"type": "array", "items": {"type": "object"}, "description": item_desc},
            singular: {"type": "object", "description": item_desc},
        }))
    };
    vec![
        // ---- read tools ----
        tool("fitness.catalog_list", "List/search the exercise catalogue. Optional q (name search), muscle, equipment filters.",
            obj(json!({"q": {"type": "string"}, "muscle": {"type": "string"}, "equipment": {"type": "string"}})), true, false),
        tool("fitness.catalog_get", "Get one catalogue exercise by id.", obj(id_prop.clone()), true, false),
        tool("fitness.routines_list", "List starter routines (Push/Pull/Legs, Upper/Lower, Full Body, 5x5).", obj(json!({})), true, false),
        tool("fitness.routine_get", "Get one starter routine by id.", obj(id_prop.clone()), true, false),
        tool("fitness.routine_session", "Build the workout session for one routine day (does not save it). Args: id (routine_id), day_index, date, optional session id.",
            obj(json!({"id": {"type": "string"}, "routine_id": {"type": "string"}, "day_index": {"type": "integer"}, "date": {"type": "string"}, "session_id": {"type": "string"}})), true, false),
        tool("fitness.plan_generate", "Generate a weekly plan from goal, days_per_week, session_minutes, equipment list, experience. Computed, not saved.",
            obj(json!({"goal": {"type": "string"}, "days_per_week": {"type": "integer"}, "session_minutes": {"type": "integer"}, "equipment": {"type": "array", "items": {"type": "string"}}, "experience": {"type": "string"}})), true, false),
        tool("fitness.schedule_resolve", "Resolve which session of a schedule falls on a date. Args: schedule object, date, rotation_index.",
            any_obj(), true, false),
        tool("fitness.sessions_list", "List the caller's saved workout sessions, newest first. Optional limit.", obj(json!({"limit": {"type": "integer"}})), true, false),
        tool("fitness.session_get", "Get one saved session by id (404 if it belongs to another profile).", obj(id_prop.clone()), true, false),
        tool("fitness.guided_start", "Start a guided session from a session object: autofills weights/reps from the caller's history and returns the guided snapshot. Does not save.",
            obj(json!({"session": {"type": "object"}})), true, false),
        tool("fitness.guided_routine", "Start a guided session from a starter routine day with history autofill. Args: routine_id, day_index, date, optional id. Does not save.",
            obj(json!({"routine_id": {"type": "string"}, "day_index": {"type": "integer"}, "date": {"type": "string"}, "id": {"type": "string"}})), true, false),
        tool("fitness.body_weight_list", "List body-weight entries with stats and optional goal pacing (target_kg + weekly_rate_kg).",
            obj(json!({"target_kg": {"type": "number"}, "weekly_rate_kg": {"type": "number"}})), true, false),
        tool("fitness.progress_summary", "Progress roll-up: rings trends, streak, awards, heatmap, muscle map, structural balance, 1RM data, body-weight stats.", obj(json!({})), true, false),
        tool("fitness.rings", "Activity rings for a date (default today).", obj(json!({"date": {"type": "string"}})), true, false),
        tool("fitness.ring_goals_get", "Get the caller's per-user ring goals: base {move_kcal, exercise_min, stand_hours} plus optional by_weekday overrides (1=Mon..7=Sun).", obj(json!({})), true, false),
        tool("fitness.health_zones", "Heart-rate zones: HRmax estimated by Tanaka (default) or HUNT formula from age (stored date of birth, or age arg), never 220-age; optional hr_max override wins; resting HR from the stored baseline; Karvonen bands on heart-rate reserve. Optional workout_id adds that workout's time-in-zone from stored HR samples. Args: age?, hr_max?, formula tanaka|hunt?, workout_id?, date?.",
            obj(json!({"age": {"type": "number"}, "hr_max": {"type": "number"}, "formula": {"type": "string"}, "workout_id": {"type": "string"}, "date": {"type": "string"}})), true, false),
        tool("fitness.landmarks", "Volume landmarks (MEV/MAV/MRV) reference data.", obj(json!({})), true, false),
        tool("fitness.progression_advice", "Named progression advice (linear/greyskull/double/triple/time). Args: system, muscle, weight_kg, performed reps, range [lo,hi], sets.",
            obj(json!({"system": {"type": "string"}, "muscle": {"type": "string"}, "weight_kg": {"type": "number"}, "performed": {"type": "array", "items": {"type": "integer"}}, "range": {"type": "array"}, "sets": {"type": "integer"}})), true, false),
        tool("fitness.tools_plates", "Plate calculator. Args: target_kg, bar_kg.", obj(json!({"target_kg": {"type": "number"}, "bar_kg": {"type": "number"}})), true, false),
        tool("fitness.tools_one_rep_max", "Estimate 1RM (Epley + Brzycki). Args: weight_kg, reps.", obj(json!({"weight_kg": {"type": "number"}, "reps": {"type": "integer"}})), true, false),
        tool("fitness.tools_warmup", "Warm-up ramp sets for a working weight. Args: weight_kg.", obj(json!({"weight_kg": {"type": "number"}})), true, false),
        tool("fitness.health_types", "Canonical health kind catalogue (83 kinds with units, ranges and Apple/Health Connect/Huawei identifiers).", obj(json!({})), true, false),
        tool("fitness.health_samples_list", "List stored health samples for the caller. Optional kind, from, to, limit, offset.",
            obj(json!({"kind": {"type": "string"}, "from": {"type": "string"}, "to": {"type": "string"}, "limit": {"type": "integer"}, "offset": {"type": "integer"}})), true, false),
        tool("fitness.health_sleep_list", "List stored sleep sessions for the caller.", obj(json!({})), true, false),
        tool("fitness.health_workouts_list", "List stored health workouts for the caller.", obj(json!({})), true, false),
        tool("fitness.health_characteristics_get", "Get the caller's stored health characteristics (date of birth, biological sex, blood type, wheelchair use, activity move mode).", obj(json!({})), true, false),
        tool("fitness.health_summary", "One-day health summary: derived totals from samples, logged ring day, rings, latest vitals, last sleep, reference-range flags. Optional date.",
            obj(json!({"date": {"type": "string"}})), true, false),
        tool("fitness.health_stats", "Per-kind summary + daily series + 90-vs-365-day trend + flags. Args: kind (required), optional end_date.",
            obj(json!({"kind": {"type": "string"}, "end_date": {"type": "string"}})), true, false),
        tool("fitness.health_insights", "Full v0.8 insights report: sleep scores/consistency, baselines, readiness, training load, BP protocol, glucose TIR, mobility, coverage, correlations, longevity, cycle, adherence, labs, goals, sensor provenance counts. Optional date.",
            obj(json!({"date": {"type": "string"}})), true, false),
        tool("fitness.health_assessments_list", "List GAD-7/PHQ-9 screening assessments for the caller.", obj(json!({})), true, false),
        tool("fitness.medications_list", "List medications for the caller.", obj(json!({})), true, false),
        tool("fitness.medication_adherence", "Medication adherence over the last N days (default 30).", obj(json!({"days": {"type": "integer"}})), true, false),
        tool("fitness.medication_doses_list", "List medication dose events for the caller.", obj(json!({})), true, false),
        tool("fitness.labs_list", "List manual lab results for the caller (with reference-range flags).", obj(json!({})), true, false),
        tool("fitness.sensor_records_list", "List sensor-contract records for the caller with kinds/provenances. Synthetic entries are test payloads, never measured readings.", obj(json!({})), true, false),
        tool("fitness.goals_list", "List per-kind health goals for the caller.", obj(json!({})), true, false),
        tool("fitness.xen_capabilities", "XEN HAL capability report for this device: which sensor buses probed available, which providers exist, and honest live-capture status.", obj(json!({})), true, false),
        tool("fitness.export_profile", "Full profile export (catalogue, sessions, activities, body weights and every health domain) as JSON — the same payload import_full accepts.", obj(json!({})), true, false),
        // ---- write tools ----
        tool("fitness.catalog_create", "Create/update a custom catalogue exercise. Args: exercise object (or fields at top level).",
            obj(json!({"exercise": {"type": "object"}})), false, false),
        tool("fitness.session_save", "Save a workout session (create or update by id; refuses another profile's session). Args: session object.",
            obj(json!({"session": {"type": "object"}})), false, false),
        tool("fitness.session_update", "Replace a saved session by id with a full session object. Args: id, session.",
            obj(json!({"id": {"type": "string"}, "session": {"type": "object"}})), false, false),
        tool("fitness.session_patch", "Patch a saved session: optional date (move), title, notes. Args: id, date?, title?, notes?.",
            obj(json!({"id": {"type": "string"}, "date": {"type": "string"}, "title": {"type": "string"}, "notes": {"type": "string"}})), false, false),
        tool("fitness.session_delete", "Delete a saved session by id.", obj(id_prop.clone()), false, true),
        tool("fitness.guided_complete", "Advance a guided session: complete current exercise (weight_kg, reps, rir) or skip=true. Args: session, index, weight_kg?, reps?, rir?, skip?. Returns the new snapshot; save it with session_save when finished.",
            obj(json!({"session": {"type": "object"}, "index": {"type": "integer"}, "weight_kg": {"type": "number"}, "reps": {"type": "integer"}, "rir": {"type": "number"}, "skip": {"type": "boolean"}})), false, false),
        tool("fitness.body_weight_save", "Save one body-weight entry. Args: date (YYYY-MM-DD), weight_kg, note?.",
            obj(json!({"date": {"type": "string"}, "weight_kg": {"type": "number"}, "note": {"type": "string"}})), false, false),
        tool("fitness.activity_save", "Save one logged ring day. Args: date, move_kcal, exercise_min, stand_hours, steps.",
            obj(json!({"date": {"type": "string"}, "move_kcal": {"type": "number"}, "exercise_min": {"type": "number"}, "stand_hours": {"type": "number"}, "steps": {"type": "integer"}})), false, false),
        tool("fitness.ring_goals_put", "Set the caller's per-user ring goals. Args: goals object {base: {move_kcal, exercise_min, stand_hours}, by_weekday?: {\"1\": {move_kcal, exercise_min, stand_hours}, ...}} with weekday keys 1=Mon..7=Sun.",
            obj(json!({"goals": {"type": "object"}})), false, false),
        tool("fitness.health_samples_post", "Post health samples (batch, validated + deduped). Args: samples array, or one sample object, or sample object under 'sample'.",
            batch("sample", "samples", "HealthSample: kind (canonical, see health_types), start_at ISO, value, optional end_at/value2/unit/source/external_id/note/id"), false, false),
        tool("fitness.health_sample_delete", "Delete one health sample by id.", obj(id_prop.clone()), false, true),
        tool("fitness.health_sleep_post", "Post sleep sessions (batch, validated + deduped). Args: sleep_sessions array or one session object.",
            batch("sleep_session", "sleep_sessions", "SleepSession: start_at, end_at, stages [{stage, start_at, end_at}], optional is_nap/source/external_id/note/id"), false, false),
        tool("fitness.health_sleep_delete", "Delete one sleep session by id.", obj(id_prop.clone()), false, true),
        tool("fitness.health_workouts_post", "Post health workouts (batch, validated + deduped). Args: health_workouts array or one workout object.",
            batch("workout", "health_workouts", "HealthWorkout: activity_type, start_at, end_at, optional energy_kcal/distance_m/avg_heart_rate_bpm/max_heart_rate_bpm/source/external_id/note/id"), false, false),
        tool("fitness.health_workout_delete", "Delete one health workout by id.", obj(id_prop.clone()), false, true),
        tool("fitness.health_characteristics_put", "Set the caller's health characteristics. Args: characteristics object (or fields at top level).",
            obj(json!({"characteristics": {"type": "object"}})), false, false),
        tool("fitness.health_assessment_create", "Create GAD-7/PHQ-9 screening assessments (server recomputes total/band). Args: assessments array or one assessment.",
            batch("assessment", "assessments", "MentalAssessment: kind gad7|phq9, taken_at ISO, answers [0-3...], optional source/note/id"), false, false),
        tool("fitness.health_assessment_delete", "Delete one assessment by id.", obj(id_prop.clone()), false, true),
        tool("fitness.medication_create", "Create medications. Args: medications array or one medication.",
            batch("medication", "medications", "Medication: name, dose_text, schedule [HH:MM...], optional source/note/id"), false, false),
        tool("fitness.medication_delete", "Delete one medication by id.", obj(id_prop.clone()), false, true),
        tool("fitness.medication_dose_create", "Record medication dose events. Args: medication_doses array or one dose.",
            batch("dose", "medication_doses", "MedicationDose: medication name/id ref per schema, taken_at ISO, status taken|missed|skipped, optional note/id"), false, false),
        tool("fitness.medication_dose_delete", "Delete one dose event by id.", obj(id_prop.clone()), false, true),
        tool("fitness.lab_create", "Create manual lab results (flagged only against supplied reference ranges). Args: labs array or one lab.",
            batch("lab", "labs", "LabResult: name, taken_at ISO, value, unit, optional reference_low/reference_high/note/id"), false, false),
        tool("fitness.lab_delete", "Delete one lab result by id.", obj(id_prop.clone()), false, true),
        tool("fitness.sensor_record_create", "Store sensor-contract records verbatim with provenance (measured_device is only honest from real devices; synthetic_test_payload for tests). Args: sensor_records array or one record.",
            batch("sensor_record", "sensor_records", "SensorRecord: record_kind (ecg_waveform|audiogram|clinical_record|continuous_spo2|continuous_respiratory_rate|ppg_derived|camera_movement_test|live_hr_stream), start_at, end_at, provenance, payload, optional classification/external_id/source/note/id"), false, false),
        tool("fitness.sensor_record_delete", "Delete one sensor record by id.", obj(id_prop.clone()), false, true),
        tool("fitness.goal_create", "Create per-kind health goals/alerts. Args: goals array or one goal.",
            batch("goal", "goals", "HealthGoal: kind (canonical), direction, target, optional unit/days/alert deviation/note/id"), false, false),
        tool("fitness.goal_delete", "Delete one goal by id.", obj(id_prop.clone()), false, true),
        tool("fitness.xen_sensor_collect", "Collect one sensor record through the XEN adapter. Args: capability (e.g. ecg) or record_kind, provider hal|synthetic_test|imported, start_at, end_at, payload, optional classification/external_id/source/note/id. HAL is refused when the capability is unavailable on this device.",
            obj(json!({"capability": {"type": "string"}, "record_kind": {"type": "string"}, "provider": {"type": "string"}, "start_at": {"type": "string"}, "end_at": {"type": "string"}, "payload": {"type": "object"}, "classification": {"type": "string"}, "external_id": {"type": "string"}, "source": {"type": "string"}, "note": {"type": "string"}, "id": {"type": "string"}})), false, false),
        tool("fitness.xen_health_sample_collect", "Collect one typed health sample through the XEN adapter. Args: kind (canonical), provider hal|synthetic_test|imported, start_at, value, optional capability/end_at/value2/unit/external_id/source/note/id. HAL is refused when the feeding capability is unavailable.",
            obj(json!({"capability": {"type": "string"}, "provider": {"type": "string"}, "kind": {"type": "string"}, "start_at": {"type": "string"}, "end_at": {"type": "string"}, "value": {"type": "number"}, "value2": {"type": "number"}, "unit": {"type": "string"}, "external_id": {"type": "string"}, "source": {"type": "string"}, "note": {"type": "string"}, "id": {"type": "string"}})), false, false),
        tool("fitness.import_full", "Import a full profile export (the export_profile payload shape) into the caller's profile. Idempotent per record; other profiles' sessions are skipped.",
            any_obj(), false, false),
        tool("fitness.health_import_json", "Import health-domain JSON (samples/sleep/workouts/assessments/medications/doses/labs/sensor_records/goals/characteristics keys) into the caller's profile.",
            any_obj(), false, false),
    ]
}

// ---------- MCP: dispatch ----------

fn jres(r: Result<Json<Value>, (StatusCode, Json<Value>)>) -> Result<Value, String> {
    match r {
        Ok(Json(v)) => Ok(v),
        Err((code, Json(v))) => {
            let msg = v
                .get("error")
                .and_then(|e| e.as_str())
                .unwrap_or("request failed");
            Err(format!("{}: {}", code, msg))
        }
    }
}

fn typed<T>(v: &Value) -> Result<T, String>
where
    T: serde::de::DeserializeOwned,
{
    serde_json::from_value(v.clone()).map_err(|e| format!("invalid arguments: {}", e))
}

fn opt_str(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

fn str_arg(args: &Value, key: &str, def: &str) -> String {
    opt_str(args, key).unwrap_or_else(|| def.to_string())
}

fn int_arg(args: &Value, key: &str, def: i64) -> i64 {
    args.get(key)
        .and_then(|v| v.as_i64().or_else(|| v.as_u64().map(|u| u as i64)))
        .unwrap_or(def)
}

fn need_id(args: &Value) -> Result<String, String> {
    match opt_str(args, "id") {
        Some(s) if !s.trim().is_empty() => Ok(s),
        _ => Err("arguments.id is required".to_string()),
    }
}

fn nested<'a>(args: &'a Value, key: &str) -> &'a Value {
    args.get(key).unwrap_or(args)
}

fn batch_arg(args: &Value, singular: &str, plural: &str) -> Value {
    if args.is_array() || args.get(plural).is_some() {
        return args.clone();
    }
    if let Some(v) = args.get(singular) {
        return json!({plural: [v]});
    }
    args.clone()
}

async fn mcp_call(
    db: &AppState,
    headers: &HeaderMap,
    name: &str,
    args: &Value,
) -> Result<Value, String> {
    macro_rules! st {
        () => {
            State(db.clone())
        };
    }
    macro_rules! hd {
        () => {
            headers.clone()
        };
    }
    match name {
        // ---------- catalogue / routines / plans ----------
        "fitness.catalog_list" => Ok(list_exercises(
            st!(),
            hd!(),
            Query(ExerciseQuery {
                q: opt_str(args, "q"),
                muscle: opt_str(args, "muscle"),
                equipment: opt_str(args, "equipment"),
            }),
        )
        .await
        .0),
        "fitness.catalog_get" => jres(get_exercise(st!(), hd!(), Path(need_id(args)?)).await),
        "fitness.catalog_create" => {
            let ex: Exercise = typed(nested(args, "exercise"))?;
            jres(create_exercise(st!(), hd!(), Json(ex)).await)
        }
        "fitness.routines_list" => Ok(list_routines().await.0),
        "fitness.routine_get" => jres(get_routine(Path(need_id(args)?)).await),
        "fitness.routine_session" => {
            let routine_id = {
                let a = opt_str(args, "routine_id").or_else(|| opt_str(args, "id"));
                match a {
                    Some(s) if !s.trim().is_empty() => s,
                    _ => return Err("routine_id (or id) is required".to_string()),
                }
            };
            let p = RoutineSessionPayload {
                day_index: int_arg(args, "day_index", 0).max(0) as usize,
                date: str_arg(args, "date", &chrono_today()),
                id: opt_str(args, "session_id").or_else(|| opt_str(args, "sessionId")),
            };
            jres(routine_session_handler(Path(routine_id), Json(p)).await)
        }
        "fitness.plan_generate" => {
            let equipment: Vec<String> = args
                .get("equipment")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            Ok(generate_plan_handler(
                st!(),
                Json(PlanPayload {
                    goal: str_arg(args, "goal", "hypertrophy"),
                    days_per_week: int_arg(args, "days_per_week", 3).clamp(0, 127) as u8,
                    session_minutes: int_arg(args, "session_minutes", 60).max(0) as u32,
                    equipment,
                    experience: str_arg(args, "experience", "beginner"),
                }),
            )
            .await
            .0)
        }
        "fitness.schedule_resolve" => {
            let p: SchedulePayload = typed(args)?;
            Ok(resolve_schedule(Json(p)).await.0)
        }
        "fitness.progression_advice" => {
            let p: ProgressionPayload = typed(args)?;
            jres(progression_handler(Json(p)).await)
        }
        "fitness.tools_plates" => {
            let p: PlatesPayload = typed(args)?;
            jres(plates_handler(Json(p)).await)
        }
        "fitness.tools_one_rep_max" => {
            let p: OneRmPayload = typed(args)?;
            Ok(one_rm_tool_handler(Json(p)).await.0)
        }
        "fitness.tools_warmup" => {
            let p: WarmupPayload = typed(args)?;
            Ok(warmup_handler(Json(p)).await.0)
        }
        "fitness.landmarks" => Ok(landmarks_handler().await.0),

        // ---------- sessions / guided / body weight / activity ----------
        "fitness.sessions_list" => jres(
            list_sessions(
                st!(),
                hd!(),
                Query(LimitQuery {
                    limit: Some(int_arg(args, "limit", 50)),
                }),
            )
            .await,
        ),
        "fitness.session_get" => jres(get_session(st!(), hd!(), Path(need_id(args)?)).await),
        "fitness.session_save" => {
            let s: Session = typed(nested(args, "session"))?;
            let sid = s.id.trim().to_string();
            if !sid.is_empty() && get_session(st!(), hd!(), Path(sid.clone())).await.is_ok() {
                // The saved session already exists for this caller: update
                // it (REST POST /api/sessions create-conflicts with 409).
                jres(update_session(st!(), hd!(), Path(sid), Json(s)).await)
            } else {
                jres(save_session(st!(), hd!(), Json(s)).await)
            }
        }
        "fitness.session_update" => {
            let id = need_id(args)?;
            let s: Session = typed(nested(args, "session"))?;
            jres(update_session(st!(), hd!(), Path(id), Json(s)).await)
        }
        "fitness.session_patch" => {
            let id = need_id(args)?;
            let p: PatchSessionPayload = typed(args)?;
            jres(patch_session(st!(), hd!(), Path(id), Json(p)).await)
        }
        "fitness.session_delete" => jres(delete_session(st!(), hd!(), Path(need_id(args)?)).await),
        "fitness.guided_start" => {
            let s: Session = typed(nested(args, "session"))?;
            jres(guided_start(st!(), hd!(), Json(s)).await)
        }
        "fitness.guided_routine" => {
            let p: GuidedRoutinePayload = typed(args)?;
            jres(guided_routine(st!(), hd!(), Json(p)).await)
        }
        "fitness.guided_complete" => {
            let p: GuidedCompletePayload = typed(args)?;
            Ok(guided_complete(Json(p)).await.0)
        }
        "fitness.body_weight_list" => jres(
            list_body_weight(
                st!(),
                hd!(),
                Query(BodyWeightQuery {
                    target_kg: args.get("target_kg").and_then(|v| v.as_f64()),
                    weekly_rate_kg: args.get("weekly_rate_kg").and_then(|v| v.as_f64()),
                }),
            )
            .await,
        ),
        "fitness.body_weight_save" => {
            let e: BodyWeightEntry = typed(nested(args, "entry"))?;
            jres(save_body_weight(st!(), hd!(), Json(e)).await)
        }
        "fitness.activity_save" => {
            let a: ActivityPayload = typed(nested(args, "activity"))?;
            jres(save_activity(st!(), hd!(), Json(a)).await)
        }
        "fitness.progress_summary" => jres(progress_handler(st!(), hd!()).await),
        "fitness.rings" => jres(
            rings_handler(
                st!(),
                hd!(),
                Query(DateQuery {
                    date: opt_str(args, "date"),
                }),
            )
            .await,
        ),
        "fitness.ring_goals_get" => jres(get_ring_goals_handler(st!(), hd!()).await),
        "fitness.ring_goals_put" => {
            let g: WeeklyRingGoals = typed(nested(args, "goals"))?;
            jres(put_ring_goals_handler(st!(), hd!(), Json(g)).await)
        }
        "fitness.health_zones" => jres(
            health_zones_handler(
                st!(),
                hd!(),
                Query(ZonesQuery {
                    age: args.get("age").and_then(|v| v.as_f64()),
                    hr_max: args.get("hr_max").and_then(|v| v.as_f64()),
                    formula: opt_str(args, "formula"),
                    workout_id: opt_str(args, "workout_id"),
                    date: opt_str(args, "date"),
                }),
            )
            .await,
        ),

        // ---------- health core ----------
        "fitness.health_types" => Ok(health_types_handler().await.0),
        "fitness.health_samples_list" => jres(
            list_health_samples(
                st!(),
                hd!(),
                Query(HealthSamplesQuery {
                    kind: opt_str(args, "kind"),
                    from: opt_str(args, "from"),
                    to: opt_str(args, "to"),
                    limit: args
                        .get("limit")
                        .and_then(|v| v.as_u64())
                        .map(|u| u as usize),
                    offset: args
                        .get("offset")
                        .and_then(|v| v.as_u64())
                        .map(|u| u as usize),
                }),
            )
            .await,
        ),
        "fitness.health_samples_post" => jres(
            post_health_samples(st!(), hd!(), Json(batch_arg(args, "sample", "samples"))).await,
        ),
        "fitness.health_sample_delete" => {
            jres(delete_health_sample(st!(), hd!(), Path(need_id(args)?)).await)
        }
        "fitness.health_sleep_list" => jres(list_health_sleep(st!(), hd!()).await),
        "fitness.health_sleep_post" => jres(
            post_health_sleep(
                st!(),
                hd!(),
                Json(batch_arg(args, "sleep_session", "sleep_sessions")),
            )
            .await,
        ),
        "fitness.health_sleep_delete" => {
            jres(delete_health_sleep(st!(), hd!(), Path(need_id(args)?)).await)
        }
        "fitness.health_workouts_list" => jres(list_health_workouts(st!(), hd!()).await),
        "fitness.health_workouts_post" => jres(
            post_health_workouts(
                st!(),
                hd!(),
                Json(batch_arg(args, "workout", "health_workouts")),
            )
            .await,
        ),
        "fitness.health_workout_delete" => {
            jres(delete_health_workout(st!(), hd!(), Path(need_id(args)?)).await)
        }
        "fitness.health_characteristics_get" => {
            jres(get_health_characteristics(st!(), hd!()).await)
        }
        "fitness.health_characteristics_put" => {
            let c: HealthCharacteristics = typed(nested(args, "characteristics"))?;
            jres(put_health_characteristics(st!(), hd!(), Json(c)).await)
        }
        "fitness.health_summary" => jres(
            health_summary_handler(
                st!(),
                hd!(),
                Query(HealthDateQuery {
                    date: opt_str(args, "date"),
                    kind: None,
                    end_date: None,
                }),
            )
            .await,
        ),
        "fitness.health_stats" => jres(
            health_stats_handler(
                st!(),
                hd!(),
                Query(HealthDateQuery {
                    date: opt_str(args, "date"),
                    kind: Some(str_arg(args, "kind", "")),
                    end_date: opt_str(args, "end_date"),
                }),
            )
            .await,
        ),
        "fitness.health_insights" => jres(
            health_insights_handler(
                st!(),
                hd!(),
                Query(InsightsQuery {
                    date: opt_str(args, "date"),
                }),
            )
            .await,
        ),

        // ---------- v0.8 logged domains ----------
        "fitness.health_assessments_list" => jres(list_health_assessments(st!(), hd!()).await),
        "fitness.health_assessment_create" => jres(
            post_health_assessments(
                st!(),
                hd!(),
                Json(batch_arg(args, "assessment", "assessments")),
            )
            .await,
        ),
        "fitness.health_assessment_delete" => {
            jres(delete_health_assessment(st!(), hd!(), Path(need_id(args)?)).await)
        }
        "fitness.medications_list" => jres(list_health_medications(st!(), hd!()).await),
        "fitness.medication_create" => jres(
            post_health_medications(
                st!(),
                hd!(),
                Json(batch_arg(args, "medication", "medications")),
            )
            .await,
        ),
        "fitness.medication_delete" => {
            jres(delete_health_medication(st!(), hd!(), Path(need_id(args)?)).await)
        }
        "fitness.medication_adherence" => jres(
            medications_adherence(
                st!(),
                hd!(),
                Query(AdherenceQuery {
                    days: args.get("days").and_then(|v| v.as_i64()),
                }),
            )
            .await,
        ),
        "fitness.medication_doses_list" => jres(list_health_doses(st!(), hd!()).await),
        "fitness.medication_dose_create" => jres(
            post_health_doses(
                st!(),
                hd!(),
                Json(batch_arg(args, "dose", "medication_doses")),
            )
            .await,
        ),
        "fitness.medication_dose_delete" => {
            jres(delete_health_dose(st!(), hd!(), Path(need_id(args)?)).await)
        }
        "fitness.labs_list" => jres(list_health_labs(st!(), hd!()).await),
        "fitness.lab_create" => {
            jres(post_health_labs(st!(), hd!(), Json(batch_arg(args, "lab", "labs"))).await)
        }
        "fitness.lab_delete" => jres(delete_health_lab(st!(), hd!(), Path(need_id(args)?)).await),
        "fitness.sensor_records_list" => jres(list_health_sensor_records(st!(), hd!()).await),
        "fitness.sensor_record_create" => jres(
            post_health_sensor_records(
                st!(),
                hd!(),
                Json(batch_arg(args, "sensor_record", "sensor_records")),
            )
            .await,
        ),
        "fitness.sensor_record_delete" => {
            jres(delete_health_sensor_record(st!(), hd!(), Path(need_id(args)?)).await)
        }
        "fitness.goals_list" => jres(list_health_goals(st!(), hd!()).await),
        "fitness.goal_create" => {
            jres(post_health_goals(st!(), hd!(), Json(batch_arg(args, "goal", "goals"))).await)
        }
        "fitness.goal_delete" => jres(delete_health_goal(st!(), hd!(), Path(need_id(args)?)).await),

        // ---------- XEN adapter + export/import ----------
        "fitness.xen_capabilities" => jres(xen_capabilities_handler(st!(), hd!()).await),
        "fitness.xen_sensor_collect" => {
            let p: XenSensorCollectPayload = typed(nested(args, "request"))?;
            jres(xen_sensor_collect_handler(st!(), hd!(), Json(p)).await)
        }
        "fitness.xen_health_sample_collect" => {
            let p: XenSampleCollectPayload = typed(nested(args, "request"))?;
            jres(xen_health_sample_collect_handler(st!(), hd!(), Json(p)).await)
        }
        "fitness.export_profile" => jres(export_handler(st!(), hd!()).await),
        "fitness.import_full" => {
            let v = args
                .get("data")
                .filter(|x| !x.is_null())
                .cloned()
                .unwrap_or_else(|| args.clone());
            jres(import_full_handler(st!(), hd!(), Json(v)).await)
        }
        "fitness.health_import_json" => {
            let v = args
                .get("data")
                .filter(|x| !x.is_null())
                .cloned()
                .unwrap_or_else(|| args.clone());
            jres(health_import_json_handler(st!(), hd!(), Json(v)).await)
        }
        other => Err(format!("unknown tool {:?} (see tools/list)", other)),
    }
}

// ---------- MCP: HTTP/JSON-RPC handler ----------

pub async fn mcp_info_handler() -> Json<Value> {
    Json(json!({
        "name": "fitness-engine",
        "title": "XEN Fitness Engine",
        "version": "0.10.0",
        "transport": "streamable-http (POST JSON-RPC 2.0 to /mcp)",
        "auth": "same session Bearer token / fitness_session cookie as the REST API; every tool is profile-scoped",
        "methods": ["initialize", "ping", "tools/list", "tools/call"],
        "tools": mcp_tools().len(),
        "xen_sensors": "GET /api/xen/capabilities, POST /api/xen/sensor-records/collect, POST /api/xen/health-samples/collect",
    }))
}

pub async fn mcp_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<Value>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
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
                "serverInfo": {"name": "fitness-engine", "title": "XEN Fitness Engine", "version": "0.10.0"},
                "instructions": "Profile-scoped fitness/health engine for the on-device XEN agent. Use tools/list for the catalogue; read tools (readOnlyHint) never mutate stored data, write tools do. Xen sensor collection goes through fitness.xen_sensor_collect / fitness.xen_health_sample_collect so provenance stays honest.",
            })))
        }
        "notifications/initialized" | "notifications/cancelled" => Ok(ok(json!({}))),
        "ping" => Ok(ok(json!({}))),
        "tools/list" => Ok(ok(json!({"tools": mcp_tools()}))),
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
            match mcp_call(&db, &headers, &name, &args).await {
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
