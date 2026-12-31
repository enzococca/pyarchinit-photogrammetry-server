//! A picture with zoom and pan, something drawn over it, and clicks in its own pixels: photos and plan.
use leptos::html;
use leptos::prelude::*;
use web_sys::{PointerEvent, WheelEvent};

use crate::api::{t, Marker};

/// What a click on a photo does.
#[derive(Clone, Copy, PartialEq)]
pub enum Tool {
    Pan,
    New,
    Place(u64),
}

#[component]
pub fn Canvas(
    url: String,
    /// Clicks are taken (a drag still moves the picture).
    placing: Signal<bool>,
    /// The pixel clicked.
    place: Callback<(f64, f64)>,
    /// Told at each click which part of the picture is in the frame: x0, y0, x1, y1 in its pixels.
    #[prop(optional)]
    seen: Option<StoredValue<[f64; 4]>>,
    /// What is drawn over the picture, given the size of a screen pixel in its pixels.
    overlay: Callback<f64, AnyView>,
) -> impl IntoView {
    let frame = NodeRef::<html::Div>::new();
    let size = RwSignal::new((0.0_f64, 0.0_f64));
    // offset and scale of the picture in its frame
    let at = RwSignal::new((0.0_f64, 0.0_f64, 1.0_f64));
    let drag = StoredValue::new(None::<(f64, f64, f64, f64, bool)>);

    let fit = move || {
        let (Some(div), (w, h)) = (frame.get_untracked(), size.get_untracked()) else { return };
        let (fw, fh) = (div.client_width() as f64, div.client_height() as f64);
        if w > 0.0 && h > 0.0 {
            let s = (fw / w).min(fh / h);
            at.set(((fw - w * s) / 2.0, (fh - h * s) / 2.0, s));
        }
    };
    let local = move |x: f64, y: f64| {
        let rect = frame.get_untracked().map(|d| d.get_bounding_client_rect());
        rect.map_or((0.0, 0.0), |r| (x - r.left(), y - r.top()))
    };
    let zoom = move |x: f64, y: f64, factor: f64| {
        let (ox, oy, s) = at.get_untracked();
        let next = (s * factor).clamp(0.02, 40.0);
        at.set((x - (x - ox) * next / s, y - (y - oy) * next / s, next));
    };

    view! {
        <div
            class="photo"
            class:placing=move || placing.get()
            node_ref=frame
            on:wheel=move |e: WheelEvent| {
                e.prevent_default();
                let (x, y) = local(e.client_x() as f64, e.client_y() as f64);
                zoom(x, y, if e.delta_y() < 0.0 { 1.2 } else { 1.0 / 1.2 });
            }
            on:pointerdown=move |e: PointerEvent| {
                let (ox, oy, _) = at.get_untracked();
                drag.set_value(Some((e.client_x() as f64, e.client_y() as f64, ox, oy, false)));
            }
            on:pointermove=move |e: PointerEvent| {
                if e.buttons() == 0 { return; }
                let Some((x0, y0, ox, oy, moved)) = drag.get_value() else { return };
                let (dx, dy) = (e.client_x() as f64 - x0, e.client_y() as f64 - y0);
                let moved = moved || dx.abs() + dy.abs() > 4.0;
                drag.set_value(Some((x0, y0, ox, oy, moved)));
                if moved { at.update(|a| *a = (ox + dx, oy + dy, a.2)); }
            }
            on:pointerup=move |e: PointerEvent| {
                let clicked = drag.get_value().is_some_and(|d| !d.4);
                drag.set_value(None);
                if !clicked || !placing.get_untracked() { return; }
                let (x, y) = local(e.client_x() as f64, e.client_y() as f64);
                let (ox, oy, s) = at.get_untracked();
                let (px, py) = ((x - ox) / s, (y - oy) / s);
                let (w, h) = size.get_untracked();
                if let (Some(seen), Some(div)) = (seen, frame.get_untracked()) {
                    let (fw, fh) = (div.client_width() as f64, div.client_height() as f64);
                    seen.set_value([(-ox / s).max(0.0), (-oy / s).max(0.0), ((fw - ox) / s).min(w), ((fh - oy) / s).min(h)]);
                }
                if (0.0..=w).contains(&px) && (0.0..=h).contains(&py) { place.run((px, py)); }
            }
        >
            <div class="canvas" style=move || { let (x, y, s) = at.get(); format!("transform:translate({x}px,{y}px) scale({s})") }>
                <img src=url alt=t("Immagine", "Picture") draggable="false" on:load=move |e| {
                    let image = event_target::<web_sys::HtmlImageElement>(&e);
                    size.set((image.natural_width() as f64, image.natural_height() as f64));
                    fit();
                }/>
                <svg width=move || size.get().0 height=move || size.get().1>
                    {move || overlay.run(1.0 / at.get().2)}
                </svg>
            </div>
        </div>
    }
}

/// The markers of photo ``camera``, the chosen one in yellow.
pub fn markers_over(camera: u64, markers: Signal<Vec<Marker>>, tool: RwSignal<Tool>) -> Callback<f64, AnyView> {
    Callback::new(move |k: f64| {
        let selected = match tool.get() {
            Tool::Place(m) => Some(m),
            _ => None,
        };
        markers
            .get()
            .into_iter()
            .filter_map(|m| {
                let [x, y] = *m.projections.get(&camera.to_string())?;
                let colour = if selected == Some(m.key) { "#ffd400" } else { "#ff3b30" };
                Some(view! {
                    <g stroke=colour stroke-width=2.0 * k fill="none">
                        <circle cx=x cy=y r=9.0 * k></circle>
                        <path d=format!("M{} {y}h{}M{x} {}v{}", x - 14.0 * k, 28.0 * k, y - 14.0 * k, 28.0 * k)></path>
                    </g>
                    <text x=x + 12.0 * k y=y - 10.0 * k fill=colour stroke="#000" stroke-width=3.0 * k
                        paint-order="stroke" font-size=14.0 * k>{m.label.clone()}</text>
                })
            })
            .collect_view()
            .into_any()
    })
}
