//! The parts the Map's connection detail is made of: the latency history
//! and its chart, the health tiles. The Map stays mounted while the device
//! list refreshes (it reads it inside), so the chart keeps its zoom and is
//! updated in place, never rebuilt by a poll.

use super::*;
use dcontroller_api::{Bridge, History};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    /// `charts.js`: draws or updates the latency chart in `el`.
    #[wasm_bindgen(js_namespace = dcChart, js_name = latency)]
    fn chart_latency(el: &JsValue, json: &str);
}

/// How often the latency page reads the history again while it shows a
/// live range (one that ends now and spans at most a day).
pub const HIST_POLL: Duration = Duration::from_secs(5);
/// How often the Map's connection summaries are read again.
pub const OVERVIEW_POLL: Duration = Duration::from_secs(10);

/// The chosen connection's history: its receiver (or bridge), the range,
/// a zoom into it, the last history read.
#[derive(Clone, Copy)]
pub struct Hist {
    pub device: RwSignal<Option<String>>,
    pub range: RwSignal<i64>,
    pub zoom: RwSignal<Option<(i64, i64)>>,
    pub data: RwSignal<Option<Result<History, String>>>,
    /// The chosen device's bridge figures over the same range (#108).
    pub bridge: RwSignal<Option<Bridge>>,
    pub reads: StoredValue<hist::HistReads>,
}

impl Hist {
    /// Whether the shown range ends now.
    pub fn live(&self) -> bool {
        // Every range offered ends now and is short enough (#200).
        self.zoom.get_untracked().is_none()
    }
}

fn now_s() -> i64 {
    (js_sys::Date::now() / 1000.0) as i64
}

/// A time in Slovak format and Slovak time, wherever the browser is.
pub fn time_text(unix: i64) -> String {
    let opts = js_sys::Object::new();
    js_sys::Reflect::set(
        &opts,
        &JsValue::from_str("timeZone"),
        &JsValue::from_str("Europe/Bratislava"),
    )
    .expect("set on a new object");
    String::from(
        js_sys::Date::new(&JsValue::from_f64(unix as f64 * 1000.0))
            .to_locale_string("sk-SK", &opts),
    )
}

pub(crate) async fn get_json<T: serde::de::DeserializeOwned>(url: &str) -> Result<T, String> {
    let res = gloo_net::http::Request::get(url)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !res.ok() {
        return Err(format!("server answered {}", res.status()));
    }
    res.json::<T>().await.map_err(|e| e.to_string())
}

/// Reads the chosen receiver's history for the chosen range or zoom; a
/// live poll (`poll`) waits while a read runs.
pub fn load_history(h: Hist, poll: bool) {
    if poll && h.reads.get_value().busy_at(js_sys::Date::now()) {
        return;
    }
    let Some(dev) = h.device.get_untracked() else {
        return;
    };
    let (from, to) = h
        .zoom
        .get_untracked()
        .unwrap_or_else(|| (now_s() - h.range.get_untracked(), now_s()));
    let url = format!(
        "/api/history/{}?from={from}&to={to}",
        String::from(js_sys::encode_uri_component(&dev))
    );
    let mut reads = h.reads.get_value();
    let n = if poll {
        reads.poll_at(js_sys::Date::now())
    } else {
        reads.start_at(js_sys::Date::now())
    };
    h.reads.set_value(reads);
    let burl = url.replacen("/api/history/", "/api/bridge/", 1);
    spawn_local(async move {
        let r = get_json::<History>(&url).await;
        let b = get_json::<Bridge>(&burl).await;
        // Only the newest read's answer shows (a range, zoom or device
        // chosen since makes this one stale).
        let mut reads = h.reads.get_value();
        let show = reads.done(n);
        h.reads.set_value(reads);
        if show {
            h.data.set(Some(r));
            h.bridge.set(b.ok());
        }
    });
}

