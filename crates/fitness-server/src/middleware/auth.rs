use crate::common::{err, now_unix, random_bytes, ApiError};
use crate::config::Config;
use crate::db::users::load_user_by_id;
use axum::extract::Request;
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use fitness_core::{
    hash_session_token, session_expiry, session_is_valid, session_token_from_entropy, AuthError,
    SESSION_ABSOLUTE_TTL_SECS, SESSION_IDLE_TTL_SECS,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

#[derive(Clone)]
pub(crate) struct AuthUser {
    pub(crate) id: String,
}

pub(crate) fn token_from_headers(headers: &HeaderMap) -> Option<String> {
    if let Some(v) = headers.get(header::AUTHORIZATION) {
        if let Ok(s) = v.to_str() {
            let s = s.trim();
            let rest = s
                .strip_prefix("Bearer ")
                .or_else(|| s.strip_prefix("bearer "))
                .unwrap_or(s);
            if !rest.is_empty() {
                return Some(rest.trim().to_string());
            }
        }
    }
    if let Some(v) = headers.get(header::COOKIE) {
        if let Ok(s) = v.to_str() {
            for part in s.split(';') {
                let part = part.trim();
                if let Some(val) = part.strip_prefix("fitness_session=") {
                    if !val.is_empty() {
                        return Some(val.to_string());
                    }
                }
            }
        }
    }
    None
}

pub(crate) fn auth_user(conn: &Connection, headers: &HeaderMap) -> Result<AuthUser, ApiError> {
    let token = token_from_headers(headers)
        .ok_or_else(|| err(StatusCode::UNAUTHORIZED, "authentication required"))?;
    let token_hash = hash_session_token(&token);
    // SEC-03: full v0.11 session row (created/last_seen), with a
    // legacy fallback for a database that has not been migrated yet.
    let found: Option<(String, i64, i64, i64)> = match conn.query_row(
        "SELECT user_id, expires_at, created_at, last_seen_at FROM auth_sessions WHERE token_hash=?1",
        params![token_hash],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    ) {
        Ok(v) => Some(v),
        Err(_) => conn
            .query_row(
                "SELECT user_id, expires_at, created_at, 0 FROM auth_sessions WHERE token_hash=?1",
                params![token_hash],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()
            .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?,
    };
    let (user_id, expires_at, created_at, last_seen_at) =
        found.ok_or_else(|| err(StatusCode::UNAUTHORIZED, "invalid session"))?;
    let now = now_unix();
    // Absolute lifetime (90 days from creation) caps the stored expiry.
    let effective_expiry = if created_at > 0 {
        expires_at.min(created_at + SESSION_ABSOLUTE_TTL_SECS as i64)
    } else {
        expires_at
    };
    if !session_is_valid(effective_expiry.max(0) as u64, now) {
        let _ = conn.execute(
            "DELETE FROM auth_sessions WHERE token_hash=?1",
            params![token_hash],
        );
        return Err(err(StatusCode::UNAUTHORIZED, "session expired"));
    }
    // Idle timeout (30 days without a request).
    let last_seen = if last_seen_at > 0 {
        last_seen_at
    } else {
        created_at
    };
    if last_seen > 0 && now.saturating_sub(last_seen as u64) > SESSION_IDLE_TTL_SECS {
        let _ = conn.execute(
            "DELETE FROM auth_sessions WHERE token_hash=?1",
            params![token_hash],
        );
        return Err(err(StatusCode::UNAUTHORIZED, "session expired"));
    }
    // Throttled last-seen touch (at most one write per minute).
    if last_seen == 0 || now.saturating_sub(last_seen as u64) > 60 {
        let _ = conn.execute(
            "UPDATE auth_sessions SET last_seen_at=?1 WHERE token_hash=?2",
            params![now as i64, token_hash],
        );
    }
    let user = load_user_by_id(conn, &user_id)
        .ok_or_else(|| err(StatusCode::UNAUTHORIZED, "invalid session"))?;
    Ok(AuthUser { id: user.id })
}

pub(crate) fn make_auth_session(
    conn: &Connection,
    user_id: &str,
    device_label: &str,
    ip_prefix: &str,
) -> Result<(String, u64), ApiError> {
    let token = session_token_from_entropy(&random_bytes(32))
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    let now = now_unix();
    // Stored expiry is the absolute lifetime (SEC-03: 90 days); the
    // idle timeout is enforced in `auth_user` from last_seen_at.
    let expires = session_expiry(now, SESSION_ABSOLUTE_TTL_SECS);
    conn.execute(
        "INSERT INTO auth_sessions (token_hash,user_id,created_at,expires_at,last_seen_at,device_label,ip_prefix) VALUES (?1,?2,?3,?4,?5,?6,?7)",
        params![
            hash_session_token(&token),
            user_id,
            now as i64,
            expires as i64,
            now as i64,
            device_label,
            ip_prefix
        ],
    )
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    Ok((token, expires))
}

pub(crate) fn auth_json_response(
    payload: Value,
    token: &str,
    max_age_secs: u64,
    secure_flag: bool,
) -> Response {
    let secure = if secure_flag { "; Secure" } else { "" };
    let cookie = if max_age_secs == 0 {
        format!("fitness_session=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0{secure}")
    } else {
        format!(
            "fitness_session={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age_secs}{secure}"
        )
    };
    let mut headers = HeaderMap::new();
    if let Ok(v) = header::HeaderValue::from_str(&cookie) {
        headers.insert(header::SET_COOKIE, v);
    }
    (headers, Json(payload)).into_response()
}

pub(crate) fn authz_err(e: &AuthError) -> ApiError {
    let code = match e {
        AuthError::EmailTaken => StatusCode::CONFLICT,
        AuthError::ProfileMismatch => StatusCode::FORBIDDEN,
        _ => StatusCode::BAD_REQUEST,
    };
    err(code, &e.to_string())
}

pub(crate) fn authorize_doc_profile(user_id: &str, profile_id: &str) -> Result<(), ApiError> {
    fitness_core::authorize_profile(user_id, profile_id).map_err(|e| authz_err(&e))
}

/// Socket peer IP extractor (SEC-02): reads `ConnectInfo<SocketAddr>`
/// from request extensions when present (real server connections and
/// tests that insert it), otherwise `None`. Never panics and never
/// rejects, so handlers work in every embedding.
pub(crate) struct PeerIp(pub Option<String>);

impl<S> axum::extract::FromRequestParts<S> for PeerIp
where
    S: Send + Sync,
{
    type Rejection = std::convert::Infallible;

    // axum's trait signature requires `async fn` even though this
    // extractor only reads request extensions.
    #[allow(clippy::unused_async_trait_impl)]
    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _state: &S,
    ) -> Result<Self, Self::Rejection> {
        Ok(PeerIp(
            parts
                .extensions
                .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
                .map(|c| c.0.ip().to_string()),
        ))
    }
}

/// Client IP for rate limiting (SEC-02): the socket peer address,
/// unless `FITNESS_TRUST_PROXY=1`, in which case the right-most hop
/// of `X-Forwarded-For` (the closest trusted proxy's view) is used.
pub(crate) fn client_ip(headers: &HeaderMap, peer_ip: Option<String>, trust_proxy: bool) -> String {
    if trust_proxy {
        if let Some(xff) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
            if let Some(last) = xff.rsplit(',').next() {
                let last = last.trim();
                if !last.is_empty() {
                    return last.to_string();
                }
            }
        }
    }
    peer_ip.unwrap_or_else(|| "unknown".to_string())
}

