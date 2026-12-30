//! The layers drawn on the plan, as the Layer panel of the desktop: shown or hidden, with their attributes.
use std::collections::HashSet;

use leptos::prelude::*;
use serde_json::Value;

use crate::api::{t, PyArchInit};
use crate::Icon;

/// The key of the labels in the set of what is hidden.
pub const LABELS: &str = "labels";

pub fn key(area: &str, us: &str, tipo: &str) -> String {
    format!("{tipo}|{area}|{us}")
}

#[component]
pub fn Layers(
    database: Signal<Option<PyArchInit>>,
    hidden: RwSignal<HashSet<String>>,
    locked: Signal<bool>,
    run: Callback<(&'static str, Value)>,
    /// Bring the drawing into view.
    show: Callback<()>,
) -> impl IntoView {
    let _ = (locked, run);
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
            if names.is_empty() {
                return view! { <p class="dim">{t("Nessun disegno su questo chunk: usa Disegna US nella scheda Disegno.", "Nothing drawn on this chunk: use Draw unit in the Drawing tab.")}</p> }.into_any();
            }
            let every: Vec<String> = names.iter().map(|(a, u, k)| key(a, u, k)).collect();
            let all_keys = StoredValue::new(every);
            let rows = names.iter().map(|(area, us, tipo)| {
                let name = key(area, us, tipo);
                let parts = polygons.iter().filter(|p| &p.area == area && &p.us == us && &p.tipo == tipo).count();
                let label = format!("{tipo} {us}");
                let chosen = { let name = name.clone(); move || selected.get().as_ref() == Some(&name) };
                let pick = { let name = name.clone(); move |_| { selected.set(Some(name.clone())); show.run(()); } };
                view! {
                    <tr class:sel=chosen>
                        <td>{tick(name)}</td>
                        <td><button on:click=pick><Icon name="mesh" colour="red"/>{label}</button></td>
                        <td class="num dim">{(parts > 1).then(|| format!("{parts} {}", t("parti", "parts")))}</td>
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
                <table><tbody>{rows}</tbody></table>
                {attributes}
            }.into_any()
        }}
    }
}
