//! What the browser application asks: under `/app/api`, with the session cookie and, to write, our Origin.
use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Multipart, Path, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;
use tower::ServiceExt;
use tower_http::services::ServeFile;

use crate::desk::Refusal;
use crate::store::{Role, User};
use crate::web::App;

const PHOTOS: [&str; 6] = ["jpg", "jpeg", "png", "tif", "tiff", "dng"];
const MAX_PHOTOS: u64 = 20 << 30;
const MAX_DATABASE: usize = 500 << 20;
const MAX_DOCUMENT: usize = 2 << 30;
/// Of a project's documents together: uploads must not fill the disk of every project.
const MAX_DOCUMENTS: u64 = 20 << 30;
const DATABASE: &str = "pyarchinit/pyarchinit_DB_folder/project.sqlite";

type Shared = State<Arc<App>>;
type Answer<T> = Result<T, StatusCode>;

pub(crate) fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/app/api/me", get(me))
        .route("/app/api/projects", get(projects))
        .route("/app/api/commands", get(commands))
        .route("/app/api/p/{slug}", get(project))
        .route("/app/api/p/{slug}/job", get(job))
        .route("/app/api/p/{slug}/photos", post(photos).layer(DefaultBodyLimit::disable()))
        .route("/app/api/p/{slug}/run/{command}", post(run))
        .route("/app/api/p/{slug}/cancel", post(cancel))
        .route("/app/api/p/{slug}/download/{product}", get(download))
        .route("/app/api/p/{slug}/photo/{key}", get(photo))
        .route("/app/api/p/{slug}/thumb/{name}", get(thumb))
        .route("/app/api/p/{slug}/plan.png", get(plan))
        .route("/app/api/p/{slug}/show/{name}", get(show))
        .route("/app/api/p/{slug}/document/{name}", get(document).put(put_document).layer(DefaultBodyLimit::disable()))
        .route("/app/api/importable", get(importable))
        .route("/app/api/p/{slug}/import", post(import))
        .route("/app/api/p/{slug}/layers.geojson", get(layers))
        .route("/api/projects/{slug}/layers.geojson", get(token_layers))
        .route("/app/api/plugins", get(plugins))
        .route("/app/api/plugins/{name}/form", get(plugin_form))
        .route("/app/api/p/{slug}/plugin", post(plugin))
        .route("/app/api/p/{slug}/ask", post(ask))
        .route("/app/api/p/{slug}/desk", post(desk))
        .route("/app/api/p/{slug}/database", get(database).put(put_database).layer(DefaultBodyLimit::disable()))
        .route("/app/view/{slug}/", get(crate::web::view_file))
        .route("/app/view/{slug}/{*path}", get(crate::web::view_file))
}

fn user(app: &App, headers: &HeaderMap) -> Answer<User> {
    app.session_id(headers).and_then(|id| app.store.session(id)).ok_or(StatusCode::UNAUTHORIZED)
}

fn member(app: &App, headers: &HeaderMap, slug: &str) -> Answer<Role> {
    let user = user(app, headers)?;
    app.store.role(&user, slug).ok_or(StatusCode::NOT_FOUND)
}

fn editor(app: &App, headers: &HeaderMap, slug: &str) -> Answer<()> {
    match member(app, headers, slug)? {
        Role::Editor => Ok(()),
        Role::Viewer => Err(StatusCode::FORBIDDEN),
    }
}

fn name_of(role: Role) -> &'static str {
    match role {
        Role::Editor => "editor",
        Role::Viewer => "viewer",
    }
}

fn file(app: &App, slug: &str) -> PathBuf {
    app.work_dir(slug).join("project.ppg")
}

