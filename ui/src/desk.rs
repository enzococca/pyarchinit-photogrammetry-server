//! The plugins' windows of the desktop program: whatever the server describes is drawn here, and what the
//! person does on it is sent back.
use std::collections::VecDeque;
use std::time::Duration;

use gloo_net::http::Request;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::{json, Value};
use web_sys::wasm_bindgen::JsCast;
use web_sys::MouseEvent;

use crate::api::{refusal, t};

/// The panel's state, shared with the plan (which draws what a plugin asks for).
#[derive(Clone, Copy)]
pub struct Desk {
    pub open: RwSignal<bool>,
    pub reply: RwSignal<Value>,
    pane: RwSignal<String>,
    queue: StoredValue<VecDeque<Value>>,
    waiting: RwSignal<bool>,
    base: StoredValue<String>,
    note: RwSignal<String>,
    /// The project changed: its tree, drawings and documents are read again.
    changed: Callback<()>,
    /// Pages a plugin opened: a browser opens them only on a click.
    pages: RwSignal<Vec<String>>,
    /// The button being held down (Jarvis's "hold to talk").
    pressed: StoredValue<Option<i64>>,
    /// Where the mouse went down on the 2D view.
    from: StoredValue<Option<(f64, f64)>>,
    /// The field Enter was pressed in: typed in again once the pane is drawn anew.
    typing: StoredValue<Option<i64>>,
}

impl Desk {
    pub fn new(base: String, note: RwSignal<String>, changed: Callback<()>) -> Desk {
        Desk {
            open: RwSignal::new(false),
            reply: RwSignal::new(Value::Null),
            pane: RwSignal::new(String::new()),
            queue: StoredValue::new(VecDeque::new()),
            waiting: RwSignal::new(false),
            base: StoredValue::new(base),
            note,
            changed,
            typing: StoredValue::new(None),
            pages: RwSignal::new(Vec::new()),
            pressed: StoredValue::new(None),
            from: StoredValue::new(None),
        }
    }

    /// The drawing a plugin is waiting for: its kind and what it says about it.
    pub fn asked(self) -> Signal<Option<(String, String)>> {
        Signal::derive(move || {
            self.reply.with(|r| r["draw"]["kind"].as_str().map(|k| (k.to_string(), r["draw"]["hint"].as_str().unwrap_or_default().to_string())))
        })
    }

    /// Requests go one at a time, in the order they were made.
    pub fn send(self, request: Value) {
        self.queue.update_value(|q| q.push_back(request));
        if !self.waiting.get_untracked() {
            self.next();
        }
    }

    fn next(self) {
        let mut request = None;
        self.queue.update_value(|q| request = q.pop_front());
        let Some(mut request) = request else {
            self.waiting.set(false);
            return;
        };
        self.waiting.set(true);
        if let Some(map) = request.as_object_mut() {
            map.entry("lang").or_insert_with(|| json!(crate::api::language()));
            map.entry("pane").or_insert_with(|| json!(self.pane.get_untracked()));
        }
        let op = request["op"].as_str().unwrap_or_default().to_string();
        spawn_local(async move {
            let sent = match Request::post(&format!("{}/desk", self.base.get_value())).json(&request) {
                Ok(r) => r.send().await,
                Err(e) => Err(e),
            };
            match sent {
                Ok(response) if response.ok() => match response.json::<Value>().await {
                    Ok(answer) if answer["ok"] == true => {
                        let busy = answer["busy"] == true;
                        let pages = list(&answer["open"]);
                        if !pages.is_empty() {
                            self.pages.update(|p| p.extend(pages.iter().map(text)));
                        }
                        if self.reply.with_untracked(|r| r != &answer) {
                            self.reply.set(answer);
                        }
                        if op != "show" {
                            self.changed.run(());
                        }
                        if busy && self.queue.with_value(VecDeque::is_empty) {
                            set_timeout(move || if self.open.get_untracked() { self.send(json!({"op": "show"})) }, Duration::from_millis(1200));
                        }
                    }
                    Ok(answer) => {
                        self.note.set(answer["message"].as_str().unwrap_or_default().to_string());
                        self.queue.update_value(VecDeque::clear);
                    }
                    Err(e) => self.note.set(e.to_string()),
                },
                Ok(response) => {
                    self.note.set(refusal(response.status()));
                    self.queue.update_value(VecDeque::clear);
                }
                Err(e) => self.note.set(e.to_string()),
            }
            self.next();
        });
    }

