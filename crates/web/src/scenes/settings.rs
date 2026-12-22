//! The rig services' part of the Scenes page (#252): the services ticked
//! beside the receivers, their values in the draft, the preview and the
//! last switch's check, and what a switch did with each. What a value is
//! called comes from the service's own schema, read by the server.

use dcontroller_api::{SceneService, SettingRow, SettingsPreview, SettingsResult};
use leptos::prelude::*;

/// The values a switch changes, of every service.
pub fn changes(settings: &[SettingsPreview]) -> Vec<SettingRow> {
    settings.iter().flat_map(|s| s.rows.clone()).collect()
}

/// The services to offer: the ones that serve settings `now`, and a ticked
/// one of `before` that no longer does, so it can still be unticked.
pub fn offered(
    before: &[SceneService],
    ticked: &[String],
    mut now: Vec<SceneService>,
) -> Vec<SceneService> {
    for s in before.iter().filter(|s| ticked.contains(&s.service)) {
        if !now.iter().any(|n| n.service == s.service) {
            now.push(s.clone());
        }
    }
    now
}

/// ` and the settings of vcapture · cam2` after a save's question; empty
/// with no service.
pub fn save_words(names: &[String]) -> String {
    if names.is_empty() {
        String::new()
    } else {
        format!(" and the settings of {}", names.join(", "))
    }
}

/// How many of each a switch changes, for its question.
pub fn switch_words(rows: usize, settings: usize) -> String {
    if settings == 0 {
        format!(
            "{rows} subscription(s) change; the receivers' state is saved first as the way back."
        )
    } else {
        format!(
            "{rows} subscription(s) and {settings} setting(s) change; the state now is saved first as the way back."
        )
    }
}

/// The chips of the services a scene can hold; none when there are none.
pub fn chooser(
    offered: RwSignal<Vec<SceneService>>,
    ticked: RwSignal<Vec<String>>,
    changed: impl Fn() + Copy + Send + 'static,
) -> impl IntoView {
    move || {
        let list = offered.get();
        (!list.is_empty()).then(|| {
            let chips = list
                .into_iter()
                .map(|s| {
                    let (a, b) = (s.service.clone(), s.service.clone());
                    let on = move || ticked.with(|c| c.contains(&a));
                    view! {
                        <button class=move || if on() { "chip sel" } else { "chip none" }
                            data-testid="scene-service" data-id=s.service.clone() title=s.service.clone()
                            on:click=move |_| {
                                changed();
                                ticked.update(|c| match c.iter().position(|x| x == &b) {
                                    Some(i) => { c.remove(i); }
                                    None => c.push(b.clone()),
                                });
                            }>{s.name}</button>
                    }
                })
                .collect_view();
            view! { <div class="panel-head" data-testid="scene-services">{chips}</div> }
        })
    }
}

/// The draft's values: what the scene will hold of each service.
pub fn draft_table(values: &[SettingsPreview]) -> impl IntoView + use<> {
    (!values.is_empty()).then(|| {
        let rows = values
            .iter()
            .flat_map(|s| s.rows.iter().map(move |r| (s.name.clone(), r.clone())))
            .map(|(name, r)| {
                view! {
                    <tr data-testid="draft-setting" data-id=r.service data-key=r.keys.join(".")>
                        <td>{name}</td><td>{r.title}</td><td>{r.scene}</td>
                    </tr>
                }
            })
            .collect_view();
        view! {
            <table class="grid" data-testid="scene-draft-settings">
                <thead><tr><th>"Service"</th><th>"Setting"</th><th>"Value"</th></tr></thead>
                <tbody>{rows}</tbody>
            </table>
        }
    })
}

/// Each service against the scene: its differing values, why it is not
/// set, or that nothing changes.
pub fn preview_table(settings: &[SettingsPreview]) -> impl IntoView + use<> {
    (!settings.is_empty()).then(|| {
        view! {
            <table class="grid" data-testid="settings-table">
                <thead><tr><th>"Service"</th><th>"Setting"</th><th>"Now"</th><th>"In the scene"</th></tr></thead>
                <tbody>{settings.iter().map(service_rows).collect_view()}</tbody>
            </table>
        }
    })
}

fn service_rows(s: &SettingsPreview) -> impl IntoView + use<> {
    let (id, name) = (s.service.clone(), s.name.clone());
    let line = if !s.trouble.is_empty() {
        Some(
            view! { <span class="chip warn" data-testid="setting-trouble">{s.trouble.clone()}</span> }
                .into_any(),
        )
    } else if s.rows.is_empty() {
        Some("unchanged".into_any())
    } else {
        None
    };
    let line = line.map(|text| {
        view! {
            <tr data-testid="setting-service" data-id=id.clone()>
                <td>{name.clone()}</td><td colspan="3">{text}</td>
            </tr>
        }
    });
    let rows = s
        .rows
        .iter()
        .map(|r| {
            view! {
                <tr class="sel" data-testid="setting-row" data-id=r.service.clone() data-key=r.keys.join(".")>
                    <td>{name.clone()}</td>
                    <td>{r.title.clone()}</td>
                    <td>{r.now.clone()}</td>
                    <td>{format!("→ {}", r.scene)}</td>
                </tr>
            }
        })
        .collect_view();
    let kept = (!s.kept.is_empty()).then(|| {
        view! {
            <tr data-testid="setting-kept" data-id=id.clone()>
                <td>{name.clone()}</td><td>{s.kept.join(", ")}</td><td colspan="2">"not in the scene"</td>
            </tr>
        }
    });
    view! { {line}{rows}{kept} }
}

/// What a switch did with each service.
pub fn result_table(results: &[SettingsResult]) -> impl IntoView + use<> {
    (!results.is_empty()).then(|| {
        let rows = results
            .iter()
            .cloned()
            .map(|r| {
                view! {
                    <tr data-testid="setting-result" data-id=r.service data-ok=r.ok.to_string()
                        class=if r.ok { "" } else { "err" }>
                        <td>{r.name}</td>
                        <td data-testid="setting-action">{r.action}</td>
                        <td>{r.message}</td>
                    </tr>
                }
            })
            .collect_view();
        view! {
            <table class="grid" data-testid="setting-results">
                <thead><tr><th>"Service"</th><th>"Done"</th><th>"Message"</th></tr></thead>
                <tbody>{rows}</tbody>
            </table>
        }
    })
}