async fn me(State(app): Shared, headers: HeaderMap) -> Answer<Json<Value>> {
    let user = user(&app, &headers)?;
    Ok(Json(json!({
        "name": user.name,
        "admin": user.admin,
        "plugins": user.admin && app.config.plugin_commands,
        "assistant": app.config.assistant.is_some(),
        "import": user.admin && app.config.import_folder.is_some(),
        "desk": user.admin && app.desks.is_some(),
        "console": user.admin && app.desks.is_some() && app.config.desktop_args.iter().any(|a| a == "--console"),
        "desk_assistant": user.admin && app.desks.is_some() && app.config.desktop_args.iter().any(|a| a == "--assistant"),
    })))
}

async fn projects(State(app): Shared, headers: HeaderMap) -> Answer<Json<Value>> {
    let user = user(&app, &headers)?;
    let list: Vec<Value> = app
        .store
        .projects_for(&user)
        .into_iter()
        .filter_map(|p| app.store.role(&user, &p.slug).map(|r| json!({"slug": p.slug, "title": p.title, "role": name_of(r)})))
        .collect();
    Ok(Json(json!(list)))
}

async fn commands(State(app): Shared, headers: HeaderMap) -> Answer<Json<Value>> {
    user(&app, &headers)?;
    app.jobs.schema().await.map(Json).ok_or(StatusCode::SERVICE_UNAVAILABLE)
}

async fn project(State(app): Shared, Path(slug): Path<String>, headers: HeaderMap) -> Answer<Json<Value>> {
    let role = member(&app, &headers, &slug)?;
    let title = app.store.project(&slug).ok_or(StatusCode::NOT_FOUND)?.title;
    let status = app.jobs.status(&slug, file(&app, &slug)).await.ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    Ok(Json(json!({
        "title": title,
        "role": name_of(role),
        "status": status,
        "job": app.jobs.summary(&slug),
        // when the views were written (0: none yet): a new number makes the browser load them again
        "view": std::fs::metadata(app.view_dir(&slug).join("index.html"))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis() as u64),
    })))
}

async fn job(State(app): Shared, Path(slug): Path<String>, headers: HeaderMap) -> Answer<Json<Value>> {
    member(&app, &headers, &slug)?;
    Ok(Json(app.jobs.summary(&slug)))
}

async fn run(State(app): Shared, Path((slug, command)): Path<(String, String)>, headers: HeaderMap, Json(params): Json<Value>) -> Answer<StatusCode> {
    editor(&app, &headers, &slug)?;
    let schema = app.jobs.schema().await.ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let known = schema.as_array().is_some_and(|all| all.iter().any(|c| c["id"] == command.as_str()));
    if !known {
        return Err(StatusCode::NOT_FOUND);
    }
    std::fs::create_dir_all(app.work_dir(&slug)).map_err(|_| StatusCode::INSUFFICIENT_STORAGE)?;
    let args = vec![
        "run".into(),
        file(&app, &slug).into(),
        command.clone().into(),
        "--site".into(),
        app.view_dir(&slug).into(),
        "--title".into(),
        app.store.project(&slug).ok_or(StatusCode::NOT_FOUND)?.title.into(),
    ];
    let _files = app.sites.lock().await;
    editor(&app, &headers, &slug)?;
    if app.jobs.start(&slug, &command, args, params.to_string()) {
        Ok(StatusCode::ACCEPTED)
    } else {
        Err(StatusCode::CONFLICT)
    }
}

async fn cancel(State(app): Shared, Path(slug): Path<String>, headers: HeaderMap) -> Answer<StatusCode> {
    editor(&app, &headers, &slug)?;
    app.jobs.cancel(&slug);
    Ok(StatusCode::ACCEPTED)
}

/// The name a photo gets on the server: its own without folders, when it is a picture's.
fn photo_name(given: &str) -> Option<String> {
    let name = given.rsplit(['/', '\\']).next()?;
    let (stem, extension) = name.rsplit_once('.')?;
    let fine = !stem.is_empty()
        && !name.starts_with('.')
        && name.len() <= 200
        && name.chars().all(|c| c.is_alphanumeric() || " ._-()".contains(c))
        && PHOTOS.contains(&extension.to_ascii_lowercase().as_str());
    fine.then(|| name.to_string())
}

