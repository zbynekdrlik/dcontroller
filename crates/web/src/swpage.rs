//! The Network page's switch ports (#215), as mockup v1 (owner, 9.12.2026):
//! a Switches tab (per switch a table of ports: port, speed, who is on it,
//! in and out now, typical, load with its peak, FCS, drops; a click opens
//! the port's chart under its row) and a Devices tab (a device by its MAC,
//! wherever it is plugged, and where it was). One range for both: 5 min to
//! 7 days.
//!
//! The state lives in [`SwCtl`] (a context), read and polled from the
//! App, so the part can be laid out again (its state changed) without
//! losing the chosen port or its chart's zoom; the rows are keyed, so a
//! poll updates their cells and leaves the open chart where it is.

use dcontroller_api::switch::{NetDevice, NetDevices, Port, PortHistory, Switch, Switches};
use leptos::prelude::*;
use leptos::task::spawn_local;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

use crate::pages;
use crate::switches as sw;

/// How often the switches, the devices and an open port's chart are read
/// again while the Network page shows.
pub const POLL: std::time::Duration = std::time::Duration::from_secs(10);

/// The page's tabs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Switches,
    Devices,
}

/// The switch ports' state: the tab, the range, the reads, the chosen port
/// or device and the chart's zoom.
#[derive(Clone, Copy)]
pub struct SwCtl {
    pub tab: RwSignal<Tab>,
    pub secs: RwSignal<i64>,
    pub data: RwSignal<Option<Result<Switches, String>>>,
    pub devices: RwSignal<Option<Result<NetDevices, String>>>,
    pub port: RwSignal<Option<(String, String)>>,
    pub device: RwSignal<Option<String>>,
    pub hist: RwSignal<Option<Result<PortHistory, String>>>,
    pub zoom: RwSignal<Option<(i64, i64)>>,
}

fn now_s() -> i64 {
    (js_sys::Date::now() / 1000.0) as i64
}

fn enc(s: &str) -> String {
    String::from(js_sys::encode_uri_component(s))
}

/// Sets `sig` to `new` only when it differs (each set redraws its views).
fn put<T: PartialEq + Send + Sync + 'static>(sig: RwSignal<Option<T>>, new: T) {
    let new = Some(new);
    if sig.with_untracked(|o| *o != new) {
        sig.set(new);
    }
}

fn load_switches(c: SwCtl) {
    let secs = c.secs.get_untracked();
    spawn_local(async move {
        let r = pages::get_json::<Switches>(&format!("/api/switches?secs={secs}")).await;
        if let Err(e) = &r {
            leptos::logging::log!("switches: {e}");
        }
        put(c.data, r);
    });
}

fn load_devices(c: SwCtl) {
    let secs = c.secs.get_untracked();
    spawn_local(async move {
        let r = pages::get_json::<NetDevices>(&format!("/api/switches/devices?secs={secs}")).await;
        if let Err(e) = &r {
            leptos::logging::log!("switch devices: {e}");
        }
        put(c.devices, r);
    });
}

fn load_port(c: SwCtl) {
    let Some((switch, port)) = c.port.get_untracked() else {
        return;
    };
    let (from, to) = c.zoom.get_untracked().unwrap_or_else(|| {
        let to = now_s();
        (to - c.secs.get_untracked(), to)
    });
    spawn_local(async move {
        let url = format!(
            "/api/switches/port?switch={}&port={}&from={from}&to={to}",
            enc(&switch),
            enc(&port)
        );
        let r = pages::get_json::<PortHistory>(&url).await;
        if let Err(e) = &r {
            leptos::logging::log!("switch port: {e}");
        }
        // A read for a port no longer chosen is dropped.
        if c.port.get_untracked() == Some((switch, port)) {
            put(c.hist, r);
        }
    });
}

