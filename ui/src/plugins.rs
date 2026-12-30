//! A plugin's command as a form, made from the arguments its own parser declares.
use std::collections::HashMap;

use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::api::{fetch, t};

#[derive(Clone, Deserialize)]
struct Form {
    #[serde(default)]
    description: String,
    #[serde(default)]
    arguments: Vec<Argument>,
    #[serde(default)]
    commands: Vec<Sub>,
}

#[derive(Clone, Deserialize)]
struct Sub {
    name: String,
    #[serde(default)]
    help: String,
    #[serde(default)]
    arguments: Vec<Argument>,
}

#[derive(Clone, Deserialize)]
struct Argument {
    name: String,
    option: Option<String>,
    help: String,
    required: bool,
    flag: bool,
    many: bool,
    #[serde(default)]
    repeat: bool,
    choices: Vec<String>,
    default: Option<String>,
}

/// The line the form stands for: positional arguments in their order, options with their names.
fn line(sub: Option<&str>, general: &[Argument], own: &[Argument], typed: &HashMap<String, String>) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let add = |arguments: &[Argument], out: &mut Vec<String>| -> Result<(), String> {
        for a in arguments {
            let value = typed.get(&a.name).map(|v| v.trim().to_string()).unwrap_or_default();
            let value = if value.is_empty() && a.name == "project" { "project.ppg".to_string() } else { value };
            if a.flag {
                if value == "on" {
                    out.extend(a.option.clone());
                }
                continue;
            }
            if value.is_empty() {
                if a.required {
                    return Err(a.name.clone());
                }
                continue;
            }
            // several values: one per line, so that names may hold spaces
            let lines = value.lines().map(str::trim).filter(|l| !l.is_empty());
            if a.repeat {
                for one in lines {
                    out.extend(a.option.clone());
                    out.push(one.to_string());
                }
                continue;
            }
            out.extend(a.option.clone());
            if a.many {
                out.extend(lines.map(String::from));
            } else {
                out.push(value);
            }
        }
        Ok(())
    };
    add(general, &mut out)?;
    if let Some(name) = sub {
        out.push(name.to_string());
    }
    add(own, &mut out)?;
    Ok(out)
}