/// The upload under its name. A photo already there is what the project was computed from and is never replaced:
/// the same content is not kept twice, another one (the camera numbering again) gets a name of its own.
fn keep(mut part: tempfile::NamedTempFile, folder: &std::path::Path, name: &str) -> std::io::Result<()> {
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, "jpg"));
    for k in 1..10_000 {
        let target = folder.join(if k == 1 { name.to_string() } else { format!("{stem} ({k}).{extension}") });
        match part.persist_noclobber(&target) {
            Ok(_) => return Ok(()),
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => {
                part = e.file;
                if same(part.path(), &target)? {
                    return Ok(());
                }
            }
            Err(e) => return Err(e.error),
        }
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}

fn same(a: &std::path::Path, b: &std::path::Path) -> std::io::Result<bool> {
    use std::io::Read;
    if std::fs::metadata(a)?.len() != std::fs::metadata(b)?.len() {
        return Ok(false);
    }
    let (mut a, mut b) = (std::fs::File::open(a)?, std::fs::File::open(b)?);
    let (mut x, mut y) = ([0u8; 1 << 16], [0u8; 1 << 16]);
    loop {
        let n = a.read(&mut x)?;
        if n == 0 {
            return Ok(true);
        }
        b.read_exact(&mut y[..n])?;
        if x[..n] != y[..n] {
            return Ok(false);
        }
    }
}

async fn photos(State(app): Shared, Path(slug): Path<String>, headers: HeaderMap, mut form: Multipart) -> Answer<StatusCode> {
    editor(&app, &headers, &slug)?;
    if app.jobs.busy(&slug) {
        return Err(StatusCode::CONFLICT);
    }
    let folder = app.work_dir(&slug).join("photos");
    let full = |_| StatusCode::INSUFFICIENT_STORAGE;
    std::fs::create_dir_all(&folder).map_err(full)?;
    let mut size = 0u64;
    let mut recognised = 0;
    while let Some(mut field) = form.next_field().await.map_err(|_| StatusCode::BAD_REQUEST)? {
        let Some(name) = field.file_name().and_then(photo_name) else { continue };
        // a file of its own for each upload: two at once must not write into each other
        let part = tempfile::Builder::new().prefix(".part-").tempfile_in(&folder).map_err(full)?;
        let mut out = tokio::fs::File::from_std(part.reopen().map_err(full)?);
        while let Some(chunk) = field.chunk().await.map_err(|_| StatusCode::BAD_REQUEST)? {
            size += chunk.len() as u64;
            if size > MAX_PHOTOS {
                return Err(StatusCode::PAYLOAD_TOO_LARGE);
            }
            out.write_all(&chunk).await.map_err(full)?;
        }
        out.flush().await.map_err(full)?;
        keep(part, &folder, &name).map_err(full)?;
        recognised += 1;
    }
    // photos already here are read too: an earlier upload may have stopped before the engine read them
    if recognised == 0 {
        return Err(StatusCode::BAD_REQUEST);
    }
    let _files = app.sites.lock().await;
    editor(&app, &headers, &slug)?;
    let args = vec!["add".into(), file(&app, &slug).into(), folder.into()];
    if app.jobs.start(&slug, "add", args, String::new()) {
        Ok(StatusCode::ACCEPTED)
    } else {
        Err(StatusCode::CONFLICT)
    }
}

