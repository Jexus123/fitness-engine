use crate::common::{
    batch_item_count, check_batch_len, chrono_today, err, validate_json_limits, ApiError,
};
use crate::db::health_repo::{
    apply_assessment_batch, apply_dose_batch, apply_goal_batch, apply_lab_batch,
    apply_medication_batch, apply_sensor_batch, batch_json, delete_typed, load_assessments,
    load_goals, load_health_characteristics, load_health_samples, load_health_sleep,
    load_health_workouts, load_labs, load_medication_doses, load_medications, load_sensor_records,
};
use crate::db::AppState;
use crate::middleware::auth::auth_user;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use fitness_core::{
    build_insights, timestamp_date, HealthKind, HealthSample, HealthWorkout, LabResult,
    SleepSession, SENSOR_PROVENANCES, SENSOR_RECORD_KINDS,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fmt::Write as _;

pub(crate) async fn post_health_assessments(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    validate_json_limits(&v)?;
    check_batch_len(batch_item_count(&v))?;
    Ok(batch_json(&apply_assessment_batch(&conn, &user.id, &v)))
}
pub(crate) async fn list_health_assessments(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(
        json!({"assessments": load_assessments(&conn, &user.id)}),
    ))
}
pub(crate) async fn delete_health_assessment(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    if !delete_typed(&conn, "health_assessments", &user.id, &id)? {
        return Err(err(StatusCode::NOT_FOUND, "assessment not found"));
    }
    Ok(Json(json!({"deleted": id})))
}

pub(crate) async fn post_health_medications(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    validate_json_limits(&v)?;
    check_batch_len(batch_item_count(&v))?;
    Ok(batch_json(&apply_medication_batch(&conn, &user.id, &v)))
}
pub(crate) async fn list_health_medications(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(
        json!({"medications": load_medications(&conn, &user.id)}),
    ))
}
pub(crate) async fn delete_health_medication(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    if !delete_typed(&conn, "medications", &user.id, &id)? {
        return Err(err(StatusCode::NOT_FOUND, "medication not found"));
    }
    Ok(Json(json!({"deleted": id})))
}

#[derive(Deserialize)]
pub(crate) struct AdherenceQuery {
    pub(crate) days: Option<i64>,
}

pub(crate) async fn medications_adherence(
    State(db): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<AdherenceQuery>,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let days = q.days.unwrap_or(30).clamp(1, 366);
    let today = chrono_today();
    let as_of = fitness_core::model::date_to_day_number(&today).unwrap_or(0);
    let ad = fitness_core::adherence(
        &load_medications(&conn, &user.id),
        &load_medication_doses(&conn, &user.id),
        as_of,
        days,
    );
    Ok(Json(json!({"days": days, "as_of": today, "adherence": ad})))
}

pub(crate) async fn post_health_doses(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    validate_json_limits(&v)?;
    check_batch_len(batch_item_count(&v))?;
    Ok(batch_json(&apply_dose_batch(&conn, &user.id, &v)))
}
pub(crate) async fn list_health_doses(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(
        json!({"medication_doses": load_medication_doses(&conn, &user.id)}),
    ))
}
pub(crate) async fn delete_health_dose(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    if !delete_typed(&conn, "medication_doses", &user.id, &id)? {
        return Err(err(StatusCode::NOT_FOUND, "dose not found"));
    }
    Ok(Json(json!({"deleted": id})))
}

pub(crate) async fn post_health_labs(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    validate_json_limits(&v)?;
    check_batch_len(batch_item_count(&v))?;
    Ok(batch_json(&apply_lab_batch(&conn, &user.id, &v)))
}
pub(crate) async fn list_health_labs(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let mut labs = load_labs(&conn, &user.id);
    for l in &mut labs {
        l.note = if l.note.is_empty() {
            l.flag().unwrap_or_default()
        } else {
            l.note.clone()
        };
    }
    Ok(Json(json!({"labs": labs})))
}
pub(crate) async fn delete_health_lab(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    if !delete_typed(&conn, "health_labs", &user.id, &id)? {
        return Err(err(StatusCode::NOT_FOUND, "lab not found"));
    }
    Ok(Json(json!({"deleted": id})))
}