#[component]
pub fn PluginForm(all: Vec<(String, String)>, close: Callback<()>, start: Callback<Value>, note: RwSignal<String>) -> impl IntoView {
    let chosen = RwSignal::new(String::new());
    let form = RwSignal::new(None::<Form>);
    let sub = RwSignal::new(String::new());
    let typed = StoredValue::new(HashMap::<String, String>::new());
    let problem = RwSignal::new(String::new());
    let free = StoredValue::new(String::new());

    let load = move |name: String| {
        chosen.set(name.clone());
        form.set(None);
        spawn_local(async move {
            match fetch::<Form>(&format!("/app/api/plugins/{name}/form")).await {
                Ok(found) => {
                    typed.set_value(HashMap::new());
                    sub.set(found.commands.first().map(|c| c.name.clone()).unwrap_or_default());
                    form.set(Some(found));
                }
                Err(e) => note.set(e),
            }
        });
    };
    if let Some((first, _)) = all.first() {
        load(first.clone());
    }
    let field = move |a: Argument| {
        let name = a.name.clone();
        let set = move |v: String| typed.update_value(|m| { m.insert(name.clone(), v); });
        let label = format!("{}{}", a.name, if a.required { " *" } else { "" });
        let hint = a.default.clone().unwrap_or_else(|| if a.name == "project" { "project.ppg".into() } else { String::new() });
        let input = if a.flag {
            view! { <input type="checkbox" on:change=move |e| set(if event_target_checked(&e) { "on".into() } else { String::new() })/> }.into_any()
        } else if !a.choices.is_empty() {
            view! { <select on:change=move |e| set(event_target_value(&e))><option value="">"…"</option>
                {a.choices.iter().map(|c| view! { <option>{c.clone()}</option> }).collect_view()}</select> }.into_any()
        } else if a.many || a.repeat {
            view! { <textarea rows="2" placeholder=t("un valore per riga", "one value per line") on:input=move |e| set(event_target_value(&e))></textarea> }.into_any()
        } else {
            view! { <input type="text" placeholder=hint on:input=move |e| set(event_target_value(&e))/> }.into_any()
        };
        view! { <label title=a.help.clone()>{label}{input}</label> <p class="help">{a.help.clone()}</p> }
    };

    view! {
        <div class="shade">
            <div class="dialog big scrolls" role="dialog" aria-modal="true" aria-label=t("Plugin e comandi", "Plugins and commands")>
                <h2>{t("Plugin e comandi di PPG", "Plugins and PPG commands")}</h2>
                <p class="help">{t("I comandi che iniziano con ppg sono quelli del programma. Lavorano nella cartella del progetto: project.ppg e documents/nome.",
                    "The commands starting with ppg are the program's own. They work in the project's folder: project.ppg and documents/name.")}</p>
                <label>{t("Comando", "Command")}<select id="plugin-name" on:change=move |e| load(event_target_value(&e))>
                    {all.iter().map(|(name, _)| view! { <option value=name.clone()>{name.clone()}</option> }).collect_view()}
                </select></label>
                <p class="help">{move || all.iter().find(|p| p.0 == chosen.get()).map(|p| p.1.clone())}</p>
                {move || match form.get() {
                    None => view! { <p class="dim">{t("Leggo il comando…", "Reading the command…")}</p> }.into_any(),
                    Some(f) if f.arguments.is_empty() && f.commands.is_empty() => view! {
                        <label>{t("Argomenti", "Arguments")}<input type="text" placeholder="project.ppg" on:input=move |e| free.set_value(event_target_value(&e))/></label>
                    }.into_any(),
                    Some(f) => {
                        let commands = f.commands.clone();
                        let general_names = StoredValue::new(f.arguments.iter().map(|a| a.name.clone()).collect::<Vec<_>>());
                        let general = f.arguments.iter().cloned().map(field).collect_view();
                        let actions = (!f.commands.is_empty()).then(|| view! {
                            <label>{t("Azione", "Action")}<select id="plugin-sub" on:change=move |e| {
                                // the fields of the other action are empty: what was typed there must not be sent
                                let keep = general_names.get_value();
                                typed.update_value(|m| m.retain(|k, _| keep.contains(k)));
                                sub.set(event_target_value(&e));
                            }>
                                {f.commands.iter().map(|c| view! { <option value=c.name.clone()>{if c.help.is_empty() { c.name.clone() } else { format!("{} – {}", c.name, c.help) }}</option> }).collect_view()}
                            </select></label>
                        });
                        view! {
                            <p class="help">{f.description.clone()}</p>
                            {general}
                            {actions}
                            {move || commands.iter().find(|c| c.name == sub.get()).map(|c| c.arguments.iter().cloned().map(field).collect_view())}
                        }.into_any()
                    }
                }}
                <p class="bad">{problem}</p>
                <div class="end">
                    <button class="plain" on:click=move |_| close.run(())>{t("Chiudi", "Close")}</button>
                    <button class="primary" id="plugin-go" on:click=move |_| {
                        let Some(f) = form.get_untracked() else { return };
                        let args = if f.arguments.is_empty() && f.commands.is_empty() {
                            Ok(free.get_value().split_whitespace().map(String::from).collect())
                        } else {
                            let name = sub.get_untracked();
                            let own = f.commands.iter().find(|c| c.name == name).map(|c| c.arguments.clone()).unwrap_or_default();
                            line((!f.commands.is_empty()).then_some(name.as_str()), &f.arguments, &own, &typed.get_value())
                        };
                        match args {
                            Ok(args) => start.run(json!({"name": chosen.get_untracked(), "args": args})),
                            Err(missing) => problem.set(format!("{}: {missing}", t("Manca", "Missing"))),
                        }
                    }>{t("Avvia", "Start")}</button>
                </div>
            </div>
        </div>
    }
}