async fn download(State(app): Shared, Path((slug, product)): Path<(String, String)>, headers: HeaderMap, request: Request) -> Answer<Response> {
    editor(&app, &headers, &slug)?;
    let status = app.jobs.status(&slug, file(&app, &slug)).await.ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let relative = status["files"][&product].as_str().ok_or(StatusCode::NOT_FOUND)?;
    let root = app.work_dir(&slug).canonicalize().map_err(|_| StatusCode::NOT_FOUND)?;
    let path = root.join(relative).canonicalize().map_err(|_| StatusCode::NOT_FOUND)?;
    if !path.starts_with(&root) {
        return Err(StatusCode::NOT_FOUND);
    }
    let name: String = path
        .file_name()
        .map(|n| n.to_string_lossy().chars().filter(|c| c.is_ascii_alphanumeric() || "._-".contains(*c)).collect())
        .unwrap_or_default();
    let mut inner = Request::builder().method(request.method());
    if let Some(range) = request.headers().get(header::RANGE) {
        inner = inner.header(header::RANGE, range);
    }
    let inner = inner.body(Body::empty()).map_err(|_| StatusCode::BAD_REQUEST)?;
    let mut response = ServeFile::new(path).oneshot(inner).await.into_response();
    if let Ok(value) = format!("attachment; filename=\"{name}\"").parse() {
        response.headers_mut().insert(header::CONTENT_DISPOSITION, value);
    }
    Ok(response)
}

async fn send(path: PathBuf) -> Answer<Response> {
    let inner = Request::new(Body::empty());
    let response = ServeFile::new(path).oneshot(inner).await.into_response();
    if response.status().is_success() {
        Ok(([(header::CACHE_CONTROL, "private, no-cache")], response).into_response())
    } else {
        Err(StatusCode::NOT_FOUND)
    }
}

async fn photo(State(app): Shared, Path((slug, key)): Path<(String, u64)>, headers: HeaderMap) -> Answer<Response> {
    member(&app, &headers, &slug)?;
    let status = app.jobs.status(&slug, file(&app, &slug)).await.ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let name = status["cameras"]
        .as_array()
        .and_then(|all| all.iter().find(|c| c["key"] == key))
        .and_then(|c| c["file"].as_str())
        // the engine's names are the uploaded ones: still, nothing but a photo's name is opened
        .and_then(photo_name)
        .ok_or(StatusCode::NOT_FOUND)?;
    send(app.work_dir(&slug).join("photos").join(name)).await
}

/// A file the engine made, by its own name: never a path.
fn plain(name: &str) -> Answer<&str> {
    let fine = !name.starts_with('.') && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    fine.then_some(name).ok_or(StatusCode::NOT_FOUND)
}

/// Sent to be saved, never shown as a page of ours.
fn attachment(mut response: Response, name: &str) -> Response {
    if let Ok(value) = format!("attachment; filename=\"{name}\"").parse() {
        response.headers_mut().insert(header::CONTENT_DISPOSITION, value);
    }
    response.headers_mut().insert(header::CONTENT_SECURITY_POLICY, header::HeaderValue::from_static("sandbox; default-src 'none'"));
    response
}

async fn thumb(State(app): Shared, Path((slug, name)): Path<(String, String)>, headers: HeaderMap) -> Answer<Response> {
    member(&app, &headers, &slug)?;
    send(app.work_dir(&slug).join("thumbs").join(plain(&name)?)).await
}

async fn plan(State(app): Shared, Path(slug): Path<String>, headers: HeaderMap) -> Answer<Response> {
    member(&app, &headers, &slug)?;
    let response = send(app.work_dir(&slug).join("plan.png")).await?;
    // it changes with every new orthomosaic: the address carries the version, the answer is not kept
    Ok(([(header::CACHE_CONTROL, "no-store")], response).into_response())
}

async fn document(State(app): Shared, Path((slug, name)): Path<(String, String)>, headers: HeaderMap) -> Answer<Response> {
    member(&app, &headers, &slug)?;
    let name = plain(&name)?;
    let response = send(app.work_dir(&slug).join("documents").join(name)).await?;
    Ok(attachment(response, name))
}

