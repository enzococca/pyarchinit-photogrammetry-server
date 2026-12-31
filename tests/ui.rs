//! The browser application: served to who is signed in, with a policy that lets only itself run.
use std::sync::Arc;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use ppg_server::store::Store;
use ppg_server::web::{app, Config};
use tower::ServiceExt;

#[tokio::test]
async fn the_application_and_its_files() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::memory().unwrap());
    store.create_user("vera", "test password 1", false).unwrap();
    let id = store.verify("vera", "test password 1").unwrap().id;
    let cookie = format!("__Host-ppg_session={}", store.new_session(id).unwrap());
    let config = Config { data: dir.path().into(), secure_cookies: true, python: "python3".into(), engine: None, plugin_commands: false, assistant: None, import_folder: None, desktop_panes: None, desktop_args: Vec::new() };
    let router = app(store, config);
    let get = |path: &str, cookie: &str| {
        let r = Request::get(path).header(header::COOKIE, cookie).body(Body::empty()).unwrap();
        router.clone().oneshot(r)
    };
    assert_eq!(get("/app/", "").await.unwrap().status(), StatusCode::SEE_OTHER);
    let page = get("/app/", &cookie).await.unwrap();
    assert_eq!(page.status(), StatusCode::OK);
    let policy = page.headers()[header::CONTENT_SECURITY_POLICY].to_str().unwrap().to_string();
    assert!(policy.contains("script-src 'self' 'wasm-unsafe-eval' 'sha256-"), "{policy}");
    assert!(policy.contains("frame-src 'self'") && policy.contains("img-src 'self' data:") && policy.contains("frame-ancestors 'none'"));
    for (file, kind) in [("ppg-ui.js", "text/javascript"), ("ppg-ui_bg.wasm", "application/wasm"), ("style.css", "text/css")] {
        let r = get(&format!("/app/{file}"), &cookie).await.unwrap();
        assert_eq!((r.status(), r.headers()[header::CONTENT_TYPE].to_str().unwrap()), (StatusCode::OK, kind));
    }
    assert_eq!(get("/app/other", &cookie).await.unwrap().status(), StatusCode::NOT_FOUND);
}

/// Every text of the pages and of the engine's commands has its Arabic (`ui/words.py` lists them).
#[test]
fn every_text_has_its_arabic() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let table: std::collections::HashMap<String, String> = serde_json::from_str(&std::fs::read_to_string(root.join("ui/ar.json")).unwrap()).unwrap();
    for file in ["ui/src/workspace.rs", "ui/src/plan.rs", "src/web.rs", "ui/src/layers.rs", "ui/src/units.rs", "ui/src/desk.rs"] {
        let text = std::fs::read_to_string(root.join(file)).unwrap();
        // t("italiano", "english"), also lang.t
        for call in text.split("t(\"").skip(1) {
            let Some((_, rest)) = call.split_once("\", \"") else { continue };
            let Some((english, after)) = rest.split_once('"') else { continue };
            if after.starts_with(')') && !english.contains('\\') && !call.starts_with('"') && call.split_once("\", \"").is_some_and(|(it, _)| !it.contains('"')) {
                assert!(table.contains_key(english), "{file}: {english}");
            }
        }
    }
}
