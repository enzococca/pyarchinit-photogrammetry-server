//! The pages, the project files and the upload API.
use std::collections::HashMap;
use std::io::{Seek, Write};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Extension, Form, Multipart, Path, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{any, get, post, put};
use axum::Router;
use tower::ServiceExt;
use tower_http::services::ServeDir;

use crate::desk::Desks;
use crate::jobs::Jobs;
use crate::look::{PLAN, STYLE};
use crate::store::{valid_name, Role, Store, User};
use crate::zipsite::{self, LIMITS};

/// Of an uploaded zip.
const MAX_UPLOAD: u64 = 8 << 30;
const TRIES: u32 = 5;
const PAUSE: Duration = Duration::from_secs(60);
/// Passwords checked at once: each takes some 20 MB and a core.
const HASHING: usize = 3;

pub struct Config {
    pub data: PathBuf,
    /// Behind https: the cookie is Secure and the addresses start with https.
    pub secure_cookies: bool,
    /// The Python that has pyarchinit-photogrammetry.
    pub python: String,
    /// An engine script instead of the one the server carries.
    pub engine: Option<PathBuf>,
    /// Administrators may run the plugins' commands (their arguments name files of this machine).
    pub plugin_commands: bool,
    /// The assistant's provider (``claude``, ``openai``, ``local``); None: no assistant.
    pub assistant: Option<String>,
    /// The folder of this machine whose projects administrators may import; None: no import.
    pub import_folder: Option<PathBuf>,
    /// The plugin folder for the desktop windows in the browser; None: no such windows.
    pub desktop_panes: Option<PathBuf>,
    /// With those windows, panes of the program itself: `--console`, `--assistant`.
    pub desktop_args: Vec<String>,
}

pub(crate) struct App {
    pub(crate) store: Arc<Store>,
    pub(crate) config: Config,
    pub(crate) jobs: Arc<Jobs>,
    pub(crate) desks: Option<Arc<Desks>>,
    failures: Mutex<HashMap<String, (u32, Instant)>>,
    hashing: tokio::sync::Semaphore,
    /// Held while a project's files are put in place or removed.
    pub(crate) sites: tokio::sync::Mutex<()>,
}

type Shared = State<Arc<App>>;

pub fn app(store: Arc<Store>, config: Config) -> Router {
    let jobs = Jobs::new(config.python.clone(), config.engine.clone(), &config.data).expect("the data folder is writable");
    let jobs = Arc::new(jobs);
    let desks = config.desktop_panes.as_ref().map(|plugins| {
        let script = config.engine.as_ref().map(|e| e.with_file_name("fake_desk.py"));
        Desks::new(config.python.clone(), script, plugins.clone(), config.desktop_args.clone(), &config.data, jobs.clone()).expect("the data folder is writable")
    });
    let state = Arc::new(App { store, config, desks, jobs, failures: Mutex::default(), hashing: tokio::sync::Semaphore::new(HASHING), sites: Default::default() });
    Router::new()
        .merge(crate::api::routes())
        .merge(crate::ui::routes())
        .route("/", get(|| async { Redirect::to("/projects") }))
        .route("/login", get(login_page).post(login))
        .route("/language/{code}", get(choose_language))
        .route("/logout", post(logout))
        .route("/projects", get(projects))
        .route("/p/{slug}", get(project))
        .route("/p/{slug}/site", any(site_root))
        .route("/p/{slug}/site/", get(site_file))
        .route("/p/{slug}/site/{*path}", get(site_file))
        .route("/p/{slug}/members", post(members))
        .route("/p/{slug}/upload", post(upload).layer(DefaultBodyLimit::disable()))
        .route("/api/projects/{slug}/site", put(api_upload).layer(DefaultBodyLimit::disable()))
        .route("/account", get(account))
        .route("/account/password", post(own_password))
        .route("/account/token", post(own_token))
        .route("/admin", get(admin))
        .route("/admin/users", post(new_user))
        .route("/admin/users/{name}/password", post(reset_password))
        .route("/admin/users/{name}/delete", post(delete_user))
        .route("/admin/projects", post(new_project))
        .route("/admin/projects/{slug}/delete", post(delete_project))
        .layer(middleware::from_fn_with_state(state.clone(), guard))
        .with_state(state)
}

fn text_of<'a>(headers: &'a HeaderMap, name: header::HeaderName) -> &'a str {
    headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or("")
}

impl App {
    pub(crate) async fn close_desk(&self, slug: &str) {
        if let Some(desks) = &self.desks {
            desks.forget(slug).await;
        }
    }

