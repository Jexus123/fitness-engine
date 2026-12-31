//! Application assembly (FND-07): [`build_app`] builds the full
//! router from shared state without binding a socket, so server
//! tests (TST-01) can drive it directly with `tower::ServiceExt`.
//!
//! Layer stack (outermost last in axum terms): security headers on
//! every response (SEC-06), then CSRF protection for cookie-auth
//! requests (SEC-04), a 1 MiB default body limit (SEC-07; the import
//! routes carry their own larger limits), and the general per-session
//! rate limiter for `/api` routes (SEC-02) closest to the handlers.

use crate::db::AppState;
use crate::routes::auth::{
    claim_legacy_handler, list_auth_sessions_handler, login_handler, logout_all_handler,
    logout_handler, me_handler, passkey_status_handler, register_handler,
};
use crate::routes::exercises::{
    create_exercise, generate_plan_handler, get_exercise, import_catalog, list_exercises,
    resolve_schedule,
};
use crate::routes::export::{export_handler, export_sessions_csv, import_full_handler};
use crate::routes::health::{
    apple_xml_handler, delete_health_sample, delete_health_sleep, delete_health_workout,
    get_health_characteristics, health, health_export_handler, health_import_json_handler,
    health_stats_handler, health_summary_handler, health_types_handler, list_health_samples,
    list_health_sleep, list_health_workouts, post_health_samples, post_health_sleep,
    post_health_workouts, put_health_characteristics,
};
use crate::routes::insights::{
    clinician_report_handler, delete_health_assessment, delete_health_dose, delete_health_goal,
    delete_health_lab, delete_health_medication, delete_health_sensor_record,
    health_insights_handler, health_zones_handler, list_health_assessments, list_health_doses,
    list_health_goals, list_health_labs, list_health_medications, list_health_sensor_records,
    medications_adherence, post_health_assessments, post_health_doses, post_health_goals,
    post_health_labs, post_health_medications, post_health_sensor_records,
};
use crate::routes::mcp::{
    mcp_handler, mcp_info_handler, xen_capabilities_handler, xen_health_sample_collect_handler,
    xen_sensor_collect_handler,
};
use crate::routes::progress::{
    get_ring_goals_handler, heatmap_handler, landmarks_handler, muscle_map_handler,
    one_rm_all_handler, one_rm_handler, progress_handler, progression_handler,
    put_ring_goals_handler, rings_handler, save_activity, structural_handler,
};
use crate::routes::routines::{
    get_routine, list_body_weight, list_routines, routine_session_handler, save_body_weight,
};
use crate::routes::sessions::{
    delete_session, get_session, guided_complete, guided_routine, guided_start, list_sessions,
    patch_session, save_session, update_session,
};
use crate::routes::sync::{
    pairing_handler, sync_get_doc, sync_list_docs, sync_merge, sync_merge_field, sync_put_doc,
};
use crate::routes::tools::{
    import_csv_handler, one_rm_tool_handler, plates_handler, warmup_handler,
};
use crate::routes::{app_js_handler, index_handler, manifest_handler, style_handler, sw_handler};
use axum::extract::DefaultBodyLimit;
use axum::routing::{delete, get, post};
use axum::Router;

