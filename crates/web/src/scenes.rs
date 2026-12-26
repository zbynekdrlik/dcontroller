//! The Scenes page (#168): Dante patch scenes, saved from the receivers'
//! live state, previewed row by row and switched to only after the
//! operator confirms. A switch's result is read back per row (state, the
//! device's status and the channel's level), and its "before …" scene is
//! the way back, one click away with the same preview. Every action is
//! confirmed in a dialog and logged by the server with the user. A scene
//! also holds the settings of ticked rig services (#252, `settings.rs`).

use dcontroller_api::{
    ChannelLevel, LastSwitch, MeterReport, RowKey, Scene, SceneApply, SceneArrival, SceneDraft,
    SceneName, ScenePreview, SceneRename, SceneRenames, SceneReply, SceneResult, SceneSave,
    SceneService, SettingRow, Standby, settings_counts,
};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::{Ctl, mtr, pages, source_text};
use dcontroller_api::chan;
/// The renames a preview matched (#251): `old → new`, one line.
pub use dcontroller_api::renames_words as renames_text;

pub mod settings;

/// How often a result's levels are read.
const LEVELS_POLL: std::time::Duration = std::time::Duration::from_millis(1000);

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

/// The TX numbers of the listed devices, so a row's source reads
/// `dsg 1 · STREAM master L` (#176). Untracked: the page is outside the
/// device poll, and its rows are drawn after the list is in.
fn index() -> chan::Index {
    expect_context::<Ctl>()
        .devices
        .with_untracked(|d| chan::Index::of_maybe(d.as_ref().and_then(|d| d.as_ref().ok())))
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
pub fn preview_target(ix: &chan::Index, r: &dcontroller_api::PreviewRow) -> String {
    if r.change {
        format!("→ {}", source_text(ix, &r.scene))
    } else if r.held {
        // #251: a name of the row is not on the network; its reason is in
        // the row's warnings.
        "not sent".to_owned()
    } else {
        "unchanged".to_owned()
    }
}

/// A draft's, save's or switch's answer: its value, or why it was refused.
pub fn reply<T>(r: SceneReply<T>) -> Result<T, String> {
    match (r.ok, r.value) {
        (true, Some(v)) => Ok(v),
        (true, None) => Err("the server answered without a result".into()),
        (false, _) => Err(r.message),
    }
}

/// How the receivers stand against the last scene switched to.
pub fn last_state(l: &LastSwitch) -> String {
    if l.gone {
        "the scene was deleted since".to_owned()
    } else if !l.differs.is_empty() || !settings::changes(&l.settings).is_empty() {
        let set = settings::changes(&l.settings).len();
        let what: Vec<String> = [(l.differs.len(), "row(s)"), (set, "setting(s)")]
            .iter()
            .filter(|(n, _)| *n > 0)
            .map(|(n, w)| format!("{n} {w}"))
            .collect();
        format!("{} differ from the scene now", what.join(", "))
    } else if l.held > 0 {
        format!("{} row(s) held: a name is not on the network", l.held)
    } else if !l.waiting.is_empty() || !l.settings_waiting.is_empty() {
        let who: Vec<String> = [
            (l.waiting.len(), "receiver(s)"),
            (l.settings_waiting.len(), "service(s)"),
        ]
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, w)| format!("{n} {w}"))
        .collect();
        format!("waiting for {}", who.join(", "))
    } else if !l.settings.is_empty() {
        format!("{} service(s) not compared", l.settings.len())
    } else {
        "every row is as the scene".to_owned()
    }
}

/// The scene's way back by itself (#375) and its chip's colour: in force
/// once its source was heard.
pub fn standby_text(s: &Standby) -> (String, &'static str) {
    if s.source.is_empty() {
        (
            format!("{} by itself: off, no single source", s.back),
            "chip warn",
        )
    } else if s.heard {
        (
            format!(
                "{} by itself after {} s without {}",
                s.back, s.after_s, s.source
            ),
            "chip ok",
        )
    } else {
        (
            format!("{} by itself: off, {} not heard yet", s.back, s.source),
            "chip warn",
        )
    }
}

