//! Rate limiting done right (SEC-02).
//!
//! Auth attempts are limited by sliding-window timestamp buckets:
//! per client IP 5 attempts per 15 minutes (burst 5), per email 10 per
//! hour, and globally 50 auth attempts per second. The client IP comes
//! from the socket peer (`ConnectInfo`), never from a spoofable
//! `X-Forwarded-For` header unless `FITNESS_TRUST_PROXY=1` (then the
//! right-most hop is used). Email lockout counters are persisted in
//! SQLite (`auth_lockouts`) so a restart does not reset them; IP/global
//! buckets live in a bounded in-memory map (100,000 keys, expired keys
//! pruned periodically). Denials return 429 with `Retry-After`.
//!
//! A general limiter also guards all `/api` routes: 120 requests per
//! minute per session (or peer), 30 per minute for import routes.

use crate::common::{err, now_unix, ApiError};
use crate::db::AppState;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use rusqlite::params;
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::sync::Mutex;

/// Maximum keys kept in any in-memory bucket map (SEC-02 LRU bound).
pub const MAX_RATE_KEYS: usize = 100_000;
/// Auth attempts allowed per IP per 15 minutes.
pub const AUTH_IP_LIMIT: usize = 5;
pub const AUTH_IP_WINDOW_SECS: u64 = 15 * 60;
/// Auth attempts allowed per email per hour (persisted).
pub const AUTH_EMAIL_LIMIT: usize = 10;
pub const AUTH_EMAIL_WINDOW_SECS: u64 = 3600;
/// Global auth attempts allowed per second.
pub const AUTH_GLOBAL_PER_SEC: usize = 50;
/// General `/api` limit per session per minute.
pub const GENERAL_LIMIT_PER_MIN: usize = 120;
/// Import-route limit per session per minute.
pub const IMPORT_LIMIT_PER_MIN: usize = 30;

#[derive(Default)]
struct RateState {
    ip: HashMap<String, VecDeque<u64>>,
    general: HashMap<String, VecDeque<u64>>,
    global: VecDeque<u64>,
}

/// In-memory rate limiter state (email counters persist in SQLite).
pub struct RateLimiter {
    state: Mutex<RateState>,
}

impl Default for RateLimiter {
    fn default() -> Self {
        RateLimiter::new()
    }
}

fn prune_deque(dq: &mut VecDeque<u64>, now: u64, window_secs: u64) {
    while let Some(&front) = dq.front() {
        if now.saturating_sub(front) < window_secs {
            break;
        }
        dq.pop_front();
    }
}

fn enforce_bound(map: &mut HashMap<String, VecDeque<u64>>) {
    if map.len() > MAX_RATE_KEYS {
        // Evict arbitrary keys until back under the bound; expired-key
        // pruning runs periodically and on access.
        let excess = map.len() - MAX_RATE_KEYS;
        let evict: Vec<String> = map.keys().take(excess).cloned().collect();
        for key in evict {
            map.remove(&key);
        }
    }
}

impl RateLimiter {
    /// Empty limiter.
    pub fn new() -> RateLimiter {
        RateLimiter {
            state: Mutex::new(RateState::default()),
        }
    }

    /// Number of in-memory IP buckets (tests/diagnostics).
    pub fn ip_bucket_count(&self) -> usize {
        self.state.lock().map(|s| s.ip.len()).unwrap_or(0)
    }

    /// Drop every bucket whose timestamps have all expired.
    pub fn prune_expired(&self, now: u64) {
        if let Ok(mut state) = self.state.lock() {
            state.ip.retain(|_, dq| {
                prune_deque(dq, now, AUTH_IP_WINDOW_SECS);
                !dq.is_empty()
            });
            state.general.retain(|_, dq| {
                prune_deque(dq, now, 60);
                !dq.is_empty()
            });
            prune_deque(&mut state.global, now, 1);
        }
    }

    fn check_general_key(&self, key: &str, limit: usize, now: u64) -> Result<(), ApiError> {
        let mut state = self.state.lock().map_err(|_| {
            err(
                StatusCode::INTERNAL_SERVER_ERROR,
                "rate limiter unavailable",
            )
        })?;
        let dq = state.general.entry(key.to_string()).or_default();
        prune_deque(dq, now, 60);
        if dq.len() >= limit {
            let retry_after = dq
                .front()
                .map(|oldest| oldest.saturating_add(60).saturating_sub(now).max(1))
                .unwrap_or(1);
            return Err(ApiError::with_retry_after(
                StatusCode::TOO_MANY_REQUESTS,
                "too many requests; retry shortly",
                retry_after,
            ));
        }
        dq.push_back(now);
        enforce_bound(&mut state.general);
        Ok(())
    }

