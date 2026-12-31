use crate::common::{err, ApiError};
use axum::http::StatusCode;
use axum::Json;
use fitness_core::{
    sha256_hex, validate_assessment, validate_dose, validate_goal, validate_lab,
    validate_medication, validate_sample, validate_sensor_record, validate_sleep_session,
    validate_workout, HealthCharacteristics, HealthGoal, HealthKind, HealthSample, HealthWorkout,
    LabResult, Medication, MedicationDose, MentalAssessment, SensorRecord, SleepSession,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

pub(crate) fn row_health_sample(row: &rusqlite::Row) -> rusqlite::Result<HealthSample> {
    let kind_str: String = row.get(1)?;
    Ok(HealthSample {
        id: row.get(0)?,
        kind: HealthKind::from_canonical(&kind_str).unwrap_or(HealthKind::Steps),
        start_at: row.get(2)?,
        end_at: row.get(3)?,
        value: row.get(4)?,
        value2: row.get(5)?,
        unit: row.get(6)?,
        source: row.get(7)?,
        external_id: row.get(8)?,
        note: row.get(9)?,
    })
}

pub(crate) fn load_health_samples(conn: &Connection, profile_id: &str) -> Vec<HealthSample> {
    let Ok(mut stmt) = conn.prepare("SELECT id,kind,start_at,end_at,value,value2,unit,source,external_id,note FROM health_samples WHERE profile_id=?1 ORDER BY start_at, id") else { return Vec::new() };
    let Ok(rows) = stmt.query_map(params![profile_id], row_health_sample) else {
        return Vec::new();
    };
    rows.filter_map(std::result::Result::ok).collect()
}

pub(crate) fn load_health_sleep(conn: &Connection, profile_id: &str) -> Vec<SleepSession> {
    let Ok(mut stmt) = conn.prepare("SELECT id,start_at,end_at,source,external_id,note,stages_json,is_nap FROM health_sleep_sessions WHERE profile_id=?1 ORDER BY start_at, id") else { return Vec::new() };
    let Ok(rows) = stmt.query_map(params![profile_id], |row| {
        let stages_json: String = row.get(6)?;
        Ok(SleepSession {
            id: row.get(0)?,
            start_at: row.get(1)?,
            end_at: row.get(2)?,
            stages: serde_json::from_str(&stages_json).unwrap_or_default(),
            is_nap: row.get::<_, i64>(7).unwrap_or(0) != 0,
            source: row.get(3)?,
            external_id: row.get(4)?,
            note: row.get(5)?,
        })
    }) else {
        return Vec::new();
    };
    rows.filter_map(std::result::Result::ok).collect()
}

pub(crate) fn row_health_workout(row: &rusqlite::Row) -> rusqlite::Result<HealthWorkout> {
    Ok(HealthWorkout {
        id: row.get(0)?,
        activity_type: row.get(1)?,
        start_at: row.get(2)?,
        end_at: row.get(3)?,
        source: row.get(4)?,
        external_id: row.get(5)?,
        energy_kcal: row.get(6)?,
        distance_m: row.get(7)?,
        avg_heart_rate_bpm: row.get(8)?,
        max_heart_rate_bpm: row.get(9)?,
        rpe: row.get(10)?,
        note: row.get(11)?,
    })
}

pub(crate) fn load_health_workouts(conn: &Connection, profile_id: &str) -> Vec<HealthWorkout> {
    let Ok(mut stmt) = conn.prepare("SELECT id,activity_type,start_at,end_at,source,external_id,energy_kcal,distance_m,avg_heart_rate_bpm,max_heart_rate_bpm,rpe,note FROM health_workouts WHERE profile_id=?1 ORDER BY start_at, id") else { return Vec::new() };
    let Ok(rows) = stmt.query_map(params![profile_id], row_health_workout) else {
        return Vec::new();
    };
    rows.filter_map(std::result::Result::ok).collect()
}

pub(crate) fn load_health_characteristics(
    conn: &Connection,
    profile_id: &str,
) -> Option<HealthCharacteristics> {
    let data: Option<String> = conn
        .query_row(
            "SELECT data_json FROM health_characteristics WHERE profile_id=?1",
            params![profile_id],
            |r| r.get(0),
        )
        .optional()
        .ok()?;
    data.and_then(|d| serde_json::from_str(&d).ok())
}

pub(crate) fn health_row_id(prefix: &str, given: &str, dedup: &str) -> String {
    if given.trim().is_empty() {
        format!("{}_{}", prefix, &sha256_hex(dedup.as_bytes())[..24])
    } else {
        given.trim().to_string()
    }
}

/// Insert one already-validated sample. Returns Ok(true) when inserted,
/// Ok(false) when skipped as a duplicate (same id or dedup key in profile).
pub(crate) fn insert_health_sample(
    conn: &Connection,
    profile_id: &str,
    s: &HealthSample,
) -> Result<bool, String> {
    let dedup = s.dedup_key();
    let id = health_row_id("hs", &s.id, &dedup);
    let dup: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM health_samples WHERE profile_id=?1 AND (id=?2 OR dedup_key=?3)",
            params![profile_id, id, dedup],
            |r| r.get(0),
        )
        .unwrap_or(0);
    if dup > 0 {
        return Ok(false);
    }
    conn.execute(
        "INSERT INTO health_samples (profile_id,id,kind,start_at,end_at,value,value2,unit,source,external_id,note,dedup_key) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
        params![profile_id, id, s.kind.as_str(), s.start_at, s.effective_end(), s.value, s.value2, s.unit, s.source, s.external_id, s.note, dedup],
    )
    .map(|_| true)
    .map_err(|e| e.to_string())
}

