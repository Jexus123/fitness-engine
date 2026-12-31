//! Shared helpers for the TST-01 server test binaries
//! (`api` and `api2`): request builders, cookie/token
//! helpers and the per-test database opener.

use axum::body::Body;
use axum::http::{header, HeaderMap, Method, Request, StatusCode};
use fitness_server::db::Db;
use fitness_server::Config;
use serde_json::{json, Value};
use std::net::SocketAddr;
use tower::ServiceExt;

pub type App = axum::Router;

pub fn request(
    method: Method,
    uri: &str,
    bearer: Option<&str>,
    extra: &[(&str, &str)],
    body: Option<String>,
) -> Request<Body> {
    request_peer(method, uri, bearer, extra, body, None)
}

/// Like `request`, with an explicit socket peer (`ConnectInfo`), for
/// the SEC-02 peer-bucket tests (item 16).
pub fn request_peer(
    method: Method,
    uri: &str,
    bearer: Option<&str>,
    extra: &[(&str, &str)],
    body: Option<String>,
    peer: Option<SocketAddr>,
) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(format!("http://localhost{uri}"))
        .header(header::HOST, "localhost");
    if let Some(token) = bearer {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    for (name, value) in extra {
        builder = builder.header(*name, *value);
    }
    if body.is_some() {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
    }
    let mut req = builder
        .body(Body::from(body.unwrap_or_default()))
        .expect("build request");
    if let Some(addr) = peer {
        req.extensions_mut()
            .insert(axum::extract::ConnectInfo::<SocketAddr>(addr));
    }
    req
}

pub async fn call(app: App, req: Request<Body>) -> (StatusCode, HeaderMap, String) {
    let resp = app.oneshot(req).await.expect("oneshot response");
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .expect("read response body");
    (status, headers, String::from_utf8_lossy(&bytes).to_string())
}

pub fn json_body(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

pub async fn register(app: &App, email: &str, password: &str) -> (StatusCode, HeaderMap, Value) {
    let (status, headers, text) = call(
        app.clone(),
        request(
            Method::POST,
            "/api/auth/register",
            None,
            &[],
            Some(
                json!({"email": email, "display_name": "Tester", "password": password}).to_string(),
            ),
        ),
    )
    .await;
    (status, headers, json_body(&text))
}

/// Item 17: the session token is issued ONLY as the `HttpOnly` cookie —
/// never in the JSON body, where script (or an XSS) could read it.
pub fn cookie_token(headers: &HeaderMap) -> String {
    let cookie = headers
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .expect("set-cookie present");
    cookie
        .split(';')
        .next()
        .and_then(|first| first.trim().strip_prefix("fitness_session="))
        .expect("fitness_session cookie")
        .to_string()
}

pub async fn register_token(app: &App, email: &str, password: &str) -> String {
    let (status, headers, body) = register(app, email, password).await;
    assert_eq!(status, StatusCode::CREATED, "register body: {body}");
    assert!(
        body.get("token").is_none(),
        "token must not appear in the JSON body: {body}"
    );
    cookie_token(&headers)
}

pub async fn login_token(app: &App, email: &str, password: &str) -> String {
    let (status, headers, text) = call(
        app.clone(),
        request(
            Method::POST,
            "/api/auth/login",
            None,
            &[],
            Some(json!({"email": email, "password": password}).to_string()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "login body: {text}");
    cookie_token(&headers)
}

/// Item 26 helpers: JSON in/out without header plumbing per test.
pub async fn get_json(app: &App, uri: &str, token: &str) -> (StatusCode, Value) {
    let (status, _, text) = call(
        app.clone(),
        request(Method::GET, uri, Some(token), &[], None),
    )
    .await;
    (status, json_body(&text))
}

pub async fn post_json(app: &App, uri: &str, token: &str, body: Value) -> (StatusCode, Value) {
    let (status, _, text) = call(
        app.clone(),
        request(Method::POST, uri, Some(token), &[], Some(body.to_string())),
    )
    .await;
    (status, json_body(&text))
}

/// Fresh state on a unique temp DB with a mutated `Config` (Secure
/// cookies, trust-proxy, restart-persistence cases).
pub fn open_test_config(mutate: impl FnOnce(&mut Config)) -> fitness_server::db::AppState {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "fitness-server-cfg-{}-{}.db",
        std::process::id(),
        nanos
    ));
    let mut cfg = Config::test_for(path.to_string_lossy().to_string());
    mutate(&mut cfg);
    Db::open(&cfg).expect("open test config db")
}
