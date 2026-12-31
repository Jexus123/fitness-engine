use axum::http::header;
use axum::response::{IntoResponse, Response};

pub(crate) fn static_response(body: &'static str, content_type: &str) -> Response {
    (
        axum::http::HeaderMap::from_iter([(
            header::CONTENT_TYPE,
            header::HeaderValue::from_static(match content_type {
                "html" => "text/html; charset=utf-8",
                "js" => "text/javascript; charset=utf-8",
                "css" => "text/css; charset=utf-8",
                "json" => "application/json",
                _ => "text/plain; charset=utf-8",
            }),
        )]),
        body,
    )
        .into_response()
}

pub(crate) async fn index_handler() -> Response {
    static_response(include_str!("../../web/index.html"), "html")
}
pub(crate) async fn app_js_handler() -> Response {
    static_response(include_str!("../../web/app.js"), "js")
}
pub(crate) async fn style_handler() -> Response {
    static_response(include_str!("../../web/style.css"), "css")
}
pub(crate) async fn manifest_handler() -> Response {
    static_response(include_str!("../../web/manifest.webmanifest"), "json")
}
pub(crate) async fn sw_handler() -> Response {
    static_response(include_str!("../../web/sw.js"), "js")
}

pub mod auth;
pub mod exercises;
pub mod export;
pub mod health;
pub mod insights;
pub mod mcp;
pub mod progress;
pub mod routines;
pub mod sessions;
pub mod sync;
pub mod tools;
