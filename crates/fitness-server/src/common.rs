use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::Json;
use rand::RngCore;
use serde_json::{json, Value};

/// API error type for every handler: HTTP status, extra response
/// headers (e.g. `Retry-After` on 429s, SEC-02), and a JSON body of the
/// historic `{"error": "..."}` shape.
pub struct ApiError(pub StatusCode, pub HeaderMap, pub Json<Value>);

impl ApiError {
    /// Plain error with no extra headers.
    pub fn new(code: StatusCode, msg: &str) -> ApiError {
        ApiError(code, HeaderMap::new(), Json(json!({"error": msg})))
    }

    /// Error carrying a `Retry-After` header (seconds), for 429s.
    pub fn with_retry_after(code: StatusCode, msg: &str, retry_after_secs: u64) -> ApiError {
        let mut headers = HeaderMap::new();
        if let Ok(v) = axum::http::HeaderValue::from_str(&retry_after_secs.to_string()) {
            headers.insert(axum::http::header::RETRY_AFTER, v);
        }
        ApiError(
            code,
            headers,
            Json(json!({"error": msg, "retry_after_secs": retry_after_secs})),
        )
    }
}

impl axum::response::IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut resp = self.2.into_response();
        *resp.status_mut() = self.0;
        resp.headers_mut().extend(self.1);
        resp
    }
}

/// The historic error constructor used across handlers.
pub fn err(code: StatusCode, msg: &str) -> ApiError {
    ApiError::new(code, msg)
}

/// Maximum JSON nesting depth accepted by the input limiter (SEC-07).
pub const MAX_JSON_DEPTH: usize = 32;
/// Maximum characters in any single JSON string value (SEC-07).
pub const MAX_JSON_STRING_CHARS: usize = 8_192;
/// Maximum items in one batch payload (SEC-07).
pub const MAX_BATCH_ITEMS: usize = 50_000;

/// SEC-07 input limits over a decoded JSON value: bounded nesting,
/// bounded string lengths, and finite numbers only (JSON the client
/// sent must not smuggle NaN/Infinity through float parsing). Returns
/// 422 on violation.
pub fn validate_json_limits(v: &Value) -> Result<(), ApiError> {
    fn walk(v: &Value, depth: usize) -> Result<(), String> {
        if depth > MAX_JSON_DEPTH {
            return Err("json nesting too deep".to_string());
        }
        match v {
            Value::String(s) => {
                if s.chars().count() > MAX_JSON_STRING_CHARS {
                    return Err("string value too long".to_string());
                }
                Ok(())
            }
            Value::Number(n) => match n.as_f64() {
                Some(f) if f.is_finite() => Ok(()),
                _ => Err("non-finite number".to_string()),
            },
            Value::Array(items) => {
                for item in items {
                    walk(item, depth + 1)?;
                }
                Ok(())
            }
            Value::Object(map) => {
                for (k, val) in map {
                    if k.chars().count() > MAX_JSON_STRING_CHARS {
                        return Err("string value too long".to_string());
                    }
                    walk(val, depth + 1)?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
    walk(v, 0).map_err(|e| err(StatusCode::UNPROCESSABLE_ENTITY, &e))
}

/// Largest top-level array length in a batch payload (SEC-07):
/// batch bodies are objects whose item lists live under one key
/// (e.g. `"samples": [...]`), so the cap applies to the biggest list.
pub fn batch_item_count(v: &Value) -> usize {
    match v {
        Value::Array(items) => items.len(),
        Value::Object(map) => map
            .values()
            .map(|val| match val {
                Value::Array(items) => items.len(),
                _ => 0,
            })
            .max()
            .unwrap_or(0),
        _ => 0,
    }
}

/// SEC-07 batch cap: at most [`MAX_BATCH_ITEMS`] items per batch payload.
pub fn check_batch_len(count: usize) -> Result<(), ApiError> {
    if count > MAX_BATCH_ITEMS {
        return Err(err(StatusCode::UNPROCESSABLE_ENTITY, "batch too large"));
    }
    Ok(())
}

pub fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub(crate) fn random_bytes(n: usize) -> Vec<u8> {
    let mut buf = vec![0u8; n];
    rand::rngs::OsRng.fill_bytes(&mut buf);
    buf
}

pub(crate) fn chrono_today() -> String {
    // No date crate dependency: derive from unix time via civil-from-days.
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86400);
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{:04}-{:02}-{:02}", y, m, d)
}
