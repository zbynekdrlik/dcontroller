//! The Scenes page (#168): Dante patch scenes, saved from the receivers'
//! live state, previewed row by row and switched to only after the
//! operator confirms. A switch's result is read back per row (state, the
//! device's status and the channel's level), and its "before …" scene is
//! the way back, one click away with the same preview. Every action is
//! confirmed in a dialog and logged by the server with the user.

use dcontroller_api::{
    ChannelLevel, MeterReport, Scene, SceneApply, SceneName, ScenePreview, SceneResult, SceneSave,
    Source,
};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::{Ctl, mtr, pages};

/// How often a result's levels are read.
const LEVELS_POLL: std::time::Duration = std::time::Duration::from_millis(1000);

/// A subscription in words.
pub fn source_text(s: &Option<Source>) -> String {
    s.as_ref().map_or_else(
        || "nothing".to_owned(),
        |s| format!("{} @ {}", s.channel, s.device),
    )
}

/// The level of RX channel `channel` of `device` from the meter reports,
/// as text, and whether it is silent (muted, below the meter's floor or not
/// sent). `None` when the server has no level for it.
pub fn level_of(reports: &[MeterReport], device: &str, channel: u16) -> Option<(String, bool)> {
    let l: &ChannelLevel = reports
        .iter()
        .find(|r| r.device.eq_ignore_ascii_case(device) && r.error.is_none() && r.frames > 0)?
        .rx
        .iter()
        .find(|l| l.channel == channel)?;
    let silent = l.muted || l.dbfs.is_none_or(|d| d <= mtr::FLOOR_DB);
    Some((mtr::text(l), silent))
}

/// The receivers to offer for a scene: listed devices with RX channels.
pub fn receivers(d: &dcontroller_api::Devices) -> Vec<String> {
    d.devices
        .iter()
        .filter(|x| x.channels.as_ref().is_some_and(|c| !c.rx.is_empty()))
        .map(|x| x.name.clone())
        .collect()
}

/// What the preview's "In the scene" cell says for a row.
pub fn preview_target(r: &dcontroller_api::PreviewRow) -> String {
    match (&r.elsewhere, r.change) {
        (Some(n), _) => format!(
            "{} · managed elsewhere ({n}), not switched",
            source_text(&r.scene)
        ),
        (None, true) => format!("→ {}", source_text(&r.scene)),
        (None, false) => "unchanged".to_owned(),
    }
}

/// The save request with the typed "managed elsewhere" notes on its rows.
pub fn with_notes(
    mut req: SceneSave,
    notes: &std::collections::BTreeMap<(String, u16), String>,
) -> SceneSave {
    for r in &mut req.rows {
        r.elsewhere = notes
            .get(&(r.rx_device.clone(), r.rx_channel))
            .map(|n| n.trim().to_owned())
            .filter(|n| !n.is_empty());
    }
    req
}

/// A result's summary line.
pub fn totals_text(r: &SceneResult) -> String {
    let t = &r.totals;
    let far = if t.elsewhere > 0 {
        format!(", {} managed elsewhere", t.elsewhere)
    } else {
        String::new()
    };
    format!(
        "{} rows: {} changed, {} kept, {} failed{far} · read back: {} as the scene, {} not",
        t.rows, t.changed, t.kept, t.failed, t.ok, t.not_ok
    )
}

async fn post_json<Q: serde::Serialize, A: serde::de::DeserializeOwned>(
    url: &str,
    req: &Q,
) -> Result<A, String> {
    let res = gloo_net::http::Request::post(url)
        .json(req)
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !res.ok() {
        let why = res.text().await.unwrap_or_default();
        return Err(if why.is_empty() {
            format!("server answered {}", res.status())
        } else {
            why
        });
    }
    res.json::<A>().await.map_err(|e| e.to_string())
}

async fn post_empty<Q: serde::Serialize>(url: &str, req: &Q) -> Result<(), String> {
    let res = gloo_net::http::Request::post(url)
        .json(req)
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if res.ok() {
        Ok(())
    } else {
        Err(res.text().await.unwrap_or_default())
    }
}

/// A confirmation the operator is asked for.
#[derive(Clone, Debug, PartialEq)]
enum Ask {
    Save(Scene),
    Switch(String, usize),
    Delete(String),
}

