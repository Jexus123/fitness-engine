//! Database layer (FND-07): connection pool (pool), versioned schema
//! migrations (migrations, FND-10), and per-domain repositories
//! (users, exercises, sessions, sync_docs, health_repo).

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
use std::sync::{Arc, Mutex};

impl Db {
    /// Open (creating if needed) the database at `config.db_path`, run
    /// all pending migrations in order (FND-10), seed the exercise
    /// catalogue on an empty database, and build the shared state.
    pub fn open(config: &Config) -> Result<AppState, String> {
        let conn = Connection::open(&config.db_path).map_err(|e| e.to_string())?;
        migrations::run(&conn)?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;",
        )
        .map_err(|e| e.to_string())?;
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM exercises", [], |r| r.get(0))
            .unwrap_or(0);
        if count == 0 {
            for ex in fitness_core::seed_catalog() {
                let _ = exercises::insert_exercise_new(&conn, &ex, "");
            }
        }
        let cpus = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2);
        Ok(Arc::new(Db {
            pool: Arc::new(DbPool {
                path: config.db_path.clone(),
                idle: Mutex::new(vec![conn]),
            }),
            config: config.clone(),
            rate: Arc::new(crate::middleware::rate_limit::RateLimiter::new()),
            hash_semaphore: Arc::new(tokio::sync::Semaphore::new(cpus.max(1))),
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
            let _ = std::fs::remove_file(format!("{}{}", path_str, suffix));
        }
        let config = Config::test_for(path_str);
        Db::open(&config).expect("test database opens")
    }
}