/// A sparkline of an hour's typical seconds, per mille of the latency.
pub(crate) fn spark_of(values: &[Option<u32>], class: &'static str) -> AnyView {
    let path = hist::spark_path(values, 120.0, 28.0, 1000);
    // The latency line sits at 1000 per mille unless a peak passed it.
    let top = values
        .iter()
        .flatten()
        .copied()
        .max()
        .unwrap_or(0)
        .max(1000);
    let limit = 28.0 - 28.0 * 1000.0 / f64::from(top);
    view! {
        <svg class=class viewBox="0 0 120 28" preserveAspectRatio="none" aria-hidden="true">
            <line class="limit" x1="0" x2="120" y1=format!("{limit:.1}") y2=format!("{limit:.1}") />
            <path class="line" d=path />
        </svg>
    }
    .into_any()
}

/// One health tile: a title, a value (long names get a smaller type so
/// they are not cut), a line under it; a click goes to `href`.
/// A device's name as a link to its place on the Map (#123): on every
/// page a device is the same thing, one click from its connections.
pub(crate) fn dev_link(name: &str) -> impl IntoView + use<> {
    let device = crate::map::Sel::Device {
        name: name.to_owned(),
    };
    box_link(device, name)
}

/// [`dev_link`] to any box, `sel`: a machine, a rig service (#385).
pub(crate) fn box_link(sel: crate::map::Sel, name: &str) -> impl IntoView + use<> {
    let href = sel.hash();
    view! { <a class="devlink" href=href data-testid="dev-link" title="Show this device on the Map">{name.to_owned()}</a> }
}

/// Device names, each a link to the Map, with commas between.
pub(crate) fn dev_links(names: &[String]) -> impl IntoView + use<> {
    names
        .iter()
        .enumerate()
        .map(|(i, n)| view! { {(i > 0).then_some(", ")}{dev_link(n)} })
        .collect_view()
}

/// One trouble of the rig in the Map's strip as data (#345): what it is
/// about, what is wrong in whole words, where it is seen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Tile {
    pub id: &'static str,
    pub title: &'static str,
    pub words: String,
    /// `warn`, `bad`, or `idle`: said, no alarm.
    pub class: &'static str,
    pub href: String,
    /// More than the words say, when there is more.
    pub hover: String,
}

impl Tile {
    pub fn view(self) -> AnyView {
        view! {
            <a class=format!("tile {}", self.class) href=self.href data-testid=self.id title=self.hover>
                <span class="tile-title">{self.title}</span>
                <span class="tile-value">{self.words}</span>
            </a>
        }
        .into_any()
    }
}

/// Names for a trouble's words: each once, in order.
fn named(names: impl IntoIterator<Item = String>) -> String {
    let mut all: Vec<String> = Vec::new();
    for n in names {
        if !all.contains(&n) {
            all.push(n);
        }
    }
    all.join(", ")
}

/// The rig's own troubles that no box and no line of the Map says (#345),
/// from the device list and the clocks: the clock (each PC as `pc` names
/// it), links slow or down.
pub(crate) fn rig_troubles(
    d: &Devices,
    dsync: Option<&dcontroller_api::Clocks>,
    pc: &dyn Fn(&str) -> String,
) -> Vec<Tile> {
    let mut out = Vec::new();
    let mut say = |id, title, words, class, href: &str| {
        out.push(Tile {
            id,
            title,
            words,
            class,
            href: href.to_owned(),
            hover: String::new(),
        });
    };
    if let Some((words, class)) = clock::trouble(&clock::rows(d), dsync, pc) {
        say("tile-clock", "Clock", words, class, "#clock");
    }
    let slow = named(
        net::rows(d)
            .into_iter()
            .filter(|r| r.warn)
            .map(|r| r.device),
    );
    if !slow.is_empty() {
        let words = format!("link slow or down: {slow}");
        say("tile-network", "Network", words, "warn", "#network");
    }
    out
}

/// The latency history of one receiver: a chart per range with zoom, and
/// each flow's figures and distribution over it.
/// Draws or updates the chart in `el` (`charts.js`).
pub(crate) fn draw_chart(el: &JsValue, json: &str) {
    chart_latency(el, json);
}

