//! The browser application (built from `ui/` with trunk, carried inside the server).
use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use axum::Router;
use sha2::{Digest, Sha256};

use crate::web::App;

const PAGE: &str = include_str!("../ui/dist/index.html");
const SCRIPT: &str = include_str!("../ui/dist/ppg-ui.js");
const PROGRAM: &[u8] = include_bytes!("../ui/dist/ppg-ui_bg.wasm");
const STYLE: &str = include_str!("../ui/dist/style.css");
const VOICE: &str = include_str!("../ui/voice.js");

pub(crate) fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/app", get(|| async { Redirect::to("/app/") }))
        .route("/app/", get(page))
        .route("/app/{file}", get(asset))
}

/// The page has one inline script, the loader trunk writes: it is let in by its digest.
fn policy() -> String {
    let script = PAGE
        .split_once("<script type=\"module\">")
        .and_then(|(_, rest)| rest.split_once("</script>"))
        .map_or("", |(script, _)| script);
    // browsers hash the text with line ends as LF
    let digest = base64(&Sha256::digest(script.replace("\r\n", "\n").as_bytes()));
    format!(
        "default-src 'none'; script-src 'self' 'wasm-unsafe-eval' 'sha256-{digest}'; style-src 'self'; style-src-attr 'unsafe-inline'; \
         connect-src 'self'; img-src 'self' data:; frame-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'"
    )
}

fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = (0..3).fold(0u32, |n, k| (n << 8) | u32::from(*chunk.get(k).unwrap_or(&0)));
        for k in 0..4 {
            out.push(if k <= chunk.len() { ABC[(n >> (18 - 6 * k) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

fn signed_in(app: &App, headers: &HeaderMap) -> bool {
    app.session_id(headers).and_then(|id| app.store.session(id)).is_some()
}

async fn page(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if !signed_in(&app, &headers) {
        return Redirect::to("/login").into_response();
    }
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8".to_string()), (header::CONTENT_SECURITY_POLICY, policy())], PAGE).into_response()
}

async fn asset(State(app): State<Arc<App>>, Path(file): Path<String>, headers: HeaderMap) -> Response {
    if !signed_in(&app, &headers) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let (kind, body): (&str, &[u8]) = match file.as_str() {
        "ppg-ui.js" => ("text/javascript", SCRIPT.as_bytes()),
        "ppg-ui_bg.wasm" => ("application/wasm", PROGRAM),
        "style.css" => ("text/css", STYLE.as_bytes()),
        "voice.js" => ("text/javascript", VOICE.as_bytes()),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    ([(header::CONTENT_TYPE, kind)], body).into_response()
}