    /// `__Host-`: a script of a site cannot set a cookie of this name for one path to get in the way.
    fn cookie_name(&self) -> &'static str {
        if self.config.secure_cookies {
            "__Host-ppg_session"
        } else {
            "ppg_session"
        }
    }

    async fn hashing(&self) -> Result<tokio::sync::SemaphorePermit<'_>, Response> {
        match tokio::time::timeout(Duration::from_secs(10), self.hashing.acquire()).await {
            Ok(Ok(permit)) => Ok(permit),
            _ => Err((StatusCode::SERVICE_UNAVAILABLE, "busy, try again").into_response()),
        }
    }

    /// The address the browser used, when its Host header is one.
    fn origin(&self, headers: &HeaderMap) -> Option<String> {
        let host = text_of(headers, header::HOST);
        let plain = !host.is_empty() && host.bytes().all(|b| b.is_ascii_alphanumeric() || b".-:[]".contains(&b));
        plain.then(|| format!("{}://{host}", if self.config.secure_cookies { "https" } else { "http" }))
    }

    pub(crate) fn session_id<'a>(&self, headers: &'a HeaderMap) -> Option<&'a str> {
        text_of(headers, header::COOKIE)
            .split(';')
            .filter_map(|p| p.trim().split_once('='))
            .find(|(k, _)| *k == self.cookie_name())
            .map(|(_, v)| v)
    }

    fn user(&self, headers: &HeaderMap) -> Result<User, Response> {
        self.session_id(headers)
            .and_then(|id| self.store.session(id))
            .ok_or_else(|| Redirect::to("/login").into_response())
    }

    fn administrator(&self, headers: &HeaderMap) -> Result<User, Response> {
        let user = self.user(headers)?;
        if user.admin {
            Ok(user)
        } else {
            Err(not_found())
        }
    }

    /// The signed-in user and their role: who is not a member cannot tell the project exists.
    fn member(&self, headers: &HeaderMap, slug: &str) -> Result<(User, Role), Response> {
        let user = self.user(headers)?;
        let role = self.store.role(&user, slug).ok_or_else(not_found)?;
        Ok((user, role))
    }

    /// The project and its photos.
    pub(crate) fn work_dir(&self, slug: &str) -> PathBuf {
        self.config.data.join("work").join(slug)
    }

    pub(crate) fn view_dir(&self, slug: &str) -> PathBuf {
        self.config.data.join("views").join(slug)
    }

    pub(crate) fn site_dir(&self, slug: &str) -> PathBuf {
        self.config.data.join("sites").join(slug)
    }
}

/// POSTs only from our own pages (the API carries a token no page has), and the headers of every answer.
async fn guard(State(app): Shared, request: Request, next: Next) -> Response {
    let reading = matches!(*request.method(), Method::GET | Method::HEAD);
    if !reading && !request.uri().path().starts_with("/api/") {
        let origin = text_of(request.headers(), header::ORIGIN);
        if app.origin(request.headers()).as_deref() != Some(origin) {
            return (StatusCode::FORBIDDEN, "cross-site request refused").into_response();
        }
    }
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    // the project files set their own, tighter, policy
    headers.entry(header::CONTENT_SECURITY_POLICY).or_insert(HeaderValue::from_static(
        "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'",
    ));
    headers.entry(header::CACHE_CONTROL).or_insert(HeaderValue::from_static("no-store"));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(header::REFERRER_POLICY, HeaderValue::from_static("same-origin"));
    response
}

// ---------------------------------------------------------------------------- pages
struct Lang(&'static str);

/// English text -> Arabic, shared with the application (`ui/ar.json`).
fn arabic() -> &'static HashMap<String, String> {
    static TABLE: std::sync::OnceLock<HashMap<String, String>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| serde_json::from_str(include_str!("../ui/ar.json")).unwrap_or_default())
}

impl Lang {
    /// The language chosen on the pages, else that of the browser.
    fn of(headers: &HeaderMap) -> Lang {
        let chosen = text_of(headers, header::COOKIE).split(';').find_map(|p| p.trim().strip_prefix("ppg_lang="));
        let wanted = chosen.unwrap_or_else(|| text_of(headers, header::ACCEPT_LANGUAGE));
        Lang(match wanted.get(..2) {
            Some("it") => "it",
            Some("ar") => "ar",
            _ => "en",
        })
    }

