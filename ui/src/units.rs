//! The stratigraphic units of the project's PyArchInit database: list, form, relations, matrix.
use std::collections::{BTreeMap, HashMap};

use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::{json, Value};
use web_sys::wasm_bindgen::JsCast;

use crate::api::{refusal, t, PyArchInit};
use crate::Icon;

const RELATIONS: [&str; 10] = ["Copre", "Coperto da", "Taglia", "Tagliato da", "Riempie", "Riempito da", "Si appoggia a",
    "Gli si appoggia", "Uguale a", "Si lega a"];
const FIELDS: [(&str, &str, &str); 6] = [
    ("d_stratigrafica", "Definizione stratigrafica", "Stratigraphic definition"),
    ("d_interpretativa", "Definizione interpretativa", "Interpretive definition"),
    ("descrizione", "Descrizione", "Description"),
    ("interpretazione", "Interpretazione", "Interpretation"),
    ("periodo_iniziale", "Periodo", "Period"),
    ("fase_iniziale", "Fase", "Phase"),
];

#[component]
pub fn Units(
    base: String,
    database: Signal<Option<PyArchInit>>,
    locked: Signal<bool>,
    run: Callback<(&'static str, Value)>,
    note: RwSignal<String>,
    changed: Callback<()>,
    matrix: RwSignal<bool>,
) -> impl IntoView {
    let chosen = RwSignal::new(None::<(String, String, String)>);
    let base = StoredValue::new(base);
    let upload = NodeRef::<html::Input>::new();
    let site = StoredValue::new(String::new());

    let send_file = move |event: web_sys::Event| {
        let Some(input) = event.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok()) else { return };
        let Some(file) = input.files().and_then(|f| f.get(0)) else { return };
        spawn_local(async move {
            let sent = match gloo_net::http::Request::put(&format!("{}/database", base.get_value())).body(file) {
                Ok(request) => request.send().await,
                Err(e) => Err(e),
            };
            match sent {
                Ok(r) if r.ok() => changed.run(()),
                Ok(r) => note.set(refusal(r.status())),
                Err(e) => note.set(e.to_string()),
            }
            input.set_value("");
        });
    };

    let without = move || view! {
        <p>{t("Questo progetto non ha ancora un database PyArchInit.", "This project has no PyArchInit database yet.")}</p>
        <label class="field wide">{t("Nome del sito", "Site name")}
            <input type="text" disabled=locked on:input=move |e| site.set_value(event_target_value(&e))/></label>
        <div class="form">
            <button class="primary" id="pa-create" disabled=locked on:click=move |_| {
                let name = site.get_value().trim().to_string();
                if name.is_empty() { note.set(t("Scrivi il nome del sito.", "Give the site's name.").into()); } else { run.run(("pa_create", json!({"site": name}))); }
            }>{t("Crea il database", "Create the database")}</button>
            <input type="file" accept=".sqlite,.db" node_ref=upload class="hidden" on:change=send_file/>
            <button class="plain" disabled=locked on:click=move |_| if let Some(i) = upload.get() { i.click() }>
                <Icon name="import" colour="indigo"/>{t("Carica un database", "Upload a database")}</button>
        </div>
    };

    let form = move |all: &PyArchInit| {
        let Some((area, us, tipo)) = chosen.get() else { return None };
        let record: HashMap<String, String> = all.units.iter()
            .find(|u| u.get("us") == Some(&us) && u.get("area") == Some(&area) && u.get("unita_tipo") == Some(&tipo))
            .map(|u| u.fields.clone())?;
        let typed = StoredValue::new(HashMap::<&'static str, String>::new());
        let fields = FIELDS.iter().map(|(name, it, en)| {
            let value = record.get(*name).cloned().unwrap_or_default();
            let name = *name;
            let set = move |v: String| typed.update_value(|m| { m.insert(name, v); });
            let long = matches!(name, "descrizione" | "interpretazione");
            view! {
                <label class="field wide">{t(it, en)}
                    {if long {
                        view! { <textarea rows="3" disabled=locked prop:value=value on:input=move |e| set(event_target_value(&e))></textarea> }.into_any()
                    } else {
                        view! { <input type="text" disabled=locked value=value on:input=move |e| set(event_target_value(&e))/> }.into_any()
                    }}
                </label>
            }
        }).collect_view();
        let relation = StoredValue::new(("Copre".to_string(), String::new()));
        let relations = all.relations(&record).into_iter().map(|(word, other)| view! { <div class="dim">{word} " " {other}</div> }).collect_view();
        let title = format!("{tipo} {us} (area {area})");
        let key = StoredValue::new((area, us, tipo));
        Some(view! {
            <div class="chosen">
                <b>{title}</b>
                {fields}
                <div class="form"><button class="primary" id="us-save" disabled=locked on:click=move |_| {
                    let (area, us, tipo) = key.get_value();
                    let mut params = serde_json::Map::from_iter([("area".to_string(), json!(area)), ("us".to_string(), json!(us)), ("tipo".to_string(), json!(tipo))]);
                    for (name, value) in typed.get_value() {
                        params.insert(name.to_string(), json!(value.trim()));
                    }
                    run.run(("pa_us", Value::Object(params)));
                }>{t("Salva la scheda", "Save the form")}</button></div>
                <b>{t("Rapporti", "Relations")}</b>
                {relations}
                <div class="form">
                    <select aria-label=t("Rapporto", "Relation") disabled=locked on:change=move |e| relation.update_value(|r| r.0 = event_target_value(&e))>
                        {RELATIONS.iter().map(|r| view! { <option>{*r}</option> }).collect_view()}
                    </select>
                    <input size="5" placeholder="US" aria-label=t("Altra US", "Other unit") disabled=locked on:input=move |e| relation.update_value(|r| r.1 = event_target_value(&e))/>
                    <button class="plain" disabled=locked on:click=move |_| {
                        let ((area, us, tipo), (word, other)) = (key.get_value(), relation.get_value());
                        if !other.trim().is_empty() { run.run(("pa_relation", json!({"area": area, "us": us, "tipo": tipo, "relation": word, "other": other.trim()}))); }
                    }>{t("Aggiungi", "Add")}</button>
                </div>
            </div>
        })
    };

    let new = StoredValue::new(("1".to_string(), String::new(), "US".to_string()));
    view! {
        {move || match database.get() {
            None => without().into_any(),
            Some(all) => {
                new.set_value(("1".to_string(), String::new(), "US".to_string())); // as the fields show
                let drawn = |area: &str, us: &str| all.polygons.iter().any(|p| p.us == us && p.area == area);
                let rows = all.units.iter().map(|u| {
                    let get = |k: &str| u.get(k).cloned().unwrap_or_default();
                    let id = (get("area"), get("us"), get("unita_tipo"));
                    let same = { let id = id.clone(); move || chosen.get().as_ref() == Some(&id) };
                    let mark = drawn(&id.0, &id.1);
                    let label = format!("{} {}", id.2, id.1);
                    view! {
                        <tr class:sel=same>
                            <td><button on:click=move |_| chosen.set(Some(id.clone()))><Icon name="chunk" colour="olive"/>{label}</button></td>
                            <td class="dim">{get("d_stratigrafica")}</td>
                            <td class="num" title=t("Disegnata", "Drawn")>{mark.then_some("✓")}</td>
                        </tr>
                    }
                }).collect_view();
                let publish = |what: &'static str, label: &'static str| view! {
                    <button class="plain" disabled=locked on:click=move |_| run.run(("pa_publish", json!({"what": what, "name": label})))>{label}</button>
                };
                view! {
                    <p><b>{all.site.clone()}</b></p>
                    {all.error.clone().map(|e| view! { <p class="bad">{e}</p> })}
                    <table><tbody>{rows}</tbody></table>
                    <div class="form">
                        <input size="3" value="1" aria-label="Area" disabled=locked on:input=move |e| new.update_value(|n| n.0 = event_target_value(&e))/>
                        <input size="5" placeholder="US" aria-label=t("Numero US", "Unit number") disabled=locked on:input=move |e| new.update_value(|n| n.1 = event_target_value(&e))/>
                        <select aria-label=t("Tipo", "Type") disabled=locked on:change=move |e| new.update_value(|n| n.2 = event_target_value(&e))><option>"US"</option><option>"USM"</option></select>
                        <button class="plain" id="us-add" disabled=locked on:click=move |_| {
                            let (area, us, tipo) = new.get_value();
                            if !us.trim().is_empty() {
                                chosen.set(Some((area.trim().to_string(), us.trim().to_string(), tipo.clone())));
                                run.run(("pa_us", json!({"area": area.trim(), "us": us.trim(), "tipo": tipo})));
                            }
                        }>{t("Nuova scheda", "New form")}</button>
                    </div>
                    {form(&all)}
                    <div class="form">
                        <button class="plain" id="matrix" on:click=move |_| matrix.set(true)><Icon name="align" colour="teal"/>"Matrix"</button>
                        <a class="button" href=format!("{}/database", base.get_value()) download>{t("Scarica il database", "Download the database")}</a>
                    </div>
                    <b>{t("Pubblica nel database", "Publish into the database")}</b>
                    <div class="form">{publish("orthomosaic", t("Ortofoto", "Orthomosaic"))}{publish("dem", "DEM")}{publish("model", t("Modello", "Model"))}</div>
                }.into_any()
            }
        }}
    }
}

/// The Harris matrix: a unit under those that cover, cut or fill it. Units are told by area and number.
#[component]
pub fn Matrix(database: Signal<Option<PyArchInit>>, open: RwSignal<bool>) -> impl IntoView {
    let drawing = move || {
        let Some(all) = database.get() else { return ().into_any() };
        let mut names: Vec<String> = Vec::new();
        let mut below: Vec<(String, String)> = Vec::new();
        let areas = all.units.iter().map(|u| u.get("area")).collect::<std::collections::BTreeSet<_>>().len();
        let label = |area: &str, us: &str| if areas > 1 { format!("{area}/{us}") } else { us.to_string() };
        for unit in &all.units {
            let (Some(area), Some(us)) = (unit.fields.get("area"), unit.fields.get("us")) else { continue };
            let name = label(area, us);
            if !names.contains(&name) {
                names.push(name);
            }
        }
        for unit in &all.units {
            let (Some(area), Some(us)) = (unit.fields.get("area"), unit.fields.get("us")) else { continue };
            for (word, other) in &unit.relations {
                let (here, there) = (label(area, us), label(area, other));
                let edge = match word.to_lowercase().as_str() {
                    "copre" | "taglia" | "riempie" | "si appoggia a" => (here, there),
                    "coperto da" | "tagliato da" | "riempito da" | "gli si appoggia" => (there, here),
                    _ => continue,
                };
                if names.contains(&edge.0) && names.contains(&edge.1) && !below.contains(&edge) {
                    below.push(edge);
                }
            }
        }
        // longest path from the top; bounded, so that a loop in the relations does not hang the page
        let mut level: HashMap<&String, usize> = names.iter().map(|n| (n, 0)).collect();
        for _ in 0..names.len() {
            for (up, down) in &below {
                let want = level.get(up).copied().unwrap_or(0) + 1;
                if let Some(now) = level.get_mut(down) {
                    *now = (*now).max(want.min(names.len()));
                }
            }
        }
        let mut rows: BTreeMap<usize, Vec<&String>> = BTreeMap::new();
        for n in &names {
            rows.entry(level[n]).or_default().push(n);
        }
        let width = rows.values().map(Vec::len).max().unwrap_or(1) as f64 * 90.0;
        let height = rows.len().max(1) as f64 * 70.0;
        let mut at = HashMap::new();
        for (row, (_, list)) in rows.iter().enumerate() {
            for (k, n) in list.iter().enumerate() {
                at.insert((*n).clone(), ((k as f64 + 0.5) * width / list.len() as f64, row as f64 * 70.0 + 30.0));
            }
        }
        let lines = below.iter().filter_map(|(up, down)| {
            let (a, b) = (at.get(up)?, at.get(down)?);
            Some(view! { <path d=format!("M{} {}V{}H{}V{}", a.0, a.1 + 15.0, (a.1 + b.1) / 2.0, b.0, b.1 - 15.0) fill="none" stroke="currentColor"></path> })
        }).collect_view();
        let boxes = at.iter().map(|(n, (x, y))| view! {
            <rect x=x - 30.0 y=y - 15.0 width="60" height="30" fill="none" stroke="currentColor" stroke-width="1.5"></rect>
            <text x=*x y=y + 5.0 text-anchor="middle" fill="currentColor">{n.clone()}</text>
        }).collect_view();
        view! { <svg width=width height=height viewBox=format!("0 0 {width} {height}")>{lines}{boxes}</svg> }.into_any()
    };
    view! {
        <Show when=move || open.get()>
            <div class="shade" on:click=move |e| if e.target() == e.current_target() { open.set(false) }>
                <div class="dialog big" role="dialog" aria-modal="true" aria-label="Matrix">
                    <h2>"Matrix"</h2>
                    <div class="matrix">{drawing}</div>
                    <div class="end"><button class="plain" on:click=move |_| open.set(false)>{t("Chiudi", "Close")}</button></div>
                </div>
            </div>
        </Show>
    }
}