pub(crate) async fn post_health_sensor_records(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    validate_json_limits(&v)?;
    check_batch_len(batch_item_count(&v))?;
    Ok(batch_json(&apply_sensor_batch(&conn, &user.id, &v)))
}
pub(crate) async fn list_health_sensor_records(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(json!({
        "sensor_records": load_sensor_records(&conn, &user.id),
        "record_kinds": SENSOR_RECORD_KINDS,
        "provenances": SENSOR_PROVENANCES,
        "note": "records are stored verbatim with their provenance; synthetic_test_payload entries are test data, never measured readings",
    })))
}
pub(crate) async fn delete_health_sensor_record(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    if !delete_typed(&conn, "sensor_records", &user.id, &id)? {
        return Err(err(StatusCode::NOT_FOUND, "sensor record not found"));
    }
    Ok(Json(json!({"deleted": id})))
}

pub(crate) async fn post_health_goals(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    validate_json_limits(&v)?;
    check_batch_len(batch_item_count(&v))?;
    Ok(batch_json(&apply_goal_batch(&conn, &user.id, &v)))
}
pub(crate) async fn list_health_goals(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    Ok(Json(json!({"goals": load_goals(&conn, &user.id)})))
}
pub(crate) async fn delete_health_goal(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    if !delete_typed(&conn, "health_goals", &user.id, &id)? {
        return Err(err(StatusCode::NOT_FOUND, "goal not found"));
    }
    Ok(Json(json!({"deleted": id})))
}

#[derive(Deserialize)]
pub(crate) struct ZonesQuery {
    pub(crate) age: Option<f64>,
    pub(crate) hr_max: Option<f64>,
    pub(crate) formula: Option<String>,
    pub(crate) workout_id: Option<String>,
    pub(crate) date: Option<String>,
}

/// Minutes in each HR zone for one stored workout: heart-rate samples
/// inside the workout window, each weighted by the minutes until the
/// next sample (capped at 10 min so gaps do not inflate totals). Falls
/// back to the workout's average HR over its whole duration.
pub(crate) fn workout_time_in_zones(
    samples: &[HealthSample],
    w: &HealthWorkout,
    zones: &fitness_core::HeartZones,
) -> Vec<Value> {
    let mut in_window: Vec<&HealthSample> = samples
        .iter()
        .filter(|s| {
            s.kind == HealthKind::HeartRate && s.start_at >= w.start_at && s.start_at <= w.end_at
        })
        .collect();
    in_window.sort_by(|a, b| a.start_at.cmp(&b.start_at));
    let parse_min = |ts: &str| fitness_core::parse_timestamp(ts).map(|v| v as f64);
    let mut pairs: Vec<(f64, f64)> = Vec::new();
    for (i, s) in in_window.iter().enumerate() {
        let start = parse_min(&s.start_at).unwrap_or(0.0);
        let next = if i + 1 < in_window.len() {
            parse_min(&in_window[i + 1].start_at).unwrap_or(start)
        } else {
            parse_min(&w.end_at).unwrap_or(start)
        };
        let minutes = ((next - start) / 60.0).clamp(0.0, 10.0);
        if minutes > 0.0 {
            pairs.push((s.value, minutes));
        }
    }
    if pairs.is_empty() {
        if let Some(avg) = w.avg_heart_rate_bpm {
            let dur_min = ((parse_min(&w.end_at).unwrap_or(0.0)
                - parse_min(&w.start_at).unwrap_or(0.0))
                / 60.0)
                .max(0.0);
            if dur_min > 0.0 {
                pairs.push((avg, dur_min));
            }
        }
    }
    fitness_core::time_in_zones(&pairs, zones)
        .into_iter()
        .map(|(zone, minutes)| json!({"zone": zone, "minutes": minutes}))
        .collect()
}

