//! TST-01 server tests (part 2): limiter keying by socket
//! peer, lockout persistence, session expiry/rotation, secure
//! cookies, claim-legacy, MCP crisis guard, JSON limits on every
//! route, large/streamed imports and the real-binary PORT test.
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
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::process::{Command, Stdio};
use std::time::Duration;

#[tokio::test]
async fn random_bearer_tokens_from_one_peer_hit_general_429() {
    // Item 13: made-up tokens never enter the auth_sessions lookup,
    // so the general limiter keys them by peer IP — 429 after 120/min.
    let state = Db::test();
    let app = build_app(state);
    let peer = SocketAddr::from(([203, 0, 113, 7], 45_000));
    for i in 0..130 {
        let token = format!("random-token-{}-{}", i, "x".repeat(24));
        let (status, _, _) = call(
            app.clone(),
            request_peer(
                Method::GET,
                "/api/auth/me",
                Some(&token),
                &[],
                None,
                Some(peer),
            ),
        )
        .await;
        if i < 120 {
            assert_ne!(status, StatusCode::TOO_MANY_REQUESTS, "request {}", i + 1);
        } else {
            assert_eq!(
                status,
                StatusCode::TOO_MANY_REQUESTS,
                "request {} must be limited",
                i + 1
            );
        }
    }
}

#[tokio::test]
async fn auth_rate_limit_buckets_by_socket_peer_not_xff() {
    // Item 16: two distinct socket peers get independent buckets even
    // for the same email, and a spoofed X-Forwarded-For (proxy trust
    // off) cannot move or reset a bucket.
    let state = Db::test();
    let app = build_app(state);
    let peer_a = SocketAddr::from(([198, 51, 200, 5], 42_000));
    let peer_b = SocketAddr::from(([198, 51, 201, 5], 42_001));
    let attempt = |peer: SocketAddr, xff: Option<&'static str>| {
        let app = app.clone();
        async move {
            let extra: Vec<(&str, &str)> = match xff {
                Some(v) => vec![("x-forwarded-for", v)],
                None => vec![],
            };
            call(
                app,
                request_peer(
                    Method::POST,
                    "/api/auth/login",
                    None,
                    &extra,
                    Some(json!({"email": "peer@tst.test", "password": "wrong-pass-1"}).to_string()),
                    Some(peer),
                ),
            )
            .await
        }
    };
    for n in 1..=5 {
        let (status, _, _) = attempt(peer_a, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "peer A attempt {n}");
    }
    let (status, _, _) = attempt(peer_a, None).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "peer A 6th attempt");
    let (status, _, _) = attempt(peer_b, None).await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "peer B has its own bucket"
    );
    let (status, _, _) = attempt(peer_a, Some("203.0.113.99")).await;
    assert_eq!(
        status,
        StatusCode::TOO_MANY_REQUESTS,
        "spoofed XFF must not reset peer A's bucket"
    );
}

#[tokio::test]
async fn email_lockout_persists_across_restart() {
    // Item 16: per-(email, IP/24) stamps live in SQLite. Ten failures
    // from ten IPs in one /24 lock the email; a rebuilt state on the
    // same file still denies with 429.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "fitness-lockout-{}-{}.db",
        std::process::id(),
        nanos
    ));
    let path_str = path.to_string_lossy().to_string();
    let attempt = |app: &App, last_octet: u32| {
        let app = app.clone();
        async move {
            let peer = SocketAddr::from((
                [192u8, 0, 2, u8::try_from(last_octet).expect("octet")],
                43_000 + u16::try_from(last_octet).expect("port"),
            ));
            call(
                app,
                request_peer(
                    Method::POST,
                    "/api/auth/login",
                    None,
                    &[],
                    Some(
                        json!({"email": "locked@tst.test", "password": "wrong-pass-1"}).to_string(),
                    ),
                    Some(peer),
                ),
            )
            .await
        }
    };
    {
        let state = Db::open(&Config::test_for(path_str.clone())).expect("open lockout db");
        let app = build_app(state.clone());
        for i in 1..=10u32 {
            let (status, _, _) = attempt(&app, i).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "attempt {i}");
        }
        let (status, _, _) = attempt(&app, 11).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "11th attempt locked");
        drop(app);
        drop(state);
    }
    {
        let state = Db::open(&Config::test_for(path_str.clone())).expect("reopen lockout db");
        let app = build_app(state);
        let (status, _, _) = attempt(&app, 12).await;
        assert_eq!(
            status,
            StatusCode::TOO_MANY_REQUESTS,
            "lockout must survive restart"
        );
    }
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{path_str}{suffix}"));
    }
}

