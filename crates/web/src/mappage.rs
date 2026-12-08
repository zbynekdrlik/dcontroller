//! The Map page (dcontroller #122): the schema of what is connected to
//! what, and under it the chart of the connection the user clicked (the
//! worst one until then). The schema is redrawn on any change; the panel
//! under it stays mounted, so its chart keeps its zoom.

use super::*;
use dcontroller_api::Links;
use pages::{Hist, RangeHead};
use wasm_bindgen::JsCast;

/// The map's state: the connections' last hour, and the connection the
/// hash names (`None`: the worst one shows).
#[derive(Clone, Copy)]
pub struct MapCtl {
    pub links: RwSignal<Option<Result<Links, String>>>,
    pub chosen: RwSignal<Option<map::Sel>>,
    /// What shows above the detail: the schema, or one of the lists.
    pub view: RwSignal<MapView>,
    /// The window the colours speak of (#142): the chart's range, one choice
    /// (#200), so it is read from [`Hist::range`], never set on its own.
    pub span: Memo<map::Span>,
    /// The video network (#124 phase 1), as `/api/video` last gave it.
    pub video: RwSignal<Option<Result<dcontroller_api::VideoReport, String>>>,
    /// The video connection shown (its id) and its reads over the range.
    pub video_sel: RwSignal<Option<String>>,
    pub video_hist: RwSignal<Option<Result<dcontroller_api::VideoHistory, String>>>,
    /// The network the schema and the Links table show (#124).
    pub layer: RwSignal<map::Layer>,
    /// Only the connections in trouble stay bright (#122).
    pub problems: RwSignal<bool>,
    /// A device looked for by name (#122).
    pub find: RwSignal<String>,
    /// Where the owner put each device (#122), as `/api/places` gave it.
    pub places: RwSignal<Option<dcontroller_api::Places>>,
    /// A place being typed (device, text) and what the last save said:
    /// kept here, since the detail is drawn again on every change.
    pub place_draft: RwSignal<Option<(String, String)>>,
    pub place_note: RwSignal<String>,
    /// The rig services (#197), as `/api/services` last gave them.
    pub services: RwSignal<Option<Result<Vec<dcontroller_api::service::Service>, String>>>,
}

async fn send_place(req: &dcontroller_api::Place) -> Result<dcontroller_api::Places, String> {
    let res = gloo_net::http::Request::post("/api/place")
        .json(req)
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !res.ok() {
        let why = res.text().await.unwrap_or_default();
        return Err(format!(
            "not stored: server answered {} {why}",
            res.status()
        ));
    }
    res.json().await.map_err(|e| e.to_string())
}

/// A device that was on the network and is not now (#122): when it was
/// last seen, what it was, and the way to forget it once it is gone for
/// good (an explicit, confirmed, logged action).
#[component]
fn AbsentDevice(absent: dcontroller_api::Absent) -> impl IntoView {
    let name = StoredValue::new(absent.device.name.clone());
    let note = RwSignal::new(String::new());
    let what = [
        absent.device.manufacturer.clone(),
        absent.device.model.clone(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" ");
    let forget = move |_| {
        let device = name.get_value();
        let ask = format!(
            "Forget {device}? Its box, its place and its last subscriptions leave the Map. It comes back when it is on the network again."
        );
        if !window().confirm_with_message(&ask).unwrap_or(false) {
            return;
        }
        spawn_local(async move {
            let req = dcontroller_api::Forget {
                device: device.clone(),
            };
            let res = async {
                let r = gloo_net::http::Request::post("/api/forget")
                    .json(&req)
                    .map_err(|e| e.to_string())?
                    .send()
                    .await
                    .map_err(|e| e.to_string())?;
                if r.ok() {
                    Ok(())
                } else {
                    Err(format!("server answered {}", r.status()))
                }
            }
            .await;
            match res {
                Ok(()) => {
                    note.set(format!("{device} forgotten"));
                    let _ = window().location().set_hash("#map");
                }
                Err(e) => note.set(format!("Not forgotten: {e}")),
            }
        });
    };
    view! {
        <div class="panel absent" data-testid="map-dev-absent">
            {absent.elsewhere.as_ref().map(|e| view! {
                <p data-testid="map-dev-elsewhere"><b>"Seen on another network"</b>
                    <span title="Not the Dante network: dcontroller does not control it there.">{format!(" · {} on {}", e.address, e.interface)}</span></p>
            })}
            <p><b>"Not on the network"</b>{format!(" · last seen {}", map::ago_text(absent.ago_s))}
                <span class="muted">{format!(" ({})", pages::time_text(absent.last_seen as i64))}</span></p>
            <p class="muted small" title="Its lines are the subscriptions it had when last seen, not measured.">{format!("{what} · last record")}</p>
            <button class="act" data-testid="map-forget" on:click=forget>{format!("Forget {}", absent.device.name)}</button>
            <span class="muted small" data-testid="map-forget-note">{move || note.get()}</span>
        </div>
    }
}

/// Leaves a video node out of the Map, or puts it back (#182).
async fn send_leave_out(node: &str, out: bool) -> Result<(), String> {
    let req = dcontroller_api::LeaveOut {
        node: node.to_owned(),
        out,
    };
    let r = gloo_net::http::Request::post("/api/video/leave-out")
        .json(&req)
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if r.ok() {
        Ok(())
    } else {
        Err(format!("server answered {}", r.status()))
    }
}

/// A video node's card (#182): what it is, and the way to leave it out of
/// the Map when it is no part of the editing rig (explicit, confirmed,
/// logged).
#[component]
fn VideoNodeCard(name: String) -> impl IntoView {
    let m = expect_context::<MapCtl>();
    let node = StoredValue::new(name.clone());
    let note = RwSignal::new(String::new());
    let kind = m.video.with_untracked(|v| match v {
        Some(Ok(v)) => v
            .nodes
            .iter()
            .find(|n| n.name.eq_ignore_ascii_case(&name))
            .map(|n| n.kind.clone()),
        _ => None,
    });
    let leave = move |_| {
        let node = node.get_value();
        let ask = format!(
            "Leave {node} out of the Map? Its box, its lines and its warnings go; it is still read. \"Put back\" on the Video view brings it back."
        );
        if !window().confirm_with_message(&ask).unwrap_or(false) {
            return;
        }
        spawn_local(async move {
            match send_leave_out(&node, true).await {
                Ok(()) => {
                    note.set(format!("{node} left out of the Map"));
                    load_links(m);
                    let _ = window().location().set_hash("#map");
                }
                Err(e) => note.set(format!("Not left out: {e}")),
            }
        });
    };
    view! {
        <div class="panel" data-testid="map-video-node">
            <p><b>{format!("Video node{}", kind.map(|k| format!(" · {k}")).unwrap_or_default())}</b></p>
            <button class="act" data-testid="map-leave-out" on:click=leave
                title="Reported by camera-box. A camera with another role than the editing rig can leave the Map.">{format!("Leave {name} out of the Map")}</button>
            <span class="muted small" data-testid="map-leave-out-note">{move || note.get()}</span>
        </div>
    }
}

/// The video nodes left out of the Map (#182), each with the way back.
#[component]
fn LeftOut() -> impl IntoView {
    let m = expect_context::<MapCtl>();
    let note = RwSignal::new(String::new());
    let names = move || {
        m.video.with(|v| match v {
            Some(Ok(v)) => v.left_out.clone(),
            _ => Vec::new(),
        })
    };
    move || {
        let names = names();
        (!names.is_empty()).then(|| {
            view! {
                <p class="muted small" data-testid="map-left-out">
                    "Left out of the Map: "
                    {names.into_iter().map(|n| {
                        let node = n.clone();
                        let back = move |_| {
                            let node = node.clone();
                            spawn_local(async move {
                                match send_leave_out(&node, false).await {
                                    Ok(()) => {
                                        note.set(format!("{node} back on the Map"));
                                        load_links(m);
                                    }
                                    Err(e) => note.set(format!("Not put back: {e}")),
                                }
                            });
                        };
                        view! {
                            <span class="left-out" data-testid="map-left-out-node" data-node=n.clone()>
                                {n.clone()}" "
                                <button class="act small" data-testid="map-put-back" on:click=back>"Put back on the Map"</button>
                            </span>
                        }
                    }).collect_view()}
                    <span data-testid="map-left-out-note">{move || note.get()}</span>
                </p>
            }
        })
    }
}

async fn send_place_order(
    req: &dcontroller_api::PlaceOrder,
) -> Result<dcontroller_api::Places, String> {
    let res = gloo_net::http::Request::post("/api/place-order")
        .json(req)
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !res.ok() {
        let why = res.text().await.unwrap_or_default();
        return Err(format!(
            "not stored: server answered {} {why}",
            res.status()
        ));
    }
    res.json().await.map_err(|e| e.to_string())
}

/// A device's place on the Map (#122): named here, stored on the box and
/// logged with the changes. Devices of one place stand in one area.
#[component]
fn PlaceEdit(
    device: String,
    /// Names the device in the field's label: a video connection's detail
    /// holds one field for each of its two ends.
    #[prop(optional)]
    named: bool,
) -> impl IntoView {
    let m = expect_context::<MapCtl>();
    // The field's ids: one per device, so two fields can share a page.
    let slug: String = device
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let (input_id, list_id) = (format!("place-of-{slug}"), format!("places-for-{slug}"));
    let label = if named {
        format!("Place of {device} on the Map")
    } else {
        "Place on the Map".to_owned()
    };
    let dev = StoredValue::new(device);
    let text = Memo::new(move |_| {
        let d = dev.get_value();
        match m.place_draft.get() {
            Some((of, t)) if of == d => t,
            _ => m.places.with(|p| {
                p.as_ref()
                    .and_then(|p| p.places.iter().find(|x| x.device == d))
                    .map(|x| x.place.clone())
                    .unwrap_or_default()
            }),
        }
    });
    let save = move |_| {
        let req = dcontroller_api::Place {
            device: dev.get_value(),
            place: text.get_untracked().trim().to_owned(),
            before: None,
        };
        spawn_local(async move {
            match send_place(&req).await {
                Ok(p) => {
                    m.places.set(Some(p));
                    m.place_draft.set(None);
                    m.place_note.set(if req.place.is_empty() {
                        format!("{}: no place", req.device)
                    } else {
                        format!("{}: in {}", req.device, req.place)
                    });
                }
                Err(e) => m.place_note.set(e),
            }
        });
    };
    let names = move || {
        m.places.with(|p| {
            p.as_ref().map(|p| {
                p.names
                    .iter()
                    .map(|n| view! { <option value=n.clone()></option> })
                    .collect_view()
            })
        })
    };
    view! {
        <div class="place" data-testid="place-edit" data-device=dev.get_value()>
            <label for=input_id.clone()>{label}</label>
            <input id=input_id list=list_id.clone() data-testid="place-input" maxlength="40"
                placeholder="Stage, FOH 1 … (empty: none)"
                prop:value=move || text.get()
                on:input=move |ev| m.place_draft.set(Some((dev.get_value(), event_target_value(&ev))))/>
            <datalist id=list_id data-testid="place-names">{names}</datalist>
            <button class="act" data-testid="place-save" on:click=save>"Set place"</button>
            <span class="muted small" data-testid="place-note">{move || m.place_note.get()}</span>
        </div>
    }
}

/// The map's three views of the same network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapView {
    Schema,
    /// Every connection, the worst first.
    Links,
    /// Every device, by name or newest first.
    Devices,
}