/// Heart-rate zones (item 10): `HRmax` from Tanaka (default) or HUNT by
/// age (stored date of birth, or ?age=), with a ?`hr_max`= user override
/// winning; resting HR from the stored resting-HR baseline. Optional
/// ?`workout_id`= adds that workout's time-in-zone from stored HR samples.
pub(crate) async fn health_zones_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<ZonesQuery>,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let as_of = q.date.clone().unwrap_or_else(chrono_today);
    let as_of_day = fitness_core::timestamp_date(&format!("{as_of}T00:00:00Z"))
        .and_then(|d| fitness_core::date_to_day_number(&d))
        .unwrap_or(0);
    let chars = load_health_characteristics(&conn, &user.id);
    let age = q.age.filter(|a| a.is_finite() && *a > 0.0).or_else(|| {
        chars
            .as_ref()
            .and_then(|c| c.date_of_birth.as_deref())
            .and_then(fitness_core::date_to_day_number)
            .map(|born| (as_of_day - born) as f64 / 365.25)
            .filter(|a| *a > 0.0)
    });
    let samples = load_health_samples(&conn, &user.id);
    let resting = fitness_core::resting_hr_baseline(&samples, as_of_day);
    let formula = q
        .formula
        .as_deref()
        .and_then(fitness_core::HrMaxFormula::parse)
        .unwrap_or(fitness_core::HrMaxFormula::Tanaka);
    let zones = fitness_core::heart_rate_zones(age, resting, formula, q.hr_max)
        .map_err(|e| err(StatusCode::BAD_REQUEST, &e))?;
    let mut v = serde_json::to_value(&zones).unwrap_or(Value::Null);
    if let Some(wid) = &q.workout_id {
        let workouts = load_health_workouts(&conn, &user.id);
        let workout = workouts
            .iter()
            .find(|w| &w.id == wid)
            .ok_or_else(|| err(StatusCode::NOT_FOUND, "workout not found"))?;
        let tiz = workout_time_in_zones(&samples, workout, &zones);
        if let Some(obj) = v.as_object_mut() {
            obj.insert("workout_id".into(), json!(wid));
            obj.insert("time_in_zones".into(), json!(tiz));
            obj.insert(
                "workout".into(),
                serde_json::to_value(workout).unwrap_or(Value::Null),
            );
        }
    }
    Ok(Json(v))
}

#[derive(Deserialize)]
pub(crate) struct InsightsQuery {
    pub(crate) date: Option<String>,
}

pub(crate) async fn health_insights_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<InsightsQuery>,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let samples = load_health_samples(&conn, &user.id);
    let sleeps = load_health_sleep(&conn, &user.id);
    let workouts = load_health_workouts(&conn, &user.id);
    let chars = load_health_characteristics(&conn, &user.id);
    let today = chrono_today();
    let report = build_insights(
        &samples,
        &sleeps,
        &workouts,
        chars.as_ref(),
        &load_assessments(&conn, &user.id),
        &load_medications(&conn, &user.id),
        &load_medication_doses(&conn, &user.id),
        &load_labs(&conn, &user.id),
        &load_goals(&conn, &user.id),
        Some(q.date.as_deref().unwrap_or(&today)),
    );
    let mut v = serde_json::to_value(&report).unwrap_or(Value::Null);
    let sensors = load_sensor_records(&conn, &user.id);
    let mut by_kind: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_prov: BTreeMap<String, usize> = BTreeMap::new();
    let mut synthetic = 0usize;
    for r in &sensors {
        *by_kind.entry(r.record_kind.clone()).or_insert(0) += 1;
        *by_prov.entry(r.provenance.clone()).or_insert(0) += 1;
        if r.is_synthetic() {
            synthetic += 1;
        }
    }
    if let Some(obj) = v.as_object_mut() {
        obj.insert("version".into(), json!(env!("CARGO_PKG_VERSION")));
        obj.insert("sensor_records".into(), json!({
            "total": sensors.len(),
            "by_kind": by_kind,
            "by_provenance": by_prov,
            "synthetic_count": synthetic,
            "note": "sensor-contract records stored with provenance; synthetic entries are test payloads, not measured readings",
        }));
    }
    Ok(Json(v))
}

