use super::{
    chrono_today, create_exercise, delete_health_assessment, delete_health_dose,
    delete_health_goal, delete_health_lab, delete_health_medication, delete_health_sample,
    delete_health_sensor_record, delete_health_sleep, delete_health_workout, delete_session,
    export_handler, generate_plan_handler, get_exercise, get_health_characteristics,
    get_ring_goals_handler, get_routine, get_session, guided_complete, guided_routine,
    guided_start, health_import_json_handler, health_insights_handler, health_stats_handler,
    health_summary_handler, health_types_handler, health_zones_handler, import_full_handler, json,
    landmarks_handler, list_body_weight, list_exercises, list_health_assessments,
    list_health_doses, list_health_goals, list_health_labs, list_health_medications,
    list_health_samples, list_health_sensor_records, list_health_sleep, list_health_workouts,
    list_routines, list_sessions, medications_adherence, one_rm_tool_handler, patch_session,
    plates_handler, post_health_assessments, post_health_doses, post_health_goals,
    post_health_labs, post_health_medications, post_health_samples, post_health_sensor_records,
    post_health_sleep, post_health_workouts, progress_handler, progression_handler,
    put_health_characteristics, put_ring_goals_handler, resolve_schedule, rings_handler,
    routine_session_handler, save_activity, save_body_weight, save_session, update_session,
    warmup_handler, xen_capabilities_handler, xen_health_sample_collect_handler,
    xen_sensor_collect_handler, ActivityPayload, AdherenceQuery, ApiError, AppState,
    BodyWeightEntry, BodyWeightQuery, DateQuery, Exercise, ExerciseQuery, GuidedCompletePayload,
    GuidedRoutinePayload, HeaderMap, HealthCharacteristics, HealthDateQuery, HealthSamplesQuery,
    InsightsQuery, Json, LimitQuery, OneRmPayload, PatchSessionPayload, Path, PlanPayload,
    PlatesPayload, ProgressionPayload, Query, RoutineSessionPayload, SchedulePayload, Session,
    State, Value, WarmupPayload, WeeklyRingGoals, XenSampleCollectPayload, XenSensorCollectPayload,
    ZonesQuery,
};

fn tool(name: &str, description: &str, schema: Value, read_only: bool, destructive: bool) -> Value {
    let mut annotations = serde_json::Map::new();
    annotations.insert("readOnlyHint".to_string(), Value::Bool(read_only));
    annotations.insert("destructiveHint".to_string(), Value::Bool(destructive));
    annotations.insert("idempotentHint".to_string(), Value::Bool(!destructive));
    let mut m = serde_json::Map::new();
    m.insert("name".to_string(), Value::String(name.to_string()));
    m.insert(
        "description".to_string(),
        Value::String(description.to_string()),
    );
    m.insert("inputSchema".to_string(), schema);
    m.insert("annotations".to_string(), Value::Object(annotations));
    Value::Object(m)
}

fn obj(props: Value) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("type".to_string(), Value::String("object".to_string()));
    m.insert("properties".to_string(), props);
    m.insert("additionalProperties".to_string(), Value::Bool(true));
    Value::Object(m)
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

fn jres(r: Result<Json<Value>, ApiError>) -> Result<Value, String> {
    match r {
        Ok(Json(v)) => Ok(v),
        Err(ApiError(code, _, Json(v))) => {
            let msg = v
                .get("error")
                .and_then(|e| e.as_str())
                .unwrap_or("request failed");
            Err(format!("{code}: {msg}"))
        }
    }
}

fn typed<T>(v: &Value) -> Result<T, String>
where
    T: serde::de::DeserializeOwned,
{
    serde_json::from_value(v.clone()).map_err(|e| format!("invalid arguments: {e}"))
}

fn opt_str(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(|v| v.as_str())
        .map(std::string::ToString::to_string)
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

pub(crate) async fn mcp_call(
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
                        .filter_map(|x| x.as_str().map(std::string::ToString::to_string))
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
                    target_kg: args.get("target_kg").and_then(serde_json::Value::as_f64),
                    weekly_rate_kg: args
                        .get("weekly_rate_kg")
                        .and_then(serde_json::Value::as_f64),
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
                    age: args.get("age").and_then(serde_json::Value::as_f64),
                    hr_max: args.get("hr_max").and_then(serde_json::Value::as_f64),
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
                        .and_then(serde_json::Value::as_u64)
                        .map(|u| u as usize),
                    offset: args
                        .get("offset")
                        .and_then(serde_json::Value::as_u64)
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
                    days: args.get("days").and_then(serde_json::Value::as_i64),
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
        other => Err(format!("unknown tool {other:?} (see tools/list)")),
    }
}

// ---------- MCP: HTTP/JSON-RPC handler ----------
