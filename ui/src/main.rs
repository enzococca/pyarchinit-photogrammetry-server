//! PPG in the browser: the projects of the signed-in user, and for one of them the photos, the processing
//! steps (forms made from what the engine says of them), the progress and the results.
use std::collections::HashMap;

use gloo_net::http::Request;
use gloo_timers::future::TimeoutFuture;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Deserialize;
use serde_json::{json, Value};
use web_sys::wasm_bindgen::JsCast;

#[derive(Clone, Deserialize)]
struct Command {
    id: String,
    it: String,
    en: String,
    params: Vec<Param>,
}

#[derive(Clone, Deserialize)]
struct Param {
    name: String,
    it: String,
    en: String,
    kind: String,
    #[serde(default)]
    choices: Vec<String>,
    default: Value,
}

#[derive(Clone, Default, Deserialize)]
struct Job {
    running: bool,
    command: String,
    fraction: f64,
    log: Vec<String>,
    outcome: Option<String>,
    error: Option<String>,
}

#[derive(Clone, Deserialize)]
struct Project {
    title: String,
    role: String,
    status: Status,
    job: Job,
    site: bool,
}

#[derive(Clone, Deserialize)]
struct Status {
    photos: u32,
    aligned: u32,
    products: Vec<String>,
}

#[derive(Clone, Deserialize)]
struct Listed {
    slug: String,
    title: String,
}

fn italian() -> bool {
    web_sys::window().and_then(|w| w.navigator().language()).is_some_and(|l| l.starts_with("it"))
}

fn t(it: &'static str, en: &'static str) -> &'static str {
    if italian() {
        it
    } else {
        en
    }
}

fn pick(it: &str, en: &str) -> String {
    if italian() { it } else { en }.to_string()
}

/// The project in the address: `/app/#name`.
fn chosen() -> String {
    let hash = web_sys::window().and_then(|w| w.location().hash().ok()).unwrap_or_default();
    hash.trim_start_matches('#').to_string()
}

async fn fetch<T: serde::de::DeserializeOwned>(path: &str) -> Result<T, String> {
    let response = Request::get(path).send().await.map_err(|e| e.to_string())?;
    if response.status() == 401 {
        if let Some(w) = web_sys::window() {
            let _ = w.location().set_href("/login");
        }
    }
    if !response.ok() {
        return Err(format!("{} {}", response.status(), response.status_text()));
    }
    response.json().await.map_err(|e| e.to_string())
}

fn refusal(status: u16) -> String {
    match status {
        403 => t("Non hai il permesso.", "You may not do that."),
        409 => t("C'e' gia' un calcolo in corso su questo progetto.", "This project already has a computation running."),
        413 => t("Troppo grande.", "Too large."),
        400 => t("Il server non ha accettato la richiesta.", "The server refused the request."),
        _ => t("Qualcosa e' andato storto.", "Something went wrong."),
    }
    .to_string()
}

#[component]
fn App() -> impl IntoView {
    let slug = chosen();
    view! {
        <header>
            <b>"PPG web"</b>
            <a href="/projects">{t("Progetti", "Projects")}</a>
            <a href="/account">{t("Il mio account", "My account")}</a>
        </header>
        {if slug.is_empty() { view! { <Projects/> }.into_any() } else { view! { <Workspace slug=slug/> }.into_any() }}
    }
}

#[component]
fn Projects() -> impl IntoView {
    let list = RwSignal::new(Vec::<Listed>::new());
    spawn_local(async move {
        if let Ok(found) = fetch("/app/api/projects").await {
            list.set(found);
        }
    });
    view! {
        <main><section>
            <h2>{t("I miei progetti", "My projects")}</h2>
            <ul>{move || list.get().into_iter().map(|p| view! {
                <li><a href=format!("#{}", p.slug) on:click=|_| {
                    spawn_local(async {
                        TimeoutFuture::new(0).await;
                        if let Some(w) = web_sys::window() { let _ = w.location().reload(); }
                    })
                }>{p.title}</a></li>
            }).collect_view()}</ul>
        </section></main>
    }
}

