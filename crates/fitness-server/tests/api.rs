//! TST-01 server tests (v0.11): drive the real router built by
//! `fitness_server::build_app` through `tower::ServiceExt::oneshot`,
//! with no socket bound. Each test gets its own migrated, seeded
//! temporary database (`Db::test()`, fast Argon2id test parameters),
//! so routes, auth, rate limiting, CSRF, headers, input limits and
//! the PHQ-9 safety guard (G-07) are covered end to end.

#![forbid(unsafe_code)]

use axum::body::Body;
use axum::http::{header, HeaderMap, Method, Request, StatusCode};
use fitness_server::db::Db;
use fitness_server::{build_app, Config};
use serde_json::{json, Value};
use tower::ServiceExt;

type App = axum::Router;

fn request(
    method: Method,
    uri: &str,
    bearer: Option<&str>,
    extra: &[(&str, &str)],
    body: Option<String>,
) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(format!("http://localhost{}", uri))
        .header(header::HOST, "localhost");
    if let Some(token) = bearer {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {}", token));
    }
    for (name, value) in extra {
        builder = builder.header(*name, *value);
    }
    if body.is_some() {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
    }
    builder
        .body(Body::from(body.unwrap_or_default()))
        .expect("build request")
}

async fn call(app: App, req: Request<Body>) -> (StatusCode, HeaderMap, String) {
    let resp = app.oneshot(req).await.expect("oneshot response");
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .expect("read response body");
    (status, headers, String::from_utf8_lossy(&bytes).to_string())
}