/// Puts the context in place and reads while `shown` says the Network page
/// is open: at once on a change of the range, tab or port, then every
/// [`POLL`].
pub fn provide(shown: impl Fn() -> bool + Copy + Send + Sync + 'static) -> SwCtl {
    let c = SwCtl {
        tab: RwSignal::new(Tab::Switches),
        secs: RwSignal::new(3600),
        data: RwSignal::new(None),
        devices: RwSignal::new(None),
        port: RwSignal::new(None),
        device: RwSignal::new(None),
        hist: RwSignal::new(None),
        zoom: RwSignal::new(None),
    };
    provide_context(c);
    Effect::new(move |_| {
        c.secs.track();
        let tab = c.tab.get();
        if shown() {
            load_switches(c);
            if tab == Tab::Devices {
                load_devices(c);
            }
        }
    });
    Effect::new(move |_| {
        c.secs.track();
        c.zoom.track();
        let chosen = c.port.get();
        if chosen.is_none() {
            c.hist.set(None);
        } else if shown() {
            load_port(c);
        }
    });
    let _ = set_interval_with_handle(
        move || {
            if !shown() {
                return;
            }
            load_switches(c);
            if c.tab.get_untracked() == Tab::Devices {
                load_devices(c);
            }
            if c.zoom.get_untracked().is_none() {
                load_port(c);
            }
        },
        POLL,
    );
    c
}

/// The Switches part's state for the page's chips; `None` while the box
/// reads no switches (no `[switches]` in its config) or nothing came yet.
pub fn part_state(c: SwCtl) -> Memo<Option<&'static str>> {
    Memo::new(move |_| {
        c.data.with(|d| match d {
            Some(Ok(s)) if s.enabled => Some(sw::part_state(s)),
            _ => None,
        })
    })
}

/// The part: tabs, range, the line of figures, then the tab's tables.
#[component]
pub fn SwitchesPart() -> impl IntoView {
    let c = expect_context::<SwCtl>();
    let tabs = [
        (Tab::Switches, "Switches", "switches"),
        (Tab::Devices, "Devices", "devices"),
    ]
    .into_iter()
    .map(|(t, label, value)| {
        view! {
            <button role="tab" data-testid="sw-tab" data-value=value
                class=move || if c.tab.get() == t { "seg on" } else { "seg" }
                on:click=move |_| c.tab.set(t)>{label}</button>
        }
    })
    .collect_view();
    let ranges = sw::RANGES
        .iter()
        .map(|&(label, secs)| {
            view! {
                <button data-testid="sw-range" data-range=secs.to_string()
                    class=move || if c.secs.get() == secs { "seg on" } else { "seg" }
                    on:click=move |_| { c.zoom.set(None); c.secs.set(secs); }>{label}</button>
            }
        })
        .collect_view();
    let line = move || {
        c.data.with(|d| match d {
            None => "Reading the switches…".to_owned(),
            Some(Err(e)) => format!("Not read: {e}"),
            Some(Ok(s)) => match &s.error {
                Some(e) => format!("No switch found: {e}"),
                None => sw::summary(s),
            },
        })
    };
    let err = move || {
        c.data
            .with(|d| matches!(d, Some(Err(_))) || matches!(d, Some(Ok(s)) if s.error.is_some()))
    };
    view! {
        <div class="sw-bar">
            <div class="seg-group" role="tablist">{tabs}</div>
            <div class="seg-group">{ranges}</div>
            <span class=move || if err() { "status error" } else { "status" } data-testid="sw-summary">{line}</span>
        </div>
        {move || match c.tab.get() {
            Tab::Switches => view! { <SwitchList/> }.into_any(),
            Tab::Devices => view! { <DeviceList/> }.into_any(),
        }}
    }
}

/// Every switch, the ones in trouble first, each its own keyed card.
#[component]
fn SwitchList() -> impl IntoView {
    let c = expect_context::<SwCtl>();
    let ids = Memo::new(move |_| {
        c.data.with(|d| match d {
            Some(Ok(s)) => sw::order(s),
            _ => Vec::new(),
        })
    });
    view! {
        <For each=move || ids.get() key=|id: &String| id.clone()
            children=move |id: String| view! { <SwitchCard id=id/> } />
    }
}