#[tokio::test]
async fn absolute_expiry_and_login_rotates_token() {
    // Item 17: backdating created_at by 91 days kills the session
    // (90-day absolute cap), and a fresh login retires the old token.
    let state = Db::test();
    let app = build_app(state.clone());
    let token1 = register_token(&app, "rotate@tst.test", "verify-pass-1").await;
    // Login presenting the current token rotates it: the old token is
    // retired and the fresh cookie token works.
    let (status, headers, text) = call(
        app.clone(),
        request(
            Method::POST,
            "/api/auth/login",
            Some(&token1),
            &[],
            Some(json!({"email": "rotate@tst.test", "password": "verify-pass-1"}).to_string()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "rotating login: {text}");
    let token2 = cookie_token(&headers);
    let (status, _) = get_json(&app, "/api/auth/me", &token1).await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "login must retire old token"
    );
    let (status, _) = get_json(&app, "/api/auth/me", &token2).await;
    assert_eq!(status, StatusCode::OK);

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
            "UPDATE auth_sessions SET created_at=?1",
            rusqlite::params![now - 91 * 86_400],
        )
        .expect("backdate created_at");
    }
    let (status, _) = get_json(&app, "/api/auth/me", &token2).await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "absolute-expired must be 401"
    );
}

#[tokio::test]
async fn secure_cookie_and_hsts_follow_config_and_trust_proxy() {
    // Items 17/18/20: Secure with FITNESS_COOKIE_SECURE, or with
    // x-forwarded-proto=https only behind a trusted proxy; HSTS rides
    // along with secure cookies.
    let state = open_test_config(|c| c.cookie_secure = true);
    let app = build_app(state);
    let (status, headers, _) = register(&app, "secure@tst.test", "verify-pass-1").await;
    assert_eq!(status, StatusCode::CREATED);
    let cookie = headers
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .expect("set-cookie")
        .to_string();
    assert!(cookie.contains("; Secure"), "cookie: {cookie}");
    let (status, headers, _) =
        call(app, request(Method::GET, "/api/health", None, &[], None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        headers
            .get("strict-transport-security")
            .and_then(|v| v.to_str().ok()),
        Some("max-age=31536000; includeSubDomains")
    );

    // Trusted proxy reporting https -> Secure even without the config flag.
    let state = open_test_config(|c| c.trust_proxy = true);
    let app = build_app(state);
    let (status, headers, _) = call(
        app,
        request(
            Method::POST,
            "/api/auth/register",
            None,
            &[("x-forwarded-proto", "https")],
            Some(
                json!({"email": "tp@tst.test", "display_name": "TP", "password": "verify-pass-1"})
                    .to_string(),
            ),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let cookie = headers
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .expect("set-cookie")
        .to_string();
    assert!(
        cookie.contains("; Secure"),
        "trusted https cookie: {cookie}"
    );

    // Untrusted proxy header is ignored -> no Secure flag.
    let state = open_test_config(|_| {});
    let app = build_app(state);
    let (status, headers, _) = call(
        app,
        request(
            Method::POST,
            "/api/auth/register",
            None,
            &[("x-forwarded-proto", "https")],
            Some(json!({"email": "ntp@tst.test", "display_name": "NTP", "password": "verify-pass-1"}).to_string()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let cookie = headers
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .expect("set-cookie")
        .to_string();
    assert!(
        !cookie.contains("Secure"),
        "untrusted xfp must not set Secure: {cookie}"
    );
}

#[tokio::test]
async fn claim_legacy_second_account_gets_403() {
    // Item 24: only the first registered account may claim legacy
    // "local" data.
    let state = Db::test();
    let app = build_app(state);
    let token1 = register_token(&app, "first@tst.test", "verify-pass-1").await;
    let token2 = register_token(&app, "second@tst.test", "verify-pass-1").await;
    let (status, body) = post_json(&app, "/api/auth/claim-legacy", &token2, json!({})).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "second claim: {body}");
    let (status, body) = post_json(&app, "/api/auth/claim-legacy", &token1, json!({})).await;
    assert_eq!(status, StatusCode::OK, "first claim: {body}");
}

#[tokio::test]
async fn mcp_phq9_output_carries_crisis_block() {
    // Item 33 (MHL-01 MCP guard): an MCP-created PHQ-9 with item 9 > 0
    // surfaces safety_flag and the verified She Writes Woman crisis
    // wording in MCP output.
    let state = Db::test();
    let app = build_app(state);
    let token = register_token(&app, "mcp9@tst.test", "verify-pass-1").await;
    let call_tool = |name: &'static str, arguments: Value| {
        let app = app.clone();
        let token = token.clone();
        async move {
            call(
                app,
                request(
                    Method::POST,
                    "/mcp",
                    Some(&token),
                    &[],
                    Some(
                        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": arguments}})
                            .to_string(),
                    ),
                ),
            )
            .await
        }
    };
    let (status, _, text) = call_tool(
        "fitness.health_assessment_create",
        json!({"assessments": [{"id": "mcp-phq9-1", "kind": "phq9", "taken_at": "2026-12-31T08:00:00Z", "answers": [0,0,0,0,0,0,0,0,2]}]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "mcp create: {text}");
    let (status, _, text) = call_tool("fitness.health_assessments_list", json!({})).await;
    assert_eq!(status, StatusCode::OK, "mcp list: {text}");
    assert!(text.contains("safety_flag"), "mcp list: {text}");
    assert!(
        text.contains("She Writes Woman"),
        "mcp crisis block: {text}"
    );
    assert!(text.contains("0800 800 2000"), "mcp crisis number: {text}");
    assert!(text.contains("112"), "mcp crisis emergency: {text}");
}

#[tokio::test]
async fn json_limits_apply_on_every_json_route() {
    // Item 23: an oversize (5,000-byte) string is 422 on every
    // JSON-body route family — sessions, exercises, sync,
    // body-weight, activity, tools, routines, xen collect, catalog
    // import and /mcp params.
    let state = Db::test();
    let app = build_app(state);
    let token = register_token(&app, "table@tst.test", "verify-pass-1").await;
    let long = "x".repeat(5_000);
    let cases: Vec<(&str, Value)> = vec![
        ("/api/sessions", json!({"pad": long})),
        ("/api/exercises", json!({"pad": long})),
        ("/api/sync/merge", json!({"pad": long})),
        ("/api/body-weight", json!({"pad": long})),
        ("/api/activity", json!({"pad": long})),
        ("/api/tools/plates", json!({"pad": long})),
        ("/api/routines/table/session", json!({"pad": long})),
        ("/api/xen/sensor-records/collect", json!({"pad": long})),
        ("/api/catalog/import-opengym", json!({"pad": long})),
        (
            "/mcp",
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {"pad": long}}),
        ),
    ];
    for (uri, body) in cases {
        let (status, val) = post_json(&app, uri, &token, body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{uri} -> {val}");
    }
}

#[tokio::test]
async fn five_mib_health_import_returns_200() {
    // Item 21: import routes keep their 16 MiB limit above the 1 MiB
    // global cap — a >5 MiB JSON import succeeds.
    let state = Db::test();
    let app = build_app(state);
    let token = register_token(&app, "bigimport@tst.test", "verify-pass-1").await;
    let mut samples = Vec::new();
    for i in 0..40_000 {
        samples.push(json!({
            "id": format!("big-{}", i),
            "kind": "heart_rate",
            "started_at": "2026-01-01T00:00:00Z",
            "ended_at": "2026-01-01T00:01:00Z",
            "value": 72.0,
            "unit": "bpm"
        }));
    }
    let body = json!({"samples": samples}).to_string();
    assert!(body.len() > 5 * 1024 * 1024, "payload {} bytes", body.len());
    let (status, _, text) = call(
        app,
        request(
            Method::POST,
            "/api/health/import/json",
            Some(&token),
            &[],
            Some(body),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "5MiB import: {text}");
}

#[tokio::test]
async fn apple_xml_streams_to_disk_and_imports() {
    // Item 21: the Apple XML route spools to disk and parses from the
    // spool file; a one-record export imports cleanly.
    let state = Db::test();
    let app = build_app(state);
    let token = register_token(&app, "apple@tst.test", "verify-pass-1").await;
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?><HealthData locale="en_US"><Record type="HKQuantityTypeIdentifierStepCount" sourceName="iPhone" unit="count" startDate="2026-12-30 08:00:00 +0100" endDate="2026-12-30 08:05:00 +0100" value="500"/></HealthData>"#;
    let (status, _, text) = call(
        app,
        request(
            Method::POST,
            "/api/health/import/apple-xml",
            Some(&token),
            &[],
            Some(xml.to_string()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "apple-xml body: {text}");
    assert!(
        text.contains("\"samples_inserted\":1"),
        "apple-xml counts: {text}"
    );
}

#[test]
fn real_binary_binds_ephemeral_port_from_env() {
    // Item 5: the actual binary honours PORT=0/BIND (ephemeral port,
    // printed bound address is real) and serves /api/health.
    let bin = std::path::PathBuf::from(env!("CARGO_BIN_EXE_fitness-server"));
    let bin = if bin.exists() {
        bin
    } else {
        // Fallback: walk up from this test binary to target/debug/.
        let exe = std::env::current_exe().expect("current exe");
        let mut found = None;
        let mut dir = exe.parent().map(std::path::Path::to_path_buf);
        while let Some(d) = dir {
            if d.file_name().is_some_and(|n| n == "debug") {
                found = Some(d.join("fitness-server"));
                break;
            }
            dir = d.parent().map(std::path::Path::to_path_buf);
        }
        found.expect("target/debug dir above test binary")
    };
    assert!(bin.exists(), "server binary not built at {}", bin.display());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let db_path = std::env::temp_dir().join(format!(
        "fitness-realbin-{}-{}.db",
        std::process::id(),
        nanos
    ));
    let mut child = Command::new(&bin)
        .env("PORT", "0")
        .env("BIND", "127.0.0.1")
        .env("FITNESS_DB", db_path.to_string_lossy().as_ref())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn server binary");
    let stdout = child.stdout.take().expect("child stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    reader.read_line(&mut line).expect("startup line");
    let port_str = line
        .split("127.0.0.1:")
        .nth(1)
        .unwrap_or_else(|| panic!("no bound address in startup line: {line}"));
    let port_digits: String = port_str.chars().take_while(char::is_ascii_digit).collect();
    let port: u16 = port_digits.parse().expect("bound port parses");
    assert_ne!(port, 0, "ephemeral bind must print a real port: {line}");

    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect to bound port");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("read timeout");
    writeln!(
        stream,
        "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
    )
    .expect("write request");
    let mut resp = String::new();
    stream.read_to_string(&mut resp).expect("read response");
    let _ = child.kill();
    let _ = child.wait();
    let first_line = resp.lines().next().unwrap_or("");
    assert!(first_line.contains("200"), "health response: {resp}");
    assert!(resp.contains("\"ok\":true"), "health body: {resp}");
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{}", db_path.display(), suffix));
    }
}