    pub fn show(self, pane: String) {
        self.pane.set(pane);
        self.send(json!({"op": "show"}));
    }
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

fn list(v: &Value) -> Vec<Value> {
    v.as_array().cloned().unwrap_or_default()
}

fn children(desk: Desk, node: &Value) -> Vec<AnyView> {
    list(&node["c"]).iter().map(|c| draw(desk, c)).collect()
}

/// One node of the description.
fn draw(desk: Desk, node: &Value) -> AnyView {
    let n = node["n"].clone();
    let off = node["off"] == true;
    let tip = text(&node["tip"]);
    let set = {
        let n = n.clone();
        move |v: Value| desk.send(json!({"op": "set", "n": n, "v": v}))
    };
    let caption = text(&node["text"]);
    match node["t"].as_str().unwrap_or_default() {
        "col" => view! { <div class="dk-col">{children(desk, node)}</div> }.into_any(),
        "row" => view! { <div class="dk-row">{children(desk, node)}</div> }.into_any(),
        "field" => view! { <div class="dk-field">{children(desk, node)}</div> }.into_any(),
        "group" => {
            let title = text(&node["title"]);
            let tick = node["value"].as_bool().map(|v| {
                let set = set.clone();
                view! { <input type="checkbox" prop:checked=v on:change=move |e| set(json!(event_target_checked(&e)))/> }
            });
            view! { <fieldset class="dk-group"><legend>{tick}{title}</legend>{children(desk, node)}</fieldset> }.into_any()
        }
        "tabs" => {
            let chosen = node["value"].as_i64().unwrap_or(0);
            let heads = list(&node["titles"]).iter().enumerate().map(|(k, title)| {
                let set = set.clone();
                view! { <button class:on=k as i64 == chosen on:click=move |_| set(json!(k))>{text(title)}</button> }
            }).collect_view();
            view! { <div class="dk-col"><div class="tabs">{heads}</div>{children(desk, node)}</div> }.into_any()
        }
        "label" => view! { <p class="dk-label" title=tip>{caption}</p> }.into_any(),
        "image" if node["gestures"] == true => {
            let src = text(&node["src"]);
            // where on the picture, as fractions of it
            let at = |e: &MouseEvent| {
                let img = event_target::<web_sys::HtmlImageElement>(e);
                (e.offset_x() as f64 / img.client_width().max(1) as f64, e.offset_y() as f64 / img.client_height().max(1) as f64)
            };
            view! {
                <img class="dk-image press" src=src alt=t("Vista 2D del programma", "The program's 2D view") draggable="false" tabindex="0"
                    on:mousedown=move |e: MouseEvent| { if e.button() == 0 { desk.from.set_value(Some(at(&e))); } }
                    on:mouseup=move |e: MouseEvent| {
                        // the second release of a double click: the program gets it with the double click
                        if e.detail() > 1 { desk.from.set_value(None); return; }
                        let Some((x, y)) = desk.from.get_value() else { return };
                        desk.from.set_value(None);
                        let (x2, y2) = at(&e);
                        let kind = if (x2 - x).abs() + (y2 - y).abs() > 0.01 { "drag" } else { "click" };
                        desk.send(json!({"op": "gesture", "kind": kind, "x": x, "y": y, "x2": x2, "y2": y2, "shift": e.shift_key()}));
                    }
                    on:dblclick=move |e: MouseEvent| { let (x, y) = at(&e); desk.send(json!({"op": "gesture", "kind": "double", "x": x, "y": y})); }
                    on:contextmenu=move |e: MouseEvent| { e.prevent_default(); let (x, y) = at(&e); desk.send(json!({"op": "gesture", "kind": "right", "x": x, "y": y})); }
                    on:wheel=move |e: web_sys::WheelEvent| {
                        e.prevent_default();
                        let (x, y) = at(&e);
                        let delta = if e.delta_y() < 0.0 { 120 } else { -120 };
                        // one notch at a time: a trackpad sends far more than the program can draw
                        if !desk.waiting.get_untracked() { desk.send(json!({"op": "gesture", "kind": "wheel", "x": x, "y": y, "delta": delta})); }
                    }
                    on:keydown=move |e: web_sys::KeyboardEvent| {
                        let key = e.key();
                        if ["Escape", "Enter", "Backspace", "Delete"].contains(&key.as_str()) {
                            e.prevent_default();
                            desk.send(json!({"op": "gesture", "kind": "key", "key": key}));
                        }
                    }/>
            }.into_any()
        }
        "image" => {
            let pressed = node["press"] == true;
            let src = text(&node["src"]);
            view! {
                <img class="dk-image" class:press=pressed src=src alt="" title=tip on:click=move |e: MouseEvent| {
                    if !pressed { return; }
                    let at = event_target::<web_sys::HtmlImageElement>(&e);
                    let (w, h) = (at.client_width().max(1) as f64, at.client_height().max(1) as f64);
                    desk.send(json!({"op": "press", "n": n, "x": e.offset_x() as f64 / w, "y": e.offset_y() as f64 / h}));
                }/>
            }.into_any()
        }
        "button" if node["hold"] == true => {
            let number = n.as_i64().unwrap_or(0);
            view! {
                <button class="primary" title=tip disabled=off on:pointerdown=move |_| {
                    desk.pressed.set_value(Some(number));
                    desk.send(json!({"op": "down", "n": number}));
                }>{caption}</button>
            }.into_any()
        }
        "button" if node["action"].is_string() => {
            let id = text(&node["action"]);
            view! { <button class="plain" on:click=move |_| desk.send(json!({"op": "action", "id": id.clone()}))>{caption}</button> }.into_any()
        }
        "button" => view! {
            <button class="plain" class:on=node["down"] == true title=tip disabled=off
                on:click=move |_| desk.send(json!({"op": "click", "n": n}))>{caption}</button>
        }.into_any(),
        kind @ ("check" | "radio") => {
            let box_type = if kind == "check" { "checkbox" } else { "radio" };
            let value = node["value"] == true;
            view! {
                <label class="tick" title=tip><input type=box_type prop:checked=value disabled=off
                    on:change=move |e| set(json!(event_target_checked(&e)))/>{caption}</label>
            }.into_any()
        }
        "combo" => {
            let chosen = node["value"].as_i64().unwrap_or(-1);
            let options = list(&node["items"]).iter().enumerate().map(|(k, item)| {
                view! { <option value=k.to_string() selected=k as i64 == chosen>{text(item)}</option> }
            }).collect_view();
            if node["editable"] == true {
                view! { <input class="dk-input" title=tip disabled=off prop:value=caption on:change=move |e| set(json!(event_target_value(&e)))/> }.into_any()
            } else {
                view! {
                    <select title=tip disabled=off on:change=move |e| {
                        if let Ok(k) = event_target_value(&e).parse::<i64>() { set(json!(k)) }
                    }>{options}</select>
                }.into_any()
            }
        }
        "spin" => {
            let number = |key: &str| node[key].as_f64().unwrap_or(0.0);
            let decimals = node["decimals"].as_u64().unwrap_or(0) as usize;
            let shown = format!("{:.*}", decimals, number("value"));
            let special = if number("value") == number("min") { text(&node["special"]) } else { String::new() };
            view! {
                <span class="dk-spin" title=tip>{text(&node["prefix"])}
                    <input type="number" disabled=off prop:value=shown min=number("min").to_string() max=number("max").to_string() step=number("step").to_string()
                        on:change=move |e| { if let Ok(v) = event_target_value(&e).replace(',', ".").parse::<f64>() { set(json!(v)) } }/>
                    {text(&node["suffix"])}<i class="dim">{special}</i></span>
            }.into_any()
        }
        "edit" => {
            let kind = if node["secret"] == true { "password" } else { "text" };
            let number = n.as_i64().unwrap_or(0);
            view! {
                <input id=format!("dk{number}") class="dk-input" on:keydown=move |e: web_sys::KeyboardEvent| {
                    if e.key() == "Enter" {
                        e.prevent_default();
                        desk.typing.set_value(Some(number));
                        desk.send(json!({"op": "set", "n": number, "v": event_target_value(&e), "enter": true}));
                    }
                } type=kind title=tip disabled=off readonly=node["readonly"] == true prop:value=text(&node["value"])
                    placeholder=text(&node["hint"]) on:change=move |e| set(json!(event_target_value(&e)))/>
            }.into_any()
        }
        "text" => view! {
            <textarea class="dk-input" rows="6" title=tip disabled=off readonly=node["readonly"] == true placeholder=text(&node["hint"])
                prop:value=text(&node["value"]) on:change=move |e| set(json!(event_target_value(&e)))></textarea>
        }.into_any(),
        "slider" => view! {
            <input type="range" title=tip disabled=off prop:value=node["value"].to_string() min=node["min"].to_string() max=node["max"].to_string()
                on:change=move |e| { if let Ok(v) = event_target_value(&e).parse::<i64>() { set(json!(v)) } }/>
        }.into_any(),
        "progress" => match node["value"].as_f64() {
            Some(v) => view! { <progress max="1" value=v></progress> }.into_any(),
            None => view! { <progress></progress> }.into_any(),
        },
        "table" => table(desk, node),
        "list" => {
            let chosen: Vec<i64> = list(&node["selected"]).iter().filter_map(Value::as_i64).collect();
            let checks = list(&node["checks"]);
            let rows = list(&node["items"]).iter().enumerate().map(|(k, item)| {
                let tick = checks.get(k).and_then(Value::as_bool).map(|v| {
                    let n = n.clone();
                    view! { <input type="checkbox" prop:checked=v on:change=move |e| desk.send(json!({"op": "cell", "n": n, "row": k, "v": event_target_checked(&e)}))/> }
                });
                let (one, two) = (n.clone(), n.clone());
                view! {
                    <li class:sel=chosen.contains(&(k as i64))>{tick}<button disabled=off
                        on:click=move |_| desk.send(json!({"op": "row", "n": one, "row": k}))
                        on:dblclick=move |_| desk.send(json!({"op": "row", "n": two, "row": k, "double": true}))>{text(item)}</button></li>
                }
            }).collect_view();
            view! { <ul class="dk-list" title=tip>{rows}</ul> }.into_any()
        }
        "tree" => {
            let heads = list(&node["headers"]).iter().map(|h| view! { <span>{text(h)}</span> }).collect_view();
            view! { <div class="dk-tree"><div class="dk-head dim">{heads}</div><ul>{branches(desk, &n, &node["rows"])}</ul></div> }.into_any()
        }
        "menu" => list(&node["items"]).iter().enumerate().map(|(k, item)| {
            let n = n.clone();
            view! { <button class="plain" on:click=move |_| desk.send(json!({"op": "menu", "n": n, "v": k}))>{text(item)}</button> }
        }).collect_view().into_any(),
        _ => ().into_any(),
    }
}

fn branches(desk: Desk, n: &Value, rows: &Value) -> Vec<AnyView> {
    list(rows).iter().map(|row| {
        let id = text(&row["id"]);
        let cells = list(&row["text"]).iter().map(|c| view! { <span>{text(c)}</span> }).collect_view();
        let tick = row["check"].as_bool().map(|v| {
            let (n, id) = (n.clone(), id.clone());
            view! { <input type="checkbox" prop:checked=v on:change=move |e| desk.send(json!({"op": "cell", "n": n, "row": 0, "row_id": id, "v": event_target_checked(&e)}))/> }
        });
        let (one, two, first, second) = (n.clone(), n.clone(), id.clone(), id.clone());
        let inside = branches(desk, n, &row["c"]);
        view! {
            <li><div class:sel=row["selected"] == true>{tick}<button
                on:click=move |_| desk.send(json!({"op": "row", "n": one, "row": 0, "row_id": first}))
                on:dblclick=move |_| desk.send(json!({"op": "row", "n": two, "row": 0, "row_id": second, "double": true}))>{cells}</button></div>
                <ul>{inside}</ul></li>
        }.into_any()
    }).collect()
}

fn table(desk: Desk, node: &Value) -> AnyView {
    let n = node["n"].clone();
    let at = list(&node["at"]);
    let columns = list(&node["columns"]);
    let chosen: Vec<i64> = list(&node["selected"]).iter().filter_map(Value::as_i64).collect();
    let heads = list(&node["headers"]).iter().map(|h| view! { <th>{text(h)}</th> }).collect_view();
    let rows = list(&node["rows"]).iter().enumerate().map(|(r, cells)| {
        let row = at.get(r).and_then(Value::as_i64).unwrap_or(r as i64);
        let made = list(cells).iter().enumerate().map(|(c, cell)| {
            let col = columns.get(c).and_then(Value::as_i64).unwrap_or(c as i64);
            if cell["w"].is_object() {
                return view! { <td>{draw(desk, &cell["w"])}</td> }.into_any();
            }
            let tick = cell["check"].as_bool().map(|v| {
                let n = n.clone();
                view! { <input type="checkbox" prop:checked=v on:change=move |e| desk.send(json!({"op": "cell", "n": n, "row": row, "col": col, "v": event_target_checked(&e)}))/> }
            });
            if cell["edit"] == true {
                let n = n.clone();
                return view! { <td>{tick}<input class="dk-cell" prop:value=text(&cell["text"])
                    on:change=move |e| desk.send(json!({"op": "cell", "n": n, "row": row, "col": col, "v": event_target_value(&e)}))/></td> }.into_any();
            }
            view! { <td>{tick}{text(&cell["text"])}</td> }.into_any()
        }).collect_view();
        let (one, two) = (n.clone(), n.clone());
        view! {
            <tr class:sel=chosen.contains(&row)
                on:click=move |_| desk.send(json!({"op": "row", "n": one, "row": row}))
                on:dblclick=move |_| desk.send(json!({"op": "row", "n": two, "row": row, "double": true}))>{made}</tr>
        }
    }).collect_view();
    view! { <div class="dk-table" title=text(&node["tip"])><table><thead><tr>{heads}</tr></thead><tbody>{rows}</tbody></table></div> }.into_any()
}

#[wasm_bindgen::prelude::wasm_bindgen]
extern "C" {
    // voice.js
    #[wasm_bindgen(js_namespace = ppgVoice, js_name = start)]
    fn voice_start(url: &str);
    #[wasm_bindgen(js_namespace = ppgVoice, js_name = stop)]
    pub fn voice_stop();
}

#[component]
pub fn DeskPanel(desk: Desk, width: RwSignal<f64>) -> impl IntoView {
    let reply = desk.reply;
    let heads = Memo::new(move |_| reply.with(|r| (list(&r["panes"]), list(&r["actions"]))));
    let choosers = move || {
        let (panes, actions) = heads.get();
        let shown = desk.pane.get();
        let options = panes.iter().filter(|p| p["id"] != "console" && p["id"] != "assistant").map(|p| {
            let id = text(&p["id"]);
            view! { <option value=id.clone() selected=id == shown>{text(&p["title"])}</option> }
        }).collect_view();
        let mut menus: Vec<(String, Vec<(String, String)>)> = Vec::new();
        for a in &actions {
            let menu = text(&a["menu"]);
            if menus.last().is_none_or(|m| m.0 != menu) {
                menus.push((menu.clone(), Vec::new()));
            }
            if let Some(last) = menus.last_mut() {
                last.1.push((text(&a["id"]), text(&a["title"])));
            }
        }
        let groups = menus.into_iter().map(|(menu, items)| view! {
            <optgroup label=menu>{items.into_iter().map(|(id, title)| view! { <option value=id>{title}</option> }).collect_view()}</optgroup>
        }).collect_view();
        view! {
            <select id="desk-pane" aria-label=t("Pannello del plugin", "Plugin pane") on:change=move |e| {
                let chosen = event_target_value(&e);
                if chosen == "view2d" {
                    // a view wants room
                    let page = web_sys::window().and_then(|w| w.inner_width().ok()).and_then(|v| v.as_f64()).unwrap_or(1200.0);
                    width.update(|w| *w = w.max(page * 0.55));
                }
                desk.show(chosen)
            }>
                <option value="">{t("Pannello...", "Pane...")}</option>{options}
            </select>
            <select id="desk-action" aria-label=t("Comando di un plugin", "Command of a plugin") on:change=move |e| {
                let id = event_target_value(&e);
                if let Some(select) = e.target().and_then(|t| t.dyn_into::<web_sys::HtmlSelectElement>().ok()) {
                    select.set_value("");
                }
                if !id.is_empty() { desk.send(json!({"op": "action", "id": id})); }
            }>
                <option value="">{t("Comandi...", "Commands...")}</option>{groups}
            </select>
        }
    };
    attach(desk);
    let pane_view = Memo::new(move |_| reply.with(|r| r["view"].clone()));
    view! {
        <aside class="desk" aria-label="Plugin">
            <div class="tabs"><button class="on">{t("Plugin", "Plugins")}</button><span class="grow"></span>
                <button title=t("Chiudi", "Close") on:click=move |_| desk.open.set(false)>"✕"</button></div>
            <div class="dk-top">{choosers}</div>
            {move || desk.pages.get().into_iter().map(|page| view! {
                <p class="dk-page"><a href=page.clone() target="_blank" rel="noopener noreferrer" title=page.clone()>{t("Apri la pagina del plugin", "Open the plugin's page")}</a></p>
            }).collect_view()}
            <div class="scroll dk-body">
                {move || match (reply.with(Value::is_null), pane_view.get()) {
                    (true, _) => view! { <p class="dim">{t("Apro il programma con i plugin...", "Opening the program with the plugins...")}</p> }.into_any(),
                    (false, Value::Null) => view! { <p class="dim">{t("Scegli un pannello, oppure un comando.", "Choose a pane, or a command.")}</p> }.into_any(),
                    (false, node) => draw(desk, &node),
                }}
            </div>
            <div class="dk-foot dim">
                {move || desk.waiting.get().then(|| view! { <progress></progress> })}
                <span>{move || reply.with(|r| text(&r["status"]))}</span>
            </div>
            {dialogs_of(desk)}
        </aside>
    }
}

/// What every surface that draws a desk needs: the button held, Jarvis's sound, the cursor kept.
fn attach(desk: Desk) {
    let reply = desk.reply;
    // a pane drawn anew: the field typed in gets the cursor back, what is only read shows its end
    Effect::new(move |_| {
        reply.track();
        set_timeout(move || {
            let Some(document) = web_sys::window().and_then(|w| w.document()) else { return };
            if let Ok(Some(area)) = document.query_selector(".desk textarea[readonly]") {
                area.set_scroll_top(area.scroll_height());
            }
            let field = desk.typing.get_value().and_then(|n| document.get_element_by_id(&format!("dk{n}")));
            if let Some(field) = field.and_then(|f| f.dyn_into::<web_sys::HtmlElement>().ok()) {
                let _ = field.focus();
            }
        }, Duration::from_millis(30));
    });
    // let go anywhere: the button may have been drawn anew meanwhile
    let release = window_event_listener(leptos::ev::pointerup, move |_| {
        if let Some(n) = desk.pressed.get_value() {
            desk.pressed.set_value(None);
            desk.send(json!({"op": "up", "n": n}));
        }
    });
    // Jarvis on: the browser's microphone and loudspeaker stand for the program's
    // started when seen on; voice.js stops by itself when the program says Jarvis is off, and the workspace
    // stops it when it is left (a panel closed is not Jarvis stopped)
    let talking = Memo::new(move |_| reply.with(|r| r["voice"] == true));
    Effect::new(move |_| {
        if talking.get() {
            voice_start(&format!("{}/desk", desk.base.get_value()));
        }
    });
    on_cleanup(move || release.remove());
}

fn dialogs_of(desk: Desk) -> impl IntoView {
    let dialogs = Memo::new(move |_| desk.reply.with(|r| list(&r["dialogs"])));
    move || dialogs.get().into_iter().map(|d| {
        let n = d["n"].clone();
        view! {
            <div class="shade"><div class="dialog dk-dialog" role="dialog" aria-modal="true" aria-label=text(&d["title"])>
                <h2>{text(&d["title"])}<button title=t("Chiudi", "Close") on:click=move |_| desk.send(json!({"op": "close", "n": n}))>"✕"</button></h2>
                {draw(desk, &d["root"])}
            </div></div>
        }
    }).collect_view()
}

/// One pane of the program on its own, for the panel at the bottom (console, assistant).
#[component]
pub fn DeskPage(desk: Desk, pane: &'static str) -> impl IntoView {
    desk.show(pane.to_string());
    attach(desk);
    let view = Memo::new(move |_| desk.reply.with(|r| r["view"].clone()));
    view! {
        <div class="scroll dk-body dk-page-body">
            {move || match view.get() {
                Value::Null => view! { <p class="dim">{t("Apro il programma...", "Opening the program...")}</p> }.into_any(),
                node => draw(desk, &node),
            }}
        </div>
        {dialogs_of(desk)}
    }
}