    fn t<'a>(&self, it: &'a str, en: &'a str) -> &'a str {
        match self.0 {
            "it" => it,
            "ar" => arabic().get(en).map_or(en, String::as_str),
            _ => en,
        }
    }

    /// `lang` and `dir` of a page.
    fn html(&self) -> String {
        format!("lang={} dir={}", self.0, if self.0 == "ar" { "rtl" } else { "ltr" })
    }
}

const LANGUAGES: &str = "<span class=languages><a href=/language/it>Italiano</a> <a href=/language/en>English</a> <a href=/language/ar>العربية</a></span>";

async fn choose_language(Path(code): Path<String>) -> Response {
    let code = match code.as_str() {
        "it" => "it",
        "ar" => "ar",
        _ => "en",
    };
    ([(header::SET_COOKIE, format!("ppg_lang={code}; Path=/; Max-Age=31536000; SameSite=Lax"))], Redirect::to("/")).into_response()
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn page(lang: &Lang, user: Option<&User>, title: &str, body: &str) -> Html<String> {
    let nav = match user {
        Some(u) => format!(
            "<nav><b>PPG web</b><a href=/app/>{}</a><a href=/account>{}</a>{}{LANGUAGES}<form method=post action=/logout><button>{} ({})</button></form></nav>",
            lang.t("Progetti", "Projects"),
            lang.t("Il mio account", "My account"),
            if u.admin { format!("<a href=/admin>{}</a>", lang.t("Amministrazione", "Administration")) } else { String::new() },
            lang.t("Esci", "Sign out"),
            escape(&u.name)
        ),
        None => String::new(),
    };
    Html(format!(
        "<!doctype html><html {}><meta charset=utf-8><meta name=viewport content=\"width=device-width\">\
         <title>{title} - PPG web</title><style>{STYLE}</style>{nav}<main><h1>{title}</h1>{body}</main>",
        lang.html(),
        title = escape(title)
    ))
}

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, "not found").into_response()
}

fn refused(lang: &Lang, user: &User, status: StatusCode, it: &str, en: &str) -> Response {
    let body = format!("<p>{}</p>", lang.t(it, en));
    (status, page(lang, Some(user), lang.t("Non fatto", "Not done"), &body)).into_response()
}

fn login_form(lang: &Lang, note: &str) -> Html<String> {
    Html(format!(
        "<!doctype html><html {}><meta charset=utf-8><meta name=viewport content=\"width=device-width,initial-scale=1\">\
         <title>PPG web - {}</title><style>{STYLE}</style><div class=door><section class=side>\
         <h1>PPG web</h1><p class=sub>{}</p><p class=note role=alert>{note}</p>\
         <form method=post action=/login>\
         <label>{}<input name=name autocomplete=username autocapitalize=none autofocus required></label>\
         <label>Password<input type=password name=password autocomplete=current-password required></label>\
         <button class=primary>{}</button></form>\
         <p class=help>{}</p><p class=help>{LANGUAGES}</p></section><div class=drawing>{PLAN}</div></div>",
        lang.html(),
        lang.t("Accesso", "Sign in"),
        lang.t("Fotogrammetria di scavo, dalle foto alla pianta delle unità.", "Excavation photogrammetry, from photos to the plan of the units."),
        lang.t("Utente", "User"),
        lang.t("Entra", "Sign in"),
        lang.t("Non hai un account o hai perso la password? Chiedi all'amministratore del server.",
            "No account, or lost password? Ask whoever runs this server."),
    ))
}

async fn login_page(headers: HeaderMap) -> Html<String> {
    login_form(&Lang::of(&headers), "")
}

#[derive(serde::Deserialize)]
struct Login {
    name: String,
    password: String,
}

/// Where a request comes from: the connection, or what the proxy on this machine says.
fn client(headers: &HeaderMap, peer: Option<SocketAddr>) -> String {
    match peer {
        Some(a) if !a.ip().is_loopback() => a.ip().to_string(),
        _ => text_of(headers, header::HeaderName::from_static("x-forwarded-for"))
            .rsplit(',')
            .next()
            .unwrap_or("")
            .trim()
            .chars()
            .take(45)
            .collect(),
    }
}

