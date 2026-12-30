//! The plan drawn on: the unit polygons of the database, and the line or polygon being drawn.
use leptos::prelude::*;
use serde_json::{json, Value};

use crate::api::{t, Plan, PyArchInit};
use crate::photo::Canvas;
use crate::Icon;

#[derive(Clone, Copy, PartialEq)]
enum Drawing {
    Nothing,
    Unit,
    Section,
}

#[component]
pub fn PlanView(
    url: String,
    plan: Plan,
    database: Signal<Option<PyArchInit>>,
    /// Layers switched off in the Layer panel.
    hidden: RwSignal<std::collections::HashSet<String>>,
    locked: Signal<bool>,
    run: Callback<(&'static str, Value)>,
    note: RwSignal<String>,
) -> impl IntoView {
    let drawing = RwSignal::new(Drawing::Nothing);
    let points = RwSignal::new(Vec::<[f64; 2]>::new());
    let unit = StoredValue::new(("1".to_string(), String::new(), "US".to_string()));

    let start = move |what: Drawing| {
        unit.set_value(("1".to_string(), String::new(), "US".to_string())); // as the fields show
        points.set(Vec::new());
        drawing.set(what);
    };
    let click = Callback::new(move |(px, py): (f64, f64)| {
        points.update(|p| p.push(plan.world(px, py)));
        if drawing.get_untracked() == Drawing::Section && points.with_untracked(|p| p.len() == 2) {
            run.run(("section", json!({"points": points.get_untracked()})));
            start(Drawing::Nothing);
        }
    });
    let save = move |_| {
        let (area, us, tipo) = unit.get_value();
        let drawn = points.get_untracked();
        if us.trim().is_empty() || drawn.len() < 3 {
            note.set(t("Servono il numero dell'US e almeno tre punti.", "The unit number and at least three points are needed.").into());
            return;
        }
        run.run(("pa_draw", json!({"area": area.trim(), "us": us.trim(), "tipo": tipo, "points": drawn})));
        start(Drawing::Nothing);
    };
    let overlay = Callback::new(move |k: f64| {
        let path = move |world: &[[f64; 2]]| {
            world.iter().map(|w| { let (x, y) = plan.pixel(*w); format!("{x:.1},{y:.1}") }).collect::<Vec<_>>().join(" ")
        };
        let off = hidden.get();
        let labels = !off.contains(crate::layers::LABELS);
        let polygons: Vec<_> = database.get().map(|d| d.polygons).unwrap_or_default().into_iter()
            .filter(|p| !off.contains(&crate::layers::key(&p.area, &p.us, &p.tipo))).collect();
        // a unit in many pieces is named once, on the largest
        let area = |q: &[[f64; 2]]| q.windows(2).map(|w| w[0][0] * w[1][1] - w[1][0] * w[0][1]).sum::<f64>().abs();
        let mut largest = std::collections::HashMap::<(String, String, String), (usize, f64)>::new();
        for (k, p) in polygons.iter().enumerate() {
            let size = area(&p.points);
            let best = largest.entry((p.area.clone(), p.us.clone(), p.tipo.clone())).or_insert((k, size));
            if size > best.1 {
                *best = (k, size);
            }
        }
        let named: std::collections::HashSet<usize> = largest.values().map(|v| v.0).collect();
        let units = polygons.into_iter().enumerate().map(|(k_, p)| {
            let n = p.points.len().max(1) as f64;
            let centre = p.points.iter().fold([0.0, 0.0], |s, q| [s[0] + q[0] / n, s[1] + q[1] / n]);
            let (cx, cy) = plan.pixel(centre);
            let colour = if p.tipo == "USM" { "#ffd400" } else { "#ff2d55" };
            view! {
                <polygon points=path(&p.points) fill=colour fill-opacity="0.18" stroke=colour stroke-width=2.0 * k></polygon>
                {(labels && named.contains(&k_)).then(|| view! {
                    <text x=cx y=cy text-anchor="middle" fill="#fff" stroke="#000" stroke-width=3.0 * k paint-order="stroke" font-size=15.0 * k>
                        {format!("{} {}", p.tipo, p.us)}<title>{format!("area {}", p.area)}</title></text>
                })}
            }
        }).collect_view();
        let draft = points.get();
        view! {
            {units}
            <polyline points=path(&draft) fill="none" stroke="#00e5ff" stroke-width=2.0 * k></polyline>
            {draft.iter().map(|w| { let (x, y) = plan.pixel(*w); view! { <circle cx=x cy=y r=4.0 * k fill="#00e5ff"></circle> } }).collect_view()}
        }.into_any()
    });

    view! {
        <div class="photobar">
            <button class="plain" id="draw-unit" disabled=locked class:on=move || drawing.get() == Drawing::Unit
                on:click=move |_| start(Drawing::Unit)><Icon name="add" colour="red"/>{t("Disegna US", "Draw unit")}</button>
            <button class="plain" id="draw-section" disabled=locked class:on=move || drawing.get() == Drawing::Section
                on:click=move |_| start(Drawing::Section)><Icon name="measure" colour="indigo"/>{t("Sezione", "Section")}</button>
            <span class="grow dim">{move || match drawing.get() {
                Drawing::Nothing => t("Trascina per spostare, rotella per lo zoom.", "Drag to move, wheel to zoom."),
                Drawing::Unit => t("Clicca i vertici, poi Salva.", "Click the corners, then Save."),
                Drawing::Section => t("Clicca i due estremi della sezione.", "Click the two ends of the section."),
            }}</span>
            <Show when=move || drawing.get() == Drawing::Unit>
                <span>"Area"</span><input size="3" value="1" aria-label="Area" on:input=move |e| unit.update_value(|u| u.0 = event_target_value(&e))/>
                <select aria-label=t("Tipo", "Type") on:change=move |e| unit.update_value(|u| u.2 = event_target_value(&e))><option>"US"</option><option>"USM"</option></select>
                <input size="5" id="unit-number" placeholder="US" aria-label=t("Numero US", "Unit number") on:input=move |e| unit.update_value(|u| u.1 = event_target_value(&e))/>
                <button class="plain" on:click=move |_| points.update(|p| { p.pop(); })>{t("Indietro", "Back")}</button>
                <button class="primary" id="unit-save" on:click=save>{t("Salva", "Save")}</button>
            </Show>
            <Show when=move || drawing.get() != Drawing::Nothing>
                <button class="plain" on:click=move |_| start(Drawing::Nothing)>{t("Annulla", "Cancel")}</button>
            </Show>
        </div>
        <div class="stage"><Canvas url=url placing=Signal::derive(move || drawing.get() != Drawing::Nothing) place=click overlay=overlay/></div>
    }
}