/// The receivers of the last switch not on yet (#252).
pub fn waiting_text(w: &[String]) -> String {
    format!("Set when on: {}", w.join(", "))
}

/// What was set on a receiver that came online after the switch (#252).
pub fn arrival_text(a: &SceneArrival) -> String {
    let t = &a.totals;
    format!(
        "{} came online: {} · read back: {} as the scene, {} not",
        a.device,
        t.counts(),
        t.ok,
        t.not_ok
    )
}

/// A result's summary line.
pub fn totals_text(r: &SceneResult) -> String {
    let t = &r.totals;
    format!(
        "{} rows: {} · read back: {} as the scene, {} not",
        t.rows,
        t.counts(),
        t.ok,
        t.not_ok
    ) + &match settings_counts(&r.settings) {
        c if c.is_empty() => c,
        c => format!(" · {c}"),
    }
}

/// Everything is as the scene asks after a switch.
pub fn all_ok(r: &SceneResult) -> bool {
    r.totals.failed == 0 && r.totals.not_ok == 0 && r.settings.iter().all(|s| s.ok)
}

pub(crate) async fn post_json<Q: serde::Serialize, A: serde::de::DeserializeOwned>(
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
        return Ok(());
    }
    let why = res.text().await.unwrap_or_default();
    Err(if why.is_empty() {
        format!("server answered {}", res.status())
    } else {
        why
    })
}

/// The end of a save's question when it replaces the scene saved `when`:
/// what only that one has is named, and the receivers that are off the
/// network, whose saved rows stay (#324).
pub fn over_words(when: &str, gone: &[String], kept: &[String]) -> String {
    let named = |what: &str, names: &[String]| {
        if names.is_empty() {
            String::new()
        } else {
            format!(" {what}: {}.", names.join(", "))
        }
    };
    format!(
        ", over the one of {when}?{}{}",
        named("No longer in it", gone),
        named("Off the network, kept as saved", kept)
    )
}

/// A confirmation the operator is asked for.
#[derive(Clone, Debug, PartialEq)]
enum Ask {
    Save(SceneDraft),
    /// The scene, and the rows and the services' values its preview (or the
    /// last switch's check) showed as changing.
    Switch(String, Vec<RowKey>, Vec<SettingRow>),
    Delete(String),
    /// The scene and the renames its preview matched (#251).
    Rename(String, Vec<SceneRename>),
}

impl Ask {
    fn question(&self) -> String {
        match self {
            Ask::Save(d) => {
                let names: Vec<String> = d.values.iter().map(|v| v.name.clone()).collect();
                let end = d.over.as_ref().map_or_else(
                    || "?".to_owned(),
                    |o| over_words(&pages::time_text(o.saved_at as i64), &o.gone, &o.kept),
                );
                format!(
                    "Save scene “{}” with {} rows of {}{}{end}",
                    d.scene.name,
                    d.scene.rows.len(),
                    if d.scene.devices.is_empty() {
                        "no receiver".to_owned()
                    } else {
                        d.scene.devices.join(", ")
                    },
                    settings::save_words(&names)
                )
            }
            Ask::Switch(n, rows, set) => format!(
                "Switch to scene “{n}”? {}",
                settings::switch_words(rows.len(), set.len())
            ),
            Ask::Delete(n) => format!("Delete scene “{n}”? The devices are not changed."),
            Ask::Rename(n, r) => format!(
                "Use new names in “{n}”: {}? The devices are not changed.",
                renames_text(r)
            ),
        }
    }
}

