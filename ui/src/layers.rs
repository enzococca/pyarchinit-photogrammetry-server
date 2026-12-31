//! The layers drawn on the plan, as the Layer panel of the desktop: shown or hidden, with their attributes.
use std::collections::HashSet;

use leptos::prelude::*;
use serde_json::{json, Value};

use crate::api::{t, Drawing, PyArchInit, Contours};
use crate::Icon;

/// The key of the labels in the set of what is hidden.
pub const LABELS: &str = "labels";
pub const CONTOURS: &str = "contours";

pub fn key(area: &str, us: &str, tipo: &str) -> String {
    format!("{tipo}|{area}|{us}")
}

pub fn free_key(id: &str) -> String {
    format!("free|{id}")
}

#[component]
pub fn Layers(
    free: Signal<Vec<Drawing>>,
    database: Signal<Option<PyArchInit>>,
    contours: Signal<Option<Contours>>,
    hidden: RwSignal<HashSet<String>>,
    locked: Signal<bool>,
    run: Callback<(&'static str, Value)>,
    /// Bring the drawing into view.
    show: Callback<()>,
) -> impl IntoView {
    let selected = RwSignal::new(None::<String>);
    let tick = move |name: String| {
        let on = { let name = name.clone(); move || !hidden.get().contains(&name) };
        view! {
            <input type="checkbox" aria-label=t("Visibile", "Visible") prop:checked=on on:change=move |e| hidden.update(|h| {
                if event_target_checked(&e) { h.remove(&name); } else { h.insert(name.clone()); }
            })/>
        }
    };
    view! {
        {move || {
            let all = database.get();
            let polygons = all.as_ref().map(|d| d.polygons.clone()).unwrap_or_default();
            let mut names: Vec<(String, String, String)> = Vec::new();
            for p in &polygons {
                let one = (p.area.clone(), p.us.clone(), p.tipo.clone());
                if !names.contains(&one) {
                    names.push(one);
                }
            }
            if names.is_empty() && free.get().is_empty() && contours.with(Option::is_none) {
                return view! { <p class="dim">{t("Nessun disegno su questo chunk: usa Disegna US nella scheda Disegno.", "Nothing drawn on this chunk: use Draw unit in the Drawing tab.")}</p> }.into_any();
            }
            let every: Vec<String> = names.iter().map(|(a, u, k)| key(a, u, k)).collect();
            let all_keys = StoredValue::new(every);
            let rows = names.iter().map(|(area, us, tipo)| {
                let name = key(area, us, tipo);
                let parts = polygons.iter().filter(|p| &p.area == area && &p.us == us && &p.tipo == tipo).count();
                let label = format!("{tipo} {us}");
                let gids: Vec<i64> = polygons.iter().filter(|p| &p.area == area && &p.us == us && &p.tipo == tipo).map(|p| p.gid).collect();
                let chosen = { let name = name.clone(); move || selected.get().as_ref() == Some(&name) };
                let pick = { let name = name.clone(); move |_| { selected.set(Some(name.clone())); show.run(()); } };
                view! {
                    <tr class:sel=chosen>
                        <td>{tick(name)}</td>
                        <td><button on:click=pick><Icon name="mesh" colour="red"/>{label}</button></td>
                        <td class="num dim">{(parts > 1).then(|| format!("{parts} {}", t("parti", "parts")))}</td>
                        <td>{gids.into_iter().take(1).map(|gid| view! { <button title=t("Cancella il disegno (la scheda resta)", "Delete the drawing (the form stays)") disabled=locked
                            on:click=move |_| run.run(("pa_erase", json!({"gid": gid})))><Icon name="delete" colour="red"/></button> }).collect_view()}</td>
                    </tr>
                }
            }).collect_view();
            let attributes = move || {
                let name = selected.get()?;
                let record = database.get()?.units.into_iter().find(|u| {
                    let get = |k: &str| u.get(k).cloned().unwrap_or_default();
                    key(&get("area"), &get("us"), &get("unita_tipo")) == name
                })?;
                let mut fields: Vec<(String, String)> = record.fields.into_iter().filter(|(_, v)| !v.is_empty()).collect();
                fields.sort();
                Some(view! {
                    <p><b>{t("Attributi", "Attributes")}</b></p>
                    <table><tbody>{fields.into_iter().map(|(k, v)| view! { <tr><td class="dim">{k}</td><td>{v}</td></tr> }).collect_view()}</tbody></table>
                })
            };
            view! {
                <div class="form">
                    <button class="plain" on:click=move |_| hidden.update(|h| h.retain(|k| k == LABELS))>{t("Tutti", "All")}</button>
                    <button class="plain" on:click=move |_| hidden.update(|h| h.extend(all_keys.get_value()))>{t("Nessuno", "None")}</button>
                    <label class="tick">{tick(LABELS.to_string())}{t("Etichette", "Labels")}</label>
                </div>
                {contours.with(Option::is_some).then(|| view! { <label class="tick">{tick(CONTOURS.to_string())}{t("Curve di livello", "Contour lines")}</label> })}
                <table><tbody>{rows}</tbody></table>
                {move || {
                    let drawn = free.get();
                    (!drawn.is_empty()).then(|| view! {
                        <p><b>{t("Disegno libero", "Free drawing")}</b></p>
                        <table><tbody>{drawn.into_iter().map(|d| {
                            let id = d.id.clone();
                            let kind = match d.kind.as_str() {
                                "line" => t("linea", "line"), "polygon" => t("poligono", "polygon"), "breakline" => t("di rottura", "break line"),
                                "soft" => t("morbida", "soft line"), "boundary" => t("contorno", "outline"), _ => t("punto", "point") };
                            view! {
                                <tr><td>{tick(free_key(&d.id))}</td><td>{d.name.clone()}</td><td class="dim">{kind}</td>
                                    <td><button title=t("Cancella", "Delete") disabled=locked on:click=move |_| run.run(("free_remove", json!({"id": id})))><Icon name="delete" colour="red"/></button></td></tr>
                            }
                        }).collect_view()}</tbody></table>
                    })
                }}
                {attributes}
            }.into_any()
        }}
    }
}
