use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use ppg_server::store::{Role, Store};
use ppg_server::web::{app, Config};
use serde_json::Value;
use tower::ServiceExt;

const PASSWORD: &str = "test password 1";
const ORIGIN: &str = "https://ppg.example";

struct Server {
    router: Router,
    store: Arc<Store>,
    dir: tempfile::TempDir,
}

fn server() -> Server {
    server_with(false)
}

fn server_with(extras: bool) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::memory().unwrap());
    for (name, admin) in [("root", true), ("edi", false), ("vera", false), ("out", false)] {
        store.create_user(name, PASSWORD, admin).unwrap();
    }
    for slug in ["tell", "wadi"] {
        store.create_project(slug, slug).unwrap();
        store.set_member(slug, "edi", Some(Role::Editor)).unwrap();
    }
    store.set_member("tell", "vera", Some(Role::Viewer)).unwrap();
    let engine = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake_engine.py");
    let config = Config {
        data: dir.path().into(),
        secure_cookies: true,
        python: if cfg!(windows) { "python".into() } else { "python3".into() },
        engine: Some(engine),
        plugin_commands: extras,
        assistant: extras.then(|| "local".to_string()),
        import_folder: extras.then(|| dir.path().to_path_buf()),
        desktop_panes: extras.then(|| dir.path().join("plugins")),
        desktop_args: Vec::new(),
    };
    Server { router: app(store.clone(), config), store, dir }
}