async fn login(State(app): Shared, peer: Option<Extension<ConnectInfo<SocketAddr>>>, headers: HeaderMap, Form(form): Form<Login>) -> Response {
    let lang = Lang::of(&headers);
    let name: String = form.name.chars().take(60).collect();
    let key = format!("{} {name}", client(&headers, peer.map(|Extension(ConnectInfo(a))| a)));
    {
        let mut failures = app.failures.lock().unwrap_or_else(|p| p.into_inner());
        failures.retain(|_, (_, last)| last.elapsed() < PAUSE);
        // by client and name: guesses from elsewhere do not lock the user out
        // counted before the password is checked, so that parallel guesses count too
        let entry = failures.entry(key.clone()).or_insert((0, Instant::now()));
        if entry.0 >= TRIES {
            let note = lang.t("Troppi tentativi: riprova fra un minuto.", "Too many tries: wait a minute.");
            return (StatusCode::TOO_MANY_REQUESTS, login_form(&lang, note)).into_response();
        }
        *entry = (entry.0 + 1, Instant::now());
    }
    let permit = match app.hashing().await {
        Ok(permit) => permit,
        Err(busy) => return busy,
    };
    let store = app.store.clone();
    let checked = tokio::task::spawn_blocking(move || store.check(&form.name, &form.password)).await.ok().flatten();
    drop(permit);
    let Some(Ok(id)) = checked.map(|(user, seen)| app.store.session_for(user.id, &seen)) else {
        let note = lang.t("Utente o password errati.", "Wrong user or password.");
        return (StatusCode::UNAUTHORIZED, login_form(&lang, note)).into_response();
    };
    app.failures.lock().unwrap_or_else(|p| p.into_inner()).remove(&key);
    let secure = if app.config.secure_cookies { "; Secure" } else { "" };
    let cookie = format!("{}={id}; HttpOnly; SameSite=Lax; Path=/; Max-Age=2592000{secure}", app.cookie_name());
    ([(header::SET_COOKIE, cookie)], Redirect::to("/app/")).into_response()
}

async fn logout(State(app): Shared, headers: HeaderMap) -> Response {
    if let Some(id) = app.session_id(&headers) {
        app.store.end_session(id);
    }
    let secure = if app.config.secure_cookies { "; Secure" } else { "" };
    let cookie = format!("{}=; Path=/; Max-Age=0{secure}", app.cookie_name());
    ([(header::SET_COOKIE, cookie)], Redirect::to("/login")).into_response()
}

async fn projects(State(app): Shared, headers: HeaderMap) -> Result<Html<String>, Response> {
    let user = app.user(&headers)?;
    let lang = Lang::of(&headers);
    let items: String = app
        .store
        .projects_for(&user)
        .iter()
        .map(|p| format!("<li><a href=/p/{}>{}</a>", p.slug, escape(&p.title)))
        .collect();
    let body = if items.is_empty() {
        format!("<p>{}</p>", lang.t("Nessun progetto per te, per ora.", "No project for you yet."))
    } else {
        format!("<ul>{items}</ul>")
    };
    Ok(page(&lang, Some(&user), lang.t("I miei progetti", "My projects"), &body))
}

async fn project(State(app): Shared, Path(slug): Path<String>, headers: HeaderMap) -> Result<Html<String>, Response> {
    let (user, role) = app.member(&headers, &slug)?;
    let lang = Lang::of(&headers);
    let title = app.store.project(&slug).ok_or_else(not_found)?.title;
    let mut body = if app.site_dir(&slug).join("index.html").is_file() {
        format!("<p class=open><a href=/p/{slug}/site/>{}</a>", lang.t("Apri il rilievo", "Open the survey"))
    } else {
        format!("<p>{}</p>", lang.t("Il rilievo non e' ancora stato caricato.", "The survey has not been uploaded yet."))
    };
    body += &format!("<p class=open><a href=/app/#{slug}>{}</a>", lang.t("Lavora sul progetto (foto ed elaborazione)", "Work on the project (photos and processing)"));
    if role == Role::Editor {
        body += &format!(
            "<h2>{}</h2><p>{}<form method=post action=/p/{slug}/upload enctype=multipart/form-data>\
             <input type=file name=site accept=.zip required> <button>{}</button></form>",
            lang.t("Carica il sito", "Upload the site"),
            lang.t("Lo zip della cartella scritta da PPG (ppg web build).", "The zip of the folder PPG writes (ppg web build)."),
            lang.t("Carica", "Upload")
        );
        let mut list = String::new();
        for (name, member) in app.store.members(&slug) {
            let kind = match member {
                Role::Editor => lang.t("redattore", "editor"),
                Role::Viewer => lang.t("lettore", "viewer"),
            };
            list += &format!("<li>{} - {kind}", escape(&name));
            if user.admin || member == Role::Viewer {
                list += &format!(
                    " <form method=post action=/p/{slug}/members><input type=hidden name=name value=\"{}\">\
                     <input type=hidden name=role value=remove><button>{}</button></form>",
                    escape(&name),
                    lang.t("togli", "remove")
                );
            }
        }
        let editor = if user.admin {
            format!("<option value=editor>{}</option>", lang.t("redattore", "editor"))
        } else {
            String::new()
        };
        body += &format!(
            "<h2>{}</h2><ul>{list}</ul><form method=post action=/p/{slug}/members><input name=name placeholder=\"{}\" required> \
             <select name=role><option value=viewer>{}</option>{editor}</select> <button>{}</button></form>",
            lang.t("Chi puo' vederlo", "Who can see it"),
            lang.t("utente", "user"),
            lang.t("lettore", "viewer"),
            lang.t("Aggiungi", "Add")
        );
    }
    Ok(page(&lang, Some(&user), &title, &body))
}