/// A document the browser can show, in the page: shut in a sandbox (a report holds the project's texts, an
/// added file anything), no script, nothing fetched.
async fn show(State(app): Shared, Path((slug, name)): Path<(String, String)>, headers: HeaderMap) -> Answer<Response> {
    member(&app, &headers, &slug)?;
    let name = plain(&name)?;
    let kind = match name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).as_deref() {
        Some("svg") => "image/svg+xml",
        Some("html") => "text/html; charset=utf-8",
        Some("txt" | "csv" | "json" | "geojson") => "text/plain; charset=utf-8",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("pdf") => "application/pdf",
        _ => return Err(StatusCode::NOT_FOUND),
    };
    let mut response = send(app.work_dir(&slug).join("documents").join(name)).await?;
    let made = response.headers_mut();
    made.insert(header::CONTENT_TYPE, header::HeaderValue::from_static(kind));
    // the browser's PDF reader does not start in a sandbox: the fixed type and nosniff keep it a PDF
    let policy = if kind == "application/pdf" { "frame-ancestors 'self'" } else { "sandbox; default-src 'none'; style-src 'unsafe-inline'; img-src data:; frame-ancestors 'self'" };
    made.insert(header::CONTENT_SECURITY_POLICY, header::HeaderValue::from_static(policy));
    Ok(response)
}

async fn database(State(app): Shared, Path(slug): Path<String>, headers: HeaderMap) -> Answer<Response> {
    editor(&app, &headers, &slug)?;
    if app.jobs.busy(&slug) {
        return Err(StatusCode::CONFLICT); // it may be half written
    }
    let response = send(app.work_dir(&slug).join(DATABASE)).await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], attachment(response, "pyarchinit.sqlite")).into_response())
}

/// An existing PyArchInit SQLite database for a project that has none. Who may is checked before the body is
/// read, which goes to a file; the engine then copies its rows into a database of ours.
async fn put_database(State(app): Shared, Path(slug): Path<String>, headers: HeaderMap, request: Request) -> Answer<StatusCode> {
    editor(&app, &headers, &slug)?;
    let full = |_| StatusCode::INSUFFICIENT_STORAGE;
    let folder = app.work_dir(&slug);
    std::fs::create_dir_all(&folder).map_err(full)?;
    let part = tempfile::Builder::new().prefix(".database-").tempfile_in(&folder).map_err(full)?;
    let mut out = tokio::fs::File::from_std(part.reopen().map_err(full)?);
    let mut body = request.into_body().into_data_stream();
    let mut size = 0usize;
    while let Some(chunk) = std::future::poll_fn(|cx| futures_core::Stream::poll_next(std::pin::Pin::new(&mut body), cx)).await {
        let chunk = chunk.map_err(|_| StatusCode::BAD_REQUEST)?;
        size += chunk.len();
        if size > MAX_DATABASE {
            return Err(StatusCode::PAYLOAD_TOO_LARGE);
        }
        out.write_all(&chunk).await.map_err(full)?;
    }
    out.flush().await.map_err(full)?;
    let mut magic = [0u8; 16];
    std::io::Read::read_exact(&mut part.reopen().map_err(full)?, &mut magic).map_err(|_| StatusCode::BAD_REQUEST)?;
    if &magic != b"SQLite format 3\0" {
        return Err(StatusCode::BAD_REQUEST);
    }
    let _files = app.sites.lock().await;
    editor(&app, &headers, &slug)?;
    if folder.join(DATABASE).exists() || app.jobs.busy(&slug) {
        return Err(StatusCode::CONFLICT);
    }
    let imported = app.jobs.import_database(file(&app, &slug), part.path().to_path_buf()).await;
    app.jobs.changed(&slug);
    imported.then_some(StatusCode::NO_CONTENT).ok_or(StatusCode::BAD_REQUEST)
}

/// Off unless the server was started with it, and for administrators: to the others it does not exist.
fn plugin_user(app: &App, headers: &HeaderMap) -> Answer<()> {
    let user = user(app, headers)?;
    (user.admin && app.config.plugin_commands).then_some(()).ok_or(StatusCode::NOT_FOUND)
}

