//! What the application asks the server.
use gloo_net::http::Request;
use serde::Deserialize;
use serde_json::Value;

#[derive(Clone, Deserialize, PartialEq)]
pub struct Command {
    pub id: String,
    pub it: String,
    pub en: String,
    pub params: Vec<Param>,
    /// Listed in the menu of tools.
    #[serde(default)]
    pub tool: bool,
}

#[derive(Clone, Deserialize, PartialEq)]
pub struct Param {
    pub name: String,
    pub it: String,
    pub en: String,
    pub kind: String,
    #[serde(default)]
    pub choices: Vec<String>,
    #[serde(default)]
    pub default: Value,
}

#[derive(Clone, Default, Deserialize)]
pub struct Job {
    pub running: bool,
    pub command: String,
    pub fraction: f64,
    pub log: Vec<String>,
    pub outcome: Option<String>,
    pub error: Option<String>,
}

#[derive(Clone, Deserialize)]
pub struct Project {
    pub title: String,
    pub role: String,
    pub status: Status,
    pub job: Job,
    pub view: u64,
}

#[derive(Clone, Default, Deserialize)]
pub struct Status {
    pub products: Vec<String>,
    #[serde(default)]
    pub cameras: Vec<Camera>,
    #[serde(default)]
    pub markers: Vec<Marker>,
    #[serde(default)]
    pub scalebars: Vec<ScaleBar>,
    #[serde(default)]
    pub chunks: Vec<Chunk>,
    #[serde(default)]
    pub documents: Vec<String>,
    pub plan: Option<Plan>,
    pub pyarchinit: Option<PyArchInit>,
    #[serde(default)]
    pub drawings: Vec<Drawing>,
    #[serde(default)]
    pub undo: bool,
    pub sam: Option<Sam>,
    pub contours: Option<Contours>,
}

/// The contour lines computed last.
#[derive(Clone, Deserialize, PartialEq)]
pub struct Contours {
    pub lines: Vec<Contour>,
}

#[derive(Clone, Deserialize, PartialEq)]
pub struct Contour {
    pub z: f64,
    pub index: bool,
    pub points: Vec<[f64; 2]>,
}

/// What SAM outlined last, and the clicks it was asked with.
#[derive(Clone, Deserialize, PartialEq)]
pub struct Sam {
    pub prompts: Vec<[f64; 2]>,
    pub labels: String,
    pub ring: Vec<[f64; 2]>,
}

fn yes() -> bool {
    true
}

/// A free drawing of the chunk: a line, a polygon, a point.
#[derive(Clone, Deserialize)]
pub struct Drawing {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub points: Vec<[f64; 2]>,
}

#[derive(Clone, Deserialize)]
pub struct Chunk {
    pub key: u64,
    pub label: String,
    pub active: bool,
}

/// The picture drawn on: its size and where its pixels are (``x = a px + b py + c``, ``y = d px + e py + f``).
#[derive(Clone, Copy, Deserialize, PartialEq)]
pub struct Plan {
    pub width: f64,
    pub height: f64,
    pub transform: [f64; 6],
}

impl Plan {
    pub fn world(&self, px: f64, py: f64) -> [f64; 2] {
        let [a, b, c, d, e, f] = self.transform;
        [a * px + b * py + c, d * px + e * py + f]
    }

    pub fn pixel(&self, [x, y]: [f64; 2]) -> (f64, f64) {
        let [a, b, c, d, e, f] = self.transform;
        let det = a * e - b * d;
        ((e * (x - c) - b * (y - f)) / det, (a * (y - f) - d * (x - c)) / det)
    }
}

#[derive(Clone, Deserialize)]
pub struct PyArchInit {
    #[serde(default)]
    pub site: String,
    #[serde(default)]
    pub units: Vec<Unit>,
    #[serde(default)]
    pub polygons: Vec<Polygon>,
    pub error: Option<String>,
}

impl PyArchInit {
    /// The relations of the form with these fields.
    pub fn relations(&self, fields: &std::collections::HashMap<String, String>) -> Vec<(String, String)> {
        self.units.iter().find(|u| &u.fields == fields).map(|u| u.relations.clone()).unwrap_or_default()
    }
}