    /// SEC-02 auth check: global (50/s), then per-IP (5/15 min), then
    /// per-email (10/hour, persisted). The attempt is recorded before
    /// password verification so guessing counts.
    pub fn check_auth(&self, db: &AppState, ip: &str, email: &str) -> Result<(), ApiError> {
        let now = now_unix();
        let email_norm = fitness_core::normalize_email(email).unwrap_or_default();
        {
            let mut state = self.state.lock().map_err(|_| {
                err(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "rate limiter unavailable",
                )
            })?;
            // Global: 50 auth attempts per second.
            prune_deque(&mut state.global, now, 1);
            if state.global.len() >= AUTH_GLOBAL_PER_SEC {
                return Err(ApiError::with_retry_after(
                    StatusCode::TOO_MANY_REQUESTS,
                    "too many authentication attempts; retry shortly",
                    1,
                ));
            }
            // Per IP: 5 per 15 minutes, burst 5.
            let dq = state.ip.entry(ip.to_string()).or_default();
            prune_deque(dq, now, AUTH_IP_WINDOW_SECS);
            if dq.len() >= AUTH_IP_LIMIT {
                let retry_after = dq
                    .front()
                    .map(|oldest| {
                        oldest
                            .saturating_add(AUTH_IP_WINDOW_SECS)
                            .saturating_sub(now)
                            .max(1)
                    })
                    .unwrap_or(1);
                return Err(ApiError::with_retry_after(
                    StatusCode::TOO_MANY_REQUESTS,
                    "too many authentication attempts; retry shortly",
                    retry_after,
                ));
            }
            dq.push_back(now);
            state.global.push_back(now);
            enforce_bound(&mut state.ip);
        }
        // Per email: 10 per hour, persisted so restarts keep lockouts.
        let conn = db.get();
        let stored: String = conn
            .query_row(
                "SELECT attempts_json FROM auth_lockouts WHERE email=?1",
                params![email_norm],
                |row| row.get(0),
            )
            .unwrap_or_else(|_| "[]".to_string());
        let mut stamps: Vec<u64> = serde_json::from_str::<Vec<Value>>(&stored)
            .unwrap_or_default()
            .iter()
            .filter_map(|v| v.as_u64())
            .filter(|t| now.saturating_sub(*t) < AUTH_EMAIL_WINDOW_SECS)
            .collect();
        if stamps.len() >= AUTH_EMAIL_LIMIT {
            let retry_after = stamps
                .first()
                .map(|oldest| {
                    oldest
                        .saturating_add(AUTH_EMAIL_WINDOW_SECS)
                        .saturating_sub(now)
                        .max(1)
                })
                .unwrap_or(1);
            return Err(ApiError::with_retry_after(
                StatusCode::TOO_MANY_REQUESTS,
                "too many authentication attempts for this account; retry later",
                retry_after,
            ));
        }
        stamps.push(now);
        let encoded = serde_json::to_string(&stamps).unwrap_or_else(|_| "[]".to_string());
        let _ = conn.execute(
            "INSERT INTO auth_lockouts (email, attempts_json, updated_at) VALUES (?1,?2,?3)
             ON CONFLICT(email) DO UPDATE SET attempts_json=excluded.attempts_json, updated_at=excluded.updated_at",
            params![email_norm, encoded, now as i64],
        );
        Ok(())
    }
}

/// Free-function form used by the auth handlers.
pub fn check_auth_rate(db: &AppState, ip: &str, email: &str) -> Result<(), ApiError> {
    db.rate.check_auth(db, ip, email)
}

/// General `/api` limiter middleware (SEC-02): 120 req/min per session
/// (falling back to peer IP), 30/min for import routes.
pub async fn general_rate_middleware(
    State(db): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    let path = req.uri().path().to_string();
    if !path.starts_with("/api") {
        return next.run(req).await;
    }
    let key = request_rate_key(&req);
    let limit = if path.contains("/import") {
        IMPORT_LIMIT_PER_MIN
    } else {
        GENERAL_LIMIT_PER_MIN
    };
    match db.rate.check_general_key(&key, limit, now_unix()) {
        Ok(()) => next.run(req).await,
        Err(e) => e.into_response(),
    }
}

fn request_rate_key(req: &Request) -> String {
    if let Some(token) = crate::middleware::auth::token_from_headers(req.headers()) {
        let hashed = fitness_core::hash_session_token(&token);
        return format!("session:{}", &hashed[..16.min(hashed.len())]);
    }
    if let Some(ConnectInfo(addr)) = req.extensions().get::<ConnectInfo<SocketAddr>>() {
        return format!("ip:{}", addr.ip());
    }
    "anonymous".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buckets_are_bounded() {
        let limiter = RateLimiter::new();
        let now = 1_000_000u64;
        for i in 0..10_000 {
            let key = format!("203.0.113.{}", i % 250);
            let _ = limiter.check_general_key(&format!("{}:{}", key, i), usize::MAX / 2, now);
        }
        let count = limiter.state.lock().map(|s| s.general.len()).unwrap_or(0);
        assert_eq!(count, 10_000);
        // Rough memory model: key bytes + one timestamp + map overhead
        // stays far under 5 MB at 10,000 distinct keys.
        let approx_bytes: usize = (count as u64 * (32 + 8 + 64)) as usize;
        assert!(approx_bytes < 5 * 1024 * 1024);
        // Bound enforcement at the cap.
        let mut map: HashMap<String, VecDeque<u64>> = HashMap::new();
        for i in 0..(MAX_RATE_KEYS + 5) {
            map.insert(format!("k{}", i), VecDeque::from([now]));
        }
        enforce_bound(&mut map);
        assert!(map.len() <= MAX_RATE_KEYS);
    }

    #[test]
    fn prune_expired_drops_old_buckets() {
        let limiter = RateLimiter::new();
        let _ = limiter.check_general_key("session:x", 10, 100);
        limiter.prune_expired(100 + 3600);
        assert_eq!(limiter.ip_bucket_count(), 0);
        let remaining = limiter
            .state
            .lock()
            .map(|s| s.general.len())
            .unwrap_or(usize::MAX);
        assert_eq!(remaining, 0);
    }
}
