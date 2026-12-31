//! The plan drawn on: the unit polygons of the database, and the line or polygon being drawn.
use leptos::prelude::*;
use serde_json::{json, Value};

use crate::api::{t, Drawing as Free, Plan, PyArchInit, Sam, Contours};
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
    BreakLine,
    Sam,
    /// What a plugin asked to be drawn.
    Plugin,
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
    /// What SAM found last.
    sam: Signal<Option<Sam>>,
    contours: Signal<Option<Contours>>,
    /// The drawing a plugin waits for (kind, what it says), and where it goes (None: given up).
    asked: Signal<Option<(String, String)>>,
    drawn: Callback<Option<Vec<[f64; 2]>>>,
    run: Callback<(&'static str, Value)>,
    note: RwSignal<String>,
) -> impl IntoView {
    let drawing = RwSignal::new(Drawing::Nothing);
    let points = RwSignal::new(Vec::<[f64; 2]>::new());
    let unit = StoredValue::new(("1".to_string(), String::new(), "US".to_string()));
    let title = StoredValue::new(String::new());
    let line_kind = StoredValue::new("breakline".to_string());
    // SAM: the clicks asked with (world, 1 adds and 0 takes away), and whether the next one takes away
    let prompts = RwSignal::new((Vec::<[f64; 2]>::new(), String::new()));
    let removing = RwSignal::new(false);
    let seen = StoredValue::new([0.0_f64; 4]);
    let around = StoredValue::new(None::<[[f64; 2]; 2]>);
    // a plugin asks for a drawing: the tool is taken up, and put down when it stops asking
    Effect::new(move |_| {
        let wanted = asked.get();
        if wanted.is_some() {
            points.set(Vec::new());
            drawing.set(Drawing::Plugin);
        } else if drawing.get_untracked() == Drawing::Plugin {
            points.set(Vec::new());
            drawing.set(Drawing::Nothing);
        }
    });
    // what was found is shown only for the clicks as they are now
    let found = move || {
        let (points, labels) = prompts.get();
        sam.get().filter(|s| {
            !points.is_empty() && s.labels.starts_with(&labels) && s.prompts.len() == points.len().max(2)
                && points.iter().zip(&s.prompts).all(|(a, b)| (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6)
        })
    };
    // ask SAM with the clicks there are; a single one goes twice, a command takes at least two points
    let outline = move || {
        let (mut points, mut labels) = prompts.get_untracked();
        if points.len() == 1 {
            points.push(points[0]);
            labels.push_str(&labels.clone());
        }
        if let (false, Some(bounds)) = (points.is_empty(), around.get_value()) {
            run.run(("sam", json!({"points": points, "labels": labels, "bounds": bounds})));
        }
    };

    // the vertex being moved: whose it is, its shape, which one
    let held = StoredValue::new(None::<(Option<i64>, String, Vec<[f64; 2]>, usize)>);
    let start = move |what: Drawing| {
        if drawing.get_untracked() == Drawing::Plugin {
            drawn.run(None);
        }
        unit.set_value(("1".to_string(), String::new(), "US".to_string())); // as the fields show
        title.set_value(String::new());
        held.set_value(None);
        points.set(Vec::new());
        prompts.set((Vec::new(), String::new()));
        around.set_value(None);
        removing.set(false);
        line_kind.set_value("breakline".to_string());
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
        if drawing.get_untracked() == Drawing::Sam {
            if locked.get_untracked() {
                note.set(t("Aspetta il risultato di SAM.", "Wait for what SAM finds.").into());
                return;
            }
            let at = plan.world(px, py);
            let add = !removing.get_untracked();
            if !add && prompts.with_untracked(|a| a.0.is_empty()) {
                note.set(t("Prima clicca sull'oggetto da prendere.", "Click the object to take first.").into());
                return;
            }
            // what is in the frame at the first click, grown to hold the later ones
            let [x0, y0, x1, y1] = seen.get_value();
            let (a, b) = (plan.world(x0, y0), plan.world(x1, y1));
            let was = around.get_value().unwrap_or([[a[0].min(b[0]), a[1].min(b[1])], [a[0].max(b[0]), a[1].max(b[1])]]);
            around.set_value(Some([[was[0][0].min(at[0]), was[0][1].min(at[1])], [was[1][0].max(at[0]), was[1][1].max(at[1])]]));
            prompts.update(|a| {
                a.0.push(at);
                a.1.push(if add { '1' } else { '0' });
            });
            outline();
            return;
        }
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
            Drawing::Plugin if asked.get_untracked().is_some_and(|a| a.0 == "point") => {
                drawn.run(Some(points.get_untracked()));
                drawing.set(Drawing::Nothing);
                points.set(Vec::new());
            }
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
    let save_sam = move |_| {
        let (area, us, tipo) = unit.get_value();
        let Some(found) = found() else {
            note.set(t("Prima clicca sull'oggetto e aspetta il contorno.", "Click the object and wait for its outline first.").into());
            return;
        };
        if us.trim().is_empty() {
            note.set(t("Serve il numero dell'US.", "The unit number is needed.").into());
            return;
        }
        run.run(("pa_draw", json!({"area": area.trim(), "us": us.trim(), "tipo": tipo, "points": found.ring})));
        start(Drawing::Nothing);
    };
    let back_sam = move |_| {
        if locked.get_untracked() {
            return;
        }
        prompts.update(|a| {
            a.0.pop();
            a.1.pop();
        });
        outline();
    };
    let finish = move |what: &'static str| {
        let drawn = points.get_untracked();
        let open = drawing.get_untracked() == Drawing::Line
            || (drawing.get_untracked() == Drawing::BreakLine && line_kind.get_value() != "boundary");
        let needed = if open { 2 } else { 3 };
        if drawn.len() < needed {
            note.set(t("Servono più punti.", "More points are needed.").into());
            return;
        }
        match drawing.get_untracked() {
            Drawing::Line => run.run(("free_add", json!({"kind": "line", "title": title.get_value(), "points": drawn}))),
            Drawing::Polygon => run.run(("free_add", json!({"kind": "polygon", "title": title.get_value(), "points": drawn}))),
            Drawing::BreakLine => run.run(("line_add", json!({"kind": line_kind.get_value(), "title": title.get_value(), "points": drawn}))),
            _ => run.run(("crop", json!({"points": drawn, "what": what}))),
        }
        start(Drawing::Nothing);
    };
    let give = move |_| {
        let made = points.get_untracked();
        let needed = if asked.get_untracked().is_some_and(|a| a.0 == "line") { 2 } else { 3 };
        if made.len() < needed {
            note.set(t("Servono più punti.", "More points are needed.").into());
            return;
        }
        drawn.run(Some(made));
        drawing.set(Drawing::Nothing);
        points.set(Vec::new());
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
                "breakline" => view! { <polyline points=path(&d.points) fill="none" stroke="#ff7f0e" stroke-width=2.5 * k></polyline> }.into_any(),
                "soft" => view! { <polyline points=path(&d.points) fill="none" stroke="#2ca02c" stroke-width=2.0 * k stroke-dasharray=format!("{} {}", 8.0 * k, 5.0 * k)></polyline> }.into_any(),
                "boundary" => view! { <polygon points=path(&d.points) fill="none" stroke="#d62728" stroke-width=2.5 * k></polygon> }.into_any(),
                _ => view! { <circle cx=x cy=y r=4.0 * k fill="#00e676" stroke="#000" stroke-width=k></circle> }.into_any(),
            };
            view! {
                {shape}
                {labels.then(|| view! { <text x=x + 7.0 * k y=y - 6.0 * k fill="#c8ffd9" stroke="#000" stroke-width=3.0 * k paint-order="stroke" font-size=13.0 * k>{d.name.clone()}</text> })}
            }
        }).collect_view();
        let draft = points.get();
        let (clicks, labels) = prompts.get();
        let outline = found().map(|s| view! { <polygon points=path(&s.ring) fill="#00e5ff" fill-opacity="0.25" stroke="#00e5ff" stroke-width=2.0 * k></polygon> });
        let prompts = clicks.iter().zip(labels.chars()).map(|(w, l)| {
            let (x, y) = plan.pixel(*w);
            view! { <circle cx=x cy=y r=5.0 * k fill=if l == '1' { "#00e676" } else { "#ff3b30" } stroke="#000" stroke-width=k></circle> }
        }).collect_view();
        let levels = contours.get().filter(|_| !off.contains(crate::layers::CONTOURS)).map(|c| c.lines.into_iter().map(|l| {
            let named = l.index && !off.contains(crate::layers::LABELS);
            let (x, y) = l.points.get(l.points.len() / 2).map(|w| plan.pixel(*w)).unwrap_or_default();
            view! {
                <polyline points=path(&l.points) fill="none" stroke=if l.index { "#fff" } else { "#cfd8dc" } stroke-width=(if l.index { 1.8 } else { 0.9 }) * k><title>{format!("{:.3} m", l.z)}</title></polyline>
                {named.then(|| view! { <text x=x y=y fill="#fff" stroke="#000" stroke-width=3.0 * k paint-order="stroke" font-size=11.0 * k>{format!("{:.2}", l.z)}</text> })}
            }
        }).collect_view());
        view! {
            {levels}
            {outline}
            {prompts}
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
              (Drawing::Crop, "draw-crop", "Ritaglia", "Crop"), (Drawing::Move, "draw-move", "Sposta vertici", "Move vertices"),
              (Drawing::BreakLine, "draw-breakline", "Linea di rottura", "Break line"), (Drawing::Sam, "draw-sam", "SAM", "SAM")].into_iter().map(|(what, id, it, en)| view! {
                <button class="plain" id=id disabled=locked class:on=move || drawing.get() == what on:click=move |_| start(what)>{t(it, en)}</button>
            }).collect_view()}
            <span class="grow dim">{move || match drawing.get() {
                Drawing::Nothing => t("Trascina per spostare, rotella per lo zoom.", "Drag to move, wheel to zoom."),
                Drawing::Unit => t("Clicca i vertici, poi Salva.", "Click the corners, then Save."),
                Drawing::Plugin => t("Il plugin aspetta un disegno: clicca, poi Salva.", "The plugin waits for a drawing: click, then Save."),
                Drawing::Section => t("Clicca i due estremi della sezione.", "Click the two ends of the section."),
                Drawing::Line | Drawing::Polygon => t("Clicca i vertici, poi Salva.", "Click the vertices, then Save."),
                Drawing::Point => t("Clicca il punto.", "Click the point."),
                Drawing::Move => t("Clicca un vertice, poi dove portarlo.", "Click a vertex, then where to take it."),
                Drawing::Spot => t("Clicca dove vuoi la quota.", "Click where the height is wanted."),
                Drawing::Crop => t("Disegna la zona da tenere, poi scegli cosa ritagliare.", "Draw what to keep, then choose what to crop."),
                Drawing::BreakLine => t("Clicca i vertici, poi Salva: le quote vengono dal DEM.", "Click the vertices, then Save: the heights come from the DEM."),
                Drawing::Sam => t("Clicca sull'oggetto; altri clic correggono. Poi il numero e Salva.", "Click the object; more clicks correct it. Then the number and Save."),
            }}</span>
            <Show when=move || matches!(drawing.get(), Drawing::Unit | Drawing::Sam)>
                <span>"Area"</span><input size="3" value="1" aria-label="Area" on:input=move |e| unit.update_value(|u| u.0 = event_target_value(&e))/>
                <select aria-label=t("Tipo", "Type") on:change=move |e| unit.update_value(|u| u.2 = event_target_value(&e))><option>"US"</option><option>"USM"</option></select>
                <input size="5" id="unit-number" placeholder="US" aria-label=t("Numero US", "Unit number") on:input=move |e| unit.update_value(|u| u.1 = event_target_value(&e))/>
            </Show>
            <Show when=move || drawing.get() == Drawing::Unit>
                <button class="plain" on:click=move |_| points.update(|p| { p.pop(); })>{t("Indietro", "Back")}</button>
                <button class="primary" id="unit-save" on:click=save>{t("Salva", "Save")}</button>
            </Show>
            <Show when=move || drawing.get() == Drawing::Plugin>
                <b>{move || asked.get().map(|a| a.1).unwrap_or_default()}</b>
                <button class="primary" id="plugin-save" on:click=give>{t("Salva", "Save")}</button>
            </Show>
            <Show when=move || drawing.get() == Drawing::Sam>
                <label class="tick"><input type="checkbox" id="sam-remove" prop:checked=move || removing.get() on:change=move |e| removing.set(event_target_checked(&e))/>{t("Il clic toglie", "A click takes away")}</label>
                <button class="plain" on:click=back_sam>{t("Indietro", "Back")}</button>
                <button class="primary" id="sam-save" disabled=move || locked.get() || found().is_none() on:click=save_sam>{t("Salva", "Save")}</button>
            </Show>
            <Show when=move || drawing.get() == Drawing::BreakLine>
                <select id="line-kind" aria-label=t("Tipo di linea", "Kind of line") on:change=move |e| line_kind.set_value(event_target_value(&e))>
                    <option value="breakline">{t("Linea di rottura", "Break line")}</option>
                    <option value="soft">{t("Linea morbida", "Soft line")}</option>
                    <option value="boundary">{t("Contorno", "Outline")}</option>
                </select>
            </Show>
            <Show when=move || matches!(drawing.get(), Drawing::Line | Drawing::Polygon | Drawing::Point | Drawing::BreakLine)>
                <input size="10" placeholder=t("nome", "name") aria-label=t("Nome del disegno", "Name of the drawing") on:input=move |e| title.set_value(event_target_value(&e))/>
            </Show>
            <Show when=move || matches!(drawing.get(), Drawing::Line | Drawing::Polygon | Drawing::BreakLine)>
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
        <div class="stage"><Canvas url=url placing=Signal::derive(move || drawing.get() != Drawing::Nothing) place=click seen=seen overlay=overlay/></div>
    }
}