/// The page's state, shared by its parts.
#[derive(Clone, Copy)]
struct Page {
    list: RwSignal<Option<Result<Vec<Scene>, String>>>,
    name: RwSignal<String>,
    chosen: RwSignal<Vec<String>>,
    /// The services a scene can hold, and the ticked ones (#252).
    services: RwSignal<Vec<SceneService>>,
    ticked: RwSignal<Vec<String>>,
    /// The services were read once.
    services_read: RwSignal<bool>,
    draft: RwSignal<Option<Result<SceneDraft, String>>>,
    /// The last scene switched to and what differs from it now.
    last: RwSignal<Option<Result<Option<LastSwitch>, String>>>,
    /// Which check of the last switch is the newest: an older answer that
    /// comes later is dropped.
    last_seq: RwSignal<u32>,
    preview: RwSignal<Option<Result<ScenePreview, String>>>,
    result: RwSignal<Option<Result<SceneResult, String>>>,
    /// When the result came (ms since the epoch): its levels are read for
    /// [`LEVELS_FOR_MS`] after it.
    result_at: RwSignal<f64>,
    levels: RwSignal<Vec<MeterReport>>,
    ask: RwSignal<Option<Ask>>,
    busy: RwSignal<bool>,
    line: RwSignal<Option<(bool, String)>>,
}

/// The hover of "Use new names…" (#251).
const RENAME_HOVER: &str = "Renamed outside dcontroller. The scene takes these names on your \
     confirm; until then their rows are not sent. No device is changed.";

/// How long a result's levels are read.
const LEVELS_FOR_MS: f64 = 60_000.0;

fn reload(p: Page) {
    spawn_local(async move { p.list.set(Some(pages::get_json("/api/scenes").await)) });
    spawn_local(async move {
        match pages::get_json("/api/scenes/services").await {
            Ok(now) => {
                p.services.update(|list| {
                    *list = p.ticked.with_untracked(|t| settings::offered(list, t, now));
                });
                p.services_read.set(true);
            }
            Err(e) => leptos::logging::log!("scene services: {e}"),
        }
    });
    check_last(p);
}

/// Reads the last switch and what differs from it now (the server reads
/// the receivers live). Only on the page's opening, after an action and on
/// a click: never on a timer, and it never switches anything.
fn check_last(p: Page) {
    // `None`: the page was left meanwhile, its signals are gone.
    let Some(seq) = p.last_seq.try_get_untracked().map(|n| n + 1) else {
        return;
    };
    p.last_seq.set(seq);
    spawn_local(async move {
        let r = pages::get_json("/api/scenes/last").await;
        if p.last_seq.try_get_untracked() == Some(seq) {
            p.last.set(Some(r));
        }
    });
}

/// Asks for what a save of the form as it stands would hold.
fn show_draft(p: Page) {
    // `None`: the page was left meanwhile, its signals are gone.
    let form = move || {
        Some(SceneSave {
            name: p.name.try_get_untracked()?,
            devices: p.chosen.try_get_untracked()?,
            services: p.ticked.try_get_untracked()?,
            ..SceneSave::default()
        })
    };
    let Some(req) = form() else {
        return;
    };
    spawn_local(async move {
        let d = post_json("/api/scenes/draft", &req).await.and_then(reply);
        if form().is_some_and(|now| same_form(&req, &now)) {
            p.draft.set(Some(d));
        }
    });
}

/// The form `now` still asks what `asked` did.
pub fn same_form(asked: &SceneSave, now: &SceneSave) -> bool {
    (&asked.name, &asked.devices, &asked.services) == (&now.name, &now.devices, &now.services)
}

/// `s` can be saved again: the device list is there, and the services when
/// it holds some (one not read yet would be left out).
pub fn can_save_again(s: &Scene, devices: bool, services: bool) -> bool {
    devices && (services || s.settings.is_empty())
}

/// The ones of `offered` that `held` names (case aside), as offered.
pub fn held_of(offered: &[String], held: &[String]) -> Vec<String> {
    offered
        .iter()
        .filter(|o| held.iter().any(|h| h.eq_ignore_ascii_case(o)))
        .cloned()
        .collect()
}

/// The receivers a scene that holds `held` is saved again with: by the
/// name they have in `there`, one that is off the network by its own
/// (#324).
pub fn again_of(there: &[String], held: &[String]) -> Vec<String> {
    held.iter()
        .map(|h| {
            there
                .iter()
                .find(|t| t.eq_ignore_ascii_case(h))
                .unwrap_or(h)
        })
        .cloned()
        .collect()
}

