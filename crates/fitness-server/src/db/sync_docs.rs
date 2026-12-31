use fitness_core::SyncDoc;
use rusqlite::{params, Connection, OptionalExtension};

pub(crate) fn load_sync_doc(conn: &Connection, profile_id: &str, doc_id: &str) -> Option<SyncDoc> {
    let data: String = conn
        .query_row(
            "SELECT data FROM sync_docs WHERE profile_id=?1 AND doc_id=?2",
            params![profile_id, doc_id],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .ok()
        .flatten()?;
    serde_json::from_str(&data).ok()
}

pub(crate) fn save_sync_doc(conn: &Connection, doc: &SyncDoc) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO sync_docs (profile_id,doc_id,revision,deleted,updated_at,data) VALUES (?1,?2,?3,?4,?5,?6)
         ON CONFLICT(profile_id,doc_id) DO UPDATE SET revision=excluded.revision, deleted=excluded.deleted, updated_at=excluded.updated_at, data=excluded.data",
        params![
            doc.profile_id,
            doc.id,
            doc.revision as i64,
            if doc.deleted { 1 } else { 0 },
            doc.updated_at,
            serde_json::to_string(doc).unwrap_or_default()
        ],
    )?;
    Ok(())
}