#[derive(Clone, Deserialize)]
pub struct Unit {
    #[serde(default)]
    pub relations: Vec<(String, String)>,
    #[serde(flatten)]
    pub fields: std::collections::HashMap<String, String>,
}

impl Unit {
    pub fn get(&self, name: &str) -> Option<&String> {
        self.fields.get(name)
    }
}

#[derive(Clone, Deserialize)]
pub struct Polygon {
    #[serde(default)]
    pub gid: i64,
    pub us: String,
    pub area: String,
    pub tipo: String,
    pub points: Vec<[f64; 2]>,
}

#[derive(Clone, Deserialize)]
pub struct Camera {
    pub key: u64,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub aligned: bool,
    #[serde(default)]
    pub thumb: String,
    #[serde(default = "yes")]
    pub enabled: bool,
}

#[derive(Clone, Deserialize)]
pub struct Marker {
    pub key: u64,
    pub label: String,
    #[serde(default)]
    pub check: bool,
    pub reference: Option<[f64; 3]>,
    pub error: Option<f64>,
    pub projections: std::collections::HashMap<String, [f64; 2]>,
}

#[derive(Clone, Deserialize)]
pub struct ScaleBar {
    pub a: Option<String>,
    pub b: Option<String>,
    pub distance: f64,
}

#[derive(Clone, Deserialize)]
pub struct Listed {
    pub slug: String,
    pub title: String,
    pub role: String,
}

/// The language of the interface: the one chosen, else that of the browser.
pub fn language() -> &'static str {
    let window = web_sys::window();
    let chosen = window.as_ref().and_then(|w| w.local_storage().ok().flatten()).and_then(|s| s.get_item("ppg.lang").ok().flatten());
    let wanted = chosen.or_else(|| window.and_then(|w| w.navigator().language())).unwrap_or_default();
    match wanted.get(..2) {
        Some("it") => "it",
        Some("ar") => "ar",
        _ => "en",
    }
}

/// English text -> Arabic, shared with the server's pages.
fn arabic() -> &'static std::collections::HashMap<String, String> {
    static TABLE: std::sync::OnceLock<std::collections::HashMap<String, String>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| serde_json::from_str(include_str!("../ar.json")).unwrap_or_default())
}

pub fn italian() -> bool {
    language() == "it"
}

pub fn t(it: &'static str, en: &'static str) -> &'static str {
    match language() {
        "it" => it,
        "ar" => arabic().get(en).map_or(en, String::as_str),
        _ => en,
    }
}

/// A name that comes from the server, in the two languages it has.
pub fn label(it: &str, en: &str) -> String {
    match language() {
        "it" => it.to_string(),
        "ar" => arabic().get(en).cloned().unwrap_or_else(|| en.to_string()),
        _ => en.to_string(),
    }
}

/// Keep the choice (also for the pages the server writes) and draw everything again.
pub fn set_language(code: &str) {
    let Some(window) = web_sys::window() else { return };
    if let Ok(Some(storage)) = window.local_storage() {
        let _ = storage.set_item("ppg.lang", code);
    }
    if let Some(document) = window.document().and_then(|d| web_sys::wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlDocument>(d).ok()) {
        let _ = document.set_cookie(&format!("ppg_lang={code}; Path=/; Max-Age=31536000; SameSite=Lax"));
    }
    let _ = window.location().reload();
}

pub async fn fetch<T: serde::de::DeserializeOwned>(path: &str) -> Result<T, String> {
    let response = Request::get(path).send().await.map_err(|e| e.to_string())?;
    if response.status() == 401 {
        if let Some(w) = web_sys::window() {
            let _ = w.location().set_href("/login");
        }
    }
    if !response.ok() {
        return Err(refusal(response.status()));
    }
    response.json().await.map_err(|e| e.to_string())
}

pub fn refusal(status: u16) -> String {
    match status {
        403 => t("Non hai il permesso di farlo.", "You may not do that."),
        404 => t("Non trovato.", "Not found."),
        409 => t("C'è già un calcolo in corso: aspetta che finisca.", "A computation is already running: wait for it."),
        413 => t("Troppo grande per il server.", "Too large for the server."),
        _ => t("Il server non ha accettato la richiesta.", "The server refused the request."),
    }
    .to_string()
}