impl Ask {
    fn question(&self) -> String {
        match self {
            Ask::Save(s) => format!(
                "Save scene “{}” with {} rows of {}?",
                s.name,
                s.rows.len(),
                s.devices.join(", ")
            ),
            Ask::Switch(n, c) => format!(
                "Switch to scene “{n}”? {c} subscription(s) change; the receivers' state is saved first as the way back."
            ),
            Ask::Delete(n) => format!("Delete scene “{n}”? The devices are not changed."),
        }
    }
}

#[derive(Clone, Copy)]
struct Page {
    list: RwSignal<Option<Result<Vec<Scene>, String>>>,
    name: RwSignal<String>,
    chosen: RwSignal<Vec<String>>,
    draft: RwSignal<Option<Result<Scene, String>>>,
    /// "Managed elsewhere" notes typed into the draft, by (receiver, channel).
    notes: RwSignal<std::collections::BTreeMap<(String, u16), String>>,
    preview: RwSignal<Option<Result<ScenePreview, String>>>,
    result: RwSignal<Option<Result<SceneResult, String>>>,
    levels: RwSignal<Vec<MeterReport>>,
    ask: RwSignal<Option<Ask>>,
    busy: RwSignal<bool>,
    line: RwSignal<Option<(bool, String)>>,
}

fn reload(p: Page) {
    spawn_local(async move { p.list.set(Some(pages::get_json("/api/scenes").await)) });
}

fn show_preview(p: Page, name: String) {
    p.preview.set(None);
    spawn_local(async move {
        p.preview.set(Some(
            post_json("/api/scenes/preview", &SceneName { name }).await,
        ));
    });
}

