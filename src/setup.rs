//! The guided set-up: with no configuration the server opens a page on this computer only, with a one-time code,
//! where the administrator, the way in (this computer, the network, a domain, a proxy), PPG and the options are
//! chosen. What is chosen is kept in `config.json`.
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use axum::extract::{Form, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::get;
use axum::Router;
use serde::{Deserialize, Serialize};

use crate::store::{valid_name, Store};

pub const CONFIG: &str = "config.json";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// local (this computer), network (https with a certificate of its own), domain (Let's Encrypt), proxy.
    pub access: String,
    pub port: u16,
    pub domain: String,
    pub email: String,
    pub python: String,
    pub plugins: Option<PathBuf>,
    pub console: bool,
    pub assistant: bool,
    pub plugin_commands: bool,
    pub import_folder: Option<PathBuf>,
    /// Start when the person signs in to the computer.
    pub autostart: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { access: "local".into(), port: 8090, domain: String::new(), email: String::new(), python: default_python(),
            plugins: None, console: false, assistant: false, plugin_commands: false, import_folder: None, autostart: false }
    }
}

impl Settings {
    pub fn load(data: &Path) -> Option<Settings> {
        serde_json::from_slice(&std::fs::read(data.join(CONFIG)).ok()?).ok()
    }

    pub fn save(&self, data: &Path) -> std::io::Result<()> {
        std::fs::write(data.join(CONFIG), serde_json::to_vec_pretty(self)?)
    }

    pub fn listen(&self) -> SocketAddr {
        let everyone = matches!(self.access.as_str(), "network" | "domain");
        SocketAddr::new(IpAddr::V4(if everyone { Ipv4Addr::UNSPECIFIED } else { Ipv4Addr::LOCALHOST }), self.port)
    }

    /// The address to type in the browser.
    pub fn address(&self) -> String {
        match self.access.as_str() {
            "network" => format!("https://{}:{}", local_address(), self.port),
            "domain" if self.port == 443 => format!("https://{}", self.domain),
            "domain" => format!("https://{}:{}", self.domain, self.port),
            "proxy" => format!("https://{}", self.domain),
            _ => format!("http://127.0.0.1:{}", self.port),
        }
    }
}

fn default_python() -> String {
    if cfg!(windows) { "python".into() } else { "python3".into() }
}

/// The address of this machine on its network (no packet is sent: only the route is asked).
pub fn local_address() -> IpAddr {
    std::net::UdpSocket::bind("0.0.0.0:0")
        .and_then(|s| s.connect("192.0.2.1:9").and_then(|()| s.local_addr()))
        .map_or(IpAddr::V4(Ipv4Addr::LOCALHOST), |a| a.ip())
}

/// Where the data of a server started without saying where are kept: the user's application folder.
pub fn home_data() -> PathBuf {
    let var = |n: &str| std::env::var_os(n).map(PathBuf::from);
    if cfg!(windows) {
        var("APPDATA").unwrap_or_default().join("ppg-server")
    } else if cfg!(target_os = "macos") {
        var("HOME").unwrap_or_default().join("Library/Application Support/ppg-server")
    } else {
        var("XDG_DATA_HOME").unwrap_or_else(|| var("HOME").unwrap_or_default().join(".local/share")).join("ppg-server")
    }
}

/// The plugin folder of a desktop PPG installed for this user, if there is one.
pub fn desktop_plugins() -> Option<PathBuf> {
    let var = |n: &str| std::env::var_os(n).map(PathBuf::from);
    let base = if cfg!(windows) {
        var("LOCALAPPDATA")?.join("pyarchinit-photogrammetry")
    } else if cfg!(target_os = "macos") {
        var("HOME")?.join("Library/Application Support/pyarchinit-photogrammetry")
    } else {
        var("XDG_DATA_HOME").unwrap_or_else(|| var("HOME").unwrap_or_default().join(".local/share")).join("pyarchinit-photogrammetry")
    };
    Some(base.join("plugins")).filter(|p| p.is_dir())
}

pub fn has_ppg(python: &str) -> bool {
    Command::new(python).args(["-c", "import pyarchinit_photogrammetry"]).output().is_ok_and(|o| o.status.success())
}

fn run(command: &mut Command, what: &str) -> Result<(), String> {
    let done = command.output().map_err(|e| format!("{what}: {e}"))?;
    if done.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&done.stderr);
    let tail: Vec<&str> = said.lines().rev().take(8).collect();
    Err(format!("{what}: {}", tail.into_iter().rev().collect::<Vec<_>>().join("\n")))
}