pub(crate) fn insert_health_sleep(
    conn: &Connection,
    profile_id: &str,
    s: &SleepSession,
) -> Result<bool, String> {
    let dedup = s.dedup_key();
    let id = health_row_id("hsl", &s.id, &dedup);
    let dup: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM health_sleep_sessions WHERE profile_id=?1 AND (id=?2 OR dedup_key=?3)",
            params![profile_id, id, dedup],
            |r| r.get(0),
        )
        .unwrap_or(0);
    if dup > 0 {
        return Ok(false);
    }
    conn.execute(
        "INSERT INTO health_sleep_sessions (profile_id,id,start_at,end_at,source,external_id,note,stages_json,dedup_key,is_nap) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
        params![profile_id, id, s.start_at, s.end_at, s.source, s.external_id, s.note, serde_json::to_string(&s.stages).unwrap_or_else(|_| "[]".into()), dedup, i32::from(s.is_nap)],
    )
    .map(|_| true)
    .map_err(|e| e.to_string())
}

pub(crate) fn insert_health_workout(
    conn: &Connection,
    profile_id: &str,
    w: &HealthWorkout,
) -> Result<bool, String> {
    let dedup = w.dedup_key();
    let id = health_row_id("hw", &w.id, &dedup);
    let dup: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM health_workouts WHERE profile_id=?1 AND (id=?2 OR dedup_key=?3)",
            params![profile_id, id, dedup],
            |r| r.get(0),
        )
        .unwrap_or(0);
    if dup > 0 {
        return Ok(false);
    }
    conn.execute(
        "INSERT INTO health_workouts (profile_id,id,activity_type,start_at,end_at,source,external_id,energy_kcal,distance_m,avg_heart_rate_bpm,max_heart_rate_bpm,rpe,note,dedup_key) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
        params![profile_id, id, w.activity_type, w.start_at, w.end_at, w.source, w.external_id, w.energy_kcal, w.distance_m, w.avg_heart_rate_bpm, w.max_heart_rate_bpm, w.rpe, w.note, dedup],
    )
    .map(|_| true)
    .map_err(|e| e.to_string())
}

pub(crate) fn batch_items<'a>(v: &'a Value, keys: &[&str]) -> Vec<&'a Value> {
    for k in keys {
        if let Some(arr) = v.get(*k).and_then(|x| x.as_array()) {
            return arr.iter().collect();
        }
    }
    if let Some(arr) = v.as_array() {
        return arr.iter().collect();
    }
    if v.is_object() {
        return vec![v];
    }
    Vec::new()
}

pub(crate) struct BatchOutcome {
    pub(crate) accepted: usize,
    pub(crate) skipped_duplicates: usize,
    pub(crate) rejected: Vec<Value>,
}

pub(crate) fn apply_sample_batch(conn: &Connection, profile_id: &str, v: &Value) -> BatchOutcome {
    let mut out = BatchOutcome {
        accepted: 0,
        skipped_duplicates: 0,
        rejected: Vec::new(),
    };
    for (index, item) in batch_items(v, &["samples", "health_samples"])
        .into_iter()
        .enumerate()
    {
        match serde_json::from_value::<HealthSample>(item.clone()) {
            Ok(raw) => match validate_sample(raw) {
                Ok(s) => match insert_health_sample(conn, profile_id, &s) {
                    Ok(true) => out.accepted += 1,
                    Ok(false) => out.skipped_duplicates += 1,
                    Err(e) => out
                        .rejected
                        .push(json!({"index": index, "error": e.clone()})),
                },
                Err(e) => out
                    .rejected
                    .push(json!({"index": index, "error": e.to_string()})),
            },
            Err(e) => out
                .rejected
                .push(json!({"index": index, "error": e.to_string()})),
        }
    }
    out
}

