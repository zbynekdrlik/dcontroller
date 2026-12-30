//! The Map page (dcontroller #122): the schema of what is connected to
//! what, and under it the chart of the connection the user clicked (the
//! worst one until then). The schema is redrawn on any change; the panel
//! under it stays mounted, so its chart keeps its zoom.

use super::*;
use crate::mapdetail::{Row, links_head, row_marked, row_of, worst_chip};
use mcontrol_api::Links;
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
    pub video: RwSignal<Option<Result<mcontrol_api::VideoReport, String>>>,
    /// The video connection shown (its id) and its reads over the range.
    pub video_sel: RwSignal<Option<String>>,
    pub video_hist: RwSignal<Option<Result<mcontrol_api::VideoHistory, String>>>,
    /// The network the schema and the Links table show (#124).
    pub layer: RwSignal<map::Layer>,
    /// Only the connections in trouble stay bright (#122).
    pub problems: RwSignal<bool>,
    /// A device looked for by name (#122).
    pub find: RwSignal<String>,
    /// Where the owner put each device (#122), as `/api/places` gave it.
    pub places: RwSignal<Option<mcontrol_api::Places>>,
    /// A place being typed (device, text) and what the last save said:
    /// kept here, since the detail is drawn again on every change.
    pub place_draft: RwSignal<Option<(String, String)>>,
    pub place_note: RwSignal<String>,
    /// "N hidden" on (#255, #345): the devices hidden by their setting are
    /// drawn too and stand out.
    pub all: RwSignal<bool>,
    /// What the last change of a device's setting said (device, words):
    /// kept here, since the detail is drawn again on every change.
    pub show_note: RwSignal<Option<(String, String)>>,
    /// A machine's name being typed (#260: a part's name, or `machine:` and
    /// the machine's, with the text) and what the last change said, by the
    /// same key: kept here, since the detail is drawn again on every change.
    pub machine_draft: RwSignal<Option<(String, String)>>,
    pub machine_note: RwSignal<Option<(String, String)>>,
    /// The rig services (#197), as `/api/services` last gave them.
    pub services: RwSignal<Option<Result<Vec<mcontrol_api::service::Service>, String>>>,
    /// The venue's event set judged (#294), as `/api/readiness` last gave
    /// it, with the failed reads since: the strip's event tile.
    pub ready: RwSignal<crate::readiness::Now>,
    /// Whether the broadcast's sound fits its picture (#457), as
    /// `/api/lipsync` last gave it; kept while a read fails.
    pub lipsync: RwSignal<mcontrol_api::Lipsync>,
    /// The names and the pages of the rig's addresses (#345), as
    /// `/api/addresses` last gave them; kept while a read fails.
    pub addresses: RwSignal<mcontrol_api::Addresses>,
    /// The Dante devices that lose what they receive (#395).
    pub losing: RwSignal<Vec<crate::losing::Losing>>,
}