#[derive(serde::Deserialize)]
struct Member {
    name: String,
    role: String,
}

async fn members(State(app): Shared, Path(slug): Path<String>, headers: HeaderMap, Form(form): Form<Member>) -> Result<Redirect, Response> {
    let (user, role) = app.member(&headers, &slug)?;
    let lang = Lang::of(&headers);
    let forbidden = || refused(&lang, &user, StatusCode::FORBIDDEN, "Non puoi farlo.", "You may not do that.");
    if role != Role::Editor {
        return Err(forbidden());
    }
    let new = match form.role.as_str() {
        "viewer" => Some(Role::Viewer),
        "editor" => Some(Role::Editor),
        "remove" => None,
        _ => return Err(forbidden()),
    };
    // an editor deals with viewers only
    let editor_now = app.store.members(&slug).contains(&(form.name.clone(), Role::Editor));
    if !user.admin && (new == Some(Role::Editor) || editor_now) {
        return Err(forbidden());
    }
    app.store.set_member(&slug, &form.name, new).map_err(|_| {
        refused(&lang, &user, StatusCode::BAD_REQUEST, "Utente sconosciuto: lo crea l'amministratore.", "Unknown user: the administrator makes accounts.")
    })?;
    Ok(Redirect::to(&format!("/p/{slug}")))
}

// ---------------------------------------------------------------------------- files
async fn site_root(State(app): Shared, Path(slug): Path<String>, headers: HeaderMap) -> Result<Redirect, Response> {
    app.member(&headers, &slug)?;
    Ok(Redirect::to(&format!("/p/{slug}/site/")))
}

async fn site_file(State(app): Shared, request: Request) -> Result<Response, Response> {
    let (slug, rest) = slug_and_rest(&request, 2);
    app.member(request.headers(), &slug)?;
    let folder = app.site_dir(&slug);
    serve_folder(&app, request, &folder, &format!("/p/{slug}/site/"), &rest, "'none'").await
}

/// The views the engine writes of a project: shown inside the application.
pub(crate) async fn view_file(State(app): Shared, request: Request) -> Result<Response, Response> {
    let (slug, rest) = slug_and_rest(&request, 3);
    app.member(request.headers(), &slug)?;
    let folder = app.view_dir(&slug);
    serve_folder(&app, request, &folder, &format!("/app/view/{slug}/"), &rest, "'self'").await
}

/// ``/p/<slug>/site/<rest>`` (slug third) and ``/app/view/<slug>/<rest>`` (fourth), from the raw path so that
/// ServeDir decodes <rest> once.
fn slug_and_rest(request: &Request, at: usize) -> (String, String) {
    // "", "p", slug, "site", rest  |  "", "app", "view", slug, rest
    let parts: Vec<&str> = request.uri().path().splitn(5, '/').collect();
    let slug = parts.get(if at == 2 { 2 } else { 3 }).copied().unwrap_or("");
    (slug.to_string(), parts.get(4).copied().unwrap_or("").to_string())
}

