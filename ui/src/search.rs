//! The search of the commands in the top bar, as the desktop's: every command by part of its name or of its
//! menu, Enter or a click runs it, Ctrl+K (Cmd+K) from anywhere.
use leptos::html;
use leptos::prelude::*;

use crate::api::{t, Command};

#[derive(Clone, PartialEq)]
pub enum Found {
    /// A step or tool of the page: its form opens.
    Step(Command),
    Pane(String),
    Action(String),
}

#[derive(Clone, PartialEq)]
pub struct Entry {
    pub name: String,
    pub place: String,
    pub what: Found,
}

/// Those whose name contains the text (the ones that begin with it first), then those whose menu does.
fn matches(all: &[Entry], text: &str) -> Vec<Entry> {
    let wanted = text.trim().to_lowercase();
    if wanted.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<(u8, usize, &Entry)> = all.iter().filter_map(|e| {
        let name = e.name.to_lowercase();
        let rank = if name.starts_with(&wanted) { 0 } else if name.contains(&wanted) { 1 } else if e.place.to_lowercase().contains(&wanted) { 2 } else { return None };
        Some((rank, e.name.len(), e))
    }).collect();
    found.sort_by_key(|f| (f.0, f.1));
    found.into_iter().take(14).map(|f| f.2.clone()).collect()
}

#[component]
pub fn Search(entries: Signal<Vec<Entry>>, wake: Callback<()>, run: Callback<Found>) -> impl IntoView {
    let text = RwSignal::new(String::new());
    let chosen = RwSignal::new(0usize);
    let field = NodeRef::<html::Input>::new();
    let found = Memo::new(move |_| entries.with(|all| matches(all, &text.get())));
    let go = move |what: Found| {
        text.set(String::new());
        if let Some(f) = field.get_untracked() {
            let _ = f.blur();
        }
        run.run(what);
    };
    let key = window_event_listener(leptos::ev::keydown, move |e| {
        if (e.ctrl_key() || e.meta_key()) && e.key().to_lowercase() == "k" {
            e.prevent_default();
            if let Some(f) = field.get_untracked() {
                let _ = f.focus();
                f.select();
            }
        }
    });
    on_cleanup(move || key.remove());
    view! {
        <span class="search">
            <input id="search" node_ref=field type="search" autocomplete="off" placeholder=t("Cerca un comando... (Ctrl+K)", "Search a command... (Ctrl+K)")
                prop:value=move || text.get()
                on:focus=move |_| wake.run(())
                on:input=move |e| { text.set(event_target_value(&e)); chosen.set(0); }
                on:keydown=move |e| match e.key().as_str() {
                    "Enter" => if let Some(entry) = found.get_untracked().get(chosen.get_untracked()) { go(entry.what.clone()) },
                    "ArrowDown" => { e.prevent_default(); chosen.update(|c| *c = (*c + 1).min(found.get_untracked().len().saturating_sub(1))) }
                    "ArrowUp" => { e.prevent_default(); chosen.update(|c| *c = c.saturating_sub(1)) }
                    "Escape" => text.set(String::new()),
                    _ => {}
                }/>
            <ul role="listbox" style:display=move || if found.with(Vec::is_empty) { "none" } else { "block" }>
                {move || found.get().into_iter().enumerate().map(|(k, entry)| {
                    let what = entry.what.clone();
                    view! {
                        // pressed, not clicked: the field must not lose the list first
                        <li role="option" class:sel=move || chosen.get() == k on:mousedown=move |e| { e.prevent_default(); go(what.clone()) }>
                            {entry.name}<span class="dim">{entry.place}</span></li>
                    }
                }).collect_view()}
            </ul>
        </span>
    }
}
