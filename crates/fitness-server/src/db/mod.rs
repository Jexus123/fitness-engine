//! Database layer (FND-07): connection pool (pool), versioned schema
//! migrations (migrations, FND-10), and per-domain repositories
//! (users, exercises, sessions, `sync_docs`, `health_repo`).

pub mod exercises;
pub mod health_repo;
pub mod migrations;
pub mod pool;
pub mod sessions;
pub mod sync_docs;
pub mod users;

pub use pool::{AppState, Db, DbPool};

use crate::config::Config;
use rusqlite::Connection;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

impl Db {
    /// Open (creating if needed) the database at `config.db_path`, run
    /// all pending migrations in order (FND-10), seed the exercise
    /// catalogue on an empty database, and build the shared state.
    pub fn open(config: &Config) -> Result<AppState, String> {
        if let Some(dir) = &config.data_dir {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        if config.log == "debug" {
            eprintln!(
                "fitness db: {} (config: {})",
                config.db_path, config.config_source
            );
        }
        let mut conn = Connection::open(&config.db_path).map_err(|e| e.to_string())?;
        // Item 25: WAL + busy_timeout BEFORE migrations, so the
        // migration writes are themselves WAL-journalled.
        conn.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;",
        )
        .map_err(|e| e.to_string())?;
        migrations::run(&mut conn)?;
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM exercises", [], |r| r.get(0))
            .unwrap_or(0);
        if count == 0 {
            for ex in fitness_core::seed_catalog() {
                let _ = exercises::insert_exercise_new(&conn, &ex, "");
            }
        }
        let cpus = std::thread::available_parallelism().map_or(2, std::num::NonZero::get);
        Ok(Arc::new(Db {
            pool: Arc::new(pool::DbPool::new(config.db_path.clone(), Some(conn))),
            config: config.clone(),
            rate: Arc::new(crate::middleware::rate_limit::RateLimiter::new()),
            hash_semaphore: Arc::new(tokio::sync::Semaphore::new(cpus.max(1))),
            // Item 7: computed once here, reused per unknown-email login.
            dummy_argon2_hash: fitness_core::dummy_argon2_hash(&config.argon2_params()),
            cleanup_path: None,
        }))
    }

    /// Test state on a fresh temporary database file (TST-01): each
    /// call gets its own migrated, seeded database, so tests are
    /// isolated. The file is left for the OS temp cleaner.
    pub fn test() -> AppState {
        static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "fitness-server-test-{}-{}.db",
            std::process::id(),
            n
        ));
        let path_str = path.to_string_lossy().to_string();
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{path_str}{suffix}"));
        }
        let config = Config::test_for(path_str.clone());
        // Test helper only: a failed open is a test-environment bug,
        // surfaced loudly instead of an expect in lib code (item 3).
        let mut state = match Db::open(&config) {
            Ok(s) => s,
            Err(e) => std::panic::panic_any(e),
        };
        if let Some(db) = Arc::get_mut(&mut state) {
            db.cleanup_path = Some(path_str);
        }
        state
    }
}