impl Server {
    async fn send(&self, who: &str, method: &str, path: &str, kind: &str, body: Vec<u8>, origin: &str) -> (StatusCode, Value) {
        let mut r = Request::builder().method(method).uri(path).header(header::HOST, "ppg.example");
        if !who.is_empty() {
            let id = self.store.verify(who, PASSWORD).unwrap().id;
            r = r.header(header::COOKIE, format!("__Host-ppg_session={}", self.store.new_session(id).unwrap()));
        }
        if !origin.is_empty() {
            r = r.header(header::ORIGIN, origin);
        }
        if !kind.is_empty() {
            r = r.header(header::CONTENT_TYPE, kind);
        }
        let response = self.router.clone().oneshot(r.body(Body::from(body)).unwrap()).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
        let value = serde_json::from_slice(&bytes).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into()));
        (status, value)
    }

    async fn get(&self, who: &str, path: &str) -> (StatusCode, Value) {
        self.send(who, "GET", path, "", Vec::new(), "").await
    }

    async fn post(&self, who: &str, path: &str) -> (StatusCode, Value) {
        self.send(who, "POST", path, "application/json", b"{}".to_vec(), ORIGIN).await
    }

    async fn finished(&self, slug: &str) -> Value {
        for _ in 0..200 {
            let job = self.get("edi", &format!("/app/api/p/{slug}")).await.1["job"].clone();
            if job["running"] == false {
                return job;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the job did not end");
    }
}

#[tokio::test]
async fn who_am_i_and_my_projects() {
    let s = server();
    assert_eq!(s.get("", "/app/api/me").await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(s.get("vera", "/app/api/me").await.1["name"], "vera");
    let (_, list) = s.get("vera", "/app/api/projects").await;
    assert_eq!(list, serde_json::json!([{"slug": "tell", "title": "tell", "role": "viewer"}]));
    assert_eq!(s.get("vera", "/app/api/commands").await.1[0]["id"], "align");
    assert_eq!(s.get("out", "/app/api/p/tell").await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_step_runs_and_is_followed() {
    let s = server();
    for (who, status) in [("vera", StatusCode::FORBIDDEN), ("out", StatusCode::NOT_FOUND), ("", StatusCode::UNAUTHORIZED)] {
        assert_eq!(s.post(who, "/app/api/p/tell/run/align").await.0, status, "{who}");
    }
    let elsewhere = s.send("edi", "POST", "/app/api/p/tell/run/align", "application/json", b"{}".to_vec(), "https://evil.example").await;
    assert_eq!(elsewhere.0, StatusCode::FORBIDDEN);
    assert_eq!(s.post("edi", "/app/api/p/tell/run/shell").await.0, StatusCode::NOT_FOUND);
    assert_eq!(s.post("edi", "/app/api/p/tell/run/align").await.0, StatusCode::ACCEPTED);
    let job = s.finished("tell").await;
    assert_eq!((job["outcome"].as_str(), job["command"].as_str()), (Some("done"), Some("align")));
    assert!(job["log"].as_array().unwrap().iter().any(|m| m == "half way"));
    let (_, project) = s.get("vera", "/app/api/p/tell").await;
    assert_eq!(project["status"]["products"], serde_json::json!(["dem"]));
}

#[tokio::test]
async fn one_job_per_project_and_cancel() {
    let s = server();
    assert_eq!(s.post("edi", "/app/api/p/tell/run/slow").await.0, StatusCode::ACCEPTED);
    assert_eq!(s.post("edi", "/app/api/p/tell/run/align").await.0, StatusCode::CONFLICT);
    // another project waits its turn: one computation at a time
    assert_eq!(s.post("edi", "/app/api/p/wadi/run/align").await.0, StatusCode::ACCEPTED);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(s.get("edi", "/app/api/p/wadi").await.1["job"]["running"], true);
    assert_eq!(s.post("vera", "/app/api/p/tell/cancel").await.0, StatusCode::FORBIDDEN);
    assert_eq!(s.post("edi", "/app/api/p/tell/cancel").await.0, StatusCode::ACCEPTED);
    assert_eq!(s.finished("tell").await["outcome"], "cancelled");
    assert_eq!(s.finished("wadi").await["outcome"], "done");
}

#[tokio::test]
async fn photos_go_up_under_safe_names() {
    let s = server();
    let mut body = Vec::new();
    for name in ["a.jpg", "../../b.JPG", "evil.sh"] {
        body.extend(format!("--B\r\nContent-Disposition: form-data; name=\"photos\"; filename=\"{name}\"\r\n\r\nx\r\n").bytes());
    }
    body.extend(b"--B--\r\n");
    let kind = "multipart/form-data; boundary=B";
    assert_eq!(s.send("vera", "POST", "/app/api/p/tell/photos", kind, body.clone(), ORIGIN).await.0, StatusCode::FORBIDDEN);
    assert_eq!(s.send("edi", "POST", "/app/api/p/tell/photos", kind, body, ORIGIN).await.0, StatusCode::ACCEPTED);
    assert_eq!(s.finished("tell").await["outcome"], "done");
    let mut names: Vec<_> = std::fs::read_dir(s.dir.path().join("work/tell/photos"))
        .unwrap()
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["a.jpg", "b.JPG"]);
}

#[tokio::test]
async fn downloads_are_the_products_for_editors() {
    let s = server();
    s.post("edi", "/app/api/p/tell/run/align").await;
    s.finished("tell").await;
    assert_eq!(s.get("edi", "/app/api/p/tell/download/dem").await, (StatusCode::OK, Value::String("heights".into())));
    assert_eq!(s.get("vera", "/app/api/p/tell/download/dem").await.0, StatusCode::FORBIDDEN);
    assert_eq!(s.get("edi", "/app/api/p/tell/download/..%2F..%2Fppg.db").await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn deleting_a_project_stops_its_job_and_removes_its_files() {
    let s = server();
    s.post("edi", "/app/api/p/tell/run/slow").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let r = s.send("root", "POST", "/admin/projects/tell/delete", "application/x-www-form-urlencoded", Vec::new(), ORIGIN).await;
    assert_eq!(r.0, StatusCode::SEE_OTHER);
    assert!(!s.dir.path().join("work/tell").exists());
}

#[tokio::test]
async fn photos_and_the_views_of_the_results_are_for_members() {
    let s = server();
    let body = b"--B\r\nContent-Disposition: form-data; name=\"photos\"; filename=\"a.jpg\"\r\n\r\npixels\r\n--B--\r\n".to_vec();
    s.send("edi", "POST", "/app/api/p/tell/photos", "multipart/form-data; boundary=B", body, ORIGIN).await;
    s.finished("tell").await;
    s.post("edi", "/app/api/p/tell/run/align").await;
    s.finished("tell").await;
    assert_eq!(s.get("vera", "/app/api/p/tell/photo/0").await, (StatusCode::OK, Value::String("pixels".into())));
    for path in ["/app/api/p/tell/photo/0", "/app/api/p/tell/thumb/0", "/app/view/tell/"] {
        assert_eq!(s.get("out", path).await.0, StatusCode::NOT_FOUND, "{path}");
    }
    assert_eq!(s.get("vera", "/app/api/p/tell/photo/7").await.0, StatusCode::NOT_FOUND);
    assert_eq!(s.get("vera", "/app/view/tell/").await, (StatusCode::OK, Value::String("<p>view</p>".into())));
    assert!(s.get("vera", "/app/api/p/tell").await.1["view"].as_u64().unwrap() > 0);
    // what was computed is not the site someone published by hand
    assert_eq!(s.get("vera", "/p/tell/site/").await.0, StatusCode::NOT_FOUND);
}

fn part(name: &str, content: &str) -> Vec<u8> {
    format!("--B\r\nContent-Disposition: form-data; name=\"photos\"; filename=\"{name}\"\r\n\r\n{content}\r\n--B--\r\n").into_bytes()
}

#[tokio::test]
async fn photos_of_the_same_name_are_both_kept_and_a_retry_is_read() {
    let s = server();
    let send = |body| s.send("edi", "POST", "/app/api/p/tell/photos", "multipart/form-data; boundary=B", body, ORIGIN);
    for (content, expected) in [("one", 1), ("two", 2), ("two", 2)] {
        assert_eq!(send(part("IMG.jpg", content)).await.0, StatusCode::ACCEPTED, "{content}");
        assert_eq!(s.finished("tell").await["outcome"], "done");
        assert_eq!(std::fs::read_dir(s.dir.path().join("work/tell/photos")).unwrap().count(), expected);
    }
}

#[tokio::test]
async fn documents_the_plan_and_the_database() {
    let s = server();
    let work = s.dir.path().join("work/tell");
    std::fs::create_dir_all(work.join("documents")).unwrap();
    std::fs::write(work.join("documents/section_1.svg"), "<svg/>").unwrap();
    std::fs::write(work.join("plan.png"), "png").unwrap();
    assert_eq!(s.get("vera", "/app/api/p/tell/document/section_1.svg").await, (StatusCode::OK, Value::String("<svg/>".into())));
    assert_eq!(s.get("vera", "/app/api/p/tell/plan.png").await.0, StatusCode::OK);
    for path in ["/app/api/p/tell/document/section_1.svg", "/app/api/p/tell/plan.png", "/app/api/p/tell/database"] {
        assert_eq!(s.get("out", path).await.0, StatusCode::NOT_FOUND, "{path}");
    }
    assert_eq!(s.get("vera", "/app/api/p/tell/document/..%2Fplan.png").await.0, StatusCode::NOT_FOUND);
    let put = |who: &'static str, body: &'static [u8], origin: &'static str| {
        s.send(who, "PUT", "/app/api/p/tell/database", "application/octet-stream", body.to_vec(), origin)
    };
    let sqlite: &[u8] = b"SQLite format 3\0rest";
    assert_eq!(put("vera", sqlite, ORIGIN).await.0, StatusCode::FORBIDDEN);
    assert_eq!(put("edi", sqlite, "").await.0, StatusCode::FORBIDDEN);
    assert_eq!(put("edi", b"something else", ORIGIN).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(put("edi", b"SQLite format 3\0other", ORIGIN).await.0, StatusCode::BAD_REQUEST, "refused by the engine");
    assert_eq!(put("edi", sqlite, ORIGIN).await.0, StatusCode::NO_CONTENT);
    assert_eq!(put("edi", sqlite, ORIGIN).await.0, StatusCode::CONFLICT, "a database in use is not replaced");
    assert_eq!(s.get("edi", "/app/api/p/tell/database").await.0, StatusCode::OK);
    assert_eq!(s.get("vera", "/app/api/p/tell/database").await.0, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn plugins_and_the_assistant_are_off_until_the_server_turns_them_on() {
    let s = server();
    let ask = br#"{"question": "quante foto?", "language": "it"}"#.to_vec();
    assert_eq!(s.send("root", "GET", "/app/api/plugins", "", Vec::new(), "").await.0, StatusCode::NOT_FOUND);
    assert_eq!(s.post("root", "/app/api/p/tell/plugin").await.0, StatusCode::NOT_FOUND);
    assert_eq!(s.send("edi", "POST", "/app/api/p/tell/ask", "application/json", ask, ORIGIN).await.0, StatusCode::NOT_FOUND);
    let me = s.get("root", "/app/api/me").await.1;
    assert_eq!((me["plugins"].as_bool(), me["assistant"].as_bool()), (Some(false), Some(false)));
    // the steps cannot be used to reach them either
    assert_eq!(s.post("root", "/app/api/p/tell/run/plugin").await.0, StatusCode::NOT_FOUND);

    let s = server_with(true);
    let ask = br#"{"question": "quante foto?", "language": "it"}"#.to_vec();
    assert_eq!(s.get("edi", "/app/api/plugins").await.0, StatusCode::NOT_FOUND, "administrators only");
    assert_eq!(s.get("root", "/app/api/plugins").await.1[0]["name"], "demo");
    assert_eq!(s.post("edi", "/app/api/p/tell/plugin").await.0, StatusCode::NOT_FOUND);
    assert_eq!(s.send("vera", "POST", "/app/api/p/tell/ask", "application/json", ask.clone(), ORIGIN).await.0, StatusCode::FORBIDDEN);
    assert_eq!(s.send("edi", "POST", "/app/api/p/tell/ask", "application/json", ask, ORIGIN).await.0, StatusCode::ACCEPTED);
    assert_eq!(s.finished("tell").await["outcome"], "done");
    let run = br#"{"name": "demo", "args": ["list"]}"#.to_vec();
    assert_eq!(s.send("root", "POST", "/app/api/p/tell/plugin", "application/json", run, ORIGIN).await.0, StatusCode::ACCEPTED);
    assert_eq!(s.finished("tell").await["outcome"], "done");
}

#[tokio::test]
async fn importing_is_for_administrators_and_live_layers_take_a_token() {
    let s = server();
    assert_eq!(s.get("root", "/app/api/importable").await.0, StatusCode::NOT_FOUND, "no import folder");
    let s = server_with(true);
    assert_eq!(s.get("edi", "/app/api/importable").await.0, StatusCode::NOT_FOUND);
    assert_eq!(s.get("root", "/app/api/importable").await.1, serde_json::json!(["scavo.ppg"]));
    let body = br#"{"source": "scavo.ppg"}"#.to_vec();
    assert_eq!(s.send("edi", "POST", "/app/api/p/tell/import", "application/json", body.clone(), ORIGIN).await.0, StatusCode::NOT_FOUND);
    assert_eq!(s.send("root", "POST", "/app/api/p/tell/import", "application/json", body, ORIGIN).await.0, StatusCode::ACCEPTED);
    assert_eq!(s.finished("tell").await["outcome"], "done");
    // the layers, for QGIS on another machine: a personal token, or the session
    std::fs::write(s.dir.path().join("work/tell/layers.geojson"), "{}").unwrap();
    let id = s.store.verify("vera", PASSWORD).unwrap().id;
    let token = s.store.new_token(id).unwrap();
    let ask = |value: String| {
        let r = Request::get("/api/projects/tell/layers.geojson").header(header::AUTHORIZATION, value).body(Body::empty()).unwrap();
        s.router.clone().oneshot(r)
    };
    assert_eq!(ask(format!("Bearer {token}")).await.unwrap().status(), StatusCode::OK);
    assert_eq!(ask("Bearer guess".into()).await.unwrap().status(), StatusCode::UNAUTHORIZED);
    assert_eq!(s.get("vera", "/app/api/p/tell/layers.geojson").await.0, StatusCode::OK);
    assert_eq!(s.get("out", "/app/api/p/tell/layers.geojson").await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn plugin_forms_are_for_administrators_who_run_them() {
    let s = server_with(true);
    assert_eq!(s.get("edi", "/app/api/plugins/demo/form").await.0, StatusCode::NOT_FOUND);
    assert_eq!(s.get("root", "/app/api/plugins/demo/form").await.1["commands"][0]["name"], "list");
    assert_eq!(s.get("root", "/app/api/plugins/..%2Fx/form").await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn files_are_added_to_a_project_by_its_editors() {
    let s = server();
    let put = |who: &'static str, name: &str, body: &'static [u8]| {
        let path = format!("/app/api/p/tell/document/{name}");
        let s = &s;
        async move { s.send(who, "PUT", &path, "application/octet-stream", body.to_vec(), ORIGIN).await.0 }
    };
    assert_eq!(put("vera", "base.obs", b"x").await, StatusCode::FORBIDDEN);
    assert_eq!(put("edi", "..%2Fproject.ppg", b"x").await, StatusCode::NOT_FOUND);
    assert_eq!(put("edi", "base.obs", b"first").await, StatusCode::NO_CONTENT);
    assert_eq!(put("edi", "base.obs", b"second").await, StatusCode::CONFLICT);
    assert_eq!(std::fs::read(s.dir.path().join("work/tell/documents/base.obs")).unwrap(), b"first");
}

#[tokio::test]
async fn plugin_windows_are_for_administrators_and_hold_the_project_while_they_compute() {
    let off = server();
    assert_eq!(off.post("root", "/app/api/p/tell/desk").await.0, StatusCode::NOT_FOUND);
    assert_eq!(off.get("root", "/app/api/me").await.1["desk"], false);
    let s = server_with(true);
    let ask = |who: &'static str, op: &'static str, origin: &'static str| {
        let body = format!("{{\"op\":\"{op}\"}}").into_bytes();
        s.send(who, "POST", "/app/api/p/tell/desk", "application/json", body, origin)
    };
    for who in ["edi", "vera", "out"] {
        assert_eq!(ask(who, "show", ORIGIN).await.0, StatusCode::NOT_FOUND, "{who}");
    }
    assert_eq!(ask("root", "show", "https://evil.example").await.0, StatusCode::FORBIDDEN);
    assert_eq!(s.get("root", "/app/api/me").await.1["desk"], true);
    let (status, answer) = ask("root", "show", ORIGIN).await;
    assert_eq!((status, answer["got"]["op"].as_str()), (StatusCode::OK, Some("show")));
    // a plugin computing: the engine does not write the same project meanwhile
    assert_eq!(ask("root", "action", ORIGIN).await.0, StatusCode::OK);
    assert_eq!(s.post("edi", "/app/api/p/tell/run/align").await.0, StatusCode::CONFLICT);
    assert_eq!(ask("root", "show", ORIGIN).await.0, StatusCode::OK);
    // left computing and never looked at again: the server looks, and lets the project go
    assert_eq!(ask("root", "action", ORIGIN).await.0, StatusCode::OK);
    tokio::time::sleep(Duration::from_secs(12)).await;
    assert_eq!(s.post("edi", "/app/api/p/tell/run/align").await.0, StatusCode::ACCEPTED);
    s.finished("tell").await;
    // and the other way round
    assert_eq!(s.post("edi", "/app/api/p/tell/run/slow").await.0, StatusCode::ACCEPTED);
    assert_eq!(ask("root", "show", ORIGIN).await.0, StatusCode::CONFLICT);
    s.post("edi", "/app/api/p/tell/cancel").await;
}

#[tokio::test]
async fn a_page_that_goes_away_leaves_the_program_in_step() {
    let s = server_with(true);
    let ask = |body: &'static str| s.send("root", "POST", "/app/api/p/tell/desk", "application/json", body.as_bytes().to_vec(), ORIGIN);
    assert_eq!(ask(r#"{"op":"show"}"#).await.0, StatusCode::OK);
    // the request is given up while the program works on it
    assert!(tokio::time::timeout(Duration::from_millis(300), ask(r#"{"op":"action","wait":1}"#)).await.is_err());
    tokio::time::sleep(Duration::from_millis(1500)).await;
    // it was still computing when it answered: the project stays held, and the next answer is this request's
    assert_eq!(s.post("edi", "/app/api/p/tell/run/align").await.0, StatusCode::CONFLICT);
    let (_, answer) = ask(r#"{"op":"show"}"#).await;
    assert_eq!(answer["got"]["op"], "show");
    assert_eq!(s.post("edi", "/app/api/p/tell/run/align").await.0, StatusCode::ACCEPTED);
}

#[tokio::test]
async fn no_more_programs_than_room_and_the_busy_ones_stay() {
    let s = server_with(true);
    for slug in ["a", "b", "c", "d"] {
        s.store.create_project(slug, slug).unwrap();
    }
    let ask = |slug: &str, body: &str| {
        let (path, body) = (format!("/app/api/p/{slug}/desk"), body.as_bytes().to_vec());
        let s = &s;
        async move { s.send("root", "POST", &path, "application/json", body, ORIGIN).await.0 }
    };
    for slug in ["a", "b", "c"] {
        assert_eq!(ask(slug, r#"{"op":"action"}"#).await, StatusCode::OK);
    }
    assert_eq!(ask("d", r#"{"op":"show"}"#).await, StatusCode::CONFLICT);
    assert_eq!(ask("a", r#"{"op":"show"}"#).await, StatusCode::OK);
    assert_eq!(ask("d", r#"{"op":"show"}"#).await, StatusCode::OK);
}

#[tokio::test]
async fn documents_are_shown_in_the_page_shut_in_a_sandbox() {
    let s = server();
    let folder = s.dir.path().join("work/tell/documents");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("report_1.html"), "<script>alert(1)</script>").unwrap();
    std::fs::write(folder.join("contours_1.dxf"), "0").unwrap();
    std::fs::write(folder.join("report_1.pdf"), "%PDF-1.4").unwrap();
    let id = s.store.verify("vera", PASSWORD).unwrap().id;
    let cookie = format!("__Host-ppg_session={}", s.store.new_session(id).unwrap());
    let get = |name: &str| Request::builder().uri(format!("/app/api/p/tell/show/{name}")).header(header::HOST, "ppg.example").header(header::COOKIE, cookie.clone()).body(Body::empty()).unwrap();
    let shown = s.router.clone().oneshot(get("report_1.html")).await.unwrap();
    assert_eq!(shown.status(), StatusCode::OK);
    let policy = shown.headers()[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
    assert!(policy.starts_with("sandbox;") && policy.contains("default-src 'none'") && policy.contains("frame-ancestors 'self'") && !policy.contains("allow-"), "{policy}");
    assert!(shown.headers()[header::CONTENT_TYPE].to_str().unwrap().starts_with("text/html"));
    assert!(shown.headers().get(header::CONTENT_DISPOSITION).is_none());
    assert_eq!(s.router.clone().oneshot(get("contours_1.dxf")).await.unwrap().status(), StatusCode::NOT_FOUND);
    // a PDF: the browser's own reader does not start in a sandbox; its type is fixed, it is never a page
    let pdf = s.router.clone().oneshot(get("report_1.pdf")).await.unwrap();
    assert_eq!((pdf.status(), pdf.headers()[header::CONTENT_TYPE].to_str().unwrap()), (StatusCode::OK, "application/pdf"));
    assert_eq!(pdf.headers()[header::CONTENT_SECURITY_POLICY], "frame-ancestors 'self'");
    assert_eq!(pdf.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(s.get("out", "/app/api/p/tell/show/report_1.html").await.0, StatusCode::NOT_FOUND);
}