/// `uv`, which brings Python and the packages: the one on the machine, or downloaded from its publisher.
fn uv(data: &Path) -> Result<PathBuf, String> {
    let name = if cfg!(windows) { "uv.exe" } else { "uv" };
    if Command::new(name).arg("--version").output().is_ok_and(|o| o.status.success()) {
        return Ok(name.into());
    }
    let target = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "aarch64-apple-darwin.tar.gz",
        ("macos", _) => "x86_64-apple-darwin.tar.gz",
        ("windows", "aarch64") => "aarch64-pc-windows-msvc.zip",
        ("windows", _) => "x86_64-pc-windows-msvc.zip",
        (_, "aarch64") => "aarch64-unknown-linux-gnu.tar.gz",
        _ => "x86_64-unknown-linux-gnu.tar.gz",
    };
    let tools = data.join("tools");
    std::fs::create_dir_all(&tools).map_err(|e| e.to_string())?;
    let archive = tools.join(format!("uv-{target}"));
    let address = format!("https://github.com/astral-sh/uv/releases/latest/download/uv-{target}");
    run(Command::new("curl").args(["-fsSL", "--proto", "=https", "-o"]).arg(&archive).arg(&address), "download of uv")?;
    // tar reads zip too on Windows
    run(Command::new("tar").arg("-xf").arg(&archive).arg("-C").arg(&tools), "unpacking uv")?;
    let _ = std::fs::remove_file(&archive);
    [tools.join(name), tools.join(format!("uv-{}", target.split('.').next().unwrap_or_default())).join(name)]
        .into_iter()
        .find(|p| p.is_file())
        .ok_or_else(|| "uv was not in the archive".into())
}

/// PPG in a Python of its own under the data folder; its interpreter.
pub fn install_ppg(data: &Path, say: &dyn Fn(&str)) -> Result<PathBuf, String> {
    let env = data.join("ppg-env");
    let python = env.join(if cfg!(windows) { "Scripts/python.exe" } else { "bin/python" });
    say("uv");
    let uv = uv(data)?;
    say("Python 3.12");
    if !python.is_file() {
        run(Command::new(&uv).args(["venv", "--python", "3.12"]).arg(&env), "Python")?;
    }
    say("pyarchinit-photogrammetry");
    run(Command::new(&uv).args(["pip", "install", "--python"]).arg(&python).arg("pyarchinit-photogrammetry[all]"), "PPG")?;
    Ok(python)
}

/// Every plugin of the index into `folder`.
fn install_plugins(python: &str, folder: &Path, say: &dyn Fn(&str)) -> Result<(), String> {
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let names = Command::new(python)
        .args(["-c", "from pyarchinit_photogrammetry.plugins import index\nprint('\\n'.join(e.name for e in index.fetch()))"])
        .output()
        .map_err(|e| e.to_string())?;
    if !names.status.success() {
        return Err("the plugin index cannot be read".into());
    }
    for name in String::from_utf8_lossy(&names.stdout).lines() {
        say(name);
        // one that does not install does not stop the others
        let _ = run(Command::new(python).args(["-m", "pyarchinit_photogrammetry.cli", "plugins", "install", name]).env("PPG_PLUGINS_DIR", folder), name);
    }
    Ok(())
}

#[derive(Default, Clone)]
struct Progress {
    steps: Vec<String>,
    error: Option<String>,
    done: Option<Settings>,
    working: bool,
}

pub struct Wizard {
    pub data: PathBuf,
    pub code: String,
    store: Arc<Store>,
    progress: Mutex<Progress>,
    /// Told the settings once they are written: the set-up server stops and the real one starts.
    over: tokio::sync::watch::Sender<Option<Settings>>,
}