pub(crate) fn apply_sleep_batch(conn: &Connection, profile_id: &str, v: &Value) -> BatchOutcome {
    let mut out = BatchOutcome {
        accepted: 0,
        skipped_duplicates: 0,
        rejected: Vec::new(),
    };
    for (index, item) in batch_items(v, &["sessions", "sleep_sessions", "sleep"])
        .into_iter()
        .enumerate()
    {
        match serde_json::from_value::<SleepSession>(item.clone()) {
            Ok(raw) => match validate_sleep_session(raw) {
                Ok(s) => match insert_health_sleep(conn, profile_id, &s) {
                    Ok(true) => out.accepted += 1,
                    Ok(false) => out.skipped_duplicates += 1,
                    Err(e) => out.rejected.push(json!({"index": index, "error": e})),
                },
                Err(e) => out.rejected.push(json!({"index": index, "error": e})),
            },
            Err(e) => out
                .rejected
                .push(json!({"index": index, "error": e.to_string()})),
        }
    }
    out
}

pub(crate) fn apply_workout_batch(conn: &Connection, profile_id: &str, v: &Value) -> BatchOutcome {
    let mut out = BatchOutcome {
        accepted: 0,
        skipped_duplicates: 0,
        rejected: Vec::new(),
    };
    for (index, item) in batch_items(v, &["workouts", "health_workouts"])
        .into_iter()
        .enumerate()
    {
        match serde_json::from_value::<HealthWorkout>(item.clone()) {
            Ok(raw) => match validate_workout(raw) {
                Ok(s) => match insert_health_workout(conn, profile_id, &s) {
                    Ok(true) => out.accepted += 1,
                    Ok(false) => out.skipped_duplicates += 1,
                    Err(e) => out.rejected.push(json!({"index": index, "error": e})),
                },
                Err(e) => out.rejected.push(json!({"index": index, "error": e})),
            },
            Err(e) => out
                .rejected
                .push(json!({"index": index, "error": e.to_string()})),
        }
    }
    out
}

// ---------- v0.8 typed JSON tables (assessments/medications/doses/labs/sensor records/goals) ----------

pub(crate) fn load_typed<T: serde::de::DeserializeOwned>(
    conn: &Connection,
    table: &str,
    profile_id: &str,
) -> Vec<T> {
    let sql = format!("SELECT data_json FROM {table} WHERE profile_id=?1 ORDER BY sort_at, id");
    let Ok(mut stmt) = conn.prepare(&sql) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map(params![profile_id], |row| row.get::<_, String>(0)) else {
        return Vec::new();
    };
    rows.filter_map(std::result::Result::ok)
        .filter_map(|d| serde_json::from_str::<T>(&d).ok())
        .collect()
}

pub(crate) fn load_assessments(conn: &Connection, profile_id: &str) -> Vec<MentalAssessment> {
    load_typed(conn, "health_assessments", profile_id)
}
pub(crate) fn load_medications(conn: &Connection, profile_id: &str) -> Vec<Medication> {
    load_typed(conn, "medications", profile_id)
}
pub(crate) fn load_medication_doses(conn: &Connection, profile_id: &str) -> Vec<MedicationDose> {
    load_typed(conn, "medication_doses", profile_id)
}
pub(crate) fn load_labs(conn: &Connection, profile_id: &str) -> Vec<LabResult> {
    load_typed(conn, "health_labs", profile_id)
}
pub(crate) fn load_sensor_records(conn: &Connection, profile_id: &str) -> Vec<SensorRecord> {
    load_typed(conn, "sensor_records", profile_id)
}
pub(crate) fn load_goals(conn: &Connection, profile_id: &str) -> Vec<HealthGoal> {
    load_typed(conn, "health_goals", profile_id)
}