impl MapView {
    /// The view [`map::tab_of`] names.
    pub fn of(tab: &str) -> MapView {
        match tab {
            "links" => MapView::Links,
            "devices" => MapView::Devices,
            _ => MapView::Schema,
        }
    }
}

/// Reads the connections' summaries.
pub fn load_links(m: MapCtl) {
    spawn_local(async move {
        let r = pages::get_json::<Links>("/api/links").await;
        let p = pages::get_json::<dcontroller_api::Places>("/api/places").await;
        let v = pages::get_json::<dcontroller_api::VideoReport>("/api/video").await;
        let s = read_services().await;
        // All four set in one go, each only when it changed: the schema is
        // drawn again once, not once per answer (its boxes are replaced on
        // every draw).
        if m.links.with_untracked(|old| old.as_ref() != Some(&r)) {
            m.links.set(Some(r));
        }
        if let Ok(p) = p
            && m.places.with_untracked(|old| old.as_ref() != Some(&p))
        {
            m.places.set(Some(p));
        }
        if m.video.with_untracked(|old| old.as_ref() != Some(&v)) {
            m.video.set(Some(v));
        }
        if m.services.with_untracked(|old| old.as_ref() != Some(&s)) {
            m.services.set(Some(s));
        }
    });
}

/// The rig services' state (#197), without the answers' ages: they move
/// on every read, the state does not.
async fn read_services() -> Result<Vec<dcontroller_api::service::Service>, String> {
    pages::get_json::<Vec<dcontroller_api::service::Service>>("/api/services")
        .await
        .map(|mut all| {
            for x in &mut all {
                x.age_s = None;
            }
            all
        })
}

/// Reads the shown video connection's history over `from`..`to`.
pub fn load_video(m: MapCtl, from: i64, to: i64) {
    let Some(id) = m.video_sel.get_untracked() else {
        return;
    };
    spawn_local(async move {
        let url = format!(
            "/api/video/{}?from={from}&to={to}",
            String::from(js_sys::encode_uri_component(&id))
        );
        let r = pages::get_json::<dcontroller_api::VideoHistory>(&url).await;
        if m.video_sel.get_untracked().as_deref() == Some(id.as_str()) {
            m.video_hist.set(Some(r));
        }
    });
}

/// What kind of connection a chip speaks of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Dante,
    Bridge,
    Video,
    /// A rig service's leg (#198): its own health, as its service reports
    /// it.
    Leg,
}

fn kind_of(sel: &map::Sel) -> Kind {
    match sel {
        map::Sel::Bridge { .. } => Kind::Bridge,
        map::Sel::Video { .. } => Kind::Video,
        map::Sel::Leg { .. } => Kind::Leg,
        _ => Kind::Dante,
    }
}

/// A state's chip; a Dante or video connection's in the window shown, a
/// bridge's in the last hour (its figures cover the hour).
fn chip(state: map::State, kind: Kind) -> (&'static str, String) {
    let span = expect_context::<MapCtl>().span.get_untracked();
    match (state, kind) {
        (map::State::Ok, Kind::Leg) => ("chip ok", "ok".to_owned()),
        (map::State::Warn, Kind::Leg) => ("chip warn", "warn".to_owned()),
        (map::State::Bad, Kind::Leg) => ("chip bad", "bad".to_owned()),
        (map::State::Bad, Kind::Dante) => (
            "chip bad",
            format!("late packets in the last {}", span.words()),
        ),
        (map::State::Bad, Kind::Video) => (
            "chip bad",
            format!("frames lost in the last {}", span.words()),
        ),
        (map::State::Bad, Kind::Bridge) => ("chip bad", "underruns in the last hour".to_owned()),
        (map::State::Warn, Kind::Video) => (
            "chip warn",
            format!("frames duplicated or skipped in the last {}", span.words()),
        ),
        // A Dante line or a bridge has no amber (#206).
        (map::State::Ok | map::State::Warn, Kind::Dante) => {
            ("chip ok", "no late packets".to_owned())
        }
        (map::State::Ok, Kind::Video) => ("chip ok", "no frames lost".to_owned()),
        (map::State::Ok | map::State::Warn, Kind::Bridge) => ("chip ok", "no underruns".to_owned()),
        (map::State::Unknown, Kind::Leg) => ("chip none", "unknown".to_owned()),
        (map::State::Unknown, _) => ("chip none", "not measured".to_owned()),
    }
}

/// A rig service's leg (#198) as the service last reported it.
fn leg_of(
    m: MapCtl,
    service: &str,
    id: &str,
) -> Option<(
    dcontroller_api::service::Service,
    dcontroller_api::service::Link,
)> {
    m.services.with(|s| {
        let s = s
            .as_ref()?
            .as_ref()
            .ok()?
            .iter()
            .find(|x| x.id.eq_ignore_ascii_case(service))?;
        let l = s.links().into_iter().find(|l| l.id == id)?;
        Some((s.clone(), l))
    })
}

/// A video connection's words: what it carries and who reports it.
fn video_of(m: MapCtl, id: &str) -> Option<dcontroller_api::VideoConn> {
    m.video.with(|v| {
        v.as_ref()
            .and_then(|r| r.as_ref().ok())
            .and_then(|v| v.connections.iter().find(|c| c.id == id).cloned())
    })
}

