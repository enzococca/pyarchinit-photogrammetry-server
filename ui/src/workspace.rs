//! The workspace of a project, laid out as the desktop program: workflow toolbar, project tree and
//! references on the left, the views in the middle, photos and log below, the status bar.
use std::collections::{HashMap, HashSet};

use gloo_net::http::Request;
use gloo_timers::future::TimeoutFuture;
use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::{json, Value};
use web_sys::wasm_bindgen::JsCast;

use crate::api::{label, language, set_language, fetch, italian, refusal, t, Command, Job, Marker, Project};
use crate::photo::{markers_over, Canvas, Tool};
use crate::desk::{Desk, DeskPage, DeskPanel};
use crate::search::{Entry, Found, Search};
use crate::plan::PlanView;
use crate::units::{Matrix, Units};
use crate::layers::Layers;
use crate::split::{stored, Split};
use crate::plugins::PluginForm;
use crate::Icon;

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Model,
    Plan,
    Photo,
    Draw,
}

/// The steps of the toolbar, in the order of the work: command, icon, stage colour; "" separates.
const STEPS: [(&str, &str, &str); 11] = [
    ("detect", "markers", "violet"),
    ("align", "align", "teal"),
    ("optimize", "optimize", "teal"),
    ("georef", "georef", "indigo"),
    ("", "", ""),
    ("dense", "dense", "green"),
    ("mesh", "mesh", "orange"),
    ("texture", "texture", "pink"),
    ("", "", ""),
    ("dem", "dem", "brown"),
    ("ortho", "ortho", "amber"),
];

/// What a step still needs, in words; None when it can start.
fn missing(id: &str, p: &Project) -> Option<&'static str> {
    let has = |name: &str| p.status.products.iter().any(|n| n == name);
    let aligned = p.status.cameras.iter().any(|c| c.aligned);
    let need = |ok: bool, what: &'static str| (!ok).then_some(what);
    match id {
        "detect" => need(!p.status.cameras.is_empty(), t("servono le foto", "add photos first")),
        "align" => need(p.status.cameras.len() > 1, t("servono almeno due foto", "add at least two photos")),
        "georef" => need(!p.status.markers.is_empty(), t("servono marker con coordinate o una barra di scala", "add markers with coordinates or a scale bar")),
        "optimize" | "dense" => need(aligned, t("prima allinea le foto", "align the photos first")),
        "mesh" | "dem" => need(has("point_cloud"), t("prima costruisci la nuvola densa", "build the dense cloud first")),
        "texture" => need(has("model"), t("prima costruisci il modello", "build the model first")),
        "ortho" => need(has("dem"), t("prima costruisci il DEM", "build the DEM first")),
        _ => None,
    }
}

fn product(name: &str) -> (&'static str, &'static str, String) {
    let (icon, colour, it, en) = match name {
        "tie_points" => ("align", "teal", "Punti di legame", "Tie points"),
        "point_cloud" => ("dense", "green", "Nuvola densa", "Dense cloud"),
        "model" => ("mesh", "orange", "Modello 3D", "3D model"),
        "model_textured" => ("texture", "pink", "Modello con texture", "Textured model"),
        "dem" => ("dem", "brown", "DEM", "DEM"),
        "orthomosaic" => ("ortho", "amber", "Ortofoto", "Orthomosaic"),
        _ => return ("chunk", "slate", name.to_string()),
    };
    (icon, colour, t(it, en).to_string())
}

/// Whether the page can show a document of this name.
fn shown(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, e)| ["pdf", "svg", "html", "txt", "csv", "json", "geojson", "png", "jpg", "jpeg"].contains(&e.to_ascii_lowercase().as_str()))
}