/// A chart's drag-zoom and double-click, into a page's zoom (`zoom`: the
/// Map's `Hist.zoom`, the switch ports' `SwCtl.zoom`).
pub(crate) fn wire_zoom(target: &web_sys::EventTarget, zoom: RwSignal<Option<(i64, i64)>>) {
    let on_zoom = Closure::<dyn Fn(web_sys::CustomEvent)>::new(move |ev: web_sys::CustomEvent| {
        let d = ev.detail();
        let get = |k: &str| {
            js_sys::Reflect::get(&d, &JsValue::from_str(k))
                .ok()
                .and_then(|v| v.as_f64())
        };
        if let (Some(from), Some(to)) = (get("from"), get("to")) {
            zoom.set(Some((from as i64, to as i64)));
        }
    });
    let on_unzoom = Closure::<dyn Fn()>::new(move || zoom.set(None));
    let _ = target.add_event_listener_with_callback("dc-zoom", on_zoom.as_ref().unchecked_ref());
    let _ =
        target.add_event_listener_with_callback("dc-unzoom", on_unzoom.as_ref().unchecked_ref());
    on_zoom.forget();
    on_unzoom.forget();
}

/// The zoom's chip and the live mark of a chart; the test ids start with
/// `prefix`. The range itself is the Map's one time choice (#200).
#[component]
pub(crate) fn RangeHead(prefix: &'static str) -> impl IntoView {
    let h = expect_context::<Hist>();
    move || {
        let zoom = h.zoom.get().map(|(a, b)| {
            view! {
                <button class="chip info" data-testid=format!("{prefix}-unzoom") on:click=move |_| h.zoom.set(None)>
                    {format!("zoom {} – {} ✕", time_text(a), time_text(b))}
                </button>
            }
        });
        let live = h.zoom.get().is_none().then(
            || view! { <span class="live" data-testid=format!("{prefix}-live")>"live"</span> },
        );
        view! {
            {zoom}
            {live}
        }
    }
}

/// The bridge's two lines now (#117): each way, how long it holds a
/// sample, the ASIO side named by its driver.
pub(crate) fn bridge_lines(p: dcontroller_api::BridgePoint) -> impl IntoView {
    let [(a, a_us), (b, b_us)] = hist::bridge_lines(&p);
    let known = p.card_us().is_some();
    view! {
        <table class="grid bridge-lines" data-testid="bridge-lines" data-card=known.to_string()>
            <tbody>
                <tr data-testid="bridge-line-dante"><th>{a}</th><td class="num strong">{hist::ms(a_us)}</td></tr>
                <tr data-testid="bridge-line-asio"><th>{b}</th><td class="num strong">{hist::ms(b_us)}</td></tr>
            </tbody>
        </table>
    }
}

/// The bridge's figures now, and its underruns in the range (#108).
pub(crate) fn bridge_table(n: hist::BridgeNow) -> impl IntoView {
    let p = &n.last;
    let cause = |c: &str| match c {
        "none" => "–".to_owned(),
        "driver" => "driver callback late".to_owned(),
        "bridge" => "bridge".to_owned(),
        other => other.to_owned(),
    };
    let bins = p
        .late_bins
        .iter()
        .zip(["0.25", "0.5", "0.75", "1.0", "1.25", "1.5", "1.75", "2.0+"])
        .map(|(n, at)| format!("{at} ms: {n}"))
        .collect::<Vec<_>>()
        .join(" · ");
    let rows: Vec<(&'static str, &'static str, String, String)> = vec![
        (
            "bridge-to",
            "Dante → ASIO",
            hist::ms(p.dante_to_asio_us()),
            format!(
                "latency {} + target {} + converter {}",
                hist::ms(p.latency_us),
                hist::ms(p.to_asio_target_us),
                hist::ms(p.to_asio_converter_delay_us)
            ),
        ),
        (
            "bridge-from",
            "ASIO → Dante",
            hist::ms(p.asio_to_dante_us()),
            format!(
                "target {} + converter {}",
                hist::ms(p.from_asio_target_us),
                hist::ms(p.from_asio_converter_delay_us)
            ),
        ),
        (
            "bridge-to-under",
            "Underruns to ASIO",
            n.to_asio_underruns.to_string(),
            format!("latest cause: {}", cause(&p.to_asio_cause)),
        ),
        (
            "bridge-from-under",
            "Underruns to Dante",
            n.from_asio_underruns.to_string(),
            format!("latest cause: {}", cause(&p.from_asio_cause)),
        ),
        (
            "bridge-late",
            "Driver callbacks late",
            p.late_callbacks.to_string(),
            bins,
        ),
    ];
    view! {
        <div class="table-wrap">
        <table class="grid" data-testid="bridge-table">
            <tbody>
                {rows.into_iter().map(|(id, k, v, d)| view! {
                    <tr data-testid=id><th>{k}</th><td class="num">{v}</td><td class="muted">{d}</td></tr>
                }).collect_view()}
            </tbody>
        </table>
        </div>
    }
}

