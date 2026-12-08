//! The Map page (dcontroller #122): the schema of what is connected to
//! what, and under it the chart of the connection the user clicked (the
//! worst one until then). The schema is redrawn on any change; the panel
//! under it stays mounted, so its chart keeps its zoom.

use super::*;
use crate::mapdetail::{Row, chip, kind_of, links_head, row_marked, row_of};
use dcontroller_api::Links;
use pages::Hist;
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

pub(crate) async fn send_place(
    req: &dcontroller_api::Place,
) -> Result<dcontroller_api::Places, String> {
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

/// Leaves a video node out of the Map, or puts it back (#182).
pub(crate) async fn send_leave_out(node: &str, out: bool) -> Result<(), String> {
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
        // Only what was chosen is drawn as chosen (#213): the worst line
        // the panel shows while nothing is chosen is not.
        graph.with(|g| {
            let chosen = m.chosen.get().filter(|c| map::has(g, c));
            placed.with(|p| map::svg_with(g, p, chosen.as_ref(), &show))
        })
    };
    // One click rule for every kind of box and line (#213): a click
    // chooses what it is on (a line, its label, a box of any kind); the
    // same thing again, or a click beside, lets go. The page never scrolls
    // for it.
    let click = move |ev: leptos::ev::MouseEvent| {
        let Some(target) = ev
            .target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
        else {
            return;
        };
        let picked = target
            .closest("svg.map g.node, svg.map [data-edge]")
            .ok()
            .flatten()
            .and_then(|el| {
                el.get_attribute("data-sel")
                    .or_else(|| el.get_attribute("data-edge"))
            })
            .and_then(|hash| map::Sel::from_hash(&hash));
        let now = m.chosen.get_untracked();
        let hash = match picked {
            Some(p) if now.as_ref().is_some_and(|c| c.same(&p)) => "#map".to_owned(),
            Some(p) => p.hash(),
            None => "#map".to_owned(),
        };
        if window().location().hash().unwrap_or_default() != hash {
            let _ = window().location().set_hash(&hash);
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
                    <div class="legend" data-testid="map-legend-intercom" title="Point at a line: its kind, values and problems. Click a line or a box: its panel.">
                        <span title="The service says this leg is ok."><i class="ok"></i>"ok"</span>
                        <span title="The service warns about this leg."><i class="warn"></i>"warn"</span>
                        <span title="The service says this leg is bad."><i class="bad"></i>"bad"</span>
                        <span title="The service names no health for this leg."><i class="unknown"></i>"unknown"</span>
                    </div>
                }.into_any()
            } else {
                view! {
                    <div class="legend" title="Number on a line: its latency, none when not known. Click a box: only its connections stay bright. Drag a box or a place's name to move it.">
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
        <crate::mapdetail::MapDetail all=all graph=graph shown=shown/>
    }
}