/// The receivers to choose from: the ones there, then the chosen ones that
/// are not, so they can be taken out; each with whether it is off.
pub fn choices(
    d: Option<&Result<dcontroller_api::Devices, String>>,
    chosen: &[String],
) -> Vec<(String, bool)> {
    let d = d.and_then(|d| d.as_ref().ok());
    let there = d.map(receivers).unwrap_or_default();
    // Listed but not read yet, or no list at all, is not off.
    let off =
        |c: &str| d.is_some_and(|d| !d.devices.iter().any(|x| x.name.eq_ignore_ascii_case(c)));
    let mut rest = chosen.to_vec();
    rest.retain(|c| !there.contains(c));
    let there = there.into_iter().map(|n| (n, false));
    there
        .chain(rest.into_iter().map(|n| (n.clone(), off(&n))))
        .collect()
}

/// Fills the form with `s`'s receivers and its services that are there and
/// shows what a save over it would hold.
fn save_again(p: Page, ctl: Ctl, s: &Scene) {
    let there = ctl.devices.with_untracked(|d| match d {
        Some(Ok(d)) => receivers(d),
        _ => Vec::new(),
    });
    let offered: Vec<String> = p
        .services
        .with_untracked(|v| v.iter().map(|x| x.service.clone()).collect());
    let held: Vec<String> = s.settings.iter().map(|x| x.service.clone()).collect();
    p.name.set(s.name.clone());
    p.chosen.set(again_of(&there, &s.devices));
    p.ticked.set(held_of(&offered, &held));
    p.draft.set(None);
    show_draft(p);
    if let Some(e) = document().get_element_by_id("scene-save-panel") {
        e.scroll_into_view();
    }
}

fn show_preview(p: Page, name: String) {
    p.preview.set(None);
    spawn_local(async move {
        p.preview.set(Some(
            post_json("/api/scenes/preview", &SceneName { name }).await,
        ));
    });
}

/// The receivers of the result shown, while its levels are still read.
fn level_devices(p: Page) -> Vec<String> {
    if js_sys::Date::now() - p.result_at.get_untracked() > LEVELS_FOR_MS {
        return Vec::new();
    }
    p.result.with_untracked(|r| match r {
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
    })
}