fn json_body(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

async fn register(app: &App, email: &str, password: &str) -> (StatusCode, HeaderMap, Value) {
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

#[tokio::test]
async fn register_stores_argon2id_and_sets_hardened_cookie() {
    let state = Db::test();
    let app = build_app(state.clone());
    let (status, headers, body) = register(&app, "a@tst.test", "verify-pass-1").await;
    assert_eq!(status, StatusCode::CREATED, "body: {}", body);
    let token = body["token"].as_str().expect("token issued").to_string();
    assert!(!token.is_empty());
    let cookie = headers
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .expect("set-cookie present")
        .to_string();
    assert!(cookie.contains("HttpOnly"), "cookie: {}", cookie);
    assert!(cookie.contains("SameSite=Strict"), "cookie: {}", cookie);
    assert!(cookie.contains("Path=/"), "cookie: {}", cookie);

    let conn = state.get();
    let stored: String = conn
        .query_row(
            "SELECT password_hash FROM users WHERE email=?1",
            rusqlite::params!["a@tst.test"],
            |row| row.get(0),
        )
        .expect("user row");
    assert!(
        stored.starts_with("$argon2id$"),
        "stored hash must be Argon2id, got {}",
        stored
    );

    let (status, _, text) = call(
        app,
        request(Method::GET, "/api/auth/me", Some(&token), &[], None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "me body: {}", text);
}

#[tokio::test]
async fn sixth_bad_login_is_429_with_retry_after_and_xff_does_not_reset() {
    let state = Db::test();
    let app = build_app(state);
    let login = |xff: Option<String>| {
        let app = app.clone();
        async move {
            let extra: Vec<(&str, &str)> = match xff.as_deref() {
                Some(v) => vec![("x-forwarded-for", v)],
                None => vec![],
            };
            call(
                app,
                request(
                    Method::POST,
                    "/api/auth/login",
                    None,
                    &extra,
                    Some(
                        json!({"email": "nobody@tst.test", "password": "wrong-pass-1"}).to_string(),
                    ),
                ),
            )
            .await
        }
    };
    for attempt in 1..=5 {
        let (status, _, _) = login(None).await;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "attempt {} must be 401",
            attempt
        );
    }
    let (status, headers, text) = login(None).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "6th body: {}", text);
    assert!(
        headers.get("retry-after").is_some(),
        "429 must carry Retry-After"
    );
    // Rotating X-Forwarded-For must not reset the bucket: proxy trust
    // is off, so the socket peer (the "unknown" fallback in oneshot)
    // still owns the count.
    let (status, _, _) = login(Some("203.0.113.9".to_string())).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn idle_expired_session_is_rejected_and_logout_all_invalidates() {
    let state = Db::test();
    let app = build_app(state.clone());
    let (_, _, body) = register(&app, "sess@tst.test", "verify-pass-1").await;
    let token = body["token"].as_str().expect("token").to_string();

    // Backdate last_seen beyond the 30-day idle timeout (SEC-03).
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs() as i64;
    {
        let conn = state.get();
        conn.execute(
            "UPDATE auth_sessions SET last_seen_at=?1",
            rusqlite::params![now - 31 * 86_400],
        )
        .expect("backdate session");
    }
    let (status, _, _) = call(
        app.clone(),
        request(Method::GET, "/api/auth/me", Some(&token), &[], None),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "idle-expired must be 401");

    // Fresh login, list sessions (no token hashes exposed), logout-all.
    let (status, _, text) = call(
        app.clone(),
        request(
            Method::POST,
            "/api/auth/login",
            None,
            &[],
            Some(json!({"email": "sess@tst.test", "password": "verify-pass-1"}).to_string()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "login body: {}", text);
    let token2 = json_body(&text)["token"]
        .as_str()
        .expect("token2")
        .to_string();
    let (status, _, text) = call(
        app.clone(),
        request(Method::GET, "/api/auth/sessions", Some(&token2), &[], None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "sessions body: {}", text);
    assert!(text.contains("\"current\":true"), "sessions: {}", text);
    assert!(
        !text.contains("token_hash"),
        "sessions leak hashes: {}",
        text
    );

    let (status, _, _) = call(
        app.clone(),
        request(
            Method::POST,
            "/api/auth/logout-all",
            Some(&token2),
            &[],
            Some("{}".to_string()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = call(
        app,
        request(Method::GET, "/api/auth/me", Some(&token2), &[], None),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "logout-all must kill token"
    );
}

#[tokio::test]
async fn csrf_foreign_origin_cookie_post_is_403_bearer_is_exempt() {
    let state = Db::test();
    let app = build_app(state);
    let (_, _, body) = register(&app, "csrf@tst.test", "verify-pass-1").await;
    let token = body["token"].as_str().expect("token").to_string();
    let cookie = format!("fitness_session={}", token);

    let (status, _, text) = call(
        app.clone(),
        request(
            Method::POST,
            "/api/auth/logout",
            None,
            &[("cookie", &cookie), ("origin", "http://evil.example")],
            Some("{}".to_string()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "csrf body: {}", text);

    // Bearer-token requests are exempt from the CSRF middleware (SEC-04).
    let (status, _, text) = call(
        app,
        request(
            Method::POST,
            "/api/auth/logout",
            Some(&token),
            &[("origin", "http://evil.example")],
            Some("{}".to_string()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "bearer logout body: {}", text);
}

#[tokio::test]
async fn security_headers_present_on_root_and_health() {
    let state = Db::test();
    let app = build_app(state);
    for uri in ["/", "/api/health"] {
        let (status, headers, _) =
            call(app.clone(), request(Method::GET, uri, None, &[], None)).await;
        assert_eq!(status, StatusCode::OK, "{} must be 200", uri);
        let get = |name: &str| {
            headers
                .get(name)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_string()
        };
        assert_eq!(get("x-content-type-options"), "nosniff", "{}", uri);
        assert_eq!(get("referrer-policy"), "no-referrer", "{}", uri);
        assert_eq!(get("x-frame-options"), "DENY", "{}", uri);
        assert!(
            get("content-security-policy").contains("frame-ancestors 'none'"),
            "csp on {}: {}",
            uri,
            get("content-security-policy")
        );
        assert!(
            get("permissions-policy").contains("geolocation=(self)"),
            "permissions-policy on {}",
            uri
        );
        assert_eq!(get("cross-origin-opener-policy"), "same-origin", "{}", uri);
        assert_eq!(
            get("cross-origin-resource-policy"),
            "same-origin",
            "{}",
            uri
        );
    }
    let (status, _, text) = call(app, request(Method::GET, "/api/health", None, &[], None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json_body(&text)["version"].as_str(),
        Some(env!("CARGO_PKG_VERSION"))
    );
}

#[tokio::test]
async fn input_limits_413_and_422() {
    let state = Db::test();
    let app = build_app(state);
    let (_, _, body) = register(&app, "limits@tst.test", "verify-pass-1").await;
    let token = body["token"].as_str().expect("token").to_string();

    // Over the 1 MiB default body limit (SEC-07).
    let huge = json!({"assessments": [{"note": "x".repeat(1_100_000)}]}).to_string();
    let (status, _, _) = call(
        app.clone(),
        request(
            Method::POST,
            "/api/health/assessments",
            Some(&token),
            &[],
            Some(huge),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);

    // String over the 8,192-char JSON limit, well under the body cap.
    let long_string = json!({"assessments": [{"note": "x".repeat(9_000)}]}).to_string();
    let (status, _, text) = call(
        app.clone(),
        request(
            Method::POST,
            "/api/health/assessments",
            Some(&token),
            &[],
            Some(long_string),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "long string body: {}",
        text
    );

    // Batch over the 50,000-item cap: a bare array of 50,001 zeros is
    // ~100 KB, so the 422 batch guard fires before the body limit.
    let batch = format!("[{}0]", "0,".repeat(50_001));
    let (status, _, text) = call(
        app,
        request(
            Method::POST,
            "/api/health/assessments",
            Some(&token),
            &[],
            Some(batch),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "batch body: {}",
        text
    );
}

#[tokio::test]
async fn v010_fixture_migrates_and_legacy_login_rehashes_to_argon2id() {
    let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/v010.db");
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "fitness-fixture-test-{}-{}.db",
        std::process::id(),
        nanos
    ));
    std::fs::copy(fixture, &path).expect("copy fixture db");
    let path_str = path.to_string_lossy().to_string();
    let state = Db::open(&Config::test_for(path_str.clone())).expect("open fixture db");

    let (versions, exercises): (Vec<i64>, i64) = {
        let conn = state.get();
        let mut stmt = conn
            .prepare("SELECT version FROM schema_migrations ORDER BY version")
            .expect("versions query");
        let versions: Vec<i64> = stmt
            .query_map([], |row| row.get(0))
            .expect("version rows")
            .collect::<Result<Vec<_>, _>>()
            .expect("version values");
        let exercises: i64 = conn
            .query_row("SELECT COUNT(*) FROM exercises", [], |row| row.get(0))
            .expect("exercise count");
        (versions, exercises)
    };
    assert_eq!(versions, vec![1, 2, 3], "all migrations applied");
    assert_eq!(exercises, 24, "v0.10 fixture rows intact");

    let app = build_app(state.clone());
    let (status, _, text) = call(
        app,
        request(
            Method::POST,
            "/api/auth/login",
            None,
            &[],
            Some(json!({"email": "fixture@v010.test", "password": "fixture-pass-1"}).to_string()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "legacy login body: {}", text);

    let conn = state.get();
    let stored: String = conn
        .query_row(
            "SELECT password_hash FROM users WHERE email=?1",
            rusqlite::params!["fixture@v010.test"],
            |row| row.get(0),
        )
        .expect("fixture user row");
    assert!(
        stored.starts_with("$argon2id$"),
        "legacy PBKDF2 hash must be rehashed on login, got {}",
        stored
    );
    drop(conn);
    drop(state);
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{}", path_str, suffix));
    }
}

#[tokio::test]
async fn phq9_item9_positive_carries_safety_flag_via_api() {
    let state = Db::test();
    let app = build_app(state);
    let (_, _, body) = register(&app, "phq9@tst.test", "verify-pass-1").await;
    let token = body["token"].as_str().expect("token").to_string();

    // PHQ-9 with item 9 (index 8) = 3: the G-07 safety guard must
    // survive storage and serialisation untouched.
    let payload = json!({"assessments": [{
        "id": "phq9-risky-1",
        "kind": "phq9",
        "taken_at": "2026-12-31T08:00:00Z",
        "answers": [0, 0, 0, 0, 0, 0, 0, 0, 3]
    }]})
    .to_string();
    let (status, _, text) = call(
        app.clone(),
        request(
            Method::POST,
            "/api/health/assessments",
            Some(&token),
            &[],
            Some(payload),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "post body: {}", text);
    assert!(
        text.contains("\"accepted\":1"),
        "post must accept 1: {}",
        text
    );

    let (status, _, text) = call(
        app,
        request(
            Method::GET,
            "/api/health/assessments",
            Some(&token),
            &[],
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "list body: {}", text);
    assert!(
        text.contains("\"safety_flag\":true"),
        "safety_flag lost: {}",
        text
    );
    assert!(text.contains("112"), "crisis line lost: {}", text);
    assert!(text.contains("SURPIN"), "crisis block lost: {}", text);
}
