use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::Json;
use fitness_core::HealthError;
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

/// FND-04: typed engine errors map onto HTTP statuses in exactly one
/// place — Invalid/OutOfRange→422, NotFound→404, Conflict→409,
/// Unsupported→501, Parse→400, Io→500. Handlers propagate engine
/// errors with `?` instead of hand-mapping string messages.
impl From<HealthError> for ApiError {
    fn from(e: HealthError) -> ApiError {
        let code = match &e {
            HealthError::Invalid { .. } | HealthError::OutOfRange { .. } => {
                StatusCode::UNPROCESSABLE_ENTITY
            }
            HealthError::NotFound(_) => StatusCode::NOT_FOUND,
            HealthError::Conflict(_) => StatusCode::CONFLICT,
            HealthError::Unsupported(_) => StatusCode::NOT_IMPLEMENTED,
            HealthError::Parse { .. } => StatusCode::BAD_REQUEST,
            HealthError::Io(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        ApiError::new(code, &e.to_string())
    }
}

/// Maximum JSON nesting depth accepted by the input limiter (SEC-07).
pub const MAX_JSON_DEPTH: usize = 32;
/// Maximum bytes in any single JSON string value (SEC-07, item 22:
/// bytes, not chars).
pub const MAX_JSON_STRING_BYTES: usize = 4_096;
/// Maximum bytes for fields named `note`/`notes` (SEC-07, item 22).
pub const MAX_JSON_NOTE_BYTES: usize = 16_384;
/// Back-compat alias (bytes now, despite the historic name).
pub const MAX_JSON_STRING_CHARS: usize = MAX_JSON_STRING_BYTES;
/// Maximum items in one batch payload (SEC-07).
pub const MAX_BATCH_ITEMS: usize = 50_000;

/// SEC-07 input limits over a decoded JSON value: bounded nesting,
/// bounded string byte lengths (16 KiB for `note`/`notes` fields,
/// 4 KiB elsewhere), and finite numbers only. Returns 422.
pub fn validate_json_limits(v: &Value) -> Result<(), ApiError> {
    fn walk(v: &Value, depth: usize, field: Option<&str>) -> Result<(), String> {
        if depth > MAX_JSON_DEPTH {
            return Err("json nesting too deep".to_string());
        }
        match v {
            Value::String(s) => {
                let limit = match field {
                    Some("note" | "notes") => MAX_JSON_NOTE_BYTES,
                    _ => MAX_JSON_STRING_BYTES,
                };
                if s.len() > limit {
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
                    walk(item, depth + 1, field)?;
                }
                Ok(())
            }
            Value::Object(map) => {
                for (k, val) in map {
                    if k.len() > MAX_JSON_STRING_BYTES {
                        return Err("string value too long".to_string());
                    }
                    walk(val, depth + 1, Some(k.as_str()))?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
    walk(v, 0, None).map_err(|e| err(StatusCode::UNPROCESSABLE_ENTITY, &e))
}

/// Largest array length anywhere in a batch payload (SEC-07, item 22:
/// nested arrays count too, not just top-level lists).
pub fn batch_item_count(v: &Value) -> usize {
    match v {
        Value::Array(items) => items
            .iter()
            .map(batch_item_count)
            .max()
            .map_or(items.len(), |m| m.max(items.len())),
        Value::Object(map) => map.values().map(batch_item_count).max().unwrap_or(0),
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
        .map_or(0, |d| d.as_secs())
}

pub(crate) fn random_bytes(n: usize) -> Vec<u8> {
    use std::io::Read;
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut buf = vec![0u8; n];
    // OS entropy via /dev/urandom (Linux server target). This drops
    // the direct `rand` dependency (item 28: one major per crypto
    // crate family in the graph). The fallback mixes clock, pid and
    // a process counter through a SplitMix64 stream — only reached
    // if /dev/urandom is somehow unreadable.
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        if f.read_exact(&mut buf).is_ok() {
            return buf;
        }
    }
    let mut state = (now_unix() ^ (std::process::id() as u64) << 32)
        ^ COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    for b in &mut buf {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        *b = ((z ^ (z >> 31)) >> 56) as u8;
    }
    buf
}

pub(crate) fn chrono_today() -> String {
    // No date crate dependency: derive from unix time via civil-from-days.
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let days = secs.div_euclid(86400);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_error_status_mapping_per_variant() {
        let cases: Vec<(HealthError, StatusCode)> = vec![
            (
                HealthError::Invalid {
                    field: "value",
                    reason: "bad".into(),
                },
                StatusCode::UNPROCESSABLE_ENTITY,
            ),
            (
                HealthError::OutOfRange {
                    field: "reps",
                    min: 1.0,
                    max: 12.0,
                    got: 40.0,
                },
                StatusCode::UNPROCESSABLE_ENTITY,
            ),
            (
                HealthError::NotFound("session".into()),
                StatusCode::NOT_FOUND,
            ),
            (
                HealthError::Conflict("duplicate id".into()),
                StatusCode::CONFLICT,
            ),
            (
                HealthError::Unsupported("fit import".into()),
                StatusCode::NOT_IMPLEMENTED,
            ),
            (
                HealthError::Parse {
                    format: "csv",
                    at: 12,
                    msg: "bad header".into(),
                },
                StatusCode::BAD_REQUEST,
            ),
            (
                HealthError::Io("disk full".into()),
                StatusCode::INTERNAL_SERVER_ERROR,
            ),
        ];
        for (e, want) in cases {
            let api: ApiError = e.into();
            assert_eq!(api.0, want);
        }
    }
}
