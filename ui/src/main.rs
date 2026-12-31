//! PPG in the browser: the projects of the signed-in user, and the workspace of one of them.
mod api;
mod desk;
mod search;
mod icons;
mod layers;
mod split;
mod photo;
mod plan;
mod plugins;
mod units;
mod workspace;

use leptos::prelude::*;
use leptos::task::spawn_local;

use api::{fetch, t, Listed};

#[component]
pub fn Icon(name: &'static str, #[prop(default = "")] colour: &'static str) -> impl IntoView {
    view! { <svg class=format!("i {colour}") viewBox="0 -21 24 24" aria-hidden="true"><path d=icons::path(name)></path></svg> }
}

/// The project in the address: `/app/#name`.
fn chosen() -> String {
    let hash = web_sys::window().and_then(|w| w.location().hash().ok()).unwrap_or_default();
    hash.trim_start_matches('#').to_string()
}

#[component]
fn App() -> impl IntoView {
    let slug = RwSignal::new(chosen());
    let listen = window_event_listener_untyped("hashchange", move |_| slug.set(chosen()));
    on_cleanup(move || listen.remove());
    move || {
        let name = slug.get();
        if name.is_empty() {
            view! { <Projects/> }.into_any()
        } else {
            view! { <workspace::Workspace slug=name/> }.into_any()
        }
    }
}

#[component]
fn Projects() -> impl IntoView {
    let list = RwSignal::new(None::<Vec<Listed>>);
    let admin = RwSignal::new(false);
    spawn_local(async move {
        if let Ok(me) = fetch::<serde_json::Value>("/app/api/me").await {
            admin.set(me["admin"] == true);
        }
    });
    spawn_local(async move {
        list.set(Some(fetch("/app/api/projects").await.unwrap_or_default()));
    });
    view! {
        <div class="home">
            <header class="top">
                <span class="name">"PPG web"</span>
                <Show when=move || admin.get()><a href="/admin">{t("Utenti e progetti", "Users and projects")}</a></Show>
                <a href="/account">{t("Il mio account", "My account")}</a>
            </header>
            <div class="cards">
                {move || match list.get() {
                    None => view! { <p class="dim">{t("Carico i progetti…", "Loading the projects…")}</p> }.into_any(),
                    Some(all) if all.is_empty() => view! {
                        <p class="dim">{t("Non hai ancora progetti: li crea l'amministratore.", "No project yet: the administrator makes them.")}</p>
                    }.into_any(),
                    Some(all) => all.into_iter().map(|p| view! {
                        <a class="card" href=format!("#{}", p.slug)>
                            <Icon name="chunk" colour="blue"/>
                            <span><b>{p.title}</b><span class="dim">{if p.role == "editor" { t("puoi modificare", "you can edit") } else { t("sola lettura", "read only") }}</span></span>
                        </a>
                    }).collect_view().into_any(),
                }}
            </div>
        </div>
    }
}

fn main() {
    if let Some(root) = web_sys::window().and_then(|w| w.document()).and_then(|d| d.document_element()) {
        let _ = root.set_attribute("lang", api::language());
        let _ = root.set_attribute("dir", if api::language() == "ar" { "rtl" } else { "ltr" });
    }
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(App);
}