pub(crate) async fn send_place(req: &mcontrol_api::Place) -> Result<mcontrol_api::Places, String> {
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
    let req = mcontrol_api::LeaveOut {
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

async fn send_place_order(req: &mcontrol_api::PlaceOrder) -> Result<mcontrol_api::Places, String> {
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

/// The map's three views of the same network: the drawing (the Map), and
/// its two tables (the menu's "Map as tables", #221).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapView {
    Schema,
    /// Every connection, the worst first.
    Links,
    /// Every device, by name or newest first.
    Devices,
}

impl MapView {
    /// Its own address (#221: `#map` is the drawing, each table its own):
    /// where a choice let go of lands.
    pub fn hash(self) -> &'static str {
        match self {
            MapView::Schema => "#map",
            MapView::Links => "#map/links",
            MapView::Devices => "#map/devices",
        }
    }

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
    spawn_local(fetch_links(m));
}

/// [`load_links`], awaited: a caller that must show what the server
/// says now (#219: a switch's button) waits for it.
pub async fn fetch_links(m: MapCtl) {
    let r = pages::get_json::<Links>("/api/links").await;
    let p = pages::get_json::<mcontrol_api::Places>("/api/places").await;
    let v = pages::get_json::<mcontrol_api::VideoReport>("/api/video").await;
    let s = read_services().await;
    let e = pages::get_json::<mcontrol_api::Readiness>("/api/readiness").await;
    let lip = pages::get_json::<mcontrol_api::Lipsync>("/api/lipsync").await;
    let a = pages::get_json::<mcontrol_api::Addresses>("/api/addresses").await;
    let lost = pages::get_json::<mcontrol_api::losses::Losses>("/api/losses").await;
    // All of them set in one go, each only when it changed: the schema is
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
    let ready = m.ready.with_untracked(|old| old.after(e));
    if m.ready.with_untracked(|old| *old != ready) {
        m.ready.set(ready);
    }
    if let Ok(l) = lip
        && m.lipsync.with_untracked(|old| *old != l)
    {
        m.lipsync.set(l);
    }
    if let Ok(a) = a
        && m.addresses.with_untracked(|old| *old != a)
    {
        m.addresses.set(a);
    }
    if let Ok(l) = lost.map(|l| crate::losing::losing(&l))
        && m.losing.with_untracked(|old| *old != l)
    {
        m.losing.set(l);
    }
}

/// The rig services' state (#197), without the answers' ages: they move
/// on every read, the state does not.
async fn read_services() -> Result<Vec<mcontrol_api::service::Service>, String> {
    pages::get_json::<Vec<mcontrol_api::service::Service>>("/api/services")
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
        let r = pages::get_json::<mcontrol_api::VideoHistory>(&url).await;
        if m.video_sel.get_untracked().as_deref() == Some(id.as_str()) {
            m.video_hist.set(Some(r));
        }
    });
}

/// `g` with the rig's machines (#260): the parts at one address or joined
/// by the operator stand in one box. From the video nodes' hosts, the
/// services and the joins as the page last read them.
fn with_machines(m: MapCtl, g: &map::Graph, d: &mcontrol_api::Devices) -> map::Graph {
    m.video.with(|v| {
        m.services.with(|s| {
            m.places.with(|p| {
                map::machines::with_machines(
                    g,
                    d,
                    v.as_ref().and_then(|v| v.as_ref().ok()),
                    s.as_ref()
                        .and_then(|s| s.as_ref().ok())
                        .map_or(&[][..], Vec::as_slice),
                    p.as_ref().map_or(&[][..], |p| p.machines.as_slice()),
                )
            })
        })
    })
}

/// Stores a place as dropped or typed, with the machines of the whole rig
/// (`all`) in mind (#260). A machine that stands by a part's place is kept
/// in that place's order under the part's name, so a box put `before` it
/// lands before it; an empty place for a machine takes away every place it
/// stands by (its own and its parts'), or it would stay where it is.
pub(crate) async fn put_place(
    all: Memo<map::Graph>,
    req: mcontrol_api::Place,
) -> Result<mcontrol_api::Places, String> {
    // The page may be gone when a drop ends: then the names as they are.
    let names = if req.place.is_empty() {
        all.try_with_untracked(|g| map::placed_under(g, &req.device))
    } else {
        None
    }
    .unwrap_or_else(|| vec![req.device.clone()]);
    let before = req.before.map(|b| {
        all.try_with_untracked(|g| map::placed_as(g, &b))
            .unwrap_or(b)
    });
    let mut last = Err("no box named".to_owned());
    for device in names {
        last = Ok(send_place(&mcontrol_api::Place {
            device,
            place: req.place.clone(),
            before: before.clone(),
        })
        .await?);
    }
    last
}

