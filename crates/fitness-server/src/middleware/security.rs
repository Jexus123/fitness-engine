//! Security response headers (SEC-06): the complete set on every
//! response, including errors produced by inner layers/middleware.

use crate::db::AppState;
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

/// Content-Security-Policy (SEC-06): same-origin only, no inline
/// script/style, no plugins, nothing framed.
pub const CONTENT_SECURITY_POLICY: &str = "default-src 'self'; img-src 'self' data: blob:; \
connect-src 'self'; script-src 'self'; style-src 'self'; object-src 'none'; \
base-uri 'none'; frame-ancestors 'none'";

/// Permissions-Policy (SEC-06): powerful features limited to self.
pub const PERMISSIONS_POLICY: &str =
    "geolocation=(self), bluetooth=(self), camera=(self), microphone=(self)";

fn set(headers: &mut HeaderMap, name: &'static str, value: &'static str) {
    if let (Ok(name), Ok(value)) = (
        axum::http::HeaderName::from_bytes(name.as_bytes()),
        HeaderValue::from_str(value),
    ) {
        headers.insert(name, value);
    }
}

/// Security headers on every response (SEC-06). HSTS is emitted only
/// when the deployment is actually serving over HTTPS (secure cookies
/// configured, or a terminating proxy reports https).
pub async fn security_headers(State(db): State<AppState>, req: Request, next: Next) -> Response {
    // Item 18: x-forwarded-proto counts only with FITNESS_TRUST_PROXY=1.
    let secure = db.config.cookie_secure
        || (db.config.trust_proxy
            && req
                .headers()
                .get("x-forwarded-proto")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("https")));
    let mut resp = next.run(req).await;
    let headers = resp.headers_mut();
    set(headers, "x-content-type-options", "nosniff");
    set(headers, "referrer-policy", "no-referrer");
    set(headers, "x-frame-options", "DENY");
    set(headers, "content-security-policy", CONTENT_SECURITY_POLICY);
    set(headers, "permissions-policy", PERMISSIONS_POLICY);
    set(headers, "cross-origin-opener-policy", "same-origin");
    set(headers, "cross-origin-resource-policy", "same-origin");
    if secure {
        set(
            headers,
            "strict-transport-security",
            "max-age=31536000; includeSubDomains",
        );
    }
    let _ = header::HeaderName::from_static("x-content-type-options");
    resp
}

/// SEC-07 (item 23): JSON input limits on every JSON-body route —
/// sessions, exercises, sync, body-weight, activity, tools, routines,
/// xen collect, catalog import and `/mcp` params, not just the health
/// batches that validate inside their handlers. The body is read once
/// here (capped at the route's own limit), validated, and rebuilt for
/// the handler's extractor. Unparseable bodies pass through untouched
/// so the handler produces its usual error. The two routes whose JSON
/// legitimately carries one huge string (Strong/Hevy CSV text, raw
/// Apple XML) are exempt — each has a dedicated parser and limit.
pub async fn json_limits_middleware(req: Request, next: Next) -> Response {
    let method = req.method().clone();
    let path = req.uri().path().to_owned();
    let applies = matches!(method, Method::POST | Method::PUT | Method::PATCH)
        && (path.starts_with("/api/") || path == "/mcp")
        && path != "/api/health/import/apple-xml"
        && path != "/api/import/strong-hevy";
    if !applies {
        return next.run(req).await;
    }
    let limit: usize = match path.as_str() {
        "/api/import/full" | "/api/health/import/json" | "/api/catalog/import-opengym" => {
            16 * 1024 * 1024
        }
        _ => 1024 * 1024,
    };
    let (parts, body) = req.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, limit).await else {
        return crate::common::err(StatusCode::PAYLOAD_TOO_LARGE, "request body too large")
            .into_response();
    };
    if !bytes.is_empty() {
        if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&bytes) {
            if let Err(e) = crate::common::validate_json_limits(&v) {
                return e.into_response();
            }
            if let Err(e) = crate::common::check_batch_len(crate::common::batch_item_count(&v)) {
                return e.into_response();
            }
        }
    }
    let req = Request::from_parts(parts, axum::body::Body::from(bytes));
    next.run(req).await
}