#[component]
pub fn ScenesPage() -> impl IntoView {
    let p = Page {
        list: RwSignal::new(None),
        name: RwSignal::new(String::new()),
        chosen: RwSignal::new(Vec::new()),
        services: RwSignal::new(Vec::new()),
        ticked: RwSignal::new(Vec::new()),
        services_read: RwSignal::new(false),
        draft: RwSignal::new(None),
        last: RwSignal::new(None),
        last_seq: RwSignal::new(0),
        preview: RwSignal::new(None),
        result: RwSignal::new(None),
        result_at: RwSignal::new(0.0),
        levels: RwSignal::new(Vec::new()),
        ask: RwSignal::new(None),
        busy: RwSignal::new(false),
        line: RwSignal::new(None),
    };
    reload(p);
    let poll = move || {
        let names = level_devices(p);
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
    view! {
        {move || p.line.get().map(|(ok, text)| view! {
            <div class=if ok { "result ok" } else { "result err" } data-testid="scene-line" data-use="1"
                on:click=move |_| p.line.set(None)>{text}</div>
        })}
        <LastPanel p=p/>
        <ResultPanel p=p/>
        <PreviewPanel p=p/>
        <ListPanel p=p/>
        <SavePanel p=p/>
        <AskDialog p=p/>
    }
}

/// The last scene switched to, and every row where the live state differs
/// from it now, with "switch again" through the same confirmation,
/// preview count and read-back.
#[component]
fn LastPanel(p: Page) -> impl IntoView {
    move || {
        match p.last.get() {
        None | Some(Ok(None)) => ().into_any(),
        Some(Err(e)) => view! {
            <section class="panel"><p class="status error" data-testid="last-error">{format!("Last switch not readable: {e}")}</p></section>
        }.into_any(),
        Some(Ok(Some(l))) => {
            let ix = index();
            let (name, n) = (l.name.clone(), l.differs.len());
            let keys: Vec<RowKey> = l.differs.iter().map(dcontroller_api::PreviewRow::key).collect();
            let set = settings::changes(&l.settings);
            let again = n > 0 || !set.is_empty();
            let clean = !l.gone
                && l.differs.is_empty()
                && l.held == 0
                && l.waiting.is_empty()
                && l.settings.is_empty()
                && l.settings_waiting.is_empty();
            view! {
                <section class="panel" data-testid="last-panel">
                    <div class="panel-head">
                        <h2>{format!("Last switch: {}", l.name)}</h2>
                        <span class="muted">{format!("{} · {}", pages::time_text(l.at as i64), l.user)}</span>
                        <span class=if clean { "chip ok" } else { "chip warn" } data-testid="last-state">{last_state(&l)}</span>
                        <span class="grow"></span>
                        <button data-testid="last-check" on:click=move |_| check_last(p)>"Check again"</button>
                        {(again && !l.gone).then(|| view! {
                            <button class="primary" data-testid="last-switch-again"
                                on:click=move |_| p.ask.set(Some(Ask::Switch(name.clone(), keys.clone(), set.clone())))>"Switch again…"</button>
                        })}
                    </div>
                    {l.warnings.iter().map(|w| view! { <p class="alarm" data-testid="last-warning">{w.clone()}</p> }).collect_view()}
                    {l.standby.as_ref().map(|s| {
                        let (text, class) = standby_text(s);
                        view! { <p class="status"><span class=class data-testid="last-standby">{text}</span></p> }
                    })}
                    {(!l.waiting.is_empty() && !l.gone).then(|| view! {
                        <p class="status" data-testid="last-waiting">{waiting_text(&l.waiting)}</p>
                    })}
                    {(!l.settings_waiting.is_empty() && !l.gone).then(|| view! {
                        <p class="status" data-testid="last-services-waiting">{waiting_text(&l.settings_waiting)}</p>
                    })}
                    {l.settings_arrivals.iter().rev().map(|a| view! {
                        <p class="status" data-testid="last-service-arrival" data-id=a.device.clone()>
                            <span class="muted">{pages::time_text(a.at as i64)}</span>" "{a.message.clone()}
                        </p>
                    }).collect_view()}
                    {l.arrivals.iter().rev().map(|a| view! {
                        <p class="status" data-testid="last-arrival" data-device=a.device.clone()>
                            <span class="muted">{pages::time_text(a.at as i64)}</span>" "{arrival_text(a)}
                        </p>
                    }).collect_view()}
                    {(n > 0).then(|| view! {
                        <p class="status" title="Nothing is switched again without your click.">"An app restart can bring back an old subscription."</p>
                        <table class="grid" data-testid="last-table">
                            <thead><tr><th>"Receiver"</th><th>"RX"</th><th>"Now"</th><th>"In the scene"</th></tr></thead>
                            <tbody>
                            {l.differs.iter().map(|r| view! {
                                <tr data-testid="last-row" data-rx=format!("{}/{}", r.rx_device, r.rx_label)>
                                    <td>{r.rx_device.clone()}</td>
                                    <td>{chan::channel(r.rx_channel, &r.rx_label)}</td>
                                    <td>{source_text(&ix, &r.now)}</td>
                                    <td>{source_text(&ix, &r.scene)}</td>
                                </tr>
                            }).collect_view()}
                            </tbody>
                        </table>
                    })}
                    {settings::preview_table(&l.settings)}
                </section>
            }.into_any()
        }
    }
    }
}

#[component]
fn ListPanel(p: Page) -> impl IntoView {
    let ctl = expect_context::<Ctl>();
    let list_view = move || {
        match p.list.get() {
        None => view! { <p class="status">"Loading…"</p> }.into_any(),
        Some(Err(e)) => view! { <p class="status error">{format!("Scenes not readable: {e}")}</p> }.into_any(),
        Some(Ok(v)) if v.is_empty() => view! {
            <p class="status" data-testid="scenes-empty">"No scenes yet."</p>
        }.into_any(),
        Some(Ok(v)) => view! {
            <table class="grid" data-testid="scenes-table">
                <thead><tr><th>"Scene"</th><th>"Saved"</th><th>"By"</th><th>"Receivers"</th><th>"Rows"</th><th>"Services"</th><th></th></tr></thead>
                <tbody>
                {v.into_iter().map(|s| {
                    let (n1, n2, again) = (s.name.clone(), s.name.clone(), s.clone());
                    let held = s.clone();
                    let ready = move || can_save_again(&held,
                        ctl.devices.with(|d| matches!(d, Some(Ok(_)))), p.services_read.get());
                    view! {
                        <tr data-testid="scene-row" data-name=s.name.clone()>
                            <td class="strong">{s.name.clone()}</td>
                            <td>{pages::time_text(s.saved_at as i64)}</td>
                            <td>{s.saved_by.clone()}</td>
                            <td>{s.devices.join(", ")}</td>
                            <td>{s.rows.len()}</td>
                            <td data-testid="scene-row-services">{s.settings.iter()
                                .map(|x| format!("{} {}", x.app, x.service)).collect::<Vec<_>>().join(", ")}</td>
                            <td class="buttons">
                                <button data-testid="scene-preview" on:click=move |_| show_preview(p, n1.clone())>"Preview"</button>
                                <button data-testid="scene-again" disabled=move || !ready() on:click=move |_| save_again(p, ctl, &again)>"Save again…"</button>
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
    view! {
        <section class="panel" data-testid="scenes-panel">
            <div class="panel-head"><h2>"Scenes"</h2></div>
            {list_view}
        </section>
    }
}

#[component]
fn SavePanel(p: Page) -> impl IntoView {
    let ctl = expect_context::<Ctl>();
    let chooser = move || {
        ctl.devices
            .with(|d| choices(d.as_ref(), &p.chosen.get()))
            .into_iter()
            .map(|(n, off)| {
                let text = if off {
                    format!("{n} · off")
                } else {
                    n.clone()
                };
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
                        }>{text}</button>
                }
            })
            .collect_view()
    };
    let draft_view = move || {
        p.draft.get().map(|d| match d {
            Err(e) => view! { <p class="status error" data-testid="scene-draft-error">{e}</p> }.into_any(),
            Ok(d) => {
                let ix = index();
                let save = d.clone();
                let s = d.scene;
                view! {
                    {settings::draft_table(&d.values)}
                    <table class="grid" data-testid="scene-draft-rows">
                        <thead><tr><th>"Receiver"</th><th>"RX"</th><th>"Subscribed to"</th></tr></thead>
                        <tbody>
                        {s.rows.iter().map(|r| view! {
                            <tr data-testid="draft-row" data-rx=format!("{}/{}", r.rx_device, r.rx_label)>
                                <td>{r.rx_device.clone()}</td>
                                <td>{chan::channel(r.rx_channel, &r.rx_label)}</td>
                                <td>{source_text(&ix, &r.source)}</td>
                            </tr>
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
    view! {
        <section class="panel" id="scene-save-panel" data-testid="scene-save-panel">
            <div class="panel-head"><h2>"Save a scene"</h2></div>
            <p class="status" title="Every RX channel of each chosen receiver is saved with what it is subscribed to now. Renames, latency, clock and multicast flows are never part of a scene.">"Choose the receivers."</p>
            <div class="panel-head">
                <input data-testid="scene-name" placeholder="Scene name" maxlength="80"
                    prop:value=move || p.name.get()
                    on:input=move |ev| { p.draft.set(None); p.name.set(event_target_value(&ev)); } />
                <button data-testid="scene-draft" on:click=move |_| show_draft(p)>"Show rows"</button>
            </div>
            <div class="panel-head" data-testid="scene-devices">{chooser}</div>
            {settings::chooser(p.services, p.ticked, move || p.draft.set(None))}
            {draft_view}
        </section>
    }
}

#[component]
fn PreviewPanel(p: Page) -> impl IntoView {
    move || {
        p.preview.get().map(|pv| match pv {
            Err(e) => view! { <section class="panel"><p class="status error" data-testid="scene-preview-error">{e}</p></section> }.into_any(),
            Ok(pv) => {
                let ix = index();
                let name = pv.name.clone();
                let set = settings::changes(&pv.settings);
                let keys: Vec<RowKey> = pv.rows.iter().filter(|r| r.change).map(dcontroller_api::PreviewRow::key).collect();
                view! {
                    <section class="panel" data-testid="scene-preview-panel">
                        <div class="panel-head">
                            <h2>{format!("Preview: {}", pv.name)}</h2>
                            <span class="chip info" data-testid="scene-changes">{format!("{} change(s)", pv.changes + set.len())}</span>
                            <span class="grow"></span>
                            <button data-testid="scene-preview-close" on:click=move |_| p.preview.set(None)>"Close"</button>
                            <button class="primary" data-testid="scene-switch"
                                on:click=move |_| p.ask.set(Some(Ask::Switch(name.clone(), keys.clone(), set.clone())))>"Switch…"</button>
                        </div>
                        {pv.warnings.iter().map(|w| view! {
                            <p class="alarm" data-testid="scene-warning">{w.clone()}</p>
                        }).collect_view()}
                        {(!pv.renames.is_empty()).then(|| {
                            let (n, r) = (pv.name.clone(), pv.renames.clone());
                            view! {
                                <div class="panel-head" data-testid="scene-renames">
                                    {pv.renames.iter().map(|x| view! {
                                        <span class="chip warn" data-testid="scene-renamed" data-old=x.old.clone()
                                            data-new=x.new.clone() title=x.by.clone()>{format!("{} → {}", x.old, x.new)}</span>
                                    }).collect_view()}
                                    <button class="primary" data-testid="scene-rename" title=RENAME_HOVER
                                        on:click=move |_| p.ask.set(Some(Ask::Rename(n.clone(), r.clone())))>"Use new names…"</button>
                                </div>
                            }
                        })}
                        <p class="status" data-testid="scene-note">{pv.note.clone()}</p>
                        {settings::preview_table(&pv.settings)}
                        <table class="grid" data-testid="preview-table">
                            <thead><tr><th>"Receiver"</th><th>"RX"</th><th>"Now"</th><th>"In the scene"</th><th>"Warnings"</th></tr></thead>
                            <tbody>
                            {pv.rows.iter().map(|r| view! {
                                <tr data-testid="preview-row" data-rx=format!("{}/{}", r.rx_device, r.rx_label)
                                    data-change=r.change.to_string() data-held=r.held.to_string()
                                    class=if r.change { "sel" } else { "" }>
                                    <td>{r.rx_device.clone()}</td>
                                    <td>{chan::channel(r.rx_channel, &r.rx_label)}</td>
                                    <td>{source_text(&ix, &r.now)}</td>
                                    <td>{preview_target(&ix, r)}</td>
                                    <td>{r.warnings.join("; ")}</td>
                                </tr>
                            }).collect_view()}
                            </tbody>
                        </table>
                    </section>
                }.into_any()
            }
        })
    }
}

#[component]
fn ResultPanel(p: Page) -> impl IntoView {
    move || {
        p.result.get().map(|r| match r {
            Err(e) => view! { <section class="panel"><p class="status error" data-testid="scene-result-error">{e}</p></section> }.into_any(),
            Ok(r) => {
                let ix = index();
                let back = r.before.clone();
                view! {
                    <section class="panel" data-testid="scene-result">
                        <div class="panel-head">
                            <h2>{format!("Result: {}", r.name)}</h2>
                            <span class=if all_ok(&r) { "chip ok" } else { "chip bad" }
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
                        {settings::result_table(&r.settings)}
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
                                        <td>{chan::channel(row.rx_channel, &row.rx_label)}</td>
                                        <td>{source_text(&ix, &row.asked)}</td>
                                        <td data-testid="result-action">{row.action.clone()}</td>
                                        <td>{source_text(&ix, &row.after)}</td>
                                        <td data-testid="result-state">{match (&row.state, &row.status) {
                                            (Some(s), Some(t)) => format!("{s} · {t}"),
                                            (Some(s), None) => s.clone(),
                                            (None, Some(t)) => t.clone(),
                                            (None, None) => "–".to_owned(),
                                        }}</td>
                                        <td data-testid="result-level">{move || match level() {
                                            Some((t, true)) => view! { <span class="chip warn" data-testid="level-silent">{format!("no signal ({t})")}</span> }.into_any(),
                                            Some((t, false)) => view! { <span class="chip ok" data-testid="level-on">{t}</span> }.into_any(),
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
    }
}

/// Runs the confirmed action.
async fn run(p: Page, ctl: Ctl, a: Ask) {
    match a {
        Ask::Save(d) => {
            let req = SceneSave {
                name: d.scene.name,
                devices: d.scene.devices,
                rows: d.scene.rows,
                settings: d.scene.settings,
                over: d.over.map_or(0, |o| o.saved_at),
                ..SceneSave::default()
            };
            match post_json::<_, SceneReply<Scene>>("/api/scenes/save", &req)
                .await
                .and_then(reply)
            {
                Ok(saved) => {
                    p.line
                        .set(Some((true, format!("Saved scene “{}”", saved.name))));
                    p.draft.set(None);
                    p.name.set(String::new());
                    // A preview of the scene it replaced shows another one.
                    if p.preview
                        .try_with_untracked(|x| matches!(x, Some(Ok(v)) if v.name == saved.name))
                        == Some(true)
                    {
                        p.preview.set(None);
                    }
                }
                Err(e) => p.line.set(Some((false, format!("Not saved: {e}")))),
            }
        }
        Ask::Switch(name, rows, settings) => {
            let at = pages::time_text((js_sys::Date::now() / 1000.0) as i64);
            let r = post_json::<_, SceneReply<SceneResult>>(
                "/api/scenes/apply",
                &SceneApply {
                    name: name.clone(),
                    at,
                    rows,
                    settings,
                },
            )
            .await
            .and_then(reply);
            p.line.set(Some(match &r {
                Ok(r) => (
                    all_ok(r),
                    format!("Switched to “{}”: {}", r.name, totals_text(r)),
                ),
                Err(e) => (false, format!("Not switched: {e}")),
            }));
            if r.is_ok() {
                p.levels.set(Vec::new());
                p.result_at.set(js_sys::Date::now());
                p.result.set(Some(r));
                p.preview.set(None);
            } else {
                // Refused (the receivers moved): show what a switch would change now.
                show_preview(p, name);
            }
            ctl.devices.set(Some(crate::fetch_devices().await));
        }
        Ask::Rename(name, renames) => {
            let r = post_json::<_, SceneReply<ScenePreview>>(
                "/api/scenes/rename",
                &SceneRenames {
                    name: name.clone(),
                    renames: renames.clone(),
                },
            )
            .await
            .and_then(reply);
            match r {
                Ok(pv) => {
                    p.line.set(Some((
                        true,
                        format!("Renamed in scene “{name}”: {}", renames_text(&renames)),
                    )));
                    p.preview.set(Some(Ok(pv)));
                }
                Err(e) => {
                    p.line.set(Some((false, format!("Not renamed: {e}"))));
                    // Refused (the devices moved): show what is found now.
                    show_preview(p, name);
                }
            }
        }
        Ask::Delete(name) => {
            match post_empty("/api/scenes/delete", &SceneName { name: name.clone() }).await {
                Ok(()) => {
                    p.line.set(Some((true, format!("Deleted scene “{name}”"))));
                    if p.preview
                        .try_with_untracked(|x| matches!(x, Some(Ok(v)) if v.name == name))
                        == Some(true)
                    {
                        p.preview.set(None);
                    }
                }
                Err(e) => p.line.set(Some((false, format!("Not deleted: {e}")))),
            }
        }
    }
}

#[component]
fn AskDialog(p: Page) -> impl IntoView {
    let ctl = expect_context::<Ctl>();
    let confirm = move |_| {
        let Some(a) = p.ask.get_untracked() else {
            return;
        };
        p.busy.set(true);
        spawn_local(async move {
            run(p, ctl, a).await;
            reload(p);
            p.busy.set(false);
            p.ask.set(None);
        });
    };
    move || {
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
    }
}

#[cfg(test)]
mod tests;
