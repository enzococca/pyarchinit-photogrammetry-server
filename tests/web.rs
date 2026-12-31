use std::io::{Cursor, Write};
use std::sync::Arc;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::response::Response;
use axum::Router;
use ppg_server::store::{Role, Store};
use ppg_server::web::{app, Config};
use tower::ServiceExt;

const PASSWORD: &str = "test password 1";

struct Server {
    router: Router,
    store: Arc<Store>,
    _dir: tempfile::TempDir,
}

fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::memory().unwrap());
    for (name, admin) in [("root", true), ("edi", false), ("vera", false), ("out", false)] {
        store.create_user(name, PASSWORD, admin).unwrap();
    }
    store.create_project("tell", "Tell <Sultan>").unwrap();
    store.set_member("tell", "edi", Some(Role::Editor)).unwrap();
    store.set_member("tell", "vera", Some(Role::Viewer)).unwrap();
    let router = app(store.clone(), Config { data: dir.path().into(), secure_cookies: true, python: "python3".into(), engine: None, plugin_commands: false, assistant: None, import_folder: None, desktop_panes: None, desktop_args: Vec::new() });
    Server { router, store, _dir: dir }
}

impl Server {
    fn cookie(&self, name: &str) -> String {
        let id = self.store.verify(name, PASSWORD).unwrap().id;
        format!("__Host-ppg_session={}", self.store.new_session(id).unwrap())
    }

    async fn send(&self, request: Request<Body>) -> Response {
        self.router.clone().oneshot(request).await.unwrap()
    }

    async fn get(&self, who: &str, path: &str) -> Response {
        let mut r = Request::get(path).header(header::HOST, "ppg.example");
        if !who.is_empty() {
            r = r.header(header::COOKIE, self.cookie(who));
        }
        self.send(r.body(Body::empty()).unwrap()).await
    }

    async fn post(&self, who: &str, path: &str, form: &str, origin: &str) -> Response {
        let mut r = Request::post(path)
            .header(header::HOST, "ppg.example")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        if !origin.is_empty() {
            r = r.header(header::ORIGIN, origin);
        }
        if !who.is_empty() {
            r = r.header(header::COOKIE, self.cookie(who));
        }
        self.send(r.body(Body::from(form.to_string())).unwrap()).await
    }

    async fn put_site(&self, token: &str, slug: &str, zip: Vec<u8>) -> StatusCode {
        let r = Request::put(format!("/api/projects/{slug}/site"))
            .header(header::HOST, "ppg.example")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::from(zip))
            .unwrap();
        self.send(r).await.status()
    }

    fn token(&self, name: &str) -> String {
        let id = self.store.verify(name, PASSWORD).unwrap().id;
        self.store.new_token(id).unwrap()
    }
}

const ORIGIN: &str = "https://ppg.example";

fn site() -> Vec<u8> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in [("index.html", "<p>map</p>"), ("site.json", "{}"), ("data/ortho.tif", "0123456789")] {
        z.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(data.as_bytes()).unwrap();
    }
    z.finish().unwrap().into_inner()
}

async fn text(r: Response) -> String {
    String::from_utf8_lossy(&axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap()).into_owned()
}

fn to(r: &Response) -> &str {
    r.headers()[header::LOCATION].to_str().unwrap()
}

#[tokio::test]
async fn login_gives_a_protected_cookie() {
    let s = server();
    let r = s.get("", "/projects").await;
    assert_eq!((r.status(), to(&r)), (StatusCode::SEE_OTHER, "/login"));
    let r = s.post("", "/login", "name=vera&password=test+password+1", ORIGIN).await;
    assert_eq!((r.status(), to(&r)), (StatusCode::SEE_OTHER, "/app/"));
    let cookie = r.headers()[header::SET_COOKIE].to_str().unwrap().to_string();
    for part in ["HttpOnly", "SameSite=Lax", "Secure", "Path=/"] {
        assert!(cookie.contains(part), "{cookie}");
    }
    let wrong = text(s.post("", "/login", "name=vera&password=nope", ORIGIN).await).await;
    let unknown = text(s.post("", "/login", "name=nobody&password=nope", ORIGIN).await).await;
    assert_eq!(wrong, unknown);
}