async fn serve_folder(app: &App, request: Request, folder: &std::path::Path, prefix: &str, rest: &str, ancestors: &str) -> Result<Response, Response> {
    // a service worker would answer with pages of its own, without the policy below
    if request.headers().contains_key("service-worker") {
        return Err(not_found());
    }
    if !prefix.split('/').all(|p| p.is_empty() || valid_name(p)) {
        return Err(not_found());
    }
    let origin = app.origin(request.headers()).ok_or_else(not_found)?;
    let here = format!("{origin}{prefix}");
    // A site is script an editor wrote, on our own address: it may load and read only its project, open no
    // window or frame and send no form, so that it cannot act as whoever is looking at it.
    let policy = format!(
        "sandbox allow-scripts allow-same-origin allow-downloads; default-src {here}; \
         script-src {here} 'unsafe-inline' 'wasm-unsafe-eval' blob:; style-src {here} 'unsafe-inline'; \
         img-src {here} data: blob:; connect-src {here} data: blob:; worker-src {here} blob:; font-src {here} data:; \
         media-src {here} blob:; frame-src 'none'; object-src 'none'; form-action 'none'; base-uri 'none'; \
         frame-ancestors {ancestors}"
    );
    let mut inner = Request::builder().method(request.method()).uri(format!("/{rest}"));
    for name in [header::RANGE, header::IF_MODIFIED_SINCE] {
        if let Some(value) = request.headers().get(&name) {
            inner = inner.header(name, value);
        }
    }
    let inner = inner.body(Body::empty()).map_err(|_| not_found())?;
    let mut response = ServeDir::new(folder).oneshot(inner).await.into_response();
    let headers = response.headers_mut();
    // ServeDir only sees <rest>: its "add a slash" would leave the project
    if headers.contains_key(header::LOCATION) {
        let slashed = format!("{prefix}{rest}/");
        headers.insert(header::LOCATION, HeaderValue::from_str(&slashed).map_err(|_| not_found())?);
    }
    headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_str(&policy).map_err(|_| not_found())?);
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-cache"));
    Ok(response)
}

// ---------------------------------------------------------------------------- upload
struct Received {
    file: std::fs::File,
    size: u64,
}

impl Received {
    fn new(app: &App) -> std::io::Result<Received> {
        std::fs::create_dir_all(&app.config.data)?;
        Ok(Received { file: tempfile::tempfile_in(&app.config.data)?, size: 0 })
    }

    fn add(&mut self, chunk: &[u8]) -> Result<(), StatusCode> {
        self.size += chunk.len() as u64;
        if self.size > MAX_UPLOAD {
            return Err(StatusCode::PAYLOAD_TOO_LARGE);
        }
        self.file.write_all(chunk).map_err(|_| StatusCode::INSUFFICIENT_STORAGE)
    }

    async fn publish(mut self, dest: PathBuf) -> Result<(), StatusCode> {
        tokio::task::spawn_blocking(move || {
            self.file.rewind().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            zipsite::unpack(std::io::BufReader::new(self.file), &dest, LIMITS).map_err(|e| match e {
                zipsite::Error::TooBig => StatusCode::PAYLOAD_TOO_LARGE,
                zipsite::Error::Io(_) => StatusCode::INSUFFICIENT_STORAGE,
                _ => StatusCode::BAD_REQUEST,
            })
        })
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    }
}

async fn upload(State(app): Shared, Path(slug): Path<String>, headers: HeaderMap, mut form: Multipart) -> Result<Redirect, Response> {
    let (user, role) = app.member(&headers, &slug)?;
    let lang = Lang::of(&headers);
    let fail = |status| {
        refused(&lang, &user, status, "Lo zip non e' stato accettato: serve la cartella del sito, con index.html e site.json.", "The zip was refused: it must hold the site folder, with index.html and site.json.")
    };
    if role != Role::Editor {
        return Err(refused(&lang, &user, StatusCode::FORBIDDEN, "Non puoi farlo.", "You may not do that."));
    }
    let mut received = Received::new(&app).map_err(|_| fail(StatusCode::INSUFFICIENT_STORAGE))?;
    while let Some(mut field) = form.next_field().await.map_err(|_| fail(StatusCode::BAD_REQUEST))? {
        if field.name() != Some("site") {
            continue;
        }
        while let Some(chunk) = field.chunk().await.map_err(|_| fail(StatusCode::BAD_REQUEST))? {
            received.add(&chunk).map_err(fail)?;
        }
    }
    let _files = app.sites.lock().await;
    // the upload can take long: the right to do it is asked again
    if app.member(&headers, &slug)?.1 != Role::Editor {
        return Err(not_found());
    }
    received.publish(app.site_dir(&slug)).await.map_err(fail)?;
    Ok(Redirect::to(&format!("/p/{slug}")))
}

fn token_edits(app: &App, token: &str, slug: &str) -> Result<(), StatusCode> {
    let user = app.store.by_token(token).ok_or(StatusCode::UNAUTHORIZED)?;
    match app.store.role(&user, slug) {
        None => Err(StatusCode::NOT_FOUND),
        Some(Role::Viewer) => Err(StatusCode::FORBIDDEN),
        Some(Role::Editor) => Ok(()),
    }
}

