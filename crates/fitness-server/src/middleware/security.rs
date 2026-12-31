//! Security response headers (SEC-06): the complete set on every
//! response, including errors produced by inner layers/middleware.

use crate::db::AppState;
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue};
use axum::middleware::Next;
use axum::response::Response;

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
    let secure = db.config.cookie_secure
        || req
            .headers()
            .get("x-forwarded-proto")
            .and_then(|v| v.to_str().ok())
            .map(|v| v.trim().eq_ignore_ascii_case("https"))
            .unwrap_or(false);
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