/// Build the complete fitness-server router around `db` (FND-07).
/// Auth session routes additionally include the v0.11 session
/// management endpoints (SEC-03): list sessions and logout-all.
pub fn build_app(db: AppState) -> Router {
    let router = Router::new()
        .route("/", get(index_handler))
        .route("/index.html", get(index_handler))
        .route("/app.js", get(app_js_handler))
        .route("/style.css", get(style_handler))
        .route("/manifest.webmanifest", get(manifest_handler))
        .route("/sw.js", get(sw_handler))
        .route("/api/health", get(health))
        .route("/api/auth/register", post(register_handler))
        .route("/api/auth/login", post(login_handler))
        .route("/api/auth/logout", post(logout_handler))
        .route("/api/auth/me", get(me_handler))
        .route("/api/auth/claim-legacy", post(claim_legacy_handler))
        .route("/api/auth/passkey/status", get(passkey_status_handler))
        .route("/api/exercises", get(list_exercises).post(create_exercise))
        .route("/api/exercises/{id}", get(get_exercise))
        .route(
            "/api/catalog/import-opengym",
            post(import_catalog).layer(DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route("/api/plan/generate", post(generate_plan_handler))
        .route("/api/schedule/resolve", post(resolve_schedule))
        .route("/api/sessions", get(list_sessions).post(save_session))
        .route(
            "/api/sessions/{id}",
            get(get_session)
                .put(update_session)
                .patch(patch_session)
                .delete(delete_session),
        )
        .route("/api/guided/start", post(guided_start))
        .route("/api/guided/routine", post(guided_routine))
        .route("/api/guided/complete", post(guided_complete))
        .route("/api/routines", get(list_routines))
        .route("/api/routines/{id}", get(get_routine))
        .route("/api/routines/{id}/session", post(routine_session_handler))
        .route(
            "/api/body-weight",
            get(list_body_weight).post(save_body_weight),
        )
        .route("/api/progress/heatmap", get(heatmap_handler))
        .route("/api/progress/muscle-map", get(muscle_map_handler))
        .route("/api/progress/one-rm", get(one_rm_all_handler))
        .route("/api/progress/one-rm/{exercise_id}", get(one_rm_handler))
        .route("/api/progress/structural-balance", get(structural_handler))
        .route("/api/progression/advice", post(progression_handler))
        .route("/api/sync/merge", post(sync_merge))
        .route("/api/sync/merge-field", post(sync_merge_field))
        .route("/api/sync/pairing-code", post(pairing_handler))
        .route("/api/sync/docs", get(sync_list_docs))
        .route("/api/sync/docs/{id}", get(sync_get_doc).put(sync_put_doc))
        .route("/api/export", get(export_handler))
        .route("/api/export/sessions.csv", get(export_sessions_csv))
        .route(
            "/api/import/full",
            post(import_full_handler).layer(DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route("/api/activity", post(save_activity))
        .route("/api/rings", get(rings_handler))
        .route(
            "/api/rings/goals",
            get(get_ring_goals_handler).put(put_ring_goals_handler),
        )
        .route("/api/progress", get(progress_handler))
        .route("/api/landmarks", get(landmarks_handler))
        .route("/api/tools/plates", post(plates_handler))
        .route("/api/tools/one-rep-max", post(one_rm_tool_handler))
        .route("/api/tools/warmup", post(warmup_handler))
        .route(
            "/api/import/strong-hevy",
            post(import_csv_handler).layer(DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route("/api/health/types", get(health_types_handler))
        .route(
            "/api/health/samples",
            get(list_health_samples).post(post_health_samples),
        )
        .route("/api/health/samples/{id}", delete(delete_health_sample))
        .route(
            "/api/health/sleep",
            get(list_health_sleep).post(post_health_sleep),
        )
        .route("/api/health/sleep/{id}", delete(delete_health_sleep))
        .route(
            "/api/health/workouts",
            get(list_health_workouts).post(post_health_workouts),
        )
        .route("/api/health/workouts/{id}", delete(delete_health_workout))
        .route(
            "/api/health/characteristics",
            get(get_health_characteristics).put(put_health_characteristics),
        )
        .route("/api/health/summary", get(health_summary_handler))
        .route("/api/health/stats", get(health_stats_handler))
        .route("/api/health/export", get(health_export_handler))
        .route(
            "/api/health/import/json",
            post(health_import_json_handler).layer(DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route(
            "/api/health/import/apple-xml",
            post(apple_xml_handler).layer(DefaultBodyLimit::max(64 * 1024 * 1024)),
        )
        .route("/api/health/insights", get(health_insights_handler))
        .route("/api/health/zones", get(health_zones_handler))
        .route(
            "/api/health/clinician-report",
            get(clinician_report_handler),
        )
        .route(
            "/api/health/assessments",
            get(list_health_assessments).post(post_health_assessments),
        )
        .route(
            "/api/health/assessments/{id}",
            delete(delete_health_assessment),
        )
        .route(
            "/api/health/medications/adherence",
            get(medications_adherence),
        )
        .route(
            "/api/health/medications",
            get(list_health_medications).post(post_health_medications),
        )
        .route(
            "/api/health/medications/{id}",
            delete(delete_health_medication),
        )
        .route(
            "/api/health/medication-doses",
            get(list_health_doses).post(post_health_doses),
        )
        .route(
            "/api/health/medication-doses/{id}",
            delete(delete_health_dose),
        )
        .route(
            "/api/health/labs",
            get(list_health_labs).post(post_health_labs),
        )
        .route("/api/health/labs/{id}", delete(delete_health_lab))
        .route(
            "/api/health/sensor-records",
            get(list_health_sensor_records).post(post_health_sensor_records),
        )
        .route(
            "/api/health/sensor-records/{id}",
            delete(delete_health_sensor_record),
        )
        .route(
            "/api/health/goals",
            get(list_health_goals).post(post_health_goals),
        )
        .route("/api/health/goals/{id}", delete(delete_health_goal))
        .route("/api/xen/capabilities", get(xen_capabilities_handler))
        .route(
            "/api/xen/sensor-records/collect",
            post(xen_sensor_collect_handler),
        )
        .route(
            "/api/xen/health-samples/collect",
            post(xen_health_sample_collect_handler),
        )
        .route("/mcp", get(mcp_info_handler).post(mcp_handler))
        .route("/api/auth/sessions", get(list_auth_sessions_handler))
        .route("/api/auth/logout-all", post(logout_all_handler));

    let security_state = db.clone();
    let csrf_state = db.clone();
    let general_state = db.clone();
    router
        .with_state(db)
        .layer(axum::middleware::from_fn_with_state(
            general_state,
            crate::middleware::rate_limit::general_rate_middleware,
        ))
        .layer(DefaultBodyLimit::max(1024 * 1024))
        .layer(axum::middleware::from_fn_with_state(
            csrf_state,
            crate::middleware::auth::csrf_protect,
        ))
        .layer(axum::middleware::from_fn_with_state(
            security_state,
            crate::middleware::security::security_headers,
        ))
        // Outermost: validate JSON limits (SEC-07/item 23) before the
        // body-limit and CSRF layers see the request.
        .layer(axum::middleware::from_fn(
            crate::middleware::security::json_limits_middleware,
        ))
}
