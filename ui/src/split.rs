//! The dividers between the panels: dragged to size them, double-clicked to close and open them. The sizes
//! are kept by the browser.
use leptos::prelude::*;
use web_sys::wasm_bindgen::JsCast;
use web_sys::PointerEvent;

use crate::api::t;

fn storage() -> Option<web_sys::Storage> {
    web_sys::window().and_then(|w| w.local_storage().ok().flatten())
}

pub fn stored(name: &str, usual: f64) -> f64 {
    storage().and_then(|s| s.get_item(name).ok().flatten()).and_then(|v| v.parse().ok()).unwrap_or(usual)
}

fn keep(name: &str, value: f64) {
    if let Some(s) = storage() {
        let _ = s.set_item(name, &value.to_string());
    }
}

pub fn toggle(name: &str, size: RwSignal<f64>, usual: f64) {
    size.update(|v| *v = if *v > 0.0 { 0.0 } else { usual });
    keep(name, size.get_untracked());
}

/// `vertical`: the divider right of the left panels; otherwise the one above the photo strip.
#[component]
pub fn Split(
    name: &'static str,
    size: RwSignal<f64>,
    vertical: bool,
    usual: f64,
    /// The panel is on the far side of the divider (right of it).
    #[prop(optional)]
    reverse: bool,
) -> impl IntoView {
    let from = StoredValue::new(None::<(f64, f64)>);
    let limit = move |value: f64| {
        let window = web_sys::window();
        let room = window
            .and_then(|w| if vertical { w.inner_width().ok() } else { w.inner_height().ok() })
            .and_then(|v| v.as_f64())
            .unwrap_or(1200.0);
        if value < 60.0 { 0.0 } else { value.min(room * 0.6) }
    };
    let at = move |e: &PointerEvent| if vertical { e.client_x() as f64 } else { e.client_y() as f64 };
    view! {
        <div class=if reverse { "split far" } else if vertical { "split across" } else { "split along" } role="separator" tabindex="0"
            aria-orientation=if vertical { "vertical" } else { "horizontal" }
            aria-label=t("Trascina per ridimensionare, doppio clic per chiudere e riaprire", "Drag to resize, double-click to close and open")
            title=t("Trascina per ridimensionare, doppio clic per chiudere e riaprire", "Drag to resize, double-click to close and open")
            on:pointerdown=move |e: PointerEvent| {
                e.prevent_default();
                // the pointer stays with the divider even over the views in their frame
                if let Some(target) = e.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) {
                    let _ = target.set_pointer_capture(e.pointer_id());
                }
                from.set_value(Some((at(&e), size.get_untracked())));
            }
            on:pointermove=move |e: PointerEvent| {
                if let Some((start, was)) = from.get_value() {
                    // written from the right, the panels change sides
                    let far = reverse != (vertical && crate::api::language() == "ar");
                    let moved = if far { start - at(&e) } else { at(&e) - start };
                    size.set(limit(if vertical { was + moved } else { was - moved }));
                }
            }
            on:pointerup=move |_| { from.set_value(None); keep(name, size.get_untracked()); }
            on:pointercancel=move |_| from.set_value(None)
            on:dblclick=move |_| toggle(name, size, usual)
            on:keydown=move |e| {
                let step = match e.key().as_str() {
                    "ArrowRight" if vertical => 20.0,
                    "ArrowLeft" if vertical => -20.0,
                    "ArrowUp" if !vertical => 20.0,
                    "ArrowDown" if !vertical => -20.0,
                    "Enter" => return toggle(name, size, usual),
                    _ => return,
                };
                e.prevent_default();
                size.update(|v| *v = limit((*v + step).max(if step > 0.0 { 60.0 } else { 0.0 })));
                keep(name, size.get_untracked());
            }></div>
    }
}