impl Wizard {
    pub fn new(data: PathBuf, code: String, store: Arc<Store>) -> (Arc<Wizard>, tokio::sync::watch::Receiver<Option<Settings>>) {
        let (over, watch) = tokio::sync::watch::channel(None);
        (Arc::new(Wizard { data, code, store, progress: Mutex::default(), over }), watch)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Progress> {
        self.progress.lock().unwrap_or_else(|p| p.into_inner())
    }
}

#[derive(Deserialize)]
pub struct Asked {
    #[serde(default)]
    t: String,
    #[serde(default)]
    lang: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Answers {
    t: String,
    lang: String,
    name: String,
    password: String,
    again: String,
    access: String,
    port: String,
    domain: String,
    email: String,
    ppg: String,
    python: String,
    plugins: String,
    plugins_folder: String,
    console: Option<String>,
    assistant: Option<String>,
    plugin_commands: Option<String>,
    import_folder: String,
    autostart: Option<String>,
}

/// (Italian, English, Arabic) in the language of the page.
fn t(lang: &str, it: &'static str, en: &'static str, ar: &'static str) -> &'static str {
    match lang {
        "it" => it,
        "ar" => ar,
        _ => en,
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn language(asked: &str, headers: &HeaderMap) -> &'static str {
    let wanted = if asked.is_empty() { headers.get(header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok()).unwrap_or("") } else { asked };
    match wanted.get(..2) {
        Some("it") => "it",
        Some("ar") => "ar",
        _ => "en",
    }
}

const STYLE: &str = "body{font:16px/1.5 system-ui,sans-serif;margin:0;background:#f3f4f6;color:#1f2933}\
main{max-width:40rem;margin:2rem auto;padding:1.5rem 2rem;background:#fff;border:1px solid #d8dce2;border-radius:10px}\
h1{margin:.2rem 0 1rem;font-size:1.5rem}fieldset{border:1px solid #d8dce2;border-radius:8px;margin:0 0 1rem;padding:.6rem 1rem 1rem}\
legend{font-weight:600;padding:0 .4rem}label{display:block;margin:.6rem 0}label.tick{display:flex;gap:.5rem;align-items:flex-start}\
input[type=text],input[type=password],input[type=number],input[type=email]{display:block;width:100%;box-sizing:border-box;padding:.45rem .6rem;border:1px solid #c5cbd3;border-radius:6px;font:inherit}\
small{color:#5b6472;display:block}button{font:inherit;font-weight:600;background:#1d63c4;color:#fff;border:0;border-radius:6px;padding:.6rem 1.4rem;cursor:pointer}\
.error{color:#b42318;white-space:pre-wrap;border:1px solid #b42318;border-radius:6px;padding:.5rem .8rem}nav{text-align:end}nav a{margin-inline-start:.8rem}";

fn page(lang: &str, head: &str, body: &str) -> Response {
    let direction = if lang == "ar" { "rtl" } else { "ltr" };
    let html = format!("<!doctype html><html lang=\"{lang}\" dir=\"{direction}\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\">{head}<title>PPG web</title><style>{STYLE}</style></head><body><main>{body}</main></body></html>");
    (
        [
            (header::CONTENT_SECURITY_POLICY, "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'"),
            (header::CACHE_CONTROL, "no-store"),
            (header::REFERRER_POLICY, "same-origin"), // with "no-referrer" the browser sends "Origin: null" with the form
        ],
        Html(html),
    )
        .into_response()
}

fn form(wizard: &Wizard, lang: &str, error: &str) -> Response {
    let l = |it, en, ar| t(lang, it, en, ar);
    let code = escape(&wizard.code);
    let was = Settings::load(&wizard.data).unwrap_or_default();
    let python = if has_ppg(&was.python) { was.python.clone() } else { String::new() };
    let plugins = was.plugins.clone().or_else(desktop_plugins).map(|p| escape(&p.display().to_string())).unwrap_or_default();
    let languages: String = [("it", "Italiano"), ("en", "English"), ("ar", "العربية")]
        .iter()
        .map(|(c, n)| format!("<a href=\"/setup?t={code}&lang={c}\">{n}</a>"))
        .collect();
    let error = if error.is_empty() { String::new() } else { format!("<p class=\"error\" role=\"alert\">{}</p>", escape(error)) };
    let pick = |value: &str, it: &'static str, en: &'static str, ar: &'static str, note: &'static str| {
        let on = if was.access == value { "checked" } else { "" };
        format!("<label class=\"tick\"><input type=\"radio\" name=\"access\" value=\"{value}\" {on}><span>{}<small>{note}</small></span></label>", l(it, en, ar))
    };
    let access = [
        pick("local", "Solo su questo computer", "Only on this computer", "على هذا الحاسوب فقط", "http://127.0.0.1"),
        pick("network", "Nella rete locale, con https", "On the local network, with https", "على الشبكة المحلية مع https",
            l("Certificato creato qui: il browser chiederà di accettarlo una volta.", "A certificate made here: the browser asks to accept it once.", "شهادة تُنشأ هنا: سيطلب المتصفح قبولها مرة واحدة.")),
        pick("domain", "Su internet, con un dominio", "On the internet, with a domain", "على الإنترنت مع اسم نطاق",
            l("Certificato gratuito di Let's Encrypt, automatico. Il dominio deve puntare a questa macchina e la porta 443 deve essere raggiungibile.",
              "A free Let's Encrypt certificate, automatic. The domain must point to this machine and port 443 be reachable.",
              "شهادة Let's Encrypt مجانية وتلقائية. يجب أن يشير النطاق إلى هذا الجهاز وأن يكون المنفذ 443 متاحاً.")),
        pick("proxy", "Dietro un proxy che fa l'https", "Behind a proxy that does the https", "خلف وكيل يتولى https", "Caddy, nginx"),
    ]
    .concat();
    let checked = |on: bool| if on { "checked" } else { "" };
    let ppg_here = if python.is_empty() { "" } else { "checked" };
    let ppg_new = if python.is_empty() { "checked" } else { "" };
    let body = format!(
        "<nav>{languages}</nav><h1>{title}</h1>{error}<form method=\"post\" action=\"/setup\">\
<input type=\"hidden\" name=\"t\" value=\"{code}\"><input type=\"hidden\" name=\"lang\" value=\"{lang}\">\
<fieldset><legend>{admin}</legend><label>{uname}<input type=\"text\" name=\"name\" required pattern=\"[a-z0-9._\\-]+\" autocomplete=\"username\"></label>\
<label>{pass}<input type=\"password\" name=\"password\" minlength=\"10\" required autocomplete=\"new-password\"></label>\
<label>{again}<input type=\"password\" name=\"again\" minlength=\"10\" required autocomplete=\"new-password\"></label></fieldset>\
<fieldset><legend>{how}</legend>{access}<label>{port_l}<input type=\"number\" name=\"port\" value=\"{port}\" min=\"1\" max=\"65535\"><small>{port_n}</small></label>\
<label>{domain_l}<input type=\"text\" name=\"domain\" value=\"{domain}\" placeholder=\"rilievi.example.org\"></label>\
<label>{email_l}<input type=\"email\" name=\"email\" value=\"{email}\"></label></fieldset>\
<fieldset><legend>PPG</legend>\
<label class=\"tick\"><input type=\"radio\" name=\"ppg\" value=\"install\" {ppg_new}><span>{install}<small>{install_n}</small></span></label>\
<label class=\"tick\"><input type=\"radio\" name=\"ppg\" value=\"here\" {ppg_here}><span>{here}</span></label>\
<label>Python<input type=\"text\" name=\"python\" value=\"{python}\" placeholder=\"/path/to/python\"></label></fieldset>\
<fieldset><legend>Plugin</legend>\
<label class=\"tick\"><input type=\"radio\" name=\"plugins\" value=\"none\" {p_none}><span>{p_no}</span></label>\
<label class=\"tick\"><input type=\"radio\" name=\"plugins\" value=\"folder\" {p_folder}><span>{p_yes}</span></label>\
<label>{folder}<input type=\"text\" name=\"plugins_folder\" value=\"{plugins}\"></label>\
<label class=\"tick\"><input type=\"radio\" name=\"plugins\" value=\"download\"><span>{p_get}</span></label></fieldset>\
<fieldset><legend>{options}</legend><small>{danger}</small>\
<label class=\"tick\"><input type=\"checkbox\" name=\"console\" {console}><span>{console_l}</span></label>\
<label class=\"tick\"><input type=\"checkbox\" name=\"assistant\" {assistant}><span>{assistant_l}</span></label>\
<label class=\"tick\"><input type=\"checkbox\" name=\"plugin_commands\" {commands}><span>{commands_l}</span></label>\
<label>{import_l}<input type=\"text\" name=\"import_folder\" value=\"{import}\"></label></fieldset>\
<fieldset><legend>{start_l}</legend><label class=\"tick\"><input type=\"checkbox\" name=\"autostart\" {autostart}><span>{auto_l}<small>{auto_n}</small></span></label></fieldset>\
<button type=\"submit\">{go}</button></form>",
        title = l("Configura PPG web", "Set up PPG web", "إعداد PPG web"),
        admin = l("Amministratore", "Administrator", "المسؤول"),
        uname = l("Nome utente (lettere minuscole e numeri)", "User name (lower case letters and digits)", "اسم المستخدم (أحرف لاتينية صغيرة وأرقام)"),
        pass = l("Password (almeno 10 caratteri)", "Password (10 characters or more)", "كلمة المرور (10 أحرف على الأقل)"),
        again = l("Ripeti la password", "The password again", "أعد كتابة كلمة المرور"),
        how = l("Come ci si accede", "How it is reached", "طريقة الوصول"),
        port_l = l("Porta", "Port", "المنفذ"),
        port_n = l("Con un dominio la porta di solito è 443.", "With a domain the port is usually 443.", "مع اسم النطاق يكون المنفذ عادةً 443."),
        port = was.port,
        domain_l = l("Dominio (per internet o proxy)", "Domain (internet or proxy)", "اسم النطاق (للإنترنت أو الوكيل)"),
        domain = escape(&was.domain),
        email_l = l("Email per gli avvisi del certificato (facoltativa)", "E-mail for notices about the certificate (optional)", "البريد الإلكتروني لإشعارات الشهادة (اختياري)"),
        email = escape(&was.email),
        install = l("Installa PPG per me", "Install PPG for me", "ثبّت PPG نيابة عني"),
        install_n = l("Scarica Python e PPG nella cartella del server: servono internet, qualche GB e alcuni minuti.",
            "Downloads Python and PPG into the server's folder: needs the internet, a few GB and some minutes.",
            "ينزّل Python و PPG داخل مجلد الخادم: يحتاج إلى الإنترنت وبضعة غيغابايت وعدة دقائق."),
        here = l("Usa il Python che ha già PPG", "Use the Python that already has PPG", "استخدم Python المثبت عليه PPG"),
        python = escape(&python),
        p_none = checked(was.plugins.is_none() && plugins.is_empty()),
        p_folder = checked(!plugins.is_empty()),
        p_no = l("Senza plugin", "No plugins", "بدون إضافات"),
        p_yes = l("Usa quelli di questa cartella", "Use those of this folder", "استخدم إضافات هذا المجلد"),
        p_get = l("Scarica tutti i plugin", "Download every plugin", "نزّل كل الإضافات"),
        folder = l("Cartella dei plugin", "Plugin folder", "مجلد الإضافات"),
        options = l("Opzioni avanzate", "Advanced options", "خيارات متقدمة"),
        danger = l("Chi le usa (solo amministratori) può fare su questa macchina quello che faresti tu.",
            "Whoever uses these (administrators only) can do on this machine what you could.",
            "من يستخدمها (المسؤولون فقط) يستطيع أن يفعل على هذا الجهاز ما تستطيع أنت فعله."),
        console = checked(was.console),
        assistant = checked(was.assistant),
        commands = checked(was.plugin_commands),
        console_l = l("Console Python", "Python console", "وحدة تحكم Python"),
        assistant_l = l("Assistente e Jarvis (con le chiavi di questa macchina)", "Assistant and Jarvis (with the keys of this machine)", "المساعد و Jarvis (بمفاتيح هذا الجهاز)"),
        commands_l = l("Comandi ppg e dei plugin come moduli", "ppg and plugin commands as forms", "أوامر ppg والإضافات على شكل نماذج"),
        import_l = l("Cartella da cui importare progetti (facoltativa)", "Folder to import projects from (optional)", "مجلد لاستيراد المشاريع منه (اختياري)"),
        import = was.import_folder.map(|p| escape(&p.display().to_string())).unwrap_or_default(),
        go = l("Salva e avvia", "Save and start", "احفظ وشغّل"),
        start_l = l("Avvio", "Start", "التشغيل"),
        autostart = checked(was.autostart),
        auto_l = l("Avvia PPG web quando accedo al computer", "Start PPG web when I sign in to the computer", "شغّل PPG web عند تسجيل دخولي إلى الحاسوب"),
        auto_n = l("Vale dal prossimo accesso; si toglie rifacendo la configurazione.", "From the next sign-in on; run the set-up again to turn it off.", "يسري ابتداءً من تسجيل الدخول التالي؛ أعد الإعداد لإيقافه."),
    );
    page(lang, "", &body)
}

fn allowed(wizard: &Wizard, code: &str) -> bool {
    // the same time whatever differs
    code.len() == wizard.code.len() && code.bytes().zip(wizard.code.bytes()).fold(0, |d, (a, b)| d | (a ^ b)) == 0
}

async fn show(State(wizard): State<Arc<Wizard>>, Query(asked): Query<Asked>, headers: HeaderMap) -> Response {
    if !allowed(&wizard, &asked.t) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let lang = language(&asked.lang, &headers);
    let progress = wizard.lock().clone();
    if let Some(error) = progress.error {
        wizard.lock().error = None;
        return form(&wizard, lang, &error);
    }
    if let Some(settings) = progress.done {
        let address = escape(&settings.address());
        let body = format!("<h1>{}</h1><p><a href=\"{address}\">{address}</a></p><p>{}</p>",
            t(lang, "Fatto. Il server è avviato", "Done. The server is running", "تم. الخادم يعمل الآن"),
            t(lang, "Lascia aperto il programma finché vuoi che il server risponda. Aspetta qualche secondo prima di aprire l'indirizzo.",
                "Keep the program open for as long as the server should answer. Wait a few seconds before opening the address.",
                "أبقِ البرنامج مفتوحاً ما دمت تريد أن يعمل الخادم. انتظر بضع ثوانٍ قبل فتح العنوان."));
        return page(lang, "", &body);
    }
    if progress.working {
        let body = format!("<h1>{}</h1><p>{}</p>", t(lang, "Installazione in corso...", "Installing...", "جارٍ التثبيت..."), escape(&progress.steps.join(" → ")));
        return page(lang, "<meta http-equiv=\"refresh\" content=\"3\">", &body);
    }
    form(&wizard, lang, "")
}

fn check(answers: &Answers, lang: &str) -> Result<Settings, &'static str> {
    let l = |it, en, ar| t(lang, it, en, ar);
    if !valid_name(&answers.name) {
        return Err(l("Il nome utente può avere solo lettere minuscole, numeri, punto, trattino.", "The user name may only have lower case letters, digits, dot, dash.", "يجب أن يتكون اسم المستخدم من أحرف لاتينية صغيرة وأرقام ونقطة وشرطة فقط."));
    }
    if answers.password.chars().count() < 10 {
        return Err(l("La password deve avere almeno 10 caratteri.", "The password needs 10 characters or more.", "يجب ألا تقل كلمة المرور عن 10 أحرف."));
    }
    if answers.password != answers.again {
        return Err(l("Le due password sono diverse.", "The two passwords differ.", "كلمتا المرور غير متطابقتين."));
    }
    if !["local", "network", "domain", "proxy"].contains(&answers.access.as_str()) {
        return Err(l("Scegli come ci si accede.", "Choose how it is reached.", "اختر طريقة الوصول."));
    }
    let port: u16 = answers.port.trim().parse().ok().filter(|p| *p > 0).ok_or(l("La porta non è valida.", "The port is not valid.", "المنفذ غير صالح."))?;
    let domain = answers.domain.trim().trim_start_matches("https://").trim_end_matches('/').to_string();
    let named = domain.contains('.') && domain.chars().all(|c| c.is_ascii_alphanumeric() || ".-".contains(c));
    if matches!(answers.access.as_str(), "domain" | "proxy") && !named {
        return Err(l("Scrivi il dominio, per esempio rilievi.example.org.", "Type the domain, for example surveys.example.org.", "اكتب اسم النطاق، مثلاً surveys.example.org."));
    }
    let folder = |text: &str| -> Option<PathBuf> { Some(text.trim()).filter(|p| !p.is_empty()).map(PathBuf::from) };
    let import_folder = folder(&answers.import_folder);
    if import_folder.as_ref().is_some_and(|p| !p.is_dir()) {
        return Err(l("La cartella da cui importare non esiste.", "The folder to import from is not there.", "مجلد الاستيراد غير موجود."));
    }
    let plugins = match answers.plugins.as_str() {
        "folder" => Some(folder(&answers.plugins_folder).filter(|p| p.is_dir()).ok_or(l("La cartella dei plugin non esiste.", "The plugin folder is not there.", "مجلد الإضافات غير موجود."))?),
        _ => None,
    };
    Ok(Settings {
        access: answers.access.clone(),
        port,
        domain,
        email: answers.email.trim().to_string(),
        python: answers.python.trim().to_string(),
        plugins,
        console: answers.console.is_some(),
        assistant: answers.assistant.is_some(),
        plugin_commands: answers.plugin_commands.is_some(),
        import_folder,
        autostart: answers.autostart.is_some(),
    })
}

/// The long part: what has to be installed, the plugins' copy, the administrator, the configuration.
fn carry_out(wizard: &Wizard, mut settings: Settings, answers: &Answers, lang: &str) -> Result<Settings, String> {
    let say = |step: &str| wizard.lock().steps.push(step.to_string());
    if answers.ppg == "install" {
        settings.python = install_ppg(&wizard.data, &say)?.display().to_string();
    } else if !has_ppg(&settings.python) {
        return Err(t(lang, "Quel Python non ha PPG (pyarchinit_photogrammetry).", "That Python does not have PPG (pyarchinit_photogrammetry).", "هذا الإصدار من Python لا يحتوي على PPG.").into());
    }
    let own = wizard.data.join("plugins");
    if answers.plugins == "download" {
        install_plugins(&settings.python, &own, &say)?;
        settings.plugins = Some(own);
    } else if let Some(from) = settings.plugins.clone() {
        // a copy of its own, without the data and settings of who uses the desktop program
        if from != own {
            say("plugin");
            copy_plugins(&from, &own).map_err(|e| format!("plugin: {e}"))?;
            settings.plugins = Some(own);
        }
    }
    say("admin");
    let made = if wizard.store.users().iter().any(|u| u.name == answers.name && u.admin) {
        wizard.store.set_password(&answers.name, &answers.password)
    } else {
        wizard.store.create_user(&answers.name, &answers.password, true)
    };
    made.map_err(|e| format!("{e:?}"))?;
    // only when asked, or to take away what was asked before
    if settings.autostart || Settings::load(&wizard.data).is_some_and(|was| was.autostart) {
        crate::autostart::set(&wizard.data, settings.autostart).map_err(|e| format!("autostart: {e}"))?;
    }
    settings.save(&wizard.data).map_err(|e| e.to_string())?;
    Ok(settings)
}

fn copy_plugins(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        let skipped = ["_data", "__pycache__", "state.json", ".updates"].iter().any(|s| name == *s);
        if skipped || entry.file_type()?.is_symlink() {
            continue;
        }
        if entry.file_type()?.is_dir() {
            copy_plugins(&entry.path(), &to.join(&name))?;
        } else {
            std::fs::copy(entry.path(), to.join(&name))?;
        }
    }
    Ok(())
}

async fn save(State(wizard): State<Arc<Wizard>>, headers: HeaderMap, Form(answers): Form<Answers>) -> Response {
    let same = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()).is_none_or(|origin| {
        let host = headers.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("");
        origin == format!("http://{host}")
    });
    if !allowed(&wizard, &answers.t) || !same {
        return StatusCode::NOT_FOUND.into_response();
    }
    let lang = language(&answers.lang, &headers);
    let settings = match check(&answers, lang) {
        Ok(s) => s,
        Err(why) => return form(&wizard, lang, why),
    };
    let next = Redirect::to(&format!("/setup?t={}&lang={lang}", wizard.code));
    {
        let mut progress = wizard.lock();
        if progress.working || progress.done.is_some() {
            return next.into_response();
        }
        *progress = Progress { working: true, ..Progress::default() };
    }
    let worker = wizard.clone();
    tokio::task::spawn_blocking(move || {
        let result = carry_out(&worker, settings, &answers, lang);
        let mut progress = worker.lock();
        progress.working = false;
        match result {
            Ok(done) => {
                progress.done = Some(done.clone());
                drop(progress);
                worker.over.send_replace(Some(done));
            }
            Err(why) => progress.error = Some(why),
        }
    });
    next.into_response()
}

pub fn routes(wizard: Arc<Wizard>) -> Router {
    Router::new()
        .route("/", get(|| async { (StatusCode::NOT_FOUND, "Open the address the program printed, with its code.") }))
        .route("/setup", get(show).post(save))
        .with_state(wizard)
}

/// A one-time code for the set-up page.
pub fn code() -> String {
    use rand::RngCore;
    let mut bytes = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Open an address in the person's browser.
pub fn open_browser(address: &str) {
    let mut command = if cfg!(windows) {
        let mut c = Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler");
        c
    } else if cfg!(target_os = "macos") {
        Command::new("open")
    } else {
        Command::new("xdg-open")
    };
    let _ = command.arg(address).spawn();
}