#[tokio::test]
async fn guessing_is_slowed() {
    let s = server();
    for _ in 0..5 {
        s.post("", "/login", "name=vera&password=nope", ORIGIN).await;
    }
    let r = s.post("", "/login", "name=vera&password=test+password+1", ORIGIN).await;
    assert_eq!(r.status(), StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn a_post_from_elsewhere_is_refused() {
    let s = server();
    for origin in ["", "null", "https://evil.example"] {
        let r = s.post("root", "/admin/users", "name=eve&password=test+password+1", origin).await;
        assert_eq!(r.status(), StatusCode::FORBIDDEN, "{origin}");
    }
    assert!(s.store.verify("eve", PASSWORD).is_none());
}

#[tokio::test]
async fn each_sees_only_their_projects_and_files() {
    let s = server();
    assert_eq!(s.put_site(&s.token("edi"), "tell", site()).await, StatusCode::NO_CONTENT);
    for who in ["root", "edi", "vera"] {
        assert!(text(s.get(who, "/projects").await).await.contains("Tell &lt;Sultan&gt;"));
        assert!(text(s.get(who, "/p/tell/site/").await).await.contains("map"));
        assert_eq!(s.get(who, "/p/tell").await.status(), StatusCode::OK);
    }
    assert!(!text(s.get("out", "/projects").await).await.contains("Sultan"));
    for path in ["/p/tell", "/p/tell/site/", "/p/tell/site/data/ortho.tif"] {
        assert_eq!(s.get("out", path).await.status(), StatusCode::NOT_FOUND, "{path}");
        assert_eq!(s.get("", path).await.status(), StatusCode::SEE_OTHER, "{path}");
    }
    for path in ["/p/tell/site/../../../ppg.db", "/p/tell/site/%2e%2e/%2e%2e/ppg.db"] {
        assert_ne!(s.get("vera", path).await.status(), StatusCode::OK, "{path}");
    }
}

#[tokio::test]
async fn files_are_served_in_pieces_and_confined_to_their_project() {
    let s = server();
    s.put_site(&s.token("edi"), "tell", site()).await;
    let r = s
        .send(
            Request::get("/p/tell/site/data/ortho.tif")
                .header(header::HOST, "ppg.example")
                .header(header::COOKIE, s.cookie("vera"))
                .header(header::RANGE, "bytes=2-4")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(r.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(text(r).await, "234");
    let r = s.get("vera", "/p/tell/site/").await;
    let csp = r.headers()[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
    for rule in [
        "connect-src https://ppg.example/p/tell/site/ data: blob:",
        "sandbox allow-scripts allow-same-origin allow-downloads;",
        "form-action 'none'",
        "frame-src 'none'",
    ] {
        assert!(csp.contains(rule), "{csp}");
    }
    assert!(!csp.contains("allow-popups") && !csp.contains("'self'"));
    let r = s.get("vera", "/p/tell/site").await;
    assert_eq!(to(&r), "/p/tell/site/");
}

#[tokio::test]
async fn only_editors_upload_and_invite_viewers() {
    let s = server();
    for (who, status) in [("vera", StatusCode::FORBIDDEN), ("out", StatusCode::NOT_FOUND)] {
        assert_eq!(s.put_site(&s.token(who), "tell", site()).await, status);
        let r = s.post(who, "/p/tell/members", "name=out&role=viewer", ORIGIN).await;
        assert_eq!(r.status(), status);
    }
    assert_eq!(s.put_site("guess", "tell", site()).await, StatusCode::UNAUTHORIZED);
    assert_eq!(s.put_site(&s.token("edi"), "tell", b"junk".to_vec()).await, StatusCode::BAD_REQUEST);
    let r = s.post("edi", "/p/tell/members", "name=out&role=viewer", ORIGIN).await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert_eq!(s.get("out", "/p/tell").await.status(), StatusCode::OK);
    // an editor adds and removes viewers: editors are the administrator's business
    for form in ["name=out&role=editor", "name=edi&role=remove", "name=edi&role=viewer"] {
        assert_eq!(s.post("edi", "/p/tell/members", form, ORIGIN).await.status(), StatusCode::FORBIDDEN, "{form}");
    }
    s.post("root", "/p/tell/members", "name=out&role=editor", ORIGIN).await;
    assert_eq!(s.put_site(&s.token("out"), "tell", site()).await, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn upload_from_the_page() {
    let s = server();
    let mut body = b"--B\r\nContent-Disposition: form-data; name=\"site\"; filename=\"s.zip\"\r\n\r\n".to_vec();
    body.extend(site());
    body.extend(b"\r\n--B--\r\n");
    let r = Request::post("/p/tell/upload")
        .header(header::HOST, "ppg.example")
        .header(header::ORIGIN, ORIGIN)
        .header(header::COOKIE, s.cookie("edi"))
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=B")
        .body(Body::from(body))
        .unwrap();
    assert_eq!(s.send(r).await.status(), StatusCode::SEE_OTHER);
    assert!(text(s.get("vera", "/p/tell/site/").await).await.contains("map"));
}

#[tokio::test]
async fn administration_is_for_administrators() {
    let s = server();
    for who in ["edi", "vera"] {
        assert_eq!(s.get(who, "/admin").await.status(), StatusCode::NOT_FOUND);
        let r = s.post(who, "/admin/users", "name=eve&password=test+password+1", ORIGIN).await;
        assert_eq!(r.status(), StatusCode::NOT_FOUND);
    }
    assert!(text(s.get("root", "/admin").await).await.contains("vera"));
    s.post("root", "/admin/users", "name=eve&password=test+password+1", ORIGIN).await;
    assert!(s.store.verify("eve", PASSWORD).is_some());
    s.post("root", "/admin/projects", "slug=wadi&title=Wadi", ORIGIN).await;
    assert!(s.store.project("wadi").is_some());
    s.post("root", "/admin/users/eve/password", "password=another+password", ORIGIN).await;
    assert!(s.store.verify("eve", "another password").is_some());
    s.post("root", "/admin/users/eve/delete", "", ORIGIN).await;
    assert!(s.store.verify("eve", "another password").is_none());
    s.put_site(&s.token("edi"), "tell", site()).await;
    s.post("root", "/admin/projects/tell/delete", "", ORIGIN).await;
    assert_eq!(s.get("root", "/p/tell/site/").await.status(), StatusCode::NOT_FOUND);
    s.store.create_project("tell", "Again").unwrap();
    assert_eq!(s.get("root", "/p/tell/site/").await.status(), StatusCode::NOT_FOUND, "the old files are gone");
    let r = s.post("root", "/admin/users/root/delete", "", ORIGIN).await;
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn account_and_logout() {
    let s = server();
    let cookie = s.cookie("vera");
    let token = text(s.post("vera", "/account/token", "", ORIGIN).await).await;
    assert!(token.contains("<code>"));
    let r = s.post("vera", "/account/password", "old=wrong&password=brand+new+password", ORIGIN).await;
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    s.post("vera", "/account/password", "old=test+password+1&password=brand+new+password", ORIGIN).await;
    assert!(s.store.verify("vera", "brand new password").is_some());
    let old = Request::get("/projects").header(header::COOKIE, &cookie).body(Body::empty()).unwrap();
    assert_eq!(s.send(old).await.status(), StatusCode::SEE_OTHER);
}

#[tokio::test]
async fn a_site_cannot_register_a_service_worker() {
    let s = server();
    s.put_site(&s.token("edi"), "tell", site()).await;
    let r = Request::get("/p/tell/site/index.html")
        .header(header::HOST, "ppg.example")
        .header(header::COOKIE, s.cookie("vera"))
        .header("service-worker", "script")
        .body(Body::empty())
        .unwrap();
    assert_eq!(s.send(r).await.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_folder_redirect_stays_in_its_project() {
    let s = server();
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for name in ["index.html", "site.json", "p/other/site/index.html", "/x"] {
        if !name.starts_with('/') {
            z.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        }
    }
    z.add_directory("evil.example", zip::write::SimpleFileOptions::default()).unwrap();
    let zip = z.finish().unwrap().into_inner();
    assert_eq!(s.put_site(&s.token("edi"), "tell", zip).await, StatusCode::NO_CONTENT);
    for path in ["p/other/site", "/evil.example"] {
        let r = s.get("vera", &format!("/p/tell/site/{path}")).await;
        assert_eq!(to(&r), format!("/p/tell/site/{path}/"));
    }
}

#[tokio::test]
async fn an_upload_does_not_outlive_the_permission() {
    for delete_project in [false, true] {
        let s = server();
        let token = s.token("edi");
        let (send, body) = tokio::sync::mpsc::channel::<Vec<u8>>(1);
        let request = Request::put("/api/projects/tell/site")
            .header(header::HOST, "ppg.example")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::from_stream(Chunks(body)))
            .unwrap();
        let router = s.router.clone();
        let upload = tokio::spawn(async move { router.oneshot(request).await.unwrap().status() });
        let zip = site();
        send.send(zip[..10].to_vec()).await.unwrap();
        send.send(zip[10..20].to_vec()).await.unwrap(); // taken: the role has been checked
        if delete_project {
            s.post("root", "/admin/projects/tell/delete", "", ORIGIN).await;
        } else {
            s.store.set_member("tell", "edi", None).unwrap();
        }
        send.send(zip[20..].to_vec()).await.unwrap();
        drop(send);
        assert_eq!(upload.await.unwrap(), StatusCode::NOT_FOUND);
        assert!(!s._dir.path().join("sites/tell").exists());
    }
}

struct Chunks(tokio::sync::mpsc::Receiver<Vec<u8>>);

impl futures_core::Stream for Chunks {
    type Item = Result<Vec<u8>, std::io::Error>;
    fn poll_next(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<Option<Self::Item>> {
        self.0.poll_recv(cx).map(|c| c.map(Ok))
    }
}

#[tokio::test]
async fn guessing_from_elsewhere_does_not_lock_the_user_out() {
    let s = server();
    let attempt = |from: &str, password: &str| {
        Request::post("/login")
            .header(header::HOST, "ppg.example")
            .header(header::ORIGIN, ORIGIN)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header("x-forwarded-for", from)
            .body(Body::from(format!("name=root&password={password}")))
            .unwrap()
    };
    for _ in 0..6 {
        s.send(attempt("203.0.113.9", "nope")).await;
    }
    assert_eq!(s.send(attempt("203.0.113.9", "nope")).await.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(s.send(attempt("198.51.100.2", "test+password+1")).await.status(), StatusCode::SEE_OTHER);
}
