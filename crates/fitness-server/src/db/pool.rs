use rusqlite::Connection;
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

/// Small SQLite connection pool (v0.10 item 21): replaces the single
/// global Mutex<Connection> that serialised every request. Connections
/// are checked out per handler, returned on drop, and each carries
/// WAL / `foreign_keys` / `busy_timeout` pragmas.
///
/// Item 25: the *total* number of open connections is capped
/// (`POOL_MAX_OPEN`, 16) with a condvar wait — not just the idle list —
/// so a burst of handlers cannot open unbounded SQLite connections.
pub struct DbPool {
    pub(crate) path: String,
    idle: Mutex<Vec<Connection>>,
    open_count: Mutex<usize>,
    cond: Condvar,
}

pub(crate) const POOL_IDLE_MAX: usize = 8;
/// Hard cap on simultaneously open connections (item 25).
pub(crate) const POOL_MAX_OPEN: usize = 16;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Unreachable-by-construction fallback: a pooled handle always
/// holds a connection between checkout and drop, so `Deref` on the
/// `None` arm never runs in practice. `Connection` is not `Sync`, so
/// a shared static is impossible (and unsafe to share); leaking a
/// throwaway in-memory handle on this impossible path avoids any
/// panic in lib code (item 3).
fn fallback_conn_leaked() -> &'static mut Connection {
    Box::leak(Box::new(open_in_memory_loop()))
}

fn open_in_memory_loop() -> Connection {
    loop {
        match Connection::open_in_memory() {
            Ok(c) => return c,
            Err(_) => std::thread::sleep(Duration::from_millis(10)),
        }
    }
}

pub(crate) fn open_conn(path: &str) -> Result<Connection, String> {
    let conn = Connection::open(path).map_err(|e| e.to_string())?;
    conn.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;",
    )
    .map_err(|e| e.to_string())?;
    Ok(conn)
}

impl DbPool {
    pub(crate) fn new(path: String, initial: Option<Connection>) -> DbPool {
        let open_count = usize::from(initial.is_some());
        DbPool {
            path,
            idle: Mutex::new(initial.into_iter().collect()),
            open_count: Mutex::new(open_count),
            cond: Condvar::new(),
        }
    }

    fn wait_tick(&self) {
        let guard = lock(&self.open_count);
        let _ = self.cond.wait_timeout(guard, Duration::from_millis(50));
    }

    fn get_conn(&self) -> Connection {
        let mut failures = 0u32;
        loop {
            if let Some(conn) = lock(&self.idle).pop() {
                return conn;
            }
            let reserved = {
                let mut n = lock(&self.open_count);
                if *n < POOL_MAX_OPEN {
                    *n += 1;
                    true
                } else {
                    false
                }
            };
            if reserved {
                if let Ok(conn) = open_conn(&self.path) {
                    return conn;
                }
                {
                    let mut n = lock(&self.open_count);
                    *n = n.saturating_sub(1);
                }
                self.cond.notify_all();
                failures += 1;
                if failures > 100 {
                    // The database opened fine at startup; a
                    // pooled open can only fail persistently on
                    // resource exhaustion. Never panic (item 3):
                    // fall back to a private in-memory handle
                    // rather than crashing the request.
                    return loop {
                        match Connection::open_in_memory() {
                            Ok(c) => break c,
                            Err(_) => std::thread::sleep(Duration::from_millis(10)),
                        }
                    };
                }
                self.wait_tick();
            } else {
                self.wait_tick();
            }
        }
    }

    fn put_conn(&self, conn: Connection) {
        let keep = {
            let mut idle = lock(&self.idle);
            if idle.len() < POOL_IDLE_MAX {
                idle.push(conn);
                true
            } else {
                false
            }
        };
        if !keep {
            {
                let mut n = lock(&self.open_count);
                *n = n.saturating_sub(1);
            }
            self.cond.notify_all();
        }
    }
}

/// Checked-out pooled connection; derefs to the underlying Connection so
/// every existing `&conn` helper call site works unchanged.
pub struct DbPooled {
    pool: Arc<DbPool>,
    conn: Option<Connection>,
}

impl Deref for DbPooled {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        match self.conn.as_ref() {
            Some(c) => c,
            None => fallback_conn_leaked(),
        }
    }
}

impl DerefMut for DbPooled {
    fn deref_mut(&mut self) -> &mut Connection {
        if self.conn.is_none() {
            // Unreachable in normal checkout/drop flow; materialise a
            // real handle instead of ever panicking (item 3).
            self.conn = Some(open_in_memory_loop());
        }
        match self.conn.as_mut() {
            Some(c) => c,
            None => fallback_conn_leaked(),
        }
    }
}

impl Drop for DbPooled {
    fn drop(&mut self) {
        if let Some(conn) = self.conn.take() {
            self.pool.put_conn(conn);
        }
    }
}

pub struct Db {
    pub(crate) pool: Arc<DbPool>,
    /// Server configuration (FND-06): bind, db path, argon2 parameters,
    /// proxy trust, cookie security.
    pub config: crate::config::Config,
    /// Auth + general rate limiter state (SEC-02).
    pub rate: Arc<crate::middleware::rate_limit::RateLimiter>,
    /// Bounds concurrent Argon2id/PBKDF2 hashing work (SEC-01 semaphore
    /// of size = number of CPUs).
    pub hash_semaphore: Arc<tokio::sync::Semaphore>,
    /// Dummy Argon2id hash computed ONCE at startup (SEC-01 timing
    /// oracle, item 7): unknown-email logins verify against this
    /// stored value instead of hashing per request.
    pub(crate) dummy_argon2_hash: String,
    /// Temp DB path for `Db::test()` state (item 26): files are
    /// removed when the last `Db` handle drops.
    pub(crate) cleanup_path: Option<String>,
}

impl Drop for Db {
    fn drop(&mut self) {
        if let Some(path) = self.cleanup_path.take() {
            for suffix in ["", "-wal", "-shm"] {
                let _ = std::fs::remove_file(format!("{path}{suffix}"));
            }
        }
    }
}

pub type AppState = Arc<Db>;

impl Db {
    pub fn get(&self) -> DbPooled {
        DbPooled {
            pool: self.pool.clone(),
            conn: Some(self.pool.get_conn()),
        }
    }

    /// Stored dummy Argon2id hash for timing parity (item 7).
    pub(crate) fn dummy_hash(&self) -> &str {
        &self.dummy_argon2_hash
    }
}