async fn api_upload(State(app): Shared, Path(slug): Path<String>, request: Request) -> Result<StatusCode, StatusCode> {
    let token = text_of(request.headers(), header::AUTHORIZATION).strip_prefix("Bearer ").unwrap_or("").to_string();
    token_edits(&app, &token, &slug)?;
    let mut received = Received::new(&app).map_err(|_| StatusCode::INSUFFICIENT_STORAGE)?;
    let mut body = request.into_body().into_data_stream();
    while let Some(chunk) = std::future::poll_fn(|cx| futures_core::Stream::poll_next(std::pin::Pin::new(&mut body), cx)).await {
        received.add(&chunk.map_err(|_| StatusCode::BAD_REQUEST)?)?;
    }
    let _files = app.sites.lock().await;
    token_edits(&app, &token, &slug)?;
    received.publish(app.site_dir(&slug)).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------- account
async fn account(State(app): Shared, headers: HeaderMap) -> Result<Html<String>, Response> {
    let user = app.user(&headers)?;
    let lang = Lang::of(&headers);
    let body = format!(
        "<h2>{}</h2><form method=post action=/account/password><p><input type=password name=old placeholder=\"{}\" required>\
         <p><input type=password name=password placeholder=\"{}\" minlength=10 required><p><button>{}</button></form>\
         <h2>{}</h2><p>{}<form method=post action=/account/token><button>{}</button></form>",
        lang.t("Cambia password", "Change password"),
        lang.t("password attuale", "current password"),
        lang.t("nuova (almeno 10 caratteri)", "new (10 characters or more)"),
        lang.t("Cambia", "Change"),
        lang.t("Pubblicare dal programma", "Publishing from the program"),
        lang.t("Un token personale per caricare i siti dei progetti di cui sei redattore.", "A personal token to upload the sites of the projects you edit."),
        lang.t("Nuovo token", "New token")
    );
    Ok(page(&lang, Some(&user), lang.t("Il mio account", "My account"), &body))
}

#[derive(serde::Deserialize)]
struct OwnPassword {
    old: String,
    password: String,
}

async fn own_password(State(app): Shared, headers: HeaderMap, Form(form): Form<OwnPassword>) -> Result<Redirect, Response> {
    let user = app.user(&headers)?;
    let lang = Lang::of(&headers);
    let _permit = app.hashing().await?;
    let store = app.store.clone();
    let name = user.name.clone();
    let done = tokio::task::spawn_blocking(move || {
        store.verify(&name, &form.old).is_some() && store.set_password(&name, &form.password).is_ok()
    })
    .await
    .unwrap_or(false);
    if done {
        Ok(Redirect::to("/login"))
    } else {
        Err(refused(&lang, &user, StatusCode::BAD_REQUEST, "Password attuale errata o nuova troppo corta.", "Wrong current password, or the new one is too short."))
    }
}

async fn own_token(State(app): Shared, headers: HeaderMap) -> Result<Html<String>, Response> {
    let user = app.user(&headers)?;
    let lang = Lang::of(&headers);
    let token = app.store.new_token(user.id).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())?;
    let body = format!(
        "<p>{}<p><code>{token}</code>",
        lang.t("Copialo ora: non sara' mostrato di nuovo. Quello di prima non vale piu'.", "Copy it now: it is not shown again. The one before no longer works.")
    );
    Ok(page(&lang, Some(&user), "Token", &body))
}