/// A source's row of the chart's range; `late` the state of its late
/// packets in it (`map::late_state`).
pub(crate) fn source_row(
    color: String,
    s: &hist::SourceHistory,
    tier_s: i64,
    late: crate::map::State,
) -> impl IntoView {
    let top = s.histogram.iter().copied().max().unwrap_or(0).max(1);
    // The bins are eighths of each flow's latency, then 1.5×, 2× and over:
    // the first eight are inside it.
    let n_ok = 8;
    let flows = if s.slots.len() == 1 {
        "1 flow".to_owned()
    } else {
        format!("{} flows", s.slots.len())
    };
    let peak = hist::ms(s.peak_us);
    let latency = if s.latencies.is_empty() {
        "–".to_owned()
    } else {
        s.latencies
            .iter()
            .map(|&l| hist::ms(l))
            .collect::<Vec<_>>()
            .join(", ")
    };
    view! {
        <tr data-testid="lat-source" data-name=s.source.clone()>
            <td><span class="dot" data-color=color.clone() style=format!("background:{color}")></span></td>
            <td><span class="strong">{s.source.clone()}</span><br/><span class="muted small">{flows}</span></td>
            <td class={if s.late_total > 0 { crate::mapdetail::num_class(late) } else { "num ok" }} data-testid="lat-source-late">{s.late_total}</td>
            <td class="num" data-testid="lat-source-peak">{peak}</td>
            <td class="num" data-testid="lat-source-latency">{latency}</td>
            <td class="num">{hist::over_text(s.over, tier_s)}</td>
            <td>
                <span class="hist" title="distribution of the peaks: eighths of the latency, then 1.5×, 2× and over">
                    {s.histogram.iter().enumerate().map(|(k, &c)| {
                        let pct = if c == 0 { 0.0 } else { (c as f64 / top as f64 * 100.0).max(6.0) };
                        let class = if k >= n_ok { "hb late" } else { "hb" };
                        view! { <span class=class style=format!("height:{pct:.0}%") title=c.to_string()></span> }
                    }).collect_view()}
                </span>
            </td>
        </tr>
    }
}

/// Reads of one page in turn (#224, the Changes page; #259, the Rig test
/// page): each read takes the next number, and its answer shows only when
/// it is newer than the one shown. A slow older answer never puts older
/// rows back, and answers that land while newer reads are out still show
/// (on a rig the device list, which starts a Changes read, changes on
/// every poll; a Rig test poll and the read after a start can cross).
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Turns {
    started: u64,
    shown: u64,
}

impl Turns {
    /// A new read's number.
    pub(crate) fn start(&mut self) -> u64 {
        self.started += 1;
        self.started
    }

    /// Whether the answer of read `mine` shows; it is then the one shown.
    pub(crate) fn take(&mut self, mine: u64) -> bool {
        let newer = mine > self.shown;
        if newer {
            self.shown = mine;
        }
        newer
    }
}

#[cfg(test)]
mod turns_tests {
    use super::Turns;

    #[test]
    fn an_answer_shows_only_when_it_is_newer_than_the_one_shown() {
        let mut t = Turns::default();
        let (one, two, three) = (t.start(), t.start(), t.start());
        assert!(one < two && two < three);
        // Answers that come while newer reads are out still show (a rig's
        // device list changes on every poll: no answer would ever show).
        assert!(t.take(one));
        // A slow older answer after a newer one is not shown.
        assert!(t.take(three));
        assert!(!t.take(two));
        assert!(!t.take(three));
        let four = t.start();
        assert!(t.take(four));
    }
}
