use crate::common::{err, ApiError};
use crate::db::sync_docs::{load_sync_doc, save_sync_doc};
use crate::db::AppState;
use crate::middleware::auth::{auth_user, authorize_doc_profile};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use fitness_core::{merge_docs, merge_field_level, SyncDoc};
use rusqlite::params;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
pub(crate) struct SyncMergePayload {
    local: SyncDoc,
    remote: SyncDoc,
}

pub(crate) async fn sync_merge(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(p): Json<SyncMergePayload>,
) -> Result<Json<Value>, ApiError> {
    let uid = {
        let conn = db.get();
        auth_user(&conn, &headers)?.id
    };
    authorize_doc_profile(&uid, &p.local.profile_id)?;
    authorize_doc_profile(&uid, &p.remote.profile_id)?;
    match merge_docs(p.local, p.remote) {
        Ok(merged) => Ok(Json(json!({"merged": merged}))),
        Err(conflict) => Err(ApiError(
            StatusCode::CONFLICT,
            HeaderMap::new(),
            Json(json!({"conflict": conflict})),
        )),
    }
}

#[derive(Deserialize)]
pub(crate) struct SyncFieldMergePayload {
    base: SyncDoc,
    local: SyncDoc,
    remote: SyncDoc,
}

pub(crate) async fn sync_merge_field(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(p): Json<SyncFieldMergePayload>,
) -> Result<Json<Value>, ApiError> {
    let uid = {
        let conn = db.get();
        auth_user(&conn, &headers)?.id
    };
    authorize_doc_profile(&uid, &p.local.profile_id)?;
    authorize_doc_profile(&uid, &p.remote.profile_id)?;
    authorize_doc_profile(&uid, &p.base.profile_id)?;
    match merge_field_level(&p.base, p.local, p.remote) {
        Ok(merged) => Ok(Json(json!({"merged": merged}))),
        Err(conflict) => Err(ApiError(
            StatusCode::CONFLICT,
            HeaderMap::new(),
            Json(json!({"conflict": conflict})),
        )),
    }
}

#[derive(Deserialize)]
pub(crate) struct PairingPayload {
    material: String,
    #[serde(default)]
    counter: u64,
}

pub(crate) async fn pairing_handler(
    State(db): State<AppState>,
    headers: HeaderMap,
    Json(p): Json<PairingPayload>,
) -> Result<Json<Value>, ApiError> {
    {
        let conn = db.get();
        auth_user(&conn, &headers)?;
    }
    Ok(Json(
        json!({"code": fitness_core::generate_pairing_code(&p.material, p.counter)}),
    ))
}

// Stored per-profile sync docs behind the merge contract: a PUT merges
// against the stored revision (409-style conflict returns both sides),
// a GET returns only the caller's own document.
pub(crate) async fn sync_put_doc(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(mut doc): Json<SyncDoc>,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    doc.id.clone_from(&id);
    if doc.profile_id.is_empty() {
        doc.profile_id.clone_from(&user.id);
    }
    authorize_doc_profile(&user.id, &doc.profile_id)?;
    let stored = match load_sync_doc(&conn, &user.id, &id) {
        Some(existing) => match merge_docs(existing, doc) {
            Ok(m) => m,
            Err(conflict) => {
                return Err(ApiError(
                    StatusCode::CONFLICT,
                    HeaderMap::new(),
                    Json(json!({"conflict": conflict})),
                ))
            }
        },
        None => doc,
    };
    save_sync_doc(&conn, &stored)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    Ok(Json(json!({"stored": stored})))
}

pub(crate) async fn sync_get_doc(
    State(db): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    match load_sync_doc(&conn, &user.id, &id) {
        Some(doc) => Ok(Json(json!(doc))),
        None => Err(err(StatusCode::NOT_FOUND, "sync doc not found")),
    }
}

pub(crate) async fn sync_list_docs(
    State(db): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let conn = db.get();
    let user = auth_user(&conn, &headers)?;
    let mut stmt = conn
        .prepare("SELECT data FROM sync_docs WHERE profile_id=?1 ORDER BY doc_id")
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    let rows = stmt
        .query_map(params![user.id], |row| row.get::<_, String>(0))
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    let docs: Vec<SyncDoc> = rows
        .filter_map(std::result::Result::ok)
        .filter_map(|s| serde_json::from_str(&s).ok())
        .collect();
    Ok(Json(json!({"count": docs.len(), "docs": docs})))
}

// ---------- Export / import ----------