/// One thing done on a plugin's window of the desktop program, and what it shows then.
async fn desk(State(app): Shared, Path(slug): Path<String>, headers: HeaderMap, Json(request): Json<Value>) -> Answer<Json<Value>> {
    let desks = app.desks.clone().filter(|_| user(&app, &headers).is_ok_and(|u| u.admin)).ok_or(StatusCode::NOT_FOUND)?;
    app.store.project(&slug).ok_or(StatusCode::NOT_FOUND)?;
    std::fs::create_dir_all(app.work_dir(&slug)).map_err(|_| StatusCode::INSUFFICIENT_STORAGE)?;
    // a task of its own: a page reloaded or closed must not leave the program half way through a request
    let project = file(&app, &slug);
    let asked = tokio::spawn(async move { desks.ask(&slug, project, &request).await });
    match asked.await {
        Ok(Ok(answer)) => Ok(Json(answer)),
        Ok(Err(Refusal::Running | Refusal::Full)) => Err(StatusCode::CONFLICT),
        _ => Err(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn plugins(State(app): Shared, headers: HeaderMap) -> Answer<Json<Value>> {
    plugin_user(&app, &headers)?;
    app.jobs.plugins().await.map(Json).ok_or(StatusCode::SERVICE_UNAVAILABLE)
}

async fn start_outside(app: &App, slug: &str, name: &str, mut args: Vec<std::ffi::OsString>, input: Value) -> Answer<StatusCode> {
    std::fs::create_dir_all(app.work_dir(slug)).map_err(|_| StatusCode::INSUFFICIENT_STORAGE)?;
    args.insert(1, file(app, slug).into());
    let _files = app.sites.lock().await;
    app.store.project(slug).ok_or(StatusCode::NOT_FOUND)?;
    if app.jobs.start(slug, name, args, input.to_string()) {
        Ok(StatusCode::ACCEPTED)
    } else {
        Err(StatusCode::CONFLICT)
    }
}

async fn plugin(State(app): Shared, Path(slug): Path<String>, headers: HeaderMap, Json(params): Json<Value>) -> Answer<StatusCode> {
    plugin_user(&app, &headers)?;
    member(&app, &headers, &slug)?;
    start_outside(&app, &slug, "plugin", vec!["plugin".into()], params).await
}

async fn ask(State(app): Shared, Path(slug): Path<String>, headers: HeaderMap, Json(params): Json<Value>) -> Answer<StatusCode> {
    let kind = app.config.assistant.clone().ok_or(StatusCode::NOT_FOUND)?;
    editor(&app, &headers, &slug)?;
    start_outside(&app, &slug, "ask", vec!["ask".into(), kind.into()], params).await
}

/// The folder to import from, for administrators of a server that has one; to the others it does not exist.
fn importer(app: &App, headers: &HeaderMap) -> Answer<PathBuf> {
    let user = user(app, headers)?;
    app.config.import_folder.clone().filter(|_| user.admin).ok_or(StatusCode::NOT_FOUND)
}

async fn importable(State(app): Shared, headers: HeaderMap) -> Answer<Json<Value>> {
    let folder = importer(&app, &headers)?;
    app.jobs.importable(folder).await.map(Json).ok_or(StatusCode::SERVICE_UNAVAILABLE)
}

async fn import(State(app): Shared, Path(slug): Path<String>, headers: HeaderMap, Json(params): Json<Value>) -> Answer<StatusCode> {
    let folder = importer(&app, &headers)?;
    member(&app, &headers, &slug)?;
    std::fs::create_dir_all(app.work_dir(&slug)).map_err(|_| StatusCode::INSUFFICIENT_STORAGE)?;
    let args = vec![
        "run".into(),
        file(&app, &slug).into(),
        "import_project".into(),
        "--site".into(),
        app.view_dir(&slug).into(),
        "--title".into(),
        app.store.project(&slug).ok_or(StatusCode::NOT_FOUND)?.title.into(),
        "--from".into(),
        folder.into(),
    ];
    let _files = app.sites.lock().await;
    app.store.project(&slug).ok_or(StatusCode::NOT_FOUND)?;
    if app.jobs.start(&slug, "import_project", args, params.to_string()) {
        Ok(StatusCode::ACCEPTED)
    } else {
        Err(StatusCode::CONFLICT)
    }
}

/// The units drawn, as GeoJSON rewritten after every change.
async fn send_layers(app: &App, slug: &str) -> Answer<Response> {
    let response = send(app.work_dir(slug).join("layers.geojson")).await?;
    Ok(([(header::CACHE_CONTROL, "no-store"), (header::CONTENT_TYPE, "application/geo+json")], response).into_response())
}

async fn layers(State(app): Shared, Path(slug): Path<String>, headers: HeaderMap) -> Answer<Response> {
    member(&app, &headers, &slug)?;
    send_layers(&app, &slug).await
}

/// For QGIS or RustGIS on another machine: the personal token of *My account* instead of the session.
async fn token_layers(State(app): Shared, Path(slug): Path<String>, headers: HeaderMap) -> Answer<Response> {
    let token = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).unwrap_or("");
    let user = app.store.by_token(token).ok_or(StatusCode::UNAUTHORIZED)?;
    app.store.role(&user, &slug).ok_or(StatusCode::NOT_FOUND)?;
    send_layers(&app, &slug).await
}

async fn plugin_form(State(app): Shared, Path(name): Path<String>, headers: HeaderMap) -> Answer<Json<Value>> {
    plugin_user(&app, &headers)?;
    let fine = !name.is_empty() && !name.starts_with('.') && name.chars().all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c));
    if !fine {
        return Err(StatusCode::NOT_FOUND);
    }
    app.jobs.plugin_form(&name).await.map(Json).ok_or(StatusCode::NOT_FOUND)
}