#[component]
pub fn ScenesPage() -> impl IntoView {
    let ctl = expect_context::<Ctl>();
    let p = Page {
        list: RwSignal::new(None),
        name: RwSignal::new(String::new()),
        chosen: RwSignal::new(Vec::new()),
        draft: RwSignal::new(None),
        notes: RwSignal::new(Default::default()),
        preview: RwSignal::new(None),
        result: RwSignal::new(None),
        levels: RwSignal::new(Vec::new()),
        ask: RwSignal::new(None),
        busy: RwSignal::new(false),
        line: RwSignal::new(None),
    };
    reload(p);
    // A result's receivers' levels, while it is shown.
    let poll = move || {
        let names: Vec<String> = p.result.with_untracked(|r| match r {
            Some(Ok(r)) => {
                let mut v: Vec<String> = Vec::new();
                for row in &r.rows {
                    if !v.iter().any(|x| x.eq_ignore_ascii_case(&row.rx_device)) {
                        v.push(row.rx_device.clone());
                    }
                }
                v
            }
            _ => Vec::new(),
        });
        if names.is_empty() {
            return;
        }
        let list: Vec<String> = names
            .iter()
            .map(|n| String::from(js_sys::encode_uri_component(n)))
            .collect();
        spawn_local(async move {
            match pages::get_json::<Vec<MeterReport>>(&format!(
                "/api/levels?devices={}",
                list.join(",")
            ))
            .await
            {
                Ok(r) => p.levels.set(r),
                Err(e) => leptos::logging::log!("scene levels: {e}"),
            }
        });
    };
    if let Ok(h) = set_interval_with_handle(poll, LEVELS_POLL) {
        on_cleanup(move || h.clear());
    }

    let draft = move |_| {
        let req = SceneSave {
            name: p.name.get_untracked(),
            devices: p.chosen.get_untracked(),
            rows: Vec::new(),
        };
        spawn_local(async move {
            p.draft
                .set(Some(post_json("/api/scenes/draft", &req).await));
        });
    };
    let confirm = move |_| {
        let Some(a) = p.ask.get_untracked() else {
            return;
        };
        p.busy.set(true);
        spawn_local(async move {
            match a {
                Ask::Save(s) => {
                    let req = SceneSave {
                        name: s.name.clone(),
                        devices: s.devices.clone(),
                        rows: s.rows.clone(),
                    };
                    let req = with_notes(req, &p.notes.get_untracked());
                    match post_json::<_, Scene>("/api/scenes/save", &req).await {
                        Ok(saved) => {
                            p.line
                                .set(Some((true, format!("Saved scene “{}”", saved.name))));
                            p.draft.set(None);
                            p.notes.set(Default::default());
                            p.name.set(String::new());
                        }
                        Err(e) => p.line.set(Some((false, format!("Not saved: {e}")))),
                    }
                }
                Ask::Switch(name, _) => {
                    let at = pages::time_text((js_sys::Date::now() / 1000.0) as i64);
                    let r = post_json::<_, SceneResult>(
                        "/api/scenes/apply",
                        &SceneApply {
                            name: name.clone(),
                            at,
                        },
                    )
                    .await;
                    p.line.set(Some(match &r {
                        Ok(r) => (
                            r.totals.failed == 0 && r.totals.not_ok == 0,
                            format!("Switched to “{}”: {}", r.name, totals_text(r)),
                        ),
                        Err(e) => (false, format!("Not switched: {e}")),
                    }));
                    p.levels.set(Vec::new());
                    p.result.set(Some(r));
                    p.preview.set(None);
                    ctl.devices.set(Some(crate::fetch_devices().await));
                }
                Ask::Delete(name) => {
                    match post_empty("/api/scenes/delete", &SceneName { name: name.clone() }).await
                    {
                        Ok(()) => {
                            p.line.set(Some((true, format!("Deleted scene “{name}”"))));
                            if p.preview
                                .with_untracked(|x| matches!(x, Some(Ok(v)) if v.name == name))
                            {
                                p.preview.set(None);
                            }
                        }
                        Err(e) => p.line.set(Some((false, format!("Not deleted: {e}")))),
                    }
                }
            }
            reload(p);
            p.busy.set(false);
            p.ask.set(None);
        });
    };

    let list_view = move || {
        match p.list.get() {
        None => view! { <p class="status">"Loading…"</p> }.into_any(),
        Some(Err(e)) => view! { <p class="status error">{format!("Scenes not readable: {e}")}</p> }.into_any(),
        Some(Ok(v)) if v.is_empty() => view! {
            <p class="status" data-testid="scenes-empty">"No scenes yet. Save one from the receivers' current subscriptions below."</p>
        }.into_any(),
        Some(Ok(v)) => view! {
            <table class="grid" data-testid="scenes-table">
                <thead><tr><th>"Scene"</th><th>"Saved"</th><th>"By"</th><th>"Receivers"</th><th>"Rows"</th><th></th></tr></thead>
                <tbody>
                {v.into_iter().map(|s| {
                    let (n1, n2) = (s.name.clone(), s.name.clone());
                    view! {
                        <tr data-testid="scene-row" data-name=s.name.clone()>
                            <td class="strong">{s.name.clone()}</td>
                            <td>{pages::time_text(s.saved_at as i64)}</td>
                            <td>{s.saved_by.clone()}</td>
                            <td>{s.devices.join(", ")}</td>
                            <td>{s.rows.len()}</td>
                            <td class="buttons">
                                <button data-testid="scene-preview" on:click=move |_| show_preview(p, n1.clone())>"Preview"</button>
                                <button data-testid="scene-delete" on:click=move |_| p.ask.set(Some(Ask::Delete(n2.clone())))>"Delete"</button>
                            </td>
                        </tr>
                    }
                }).collect_view()}
                </tbody>
            </table>
        }.into_any(),
    }
    };

    let chooser = move || {
        let names = ctl.devices.with(|d| match d {
            Some(Ok(d)) => receivers(d),
            _ => Vec::new(),
        });
        names
            .into_iter()
            .map(|n| {
                let (a, b) = (n.clone(), n.clone());
                let on = move || p.chosen.with(|c| c.iter().any(|x| x == &a));
                view! {
                    <button class=move || if on() { "chip sel" } else { "chip none" }
                        data-testid="scene-device" data-name=n.clone()
                        on:click=move |_| {
                            p.draft.set(None);
                            p.chosen.update(|c| match c.iter().position(|x| x == &b) {
                                Some(i) => { c.remove(i); }
                                None => c.push(b.clone()),
                            });
                        }>{n.clone()}</button>
                }
            })
            .collect_view()
    };

    let draft_view = move || {
        p.draft.get().map(|d| match d {
            Err(e) => view! { <p class="status error" data-testid="scene-draft-error">{e}</p> }.into_any(),
            Ok(s) => {
                let save = s.clone();
                view! {
                    <table class="grid" data-testid="scene-draft-rows">
                        <thead><tr><th>"Receiver"</th><th>"RX"</th><th>"Subscribed to"</th><th>"Managed elsewhere (never switched)"</th></tr></thead>
                        <tbody>
                        {s.rows.iter().map(|r| {
                            let key = (r.rx_device.clone(), r.rx_channel);
                            let k2 = key.clone();
                            view! {
                                <tr data-testid="draft-row" data-rx=format!("{}/{}", r.rx_device, r.rx_label)>
                                    <td>{r.rx_device.clone()}</td>
                                    <td>{format!("{} {}", r.rx_channel, r.rx_label)}</td>
                                    <td>{source_text(&r.source)}</td>
                                    <td><input data-testid="draft-elsewhere" maxlength="120"
                                        placeholder="e.g. switched by its app's config"
                                        prop:value=move || p.notes.with_untracked(|n| n.get(&key).cloned().unwrap_or_default())
                                        on:input=move |ev| {
                                            let v = event_target_value(&ev);
                                            p.notes.update(|n| { n.insert(k2.clone(), v); });
                                        } /></td>
                                </tr>
                            }
                        }).collect_view()}
                        </tbody>
                    </table>
                    <div class="buttons">
                        <button class="primary" data-testid="scene-save"
                            on:click=move |_| p.ask.set(Some(Ask::Save(save.clone())))>"Save scene"</button>
                    </div>
                }.into_any()
            }
        })
    };

    let preview_view = move || {
        p.preview.get().map(|pv| match pv {
            Err(e) => view! { <section class="panel"><p class="status error" data-testid="scene-preview-error">{e}</p></section> }.into_any(),
            Ok(pv) => {
                let (name, changes) = (pv.name.clone(), pv.changes);
                view! {
                    <section class="panel" data-testid="scene-preview-panel">
                        <div class="panel-head">
                            <h2>{format!("Preview: {}", pv.name)}</h2>
                            <span class="chip info" data-testid="scene-changes">{format!("{} change(s)", pv.changes)}</span>
                            <span class="grow"></span>
                            <button data-testid="scene-preview-close" on:click=move |_| p.preview.set(None)>"Close"</button>
                            <button class="primary" data-testid="scene-switch"
                                on:click=move |_| p.ask.set(Some(Ask::Switch(name.clone(), changes)))>"Switch…"</button>
                        </div>
                        {pv.warnings.iter().map(|w| view! {
                            <p class="alarm" data-testid="scene-warning">{w.clone()}</p>
                        }).collect_view()}
                        <p class="status" data-testid="scene-note">{pv.note.clone()}</p>
                        <table class="grid" data-testid="preview-table">
                            <thead><tr><th>"Receiver"</th><th>"RX"</th><th>"Now"</th><th>"In the scene"</th><th>"Warnings"</th></tr></thead>
                            <tbody>
                            {pv.rows.iter().map(|r| view! {
                                <tr data-testid="preview-row" data-rx=format!("{}/{}", r.rx_device, r.rx_label)
                                    data-change=r.change.to_string() data-elsewhere=r.elsewhere.is_some().to_string()
                                    class=if r.change { "sel" } else { "" }>
                                    <td>{r.rx_device.clone()}</td>
                                    <td>{format!("{} {}", r.rx_channel, r.rx_label)}</td>
                                    <td>{source_text(&r.now)}</td>
                                    <td>{preview_target(r)}</td>
                                    <td>{r.warnings.join("; ")}</td>
                                </tr>
                            }).collect_view()}
                            </tbody>
                        </table>
                    </section>
                }.into_any()
            }
        })
    };

    let result_view = move || {
        p.result.get().map(|r| match r {
            Err(e) => view! { <section class="panel"><p class="status error" data-testid="scene-result-error">{e}</p></section> }.into_any(),
            Ok(r) => {
                let back = r.before.clone();
                view! {
                    <section class="panel" data-testid="scene-result">
                        <div class="panel-head">
                            <h2>{format!("Result: {}", r.name)}</h2>
                            <span class=if r.totals.failed == 0 && r.totals.not_ok == 0 { "chip ok" } else { "chip bad" }
                                data-testid="scene-totals">{totals_text(&r)}</span>
                            <span class="grow"></span>
                            <button data-testid="scene-result-close" on:click=move |_| p.result.set(None)>"Close"</button>
                            {(!back.is_empty()).then(|| {
                                let b = back.clone();
                                view! {
                                    <button data-testid="scene-way-back" on:click=move |_| show_preview(p, b.clone())>
                                        {format!("Way back: {}", back)}
                                    </button>
                                }
                            })}
                        </div>
                        <table class="grid" data-testid="result-table">
                            <thead><tr><th>"Receiver"</th><th>"RX"</th><th>"Asked"</th><th>"Done"</th><th>"Read back"</th><th>"State"</th><th>"Level"</th><th>"Message"</th></tr></thead>
                            <tbody>
                            {r.rows.iter().map(|row| {
                                let (dev, ch) = (row.rx_device.clone(), row.rx_channel);
                                let level = move || p.levels.with(|l| level_of(l, &dev, ch));
                                view! {
                                    <tr data-testid="result-row" data-rx=format!("{}/{}", row.rx_device, row.rx_label)
                                        data-ok=row.ok.to_string() class=if row.ok { "" } else { "err" }>
                                        <td>{row.rx_device.clone()}</td>
                                        <td>{format!("{} {}", row.rx_channel, row.rx_label)}</td>
                                        <td>{source_text(&row.asked)}</td>
                                        <td data-testid="result-action">{match &row.elsewhere {
                                            Some(n) => format!("managed elsewhere ({n})"),
                                            None => row.action.clone(),
                                        }}</td>
                                        <td>{source_text(&row.after)}</td>
                                        <td data-testid="result-state">{match (&row.state, &row.status) {
                                            (Some(s), Some(t)) => format!("{s} · {t}"),
                                            (Some(s), None) => s.clone(),
                                            (None, Some(t)) => t.clone(),
                                            (None, None) => "–".to_owned(),
                                        }}</td>
                                        <td data-testid="result-level">{move || match level() {
                                            Some((t, true)) => view! { <span class="chip warn">{format!("no signal ({t})")}</span> }.into_any(),
                                            Some((t, false)) => view! { <span class="chip ok">{t}</span> }.into_any(),
                                            None => view! { <span>"–"</span> }.into_any(),
                                        }}</td>
                                        <td>{row.message.clone()}</td>
                                    </tr>
                                }
                            }).collect_view()}
                            </tbody>
                        </table>
                    </section>
                }.into_any()
            }
        })
    };

    let ask_view = move || {
        p.ask.get().map(|a| {
            let busy = p.busy.get();
            view! {
                <div class="modal-back">
                    <div class="modal" role="dialog" data-testid="scene-confirm">
                        <p data-testid="scene-confirm-text">{a.question()}</p>
                        <div class="buttons">
                            <button data-testid="scene-cancel" disabled=busy on:click=move |_| p.ask.set(None)>"Cancel"</button>
                            <button class="primary" data-testid="scene-confirm-ok" disabled=busy on:click=confirm>
                                {if busy { "Working…" } else { "Confirm" }}
                            </button>
                        </div>
                    </div>
                </div>
            }
        })
    };

    view! {
        {move || p.line.get().map(|(ok, text)| view! {
            <div class=if ok { "result ok" } else { "result err" } data-testid="scene-line"
                on:click=move |_| p.line.set(None)>{text}</div>
        })}
        {result_view}
        {preview_view}
        <section class="panel" data-testid="scenes-panel">
            <div class="panel-head"><h2>"Scenes"</h2></div>
            {list_view}
        </section>
        <section class="panel" data-testid="scene-save-panel">
            <div class="panel-head"><h2>"Save a scene"</h2></div>
            <p class="status">"Choose the receivers; every RX channel of each is saved with what it is subscribed to now (or nothing). Renames, latency, clock and multicast flows are never part of a scene."</p>
            <div class="panel-head">
                <input data-testid="scene-name" placeholder="Scene name" maxlength="80"
                    prop:value=move || p.name.get()
                    on:input=move |ev| { p.draft.set(None); p.name.set(event_target_value(&ev)); } />
                <button data-testid="scene-draft" on:click=draft>"Show rows"</button>
            </div>
            <div class="panel-head" data-testid="scene-devices">{chooser}</div>
            {draft_view}
        </section>
        {ask_view}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcontroller_api::{ApplyTotals, ChannelLevel};

    fn report(device: &str, frames: u64, rx: Vec<ChannelLevel>) -> MeterReport {
        MeterReport {
            device: device.into(),
            frames,
            rx,
            ..MeterReport::default()
        }
    }

    fn lvl(channel: u16, dbfs: Option<f32>, muted: bool) -> ChannelLevel {
        ChannelLevel {
            channel,
            label: String::new(),
            dbfs,
            clip: false,
            muted,
        }
    }

    #[test]
    fn a_level_is_silent_below_the_floor_muted_or_unsent() {
        let r = vec![report(
            "Rx-A",
            5,
            vec![
                lvl(1, Some(-12.0), false),
                lvl(2, Some(-80.0), false),
                lvl(3, None, true),
                lvl(4, None, false),
            ],
        )];
        assert_eq!(level_of(&r, "rx-a", 1), Some(("-12.0 dB".into(), false)));
        assert_eq!(level_of(&r, "rx-a", 2), Some(("< -60 dB".into(), true)));
        assert_eq!(level_of(&r, "rx-a", 3).map(|x| x.1), Some(true));
        assert_eq!(level_of(&r, "rx-a", 4).map(|x| x.1), Some(true));
        assert_eq!(level_of(&r, "rx-a", 9), None);
        assert_eq!(level_of(&r, "rx-b", 1), None);
        // No frame yet: no level, not "no signal".
        assert_eq!(
            level_of(&[report("rx-a", 0, vec![lvl(1, None, false)])], "rx-a", 1),
            None
        );
    }

    #[test]
    fn receivers_are_devices_with_rx_channels() {
        let dev = |name: &str, rx: usize| dcontroller_api::Device {
            name: name.into(),
            channels: Some(dcontroller_api::Channels {
                tx: vec![],
                rx: (1..=rx as u16)
                    .map(|c| dcontroller_api::RxChannel {
                        channel: c,
                        ..Default::default()
                    })
                    .collect(),
            }),
            ..Default::default()
        };
        let mut unread = dev("unread", 0);
        unread.channels = None;
        let d = dcontroller_api::Devices {
            devices: vec![dev("rx", 2), dev("tx-only", 0), unread],
            ..Default::default()
        };
        assert_eq!(receivers(&d), vec!["rx".to_owned()]);
    }

    #[test]
    fn texts_read_plainly() {
        assert_eq!(source_text(&None), "nothing");
        let r = SceneResult {
            totals: ApplyTotals {
                rows: 4,
                changed: 2,
                kept: 1,
                failed: 1,
                elsewhere: 0,
                ok: 3,
                not_ok: 1,
            },
            ..SceneResult::default()
        };
        assert_eq!(
            totals_text(&r),
            "4 rows: 2 changed, 1 kept, 1 failed · read back: 3 as the scene, 1 not"
        );
        let mut pr = dcontroller_api::PreviewRow {
            change: true,
            scene: None,
            ..Default::default()
        };
        assert_eq!(preview_target(&pr), "→ nothing");
        pr.change = false;
        assert_eq!(preview_target(&pr), "unchanged");
        pr.elsewhere = Some("cam".into());
        assert_eq!(
            preview_target(&pr),
            "nothing · managed elsewhere (cam), not switched"
        );
        let r2 = SceneResult {
            totals: ApplyTotals {
                rows: 2,
                elsewhere: 1,
                kept: 1,
                ok: 1,
                ..Default::default()
            },
            ..SceneResult::default()
        };
        assert_eq!(
            totals_text(&r2),
            "2 rows: 0 changed, 1 kept, 0 failed, 1 managed elsewhere · read back: 1 as the scene, 0 not"
        );
        assert!(
            Ask::Switch("snv".into(), 3)
                .question()
                .starts_with("Switch to scene “snv”? 3 subscription(s) change")
        );
    }

    #[test]
    fn typed_notes_go_on_their_rows_and_blank_ones_do_not() {
        let row = |ch: u16| dcontroller_api::SceneRow {
            rx_device: "rx".into(),
            rx_channel: ch,
            ..Default::default()
        };
        let req = SceneSave {
            rows: vec![row(1), row(2), row(3)],
            ..Default::default()
        };
        let notes = std::collections::BTreeMap::from([
            (("rx".to_owned(), 1), " its app ".to_owned()),
            (("rx".to_owned(), 2), "  ".to_owned()),
        ]);
        let out = with_notes(req, &notes);
        assert_eq!(out.rows[0].elsewhere.as_deref(), Some("its app"));
        assert_eq!(out.rows[1].elsewhere, None);
        assert_eq!(out.rows[2].elsewhere, None);
    }
}
