use rusqlite::Connection;
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Mutex};

/// Small SQLite connection pool (v0.10 item 21): replaces the single
/// global Mutex<Connection> that serialised every request. Connections
/// are checked out per handler, returned on drop, and each carries
/// WAL / foreign_keys / busy_timeout pragmas.
pub struct DbPool {
    pub(crate) path: String,
    pub(crate) idle: Mutex<Vec<Connection>>,
}

pub(crate) const POOL_IDLE_MAX: usize = 8;

pub(crate) fn open_conn(path: &str) -> Connection {
    let conn = Connection::open(path).expect("open db connection");
    conn.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;",
    )
    .expect("apply sqlite pragmas");
    conn
}

impl DbPool {
    fn get_conn(&self) -> Connection {
        if let Some(conn) = self.idle.lock().unwrap().pop() {
            return conn;
        }
        open_conn(&self.path)
    }
    fn put_conn(&self, conn: Connection) {
        let mut idle = self.idle.lock().unwrap();
        if idle.len() < POOL_IDLE_MAX {
            idle.push(conn);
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
        self.conn.as_ref().expect("pooled connection present")
    }
}

impl DerefMut for DbPooled {
    fn deref_mut(&mut self) -> &mut Connection {
        self.conn.as_mut().expect("pooled connection present")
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
}
pub type AppState = Arc<Db>;

impl Db {
    pub fn get(&self) -> DbPooled {
        DbPooled {
            pool: self.pool.clone(),
            conn: Some(self.pool.get_conn()),
        }
    }
}