// ---------------------------------------------------------------------------- administration
async fn admin(State(app): Shared, headers: HeaderMap) -> Result<Html<String>, Response> {
    let user = app.administrator(&headers)?;
    let lang = Lang::of(&headers);
    let users: String = app
        .store
        .users()
        .iter()
        .map(|u| {
            let name = escape(&u.name);
            format!(
                "<li>{name}{} <form method=post action=\"/admin/users/{name}/password\"><input type=password name=password \
                 minlength=10 placeholder=\"{}\" required> <button>{}</button></form> \
                 <form method=post action=\"/admin/users/{name}/delete\"><button>{}</button></form>",
                if u.admin { " (admin)" } else { "" },
                lang.t("nuova password", "new password"),
                lang.t("imposta", "set"),
                lang.t("elimina", "delete")
            )
        })
        .collect();
    let projects: String = app
        .store
        .projects_for(&user)
        .iter()
        .map(|p| {
            format!(
                "<li><a href=/p/{0}>{1}</a> <form method=post action=/admin/projects/{0}/delete><button>{2}</button></form>",
                p.slug,
                escape(&p.title),
                lang.t("elimina con i suoi file", "delete with its files")
            )
        })
        .collect();
    let body = format!(
        "<h2>{}</h2><ul>{users}</ul><form method=post action=/admin/users><input name=name placeholder=\"{}\" pattern=\"[a-z0-9._\\-]+\" required> \
         <input type=password name=password placeholder=\"password\" minlength=10 required> <label><input type=checkbox name=admin value=1> admin</label> \
         <button>{}</button></form><h2>{}</h2><ul>{projects}</ul><form method=post action=/admin/projects>\
         <input name=slug placeholder=\"{}\" pattern=\"[a-z0-9._\\-]+\" required> <input name=title placeholder=\"{}\" required> <button>{}</button></form>",
        lang.t("Utenti", "Users"),
        lang.t("utente (minuscole)", "user (lower case)"),
        lang.t("Crea", "Create"),
        lang.t("Progetti", "Projects"),
        lang.t("sigla nell'indirizzo", "short name in the address"),
        lang.t("titolo", "title"),
        lang.t("Crea", "Create")
    );
    Ok(page(&lang, Some(&user), lang.t("Amministrazione", "Administration"), &body))
}

fn back_to_admin<E>(app_headers: &HeaderMap, user: &User, result: Result<(), E>) -> Result<Redirect, Response> {
    result.map(|_| Redirect::to("/admin")).map_err(|_| {
        refused(&Lang::of(app_headers), user, StatusCode::BAD_REQUEST, "Nome gia' usato o non valido, o password troppo corta.", "Name taken or not valid, or password too short.")
    })
}

#[derive(serde::Deserialize)]
struct NewUser {
    name: String,
    password: String,
    admin: Option<String>,
}

async fn new_user(State(app): Shared, headers: HeaderMap, Form(f): Form<NewUser>) -> Result<Redirect, Response> {
    let user = app.administrator(&headers)?;
    back_to_admin(&headers, &user, app.store.create_user(&f.name, &f.password, f.admin.is_some()))
}

#[derive(serde::Deserialize)]
struct NewPassword {
    password: String,
}

async fn reset_password(State(app): Shared, Path(name): Path<String>, headers: HeaderMap, Form(f): Form<NewPassword>) -> Result<Redirect, Response> {
    let user = app.administrator(&headers)?;
    back_to_admin(&headers, &user, app.store.set_password(&name, &f.password))
}

async fn delete_user(State(app): Shared, Path(name): Path<String>, headers: HeaderMap) -> Result<Redirect, Response> {
    let user = app.administrator(&headers)?;
    // an administrator cannot delete themselves: one always remains
    let result = if name == user.name { Err(()) } else { app.store.delete_user(&name).map_err(|_| ()) };
    back_to_admin(&headers, &user, result)
}

#[derive(serde::Deserialize)]
struct NewProject {
    slug: String,
    title: String,
}

async fn new_project(State(app): Shared, headers: HeaderMap, Form(f): Form<NewProject>) -> Result<Redirect, Response> {
    let user = app.administrator(&headers)?;
    let _files = app.sites.lock().await;
    let result = app.store.create_project(&f.slug, &f.title);
    if result.is_ok() {
        // nothing of an earlier project of this name
        app.jobs.forget(&f.slug).await;
        app.close_desk(&f.slug).await;
        let _ = std::fs::remove_dir_all(app.site_dir(&f.slug));
        let _ = std::fs::remove_dir_all(app.work_dir(&f.slug));
        let _ = std::fs::remove_dir_all(app.view_dir(&f.slug));
    }
    back_to_admin(&headers, &user, result)
}

async fn delete_project(State(app): Shared, Path(slug): Path<String>, headers: HeaderMap) -> Result<Redirect, Response> {
    let user = app.administrator(&headers)?;
    let _files = app.sites.lock().await;
    let result = app.store.delete_project(&slug);
    if result.is_ok() && valid_name(&slug) {
        app.jobs.forget(&slug).await;
        app.close_desk(&slug).await;
        let _ = std::fs::remove_dir_all(app.site_dir(&slug));
        let _ = std::fs::remove_dir_all(app.work_dir(&slug));
        let _ = std::fs::remove_dir_all(app.view_dir(&slug));
    }
    back_to_admin(&headers, &user, result)
}