#[derive(Deserialize)]
pub(crate) struct ClinicianQuery {
    pub(crate) from: Option<String>,
    pub(crate) to: Option<String>,
    pub(crate) days: Option<i64>,
}

pub(crate) async fn clinician_report_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<ClinicianQuery>,
) -> Result<Response, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let to_date = q.to.clone().unwrap_or_else(chrono_today);
    let to_day = fitness_core::model::date_to_day_number(&to_date).unwrap_or(0);
    let days = q.days.unwrap_or(30).clamp(1, 366);
    let from_date = q
        .from
        .clone()
        .unwrap_or_else(|| fitness_core::model::day_number_to_date(to_day - days + 1));
    let in_range = |d: &str| d >= from_date.as_str() && d <= to_date.as_str();
    let samples: Vec<HealthSample> = load_health_samples(&conn, &user.id)
        .into_iter()
        .filter(|s| s.start_at.get(..10).is_some_and(in_range))
        .collect();
    let sleeps: Vec<SleepSession> = load_health_sleep(&conn, &user.id)
        .into_iter()
        .filter(|s| timestamp_date(&s.end_at).is_some_and(|d| in_range(&d)))
        .collect();
    let workouts: Vec<HealthWorkout> = load_health_workouts(&conn, &user.id)
        .into_iter()
        .filter(|w| w.start_at.get(..10).is_some_and(in_range))
        .collect();
    let assessments = load_assessments(&conn, &user.id);
    let meds = load_medications(&conn, &user.id);
    let doses = load_medication_doses(&conn, &user.id);
    let labs: Vec<LabResult> = load_labs(&conn, &user.id)
        .into_iter()
        .filter(|l| l.taken_at.get(..10).is_some_and(in_range))
        .collect();
    let goals = load_goals(&conn, &user.id);
    let bp = fitness_core::bp_protocol(&samples);
    let tir = fitness_core::glucose_tir(&samples);
    let scores = fitness_core::sleep_scores(&sleeps);
    let ad = fitness_core::adherence(&meds, &doses, to_day, days);
    let mut out = String::new();
    out.push_str("# Clinician health report\n\n");
    let _ = writeln!(out, "Period: {} to {} ({} days)\nProfile: {}\nGenerated by fitness-engine v{} from stored records. Wellness summaries only — not a diagnosis.\n", from_date, to_date, days, user.id, env!("CARGO_PKG_VERSION"));
    out.push_str("## Vitals summary (stored samples)\n\n");
    let mut by_kind: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    for s in &samples {
        by_kind
            .entry(s.kind.as_str().to_string())
            .or_default()
            .push(s.value);
    }
    if by_kind.is_empty() {
        out.push_str("- no samples in period\n\n");
    }
    for (k, vals) in &by_kind {
        let avg = vals.iter().sum::<f64>() / vals.len() as f64;
        let mn = vals.iter().copied().fold(f64::MAX, f64::min);
        let mx = vals.iter().copied().fold(f64::MIN, f64::max);
        let _ = writeln!(
            out,
            "- {}: n={}, avg {:.2}, min {:.2}, max {:.2}",
            k,
            vals.len(),
            avg,
            mn,
            mx
        );
    }
    out.push_str("\n## Blood pressure (7-day home protocol from stored cuff readings)\n\n");
    let _ = writeln!(out, "- days with readings: {}\n- protocol 7-day average (day 1 discarded): {:?}/{:?} mmHg\n- last 7d avg: {:?}/{:?}\n- last 30d avg: {:?}/{:?}\n- morning avg systolic: {:?}, evening: {:?}",
        bp.days_with_readings, bp.protocol_7d_avg_systolic, bp.protocol_7d_avg_diastolic,
        bp.avg_last_7d_systolic, bp.avg_last_7d_diastolic, bp.avg_last_30d_systolic, bp.avg_last_30d_diastolic,
        bp.morning_avg_systolic, bp.evening_avg_systolic);
    out.push_str("\n## Glucose\n\n");
    let _ = writeln!(out, "- readings: {}, time-in-range 3.9-10.0 mmol/L: {:?}% (below {:?}%, above {:?}%), mean {:?} mmol/L, CV {:?}%",
        tir.readings, tir.in_range_percent, tir.below_percent, tir.above_percent, tir.mean_mmol_l, tir.cv_percent);
    out.push_str("\n## Sleep\n\n");
    if scores.is_empty() {
        out.push_str("- no sleep sessions in period\n");
    }
    for sc in &scores {
        if sc.is_nap {
            let _ = writeln!(
                out,
                "- {} nap: {:.0} min asleep",
                sc.date, sc.asleep_minutes
            );
        } else {
            let _ = writeln!(
                out,
                "- {} {}: score {:?}/100 ({}, {:.0} min asleep, {:.0} min awake)",
                sc.date, sc.date, sc.score, sc.label, sc.asleep_minutes, sc.awake_minutes
            );
        }
    }
    out.push_str("\n## Workouts\n\n");
    if workouts.is_empty() {
        out.push_str("- none logged in period\n");
    }
    for w in &workouts {
        let _ = writeln!(
            out,
            "- {} {} {}..{} avg HR {:?}",
            w.start_at, w.activity_type, w.start_at, w.end_at, w.avg_heart_rate_bpm
        );
    }
    out.push_str("\n## Mental-health screening assessments (screening, not diagnosis)\n\n");
    if assessments.is_empty() {
        out.push_str("- none recorded\n");
    }
    for a in &assessments {
        let _ = writeln!(
            out,
            "- {} {}: total {}/{} ({})",
            a.taken_at,
            a.kind.to_uppercase(),
            a.total,
            if a.kind == "phq9" { 27 } else { 21 },
            a.band
        );
    }
    out.push_str("\n## Medications and adherence\n\n");
    if meds.is_empty() {
        out.push_str("- no medications recorded\n");
    }
    for a in &ad {
        let _ = writeln!(
            out,
            "- {}: taken {} of {} scheduled doses in {} days ({:?}%)",
            a.medication, a.taken_doses, a.expected_doses, a.days, a.percent
        );
    }
    out.push_str("\n## Lab results\n\n");
    if labs.is_empty() {
        out.push_str("- none in period\n");
    }
    for l in &labs {
        let flag = l.flag().map(|f| format!(" — {f}")).unwrap_or_default();
        let _ = writeln!(
            out,
            "- {} {}: {:.3} {}{}",
            l.taken_at, l.name, l.value, l.unit, flag
        );
    }
    out.push_str("\n## Goals and alerts\n\n");
    let statuses = fitness_core::evaluate_goals(&goals, &samples);
    if goals.is_empty() {
        out.push_str("- no per-kind goals set\n");
    }
    for st in &statuses {
        let _ = writeln!(
            out,
            "- {} {} target {} {}: current {:?}, met {:?}{}",
            st.kind,
            st.direction,
            st.target,
            st.unit,
            st.current,
            st.met,
            st.alert
                .as_ref()
                .map(|a| format!(" — ALERT: {a}"))
                .unwrap_or_default()
        );
    }
    let mut headers = axum::http::HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("text/markdown; charset=utf-8"),
    );
    headers.insert(
        header::CONTENT_DISPOSITION,
        header::HeaderValue::from_static("attachment; filename=clinician-report.md"),
    );
    Ok((headers, out).into_response())
}
