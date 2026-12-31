use std::sync::Arc;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use ppg_server::setup::{routes, Settings, Wizard};
use ppg_server::store::Store;
use tower::ServiceExt;

async fn get(wizard: &Arc<Wizard>, uri: &str) -> (StatusCode, String) {
    let r = Request::builder().uri(uri).header(header::HOST, "127.0.0.1:8090").body(Body::empty()).unwrap();
    let response = routes(wizard.clone()).oneshot(r).await.unwrap();
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (status, String::from_utf8_lossy(&body).into())
}

async fn post(wizard: &Arc<Wizard>, fields: &str, origin: &str) -> (StatusCode, String) {
    let r = Request::builder().method("POST").uri("/setup").header(header::HOST, "127.0.0.1:8090").header(header::ORIGIN, origin)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded").body(Body::from(fields.to_string())).unwrap();
    let response = routes(wizard.clone()).oneshot(r).await.unwrap();
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (status, String::from_utf8_lossy(&body).into())
}

const HERE: &str = "http://127.0.0.1:8090";

#[tokio::test]
async fn the_page_is_for_who_has_the_code_and_speaks_three_languages() {
    let dir = tempfile::tempdir().unwrap();
    let (wizard, _) = Wizard::new(dir.path().into(), "c0de".into(), Arc::new(Store::memory().unwrap()));
    assert_eq!(get(&wizard, "/setup").await.0, StatusCode::NOT_FOUND);
    assert_eq!(get(&wizard, "/setup?t=wrong").await.0, StatusCode::NOT_FOUND);
    for (lang, word) in [("it", "Amministratore"), ("en", "Administrator"), ("ar", "المسؤول")] {
        let (status, page) = get(&wizard, &format!("/setup?t=c0de&lang={lang}")).await;
        assert_eq!(status, StatusCode::OK);
        assert!(page.contains(word) && page.contains(if lang == "ar" { "dir=\"rtl\"" } else { "dir=\"ltr\"" }), "{lang}");
    }
}

#[tokio::test]
async fn wrong_answers_are_said_and_nothing_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::memory().unwrap());
    let (wizard, _) = Wizard::new(dir.path().into(), "c0de".into(), store.clone());
    let base = "t=c0de&lang=en&name=ada&access=local&port=8090&ppg=here&python=/nowhere/python&plugins=none";
    for (more, word) in [("&password=short&again=short", "10 characters"), ("&password=longenough1&again=different12", "differ")] {
        let (status, page) = post(&wizard, &format!("{base}{more}"), HERE).await;
        assert!(status == StatusCode::OK && page.contains(word), "{page}");
    }
    let good = format!("{base}&password=longenough1&again=longenough1");
    assert_eq!(post(&wizard, &good, "http://evil.example").await.0, StatusCode::NOT_FOUND);
    assert_eq!(post(&wizard, &good.replace("t=c0de", "t=no"), HERE).await.0, StatusCode::NOT_FOUND);
    // a Python without PPG: said after trying, and no account is made
    assert_eq!(post(&wizard, &good, HERE).await.0, StatusCode::SEE_OTHER);
    for _ in 0..100 {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let (_, page) = get(&wizard, "/setup?t=c0de&lang=en").await;
        if page.contains("does not have PPG") {
            assert!(store.users().is_empty() && Settings::load(dir.path()).is_none());
            return;
        }
    }
    panic!("no answer");
}

#[test]
fn where_it_listens_and_what_to_type() {
    let mut s = Settings::default();
    assert_eq!((s.listen().to_string().as_str(), s.address().as_str()), ("127.0.0.1:8090", "http://127.0.0.1:8090"));
    s.access = "domain".into();
    s.domain = "surveys.example.org".into();
    s.port = 443;
    assert_eq!((s.listen().to_string().as_str(), s.address().as_str()), ("0.0.0.0:443", "https://surveys.example.org"));
    s.access = "proxy".into();
    s.port = 8090;
    assert!(s.listen().ip().is_loopback());
    let dir = tempfile::tempdir().unwrap();
    s.save(dir.path()).unwrap();
    assert_eq!(Settings::load(dir.path()), Some(s));
}

#[test]
fn starting_at_sign_in_says_where_the_program_and_the_data_are() {
    use ppg_server::autostart::{agent, line, unit};
    let plist = agent("/Applications/PPG Server.app/Contents/MacOS/ppg-server", "/home/a & b/data");
    assert!(plist.contains("<string>/Applications/PPG Server.app/Contents/MacOS/ppg-server</string>") && plist.contains("a &amp; b") && plist.contains("RunAtLoad"));
    let service = unit("/usr/bin/ppg-server", "/home/a/100%");
    assert!(service.contains("ExecStart=\"/usr/bin/ppg-server\" --data \"/home/a/100%%\" --no-browser serve-configured"), "{service}");
    assert_eq!(line(r"C:\ppg\ppg-server.exe", r"C:\data\"), r#""C:\ppg\ppg-server.exe" --data "C:\data" --no-browser serve-configured"#);
}
