//! TST-01 server tests (part 1): Argon2id auth, rate
//! limiting, CSRF, headers, input limits, the v0.10 fixture
//! migration and the PHQ-9 safety guard (G-07).
//! Split with `api`/`api2` to keep every file under the
//! FND-01 800-line CI limit; shared helpers live in
//! `common/mod.rs`.

#![forbid(unsafe_code)]

#[allow(dead_code)]
mod common;
use axum::http::{header, Method, StatusCode};
use common::*;
use fitness_server::db::Db;
use fitness_server::{build_app, Config};
use serde_json::json;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

#[tokio::test]
async fn register_stores_argon2id_and_sets_hardened_cookie() {
    let state = Db::test();
    let app = build_app(state.clone());
    let (status, headers, body) = register(&app, "a@tst.test", "verify-pass-1").await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    assert!(body.get("token").is_none(), "no token in JSON: {body}");
    let token = cookie_token(&headers);
    assert_ne!(token, "");
    let cookie = headers
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .expect("set-cookie present")
        .to_string();
    assert!(cookie.contains("HttpOnly"), "cookie: {cookie}");
    assert!(cookie.contains("SameSite=Strict"), "cookie: {cookie}");
    assert!(cookie.contains("Path=/"), "cookie: {cookie}");
    assert!(
        cookie.contains("Max-Age=7776000"),
        "90-day Max-Age: {cookie}"
    );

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
        "stored hash must be Argon2id, got {stored}"
    );

    let (status, _, text) = call(
        app,
        request(Method::GET, "/api/auth/me", Some(&token), &[], None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "me body: {text}");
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
            "attempt {attempt} must be 401"
        );
    }
    let (status, headers, text) = login(None).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "6th body: {text}");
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
    let (_, reg_headers, _) = register(&app, "sess@tst.test", "verify-pass-1").await;
    let token = cookie_token(&reg_headers);

    // Backdate last_seen beyond the 30-day idle timeout (SEC-03).
    let now = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_secs(),
    )
    .expect("clock fits i64");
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
    let (status, login_headers, text) = call(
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
    assert_eq!(status, StatusCode::OK, "login body: {text}");
    let token2 = cookie_token(&login_headers);
    let (status, _, text) = call(
        app.clone(),
        request(Method::GET, "/api/auth/sessions", Some(&token2), &[], None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "sessions body: {text}");
    assert!(text.contains("\"current\":true"), "sessions: {text}");
    assert!(!text.contains("token_hash"), "sessions leak hashes: {text}");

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
    let (_, reg_headers, _) = register(&app, "csrf@tst.test", "verify-pass-1").await;
    let token = cookie_token(&reg_headers);
    let cookie = format!("fitness_session={token}");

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
    assert_eq!(status, StatusCode::FORBIDDEN, "csrf body: {text}");

    // Item 19: even a same-origin cookie POST is rejected without the
    // X-Requested-With header.
    let (status, _, text) = call(
        app.clone(),
        request(
            Method::POST,
            "/api/auth/logout",
            None,
            &[("cookie", &cookie), ("origin", "http://localhost")],
            Some("{}".to_string()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "no-header body: {text}");

    // Bearer-token requests are exempt from the CSRF middleware (SEC-04).
    let (status, _, text) = call(
        app.clone(),
        request(
            Method::POST,
            "/api/auth/logout",
            Some(&token),
            &[("origin", "http://evil.example")],
            Some("{}".to_string()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "bearer logout body: {text}");

    // Item 19: same-origin cookie POST WITH X-Requested-With passes.
    let token2 = login_token(&app, "csrf@tst.test", "verify-pass-1").await;
    let cookie2 = format!("fitness_session={token2}");
    let (status, _, text) = call(
        app,
        request(
            Method::POST,
            "/api/auth/logout",
            None,
            &[
                ("cookie", &cookie2),
                ("origin", "http://localhost"),
                ("x-requested-with", "fitness"),
            ],
            Some("{}".to_string()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "header-cookie logout body: {text}");
}

#[tokio::test]
async fn security_headers_present_on_root_and_health() {
    let state = Db::test();
    let app = build_app(state);
    for uri in ["/", "/api/health"] {
        let (status, headers, _) =
            call(app.clone(), request(Method::GET, uri, None, &[], None)).await;
        assert_eq!(status, StatusCode::OK, "{uri} must be 200");
        let get = |name: &str| {
            headers
                .get(name)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_string()
        };
        assert_eq!(get("x-content-type-options"), "nosniff", "{uri}");
        assert_eq!(get("referrer-policy"), "no-referrer", "{uri}");
        assert_eq!(get("x-frame-options"), "DENY", "{uri}");
        assert_eq!(
            get("content-security-policy"),
            "default-src 'self'; img-src 'self' data: blob:; connect-src 'self'; script-src 'self'; style-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'",
            "exact CSP on {uri}"
        );
        assert_eq!(
            get("strict-transport-security"),
            "",
            "HSTS must be absent unless serving secure (item 20) on {uri}"
        );
        assert!(
            get("permissions-policy").contains("geolocation=(self)"),
            "permissions-policy on {uri}"
        );
        assert_eq!(get("cross-origin-opener-policy"), "same-origin", "{uri}");
        assert_eq!(get("cross-origin-resource-policy"), "same-origin", "{uri}");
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
    let (_, reg_headers, _) = register(&app, "limits@tst.test", "verify-pass-1").await;
    let token = cookie_token(&reg_headers);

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

    // Item 22: strings cap at 4,096 BYTES (not chars): 2,049
    // two-byte chars = 4,098 bytes in a non-note field -> 422.
    let long_string = json!({"assessments": [{"kind": "\u{e9}".repeat(2_049)}]}).to_string();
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
        "4098-byte string body: {text}"
    );

    // Item 22: a 16,000-byte note is inside the 16,384-byte note
    // limit -> 200.
    let long_note = json!({"assessments": [{
        "id": "note-limit-1",
        "kind": "phq9",
        "taken_at": "2026-12-31T08:00:00Z",
        "answers": [0, 0, 0, 0, 0, 0, 0, 0, 0],
        "note": "x".repeat(16_000)
    }]})
    .to_string();
    let (status, _, text) = call(
        app.clone(),
        request(
            Method::POST,
            "/api/health/assessments",
            Some(&token),
            &[],
            Some(long_note),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "16000-byte note body: {text}");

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
        "batch body: {text}"
    );
}

#[tokio::test]
async fn v010_fixture_migrates_and_legacy_login_rehashes_to_argon2id() {
    // Item 6: the fixture is a genuine v0.10 database (built with the
    // v0.10 binary) holding at least one real row in EVERY v0.10
    // table. Row counts of every pre-migration table must survive
    // migration to the current schema (versions 1-4).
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

    let tables_before: Vec<(String, i64)> = {
        let conn = rusqlite::Connection::open(&path).expect("raw fixture open");
        let mut stmt = conn
            .prepare(
                "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
            )
            .expect("table list query");
        let tables: Vec<String> = stmt
            .query_map([], |row| row.get(0))
            .expect("table rows")
            .collect::<Result<Vec<_>, _>>()
            .expect("table names");
        drop(stmt);
        tables
            .iter()
            .map(|t| {
                let sql = format!("SELECT COUNT(*) FROM \"{t}\"");
                let n: i64 = conn
                    .query_row(&sql, [], |row| row.get(0))
                    .unwrap_or_else(|e| panic!("count {t}: {e}"));
                (t.clone(), n)
            })
            .collect()
    };
    assert!(!tables_before.is_empty(), "fixture has no tables");
    for (table, n) in &tables_before {
        assert!(
            *n >= 1,
            "fixture table {table} must hold a real v0.10 row (item 6)"
        );
    }

    let state = Db::open(&Config::test_for(path_str.clone())).expect("open fixture db");

    let (versions, tables_after_ok): (Vec<i64>, bool) = {
        let conn = state.get();
        let mut stmt = conn
            .prepare("SELECT version FROM schema_migrations ORDER BY version")
            .expect("versions query");
        let versions: Vec<i64> = stmt
            .query_map([], |row| row.get(0))
            .expect("version rows")
            .collect::<Result<Vec<_>, _>>()
            .expect("version values");
        drop(stmt);
        let all_preserved = tables_before.iter().all(|(t, n)| {
            let sql = format!("SELECT COUNT(*) FROM \"{t}\"");
            let after: i64 = conn.query_row(&sql, [], |row| row.get(0)).unwrap_or(-1);
            after == *n
        });
        (versions, all_preserved)
    };
    assert_eq!(versions, vec![1, 2, 3, 4], "all migrations applied");
    assert!(
        tables_after_ok,
        "every v0.10 table row count must survive migration: {tables_before:?}"
    );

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
    assert_eq!(status, StatusCode::OK, "legacy login body: {text}");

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
        "legacy PBKDF2 hash must be rehashed on login, got {stored}"
    );
    drop(conn);
    drop(state);
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{path_str}{suffix}"));
    }
}

#[tokio::test]
async fn phq9_item9_positive_carries_safety_flag_via_api() {
    let state = Db::test();
    let app = build_app(state);
    let (_, reg_headers, _) = register(&app, "phq9@tst.test", "verify-pass-1").await;
    let token = cookie_token(&reg_headers);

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
    assert_eq!(status, StatusCode::OK, "post body: {text}");
    assert!(
        text.contains("\"accepted\":1"),
        "post must accept 1: {text}"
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
    assert_eq!(status, StatusCode::OK, "list body: {text}");
    assert!(
        text.contains("\"safety_flag\":true"),
        "safety_flag lost: {text}"
    );
    assert!(text.contains("112"), "crisis line lost: {text}");
    assert!(
        text.contains("She Writes Woman"),
        "crisis block lost: {text}"
    );
    assert!(text.contains("0800 800 2000"), "crisis number lost: {text}");
}

/* ---- v0.11 fix-list acceptance tests (items 5, 7, 10, 13, 16, 17,
19, 21, 23, 24, 33) ---- */

#[tokio::test]
async fn debug_register_under_one_second() {
    // Item 10: fast Argon2id test params mean a debug register
    // completes well within the old 5 s Kaggle timeout — assert 1 s.
    let state = Db::test();
    let app = build_app(state);
    let start = Instant::now();
    let (status, headers, _) = register(&app, "fast@tst.test", "verify-pass-1").await;
    let elapsed = start.elapsed();
    assert_eq!(status, StatusCode::CREATED);
    assert!(
        elapsed < Duration::from_secs(1),
        "debug register took {elapsed:?}"
    );
    let token = cookie_token(&headers);
    let (status, body) = get_json(&app, "/api/auth/me", &token).await;
    assert_eq!(status, StatusCode::OK, "me: {body}");
}

#[tokio::test]
async fn login_timing_unknown_email_matches_known_wrong_password() {
    // Item 7: exactly one Argon2 verify per login (stored hash, or the
    // once-computed dummy), so median times agree within 25%.
    let state = Db::test();
    let app = build_app(state);
    register_token(&app, "known@tst.test", "correct-pass-1").await;
    let mut unknown: Vec<Duration> = Vec::new();
    let mut known: Vec<Duration> = Vec::new();
    for i in 1..=7u32 {
        let peer_u = SocketAddr::from((
            [198, 51, 100, 10 + u8::try_from(i).expect("small")],
            40_000 + u16::try_from(i).expect("small"),
        ));
        let start = Instant::now();
        let (status, _, _) = call(
            app.clone(),
            request_peer(
                Method::POST,
                "/api/auth/login",
                None,
                &[],
                Some(
                    json!({"email": format!("ghost{}@tst.test", i), "password": "wrong-pass-1"})
                        .to_string(),
                ),
                Some(peer_u),
            ),
        )
        .await;
        unknown.push(start.elapsed());
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        let peer_k = SocketAddr::from((
            [198, 51, 100, 40 + u8::try_from(i).expect("small")],
            41_000 + u16::try_from(i).expect("small"),
        ));
        let start = Instant::now();
        let (status, _, _) = call(
            app.clone(),
            request_peer(
                Method::POST,
                "/api/auth/login",
                None,
                &[],
                Some(json!({"email": "known@tst.test", "password": "wrong-pass-1"}).to_string()),
                Some(peer_k),
            ),
        )
        .await;
        known.push(start.elapsed());
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    let median = |v: &mut Vec<Duration>| -> Duration {
        v.sort();
        v[v.len() / 2]
    };
    let (u, k) = (median(&mut unknown), median(&mut known));
    let hi = u.max(k).as_secs_f64();
    let lo = u.min(k).as_secs_f64();
    assert!(lo > 0.0);
    assert!(
        hi <= lo * 1.25,
        "timing oracle: unknown median {u:?} vs known-wrong median {k:?} differ by >25%"
    );
}