/// Whether auth cookies should carry `Secure` (SEC-03): configured on,
/// or the request arrived over https (possibly via a proxy header).
pub(crate) fn cookie_secure_for(headers: &HeaderMap, config: &Config) -> bool {
    // Item 18: x-forwarded-proto is honoured only behind a trusted proxy.
    config.cookie_secure
        || (config.trust_proxy
            && headers
                .get("x-forwarded-proto")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("https")))
}

/// Short device label stored with a session (SEC-03), from User-Agent.
pub(crate) fn device_label(headers: &HeaderMap) -> String {
    let ua = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    ua.chars().take(128).collect()
}

/// Network prefix stored with a session (SEC-03, item 17): IPv4 /24;
/// IPv6 by its first four groups (/64) — never a raw char truncation.
pub(crate) fn ip_prefix(ip: &str) -> String {
    if let Ok(v4) = ip.parse::<std::net::Ipv4Addr>() {
        let o = v4.octets();
        return format!("{}.{}.{}.0/24", o[0], o[1], o[2]);
    }
    if let Ok(v6) = ip.parse::<std::net::Ipv6Addr>() {
        let s = v6.segments();
        return format!("{:x}:{:x}:{:x}:{:x}::/64", s[0], s[1], s[2], s[3]);
    }
    ip.chars().take(24).collect()
}

/// Peer key for rate limiting (item 13): full IPv4, IPv6 by /64.
pub(crate) fn peer_rate_key(ip: std::net::IpAddr) -> String {
    match ip {
        std::net::IpAddr::V4(v4) => format!("ip:{v4}"),
        std::net::IpAddr::V6(v6) => format!("ip:{}", ip_prefix(&v6.to_string())),
    }
}

/// CSRF protection (SEC-04): unsafe-method requests that authenticate
/// with the `fitness_session` cookie (not a Bearer token) must send
/// `X-Requested-With: fitness`, and any `Origin` header present must
/// match the `Host` header. Bearer-token clients (the PWA, MCP, curl)
/// are exempt because custom headers cannot be set cross-origin
/// without a CORS preflight this API never grants.
pub(crate) async fn csrf_protect(
    axum::extract::State(db): axum::extract::State<crate::db::AppState>,
    req: Request,
    next: Next,
) -> Response {
    let method = req.method().clone();
    if method == axum::http::Method::GET
        || method == axum::http::Method::HEAD
        || method == axum::http::Method::OPTIONS
    {
        return next.run(req).await;
    }
    let path = req.uri().path().to_string();
    if path == "/api/auth/login" || path == "/api/auth/register" {
        return next.run(req).await;
    }
    let headers = req.headers().clone();
    if headers.contains_key(header::AUTHORIZATION) {
        return next.run(req).await;
    }
    let has_cookie = headers
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|c| {
            c.split(';')
                .any(|p| p.trim().starts_with("fitness_session="))
        });
    if !has_cookie {
        return next.run(req).await;
    }
    // Cross-origin Origin is rejected outright (item 19): the
    // allow-list is the request Host plus the configured public URL.
    if let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        let origin_host = origin
            .split("://")
            .nth(1)
            .unwrap_or(origin)
            .split('/')
            .next()
            .unwrap_or("");
        let host = headers
            .get(header::HOST)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        let public_host = db
            .config
            .public_url
            .split("://")
            .nth(1)
            .unwrap_or(db.config.public_url.as_str())
            .split('/')
            .next()
            .unwrap_or("");
        let allowed = !origin_host.is_empty()
            && ((!host.is_empty() && origin_host == host)
                || (!public_host.is_empty() && origin_host == public_host));
        if !origin_host.is_empty() && !allowed {
            return err(StatusCode::FORBIDDEN, "cross-origin request rejected").into_response();
        }
    }
    let xrw = headers
        .get("x-requested-with")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("fitness"));
    if !xrw {
        return err(StatusCode::FORBIDDEN, "missing X-Requested-With header").into_response();
    }
    next.run(req).await
}