#[component]
pub fn Workspace(slug: String) -> impl IntoView {
    let project = RwSignal::new(None::<Project>);
    let commands = RwSignal::new(Vec::<Command>::new());
    let job = RwSignal::new(Job::default());
    let note = RwSignal::new(String::new());
    let dialog = RwSignal::new(None::<Command>);
    let tab = RwSignal::new(Tab::Model);
    let camera = RwSignal::new(None::<u64>);
    let tool = RwSignal::new(Tool::Pan);
    // left side: 0 workspace, 1 reference, 2 layers, 3 PyArchInit
    let side = RwSignal::new(0u8);
    // the sizes of the panels, kept by the browser
    let left = RwSignal::new(stored("ppg.left", 320.0));
    let dock = RwSignal::new(stored("ppg.dock", 178.0));
    let hidden = RwSignal::new(HashSet::<String>::new());
    let batch = RwSignal::new(false);
    let imports = RwSignal::new(None::<Vec<String>>);
    let gis = RwSignal::new(false);
    let matrix = RwSignal::new(false);
    // the plugins' windows, for who may have them
    let windows = RwSignal::new(false);
    let right = RwSignal::new(stored("ppg.right", 440.0));
    // what this server and this user have beyond the steps
    let extras = RwSignal::new((false, false, false));
    let plugins = RwSignal::new(None::<Vec<(String, String)>>);
    let asking = RwSignal::new(false);
    let menu = RwSignal::new(false);
    // the document shown over the page
    let viewing = RwSignal::new(None::<String>);
    let typed = RwSignal::new((String::new(), String::new()));
    // the panel at the bottom: 0 photos, 1 log, 2 console, 3 assistant
    let below = RwSignal::new(0u8);
    // console and assistant: given by the server, opened once and kept
    let given = RwSignal::new((false, false));
    let opened = RwSignal::new((false, false));
    let upload = NodeRef::<html::Input>::new();
    let base = StoredValue::new(format!("/app/api/p/{slug}"));
    let slug = StoredValue::new(slug);

    let reload = move || {
        spawn_local(async move {
            match fetch::<Project>(&base.get_value()).await {
                Ok(p) => {
                    // a section, a report or a volume just made is shown at once
                    if matches!(p.job.command.as_str(), "section" | "report" | "volume") && p.job.outcome.as_deref() == Some("done") {
                        let before = project.with_untracked(|q| q.as_ref().map(|q| q.status.documents.clone()));
                        if let Some(before) = before {
                            if let Some(new) = p.status.documents.iter().find(|d| !before.contains(d) && shown(d)) {
                                viewing.set(Some(new.clone()));
                            }
                        }
                    }
                    job.set(p.job.clone());
                    let gone = camera.get_untracked().is_none_or(|k| !p.status.cameras.iter().any(|c| c.key == k));
                    if gone {
                        tool.set(Tool::Pan);
                        camera.set(p.status.cameras.first().map(|c| c.key));
                        if p.view == 0 && !p.status.cameras.is_empty() {
                            tab.set(Tab::Photo);
                        }
                    }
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
    spawn_local(async move {
        if let Ok(me) = fetch::<Value>("/app/api/me").await {
            extras.set((me["plugins"] == true, me["assistant"] == true, me["import"] == true));
            windows.set(me["desk"] == true);
            given.set((me["console"] == true, me["desk_assistant"] == true));
        }
    });
    let alive = StoredValue::new(true);
    spawn_local(async move {
        let mut idle = 0;
        loop {
            TimeoutFuture::new(700).await;
            if alive.try_get_value().is_none() {
                break;
            }
            idle += 1;
            // someone else may have started a step: looked at now and then
            if !job.get_untracked().running && idle % 7 == 0 {
                if let Ok(now) = fetch::<Job>(&format!("{}/job", base.get_value())).await {
                    let before = job.get_untracked();
                    if now.running || now.command != before.command || now.outcome != before.outcome {
                        job.set(now);
                        reload();
                    }
                }
            }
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

    let editor = Memo::new(move |_| project.with(|p| p.as_ref().is_some_and(|p| p.role == "editor")));
    let running = Memo::new(move |_| job.with(|j| j.running));
    let locked = Signal::derive(move || !editor.get() || running.get());
    let sam = Signal::derive(move || project.with(|p| p.as_ref().and_then(|p| p.status.sam.clone())));
    let contours = Signal::derive(move || project.with(|p| p.as_ref().and_then(|p| p.status.contours.clone())));
    let free = Signal::derive(move || project.with(|p| p.as_ref().map(|p| p.status.drawings.clone()).unwrap_or_default()));
    let database = Signal::derive(move || project.with(|p| p.as_ref().and_then(|p| p.status.pyarchinit.clone())));
    let started = move |command: String, result: Result<gloo_net::http::Response, gloo_net::Error>| match result {
        Ok(r) if r.ok() => {
            note.set(String::new());
            job.set(Job { running: true, command, ..Job::default() });
        }
        Ok(r) => note.set(refusal(r.status())),
        Err(e) => note.set(e.to_string()),
    };
    // every change of the project is a command of the engine, a step or an edit by hand
    let run = move |id: &'static str, mut params: Value| {
        const ON_CHUNK: [&str; 10] = ["marker_add", "marker_place", "marker_unplace", "marker_reference", "marker_remove", "scalebar", "section", "pa_draw", "line_add", "sam"];
        const MORE_ON_CHUNK: [&str; 5] = ["free_add", "spot", "free_remove", "crop", "photo_enable"];
        const SHAPES: [&str; 2] = ["free_reshape", "pa_reshape"];
        let active = project.with_untracked(|p| p.as_ref().and_then(|p| p.status.chunks.iter().find(|c| c.active).map(|c| c.key)));
        if let (true, Some(chunk), Some(map)) = (ON_CHUNK.contains(&id) || MORE_ON_CHUNK.contains(&id) || SHAPES.contains(&id), active, params.as_object_mut()) {
            map.insert("chunk".into(), json!(chunk));
        }
        spawn_local(async move {
            match Request::post(&format!("{}/run/{id}", base.get_value())).json(&params) {
                Ok(request) => started(id.to_string(), request.send().await),
                Err(e) => note.set(e.to_string()),
            }
        });
    };
    let start = move |id: String, params: Value| {
        spawn_local(async move {
            match Request::post(&format!("{}/run/{id}", base.get_value())).json(&params) {
                Ok(request) => started(id.clone(), request.send().await),
                Err(e) => note.set(e.to_string()),
            }
        });
    };

    let command = Callback::new(move |(id, params): (&'static str, Value)| {
        if running.get_untracked() {
            note.set(refusal(409));
        } else {
            run(id, params);
        }
    });

    let send_photos = move |event: web_sys::Event| {
        let Some(input) = event.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok()) else { return };
        let (Some(files), Ok(form)) = (input.files(), web_sys::FormData::new()) else { return };
        for k in 0..files.length() {
            if let Some(file) = files.get(k) {
                let _ = form.append_with_blob_and_filename("photos", &file, &file.name());
            }
        }
        job.set(Job { running: true, command: "upload".into(), ..Job::default() });
        spawn_local(async move {
            let result = match Request::post(&format!("{}/photos", base.get_value())).body(form) {
                Ok(request) => request.send().await,
                Err(e) => Err(e),
            };
            if !matches!(&result, Ok(r) if r.ok()) {
                job.set(Job::default());
            }
            started("add".into(), result);
            input.set_value("");
        });
    };

    let markers = Signal::derive(move || project.with(|p| p.as_ref().map(|p| p.status.markers.clone()).unwrap_or_default()));
    let cameras = Memo::new(move |_| {
        project.with(|p| p.as_ref().map(|p| p.status.cameras.iter().map(|c| (c.key, c.label.clone(), c.aligned, c.thumb.clone())).collect::<Vec<_>>()).unwrap_or_default())
    });
    let view_version = Memo::new(move |_| project.with(|p| p.as_ref().map_or(0, |p| p.view)));
    let name_of = move |id: &str| match id {
        "upload" => t("Carico le foto", "Uploading the photos").to_string(),
        "add" => t("Leggo le foto", "Reading the photos").to_string(),
        "" => String::new(),
        _ if id.starts_with("marker") || id.starts_with("pa_") || id.starts_with("free_") || id == "spot" || id == "photo_enable" || id == "scalebar" || id == "import_reference" => t("Salvo", "Saving").to_string(),
        "section" => t("Sezione", "Section").to_string(),
        "line_add" => t("Salvo", "Saving").to_string(),
        "sam" => t("SAM cerca il contorno", "SAM is looking for the outline").to_string(),
        "report" => t("Report", "Report").to_string(),
        "batch" => t("Batch", "Batch").to_string(),
        "undo" => t("Annulla", "Undo").to_string(),
        "chunk_align" => t("Allineo i chunk", "Aligning the chunks").to_string(),
        "chunk_merge" => t("Unisco i chunk", "Merging the chunks").to_string(),
        "import" | "import_project" => t("Importo il progetto", "Importing the project").to_string(),
        "plugin" => t("Plugin", "Plugins").to_string(),
        "ask" => t("Assistente", "Assistant").to_string(),
        _ => commands.get().iter().find(|c| c.id == id).map(|c| label(&c.it, &c.en)).unwrap_or_else(|| id.to_string()),
    };

    let place = Callback::new(move |(x, y): (f64, f64)| {
        if running.get_untracked() {
            note.set(refusal(409));
            return;
        }
        let Some(cam) = camera.get_untracked() else { return };
        match tool.get_untracked() {
            Tool::New => {
                let used: Vec<String> = markers.get_untracked().iter().map(|m| m.label.clone()).collect();
                let label = (1..).map(|n| format!("M{n}")).find(|l| !used.contains(l)).unwrap_or_default();
                run("marker_add", json!({"label": label, "camera": cam, "x": x, "y": y}));
                tool.set(Tool::Pan);
            }
            Tool::Place(marker) => run("marker_place", json!({"marker": marker, "camera": cam, "x": x, "y": y})),
            Tool::Pan => {}
        }
    });

    let toolbar = move || {
        let p = project.get();
        STEPS.iter().map(|(id, icon, colour)| {
            if id.is_empty() {
                return view! { <hr/> }.into_any();
            }
            let command = commands.get().into_iter().find(|c| c.id == *id);
            let label = command.as_ref().map(|c| label(&c.it, &c.en)).unwrap_or_default();
            let lack = p.as_ref().and_then(|p| missing(id, p));
            let title = lack.map_or(label.clone(), |w| format!("{label}: {w}"));
            view! {
                <button id=format!("run-{id}") title=title aria-label=label.clone()
                    disabled=move || running.get() || lack.is_some() || !editor.get()
                    on:click=move |_| dialog.set(command.clone())>
                    <Icon name=icon colour=colour/>
                    <span class="word">{label.clone()}</span>
                </button>
            }.into_any()
        }).collect_view()
    };

    let add_file = NodeRef::<html::Input>::new();
    let send_file = move |event: web_sys::Event| {
        let Some(input) = event.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok()) else { return };
        let Some(file) = input.files().and_then(|f| f.get(0)) else { return };
        // the server takes plain names only
        let name: String = file.name().chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' }).collect();
        spawn_local(async move {
            let sent = match Request::put(&format!("{}/document/{name}", base.get_value())).body(file) {
                Ok(request) => request.send().await,
                Err(e) => Err(e),
            };
            match sent {
                Ok(r) if r.ok() => reload(),
                Ok(r) => note.set(refusal(r.status())),
                Err(e) => note.set(e.to_string()),
            }
            input.set_value("");
        });
    };

    let tree = move || {
        let Some(p) = project.get() else { return ().into_any() };
        let aligned = p.status.cameras.iter().filter(|c| c.aligned).count();
        let photos = format!("{} ({}/{} {})", t("Foto", "Photos"), aligned, p.status.cameras.len(), t("allineate", "aligned"));
        let can = p.role == "editor";
        view! {
            <div class="tree">
                {p.status.chunks.iter().filter(|c| !c.active).map(|c| {
                    let key = c.key;
                    view! {
                        <div class="leaf other">
                            <button on:click=move |_| { camera.set(None); command.run(("chunk_select", json!({"chunk": key}))); }><Icon name="chunk" colour="slate"/>{c.label.clone()}</button>
                            <span class="grow"></span>
                            {can.then(|| view! { <button title=t("Elimina il chunk", "Delete the chunk") on:click=move |_| {
                                if web_sys::window().and_then(|w| w.confirm_with_message(t("Eliminare il chunk e i suoi risultati?", "Delete the chunk and its results?")).ok()) == Some(true) {
                                    command.run(("chunk_remove", json!({"chunk": key})));
                                }
                            }><Icon name="delete" colour="red"/></button> })}
                        </div>
                    }
                }).collect_view()}
                <details open>
                    <summary><span class="chev"><Icon name="chevron"/></span><Icon name="chunk" colour="slate"/>
                        <b>{p.status.chunks.iter().find(|c| c.active).map(|c| c.label.clone()).unwrap_or_else(|| "Chunk 1".into())}</b></summary>
                    <div class="leaf"><Icon name="photos" colour="blue"/><span class="grow">{photos}</span></div>
                    <details>
                        <summary><span class="chev"><Icon name="chevron"/></span><Icon name="marker" colour="indigo"/>
                            {format!("Marker ({})", p.status.markers.len())}</summary>
                        {p.status.markers.iter().map(|m| {
                            let count = m.projections.len();
                            view! { <div class="leaf"><span class="grow">{m.label.clone()}</span><span class="dim">{count} " " {t("foto", "photos")}</span></div> }
                        }).collect_view()}
                    </details>
                    {p.status.products.iter().map(|name| {
                        let (icon, colour, label) = product(name);
                        let href = format!("{}/download/{name}", base.get_value());
                        view! {
                            <div class="leaf">
                                <Icon name=icon colour=colour/><span class="grow">{label}</span>
                                {can.then(|| view! { <a href=href download title=t("Scarica", "Download")><Icon name="download"/></a> })}
                            </div>
                        }
                    }).collect_view()}
                </details>
                {can.then(|| view! { <button id="chunk-add" on:click=move |_| {
                    let n = project.get_untracked().map_or(1, |p| p.status.chunks.len()) + 1;
                    camera.set(None);
                    command.run(("chunk_add", json!({"label": format!("Chunk {n}")})));
                }><Icon name="plus"/>{t("Nuovo chunk", "New chunk")}</button> })}
                {(can && p.status.chunks.len() > 1).then(|| {
                    let reference = p.status.chunks.iter().find(|c| c.active).map_or(0, |c| c.key);
                    let align = move |method: &'static str| command.run(("chunk_align", json!({"reference": reference, "method": method})));
                    view! {
                        <p><b>{t("Unire più chunk", "Several chunks")}</b></p>
                        <div class="form">
                            <span class="dim">{t("Allinea gli altri a questo:", "Align the others to this one:")}</span>
                            <button class="plain" id="align-markers" on:click=move |_| align("markers")>{t("per marker", "by markers")}</button>
                            <button class="plain" on:click=move |_| align("points")>{t("per punti", "by points")}</button>
                            <button class="plain" on:click=move |_| align("cameras")>{t("per camere", "by cameras")}</button>
                            <button class="plain" id="merge" on:click=move |_| command.run(("chunk_merge", json!({"label": t("Uniti", "Merged")})))>{t("Unisci chunk", "Merge chunks")}</button>
                        </div>
                    }
                })}
                {can.then(|| view! {
                    <input type="file" node_ref=add_file class="hidden" on:change=send_file/>
                    <button id="add-file" title=t("Un file che i comandi potranno leggere come documents/nome", "A file the commands can read as documents/name")
                        on:click=move |_| if let Some(i) = add_file.get() { i.click() }><Icon name="import"/>{t("Carica un file", "Add a file")}</button>
                })}
                {(!p.status.documents.is_empty()).then(|| view! {
                    <p><b>{t("Documenti", "Documents")}</b></p>
                    {p.status.documents.iter().map(|d| view! {
                        <div class="leaf">
                            <a href=format!("{}/document/{d}", base.get_value()) download title=t("Scarica", "Download")><Icon name="download"/></a>
                            {if shown(d) {
                                let name = d.clone();
                                view! { <button class="grow" title=t("Apri", "Open") on:click=move |_| viewing.set(Some(name.clone()))>{d.clone()}</button> }.into_any()
                            } else {
                                view! { <span class="grow dim" title=t("Il browser non lo mostra: scaricalo", "The browser cannot show it: download it")>{d.clone()}</span> }.into_any()
                            }}
                        </div>
                    }).collect_view()}
                })}
            </div>
        }.into_any()
    };

    let import = move |event: web_sys::Event| {
        let Some(input) = event.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok()) else { return };
        let Some(file) = input.files().and_then(|f| f.get(0)) else { return };
        if file.size() > 900_000.0 {
            note.set(refusal(413));
            return;
        }
        spawn_local(async move {
            if let Some(text) = web_sys::wasm_bindgen::JsValue::from(file.text()).dyn_into::<js_sys::Promise>().ok() {
                if let Ok(value) = wasm_bindgen_futures::JsFuture::from(text).await {
                    if let Some(text) = value.as_string() {
                        run("import_reference", json!({ "text": text }));
                    }
                }
            }
            input.set_value("");
        });
    };

    let csv = NodeRef::<html::Input>::new();
    let bar = RwSignal::new((None::<u64>, None::<u64>, String::new()));
    let reference_panel = move || {
        let all: Vec<Marker> = markers.get();
        let locked = !editor.get() || running.get();
        let rows = all.iter().map(|m| {
            let key = m.key;
            let chosen = move || tool.get() == Tool::Place(key);
            view! {
                <tr class:sel=chosen>
                    <td><button title=t("Scegli il marker: coordinate qui sotto, posizione sulle foto", "Choose the marker: coordinates below, position on the photos")
                        on:click=move |_| tool.set(Tool::Place(key))><Icon name="marker" colour="indigo"/>{m.label.clone()}</button></td>
                    <td class="num">{m.projections.len()}</td>
                    <td class="num">{if m.reference.is_some() { if m.check { t("controllo", "check") } else { "XYZ" } } else { "" }}</td>
                    <td class="num">{m.error.map(|e| format!("{e:.3}"))}</td>
                </tr>
            }
        }).collect_view();
        let list = StoredValue::new(all.clone());
        let editor_of_marker = move || {
            let Tool::Place(key) = tool.get() else { return None };
            let m = list.get_value().into_iter().find(|m| m.key == key)?;
            let check = m.check;
            let typed = StoredValue::new(m.reference.map_or([String::new(), String::new(), String::new()], |r| r.map(|v| v.to_string())));
            let save = move |check: bool| {
                let v = typed.get_value().map(|s| s.trim().replace(',', ".").parse::<f64>().ok());
                let empty = typed.get_value().iter().all(|s| s.trim().is_empty());
                if v.iter().all(Option::is_some) || empty {
                    run("marker_reference", json!({"marker": key, "x": v[0], "y": v[1], "z": v[2], "check": check}));
                }
            };
            let field = move |k: usize, label: &'static str| view! {
                <label class="field">{label}<input type="text" inputmode="decimal" disabled=locked value=typed.get_value()[k].clone()
                    on:input=move |e| typed.update_value(|t| t[k] = event_target_value(&e))
                    on:change=move |_| save(check)/></label>
            };
            Some(view! {
                <div class="chosen">
                    <b>{m.label.clone()}</b>
                    {field(0, "X")}{field(1, "Y")}{field(2, "Z")}
                    <label class="tick"><input type="checkbox" disabled=locked checked=check on:change=move |e| save(event_target_checked(&e))/>
                        {t("Punto di controllo (non usato per orientare)", "Check point (not used to orient)")}</label>
                    <div class="form">
                        <button class="plain" on:click=move |_| tab.set(Tab::Photo)><Icon name="add" colour="indigo"/>{t("Posiziona sulle foto", "Place on the photos")}</button>
                        <button class="plain" disabled=locked on:click=move |_| { tool.set(Tool::Pan); run("marker_remove", json!({"marker": key})); }>
                            <Icon name="delete" colour="red"/>{t("Elimina", "Delete")}</button>
                    </div>
                </div>
            })
        };
        let options = |chosen: Option<u64>| all.iter().map(|m| view! { <option value=m.key.to_string() selected=chosen == Some(m.key)>{m.label.clone()}</option> }).collect_view();
        let (a, b, distance) = bar.get_untracked();
        let bars = project.get().map(|p| p.status.scalebars).unwrap_or_default();
        view! {
            <table>
                <thead><tr><th>"Marker"</th><th class="num">{t("Foto", "Photos")}</th><th class="num">{t("Coord.", "Coord.")}</th><th class="num">{t("Errore m", "Error m")}</th></tr></thead>
                <tbody>{rows}</tbody>
            </table>
            {editor_of_marker}
            {all.is_empty().then(|| view! { <p class="dim">{t("Nessun marker. Rileva i target dalla barra, o aprine una foto e usa Nuovo marker.", "No marker. Detect the targets from the toolbar, or open a photo and use New marker.")}</p> })}
            <div class="form">
                <input type="file" accept=".csv,.txt" node_ref=csv class="hidden" on:change=import/>
                <button class="plain" id="import" disabled=locked title=t("Un file di testo con nome,x,y,z", "A text file with name,x,y,z")
                    on:click=move |_| if let Some(i) = csv.get() { i.click() }>
                    <Icon name="import" colour="indigo"/>{t("Importa coordinate", "Import coordinates")}</button>
            </div>
            <b>{t("Barre di scala", "Scale bars")}</b>
            {bars.into_iter().map(|s| view! { <div>{s.a} " – " {s.b} ": " {s.distance} " m"</div> }).collect_view()}
            <div class="form">
                <select aria-label=t("Primo marker", "First marker") disabled=locked on:change=move |e| bar.update(|v| v.0 = event_target_value(&e).parse().ok())>
                    <option value="">"…"</option>{options(a)}</select>
                <select aria-label=t("Secondo marker", "Second marker") disabled=locked on:change=move |e| bar.update(|v| v.1 = event_target_value(&e).parse().ok())>
                    <option value="">"…"</option>{options(b)}</select>
                <input size="6" inputmode="decimal" placeholder="m" aria-label=t("Distanza in metri", "Distance in metres") value=distance disabled=locked
                    on:input=move |e| bar.update_untracked(|v| v.2 = event_target_value(&e))/>
                <button class="plain" disabled=locked on:click=move |_| {
                    let (a, b, d) = bar.get_untracked();
                    match (a, b, d.replace(',', ".").parse::<f64>()) {
                        (Some(a), Some(b), Ok(d)) if a != b && d > 0.0 => run("scalebar", json!({"a": a, "b": b, "distance": d})),
                        _ => note.set(t("Scegli due marker diversi e scrivi la distanza.", "Choose two different markers and give the distance.").into()),
                    }
                }>{t("Aggiungi", "Add")}</button>
            </div>
        }
    };

    let empty = |icon: &'static str, text: &'static str| view! { <div class="empty"><Icon name=icon/><p>{text}</p></div> };
    let results = move |kind: Tab| {
        let version = view_version.get();
        if version == 0 {
            return empty(
                if kind == Tab::Model { "model" } else { "ortho" },
                t("Qui compariranno i risultati. Aggiungi le foto, allineale, poi costruisci la nuvola densa.",
                  "The results appear here. Add photos, align them, then build the dense cloud."),
            ).into_any();
        }
        let lang = if italian() { "it" } else { "en" };
        let view = if kind == Tab::Model { "view=3d&" } else { "" };
        view! { <iframe title=t("Vista del rilievo", "View of the survey")
            src=format!("/app/view/{}/?{view}lang={lang}&v={version}", slug.get_value())></iframe> }.into_any()
    };

    let photo_area = move || {
        let Some(cam) = camera.get() else {
            return view! { <div class="stage">{empty("photos", t("Nessuna foto: usa Aggiungi foto in alto a sinistra.", "No photo yet: use Add photos at the top left."))}</div> }.into_any();
        };
        let label = cameras.get().iter().find(|c| c.0 == cam).map(|c| c.1.clone()).unwrap_or_default();
        view! {
            <div class="photobar">
                <b>{label}</b>
                <span class="grow dim">{move || match tool.get() {
                    Tool::Pan => t("Trascina per spostare, rotella per lo zoom.", "Drag to move, wheel to zoom."),
                    Tool::New => t("Clicca sul punto del nuovo marker.", "Click where the new marker is."),
                    Tool::Place(_) => t("Clicca dov'è il marker scelto; cambia foto e ripeti.", "Click where the chosen marker is; change photo and repeat."),
                }}</span>
                <label class="tick"><input type="checkbox" disabled=locked
                    prop:checked=move || project.with(|p| p.as_ref().and_then(|p| p.status.cameras.iter().find(|c| c.key == cam)).is_none_or(|c| c.enabled))
                    on:change=move |e| command.run(("photo_enable", json!({"camera": cam, "on": event_target_checked(&e)})))/>{t("Foto attiva", "Photo enabled")}</label>
                <button class="plain" disabled=move || !editor.get() class:on=move || tool.get() == Tool::New
                    on:click=move |_| tool.set(Tool::New)><Icon name="add" colour="indigo"/>{t("Nuovo marker", "New marker")}</button>
                {move || match tool.get() {
                    Tool::Place(m) => Some(view! { <button class="plain" disabled=move || running.get()
                        on:click=move |_| run("marker_unplace", json!({"marker": m, "camera": cam}))>{t("Togli da questa foto", "Remove from this photo")}</button> }),
                    _ => None,
                }}
                <Show when=move || tool.get() != Tool::Pan>
                    <button class="plain" on:click=move |_| tool.set(Tool::Pan)><Icon name="check" colour="green"/>{t("Fatto", "Done")}</button>
                </Show>
            </div>
            <div class="stage"><Canvas url=format!("{}/photo/{cam}?of={}", base.get_value(), cameras.get().iter().find(|c| c.0 == cam).map(|c| c.3.clone()).unwrap_or_default()) placing=Signal::derive(move || tool.get() != Tool::Pan) place=place overlay=markers_over(cam, markers, tool)/></div>
        }.into_any()
    };

    let escape = window_event_listener(leptos::ev::keydown, move |e| {
        if e.key() == "Escape" {
            menu.set(false);
            dialog.set(None);
            tool.set(Tool::Pan);
        }
    });
    on_cleanup(move || escape.remove());

    let desk = Desk::new(base.get_value(), note, Callback::new(move |()| reload()));
    let console = Desk::new(base.get_value(), note, Callback::new(move |()| reload()));
    let assistant = Desk::new(base.get_value(), note, Callback::new(move |()| reload()));
    on_cleanup(|| crate::desk::voice_stop());
    console.open.set(true);
    assistant.open.set(true);
    let drawn = Callback::new(move |points: Option<Vec<[f64; 2]>>| desk.send(json!({"op": "drawn", "points": points})));
    Effect::new(move |_| {
        if desk.asked().get().is_some() {
            tab.set(Tab::Draw);
        }
    });
    // what the search finds: the steps and tools of the page, then the panes and commands of the desktop
    let entries = Signal::derive(move || {
        let mut found: Vec<Entry> = commands.get().into_iter().map(|c| {
            let name = label(&c.it, &c.en);
            let place = if c.tool { t("Strumenti", "Tools") } else { t("Flusso di lavoro", "Workflow") };
            Entry { name, place: place.to_string(), what: Found::Step(c) }
        }).collect();
        if windows.get() {
            desk.reply.with(|r| {
                for p in r["panes"].as_array().into_iter().flatten() {
                    found.push(Entry { name: p["title"].as_str().unwrap_or_default().to_string(), place: t("Pannelli", "Panes").to_string(), what: Found::Pane(p["id"].as_str().unwrap_or_default().to_string()) });
                }
                for a in r["actions"].as_array().into_iter().flatten() {
                    found.push(Entry { name: a["title"].as_str().unwrap_or_default().to_string(), place: a["menu"].as_str().unwrap_or_default().replace('/', " > "), what: Found::Action(a["id"].as_str().unwrap_or_default().to_string()) });
                }
            });
        }
        found
    });
    let wake = Callback::new(move |()| {
        if windows.get_untracked() && desk.reply.with_untracked(Value::is_null) {
            desk.send(json!({"op": "show"}));
        }
    });
    let show_below = Callback::new(move |which: u8| {
        if which > 1 {
            if dock.get_untracked() < 330.0 {
                dock.set(330.0);
            }
            opened.update(|o| if which == 2 { o.0 = true } else { o.1 = true });
        }
        below.set(which);
    });
    let found = Callback::new(move |what: Found| match what {
        Found::Step(c) => {
            if !running.get_untracked() && editor.get_untracked() {
                dialog.set(Some(c));
            }
        }
        Found::Pane(id) if id == "console" || id == "assistant" => {
            let which = if id == "console" { 2 } else { 3 };
            show_below.run(which);
        }
        Found::Pane(id) => {
            desk.open.set(true);
            desk.show(id);
        }
        Found::Action(id) => {
            desk.open.set(true);
            desk.send(json!({"op": "action", "id": id}));
        }
    });
    let plan = Memo::new(move |_| project.with(|p| p.as_ref().and_then(|p| p.status.plan.map(|plan| (plan, p.view)))));
    let draw_area = move || match plan.get() {
        Some((plan, version)) => view! {
            <PlanView url=format!("{}/plan.png?v={version}", base.get_value()) plan=plan database=database free=free hidden=hidden locked=locked sam=sam contours=contours asked=desk.asked() drawn=drawn run=command note=note/>
        }.into_any(),
        None => view! { <div class="stage">{empty("ortho", t("Per disegnare serve un DEM o un'ortofoto.", "A DEM or an orthomosaic is needed to draw on."))}</div> }.into_any(),
    };

    let shown = Memo::new(move |_| camera.get().and_then(|k| cameras.get().into_iter().find(|c| c.0 == k).map(|c| c.3)));
    let centre = Memo::new(move |_| (tab.get(), camera.get(), plan.get(), shown.get()));

    let outside = move |route: &'static str, body: Value| {
        spawn_local(async move {
            match Request::post(&format!("{}/{route}", base.get_value())).json(&body) {
                Ok(request) => {
                    below.set(1);
                    started(route.to_string(), request.send().await);
                }
                Err(e) => note.set(e.to_string()),
            }
        });
    };
    let open_plugins = move |_| {
        asking.set(false);
        plugins.set(Some(Vec::new()));
        spawn_local(async move {
            match fetch::<Vec<Value>>("/app/api/plugins").await {
                Ok(all) => plugins.set(Some(all.iter().map(|p| (p["name"].as_str().unwrap_or_default().to_string(), p["help"].as_str().unwrap_or_default().to_string())).collect())),
                Err(e) => note.set(e),
            }
        });
    };
    let answer_or_command = move || {
        if asking.get() {
            return Some(view! {
                <div class="shade">
                    <div class="dialog big" role="dialog" aria-modal="true" aria-label=t("Assistente", "Assistant")>
                        <h2>{t("Assistente", "Assistant")}</h2>
                        <p class="dim">{t("Legge il progetto e risponde; non modifica nulla. La domanda e i dati letti vanno al servizio scelto da chi gestisce il server.",
                            "It reads the project and answers; it changes nothing. The question and what it reads go to the service chosen by whoever runs the server.")}</p>
                        <pre class="answer">{move || if job.with(|j| j.command == "ask") { job.with(|j| j.log.join("\n")) } else { String::new() }}</pre>
                        <textarea rows="3" aria-label=t("Domanda", "Question") placeholder=t("Fai una domanda sul rilievo", "Ask about the survey")
                            on:input=move |e| typed.update_untracked(|v| v.0 = event_target_value(&e))></textarea>
                        <div class="end">
                            <button class="plain" on:click=move |_| asking.set(false)>{t("Chiudi", "Close")}</button>
                            <button class="primary" disabled=move || running.get() on:click=move |_| {
                                let question = typed.get_untracked().0;
                                if !question.trim().is_empty() {
                                    outside("ask", json!({"question": question, "language": if italian() { "it" } else { "en" }}));
                                }
                            }>{t("Chiedi", "Ask")}</button>
                        </div>
                    </div>
                </div>
            }.into_any());
        }
        let all = plugins.get()?;
        Some(view! { <PluginForm all=all close=Callback::new(move |()| plugins.set(None)) note=note
            start=Callback::new(move |body: Value| { outside("plugin", body); plugins.set(None); })/> }.into_any())
    };

    let chosen_steps = StoredValue::new((HashSet::<String>::new(), false));
    let more = move || {
        if batch.get() {
            chosen_steps.set_value((HashSet::new(), false));
            let boxes = STEPS.iter().filter(|s| !s.0.is_empty()).map(|(id, icon, colour)| {
                let label = commands.get_untracked().iter().find(|c| c.id == *id).map(|c| label(&c.it, &c.en)).unwrap_or_default();
                view! {
                    <label class="tick"><input type="checkbox" value=*id on:change=move |e| chosen_steps.update_value(|c| {
                        if event_target_checked(&e) { c.0.insert(id.to_string()); } else { c.0.remove(*id); }
                    })/><Icon name=icon colour=colour/>{label}</label>
                }
            }).collect_view();
            return Some(view! {
                <div class="shade"><div class="dialog" role="dialog" aria-modal="true" aria-label=t("Elaborazione batch", "Batch processing")>
                    <h2>{t("Elaborazione batch", "Batch processing")}</h2>
                    <p class="dim">{t("I passi scelti, nell'ordine del lavoro, con le impostazioni predefinite; il progetto è salvato dopo ognuno.",
                        "The chosen steps, in the order of the work, with their defaults; the project is saved after each.")}</p>
                    {boxes}
                    <label class="tick"><input type="checkbox" on:change=move |e| chosen_steps.update_value(|c| c.1 = event_target_checked(&e))/>
                        <b>{t("Su tutti i chunk", "On every chunk")}</b></label>
                    <div class="end">
                        <button class="plain" on:click=move |_| batch.set(false)>{t("Annulla", "Cancel")}</button>
                        <button class="primary" id="batch-go" on:click=move |_| {
                            let (steps, all) = chosen_steps.get_value();
                            if !steps.is_empty() {
                                batch.set(false);
                                command.run(("batch", json!({"steps": steps.into_iter().collect::<Vec<_>>(), "all_chunks": all})));
                            }
                        }>{t("Avvia", "Start")}</button>
                    </div>
                </div></div>
            }.into_any());
        }
        if gis.get() {
            let address = web_sys::window().and_then(|w| w.location().origin().ok()).unwrap_or_default();
            return Some(view! {
                <div class="shade"><div class="dialog big" role="dialog" aria-modal="true" aria-label="QGIS / RustGIS">
                    <h2>"QGIS / RustGIS"</h2>
                    <b>{t("Pacchetto da aprire", "Package to open")}</b>
                    <p class="dim">{t("Il GeoPackage del collegamento di PPG (le US disegnate) con ortofoto e DEM: lo scarichi da Documenti nell'area di lavoro.",
                        "The GeoPackage of PPG's link (the drawn units) with orthomosaic and DEM: download it from Documents in the workspace.")}</p>
                    <button class="plain" disabled=move || locked.get() on:click=move |_| { gis.set(false); side.set(0); command.run(("export", json!({"what": "qgis"}))); }>
                        <Icon name="download" colour="green"/>{t("Prepara il pacchetto", "Make the package")}</button>
                    <p><b>{t("Livello dal vivo", "Live layer")}</b></p>
                    <p class="dim">{t("In QGIS: Layer > Aggiungi vettore > Protocollo HTTP(S), con l'intestazione Authorization: Bearer (il token di Il mio account); imposta l'aggiornamento automatico del layer.",
                        "In QGIS: Layer > Add vector > Protocol HTTP(S), with the header Authorization: Bearer (the token of My account); set the layer to refresh by itself.")}</p>
                    <p><code>{format!("{address}/api/projects/{}/layers.geojson", slug.get_value())}</code></p>
                    <div class="end"><button class="plain" on:click=move |_| gis.set(false)>{t("Chiudi", "Close")}</button></div>
                </div></div>
            }.into_any());
        }
        let found = imports.get()?;
        let chosen = StoredValue::new(found.first().cloned().unwrap_or_default());
        Some(view! {
            <div class="shade"><div class="dialog big" role="dialog" aria-modal="true" aria-label=t("Importa progetto", "Import project")>
                <h2>{t("Importa progetto", "Import project")}</h2>
                <p class="dim">{t("Progetti PPG, Metashape (.psx) e WebODM (all.zip) nella cartella di importazione del server: entrano come nuovi chunk. Gli originali sono solo letti.",
                    "PPG, Metashape (.psx) and WebODM (all.zip) projects in the server's import folder: they come in as new chunks. The originals are only read.")}</p>
                <select aria-label=t("Progetto", "Project") on:change=move |e| chosen.set_value(event_target_value(&e))>
                    {found.iter().map(|f| view! { <option>{f.clone()}</option> }).collect_view()}
                </select>
                <div class="end">
                    <button class="plain" on:click=move |_| imports.set(None)>{t("Annulla", "Cancel")}</button>
                    <button class="primary" id="import-go" disabled=found.is_empty() on:click=move |_| {
                        let source = chosen.get_value();
                        imports.set(None);
                        camera.set(None);
                        outside("import", json!({"source": source}));
                    }>{t("Importa", "Import")}</button>
                </div>
            </div></div>
        }.into_any())
    };

    let dialog_view = move || {
        dialog.get().map(|command| {
            let values = StoredValue::new(HashMap::<String, String>::new());
            let title = label(&command.it, &command.en);
            let icon = STEPS.iter().find(|s| s.0 == command.id).map_or(("chunk", "slate"), |s| (s.1, s.2));
            let fields = command.params.iter().map(|p| {
                let name = p.name.clone();
                let label = label(&p.it, &p.en);
                let set = move |v: String| values.update_value(|all| { all.insert(name.clone(), v); });
                if p.kind == "text" {
                    view! { <label>{label}<input type="text" on:input=move |e| set(event_target_value(&e))/></label> }.into_any()
                } else if p.kind == "choice" {
                    let chosen = if p.name == "language" { if italian() { "it" } else { "en" }.to_string() } else { p.default.as_str().unwrap_or_default().to_string() };
                    if p.name == "language" {
                        set(chosen.clone());
                    }
                    let options = p.choices.iter().map(|c| view! { <option value=c.clone() selected=*c == chosen>{c.clone()}</option> }).collect_view();
                    view! { <label>{label}<select on:change=move |e| set(event_target_value(&e))>{options}</select></label> }.into_any()
                } else if p.kind == "flag" {
                    let chosen = p.default == json!(true);
                    view! { <label class="tick"><input type="checkbox" checked=chosen on:change=move |e| set(event_target_checked(&e).to_string())/>{label}</label> }.into_any()
                } else {
                    view! { <label>{label}<input inputmode="decimal" placeholder=t("automatica", "automatic") on:input=move |e| set(event_target_value(&e))/></label> }.into_any()
                }
            }).collect_view();
            let go = command.clone();
            let aria = title.clone();
            view! {
                <div class="shade" on:click=move |e| if e.target() == e.current_target() { dialog.set(None) }>
                    <div class="dialog" role="dialog" aria-modal="true" aria-label=aria>
                        <h2><Icon name=icon.0 colour=icon.1/>{title}</h2>
                        {fields}
                        <div class="end">
                            <button class="plain" on:click=move |_| dialog.set(None)>{t("Annulla", "Cancel")}</button>
                            <button class="primary" id="go" autofocus=true on:click=move |_| {
                                let mut params = serde_json::Map::new();
                                for p in &go.params {
                                    if let Some(v) = values.get_value().get(&p.name) {
                                        if p.kind == "choice" {
                                            params.insert(p.name.clone(), json!(v));
                                        } else if p.kind == "text" {
                                            if !v.trim().is_empty() {
                                                params.insert(p.name.clone(), json!(v.trim()));
                                            }
                                        } else if p.kind == "flag" {
                                            params.insert(p.name.clone(), json!(v == "true"));
                                        } else if let Ok(n) = v.replace(',', ".").parse::<f64>() {
                                            params.insert(p.name.clone(), json!(n));
                                        }
                                    }
                                }
                                dialog.set(None);
                                start(go.id.clone(), Value::Object(params));
                            }>{t("Avvia", "Start")}</button>
                        </div>
                    </div>
                </div>
            }
        })
    };

    let status_line = move || {
        let j = job.get();
        if !note.get().is_empty() {
            return view! { <span class="grow bad">{note.get()}</span> }.into_any();
        }
        if j.running {
            let last = j.log.last().cloned().unwrap_or_default();
            return view! {
                <b>{name_of(&j.command)}</b>
                <progress max="1" value=j.fraction></progress>
                <span>{format!("{:.0}%", j.fraction * 100.0)}</span>
                <span class="grow dim">{last}</span>
                <button class="plain" disabled=move || !editor.get() on:click=move |_| spawn_local(async move {
                    let _ = Request::post(&format!("{}/cancel", base.get_value())).send().await;
                })><Icon name="cancel" colour="red"/>{t("Annulla", "Cancel")}</button>
            }.into_any();
        }
        match j.outcome.as_deref() {
            Some("done") => view! { <span class="grow good" id="done">{name_of(&j.command)} ": " {t("fatto", "done")}</span> }.into_any(),
            Some("cancelled") => view! { <span class="grow">{t("Annullato.", "Cancelled.")}</span> }.into_any(),
            Some(_) => view! { <span class="grow bad" id="failed">{j.error.clone().unwrap_or_default()}</span> }.into_any(),
            None => view! { <span class="grow dim">{t("Pronto.", "Ready.")}</span> }.into_any(),
        }
    };

    let tab_button = move |which: Tab, label: &'static str| view! {
        <button role="tab" aria-selected=move || (tab.get() == which).to_string() class:on=move || tab.get() == which on:click=move |_| tab.set(which)>{label}</button>
    };

    view! {
        <div class="app" class:with-desk=move || desk.open.get() style=move || format!("--left:{}px;--dock:{}px;--right:{}px", left.get(), dock.get(), right.get())>
            <header class="top">
                <a href="#" title=t("Tutti i progetti", "All projects")><Icon name="projects" colour="amber"/></a>
                <span class="name">{move || project.with(|p| p.as_ref().map(|p| p.title.clone()))}</span>
                <button title=t("Mostra o nascondi i pannelli a sinistra", "Show or hide the left panels") aria-pressed=move || (left.get() > 0.0).to_string()
                    on:click=move |_| crate::split::toggle("ppg.left", left, 320.0)>{t("Pannelli", "Panels")}</button>
                <button title=t("Mostra o nascondi foto e registro", "Show or hide photos and log") aria-pressed=move || (dock.get() > 0.0).to_string()
                    on:click=move |_| crate::split::toggle("ppg.dock", dock, 178.0)>{t("Foto e registro", "Photos and log")}</button>
                <Search entries=entries wake=wake run=found/>
                <select aria-label="Language" on:change=move |e| set_language(&event_target_value(&e))>
                    {[("it", "Italiano"), ("en", "English"), ("ar", "العربية")].map(|(code, name)| view! { <option value=code selected=language() == code>{name}</option> })}
                </select>
                <a href=format!("/p/{}", slug.get_value())>{t("Condivisione", "Sharing")}</a>
                <a href="/account">{t("Il mio account", "My account")}</a>
            </header>
            <div class="tools" role="toolbar">
                <input type="file" multiple accept=".jpg,.jpeg,.png,.tif,.tiff,.dng" node_ref=upload class="hidden" on:change=send_photos/>
                <button title=t("Aggiungi foto", "Add photos") disabled=move || running.get() || !editor.get()
                    on:click=move |_| if let Some(i) = upload.get() { i.click() }>
                    <Icon name="photos" colour="blue"/><span class="word">{t("Aggiungi foto", "Add photos")}</span>
                </button>
                <hr/>
                {toolbar}
                <hr/>
                <button id="undo" title=t("Annulla l'ultima modifica a mano", "Undo the last edit by hand")
                    disabled=move || locked.get() || !project.with(|p| p.as_ref().is_some_and(|p| p.status.undo))
                    on:click=move |_| command.run(("undo", json!({})))>
                    <Icon name="chevron" colour="slate"/><span class="word">{t("Annulla", "Undo")}</span></button>
                <button id="tools" title=t("Strumenti", "Tools") aria-haspopup="menu" aria-expanded=move || menu.get().to_string()
                    disabled=move || locked.get() on:click=move |_| menu.update(|m| *m = !*m)>
                    <Icon name="optimize" colour="slate"/><span class="word">{t("Strumenti", "Tools")}</span></button>
                <button id="batch" title=t("Elaborazione batch", "Batch processing") disabled=move || locked.get() on:click=move |_| batch.set(true)>
                    <Icon name="align" colour="green"/><span class="word">{t("Batch", "Batch")}</span></button>
                <Show when=move || extras.get().2>
                    <button id="import-project" title=t("Importa progetto", "Import project") disabled=move || running.get() on:click=move |_| {
                        imports.set(Some(Vec::new()));
                        spawn_local(async move {
                            match fetch::<Vec<String>>("/app/api/importable").await {
                                Ok(found) => imports.set(Some(found)),
                                Err(e) => note.set(e),
                            }
                        });
                    }><Icon name="projects" colour="amber"/><span class="word">{t("Importa", "Import")}</span></button>
                </Show>
                <button id="gis" title="QGIS / RustGIS" on:click=move |_| gis.set(true)><Icon name="georef" colour="green"/><span class="word">"QGIS / RustGIS"</span></button>
                <button id="report" title="Report" disabled=move || locked.get() on:click=move |_| {
                    dialog.set(commands.get_untracked().into_iter().find(|c| c.id == "report"));
                }>
                    <Icon name="import" colour="indigo"/><span class="word">{t("Report", "Report")}</span></button>
                <Show when=move || extras.get().0>
                    <button id="plugins" title=t("Plugin e comandi di PPG", "Plugins and PPG commands") disabled=move || running.get() on:click=open_plugins><Icon name="chunk" colour="violet"/><span class="word">{t("Comandi", "Commands")}</span></button>
                </Show>
                <Show when=move || windows.get()>
                    <button id="desk" title=t("Le finestre dei plugin", "The plugins' windows") aria-pressed=move || desk.open.get().to_string() on:click=move |_| {
                        desk.open.update(|o| *o = !*o);
                        if desk.open.get_untracked() { desk.send(json!({"op": "show"})); }
                    }><Icon name="chunk" colour="violet"/><span class="word">{t("Plugin", "Plugins")}</span></button>
                </Show>
                <Show when=move || extras.get().1 && editor.get()>
                    <button id="assistant" title=t("Assistente", "Assistant") on:click=move |_| { plugins.set(None); asking.set(true); }>
                        <Icon name="account" colour="violet"/><span class="word">{t("Assistente", "Assistant")}</span></button>
                </Show>
            </div>
            <Show when=move || menu.get()>
                <div class="menu" role="menu">
                    {move || commands.get().into_iter().filter(|c| c.tool).map(|c| {
                        let label = label(&c.it, &c.en);
                        let id = format!("tool-{}", c.id);
                        view! { <button role="menuitem" id=id on:click=move |_| { menu.set(false); dialog.set(Some(c.clone())); }>{label}</button> }
                    }).collect_view()}
                </div>
            </Show>
            <aside class="left">
                <div class="tabs">
                    <button role="tab" class:on=move || side.get() == 0 on:click=move |_| side.set(0)>{t("Area di lavoro", "Workspace")}</button>
                    <button role="tab" class:on=move || side.get() == 1 on:click=move |_| side.set(1)>{t("Riferimenti", "Reference")}</button>
                    <button role="tab" class:on=move || side.get() == 2 on:click=move |_| side.set(2)>{t("Layer", "Layers")}</button>
                    <button role="tab" class:on=move || side.get() == 3 on:click=move |_| side.set(3)>"PyArchInit"</button>
                </div>
                <div class="scroll" style:display=move || { if side.get() > 1 { "none" } else { "block" } }>
                    {move || if side.get() == 1 { reference_panel().into_any() } else { tree().into_any() }}
                </div>
                <div class="scroll" style:display=move || if side.get() == 2 { "block" } else { "none" }>
                    <Layers free=free database=database contours=contours hidden=hidden locked=locked run=command show=Callback::new(move |()| tab.set(Tab::Draw))/>
                </div>
                <div class="scroll" style:display=move || if side.get() == 3 { "block" } else { "none" }>
                    <Units base=base.get_value() database=database locked=locked run=command note=note changed=Callback::new(move |()| reload()) matrix=matrix/>
                </div>
            </aside>
            <Split name="ppg.left" size=left vertical=true usual=320.0/>
            <Split name="ppg.dock" size=dock vertical=false usual=178.0/>
            <main class="view">
                <div class="tabs">
                    {tab_button(Tab::Model, t("Modello", "Model"))}
                    {tab_button(Tab::Plan, t("Ortofoto / DEM", "Orthomosaic / DEM"))}
                    {tab_button(Tab::Photo, t("Foto", "Photo"))}
                    {tab_button(Tab::Draw, t("Disegno", "Drawing"))}
                </div>
                {move || {
                    let (which, ..) = centre.get();
                    // built once for what it shows: a saved change must not reset zoom and drawing
                    untrack(|| match which {
                        Tab::Photo => photo_area().into_any(),
                        Tab::Draw => draw_area().into_any(),
                        other => view! { <div class="stage">{move || results(other)}</div> }.into_any(),
                    })
                }}
            </main>
            <section class="dock">
                <div class="tabs">
                    <button class:on=move || below.get() == 0 on:click=move |_| show_below.run(0)>{t("Foto", "Photos")}</button>
                    <button class:on=move || below.get() == 1 on:click=move |_| show_below.run(1)>{t("Registro", "Log")}</button>
                    <Show when=move || given.get().0>
                        <button id="tab-console" class:on=move || below.get() == 2 on:click=move |_| show_below.run(2)>{t("Console Python", "Python console")}</button>
                    </Show>
                    <Show when=move || given.get().1>
                        <button id="tab-assistant" class:on=move || below.get() == 3 on:click=move |_| show_below.run(3)>{t("Assistente", "Assistant")}</button>
                    </Show>
                </div>
                <div class="strip" style:display=move || if below.get() == 0 { "flex" } else { "none" }>
                    <For each=move || cameras.get() key=|c| (c.0, c.2, c.3.clone()) let:item>
                        {
                            let (key, label, aligned, thumb) = item;
                            view! {
                                <button class="thumb" class:on=move || camera.get() == Some(key) title=label.clone()
                                    on:click=move |_| { camera.set(Some(key)); tab.set(Tab::Photo); }>
                                    <img src=format!("{}/thumb/{thumb}", base.get_value()) alt="" loading="lazy"/>
                                    <span><i>{label.clone()}</i>{aligned.then(|| view! { <span class="good">"✓"</span> })}</span>
                                </button>
                            }
                        }
                    </For>
                </div>
                <div class="scroll" style:display=move || if below.get() == 1 { "block" } else { "none" }>
                    <pre>{move || job.with(|j| j.log.join("\n"))}</pre>
                </div>
                <Show when=move || opened.get().0>
                    <div class="below" style:display=move || if below.get() == 2 { "flex" } else { "none" }><DeskPage desk=console pane="console"/></div>
                </Show>
                <Show when=move || opened.get().1>
                    <div class="below" style:display=move || if below.get() == 3 { "flex" } else { "none" }><DeskPage desk=assistant pane="assistant"/></div>
                </Show>
            </section>
            <Show when=move || desk.open.get()>
                <Split name="ppg.right" size=right vertical=true usual=440.0 reverse=true/>
                <DeskPanel desk=desk width=right/>
            </Show>
            <footer class="status" aria-live="polite">{status_line}</footer>
            {dialog_view}
            {move || viewing.get().map(|name| {
                let address = format!("{}/show/{name}", base.get_value());
                view! {
                    <div class="shade" on:click=move |e| if e.target() == e.current_target() { viewing.set(None) }>
                        <div class="dialog viewer" role="dialog" aria-modal="true" aria-label=name.clone()>
                            <h2>{name.clone()}<span>
                                <a href=address.clone() target="_blank" rel="noopener">{t("In una scheda", "In a tab")}</a>
                                <button id="viewer-close" title=t("Chiudi", "Close") on:click=move |_| viewing.set(None)>"✕"</button></span></h2>
                            {if name.ends_with(".pdf") {
                                view! { <iframe src=address title=name.clone()></iframe> }.into_any()
                            } else {
                                view! { <iframe src=address title=name.clone() sandbox=""></iframe> }.into_any()
                            }}
                        </div>
                    </div>
                }
            })}
            <Matrix database=database open=matrix/>
            {answer_or_command}
            {more}
        </div>
    }
}
