//! The plan drawn on: the unit polygons of the database, and the line or polygon being drawn.
use leptos::prelude::*;
use serde_json::{json, Value};

use crate::api::{t, Drawing as Free, Plan, PyArchInit};
use crate::photo::Canvas;
use crate::Icon;

#[derive(Clone, Copy, PartialEq)]
enum Drawing {
    Nothing,
    Unit,
    Section,
    Line,
    Polygon,
    Point,
    Spot,
    Crop,
    Move,
}

#[component]
pub fn PlanView(
    url: String,
    plan: Plan,
    database: Signal<Option<PyArchInit>>,
    free: Signal<Vec<Free>>,
    /// Layers switched off in the Layer panel.
    hidden: RwSignal<std::collections::HashSet<String>>,
    locked: Signal<bool>,
    run: Callback<(&'static str, Value)>,
    note: RwSignal<String>,
) -> impl IntoView {
    let drawing = RwSignal::new(Drawing::Nothing);
    let points = RwSignal::new(Vec::<[f64; 2]>::new());
    let unit = StoredValue::new(("1".to_string(), String::new(), "US".to_string()));
    let title = StoredValue::new(String::new());

    // the vertex being moved: whose it is, its shape, which one
    let held = StoredValue::new(None::<(Option<i64>, String, Vec<[f64; 2]>, usize)>);
    let start = move |what: Drawing| {
        unit.set_value(("1".to_string(), String::new(), "US".to_string())); // as the fields show
        title.set_value(String::new());
        held.set_value(None);
        points.set(Vec::new());
        drawing.set(what);
    };
    let grab = move |at: [f64; 2]| {
        let mut best: Option<(f64, Option<i64>, String, Vec<[f64; 2]>, usize)> = None;
        let polygons = database.get_untracked().map(|d| d.polygons).unwrap_or_default().into_iter().map(|p| {
            let mut ring = p.points;
            if ring.len() > 1 && ring.first() == ring.last() {
                ring.pop();
            }
            (Some(p.gid), String::new(), ring)
        });
        for (gid, id, shape) in polygons.chain(free.get_untracked().into_iter().filter(|d| d.kind != "point").map(|d| (None, d.id, d.points))) {
            for (k, q) in shape.iter().enumerate() {
                let far = (q[0] - at[0]).hypot(q[1] - at[1]);
                if best.as_ref().is_none_or(|b| far < b.0) {
                    best = Some((far, gid, id.clone(), shape.clone(), k));
                }
            }
        }
        best.map(|b| (b.1, b.2, b.3, b.4))
    };
    let click = Callback::new(move |(px, py): (f64, f64)| {
        if drawing.get_untracked() == Drawing::Move {
            let at = plan.world(px, py);
            match held.get_value() {
                None => {
                    held.set_value(grab(at));
                    if let Some((_, _, shape, k)) = held.get_value() {
                        points.set(vec![shape[k]]);
                    }
                }
                Some((gid, id, mut shape, k)) => {
                    shape[k] = at;
                    held.set_value(None);
                    points.set(Vec::new());
                    match gid {
                        Some(gid) => run.run(("pa_reshape", json!({"gid": gid, "points": shape}))),
                        None => run.run(("free_reshape", json!({"id": id, "points": shape}))),
                    }
                }
            }
            return;
        }
        points.update(|p| p.push(plan.world(px, py)));
        let n = points.with_untracked(Vec::len);
        match drawing.get_untracked() {
            Drawing::Section if n == 2 => {
                run.run(("section", json!({"points": points.get_untracked()})));
                start(Drawing::Nothing);
            }
            // one click is enough: sent twice because a command takes at least two points
            Drawing::Point | Drawing::Spot => {
                let at = points.get_untracked()[n - 1];
                if drawing.get_untracked() == Drawing::Spot {
                    run.run(("spot", json!({"points": [at, at]})));
                } else {
                    run.run(("free_add", json!({"kind": "point", "title": title.get_value(), "points": [at, at]})));
                }
                points.set(Vec::new());
            }
            _ => {}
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
    let finish = move |what: &'static str| {
        let drawn = points.get_untracked();
        let needed = if drawing.get_untracked() == Drawing::Line { 2 } else { 3 };
        if drawn.len() < needed {
            note.set(t("Servono più punti.", "More points are needed.").into());
            return;
        }
        match drawing.get_untracked() {
            Drawing::Line => run.run(("free_add", json!({"kind": "line", "title": title.get_value(), "points": drawn}))),
            Drawing::Polygon => run.run(("free_add", json!({"kind": "polygon", "title": title.get_value(), "points": drawn}))),
            _ => run.run(("crop", json!({"points": drawn, "what": what}))),
        }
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
        let drawn = free.get().into_iter().filter(|d| !off.contains(&crate::layers::free_key(&d.id))).map(|d| {
            let (x, y) = d.points.first().map(|w| plan.pixel(*w)).unwrap_or_default();
            let shape = match d.kind.as_str() {
                "line" => view! { <polyline points=path(&d.points) fill="none" stroke="#00e676" stroke-width=2.0 * k></polyline> }.into_any(),
                "polygon" => view! { <polygon points=path(&d.points) fill="#00e676" fill-opacity="0.12" stroke="#00e676" stroke-width=2.0 * k></polygon> }.into_any(),
                _ => view! { <circle cx=x cy=y r=4.0 * k fill="#00e676" stroke="#000" stroke-width=k></circle> }.into_any(),
            };
            view! {
                {shape}
                {labels.then(|| view! { <text x=x + 7.0 * k y=y - 6.0 * k fill="#c8ffd9" stroke="#000" stroke-width=3.0 * k paint-order="stroke" font-size=13.0 * k>{d.name.clone()}</text> })}
            }
        }).collect_view();
        let draft = points.get();
        view! {
            {units}
            {drawn}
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
            {[(Drawing::Line, "draw-line", "Linea", "Line"), (Drawing::Polygon, "draw-polygon", "Poligono", "Polygon"),
              (Drawing::Point, "draw-point", "Punto", "Point"), (Drawing::Spot, "draw-spot", "Quota", "Spot height"),
              (Drawing::Crop, "draw-crop", "Ritaglia", "Crop"), (Drawing::Move, "draw-move", "Sposta vertici", "Move vertices")].into_iter().map(|(what, id, it, en)| view! {
                <button class="plain" id=id disabled=locked class:on=move || drawing.get() == what on:click=move |_| start(what)>{t(it, en)}</button>
            }).collect_view()}
            <span class="grow dim">{move || match drawing.get() {
                Drawing::Nothing => t("Trascina per spostare, rotella per lo zoom.", "Drag to move, wheel to zoom."),
                Drawing::Unit => t("Clicca i vertici, poi Salva.", "Click the corners, then Save."),
                Drawing::Section => t("Clicca i due estremi della sezione.", "Click the two ends of the section."),
                Drawing::Line | Drawing::Polygon => t("Clicca i vertici, poi Salva.", "Click the vertices, then Save."),
                Drawing::Point => t("Clicca il punto.", "Click the point."),
                Drawing::Move => t("Clicca un vertice, poi dove portarlo.", "Click a vertex, then where to take it."),
                Drawing::Spot => t("Clicca dove vuoi la quota.", "Click where the height is wanted."),
                Drawing::Crop => t("Disegna la zona da tenere, poi scegli cosa ritagliare.", "Draw what to keep, then choose what to crop."),
            }}</span>
            <Show when=move || drawing.get() == Drawing::Unit>
                <span>"Area"</span><input size="3" value="1" aria-label="Area" on:input=move |e| unit.update_value(|u| u.0 = event_target_value(&e))/>
                <select aria-label=t("Tipo", "Type") on:change=move |e| unit.update_value(|u| u.2 = event_target_value(&e))><option>"US"</option><option>"USM"</option></select>
                <input size="5" id="unit-number" placeholder="US" aria-label=t("Numero US", "Unit number") on:input=move |e| unit.update_value(|u| u.1 = event_target_value(&e))/>
                <button class="plain" on:click=move |_| points.update(|p| { p.pop(); })>{t("Indietro", "Back")}</button>
                <button class="primary" id="unit-save" on:click=save>{t("Salva", "Save")}</button>
            </Show>
            <Show when=move || matches!(drawing.get(), Drawing::Line | Drawing::Polygon | Drawing::Point)>
                <input size="10" placeholder=t("nome", "name") aria-label=t("Nome del disegno", "Name of the drawing") on:input=move |e| title.set_value(event_target_value(&e))/>
            </Show>
            <Show when=move || matches!(drawing.get(), Drawing::Line | Drawing::Polygon)>
                <button class="primary" id="shape-save" on:click=move |_| finish("")>{t("Salva", "Save")}</button>
            </Show>
            <Show when=move || drawing.get() == Drawing::Crop>
                <button class="plain" on:click=move |_| finish("point_cloud")>{t("Ritaglia la nuvola", "Crop the cloud")}</button>
                <button class="plain" on:click=move |_| finish("model")>{t("Ritaglia il modello", "Crop the model")}</button>
            </Show>
            <Show when=move || drawing.get() != Drawing::Nothing>
                <button class="plain" on:click=move |_| start(Drawing::Nothing)>{t("Annulla", "Cancel")}</button>
            </Show>
        </div>
        <div class="stage"><Canvas url=url placing=Signal::derive(move || drawing.get() != Drawing::Nothing) place=click overlay=overlay/></div>
    }
}