/// A file for the project (positions, a raster, a list): into its documents, never over one already there.
async fn put_document(State(app): Shared, Path((slug, name)): Path<(String, String)>, headers: HeaderMap, request: Request) -> Answer<StatusCode> {
    editor(&app, &headers, &slug)?;
    let name = plain(&name)?.to_string();
    let full = |_| StatusCode::INSUFFICIENT_STORAGE;
    let folder = app.work_dir(&slug).join("documents");
    std::fs::create_dir_all(&folder).map_err(full)?;
    let held: u64 = std::fs::read_dir(&folder).map_err(full)?.filter_map(|e| e.ok()?.metadata().ok()).map(|m| m.len()).sum();
    let room = MAX_DOCUMENTS.checked_sub(held).ok_or(StatusCode::PAYLOAD_TOO_LARGE)?;
    let part = receive(&folder, request, MAX_DOCUMENT.min(room as usize)).await?;
    let _files = app.sites.lock().await;
    editor(&app, &headers, &slug)?;
    part.persist_noclobber(folder.join(name)).map_err(|_| StatusCode::CONFLICT)?;
    app.jobs.changed(&slug);
    Ok(StatusCode::NO_CONTENT)
}

/// The body of an upload in a temporary file of `folder`, no larger than `limit`.
async fn receive(folder: &std::path::Path, request: Request, limit: usize) -> Answer<tempfile::NamedTempFile> {
    let full = |_| StatusCode::INSUFFICIENT_STORAGE;
    let part = tempfile::Builder::new().prefix(".upload-").tempfile_in(folder).map_err(full)?;
    let mut out = tokio::fs::File::from_std(part.reopen().map_err(full)?);
    let mut body = request.into_body().into_data_stream();
    let mut size = 0usize;
    while let Some(chunk) = std::future::poll_fn(|cx| futures_core::Stream::poll_next(std::pin::Pin::new(&mut body), cx)).await {
        let chunk = chunk.map_err(|_| StatusCode::BAD_REQUEST)?;
        size += chunk.len();
        if size > limit {
            return Err(StatusCode::PAYLOAD_TOO_LARGE);
        }
        out.write_all(&chunk).await.map_err(full)?;
    }
    out.flush().await.map_err(full)?;
    Ok(part)
}