pub(crate) fn insert_typed<T: serde::Serialize>(
    conn: &Connection,
    table: &str,
    profile_id: &str,
    id: &str,
    dedup: &str,
    sort_at: &str,
    value: &T,
) -> Result<bool, String> {
    let dup_sql =
        format!("SELECT COUNT(*) FROM {table} WHERE profile_id=?1 AND (id=?2 OR dedup_key=?3)");
    let dup: i64 = conn
        .query_row(&dup_sql, params![profile_id, id, dedup], |r| r.get(0))
        .unwrap_or(0);
    if dup > 0 {
        return Ok(false);
    }
    let ins_sql = format!(
        "INSERT INTO {table} (profile_id,id,dedup_key,sort_at,data_json) VALUES (?1,?2,?3,?4,?5)"
    );
    conn.execute(
        &ins_sql,
        params![
            profile_id,
            id,
            dedup,
            sort_at,
            serde_json::to_string(value).unwrap_or_else(|_| "{}".into())
        ],
    )
    .map(|_| true)
    .map_err(|e| e.to_string())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_typed_batch<T>(
    conn: &Connection,
    profile_id: &str,
    v: &Value,
    keys: &[&str],
    table: &str,
    prefix: &str,
    validate: impl Fn(T) -> Result<T, String>,
    get_id: impl Fn(&T) -> String,
    set_id: impl Fn(&mut T, String),
    dedup_of: impl Fn(&T) -> String,
    sort_of: impl Fn(&T) -> String,
) -> BatchOutcome
where
    T: serde::de::DeserializeOwned + serde::Serialize,
{
    let mut out = BatchOutcome {
        accepted: 0,
        skipped_duplicates: 0,
        rejected: Vec::new(),
    };
    for (index, item) in batch_items(v, keys).into_iter().enumerate() {
        match serde_json::from_value::<T>(item.clone()) {
            Ok(raw) => match validate(raw) {
                Ok(mut rec) => {
                    let dedup = dedup_of(&rec);
                    let id = health_row_id(prefix, &get_id(&rec), &dedup);
                    set_id(&mut rec, id.clone());
                    match insert_typed(conn, table, profile_id, &id, &dedup, &sort_of(&rec), &rec) {
                        Ok(true) => out.accepted += 1,
                        Ok(false) => out.skipped_duplicates += 1,
                        Err(e) => out.rejected.push(json!({"index": index, "error": e})),
                    }
                }
                Err(e) => out.rejected.push(json!({"index": index, "error": e})),
            },
            Err(e) => out
                .rejected
                .push(json!({"index": index, "error": e.to_string()})),
        }
    }
    out
}

pub(crate) fn apply_assessment_batch(
    conn: &Connection,
    profile_id: &str,
    v: &Value,
) -> BatchOutcome {
    apply_typed_batch(
        conn,
        profile_id,
        v,
        &["assessments", "mental_assessments"],
        "health_assessments",
        "asm",
        validate_assessment,
        |r| r.id.clone(),
        |r, id| r.id = id,
        fitness_core::MentalAssessment::dedup_key,
        |r| r.taken_at.clone(),
    )
}
pub(crate) fn apply_medication_batch(
    conn: &Connection,
    profile_id: &str,
    v: &Value,
) -> BatchOutcome {
    apply_typed_batch(
        conn,
        profile_id,
        v,
        &["medications"],
        "medications",
        "med",
        validate_medication,
        |r| r.id.clone(),
        |r, id| r.id = id,
        fitness_core::Medication::dedup_key,
        |r| r.name.clone(),
    )
}
pub(crate) fn apply_dose_batch(conn: &Connection, profile_id: &str, v: &Value) -> BatchOutcome {
    apply_typed_batch(
        conn,
        profile_id,
        v,
        &["medication_doses", "doses"],
        "medication_doses",
        "dose",
        validate_dose,
        |r| r.id.clone(),
        |r, id| r.id = id,
        fitness_core::MedicationDose::dedup_key,
        |r| r.taken_at.clone(),
    )
}
pub(crate) fn apply_lab_batch(conn: &Connection, profile_id: &str, v: &Value) -> BatchOutcome {
    apply_typed_batch(
        conn,
        profile_id,
        v,
        &["labs", "lab_results"],
        "health_labs",
        "lab",
        validate_lab,
        |r| r.id.clone(),
        |r, id| r.id = id,
        fitness_core::LabResult::dedup_key,
        |r| r.taken_at.clone(),
    )
}
pub(crate) fn apply_sensor_batch(conn: &Connection, profile_id: &str, v: &Value) -> BatchOutcome {
    apply_typed_batch(
        conn,
        profile_id,
        v,
        &["sensor_records", "records"],
        "sensor_records",
        "sen",
        validate_sensor_record,
        |r| r.id.clone(),
        |r, id| r.id = id,
        fitness_core::SensorRecord::dedup_key,
        |r| r.start_at.clone(),
    )
}
pub(crate) fn apply_goal_batch(conn: &Connection, profile_id: &str, v: &Value) -> BatchOutcome {
    apply_typed_batch(
        conn,
        profile_id,
        v,
        &["goals", "health_goals"],
        "health_goals",
        "goal",
        validate_goal,
        |r| r.id.clone(),
        |r, id| r.id = id,
        fitness_core::HealthGoal::dedup_key,
        |r| r.kind.clone(),
    )
}

pub(crate) fn delete_typed(
    conn: &Connection,
    table: &str,
    profile_id: &str,
    id: &str,
) -> Result<bool, ApiError> {
    let sql = format!("DELETE FROM {table} WHERE profile_id=?1 AND id=?2");
    match conn.execute(&sql, params![profile_id, id]) {
        Ok(n) if n > 0 => Ok(true),
        Ok(_) => Ok(false),
        Err(e) => Err(err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string())),
    }
}

pub(crate) fn batch_json(out: &BatchOutcome) -> Json<Value> {
    Json(
        json!({"accepted": out.accepted, "skipped_duplicates": out.skipped_duplicates, "rejected": out.rejected}),
    )
}