/// A box or a place's name dropped on the schema (`drag.rs`): the place
/// and the position are stored, and the map is drawn by what came back.
async fn dropped(m: MapCtl, all: Memo<map::Graph>, d: crate::drag::Dropped) {
    let stored = match d {
        crate::drag::Dropped::Device {
            device,
            place,
            before,
        } => {
            let req = mcontrol_api::Place {
                device,
                place,
                before,
            };
            put_place(all, req).await
        }
        crate::drag::Dropped::Place { place, before } => {
            send_place_order(&mcontrol_api::PlaceOrder { place, before }).await
        }
    };
    match stored {
        Ok(p) => {
            m.places.set(Some(p));
            m.place_draft.set(None);
            m.place_note.set(String::new());
        }
        Err(e) => m.place_note.set(e),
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
            // What a device loses of what it receives (#395).
            m.losing.with(|l| crate::losing::with_losing(&mut g, &d, l));
            // The video network on the same map (#124 phase 1).
            m.video.with(|v| {
                if let Some(Ok(v)) = v {
                    map::with_video(&mut g, v, m.span.get());
                }
            });
            // Who a web page a service takes belongs to (#385).
            g.sites = m.addresses.with(map::address::sites);
            // The rig services (#197), under their hosts' boxes.
            // A camera's JPEG XS leg is its video line (#289).
            m.video.with(|v| {
                m.services.with(|s| {
                    if let Some(Ok(s)) = s {
                        let v = v.as_ref().and_then(|v| v.as_ref().ok());
                        crate::services::with_services(&mut g, s, &d, v);
                    }
                })
            });
            // A camera's tally light not on its cambox's USB (#265): from
            // the video nodes and the services, on the camera's box.
            m.video.with(|v| {
                m.services.with(|s| {
                    if let (Some(Ok(v)), Some(Ok(s))) = (v, s) {
                        crate::lamps::with_lamps(&mut g, &crate::lamps::troubles(v, s));
                    }
                });
            });
            // A camera that is off while no event is near (#454).
            let due = m.ready.with(|r| r.shown().is_none_or(|r| r.due));
            m.video.with(|v| {
                m.services.with(|s| {
                    if let (Some(Ok(v)), Some(Ok(s))) = (v, s) {
                        crate::cameraoff::at_rest(&mut g, v, s, due);
                    }
                });
            });
            // Each thing the event needs that is off or not doing its job
            // (#294), on its own box or line, before the machines so that
            // a PC's row says it too.
            m.ready.with(|r| {
                if let Some(r) = r.shown() {
                    crate::readiness::with_readiness(&mut g, r);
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
            m.places.with(|p| {
                if let Some(p) = p {
                    map::show::expected_off(&mut g, &p.shows);
                }
            });
            // The machines (#260), last, once every part is there.
            let mut g = with_machines(m, &g, &d);
            // Each box's address and page (#345), a machine's from its
            // parts'.
            m.addresses.with(|a| map::address::with(&mut g, &d, a));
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
    // What the drawing shows (#255, every view since #385): the boxes left
    // out by the owner's setting go, unless a chip draws them again. Only
    // the drawing: the tables, the strip and the panel keep the whole view.
    let drawn = Memo::new(move |_| {
        let all = m.all.get();
        graph.with(|g| {
            m.places.with(|p| {
                let shows = p.as_ref().map_or(&[][..], |p| p.shows.as_slice());
                map::show::apply(g, shows, all)
            })
        })
    });
    // The page's room for the Map (#345): its width, and what the window
    // has under the head and the toolbar. The drawing takes it at one
    // pixel a unit or more, never smaller.
    let map_ref = NodeRef::<leptos::html::Div>::new();
    let room = RwSignal::new((0.0, 0.0));
    let measure = move || {
        let wide = map_ref
            .try_get_untracked()
            .flatten()
            .map_or(0, |el| el.client_width());
        let high = window()
            .inner_height()
            .ok()
            .and_then(|h| h.as_f64())
            .unwrap_or(0.0);
        let now = (f64::from(wide), high - 150.0);
        // Not while the Map is not the view shown (no width).
        if wide > 0 && room.get_untracked() != now {
            room.set(now);
        }
    };
    Effect::new(move |_| {
        m.view.track();
        if map_ref.get().is_some() {
            request_animation_frame(measure);
        }
    });
    let resized = window_event_listener(leptos::ev::resize, move |_| measure());
    on_cleanup(move || resized.remove());
    let placed = Memo::new(move |_| {
        let (wide, high) = room.get();
        drawn.with(|d| map::fit(&d.graph, wide, high))
    });
    let drawing = move || {
        let show = map::Show {
            problems: m.problems.get(),
            find: m.find.get().trim().to_lowercase(),
            hover: hover.get(),
            line: hover_line.get(),
        };
        // Only what was chosen is drawn as chosen (#213): the worst line
        // the panel shows while nothing is chosen is not.
        drawn.with(|d| {
            let g = &d.graph;
            let chosen = m.chosen.get().filter(|c| map::has(g, c));
            placed.with(|p| map::svg_with(g, p, chosen.as_ref(), &show))
        })
    };
    // What an element of the drawing is: the box or line it is part of.
    let mark_at = |el: &web_sys::Element| {
        el.closest("svg.map g.node, svg.map [data-edge]")
            .ok()
            .flatten()
            .and_then(|el| {
                el.get_attribute("data-sel")
                    .or_else(|| el.get_attribute("data-edge"))
            })
            .and_then(|hash| map::Sel::from_hash(&hash))
    };
    let element = |t: Option<web_sys::EventTarget>| t?.dyn_into::<web_sys::Element>().ok();
    // A service's page opens in a tab of its own and chooses nothing.
    let on_page = |el: &web_sys::Element| el.closest("svg.map a").ok().flatten().is_some();
    // One click rule for every kind of box and line (#213): a click
    // chooses what it is on (a line, its label, a box of any kind); the
    // same thing again, or a click beside, lets go. The page never scrolls
    // for it.
    let choose = move |picked: Option<map::Sel>| {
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
    let click = move |ev: leptos::ev::MouseEvent| {
        if let Some(target) = element(ev.target()).filter(|t| !on_page(t)) {
            choose(mark_at(&target));
        }
    };
    // A read can replace the drawing while the button is down: the browser
    // makes no click of a press whose element is gone, so the release is it
    // (not of a drag, `drag.rs`, nor on a page's link).
    let pressed = StoredValue::new_local(None::<(web_sys::Element, Option<map::Sel>, [i32; 2])>);
    let press = move |ev: leptos::ev::PointerEvent| {
        let on = element(ev.target()).filter(|t| ev.button() == 0 && !on_page(t));
        pressed.set_value(on.map(|t| {
            let sel = mark_at(&t);
            (t, sel, [ev.client_x(), ev.client_y()])
        }));
    };
    let release = move |ev: leptos::ev::PointerEvent| {
        let Some((el, sel, [x, y])) = pressed.try_update_value(Option::take).flatten() else {
            return;
        };
        let moved = f64::from(ev.client_x() - x).hypot(f64::from(ev.client_y() - y));
        if !el.is_connected() && moved < crate::drag::STARTS_PX {
            choose(sel);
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
        // A machine's head is pointed at as the machine, by its choice's
        // address (#260: a row may carry the machine's name).
        let name = mark("svg.map g.node[data-machine]", "data-sel")
            .or_else(|| mark("svg.map g.node", "data-node"));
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
        // Only what keeps the Map empty (#345): discovery off or still
        // searching.
        Some(Ok(d)) if !d.enabled || d.devices.is_empty() => status_line(&d),
        Some(Ok(_)) => String::new(),
    };
    // A box or a place's name dragged on the schema (`drag.rs`): the place
    // and the position are stored, and the map is drawn by what came back.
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
        crate::drag::install(wrap, move |d| spawn_local(dropped(m, all, d)));
    });
    // What is wrong, in words (#345, `mapstrip.rs`): each view's troubles.
    let found = Memo::new(move |_| {
        m.video.with(|v| {
            let v = v.as_ref().and_then(|v| v.as_ref().ok());
            all.with(|g| crate::mapstrip::by_view(g, v))
        })
    });
    let more = RwSignal::new(false);
    let tiles_top = move || crate::mapstrip::strip(all, graph, found, more);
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
                // Its connections: how many, and the worst one's state. The
                // rig's connections, as its tile counts them: a service's leg
                // (#198) is its service's, not a Dante device's connection.
                let span = m.span.get_untracked();
                let late = |e: &map::Edge| match &e.sel {
                    map::Sel::Link { from, to } => m.links.with_untracked(|l| {
                        map::summary_of(l.as_ref().and_then(|r| r.as_ref().ok()), from, to).map_or(0, |s| span.late(s))
                    }),
                    _ => 0,
                };
                let (count, worst) = all.with(|g| {
                    map::node_of(g, &dev.name).map_or((0, None), |n| {
                        let all: Vec<&map::Edge> = map::edges_of(g, n).into_iter().flatten().filter(|e| e.leg.is_none()).collect();
                        (all.len(), worst_chip(&all, late, span))
                    })
                });
                let state = worst.map(|(class, text)| view! { <span class=class>{text}</span> });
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
                // The address of what shows (#221: `#map` is the drawing).
                let _ = window().location().set_hash(m.view.get_untracked().hash());
            }
            m.layer.set(l);
        };
        // Its troubles (#345): how many, in the worst one's colour.
        let count = move || {
            found.with(|f| {
                let p = f.iter().find(|x| x.0 == l).map(|x| x.1.as_slice())?;
                let worst = p.iter().map(|x| x.state).max()?;
                let class = format!("seg-count {}", worst.class());
                Some(view! { <span class=class data-testid="map-layer-count">{p.len()}</span> })
            })
        };
        view! {
            <button data-testid=id data-value=label aria-pressed=move || (m.layer.get() == l).to_string()
                class=move || if m.layer.get() == l { "seg on" } else { "seg" }
                on:click=pick>{label}{count}</button>
        }
    };
    view! {
        {tiles_top}
        <div class="bar">
            // The Map is the drawing (#221, mockup v2): its tables come from
            // the menu's "Map as tables", and only there do Links and
            // Devices switch between the two.
            {move || (m.view.get() != MapView::Schema).then(|| view! {
                <div class="seg-group" data-testid="map-view">
                    {tab(MapView::Links, "Links", "map-view-links")}
                    {tab(MapView::Devices, "Devices", "map-view-devices")}
                </div>
            })}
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
                // The boxes left out by their setting (#255).
                <crate::mapshow::HiddenButton drawn=drawn/>
            </span>
            <span class="status" data-testid="status">{status}</span>
        </div>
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
                on:pointerdown=press on:pointerup=release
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
                        <span title="At most one late packet a minute in the window chosen on the right. On the Video view: no frame damaged or lost."><i class="r0" title="To the right"></i><i class="l0" title="To the left"></i>"ok"</span>
                        <span title="Late packets: more than one a minute in the window. A channel that is not received, a source that left the network. On the Video view: more than one frame a minute duplicated or skipped, nothing lost; or a JPEG XS link its node judges warn in its newest 5 s."><i class="warn"></i>{move || match m.layer.get() {
                            map::Layer::Video => "duplicated or skipped".to_owned(),
                            _ => "over 1 late a minute".to_owned(),
                        }}</span>
                        <span title="Late packets: three a minute or more, or a bridge's underruns: audio lost. On the Video view: frames damaged or lost in the window, or a JPEG XS link its node judges bad in its newest 5 s."><i class="bad"></i>{move || match m.layer.get() {
                            map::Layer::Video => format!("frames damaged or lost in the last {}", m.span.get().words()),
                            _ => format!("3+ a minute in the last {}", m.span.get().words()),
                        }}</span>
                        <span><i class="unknown"></i>"not measured"</span>
                    </div>
                }.into_any()
            }}
        </section>
        <crate::mapdetail::MapDetail all=all graph=graph shown=shown/>
    }
}
