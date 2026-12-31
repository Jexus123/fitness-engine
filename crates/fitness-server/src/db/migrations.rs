use rusqlite::Connection;

pub(crate) fn table_column_names(conn: &Connection, table: &str) -> Vec<String> {
    let Ok(mut stmt) = conn.prepare(&format!("PRAGMA table_info({table})")) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(1)) else {
        return Vec::new();
    };
    rows.filter_map(std::result::Result::ok).collect()
}

/// v1 baseline schema: the exact v0.10 `CREATE TABLE IF NOT EXISTS`
/// statements, so a fresh database is created at the v0.10 shape and a
/// genuine v0.10 database file is a no-op here (FND-10).
const BASELINE_SQL: &str = r#"CREATE TABLE IF NOT EXISTS exercises (
            id TEXT PRIMARY KEY, name TEXT NOT NULL, primary_muscle TEXT NOT NULL,
            secondary_json TEXT NOT NULL DEFAULT '[]', equipment_json TEXT NOT NULL DEFAULT '{\"kind\":\"body_weight\"}',
            body_part TEXT NOT NULL DEFAULT '', category TEXT NOT NULL DEFAULT '',
            instructions_json TEXT NOT NULL DEFAULT '[]', custom INTEGER NOT NULL DEFAULT 0, media_ref TEXT, owner_profile_id TEXT NOT NULL DEFAULT '');
         CREATE TABLE IF NOT EXISTS sessions (
            id TEXT PRIMARY KEY, date TEXT NOT NULL, title TEXT NOT NULL, data TEXT NOT NULL,
            profile_id TEXT NOT NULL DEFAULT 'local');
         CREATE TABLE IF NOT EXISTS activities (
            profile_id TEXT NOT NULL DEFAULT 'local', date TEXT NOT NULL, move_kcal REAL NOT NULL DEFAULT 0, exercise_min REAL NOT NULL DEFAULT 0,
            stand_hours REAL NOT NULL DEFAULT 0, steps INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(profile_id, date));
         CREATE TABLE IF NOT EXISTS body_weights (
            profile_id TEXT NOT NULL DEFAULT 'local', date TEXT NOT NULL, weight_kg REAL NOT NULL, note TEXT NOT NULL DEFAULT '',
            PRIMARY KEY(profile_id, date));
         CREATE TABLE IF NOT EXISTS users (
            id TEXT PRIMARY KEY, email TEXT NOT NULL UNIQUE, display_name TEXT NOT NULL DEFAULT '',
            password_hash TEXT NOT NULL, created_at TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS credentials (
            id TEXT PRIMARY KEY, user_id TEXT NOT NULL, kind TEXT NOT NULL, credential_id TEXT UNIQUE,
            public_key TEXT NOT NULL DEFAULT '', sign_count INTEGER NOT NULL DEFAULT 0,
            transports_json TEXT NOT NULL DEFAULT '[]', created_at TEXT NOT NULL, last_used_at TEXT);
         CREATE TABLE IF NOT EXISTS auth_sessions (
            token_hash TEXT PRIMARY KEY, user_id TEXT NOT NULL, created_at INTEGER NOT NULL, expires_at INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS sync_docs (
            profile_id TEXT NOT NULL, doc_id TEXT NOT NULL, revision INTEGER NOT NULL, deleted INTEGER NOT NULL DEFAULT 0,
            updated_at TEXT NOT NULL DEFAULT '', data TEXT NOT NULL, PRIMARY KEY(profile_id, doc_id));
         CREATE TABLE IF NOT EXISTS health_samples (
            profile_id TEXT NOT NULL DEFAULT 'local', id TEXT NOT NULL,
            kind TEXT NOT NULL, start_at TEXT NOT NULL, end_at TEXT NOT NULL,
            value REAL NOT NULL, value2 REAL, unit TEXT NOT NULL DEFAULT '',
            source TEXT NOT NULL DEFAULT '', external_id TEXT, note TEXT NOT NULL DEFAULT '',
            dedup_key TEXT NOT NULL DEFAULT '', PRIMARY KEY(profile_id, id));
         CREATE INDEX IF NOT EXISTS idx_health_samples_profile ON health_samples(profile_id, kind, start_at);
         CREATE INDEX IF NOT EXISTS idx_health_samples_dedup ON health_samples(profile_id, dedup_key);
         CREATE TABLE IF NOT EXISTS health_sleep_sessions (
            profile_id TEXT NOT NULL DEFAULT 'local', id TEXT NOT NULL,
            start_at TEXT NOT NULL, end_at TEXT NOT NULL,
            source TEXT NOT NULL DEFAULT '', external_id TEXT, note TEXT NOT NULL DEFAULT '',
            stages_json TEXT NOT NULL DEFAULT '[]', dedup_key TEXT NOT NULL DEFAULT '',
            is_nap INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY(profile_id, id));
         CREATE INDEX IF NOT EXISTS idx_health_sleep_profile ON health_sleep_sessions(profile_id, start_at);
         CREATE TABLE IF NOT EXISTS health_workouts (
            profile_id TEXT NOT NULL DEFAULT 'local', id TEXT NOT NULL,
            activity_type TEXT NOT NULL, start_at TEXT NOT NULL, end_at TEXT NOT NULL,
            source TEXT NOT NULL DEFAULT '', external_id TEXT,
            energy_kcal REAL, distance_m REAL, avg_heart_rate_bpm REAL, max_heart_rate_bpm REAL, rpe REAL,
            note TEXT NOT NULL DEFAULT '', dedup_key TEXT NOT NULL DEFAULT '',
            PRIMARY KEY(profile_id, id));
         CREATE INDEX IF NOT EXISTS idx_health_workouts_profile ON health_workouts(profile_id, start_at);
         CREATE TABLE IF NOT EXISTS health_characteristics (
            profile_id TEXT PRIMARY KEY, data_json TEXT NOT NULL DEFAULT '{}');
         CREATE TABLE IF NOT EXISTS health_assessments (
            profile_id TEXT NOT NULL DEFAULT 'local', id TEXT NOT NULL, dedup_key TEXT NOT NULL DEFAULT '',
            sort_at TEXT NOT NULL DEFAULT '', data_json TEXT NOT NULL DEFAULT '{}', PRIMARY KEY(profile_id, id));
         CREATE INDEX IF NOT EXISTS idx_health_assessments_profile ON health_assessments(profile_id, sort_at);
         CREATE TABLE IF NOT EXISTS medications (
            profile_id TEXT NOT NULL DEFAULT 'local', id TEXT NOT NULL, dedup_key TEXT NOT NULL DEFAULT '',
            sort_at TEXT NOT NULL DEFAULT '', data_json TEXT NOT NULL DEFAULT '{}', PRIMARY KEY(profile_id, id));
         CREATE INDEX IF NOT EXISTS idx_medications_profile ON medications(profile_id, sort_at);
         CREATE TABLE IF NOT EXISTS medication_doses (
            profile_id TEXT NOT NULL DEFAULT 'local', id TEXT NOT NULL, dedup_key TEXT NOT NULL DEFAULT '',
            sort_at TEXT NOT NULL DEFAULT '', data_json TEXT NOT NULL DEFAULT '{}', PRIMARY KEY(profile_id, id));
         CREATE INDEX IF NOT EXISTS idx_medication_doses_profile ON medication_doses(profile_id, sort_at);
         CREATE TABLE IF NOT EXISTS health_labs (
            profile_id TEXT NOT NULL DEFAULT 'local', id TEXT NOT NULL, dedup_key TEXT NOT NULL DEFAULT '',
            sort_at TEXT NOT NULL DEFAULT '', data_json TEXT NOT NULL DEFAULT '{}', PRIMARY KEY(profile_id, id));
         CREATE INDEX IF NOT EXISTS idx_health_labs_profile ON health_labs(profile_id, sort_at);
         CREATE TABLE IF NOT EXISTS sensor_records (
            profile_id TEXT NOT NULL DEFAULT 'local', id TEXT NOT NULL, dedup_key TEXT NOT NULL DEFAULT '',
            sort_at TEXT NOT NULL DEFAULT '', data_json TEXT NOT NULL DEFAULT '{}', PRIMARY KEY(profile_id, id));
         CREATE INDEX IF NOT EXISTS idx_sensor_records_profile ON sensor_records(profile_id, sort_at);
         CREATE TABLE IF NOT EXISTS health_goals (
            profile_id TEXT NOT NULL DEFAULT 'local', id TEXT NOT NULL, dedup_key TEXT NOT NULL DEFAULT '',
            sort_at TEXT NOT NULL DEFAULT '', data_json TEXT NOT NULL DEFAULT '{}', PRIMARY KEY(profile_id, id));
         CREATE INDEX IF NOT EXISTS idx_health_goals_profile ON health_goals(profile_id, sort_at);
         CREATE TABLE IF NOT EXISTS ring_goals (
            profile_id TEXT PRIMARY KEY, data_json TEXT NOT NULL DEFAULT '{}');"#;

fn apply_v1(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(BASELINE_SQL).map_err(|e| e.to_string())
}

fn apply_v2_legacy_columns(conn: &Connection) -> Result<(), String> {
    // Migrate DBs created before the media list existed.
    {
        let mut stmt = conn
            .prepare("PRAGMA table_info(exercises)")
            .map_err(|e| e.to_string())?;
        let cols: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(1))
            .map_err(|e| e.to_string())?
            .filter_map(std::result::Result::ok)
            .collect();
        if !cols.iter().any(|c| c == "media_json") {
            conn.execute(
                "ALTER TABLE exercises ADD COLUMN media_json TEXT NOT NULL DEFAULT '[]'",
                [],
            )
            .map_err(|e| e.to_string())?;
        }
        if !cols.iter().any(|c| c == "owner_profile_id") {
            conn.execute(
                "ALTER TABLE exercises ADD COLUMN owner_profile_id TEXT NOT NULL DEFAULT ''",
                [],
            )
            .map_err(|e| e.to_string())?;
        }
    }
    // v0.10 migration: session-RPE on health workouts (TRIMP fallback).
    if !table_column_names(conn, "health_workouts")
        .iter()
        .any(|c| c == "rpe")
    {
        conn.execute("ALTER TABLE health_workouts ADD COLUMN rpe REAL", [])
            .map_err(|e| e.to_string())?;
    }
    // v0.3 migrations: pre-account rows keep working under the legacy
    // profile 'local' until an authenticated user claims them
    // (POST /api/auth/claim-legacy). Nothing is dropped or rewritten.
    if !table_column_names(conn, "sessions")
        .iter()
        .any(|c| c == "profile_id")
    {
        conn.execute(
            "ALTER TABLE sessions ADD COLUMN profile_id TEXT NOT NULL DEFAULT 'local'",
            [],
        )
        .map_err(|e| e.to_string())?;
    }
    let _ = conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_sessions_profile ON sessions(profile_id, date)",
        [],
    );
    if !table_column_names(conn, "body_weights")
        .iter()
        .any(|c| c == "profile_id")
    {
        conn.execute_batch(
            "CREATE TABLE body_weights_new (
                profile_id TEXT NOT NULL DEFAULT 'local', date TEXT NOT NULL, weight_kg REAL NOT NULL,
                note TEXT NOT NULL DEFAULT '', PRIMARY KEY(profile_id, date));
             INSERT OR IGNORE INTO body_weights_new (profile_id,date,weight_kg,note)
                SELECT 'local', date, weight_kg, note FROM body_weights;
             DROP TABLE body_weights;
             ALTER TABLE body_weights_new RENAME TO body_weights;",
        )
        .map_err(|e| e.to_string())?;
    }
    if !table_column_names(conn, "activities")
        .iter()
        .any(|c| c == "profile_id")
    {
        conn.execute_batch(
            "CREATE TABLE activities_new (
                profile_id TEXT NOT NULL DEFAULT 'local', date TEXT NOT NULL, move_kcal REAL NOT NULL DEFAULT 0,
                exercise_min REAL NOT NULL DEFAULT 0, stand_hours REAL NOT NULL DEFAULT 0, steps INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY(profile_id, date));
             INSERT OR IGNORE INTO activities_new (profile_id,date,move_kcal,exercise_min,stand_hours,steps)
                SELECT 'local', date, move_kcal, exercise_min, stand_hours, steps FROM activities;
             DROP TABLE activities;
             ALTER TABLE activities_new RENAME TO activities;",
        )
        .map_err(|e| e.to_string())?;
    }
    // v0.8 migration: sleep nap flag on pre-v0.8 databases.
    if !table_column_names(conn, "health_sleep_sessions")
        .iter()
        .any(|c| c == "is_nap")
    {
        conn.execute(
            "ALTER TABLE health_sleep_sessions ADD COLUMN is_nap INTEGER NOT NULL DEFAULT 0",
            [],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn apply_v3_v011_security(conn: &Connection) -> Result<(), String> {
    // SEC-03 session hardening columns.
    let cols = table_column_names(conn, "auth_sessions");
    for (name, ddl) in [
        (
            "last_seen_at",
            "ALTER TABLE auth_sessions ADD COLUMN last_seen_at INTEGER NOT NULL DEFAULT 0",
        ),
        (
            "device_label",
            "ALTER TABLE auth_sessions ADD COLUMN device_label TEXT NOT NULL DEFAULT ''",
        ),
        (
            "ip_prefix",
            "ALTER TABLE auth_sessions ADD COLUMN ip_prefix TEXT NOT NULL DEFAULT ''",
        ),
    ] {
        if !cols.iter().any(|c| c == name) {
            conn.execute(ddl, []).map_err(|e| e.to_string())?;
        }
    }
    let _ = conn.execute(
        "UPDATE auth_sessions SET last_seen_at=created_at WHERE last_seen_at=0",
        [],
    );
    // SEC-02 persisted per-email auth lockout counters.
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS auth_lockouts (
            email TEXT PRIMARY KEY, attempts_json TEXT NOT NULL DEFAULT '[]',
            updated_at INTEGER NOT NULL DEFAULT 0);",
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn apply_v4_lockout_per_ip(conn: &Connection) -> Result<(), String> {
    // SEC-02 (item 15): lockout rows are keyed per (email, ip_prefix)
    // with a ''-prefix global-ceiling row per email. Rebuild the v3
    // email-only table, carrying existing stamps into the global row.
    if table_column_names(conn, "auth_lockouts")
        .iter()
        .any(|c| c == "ip_prefix")
    {
        return Ok(());
    }
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS auth_lockouts_new (
            email TEXT NOT NULL, ip_prefix TEXT NOT NULL DEFAULT '',
            attempts_json TEXT NOT NULL DEFAULT '[]',
            updated_at INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (email, ip_prefix));
         INSERT OR IGNORE INTO auth_lockouts_new (email, ip_prefix, attempts_json, updated_at)
            SELECT email, '', attempts_json, updated_at FROM auth_lockouts;
         DROP TABLE auth_lockouts;
         ALTER TABLE auth_lockouts_new RENAME TO auth_lockouts;",
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Ordered migration steps applied by [`run`]: (version, name, apply).
#[allow(clippy::type_complexity)]
const MIGRATIONS: &[(i64, &str, fn(&Connection) -> Result<(), String>)] = &[
    (1, "baseline_v010", apply_v1),
    (2, "legacy_columns", apply_v2_legacy_columns),
    (3, "v011_security", apply_v3_v011_security),
    (4, "lockout_per_ip", apply_v4_lockout_per_ip),
];

/// Run every pending migration in order, recording each applied
/// version in `schema_migrations(version INTEGER PRIMARY KEY,
/// applied_at TEXT)` (FND-10). Runs at startup inside `Db::open`;
/// a v0.10 database file opens with all rows intact and gains the
/// v0.11 columns. Each step is itself idempotent (IF NOT EXISTS /
/// column checks), so a crash mid-run is safe to retry.
pub fn run(conn: &mut Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL DEFAULT '')",
    )
    .map_err(|e| e.to_string())?;
    let applied: std::collections::HashSet<i64> = {
        let mut stmt = conn
            .prepare("SELECT version FROM schema_migrations")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| row.get::<_, i64>(0))
            .map_err(|e| e.to_string())?;
        rows.filter_map(std::result::Result::ok).collect()
    };
    for (version, _name, apply) in MIGRATIONS {
        if applied.contains(version) {
            continue;
        }
        // Item 6: each migration AND its schema_migrations insert run
        // in ONE transaction — a crash mid-migration leaves no
        // half-applied version recorded.
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        apply(&tx)?;
        tx.execute(
            "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
            rusqlite::params![version, crate::common::now_unix().to_string()],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
    }
    Ok(())
}