/// One switch: its head (name, board, ports up, its chip) and its ports.
#[component]
fn SwitchCard(id: String) -> impl IntoView {
    let c = expect_context::<SwCtl>();
    let key = id.clone();
    let this = Memo::new(move |_| {
        c.data.with(|d| match d {
            Some(Ok(s)) => s.switches.iter().find(|x| x.identity == key).cloned(),
            _ => None,
        })
    });
    let names = Memo::new(move |_| {
        this.with(|s| {
            s.as_ref()
                .map(|s| {
                    sw::ports(s)
                        .into_iter()
                        .map(|p| p.name.clone())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
    });
    let head = move || {
        this.get().map(|s| {
            let (state, words) = sw::switch_state(&s);
            let up = s.ports.iter().filter(|p| p.up).count();
            let hover = match &s.error {
                Some(e) => format!("{} · {} · {e}", s.address, s.version),
                None => format!("{} · {} · {}", s.address, s.version, s.mac),
            };
            view! {
                <b data-testid="sw-name" title=hover>{s.identity.clone()}</b>
                <span class="muted">{s.board.clone()}</span>
                <span class="muted" data-testid="sw-up">{format!("{up} ports up")}</span>
                <span class=format!("chip {state}") data-testid="sw-state" data-state=state>{words}</span>
            }
        })
    };
    let switch = id.clone();
    let shows = Memo::new(move |_| this.with(|s| s.as_ref().is_some_and(|s| !s.ports.is_empty())));
    view! {
        <section class="sw-card" data-testid="sw-switch" data-switch=id.clone()>
            <div class="sw-head">{head}</div>
            <div class="sw-wrap" style=move || if shows.get() { "" } else { "display:none" }>
                <table class="sw-ports" data-testid="sw-ports">
                    <thead><tr>
                        <th>"Port"</th><th>"Speed"</th><th>"Connected"</th>
                        <th class="num">"In now"</th><th class="num">"Out now"</th>
                        <th class="num" title="The busier way's mean over the range">"Typical"</th>
                        <th title="Typical share of the link, the tick at the busiest 10 s">{move || format!("Load (peak {})", sw::range_word(c.secs.get()))}</th>
                        <th class="num" title="FCS errors in the range">"FCS"</th>
                        <th class="num" title="Frames dropped on the way out in the range">"Drops"</th>
                    </tr></thead>
                    <tbody>
                        <For each=move || names.get() key=|n: &String| n.clone()
                            children=move |port: String| view! { <PortRow this=this switch=switch.clone() port=port/> } />
                    </tbody>
                </table>
            </div>
        </section>
    }
}

/// One port's row, and its detail under it while it is chosen.
#[component]
fn PortRow(this: Memo<Option<Switch>>, switch: String, port: String) -> impl IntoView {
    let c = expect_context::<SwCtl>();
    let name = port.clone();
    let p = Memo::new(move |_| {
        this.with(|s| {
            s.as_ref()
                .and_then(|s| s.ports.iter().find(|x| x.name == name).cloned())
        })
    });
    let me = (switch.clone(), port.clone());
    let mine = me.clone();
    let chosen = Memo::new(move |_| c.port.with(|x| x.as_ref() == Some(&mine)));
    let toggle = move |_| {
        if chosen.get_untracked() {
            c.port.set(None);
        } else {
            c.zoom.set(None);
            c.hist.set(None);
            c.port.set(Some(me.clone()));
        }
    };
    let cells = move || p.get().map(|p| row_cells(&p));
    let class = move || {
        let p = p.get();
        let mut cl = String::from("sw-port");
        if p.as_ref().is_some_and(|p| !p.up) {
            cl.push_str(" down");
        }
        if chosen.get() {
            cl.push_str(" sel");
        }
        cl
    };
    let detail_switch = switch.clone();
    let detail_port = port.clone();
    view! {
        <tr class=class data-testid="sw-port" data-port=port.clone() data-use="sw-port" on:click=toggle>
            {cells}
        </tr>
        {move || chosen.get().then(|| view! {
            <tr class="sw-detail-row"><td colspan="9">
                <PortDetail switch=detail_switch.clone() port=detail_port.clone()/>
            </td></tr>
        })}
    }
}

/// A port's cells.
fn row_cells(p: &Port) -> AnyView {
    let (who, uplink) = sw::connected(p);
    let title = sw::connected_title(p);
    let now = |v: Option<u64>| {
        if p.up {
            v.map(sw::rate).unwrap_or_default()
        } else {
            String::new()
        }
    };
    let load = p.up.then(|| sw::load(p)).flatten().map(|(bar, tick)| {
        view! {
            <div class="sw-load" data-testid="sw-port-load">
                <div class="sw-track"><i style=format!("width:{bar:.1}%")></i><em style=format!("left:{tick:.1}%")></em></div>
                <span>{format!("{tick:.0} %")}</span>
            </div>
        }
    });
    let count = |n: u64, id: &'static str| {
        view! { <td class={if n > 0 { "num bad" } else { "num muted" }} data-testid=id>{n.to_string()}</td> }
    };
    view! {
        <td data-testid="sw-port-name" title=p.alias.clone()>{p.name.clone()}</td>
        <td class="mono" data-testid="sw-port-speed">{if p.up { sw::speed(p.speed_mbit) } else { "down".to_owned() }}</td>
        <td class=if uplink { "who uplink" } else { "who" } data-testid="sw-port-who" title=title>
            {if who.is_empty() { "–".to_owned() } else { who }}
        </td>
        <td class="num" data-testid="sw-port-in">{now(p.in_bps)}</td>
        <td class="num" data-testid="sw-port-out">{now(p.out_bps)}</td>
        <td class="num" data-testid="sw-port-typical">{if p.up { p.typical_bps.map(sw::rate).unwrap_or_default() } else { String::new() }}</td>
        <td>{load}</td>
        {count(p.fcs, "sw-port-fcs")}
        {count(p.drops, "sw-port-drops")}
    }
    .into_any()
}

#[wasm_bindgen]
extern "C" {
    /// `charts.js`: the chart in `el`, drawn or updated in place.
    #[wasm_bindgen(js_namespace = dcChart, js_name = latency)]
    fn chart_draw(el: &JsValue, json: &str);
}

/// A chosen port: its speed, peaks, FCS and drops, and its chart (in and
/// out, the link speed, red marks for FCS errors and drops).
#[component]
fn PortDetail(switch: String, port: String) -> impl IntoView {
    let c = expect_context::<SwCtl>();
    let chart_ref = NodeRef::<leptos::html::Div>::new();
    Effect::new(move |_| {
        let (Some(el), Some(Ok(h))) = (chart_ref.get(), c.hist.get()) else {
            return;
        };
        chart_draw(el.unchecked_ref(), &sw::chart_json(&h, 240));
    });
    // A drag on the chart zooms, a double click goes back to the range.
    Effect::new(move |prev: Option<bool>| {
        if prev == Some(true) {
            return true;
        }
        let Some(el) = chart_ref.get() else {
            return false;
        };
        let on_zoom =
            Closure::<dyn Fn(web_sys::CustomEvent)>::new(move |ev: web_sys::CustomEvent| {
                let d = ev.detail();
                let get = |k: &str| {
                    js_sys::Reflect::get(&d, &JsValue::from_str(k))
                        .ok()
                        .and_then(|v| v.as_f64())
                };
                if let (Some(from), Some(to)) = (get("from"), get("to")) {
                    c.zoom.set(Some((from as i64, to as i64)));
                }
            });
        let on_unzoom = Closure::<dyn Fn()>::new(move || c.zoom.set(None));
        let t: &web_sys::EventTarget = el.unchecked_ref();
        let _ = t.add_event_listener_with_callback("dc-zoom", on_zoom.as_ref().unchecked_ref());
        let _ = t.add_event_listener_with_callback("dc-unzoom", on_unzoom.as_ref().unchecked_ref());
        on_zoom.forget();
        on_unzoom.forget();
        true
    });
    let range = move || sw::range_word(c.secs.get());
    let tiles = move || {
        let h = c.hist.get();
        let h = h.as_ref().and_then(|r| r.as_ref().ok());
        let speed = h
            .and_then(|h| h.speed_mbit.iter().rev().flatten().next().copied())
            .map_or_else(|| "–".to_owned(), |s| format!("{}bit/s", sw::speed(s)));
        let peak = |v: Option<u64>| v.map_or_else(|| "–".to_owned(), sw::rate);
        let fcs: u64 = h.map_or(0, |h| h.fcs.iter().sum());
        let drops: u64 = h.map_or(0, |h| h.drops.iter().sum());
        let r = range();
        let tile = |id: &'static str, label: String, value: String, bad: bool| {
            view! {
                <div class="sw-tile" data-testid="sw-tile" data-tile=id>
                    <small>{label}</small><b class=if bad { "bad-text" } else { "" }>{value}</b>
                </div>
            }
        };
        view! {
            {tile("speed", "Speed".to_owned(), speed, false)}
            {tile("peak", format!("Peak ({r})"), peak(h.and_then(|h| h.peak_bps)), false)}
            {tile("peak-7d", "Peak (7 d)".to_owned(), peak(h.and_then(|h| h.peak_7d_bps)), false)}
            {tile("fcs", format!("FCS ({r})"), fcs.to_string(), fcs > 0)}
            {tile("drops", format!("Drops ({r})"), drops.to_string(), drops > 0)}
        }
    };
    let words = move || match c.hist.get() {
        None => "Reading…".to_owned(),
        Some(Err(e)) => format!("Not read: {e}"),
        Some(Ok(h)) if h.in_bps.iter().all(Option::is_none) => {
            "Nothing stored for it in this range.".to_owned()
        }
        Some(Ok(_)) => String::new(),
    };
    let zoomed = move || {
        c.zoom.get().map(|(a, b)| {
            view! {
                <button class="chip info" data-testid="sw-unzoom" on:click=move |_| c.zoom.set(None)>
                    {format!("zoom {} – {} ✕", pages::time_text(a), pages::time_text(b))}
                </button>
            }
        })
    };
    view! {
        <div class="sw-detail" data-testid="sw-detail" data-switch=switch.clone() data-port=port.clone()>
            <div class="sw-detail-head">
                <h3 data-testid="sw-detail-title">{format!("{switch} · {port}")}</h3>
                {zoomed}
            </div>
            <div class="sw-tiles">{tiles}</div>
            <p class="muted small" data-testid="sw-chart-words">{words}</p>
            <div class="chart" node_ref=chart_ref data-testid="sw-chart"
                title="Each point: the busiest 10 s of its time; drag to zoom, double click to go back"></div>
        </div>
    }
}

/// The day and clock of `unix` in Slovak time: ("8.12.", "09:00").
fn day_clock(unix: i64) -> (String, String) {
    let d = js_sys::Date::new(&JsValue::from_f64(unix as f64 * 1000.0));
    let opts = |pairs: &[(&str, &str)]| {
        let o = js_sys::Object::new();
        for (k, v) in pairs {
            let _ = js_sys::Reflect::set(&o, &JsValue::from_str(k), &JsValue::from_str(v));
        }
        o
    };
    let zone = ("timeZone", "Europe/Bratislava");
    let day = String::from(d.to_locale_date_string(
        "sk-SK",
        &opts(&[zone, ("day", "numeric"), ("month", "numeric")]),
    ))
    .replace(' ', "");
    let clock = String::from(d.to_locale_time_string_with_options(
        "sk-SK",
        &opts(&[
            zone,
            ("hour", "2-digit"),
            ("minute", "2-digit"),
            ("hourCycle", "h23"),
        ]),
    ));
    (day, clock)
}

/// Every device plugged in within the range: where it is now, its peak,
/// its share of its link and its FCS errors; a click lists where it was.
#[component]
fn DeviceList() -> impl IntoView {
    let c = expect_context::<SwCtl>();
    move || {
        let r = sw::range_word(c.secs.get());
        let Some(read) = c.devices.get() else {
            return view! { <p class="status" data-testid="sw-devices-words">"Reading the devices…"</p> }.into_any();
        };
        let list = match read {
            Ok(l) => l.devices,
            Err(e) => {
                return view! { <p class="status error" data-testid="sw-devices-words">{format!("Not read: {e}")}</p> }
                    .into_any();
            }
        };
        let open = c.device.get();
        let rows = list
            .into_iter()
            .map(|d| device_rows(c, &d, open.as_deref() == Some(d.mac.as_str())))
            .collect_view();
        view! {
            <div class="sw-card">
                <div class="sw-wrap"><table class="sw-ports" data-testid="sw-devices">
                    <thead><tr>
                        <th>"Device"</th><th>"Now on"</th><th>"Speed"</th>
                        <th class="num" title="Its ports' busier way, busiest 10 s, while it was on them">{format!("Peak {r}")}</th>
                        <th title="That peak against its port's speed then">"Of its link"</th>
                        <th class="num" title="FCS errors on its ports while it was on them">{format!("FCS {r}")}</th>
                    </tr></thead>
                    <tbody>{rows}</tbody>
                </table></div>
            </div>
        }
        .into_any()
    }
}

/// A device's row, and where it was plugged when it is open.
fn device_rows(c: SwCtl, d: &NetDevice, open: bool) -> AnyView {
    let mac = d.mac.clone();
    let toggle = move |_| {
        if c.device.get_untracked().as_deref() == Some(mac.as_str()) {
            c.device.set(None);
        } else {
            c.device.set(Some(mac.clone()));
        }
    };
    let now = d.now.as_ref();
    let share = sw::device_share(d).map(|s| {
        view! {
            <div class="sw-load"><div class="sw-track"><i style=format!("width:{s:.1}%")></i></div>
                <span>{format!("{s:.0} %")}</span></div>
        }
    });
    let hover = [Some(d.mac.clone()), d.ip.clone(), d.vendor.clone()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
    let detail = open.then(|| {
        let rows = d
            .stints
            .iter()
            .map(|s| {
                let (fd, fc) = day_clock(s.from);
                let (ld, lc) = day_clock(s.last);
                let when = sw::stint_when((&fd, &fc), (&ld, &lc), s.now);
                view! {
                    <tr data-testid="sw-stint" data-now=s.now.to_string()>
                        <td>{when}</td>
                        <td data-testid="sw-stint-at">{format!("{} · {}", s.switch, s.port)}</td>
                        <td class="mono">{s.speed_mbit.map(sw::speed).unwrap_or_else(|| "–".to_owned())}</td>
                        <td class="num">{s.peak_bps.map(sw::rate).unwrap_or_else(|| "–".to_owned())}</td>
                        <td class={if s.fcs > 0 { "num bad" } else { "num muted" }}>{s.fcs.to_string()}</td>
                    </tr>
                }
            })
            .collect_view();
        view! {
            <tr class="sw-detail-row"><td colspan="6">
                <div class="sw-detail" data-testid="sw-device-detail">
                    <h3>{d.name.clone()}</h3>
                    <table class="sw-ports sw-stints">
                        <thead><tr><th>"When"</th><th>"Plugged into"</th><th>"Speed"</th><th class="num">"Peak"</th><th class="num">"FCS"</th></tr></thead>
                        <tbody>{rows}</tbody>
                    </table>
                </div>
            </td></tr>
        }
    });
    view! {
        <tr class=if open { "sw-port sel" } else { "sw-port" } data-testid="sw-device" data-mac=d.mac.clone()
            data-use="sw-device" on:click=toggle>
            <td class="who" data-testid="sw-device-name" title=hover>{d.name.clone()}</td>
            <td data-testid="sw-device-now">{now.map_or_else(|| "–".to_owned(), |p| format!("{} · {}", p.switch, p.port))}</td>
            <td class="mono">{now.map_or_else(|| "–".to_owned(), |p| sw::speed(p.speed_mbit))}</td>
            <td class="num" data-testid="sw-device-peak">{d.peak_bps.map(sw::rate).unwrap_or_else(|| "–".to_owned())}</td>
            <td>{share}</td>
            <td class={if d.fcs > 0 { "num bad" } else { "num muted" }} data-testid="sw-device-fcs">{d.fcs.to_string()}</td>
        </tr>
        {detail}
    }
    .into_any()
}