/// A connection's row: `name` for a Dante connection, the bridge's own
/// wording for its two ways.
fn row_of(g: &map::Graph, e: &map::Edge, name: String, links: Option<&Links>) -> Row {
    let sum = match &e.sel {
        map::Sel::Link { from, to } => map::summary_of(links, from, to).cloned(),
        _ => None,
    };
    let bridge = matches!(e.sel, map::Sel::Bridge { .. });
    Row {
        hash: e.sel.hash(),
        name: match e.sel {
            map::Sel::Bridge { to_dante: true, .. } => format!("{} → Dante", g.nodes[e.from].name),
            map::Sel::Bridge { .. } => format!("Dante → {}", g.nodes[e.to].name),
            _ => name,
        },
        label: e.label.clone(),
        // A rig service's leg (#206): no figure of its own; its hover (its
        // kind first) on the row, as on its line.
        title: if e.leg.is_some() {
            e.title.clone()
        } else {
            String::new()
        },
        lost: e.lost.clone(),
        chip: chip(e.state, kind_of(&e.sel)),
        sum,
        bridge,
    }
}

/// One connection of the chosen device, as its table shows it.
struct Row {
    hash: String,
    name: String,
    label: String,
    /// The row's hover: a leg's kind, values and problems; else none.
    title: String,
    lost: Option<String>,
    chip: (&'static str, String),
    sum: Option<dcontroller_api::LinkSummary>,
    /// A bridge's own way: no packet history, its underruns as the loss.
    bridge: bool,
}

/// The head of a table of connections: the window's figures name the
/// Map's one time choice (#200).
fn links_head(span: map::Span) -> impl IntoView {
    let w = span.label();
    view! {
        <thead><tr>
            <th>"Connection"</th><th>"Last hour"</th><th>"Latency"</th><th>"Typical"</th>
            <th data-testid="links-head-peak">{format!("Worst peak {w}")}</th>
            <th data-testid="links-head-late-s">{format!("Late seconds {w}")}</th>
            <th data-testid="links-head-late">{format!("Late packets {w}")}</th>
            <th>"State"</th>
        </tr></thead>
    }
}

fn row(r: Row, span: map::Span) -> impl IntoView {
    row_marked(r, false, span)
}

/// A connection's row; `on` marks the one that shows below. Its figures
/// are those of `span`, the Map's time choice (#200).
fn row_marked(r: Row, on: bool, span: map::Span) -> impl IntoView {
    let go = {
        let hash = r.hash.clone();
        move |_| {
            let _ = window().location().set_hash(&hash);
        }
    };
    let dash = || "–".to_owned();
    let late = |n: u64| {
        let class = if n == 0 { "num" } else { "num bad strong" };
        view! { <td class=class data-testid="late-packets">{map::num(n)}</td> }
    };
    // The seconds of the window with a late packet (#130: the Overview's
    // column, now here; the window since #200).
    let f = r.sum.as_ref().map(|s| span.figures(s));
    let late_s = f.map_or_else(dash, |f| map::num(f.late_s));
    let late_s_class = if f.is_some_and(|f| f.late_s > 0) {
        "num bad strong"
    } else {
        "num"
    };
    let (typical, worst, late_n) = match (&r.sum, f) {
        (Some(s), Some(f)) => (
            hist::ms(s.typical_us),
            hist::ms(f.peak_us),
            late(f.late).into_any(),
        ),
        // A video or bridge line: what it lost in the window.
        _ => (
            dash(),
            dash(),
            view! { <td class=if r.lost.is_some() { "num bad strong" } else { "num" } data-testid="late-packets">{r.lost.clone().unwrap_or_else(|| if r.bridge { "0".to_owned() } else { dash() })}</td> }.into_any(),
        ),
    };
    // A rig service's leg has no figure on its line (#206): a dash.
    let label = if r.label.is_empty() { dash() } else { r.label };
    view! {
        <tr class=if on { "click sel" } else { "click" } data-testid="map-dev-row" data-use="1" data-edge=r.hash.clone()
            title=(!r.title.is_empty()).then_some(r.title) on:click=go>
            <td><a class="strong" href=r.hash.clone() data-testid="map-dev-row-open">{r.name}</a></td>
            <td>{r.sum.as_ref().map(|s| pages::spark_of(&s.spark, "spark"))}</td>
            <td class="num">{label}</td>
            <td class="num">{typical}</td>
            <td class="num">{worst}</td>
            <td class=late_s_class data-testid="late-seconds">{late_s}</td>
            {late_n}
            <td><span class=r.chip.0>{r.chip.1}</span></td>
        </tr>
    }
}

/// One figure of the chosen connection.
fn tile(id: &'static str, key: String, value: String, sub: String, bad: bool) -> impl IntoView {
    view! {
        <div class=if bad { "fig bad" } else { "fig" } data-testid=id>
            <div class="k">{key}</div>
            <div class="v">{value}</div>
            <div class="s">{sub}</div>
        </div>
    }
}

#[component]
pub fn MapPage() -> impl IntoView {
    let ctl = expect_context::<Ctl>();
    let h = expect_context::<Hist>();
    let m = expect_context::<MapCtl>();
    let crate::Clk(clk) = expect_context::<crate::Clk>();
    // The whole rig: the health tiles and a chosen thing's detail.
    let all = Memo::new(move |_| match ctl.devices.get() {
        Some(Ok(d)) => {
            let mut g = m
                .links
                .with(|l| map::build(&d, l.as_ref().and_then(|r| r.as_ref().ok()), m.span.get()));
            // Each box's own dsync clock (#124), as the devices say it.
            clk.with(|c| {
                if let Some(Ok(c)) = c {
                    map::with_dsync(&mut g, c);
                }
            });
            // The video network on the same map (#124 phase 1).
            m.video.with(|v| {
                if let Some(Ok(v)) = v {
                    map::with_video(&mut g, v, m.span.get());
                }
            });
            // The rig services (#197), under their hosts' boxes.
            m.services.with(|s| {
                if let Some(Ok(s)) = s {
                    crate::services::with_services(&mut g, s, &d);
                }
            });
            // The places the owner gave the devices (#122).
            m.places.with(|p| {
                if let Some(p) = p {
                    g.places = p
                        .places
                        .iter()
                        .map(|x| (x.device.clone(), x.place.clone()))
                        .collect();
                }
            });
            g
        }
        _ => map::Graph::default(),
    });
    // What the schema and the Links table show: one layer (#124).
    let graph = Memo::new(move |_| all.with(|g| map::only(g, m.layer.get())));
    // A thing chosen that only another view has (a link, the back
    // button) switches the view to the first that has it; the switch's own
    // click lets go of it first, so this never undoes the click.
    Effect::new(move |_| {
        let Some(c) = m.chosen.get() else {
            return;
        };
        let now = m.layer.get_untracked();
        let other = all.with(|g| {
            if map::has(&map::only(g, now), &c) {
                return None;
            }
            map::Layer::ALL
                .into_iter()
                .find(|&l| l != now && map::has(&map::only(g, l), &c))
        });
        if let Some(other) = other {
            m.layer.set(other);
        }
    });
    // The connection that shows: the chosen one while the network has it,
    // else the worst.
    let shown = Memo::new(move |_| {
        let chosen = all.with(|g| m.chosen.get().filter(|c| map::has(g, c)));
        chosen.or_else(|| graph.with(|g| map::worst(g).map(|e| e.sel.clone())))
    });
    // A video connection's history comes from its own read (#124).
    Effect::new(move |_| {
        let id = match shown.get() {
            Some(map::Sel::Video { id }) => Some(id),
            _ => None,
        };
        if m.video_sel.get_untracked() != id {
            m.video_hist.set(None);
            m.video_sel.set(id);
        }
    });
    // Its history: the receiver's (a bridge's own), read by the app's
    // history poll.
    Effect::new(move |_| {
        let device = shown.get().and_then(|s| s.device().map(str::to_owned));
        let same = h.device.with_untracked(|d| match (d, &device) {
            (Some(a), Some(b)) => hist::same_name(a, b),
            (None, None) => true,
            _ => false,
        });
        if !same {
            h.zoom.set(None);
            h.data.set(None);
            h.bridge.set(None);
            h.device.set(device);
        }
    });
    // The box pointed at (#206): its lines' labels go first after the
    // trouble ones, so a hover draws the schema again (only the labels and
    // the focus change; the layout is kept).
    let hover = RwSignal::new(None::<String>);
    // The line pointed at, or its label (#206): the label lies in its own
    // layer over every line, so the two stand out together by the drawing.
    let hover_line = RwSignal::new(None::<String>);
    let placed = Memo::new(move |_| graph.with(map::layout));
    let drawing = move || {
        let show = map::Show {
            problems: m.problems.get(),
            find: m.find.get().trim().to_lowercase(),
            hover: hover.get(),
            line: hover_line.get(),
        };
        graph.with(|g| placed.with(|p| map::svg_with(g, p, shown.get().as_ref(), &show)))
    };
    let click = move |ev: leptos::ev::MouseEvent| {
        let Some(target) = ev
            .target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
        else {
            return;
        };
        if let Ok(Some(edge)) = target.closest("[data-edge]") {
            if let Some(hash) = edge.get_attribute("data-edge") {
                let _ = window().location().set_hash(&hash);
            }
        } else if let Ok(Some(node)) = target.closest("g.node.service")
            && let Some(id) = node.get_attribute("data-service")
        {
            // A rig service (#197): its panel; a second click lets go.
            let again =
                matches!(m.chosen.get_untracked(), Some(map::Sel::Service { id: x }) if x == id);
            let hash = if again {
                "#map".to_owned()
            } else {
                map::Sel::Service { id }.hash()
            };
            let _ = window().location().set_hash(&hash);
        } else if let Ok(Some(node)) = target.closest("g.node:not(.asio)")
            && let Some(name) = node.get_attribute("data-node")
        {
            // A second click on the chosen device lets the whole map back.
            let again =
                matches!(m.chosen.get_untracked(), Some(map::Sel::Device { name: n }) if n == name);
            let hash = if again {
                "#map".to_owned()
            } else {
                map::Sel::Device { name }.hash()
            };
            let _ = window().location().set_hash(&hash);
        } else if matches!(
            m.chosen.get_untracked(),
            Some(map::Sel::Device { .. } | map::Sel::Service { .. })
        ) {
            // A click beside the boxes and lines does the same.
            let _ = window().location().set_hash("#map");
        }
    };
    // Pointing at a box brings its connections forward, with their labels
    // (#206); pointing at a line or its label lights both. The box or line
    // is read off the element the pointer comes to: over (its target) or
    // out (where it goes), so a move inside one box or line, or a drawing
    // replaced under the pointer, changes nothing; leaving the map lets go
    // whatever the drawing did meanwhile. A mouse only: a tap must not draw
    // the map again under the finger before its click.
    let point = move |ev: &web_sys::PointerEvent, to: Option<web_sys::EventTarget>| {
        if ev.pointer_type() != "mouse" {
            return;
        }
        let to = to.and_then(|t| t.dyn_into::<web_sys::Element>().ok());
        let mark = |sel: &str, attr: &str| {
            to.as_ref()
                .and_then(|t| t.closest(sel).ok().flatten())
                .and_then(|n| n.get_attribute(attr))
        };
        let name = mark("svg.map g.node", "data-node");
        let line = mark("svg.map g.edge, svg.map g.lbl", "data-edge");
        if hover.with_untracked(|h| *h != name) {
            hover.set(name);
        }
        if hover_line.with_untracked(|l| *l != line) {
            hover_line.set(line);
        }
    };
    let status = move || match ctl.devices.get() {
        None => "Loading…".to_owned(),
        Some(Err(e)) => format!("Server not reachable: {e}"),
        Some(Ok(d)) => {
            let line = status_line(&d);
            let lines = graph.with(|g| g.edges.len());
            match lines {
                0 => format!("{line} · nothing is subscribed yet"),
                1 => format!("{line} · 1 connection"),
                n => format!("{line} · {n} connections"),
            }
        }
    };
    let chart_ref = NodeRef::<leptos::html::Div>::new();
    // A box or a place's name dragged on the schema (`drag.rs`): the place
    // and the position are stored, and the map is drawn by what came back.
    let map_ref = NodeRef::<leptos::html::Div>::new();
    let drag_wired = StoredValue::new(false);
    Effect::new(move |_| {
        let Some(el) = map_ref.get() else {
            return;
        };
        if drag_wired.get_value() {
            return;
        }
        drag_wired.set_value(true);
        let wrap: web_sys::Element = el.unchecked_into();
        crate::drag::install(wrap, move |d| {
            spawn_local(async move {
                let r = match d {
                    crate::drag::Dropped::Device {
                        device,
                        place,
                        before,
                    } => {
                        send_place(&dcontroller_api::Place {
                            device,
                            place,
                            before,
                        })
                        .await
                    }
                    crate::drag::Dropped::Place { place, before } => {
                        send_place_order(&dcontroller_api::PlaceOrder { place, before }).await
                    }
                };
                match r {
                    Ok(p) => {
                        m.places.set(Some(p));
                        m.place_draft.set(None);
                        m.place_note.set(String::new());
                    }
                    Err(e) => m.place_note.set(e),
                }
            });
        });
    });
    let wired = StoredValue::new(false);
    // The chosen connection's chart, on every new read and every choice.
    let has_chart = Memo::new(move |_| match shown.get() {
        Some(map::Sel::Link { from, .. }) => h.data.with(|d| {
            d.as_ref()
                .and_then(|r| r.as_ref().ok())
                .is_some_and(|x| !hist::only_source(x, &from).flows.is_empty())
        }),
        // A device: everything it receives, else its bridge's both ways.
        Some(map::Sel::Device { .. }) => {
            h.data.with(|d| {
                d.as_ref()
                    .and_then(|r| r.as_ref().ok())
                    .is_some_and(|x| !x.flows.is_empty())
            }) || h
                .bridge
                .with(|b| b.as_ref().is_some_and(|b| !b.points.is_empty()))
        }
        Some(map::Sel::Bridge { .. }) => h
            .bridge
            .with(|b| b.as_ref().is_some_and(|b| !b.points.is_empty())),
        Some(map::Sel::Video { .. }) => m
            .video_hist
            .with(|v| matches!(v, Some(Ok(v)) if !v.points.is_empty())),
        Some(map::Sel::Service { .. } | map::Sel::Leg { .. }) | None => false,
    });
    Effect::new(move |_| {
        let sel = shown.get();
        let (data, bridge) = (h.data.get(), h.bridge.get());
        let video = m.video_hist.get();
        let Some(el) = chart_ref.get() else {
            return;
        };
        if !wired.get_value() {
            wired.set_value(true);
            pages::wire_zoom(el.unchecked_ref(), h);
        }
        if !has_chart.get() {
            return;
        }
        match (sel, data, bridge) {
            (Some(map::Sel::Link { from, .. }), Some(Ok(hd)), _) => {
                pages::draw_chart(el.unchecked_ref(), &hist::link_chart_json(&hd, &from, 300));
            }
            (Some(map::Sel::Bridge { to_dante, .. }), _, Some(b)) => {
                pages::draw_chart(
                    el.unchecked_ref(),
                    &hist::bridge_dir_chart_json(&b, to_dante, 300),
                );
            }
            (Some(map::Sel::Device { .. }), Some(Ok(hd)), _) if !hd.flows.is_empty() => {
                pages::draw_chart(el.unchecked_ref(), &hist::chart_json(&hd, 300));
            }
            (Some(map::Sel::Device { .. }), _, Some(b)) => {
                pages::draw_chart(el.unchecked_ref(), &hist::bridge_chart_json(&b, 300));
            }
            (Some(map::Sel::Video { id }), _, _) => {
                if let Some(Ok(v)) = video {
                    let name = video_of(m, &id)
                        .map_or(id, |c| format!("{} → {}", map::video_from(&c), c.sink));
                    pages::draw_chart(el.unchecked_ref(), &hist::video_chart_json(&v, &name, 300));
                }
            }
            _ => {}
        }
    });
    let title = move || {
        shown.get().map(|s| match s {
            map::Sel::Link { from, to } => format!("{from} → {to}"),
            map::Sel::Device { name } => name,
            map::Sel::Video { id } => {
                video_of(m, &id).map_or(id, |c| format!("{} → {}", map::video_from(&c), c.sink))
            }
            map::Sel::Service { id } => {
                let name = m.services.with(|s| match s {
                    Some(Ok(all)) => all.iter().find(|x| x.id == id).map(|x| x.name()),
                    _ => None,
                });
                match name {
                    Some(n) if n != id => format!("{n} · {id}"),
                    _ => id,
                }
            }
            map::Sel::Leg { service, id } => match leg_of(m, &service, &id) {
                Some((s, l)) => format!("{} → {} · {}", s.name(), l.to, l.kind),
                None => format!("{service} → {id}"),
            },
            map::Sel::Bridge { device, to_dante } => {
                let name = all.with(|g| {
                    map::edge_of(
                        g,
                        &map::Sel::Bridge {
                            device: device.clone(),
                            to_dante,
                        },
                    )
                    .map(|e| g.nodes[if to_dante { e.from } else { e.to }].name.clone())
                    .unwrap_or_else(|| "ASIO".to_owned())
                });
                if to_dante {
                    format!("{name} → Dante")
                } else {
                    format!("Dante → {name}")
                }
            }
        })
    };
    let state = move || {
        let s = shown.get()?;
        let st = all.with(|g| map::edge_of(g, &s).map(|e| e.state))?;
        let (class, text) = chip(st, kind_of(&s));
        Some(view! { <span class=class data-testid="map-state">{text}</span> })
    };
    let what =
        move || {
            shown.get().map(|s| match s {
            map::Sel::Link { from, to } => {
                // Both sides numbered (#176): `1 · Mix L → 3 · Stage R`.
                let pairs: Vec<String> = ctl.devices.with(|d| match d {
                    Some(Ok(d)) => {
                        let ix = chan::Index::of(d);
                        d.devices
                        .iter()
                        .find(|x| hist::same_name(&x.name, &to))
                        .and_then(|x| x.channels.as_ref())
                        .map(|c| {
                            c.rx.iter()
                                .filter_map(|r| {
                                    let s = r.source.as_ref()?;
                                    hist::same_name(&s.device, &from).then(|| {
                                        format!(
                                            "{} → {}",
                                            ix.source_channel(s),
                                            chan::channel(r.channel, &r.label)
                                        )
                                    })
                                })
                                .collect()
                        })
                        .unwrap_or_default()
                    }
                    _ => Vec::new(),
                });
                let n = pairs.len();
                let list = if n > 6 {
                    format!("{} … {}", pairs[..3].join(", "), pairs[n - 1])
                } else {
                    pairs.join(", ")
                };
                format!("{n} channel{}: {list}", if n == 1 { "" } else { "s" })
            }
            map::Sel::Bridge { device, .. } => {
                format!(
                    "how long the bridge {device} holds a sample between its ASIO side and Dante"
                )
            }
            map::Sel::Video { id } => video_of(m, &id).map_or_else(
                || "a video connection its node no longer reports".to_owned(),
                |c| {
                    format!(
                        "video ({}) into {} · reported by {} ({})",
                        c.kind,
                        if c.sink_input.is_empty() { &c.sink } else { &c.sink_input },
                        c.node,
                        if c.direction == "out" { "its output" } else { "its input" }
                    )
                },
            ),
            map::Sel::Service { .. } | map::Sel::Leg { .. } => String::new(),
            map::Sel::Device { name } => all.with(|g| {
                map::node_of(g, &name).map_or_else(String::new, |n| {
                    let node = &g.nodes[n];
                    let clock = node
                        .badge
                        .as_ref()
                        .map_or_else(String::new, |(text, _)| format!(" · {text}"));
                    let dsync = node
                        .dsync
                        .as_ref()
                        .map_or_else(String::new, |(text, _)| format!(" · {text}"));
                    format!("{} · {}{clock}{dsync}", node.lines[0], node.lines[1])
                })
            }),
        })
        };
    let chosen_by = move || {
        let auto =
            shown.get().is_some() && !all.with(|g| m.chosen.get().is_some_and(|c| map::has(g, &c)));
        auto.then(|| view! { <span class="muted small" data-testid="map-auto" title="Click a line for another.">"worst now"</span> })
    };
    // The figures over the chosen range, then the last hour and day.
    let tiles = move || {
        let Some(sel) = shown.get() else {
            return ().into_any();
        };
        match sel {
            map::Sel::Device { .. } | map::Sel::Service { .. } | map::Sel::Leg { .. } => {
                ().into_any()
            }
            map::Sel::Video { id } => {
                let c = video_of(m, &id);
                let span = m.span.get();
                let last = c.as_ref().map_or_else(String::new, |c| {
                    format!(
                        "{} in the last {}",
                        map::num(map::video_window(c, span).0),
                        span.words()
                    )
                });
                match m.video_hist.get() {
                    None => view! { <p class="status" data-testid="map-wait">"Reading the video figures…"</p> }.into_any(),
                    Some(Err(e)) => view! { <p class="status error">{format!("Not readable: {e}")}</p> }.into_any(),
                    Some(Ok(v)) => {
                        let sum = |f: fn(&dcontroller_api::VideoPoint) -> u64| v.points.iter().map(f).sum::<u64>();
                        let (lost, dup, skip) = (sum(|p| p.lost), sum(|p| p.duplicated), sum(|p| p.skipped));
                        let most = v.points.iter().filter_map(|p| p.latency_ms).fold(None, |a: Option<f64>, x| Some(a.map_or(x, |a| a.max(x))));
                        let fmt = |x: Option<f64>| x.map_or_else(|| "–".to_owned(), |x| format!("{x:.1} ms"));
                        view! {
                            <div class="figs" data-testid="map-tiles">
                                {tile("map-video-latency", "Latency now".to_owned(), fmt(c.as_ref().and_then(|c| c.latency_ms)), format!("most in this range {}", fmt(most)), false)}
                                {tile("map-video-lost", "Frames lost".to_owned(), map::num(lost), format!("in this range · {last}"), lost > 0)}
                                {tile("map-video-dup", "Frames duplicated".to_owned(), map::num(dup), "in this range: a frame shown twice".to_owned(), dup > 0)}
                                {tile("map-video-skipped", "Frames skipped".to_owned(), map::num(skip), "in this range: dropped as late".to_owned(), skip > 0)}
                            </div>
                        }.into_any()
                    }
                }
            }
            map::Sel::Link { from, to } => {
                let sum = m.links.with(|l| {
                    map::summary_of(l.as_ref().and_then(|r| r.as_ref().ok()), &from, &to).cloned()
                });
                let span = m.span.get();
                let last = sum.as_ref().map_or_else(
                    || "not measured".to_owned(),
                    |s| format!("{} in the last {}", map::num(span.late(s)), span.words()),
                );
                match h.data.get() {
                    None => view! { <p class="status" data-testid="map-wait">"Reading the history…"</p> }.into_any(),
                    Some(Err(e)) => view! { <p class="status error">{format!("Not readable: {e}")}</p> }.into_any(),
                    Some(Ok(hd)) => {
                        let one = hist::only_source(&hd, &from);
                        let Some(s) = hist::by_source(&one).into_iter().next() else {
                            return view! {
                                <p class="status" data-testid="map-nothing">{format!("Nothing recorded for {from} → {to} in this range.")}</p>
                            }.into_any();
                        };
                        let lat = s.latencies.iter().map(|&l| hist::ms(l)).collect::<Vec<_>>().join(", ");
                        let over = s.peak_latency_us > 0 && s.peak_us > s.peak_latency_us;
                        let share = if s.peak_latency_us > 0 {
                            format!("{} % of the latency", u64::from(s.peak_us) * 100 / u64::from(s.peak_latency_us))
                        } else {
                            String::new()
                        };
                        view! {
                            <div class="figs" data-testid="map-tiles">
                                {tile("map-latency", format!("Latency (set on {to})"), if lat.is_empty() { "–".to_owned() } else { lat }, "a packet later than this is not played".to_owned(), false)}
                                {tile("map-typical", "Typical lateness".to_owned(), hist::typical_us(&s).map_or_else(|| "–".to_owned(), hist::ms), "most packets arrive this late".to_owned(), false)}
                                {tile("map-worst", "Worst peak".to_owned(), hist::ms(s.peak_us), if over { "over the latency".to_owned() } else { share }, over)}
                                {tile("map-late", "Late packets (not played)".to_owned(), map::num(s.late_total), format!("in this range · {last}"), s.late_total > 0)}
                            </div>
                        }.into_any()
                    }
                }
            }
            map::Sel::Bridge { to_dante, .. } => {
                match h.bridge.get().as_ref().and_then(|b| hist::bridge_dir(b, to_dante)) {
                    None => view! { <p class="status" data-testid="map-wait">"Reading the bridge's figures…"</p> }.into_any(),
                    Some(d) => {
                        let cause = match d.cause.as_str() {
                            "none" | "" => String::new(),
                            "driver" => " · latest cause: driver callback late".to_owned(),
                            other => format!(" · latest cause: {other}"),
                        };
                        view! {
                            <div class="figs" data-testid="map-tiles">
                                {tile("map-held", "Held in the bridge".to_owned(), hist::ms(d.now_us), if d.measured { "now, from one card to the other".to_owned() } else { "now, from its settings (the device gives no measured time)".to_owned() }, false)}
                                {tile("map-most", "Most in this range".to_owned(), hist::ms(d.most_us), String::new(), false)}
                                {tile("map-underruns", "Underruns in this range".to_owned(), map::num(d.underruns), format!("blocks played as silence{cause}"), d.underruns > 0)}
                            </div>
                        }.into_any()
                    }
                }
            }
        }
    };
    // Under the chart: the connection's flows and distribution (a bridge:
    // its parts), and where to go from here.
    let below = move || {
        let Some(sel) = shown.get() else {
            return ().into_any();
        };
        match sel {
            map::Sel::Link { from, to } => {
                let rows = h.data.with(|d| {
                    d.as_ref().and_then(|r| r.as_ref().ok()).map(|hd| {
                        let one = hist::only_source(hd, &from);
                        (hist::by_source(&one), hd.tier_s)
                    })
                });
                let table = rows.filter(|(g, _)| !g.is_empty()).map(|(groups, tier)| {
                    let body: Vec<AnyView> = groups
                        .iter()
                        .map(|s| pages::source_row(hist::LINK_COLOR.to_owned(), s, tier).into_any())
                        .collect();
                    view! {
                        <div class="table-wrap">
                        <table class="grid" data-testid="map-flows">
                            <thead><tr><th></th><th>"From"</th><th>"Late (not played)"</th><th>"Worst peak"</th><th>"Latency"</th><th>"Past latency"</th><th>"Distribution"</th></tr></thead>
                            <tbody>{body}</tbody>
                        </table>
                        </div>
                    }
                });
                let dev = |name: &str| {
                    map::Sel::Device {
                        name: name.to_owned(),
                    }
                    .hash()
                };
                // The receiver's other connections, each with its hour (#142,
                // as mockup v2): from one connection to the next without
                // going back to the schema.
                let others: Vec<Row> = all.with(|g| {
                    let Some(n) = map::node_of(g, &to) else {
                        return Vec::new();
                    };
                    let links = m.links.get();
                    let links = links.as_ref().and_then(|r| r.as_ref().ok());
                    let [ins, outs, inside] = map::edges_of(g, n);
                    ins.into_iter()
                        .map(|e| (e, format!("from {}", g.nodes[e.from].name)))
                        .chain(
                            outs.into_iter()
                                .map(|e| (e, format!("to {}", g.nodes[e.to].name))),
                        )
                        .chain(inside.into_iter().map(|e| (e, String::new())))
                        .filter(|(e, _)| !matches!(&e.sel, map::Sel::Link { from: f, to: t } if f.eq_ignore_ascii_case(&from) && t.eq_ignore_ascii_case(&to)))
                        .map(|(e, name)| row_of(g, e, name, links))
                        .collect()
                });
                let others = (!others.is_empty()).then(|| view! {
                    <h3 class="sub">{format!("Other connections of {to}")}</h3>
                    <div class="table-wrap">
                    <table class="grid links" data-testid="map-others">
                        {links_head(m.span.get())}
                        <tbody>{others.into_iter().map(|r| row(r, m.span.get())).collect_view()}</tbody>
                    </table>
                    </div>
                });
                let changes = format!("#changes/{}", map::encode(&to));
                view! {
                    {table}
                    <h3 class="sub">"Do something"</h3>
                    <p class="actions" data-testid="map-actions">
                        <a class="act" href=dev(&to) data-testid="map-act-latency">{format!("Change the latency of {to}")}</a>
                        <a class="act" href=dev(&to) data-testid="map-act-to">{format!("Device {to}")}</a>
                        <a class="act" href=dev(&from) data-testid="map-act-from">{format!("Device {from}")}</a>
                        <a class="act" href="#routing" data-testid="map-act-routing">"Open in Routing"</a>
                        <a class="act" href=changes data-testid="map-changes">{format!("Changes of {to}")}</a>
                    </p>
                    {others}
                }
                .into_any()
            }
            map::Sel::Video { id } => {
                let ends = video_of(m, &id).map(|c| (map::video_from(&c).to_owned(), c.sink));
                // A video node has no detail of its own: its place is set
                // here, from a connection it is an end of (#122).
                let fields = ends.clone().map(|(a, b)| {
                    view! {
                        <PlaceEdit device=a named=true/>
                        <PlaceEdit device=b named=true/>
                    }
                });
                view! {
                    <p class="actions" data-testid="map-actions">
                        {ends.map(|(a, b)| view! {
                            <a class="act" href=map::Sel::Device { name: a.clone() }.hash() data-testid="map-act-from">{format!("Device {a}")}</a>
                            <a class="act" href=map::Sel::Device { name: b.clone() }.hash() data-testid="map-act-to">{format!("Device {b}")}</a>
                        })}
                    </p>
                    {fields}
                }.into_any()
            }
            map::Sel::Service { id } => {
                view! { <crate::svcpanel::ServicePanel id=id leg=None/> }.into_any()
            }
            // A leg (#198): its service's panel, the leg marked.
            map::Sel::Leg { service, id } => {
                view! { <crate::svcpanel::ServicePanel id=service leg=Some(id)/> }.into_any()
            }
            map::Sel::Bridge { device, .. } => {
                // Its two ways now (#117), as the Devices page showed them.
                let lines = h
                    .bridge
                    .get()
                    .and_then(|b| b.points.last().cloned())
                    .map(pages::bridge_lines);
                let table = h
                    .bridge
                    .get()
                    .as_ref()
                    .and_then(hist::bridge_now)
                    .map(pages::bridge_table);
                view! {
                    {lines}
                    {table}
                    <p class="actions" data-testid="map-actions">
                        <a class="act" href=map::Sel::Device { name: device.clone() }.hash() data-testid="map-act-device">{format!("Device {device}")}</a>
                    </p>
                }.into_any()
            }
            map::Sel::Device { name } => {
                let dev = ctl.devices.with(|d| match d {
                    Some(Ok(d)) => d
                        .devices
                        .iter()
                        .find(|x| hist::same_name(&x.name, &name))
                        .cloned(),
                    _ => None,
                });
                // Not on the network: its last record, if this server listed
                // it before (#122).
                let absent = ctl.devices.with(|d| match d {
                    Some(Ok(d)) if dev.is_none() => d
                        .absent
                        .iter()
                        .find(|x| hist::same_name(&x.device.name, &name))
                        .cloned(),
                    _ => None,
                });
                // A video node (#182): its card, with the way off the Map.
                let video_box = all.with(|g| map::video_node_of(g, &name).is_some());
                if dev.is_none() && video_box {
                    return view! { <VideoNodeCard name=name.clone()/> }.into_any();
                }
                if dev.is_none() && all.with(|g| map::node_of(g, &name).is_none()) {
                    return ().into_any();
                }
                // Two or more devices answer under this name (#169).
                let twins = ctl.devices.with(|d| match d {
                    Some(Ok(d)) => crate::samename::of(d, &name).cloned(),
                    _ => None,
                });
                // Its connections: into it, out of it, inside it.
                let groups: Vec<(&'static str, &'static str, Vec<Row>)> = all.with(|g| {
                    let Some(n) = map::node_of(g, &name) else {
                        return Vec::new();
                    };
                    let [ins, outs, inside] = map::edges_of(g, n);
                    let links = m.links.get();
                    let links = links.as_ref().and_then(|r| r.as_ref().ok());
                    let rows = |edges: Vec<&map::Edge>,
                                other: fn(&map::Edge) -> usize,
                                word: &str|
                     -> Vec<Row> {
                        edges
                            .into_iter()
                            .map(|e| {
                                let name = format!("{word} {}", g.nodes[other(e)].name);
                                row_of(g, e, name, links)
                            })
                            .collect()
                    };
                    vec![
                        ("Receives", "map-dev-in", rows(ins, |e| e.from, "from")),
                        ("Sends", "map-dev-out", rows(outs, |e| e.to, "to")),
                        (
                            "Inside (its ASIO bridge)",
                            "map-dev-bridge",
                            rows(inside, |e| e.from, ""),
                        ),
                    ]
                });
                let none = groups.iter().all(|(_, _, r)| r.is_empty());
                let tables = groups
                    .into_iter()
                    .filter(|(_, _, r)| !r.is_empty())
                    .map(|(title, id, rows)| view! {
                        <h3 class="sub">{title}</h3>
                        <div class="table-wrap">
                        <table class="grid links" data-testid=id>
                            {links_head(m.span.get())}
                            <tbody>{rows.into_iter().map(|r| row(r, m.span.get())).collect_view()}</tbody>
                        </table>
                        </div>
                    })
                    .collect_view();
                view! {
                    {tables}
                    {none.then(|| view! { <p class="muted" data-testid="map-dev-none">"No connection."</p> })}
                    <h3 class="sub">"Device"</h3>
                    {twins.map(|s| view! {
                        <p class="alarm" data-testid="map-dev-same-name">
                            {format!("Same name: {}. This card may mix what each of them says.", crate::samename::one(&s))}
                            <span class="alarm-note">{crate::samename::BLIND}</span>
                        </p>
                    })}
                    <PlaceEdit device=name.clone()/>
                    {match (dev, absent) {
                        (Some(dev), _) => view! {
                            <div class="device map-device" data-testid="map-device-body"><DeviceBody dev=dev/></div>
                        }.into_any(),
                        (None, Some(a)) => view! { <AbsentDevice absent=a/> }.into_any(),
                        (None, None) => view! {
                            <p class="muted" data-testid="map-dev-absent">"Not on the network: never seen."</p>
                        }.into_any(),
                    }}
                }.into_any()
            }
        }
    };
    // The network's last hour at a glance (#122 step 3): the tiles the
    // overview has, with the connections in place of the receivers.
    let tiles_top = move || {
        let Some(Ok(d)) = ctl.devices.get() else {
            return ().into_any();
        };
        let clocks = expect_context::<Clk>().0.get();
        let [devices, subs, clock, network] =
            pages::device_tiles(&d, clocks.as_ref().and_then(|c| c.as_ref().ok()));
        // The worst Dante or video connection: a service's leg (#198) is
        // the Intercom view's, never the rig's tile.
        let (hl, worst) = all.with(|g| {
            (
                map::health(g),
                map::worst_connection(g).map(|e| e.sel.hash()),
            )
        });
        // A camera's own loss at its capture (#124): no connection's, so
        // named after the connections'.
        let capture = m.video.with(|v| match v {
            Some(Ok(v)) => map::capture_losses(v, m.span.get()),
            _ => Vec::new(),
        });
        // A video network that cannot be seen (its list or nodes silent).
        let video_trouble = m.video.with(|v| match v {
            Some(Ok(v)) => map::video_trouble(v),
            _ => None,
        });
        let (class, sub) = if let Some((name, n)) = hl.uncarried.first() {
            let more = match hl.uncarried.len() {
                1 => String::new(),
                k => format!(" and {} more", k - 1),
            };
            let ch = if *n == 1 { "channel" } else { "channels" };
            (
                "bad",
                format!("not carried: {name} ({n} {ch}, no live flow){more}"),
            )
        } else if let Some((name, n)) = hl.lost.first() {
            let more = match hl.lost.len() {
                1 => String::new(),
                k => format!(" and {} more", k - 1),
            };
            (
                "bad",
                format!("losing audio: {name} ({} late){more}", map::num(*n)),
            )
        } else if let Some((name, n)) = hl.lost_video.first() {
            let more = match hl.lost_video.len() {
                1 => String::new(),
                k => format!(" and {} more", k - 1),
            };
            (
                "bad",
                format!("losing video: {name} ({} frames lost){more}", map::num(*n)),
            )
        } else if let Some((name, n)) = capture.first() {
            let more = match capture.len() {
                1 => String::new(),
                k => format!(" and {} more", k - 1),
            };
            (
                "bad",
                format!(
                    "camera losing frames: {name} ({} lost at capture){more}",
                    map::num(*n)
                ),
            )
        } else if let Some(t) = &video_trouble {
            ("warn", t.clone())
        } else if hl.warn > 0 {
            (
                "warn",
                format!(
                    "no late packets in the last {} · {} video {} with frames duplicated or skipped",
                    m.span.get().words(),
                    hl.warn,
                    if hl.warn == 1 { "line" } else { "lines" }
                ),
            )
        } else if hl.measured == 0 {
            ("ok", "nothing measured yet".to_owned())
        } else {
            (
                "ok",
                format!("no late packets in the last {}", m.span.get().words()),
            )
        };
        let unmeasured = hl.links - hl.measured;
        let value = format!("{} / {}", hl.clean, hl.measured);
        let sub = if unmeasured > 0 {
            format!("{sub} · {unmeasured} not measured")
        } else {
            sub
        };
        let mdns = expect_context::<crate::MdnsNow>().0.with(|x| {
            x.as_ref().map(|x| {
                let (value, sub, class) = crate::mdns::tile(x);
                pages::tile(
                    "tile-mdns",
                    "mDNS",
                    value,
                    sub,
                    class,
                    "#network".to_owned(),
                )
            })
        });
        let bridges = (hl.bridges > 0).then(|| {
            pages::tile(
                "tile-bridges",
                format!("Bridge underruns · {}", m.span.get().label()),
                map::num(hl.underruns),
                match hl.bridges {
                    1 => "1 bridge".to_owned(),
                    n => format!("{n} bridges"),
                },
                if hl.underruns > 0 { "bad" } else { "ok" },
                "#map".to_owned(),
            )
        });
        view! {
            <section class="tiles" data-testid="map-tiles-top">
                {pages::tile("tile-connections", "Connections clean", value, sub, class, worst.unwrap_or_else(|| "#map".to_owned()))}
                {bridges}
                {devices}
                {subs}
                {clock}
                {network}
                {mdns}
            </section>
        }
        .into_any()
    };
    // Every connection, the worst first.
    let table = move || {
        let links = m.links.get();
        let links = links.as_ref().and_then(|r| r.as_ref().ok());
        let rows: Vec<Row> = graph.with(|g| {
            map::worst_first(g)
                .into_iter()
                .map(|e| {
                    let name = format!("{} → {}", g.nodes[e.from].name, g.nodes[e.to].name);
                    row_of(g, e, name, links)
                })
                .collect()
        });
        let on = shown.get().map(|s| s.hash());
        if rows.is_empty() {
            return view! { <p class="muted" data-testid="map-links-none">"No connection: nothing is subscribed yet."</p> }.into_any();
        }
        view! {
            <div class="table-wrap">
            <table class="grid links" data-testid="map-links">
                {links_head(m.span.get())}
                <tbody>{rows.into_iter().map(|r| { let sel = on.as_deref() == Some(r.hash.as_str()); row_marked(r, sel, m.span.get()) }).collect_view()}</tbody>
            </table>
            </div>
        }
        .into_any()
    };
    // Every device in one table (#122 step 4): the Devices page's list,
    // a row choosing the device like a click on its box.
    let NewestFirst(newest) = expect_context::<NewestFirst>();
    let devices = move || {
        let Some(Ok(d)) = ctl.devices.get() else {
            return ().into_any();
        };
        let start = pages::time_text(d.started_at as i64);
        let on = shown.get().map(|s| s.hash());
        let rows = devlist::order(&d, newest.get())
            .into_iter()
            .map(|dev| {
                let hash = map::Sel::Device { name: dev.name.clone() }.hash();
                let sel = on.as_deref() == Some(hash.as_str());
                let joined = match devlist::joined(&dev, &d) {
                    devlist::Joined::AtStart => format!("there at start ({start})"),
                    devlist::Joined::At(t) => format!("joined {}", pages::time_text(t as i64)),
                };
                // Its connections: how many, and the worst one's state.
                let (count, worst) = all.with(|g| {
                    map::node_of(g, &dev.name).map_or((0, None), |n| {
                        let all: Vec<&map::Edge> = map::edges_of(g, n).into_iter().flatten().collect();
                        let worst = all.iter().map(|e| (e.state, kind_of(&e.sel))).max();
                        (all.len(), worst)
                    })
                });
                let state = worst.map(|(st, kind)| {
                    let (class, text) = chip(st, kind);
                    view! { <span class=class>{text}</span> }
                });
                let what = [dev.manufacturer.clone(), dev.model.clone()].into_iter().flatten().collect::<Vec<_>>().join(" ");
                let counts = dev.channels.as_ref().map_or_else(|| "not read yet".to_owned(), |c| format!("{} TX · {} RX", c.tx.len(), c.rx.len()));
                let settings = settings_line(&dev.settings.clone().unwrap_or_default(), dev.info.as_ref()).unwrap_or_default();
                let clock = dev.clock.as_ref().map_or_else(String::new, |c| {
                    if c.grandmaster { "grandmaster".to_owned() } else { c.sync.clone() }
                });
                let go = {
                    let hash = hash.clone();
                    move |_| {
                        let _ = window().location().set_hash(&hash);
                    }
                };
                view! {
                    <tr class=if sel { "click sel" } else { "click" } data-testid="map-device-row" data-use="1" data-name=dev.name.clone() on:click=go>
                        <td><a class="strong" href=hash data-testid="map-device-row-open">{dev.name.clone()}</a></td>
                        <td class="muted">{what}</td>
                        <td>{counts}</td>
                        <td>{settings}</td>
                        <td>{clock}</td>
                        <td class="mono">{dev.address.clone()}</td>
                        <td class="muted">{joined}</td>
                        <td>{if count == 0 { "none".to_owned() } else { format!("{count} · ") }}{state}</td>
                    </tr>
                }
            })
            .collect_view();
        let seg = move |on: bool, label: &'static str, id: &'static str| {
            view! {
                <button data-testid=id class=move || if newest.get() == on { "seg on" } else { "seg" }
                    on:click=move |_| newest.set(on)>{label}</button>
            }
        };
        view! {
            <div class="bar">
                <div class="seg-group" data-testid="map-device-sort">
                    {seg(false, "By name", "map-sort-name")}
                    {seg(true, "Newest first", "map-sort-newest")}
                </div>
            </div>
            <div class="table-wrap">
            <table class="grid" data-testid="map-devices">
                <thead><tr><th>"Device"</th><th>"Model"</th><th>"Channels"</th><th>"Settings"</th><th>"Clock"</th><th>"Address"</th><th>"On the network"</th><th>"Connections"</th></tr></thead>
                <tbody>{rows}</tbody>
            </table>
            </div>
        }
        .into_any()
    };
    let tab = move |view: MapView, label: &'static str, id: &'static str| {
        view! {
            <button data-testid=id class=move || if m.view.get() == view { "seg on" } else { "seg" }
                on:click=move |_| m.view.set(view)>{label}</button>
        }
    };
    // A connection of the other network shown when the switch moves would
    // switch it back: the worst of the new one shows instead.
    let layer = move |l: map::Layer, label: &'static str, id: &'static str| {
        let pick = move |_| {
            let gone = m
                .chosen
                .get_untracked()
                .is_some_and(|c| all.with_untracked(|g| !map::has(&map::only(g, l), &c)));
            if gone {
                m.chosen.set(None);
                let _ = window().location().set_hash("#map");
            }
            m.layer.set(l);
        };
        view! {
            <button data-testid=id data-value=label aria-pressed=move || (m.layer.get() == l).to_string()
                class=move || if m.layer.get() == l { "seg on" } else { "seg" }
                on:click=pick>{label}</button>
        }
    };
    view! {
        {tiles_top}
        <div class="bar">
            <div class="seg-group" data-testid="map-view">
                {tab(MapView::Schema, "Schema", "map-view-schema")}
                {tab(MapView::Links, "Links", "map-view-links")}
                {tab(MapView::Devices, "Devices", "map-view-devices")}
            </div>
            // Audio or video (#124): one network at a time.
            <div class="seg-group" data-testid="map-layer" title="Which network the schema and the list show"
                style=move || if m.view.get() == MapView::Devices { "display:none" } else { "" }>
                {layer(map::Layer::Audio, "Audio", "map-layer-audio")}
                {layer(map::Layer::Video, "Video", "map-layer-video")}
                {layer(map::Layer::Intercom, "Intercom", "map-layer-intercom")}
            </div>
            // One time choice (#200): what the colours speak of and the
            // chart's range under the Map.
            <div class="seg-group" data-testid="map-span" title="The window the colours and the chart speak of">
                {map::Span::ALL.map(|s| view! {
                    <button data-testid="map-range" data-range=s.secs().to_string()
                        class=move || if m.span.get() == s && h.zoom.get().is_none() { "seg on" } else { "seg" }
                        on:click=move |_| { h.zoom.set(None); h.range.set(s.secs()); }>{s.label()}</button>
                }).collect_view()}
            </div>
            <span class="bar-group" style=move || if m.view.get() == MapView::Schema { "" } else { "display:none" }>
                <input class="find" type="search" data-testid="map-find" placeholder="find a device"
                    aria-label="Find a device on the map"
                    prop:value=move || m.find.get()
                    on:input=move |ev| m.find.set(event_target_value(&ev))/>
                <button data-testid="map-problems" title="Dim the connections with no problem"
                    aria-pressed=move || m.problems.get().to_string()
                    class=move || if m.problems.get() { "seg solo on" } else { "seg solo" }
                    on:click=move |_| m.problems.update(|p| *p = !*p)>"Problems only"</button>
            </span>
            <span class="status" data-testid="status">{status}</span>
        </div>
        // On the Video view, why it may be empty or short (#124).
        {move || (m.layer.get() == map::Layer::Video && m.view.get() != MapView::Devices)
            .then(|| m.video.with(|v| match v {
                Some(Ok(v)) => map::video_trouble(v),
                _ => None,
            }))
            .flatten()
            .map(|line| view! { <p class="trouble" data-testid="map-video-trouble">{line}</p> })}
        {move || (m.layer.get() == map::Layer::Video && m.view.get() != MapView::Devices)
            .then(|| view! { <LeftOut/> })}
        <section class="panel" data-testid="map-links-panel"
            style=move || if m.view.get() == MapView::Links { "" } else { "display:none" }>
            {move || (m.view.get() == MapView::Links).then(table)}
        </section>
        <section class="panel" data-testid="map-devices-panel"
            style=move || if m.view.get() == MapView::Devices { "" } else { "display:none" }>
            {move || (m.view.get() == MapView::Devices).then(devices)}
        </section>
        <section class="panel" data-testid="map-panel"
            style=move || if m.view.get() == MapView::Schema { "" } else { "display:none" }>
            <div class="map-wrap" data-testid="map" data-use="1" data-drag="1" node_ref=map_ref on:click=click
                on:pointerover=move |ev| point(&ev, ev.target())
                on:pointerout=move |ev| point(&ev, ev.related_target())
                on:pointerleave=move |ev| point(&ev, None)
                inner_html=drawing></div>
            {move || if m.layer.get() == map::Layer::Intercom {
                // A leg's colour is its own health as its service says it (#198).
                view! {
                    <div class="legend" data-testid="map-legend-intercom" title="Point at a line: its kind, values and problems. Click a line: its service's panel.">
                        <span title="The service says this leg is ok."><i class="ok"></i>"ok"</span>
                        <span title="The service warns about this leg."><i class="warn"></i>"warn"</span>
                        <span title="The service says this leg is bad."><i class="bad"></i>"bad"</span>
                        <span title="The service names no health for this leg."><i class="unknown"></i>"unknown"</span>
                    </div>
                }.into_any()
            } else {
                view! {
                    <div class="legend" title="Number on a line: the receiver's latency. Click a device: only its connections stay bright. Drag a device or a place's name to move it.">
                        <span title="No late packets in the window chosen on the right."><i class="ok"></i>"ok"</span>
                        {move || (m.layer.get() == map::Layer::Video).then(|| view! {
                            <span title="Frames duplicated or skipped: nothing lost yet."><i class="warn"></i>"duplicated or skipped"</span>
                        })}
                        <span title="Late packets (underruns for a bridge): audio lost."><i class="bad"></i>{move || match m.layer.get() {
                            map::Layer::Video => format!("frames lost in the last {}", m.span.get().words()),
                            _ => format!("lost in the last {}", m.span.get().words()),
                        }}</span>
                        <span><i class="unknown"></i>"not measured"</span>
                    </div>
                }.into_any()
            }}
        </section>
        <section class="panel" data-testid="map-detail"
            style=move || if shown.get().is_some() { "" } else { "display:none" }>
            <header class="panel-head">
                <b data-testid="map-title">{title}</b>
                {state}
                {chosen_by}
                <span class="grow"></span>
                <span class="panel-head" style=move || if has_chart.get() || !matches!(shown.get(), Some(map::Sel::Device { .. } | map::Sel::Service { .. })) { "margin:0" } else { "display:none" }>
                    <RangeHead prefix="map"/>
                </span>
            </header>
            <p class="muted small" data-testid="map-what">{what}</p>
            {tiles}
            <div class="chart" node_ref=chart_ref data-testid="map-chart"
                title="How late packets arrive (a bridge: how long it holds a sample). Red bars: audio lost. Drag to zoom in; double-click to zoom out."
                style=move || if has_chart.get() { "" } else { "display:none" }></div>
            {below}
        </section>
    }
}