#[component]
fn Workspace(slug: String) -> impl IntoView {
    let project = RwSignal::new(None::<Project>);
    let commands = RwSignal::new(Vec::<Command>::new());
    let job = RwSignal::new(Job::default());
    let note = RwSignal::new(String::new());
    let values = RwSignal::new(HashMap::<(String, String), String>::new());
    let base = format!("/app/api/p/{slug}");
    let base = StoredValue::new(base);
    let slug = StoredValue::new(slug);

    let reload = move || {
        spawn_local(async move {
            match fetch::<Project>(&base.get_value()).await {
                Ok(p) => {
                    job.set(p.job.clone());
                    project.set(Some(p));
                }
                Err(e) => note.set(e),
            }
        })
    };
    reload();
    spawn_local(async move {
        if let Ok(found) = fetch("/app/api/commands").await {
            commands.set(found);
        }
    });
    // follow the job while the page is open
    spawn_local(async move {
        loop {
            TimeoutFuture::new(1000).await;
            if job.get_untracked().running {
                if let Ok(now) = fetch::<Job>(&format!("{}/job", base.get_value())).await {
                    let over = !now.running;
                    job.set(now);
                    if over {
                        reload();
                    }
                }
            }
        }
    });

    let after = move |result: Result<gloo_net::http::Response, gloo_net::Error>| match result {
        Ok(r) if r.ok() => {
            note.set(String::new());
            job.update(|j| {
                j.running = true;
                j.outcome = None;
                j.log.clear();
                j.fraction = 0.0;
            });
        }
        Ok(r) => note.set(refusal(r.status())),
        Err(e) => note.set(e.to_string()),
    };

    let run = move |command: Command| {
        let mut params = serde_json::Map::new();
        for p in &command.params {
            let typed = values.get_untracked().get(&(command.id.clone(), p.name.clone())).cloned();
            match typed {
                Some(v) if p.kind == "choice" => {
                    params.insert(p.name.clone(), json!(v));
                }
                Some(v) => {
                    if let Ok(n) = v.replace(',', ".").parse::<f64>() {
                        params.insert(p.name.clone(), json!(n));
                    }
                }
                None => {}
            }
        }
        spawn_local(async move {
            let url = format!("{}/run/{}", base.get_value(), command.id);
            match Request::post(&url).json(&Value::Object(params)) {
                Ok(request) => after(request.send().await),
                Err(e) => note.set(e.to_string()),
            }
        });
    };

    let upload = move |event: web_sys::Event| {
        let Some(input) = event.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok()) else { return };
        let (Some(files), Ok(form)) = (input.files(), web_sys::FormData::new()) else { return };
        for k in 0..files.length() {
            if let Some(file) = files.get(k) {
                let _ = form.append_with_blob_and_filename("photos", &file, &file.name());
            }
        }
        note.set(t("Carico le foto...", "Uploading the photos...").to_string());
        spawn_local(async move {
            match Request::post(&format!("{}/photos", base.get_value())).body(form) {
                Ok(request) => after(request.send().await),
                Err(e) => note.set(e.to_string()),
            }
            input.set_value("");
        });
    };

    let cancel = move |_| {
        spawn_local(async move {
            let _ = Request::post(&format!("{}/cancel", base.get_value())).send().await;
        })
    };

    let editor = move || project.get().is_some_and(|p| p.role == "editor");
    let running = move || job.get().running;
    let name_of = move |id: &str| {
        if id == "add" {
            return t("Aggiunta foto", "Adding photos").to_string();
        }
        commands.get().iter().find(|c| c.id == id).map(|c| pick(&c.it, &c.en)).unwrap_or_else(|| id.to_string())
    };

    view! {
        <main>
            <div>
                <section>
                    <h2>{move || project.get().map(|p| p.title).unwrap_or_default()}</h2>
                    {move || project.get().map(|p| view! {
                        <p>{t("Foto", "Photos")} ": " {p.status.photos} " · " {t("allineate", "aligned")} ": " {p.status.aligned}</p>
                    })}
                    <Show when=editor>
                        <label>{t("Aggiungi foto", "Add photos")} <br/>
                            <input type="file" multiple accept=".jpg,.jpeg,.png,.tif,.tiff,.dng" disabled=running on:change=upload/>
                        </label>
                    </Show>
                </section>
                <Show when=editor>
                    <section>
                        <h2>{t("Elaborazione", "Processing")}</h2>
                        <For each=move || commands.get() key=|c| c.id.clone() let:command>
                            {
                                let id = command.id.clone();
                                let fields = command.params.iter().map(|p| {
                                    let key = (id.clone(), p.name.clone());
                                    let set = move |v: String| values.update(|all| { all.insert(key.clone(), v); });
                                    let label = pick(&p.it, &p.en);
                                    if p.kind == "choice" {
                                        let chosen = p.default.as_str().unwrap_or_default().to_string();
                                        let options = p.choices.iter().map(|c| view! {
                                            <option value=c.clone() selected={*c == chosen}>{c.clone()}</option>
                                        }).collect_view();
                                        view! { <label>{label} " " <select on:change=move |e| set(event_target_value(&e))>{options}</select></label> }.into_any()
                                    } else {
                                        view! { <label>{label} " " <input size="7" inputmode="decimal" placeholder="auto"
                                                on:input=move |e| set(event_target_value(&e))/></label> }.into_any()
                                    }
                                }).collect_view();
                                let title = pick(&command.it, &command.en);
                                let this = command.clone();
                                view! {
                                    <div class="step">
                                        <button id=format!("run-{}", id) disabled=running on:click=move |_| run(this.clone())>{title}</button>
                                        {fields}
                                    </div>
                                }
                            }
                        </For>
                    </section>
                </Show>
            </div>
            <div>
                <section>
                    <h2>{t("Calcolo", "Computation")}</h2>
                    <p class="error">{move || note.get()}</p>
                    {move || {
                        let j = job.get();
                        if j.command.is_empty() && !j.running {
                            return view! { <p>{t("Niente in corso.", "Nothing running.")}</p> }.into_any();
                        }
                        let outcome = match j.outcome.as_deref() {
                            Some("done") => view! { <p class="ok">{t("Fatto.", "Done.")}</p> }.into_any(),
                            Some("cancelled") => view! { <p>{t("Annullato.", "Cancelled.")}</p> }.into_any(),
                            Some(_) => view! { <p class="error">{j.error.clone().unwrap_or_default()}</p> }.into_any(),
                            None => view! { <p>{format!("{:.0}%", j.fraction * 100.0)}</p> }.into_any(),
                        };
                        view! {
                            <p><b>{name_of(&j.command)}</b></p>
                            <Show when=running><progress max="1" value=j.fraction></progress></Show>
                            {outcome}
                            <pre>{j.log.join("\n")}</pre>
                        }.into_any()
                    }}
                    <Show when=move || running() && editor()>
                        <button on:click=cancel>{t("Annulla", "Cancel")}</button>
                    </Show>
                </section>
                <section>
                    <h2>{t("Risultati", "Results")}</h2>
                    {move || project.get().map(|p| {
                        let views = p.site.then(|| view! {
                            <p><a href=format!("/p/{}/site/", slug.get_value()) target="_self">{t("Apri le viste (pianta e 3D)", "Open the views (plan and 3D)")}</a></p>
                        });
                        let downloads = (p.role == "editor").then(|| p.status.products.iter().map(|name| view! {
                            <li><a href=format!("{}/download/{}", base.get_value(), name) download>{name.clone()}</a></li>
                        }).collect_view());
                        view! { {views} <ul>{downloads}</ul> }
                    })}
                </section>
            </div>
        </main>
    }
}

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(App);
}
