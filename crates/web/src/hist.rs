//! The latency history's numbers for the page: the ranges offered, each
//! flow's colour and label, the chart's data for `charts.js`, the overview
//! sparklines and a receiver's health. Pure, so it is tested on the host.

use mcontrol_api::{Bridge, BridgePoint, FlowHistory, History};
use serde::Serialize;

/// The ranges offered: label and seconds. Up to 6 hours (owner, #200):
/// the rig changes too often for older faults to say anything. The store
/// keeps its year; only the choice is shorter.
pub const RANGES: [(&str, i64); 4] = [
    ("5 min", 300),
    ("1 h", 3600),
    ("3 h", 3 * 3600),
    ("6 h", 6 * 3600),
];

/// The page's history reads: numbered, so an answer that comes after a
/// newer read (a slow 1 y read after a 5 min click) is dropped, and busy
/// while the newest runs, so a live poll never supersedes a slow read.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct HistReads {
    last: u64,
    /// The newest read a choice started (a range, a zoom, a device): an
    /// answer older than it is stale; live polls of the same range are not.
    chosen: u64,
    /// When the newest read started (ms), while it runs.
    running: Option<f64>,
}

/// How long a read holds the live poll before it is taken as lost, ms.
pub const READ_HOLD_MS: f64 = 30_000.0;

impl HistReads {
    /// A new read a choice started, at `now_ms`: its number.
    pub fn start_at(&mut self, now_ms: f64) -> u64 {
        let n = self.poll_at(now_ms);
        self.chosen = n;
        n
    }

    /// A new live poll of the same range, at `now_ms`: its number.
    pub fn poll_at(&mut self, now_ms: f64) -> u64 {
        self.last += 1;
        self.running = Some(now_ms);
        self.last
    }

    /// A new read's number, at time zero (tests).
    #[cfg(test)]
    pub fn start(&mut self) -> u64 {
        self.start_at(0.0)
    }

    /// Whether the newest read is still running, however long (tests).
    #[cfg(test)]
    pub fn busy(&self) -> bool {
        self.running.is_some()
    }

    /// Read `n` answered: whether it may show (no choice was made since).
    pub fn done(&mut self, n: u64) -> bool {
        if n == self.last {
            self.running = None;
        }
        n >= self.chosen
    }

    /// Whether the newest read still runs at `now_ms` and is not taken as
    /// lost (a read that never answers stops holding the live poll).
    pub fn busy_at(&self, now_ms: f64) -> bool {
        self.running.is_some_and(|t| now_ms - t < READ_HOLD_MS)
    }
}

/// Dante device names compare case aside.
pub fn same_name(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// The range the Map opens with: the last 5 minutes, so it shows what is
/// wrong now, not a fault that ended within the hour (#235).
pub const DEFAULT_RANGE: i64 = 300;

/// What a flow comes from: its source devices, or `?` when not known.
fn source_of(f: &FlowHistory) -> String {
    if f.sources.is_empty() {
        "?".to_owned()
    } else {
        f.sources.join(", ")
    }
}

/// A receiver's flows from one source device, read as one: device to
/// device. The late packets are the damage (packets that came after their
/// flow's latency and were not played); the peak against each flow's own
/// latency is only the margin.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SourceHistory {
    pub source: String,
    pub slots: Vec<u16>,
    pub channels: Vec<String>,
    /// The flows' latencies, distinct, smallest first.
    pub latencies: Vec<u32>,
    /// Per bucket: the worst peak as a share of its own flow's latency, %
    /// (`None`: nothing recorded, or no latency known).
    pub share: Vec<Option<f64>>,
    /// Per bucket: the largest peak, µs.
    pub max_us: Vec<Option<u32>>,
    /// Per bucket: the typical second, the mean of the per-second peaks,
    /// as a share of its own flow's latency, % (the flow furthest along).
    pub typical: Vec<Option<f64>>,
    /// Per bucket: the largest mean of the per-second peaks, µs.
    pub typical_us: Vec<Option<u32>>,
    /// Per bucket: the late packets of all its flows.
    pub late: Vec<u64>,
    pub late_total: u64,
    /// Over the range: the peak closest to (or furthest past) its flow's
    /// latency, and that latency.
    pub peak_us: u32,
    pub peak_latency_us: u32,
    /// Stored values past their latency, over all its flows.
    pub over: u64,
    /// The flows' distributions added up (the bins are shares of each
    /// flow's own latency, so they add).
    pub histogram: Vec<u64>,
}

/// `h`'s flows grouped by source device, by name.
pub fn by_source(h: &History) -> Vec<SourceHistory> {
    let n = h.t.len();
    let mut out: Vec<SourceHistory> = Vec::new();
    for f in &h.flows {
        let name = source_of(f);
        let (i, first) = match out.iter().position(|s| s.source == name) {
            Some(i) => (i, false),
            None => {
                out.push(SourceHistory {
                    source: name,
                    share: vec![None; n],
                    max_us: vec![None; n],
                    typical: vec![None; n],
                    typical_us: vec![None; n],
                    late: vec![0; n],
                    ..SourceHistory::default()
                });
                (out.len() - 1, true)
            }
        };
        let s = &mut out[i];
        if !s.slots.contains(&f.slot) {
            s.slots.push(f.slot);
        }
        for c in &f.channels {
            if !s.channels.contains(c) {
                s.channels.push(c.clone());
            }
        }
        if f.latency_us > 0 && !s.latencies.contains(&f.latency_us) {
            s.latencies.push(f.latency_us);
            s.latencies.sort_unstable();
        }
        for k in 0..n {
            if let Some(us) = f.max_us.get(k).copied().flatten() {
                s.max_us[k] = Some(s.max_us[k].map_or(us, |m| m.max(us)));
                if f.latency_us > 0 {
                    let p = f64::from(us) * 100.0 / f64::from(f.latency_us);
                    s.share[k] = Some(s.share[k].map_or(p, |m| m.max(p)));
                }
            }
            if let Some(us) = f.mean_us.get(k).copied().flatten() {
                s.typical_us[k] = Some(s.typical_us[k].map_or(us, |m| m.max(us)));
                if f.latency_us > 0 {
                    let p = f64::from(us) * 100.0 / f64::from(f.latency_us);
                    s.typical[k] = Some(s.typical[k].map_or(p, |m| m.max(p)));
                }
            }
            s.late[k] += f.late.get(k).copied().unwrap_or(0);
        }
        s.late_total += f.late_total;
        s.over += f.over;
        let worse = |a: (u32, u32), b: (u32, u32)| {
            // a/la > b/lb, a flow of unknown latency by its peak alone.
            match (a.1, b.1) {
                (0, 0) => a.0 > b.0,
                (0, _) => false,
                (_, 0) => true,
                _ => u64::from(a.0) * u64::from(b.1) > u64::from(b.0) * u64::from(a.1),
            }
        };
        if first || worse((f.peak_us, f.latency_us), (s.peak_us, s.peak_latency_us)) {
            s.peak_us = f.peak_us;
            s.peak_latency_us = f.latency_us;
        }
        if s.histogram.len() < f.histogram.len() {
            s.histogram.resize(f.histogram.len(), 0);
        }
        for (a, b) in s.histogram.iter_mut().zip(&f.histogram) {
            *a += b;
        }
    }
    out.sort_by_key(|s| s.source.to_lowercase());
    out
}

/// µs as ms with two decimals.
pub fn ms(us: u32) -> String {
    format!("{:.2} ms", f64::from(us) / 1000.0)
}

/// How many stored values passed the latency, in the tier's unit.
pub fn over_text(over: u64, tier_s: i64) -> String {
    let unit = match tier_s {
        1 => "s",
        60 => "min",
        _ => "h",
    };
    format!("{over} {unit}")
}

/// The colours of the sources on one chart, by their place on it: far apart
/// on a dark background, and none of them the latency lines' red.
pub const CHART_COLORS: [&str; 8] = [
    "#4ade80", "#60a5fa", "#f472b6", "#facc15", "#a78bfa", "#22d3ee", "#fb923c", "#e5e7eb",
];

/// The colour of the `i`th source on a chart (the table's order, by name).
pub fn chart_color(i: usize) -> &'static str {
    CHART_COLORS[i % CHART_COLORS.len()]
}

#[derive(Serialize)]
pub(crate) struct ChartSource {
    pub(crate) label: String,
    pub(crate) color: String,
    /// The margin: the typical second per bucket (the mean of its
    /// per-second peaks) in the chart's unit. The worst second of an hour
    /// would paint the whole hour; it stays in the table.
    pub(crate) values: Vec<Option<f64>>,
    /// The damage: late packets per bucket.
    pub(crate) late: Vec<u64>,
    /// What a bucket's bar holds, in words, under the cursor (empty: none,
    /// or the count with "late"). A bar that sums several counts says each.
    #[serde(rename = "lateText", skip_serializing_if = "Vec::is_empty")]
    pub(crate) late_text: Vec<String>,
}

#[derive(Serialize)]
pub(crate) struct Threshold {
    pub(crate) label: String,
    pub(crate) color: &'static str,
    pub(crate) value: f64,
}

#[derive(Serialize)]
pub(crate) struct Chart<'a> {
    pub(crate) t: &'a [i64],
    pub(crate) unit: &'static str,
    /// The y axis's name.
    pub(crate) axis: &'static str,
    /// What the red bars at the bottom count (#120).
    #[serde(rename = "lateName")]
    pub(crate) late_name: &'static str,
    pub(crate) sources: Vec<ChartSource>,
    pub(crate) thresholds: Vec<Threshold>,
    /// The y axis reaches at least the (smallest) latency.
    pub(crate) floor: f64,
    pub(crate) height: u32,
    /// One connection's resend bars (#219): recovered and still missing
    /// per bucket, in a band of their own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) resend: Option<ChartResend>,
}

/// A connection's resend bars: green what came again in time, red what did
/// not (`missing_name`), what was asked under the cursor when counted.
#[derive(Serialize)]
pub(crate) struct ChartResend {
    pub(crate) recovered: Vec<u64>,
    pub(crate) missing: Vec<u64>,
    #[serde(rename = "missingName")]
    pub(crate) missing_name: &'static str,
    #[serde(rename = "recoveredName")]
    pub(crate) recovered_name: &'static str,
    /// What was asked again in each bucket, in words (empty: nothing).
    #[serde(rename = "askedText", skip_serializing_if = "Vec::is_empty")]
    pub(crate) asked_text: Vec<String>,
}

/// The chart's data for `dcChart.latency`, in ms: per source device its
/// typical peak per bucket (the margin) and its late packets (the damage,
/// drawn as marks on the same chart), and a dashed line per distinct flow
/// latency, labelled with the sources whose flows run at it.
pub fn chart_json(h: &History, height: u32) -> String {
    chart_json_for(h, height, false)
}

/// `h` with only the flows from the source device `from` (the names' case
/// aside): one connection of the receiver (#122).
pub fn only_source(h: &History, from: &str) -> History {
    let mut out = h.clone();
    out.flows
        .retain(|f| source_of(f).eq_ignore_ascii_case(from));
    out.resend.retain(|r| r.source.eq_ignore_ascii_case(from));
    out
}

/// The chart of one connection: `from`'s flows into the receiver of `h`.
pub fn link_chart_json(h: &History, from: &str, height: u32) -> String {
    chart_json_for(&only_source(h, from), height, true)
}

/// The mean of a source's typical seconds over the range, µs.
pub fn typical_us(s: &SourceHistory) -> Option<u32> {
    let seen: Vec<u64> = s
        .typical_us
        .iter()
        .flatten()
        .map(|&v| u64::from(v))
        .collect();
    let n = u64::try_from(seen.len()).ok().filter(|&n| n > 0)?;
    u32::try_from(seen.iter().sum::<u64>() / n).ok()
}

/// The line of a single connection's chart.
pub const LINK_COLOR: &str = "#5b9dff";

fn chart_json_for(h: &History, height: u32, one_link: bool) -> String {
    let groups = by_source(h);
    let sources: Vec<ChartSource> = groups
        .iter()
        .enumerate()
        .map(|(i, s)| ChartSource {
            label: s.source.clone(),
            // One connection: the accent, since green and red are states.
            color: if one_link { LINK_COLOR } else { chart_color(i) }.to_owned(),
            values: s
                .typical_us
                .iter()
                .map(|v| v.map(|us| f64::from(us) / 1000.0))
                .collect(),
            late: s.late.clone(),
            late_text: Vec::new(),
        })
        .collect();
    let mut lats: Vec<u32> = groups.iter().flat_map(|s| s.latencies.clone()).collect();
    lats.sort_unstable();
    lats.dedup();
    let thresholds: Vec<Threshold> = lats
        .iter()
        .map(|&us| {
            let at: Vec<&str> = groups
                .iter()
                .filter(|s| s.latencies.contains(&us))
                .map(|s| s.source.as_str())
                .collect();
            let label = if one_link {
                format!("latency {}: a later packet is not played", ms(us))
            } else if lats.len() == 1 {
                format!("latency {} · all sources", ms(us))
            } else {
                format!("latency {} · {}", ms(us), at.join(", "))
            };
            Threshold {
                label,
                color: "#f87171",
                value: f64::from(us) / 1000.0,
            }
        })
        .collect();
    let chart = Chart {
        t: &h.t,
        unit: "ms",
        axis: if one_link {
            "how late packets arrive, ms"
        } else {
            "typical peak, ms"
        },
        late_name: "late packets",
        floor: thresholds.first().map_or(0.0, |t| t.value * 1.05),
        sources,
        thresholds,
        height,
        resend: h.resend.first().filter(|_| one_link).map(|r| ChartResend {
            recovered: r.recovered.clone(),
            missing: r.missing.clone(),
            recovered_name: "recovered",
            missing_name: "still missing",
            asked_text: Vec::new(),
        }),
    };
    serde_json::to_string(&chart).unwrap_or_else(|_| "{}".into())
}

/// Per point, how much a counter grew since the point before: a restart
/// (a new run, or a count that fell) counts its new value from zero.
fn growth(points: &[BridgePoint], count: impl Fn(&BridgePoint) -> u64) -> Vec<u64> {
    let mut out = Vec::with_capacity(points.len());
    let mut prev: Option<&BridgePoint> = None;
    for p in points {
        out.push(match prev {
            None => 0,
            Some(q) if q.run_start_unix_ms != p.run_start_unix_ms || count(p) < count(q) => {
                count(p)
            }
            Some(q) => count(p) - count(q),
        });
        prev = Some(p);
    }
    out
}

/// A bridge device's figures for the panel (dcontroller #108): the
/// newest read, and the underruns within the range.
#[derive(Debug, Clone, PartialEq)]
pub struct BridgeNow {
    pub last: BridgePoint,
    pub to_asio_underruns: u64,
    pub from_asio_underruns: u64,
}

/// The newest read of `b` and its underruns over the range; `None` for a
/// device that never answered.
pub fn bridge_now(b: &Bridge) -> Option<BridgeNow> {
    let last = b.points.last()?.clone();
    Some(BridgeNow {
        last,
        to_asio_underruns: growth(&b.points, |p| p.to_asio_underruns).iter().sum(),
        from_asio_underruns: growth(&b.points, |p| p.from_asio_underruns).iter().sum(),
    })
}

/// The bridge's two lines (#117): (label, µs) for the ASIO-to-Dante and
/// the Dante-to-ASIO side, from the device's own card-to-card times when
/// it gives them, else from its settings (latency, targets, converters).
pub fn bridge_lines(p: &BridgePoint) -> [(String, u32); 2] {
    let name = p.asio_name();
    let (to_dante, to_asio) = p
        .card_us()
        .unwrap_or((p.asio_to_dante_us(), p.dante_to_asio_us()));
    [
        (format!("{name} → Dante"), to_dante),
        (format!("Dante → {name}"), to_asio),
    ]
}

/// The bridge chart's data in the latency chart's format: the two lines
/// of [`bridge_lines`] in ms (the card-to-card times once the newest read
/// has them, a gap where an older one did not), each side's new
/// underruns as its late marks.
pub fn bridge_chart_json(b: &Bridge, height: u32) -> String {
    bridge_chart(b, height, None)
}

/// The chart of one way through the bridge (#122): to Dante, or to ASIO.
pub fn bridge_dir_chart_json(b: &Bridge, to_dante: bool, height: u32) -> String {
    bridge_chart(b, height, Some(to_dante))
}

/// One way through a bridge over a range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeDir {
    /// `SoundGrid → Dante`.
    pub name: String,
    /// Held in the bridge at the newest read and the most in the range, µs.
    pub now_us: u32,
    pub most_us: u32,
    /// The device says it itself (card to card); else from its settings.
    pub measured: bool,
    /// Underruns in the range, and the newest one's cause.
    pub underruns: u64,
    pub cause: String,
}

/// The newest read of `b` one way and that way's range; `None` for a
/// device that never answered.
pub fn bridge_dir(b: &Bridge, to_dante: bool) -> Option<BridgeDir> {
    let last = b.points.last()?;
    let measured = last.card_us().is_some();
    let us = |p: &BridgePoint| -> Option<u32> {
        match (measured, to_dante) {
            (true, true) => p.card_asio_to_dante_us,
            (true, false) => p.card_dante_to_asio_us,
            (false, true) => Some(p.asio_to_dante_us()),
            (false, false) => Some(p.dante_to_asio_us()),
        }
    };
    let [dante, asio] = bridge_lines(last);
    let (name, now_us) = if to_dante { dante } else { asio };
    // To Dante is what the bridge takes from ASIO: its from-ASIO side.
    let (count, cause): (fn(&BridgePoint) -> u64, &str) = if to_dante {
        (|p| p.from_asio_underruns, &last.from_asio_cause)
    } else {
        (|p| p.to_asio_underruns, &last.to_asio_cause)
    };
    Some(BridgeDir {
        name,
        now_us,
        most_us: b.points.iter().filter_map(us).max().unwrap_or(now_us),
        measured,
        underruns: growth(&b.points, count).iter().sum(),
        cause: cause.to_owned(),
    })
}

fn bridge_chart(b: &Bridge, height: u32, only: Option<bool>) -> String {
    let t: Vec<i64> = b.points.iter().map(|p| p.t).collect();
    let card = b.points.last().is_some_and(|p| p.card_us().is_some());
    let labels = b.points.last().map(bridge_lines).map(|l| l.map(|(n, _)| n));
    let [to_dante, to_asio] =
        labels.unwrap_or_else(|| ["ASIO → Dante".to_owned(), "Dante → ASIO".to_owned()]);
    let line =
        |label: String, color: &str, us: &dyn Fn(&BridgePoint) -> Option<u32>, late| ChartSource {
            label,
            color: color.to_owned(),
            values: b
                .points
                .iter()
                .map(|p| us(p).map(|v| f64::from(v) / 1000.0))
                .collect(),
            late,
            late_text: Vec::new(),
        };
    type Pick = fn(&BridgePoint) -> Option<u32>;
    let (dante, asio): (Pick, Pick) = if card {
        (|p| p.card_asio_to_dante_us, |p| p.card_dante_to_asio_us)
    } else {
        (
            |p| Some(p.asio_to_dante_us()),
            |p| Some(p.dante_to_asio_us()),
        )
    };
    let mut sources = vec![
        line(
            to_dante,
            chart_color(0),
            &dante,
            growth(&b.points, |p| p.from_asio_underruns),
        ),
        line(
            to_asio,
            chart_color(1),
            &asio,
            growth(&b.points, |p| p.to_asio_underruns),
        ),
    ];
    match only {
        Some(true) => sources.truncate(1),
        Some(false) => {
            sources.remove(0);
        }
        None => {}
    }
    if only.is_some() {
        sources[0].color = LINK_COLOR.to_owned();
    }
    let chart = Chart {
        t: &t,
        unit: "ms",
        sources,
        thresholds: Vec::new(),
        late_name: "underruns",
        axis: if card {
            "card to card, ms"
        } else {
            "path latency, ms"
        },
        floor: 0.0,
        height,
        resend: None,
    };
    serde_json::to_string(&chart).unwrap_or_else(|_| "{}".into())
}

/// An SVG path through `values` (per mille of the latency) in a `w`×`h`
/// box, 0 at the bottom and at least `top` at the top; a gap breaks it.
pub fn spark_path(values: &[Option<u32>], w: f64, h: f64, top: u32) -> String {
    let top = values
        .iter()
        .flatten()
        .copied()
        .max()
        .unwrap_or(0)
        .max(top)
        .max(1);
    let n = values.len().max(2) - 1;
    let mut out = String::new();
    let mut pen = false;
    for (i, v) in values.iter().enumerate() {
        match v {
            Some(v) => {
                let x = w * i as f64 / n as f64;
                let y = h - h * f64::from(*v) / f64::from(top);
                out.push_str(&format!("{}{x:.1},{y:.1} ", if pen { "L" } else { "M" }));
                pen = true;
            }
            None => pen = false,
        }
    }
    out.trim_end().to_owned()
}

/// A video connection's chart (#124 phase 1): its latency, ms, a red bar
/// for the frames damaged or lost, duplicated or skipped then, and a JPEG
/// XS link's resend in a band of its own (#281).
pub fn video_chart_json(v: &mcontrol_api::VideoHistory, label: &str, height: u32) -> String {
    let t: Vec<i64> = v.points.iter().map(|p| p.t).collect();
    let chart = Chart {
        t: &t,
        unit: "ms",
        sources: vec![ChartSource {
            label: label.to_owned(),
            color: LINK_COLOR.to_owned(),
            values: v.points.iter().map(|p| p.latency_ms).collect(),
            late: v
                .points
                .iter()
                .map(|p| p.lost + p.nothing.unwrap_or(0) + p.duplicated + p.skipped)
                .collect(),
            late_text: v
                .points
                .iter()
                .map(|p| {
                    let never = p.nothing.unwrap_or(0);
                    if p.lost + never + p.duplicated + p.skipped == 0 {
                        return String::new();
                    }
                    let never = if never > 0 {
                        format!(" · never arrived {never}")
                    } else {
                        String::new()
                    };
                    format!(
                        "damaged or lost {}{never} · duplicated {} · skipped {}",
                        p.lost, p.duplicated, p.skipped
                    )
                })
                .collect(),
        }],
        thresholds: Vec::new(),
        late_name: "frames damaged or lost, duplicated or skipped",
        axis: "latency, ms",
        floor: 0.0,
        height,
        resend: v.points.iter().any(|p| p.resend.is_some()).then(|| {
            let each = |f: fn(mcontrol_api::VideoResend) -> u64| {
                v.points
                    .iter()
                    .map(|p| p.resend.map_or(0, f))
                    .collect::<Vec<_>>()
            };
            ChartResend {
                recovered: each(|r| r.recovered),
                missing: each(|r| r.too_late),
                recovered_name: "packets recovered",
                missing_name: "slices too late",
                asked_text: v
                    .points
                    .iter()
                    .map(|p| match p.resend {
                        Some(r) if r.asked_packets + r.asked_slices > 0 => format!(
                            "asked again {} packets, {} slices",
                            r.asked_packets, r.asked_slices
                        ),
                        _ => String::new(),
                    })
                    .collect(),
            }
        }),
    };
    serde_json::to_string(&chart).unwrap_or_else(|_| "{}".into())
}

/// A dsync service node's chart (#124 2c): its phase error, µs (the size
/// of it: dsync alarms at 50 either way), with dsync's alarm line, and a
/// red bar at the bottom where it had no lock (not locked, or no answer).
pub fn dsync_chart_json(h: &mcontrol_api::DsyncHistory, label: &str, height: u32) -> String {
    let t: Vec<i64> = h.points.iter().map(|p| p.t).collect();
    let chart = Chart {
        t: &t,
        unit: "µs",
        sources: vec![ChartSource {
            label: label.to_owned(),
            color: LINK_COLOR.to_owned(),
            values: h
                .points
                .iter()
                .map(|p| p.phase_error_us.map(f64::abs))
                .collect(),
            late: h.points.iter().map(|p| u64::from(p.lost())).collect(),
            late_text: h
                .points
                .iter()
                .map(|p| {
                    if p.lost() {
                        "no lock".to_owned()
                    } else {
                        String::new()
                    }
                })
                .collect(),
        }],
        thresholds: vec![Threshold {
            label: format!("dsync alarms at {} µs", mcontrol_api::DSYNC_PHASE_ALARM_US),
            color: "#f87171",
            value: mcontrol_api::DSYNC_PHASE_ALARM_US,
        }],
        late_name: "no lock",
        axis: "phase error, µs",
        floor: 0.0,
        height,
        resend: None,
    };
    serde_json::to_string(&chart).unwrap_or_else(|_| "{}".into())
}

/// How long a dsync node had no lock in `h`, in its points, and of how
/// many: the chart's words under it.
pub fn dsync_lost(h: &mcontrol_api::DsyncHistory) -> (usize, usize) {
    (h.points.iter().filter(|p| p.lost()).count(), h.points.len())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_video_connections_chart_draws_its_latency_and_bars_for_frames_lost() {
        use mcontrol_api::{VideoHistory, VideoPoint};
        let p = |t, l: Option<f64>, lost, dup, skip| VideoPoint {
            t,
            latency_ms: l,
            lost,
            duplicated: dup,
            skipped: skip,
            ..VideoPoint::default()
        };
        let v = VideoHistory {
            conn: "c".into(),
            from: 0,
            to: 30,
            points: vec![
                p(10, Some(41.0), 0, 0, 0),
                p(20, Some(43.5), 2, 1, 0),
                p(30, None, 0, 0, 3),
            ],
            ..VideoHistory::default()
        };
        let j: serde_json::Value =
            serde_json::from_str(&video_chart_json(&v, "cam3 → strih", 220)).unwrap();
        assert_eq!(j["t"], serde_json::json!([10, 20, 30]));
        assert_eq!(j["sources"][0]["label"], "cam3 → strih");
        assert_eq!(
            j["sources"][0]["values"],
            serde_json::json!([41.0, 43.5, null])
        );
        assert_eq!(j["sources"][0]["late"], serde_json::json!([0, 3, 3]));
        assert_eq!(
            j["lateName"],
            "frames damaged or lost, duplicated or skipped"
        );
        // No resend published: no band.
        assert!(j.get("resend").is_none());
        // Under the cursor each count apart, the owner's question (5.12):
        // how many frames lost, how many copies.
        assert_eq!(
            j["sources"][0]["lateText"],
            serde_json::json!([
                "",
                "damaged or lost 2 · duplicated 1 · skipped 0",
                "damaged or lost 0 · duplicated 0 · skipped 3"
            ])
        );
    }

    #[test]
    fn a_video_connections_chart_has_a_bar_for_pictures_that_never_arrived() {
        use mcontrol_api::{VideoHistory, VideoPoint};
        let v = VideoHistory {
            points: vec![
                VideoPoint {
                    t: 10,
                    nothing: Some(0),
                    ..VideoPoint::default()
                },
                VideoPoint {
                    t: 20,
                    lost: 1,
                    nothing: Some(3),
                    ..VideoPoint::default()
                },
            ],
            ..VideoHistory::default()
        };
        let j: serde_json::Value =
            serde_json::from_str(&video_chart_json(&v, "cam4 → strih", 220)).unwrap();
        assert_eq!(j["sources"][0]["late"], serde_json::json!([0, 4]));
        assert_eq!(
            j["sources"][0]["lateText"],
            serde_json::json!([
                "",
                "damaged or lost 1 · never arrived 3 · duplicated 0 · skipped 0"
            ])
        );
    }

    #[test]
    fn a_video_connections_chart_has_its_resend_in_a_band_of_its_own() {
        use mcontrol_api::{VideoHistory, VideoPoint, VideoResend};
        let p = |t, resend| VideoPoint {
            t,
            resend,
            ..VideoPoint::default()
        };
        let r = VideoResend {
            asked_packets: 5,
            asked_slices: 2,
            recovered: 4,
            too_late: 1,
        };
        let v = VideoHistory {
            points: vec![p(10, None), p(20, Some(r))],
            ..VideoHistory::default()
        };
        let j: serde_json::Value = serde_json::from_str(&video_chart_json(&v, "x", 220)).unwrap();
        assert_eq!(
            j["resend"],
            serde_json::json!({"recovered": [0, 4], "missing": [0, 1],
                "recoveredName": "packets recovered", "missingName": "slices too late",
                "askedText": ["", "asked again 5 packets, 2 slices"]})
        );
    }

    #[test]
    fn a_dsync_nodes_chart_draws_its_phase_error_and_bars_where_it_had_no_lock() {
        use mcontrol_api::{DsyncHistory, DsyncPoint};
        let p = |t, answered, locked, e| DsyncPoint {
            t,
            answered,
            locked,
            phase_error_us: e,
            mode: None,
        };
        let h = DsyncHistory {
            node: "pc:8898".into(),
            from: 0,
            to: 30,
            points: vec![
                p(10, true, Some(true), Some(-2.5)),
                p(20, true, Some(false), Some(70.0)),
                p(30, false, None, None),
            ],
        };
        let v: serde_json::Value = serde_json::from_str(&dsync_chart_json(&h, "pc", 220)).unwrap();
        assert_eq!(v["t"], serde_json::json!([10, 20, 30]));
        assert_eq!(v["unit"], "µs");
        assert_eq!(v["sources"][0]["label"], "pc");
        assert_eq!(
            v["sources"][0]["values"],
            serde_json::json!([2.5, 70.0, null])
        );
        assert_eq!(v["sources"][0]["late"], serde_json::json!([0, 1, 1]));
        assert_eq!(v["thresholds"][0]["value"], 50.0);
        assert_eq!(v["lateName"], "no lock");
        assert_eq!(
            v["sources"][0]["lateText"],
            serde_json::json!(["", "no lock", "no lock"])
        );
        assert_eq!(dsync_lost(&h), (2, 3));
    }

    use super::*;

    fn flow(slot: u16, lat: u32, max: Vec<Option<u32>>, late: Vec<u64>) -> FlowHistory {
        from("desk", slot, lat, max, late)
    }

    fn from(src: &str, slot: u16, lat: u32, max: Vec<Option<u32>>, late: Vec<u64>) -> FlowHistory {
        FlowHistory {
            slot,
            latency_us: lat,
            sources: vec![src.into()],
            channels: vec![format!("ch {slot}")],
            peak_us: max.iter().flatten().copied().max().unwrap_or(0),
            late_total: late.iter().sum(),
            histogram: vec![1; 11],
            mean_us: max.iter().map(|v| v.map(|us| us / 2)).collect(),
            max_us: max,
            late,
            ..FlowHistory::default()
        }
    }

    fn bp(t: i64, run: u64, to: u64, from: u64) -> BridgePoint {
        BridgePoint {
            t,
            latency_us: 1000,
            to_asio_target_us: 1000,
            to_asio_converter_delay_us: 167,
            from_asio_target_us: 1667,
            from_asio_converter_delay_us: 167,
            to_asio_underruns: to,
            from_asio_underruns: from,
            run_start_unix_ms: run,
            ..BridgePoint::default()
        }
    }

    #[test]
    fn bridge_underruns_count_growth_in_range_across_a_restart() {
        let b = Bridge {
            points: vec![
                bp(10, 1, 5, 0),
                bp(20, 1, 7, 0),
                bp(30, 2, 1, 2),
                bp(40, 2, 1, 3),
            ],
            ..Bridge::default()
        };
        let n = bridge_now(&b).unwrap();
        // 5 before the range; +2, then a restart with 1, then nothing new.
        assert_eq!(n.to_asio_underruns, 3);
        assert_eq!(n.from_asio_underruns, 3);
        assert_eq!(n.last.t, 40);
        assert!(bridge_now(&Bridge::default()).is_none());
        let v: serde_json::Value = serde_json::from_str(&bridge_chart_json(&b, 200)).unwrap();
        assert_eq!(v["unit"], "ms");
        assert_eq!(v["t"], serde_json::json!([10, 20, 30, 40]));
        // ASIO → Dante first (#117), each line with its own side's underruns.
        assert_eq!(v["sources"][0]["label"], "ASIO → Dante");
        assert_eq!(v["sources"][0]["values"][0], 1.834);
        assert_eq!(v["sources"][0]["late"], serde_json::json!([0, 0, 2, 1]));
        assert_eq!(v["sources"][1]["label"], "Dante → ASIO");
        assert_eq!(v["sources"][1]["values"][0], 2.167);
        assert_eq!(v["sources"][1]["late"], serde_json::json!([0, 2, 1, 0]));
        assert_eq!(v["thresholds"], serde_json::json!([]));
        assert_eq!(v["axis"], "path latency, ms");
        assert_eq!(v["lateName"], "underruns");
    }

    #[test]
    fn one_connection_is_one_line_with_its_own_latency_named_plainly() {
        let h = History {
            t: vec![10, 20],
            flows: vec![
                from("player", 1, 1000, vec![Some(400), Some(600)], vec![0, 3]),
                from("video", 2, 10_000, vec![Some(4000), None], vec![1, 0]),
            ],
            ..History::default()
        };
        let one = only_source(&h, "PLAYER");
        assert_eq!(one.flows.len(), 1);
        assert_eq!(one.t, h.t);
        let v: serde_json::Value =
            serde_json::from_str(&link_chart_json(&h, "Player", 300)).unwrap();
        assert_eq!(v["sources"].as_array().unwrap().len(), 1);
        assert_eq!(v["sources"][0]["label"], "player");
        assert_eq!(v["sources"][0]["color"], LINK_COLOR);
        assert_eq!(v["sources"][0]["late"], serde_json::json!([0, 3]));
        assert_eq!(v["thresholds"].as_array().unwrap().len(), 1);
        assert_eq!(
            v["thresholds"][0]["label"],
            "latency 1.00 ms: a later packet is not played"
        );
        assert_eq!(v["axis"], "how late packets arrive, ms");
        // A source that is not there: an empty chart, not another's line.
        let none: serde_json::Value =
            serde_json::from_str(&link_chart_json(&h, "nobody", 300)).unwrap();
        assert_eq!(none["sources"], serde_json::json!([]));
        let g = by_source(&one);
        assert_eq!(
            typical_us(&g[0]),
            g[0].typical_us
                .iter()
                .flatten()
                .copied()
                .reduce(|a, b| (a + b) / 2)
        );
        assert_eq!(typical_us(&SourceHistory::default()), None);
    }

    #[test]
    fn one_way_through_a_bridge_has_its_own_line_and_underruns() {
        let card = |t: i64, to: u64, from: u64, us: u32| BridgePoint {
            card_asio_to_dante_us: Some(us),
            card_dante_to_asio_us: Some(us + 200),
            driver: Some("SoundGrid".into()),
            from_asio_cause: "driver".into(),
            ..bp(t, 1, to, from)
        };
        let b = Bridge {
            points: vec![
                card(10, 0, 5, 7300),
                card(20, 0, 6, 7400),
                card(30, 2, 6, 7300),
            ],
            ..Bridge::default()
        };
        let up = bridge_dir(&b, true).unwrap();
        assert_eq!(up.name, "SoundGrid → Dante");
        assert_eq!((up.now_us, up.most_us, up.measured), (7300, 7400, true));
        assert_eq!((up.underruns, up.cause.as_str()), (1, "driver"));
        let down = bridge_dir(&b, false).unwrap();
        assert_eq!(down.name, "Dante → SoundGrid");
        assert_eq!((down.now_us, down.most_us, down.underruns), (7500, 7600, 2));
        let v: serde_json::Value =
            serde_json::from_str(&bridge_dir_chart_json(&b, false, 200)).unwrap();
        assert_eq!(v["sources"].as_array().unwrap().len(), 1);
        assert_eq!(v["sources"][0]["label"], "Dante → SoundGrid");
        assert_eq!(v["sources"][0]["late"], serde_json::json!([0, 0, 2]));
        assert_eq!(v["lateName"], "underruns");
        let v: serde_json::Value =
            serde_json::from_str(&bridge_dir_chart_json(&b, true, 200)).unwrap();
        assert_eq!(v["sources"][0]["label"], "SoundGrid → Dante");
        // From the settings when the device does not say.
        let plain = Bridge {
            points: vec![bp(10, 1, 0, 0)],
            ..Bridge::default()
        };
        let d = bridge_dir(&plain, true).unwrap();
        assert_eq!(
            (d.name.as_str(), d.now_us, d.measured),
            ("ASIO → Dante", 1834, false)
        );
        assert_eq!(bridge_dir(&Bridge::default(), true), None);
    }

    #[test]
    fn a_bridge_giving_its_card_to_card_times_shows_them_named_by_its_driver() {
        let card = |t: i64| BridgePoint {
            card_asio_to_dante_us: Some(7300),
            card_dante_to_asio_us: Some(7500),
            driver: Some("SoundGrid".into()),
            ..bp(t, 1, 0, 0)
        };
        assert_eq!(
            bridge_lines(&card(10)),
            [
                ("SoundGrid → Dante".to_owned(), 7300),
                ("Dante → SoundGrid".to_owned(), 7500)
            ]
        );
        // Without them: the settings' totals, the ASIO side unnamed.
        assert_eq!(
            bridge_lines(&bp(10, 1, 0, 0)),
            [
                ("ASIO → Dante".to_owned(), 1834),
                ("Dante → ASIO".to_owned(), 2167)
            ]
        );
        // An older read without them is a gap on the card-to-card chart.
        let b = Bridge {
            points: vec![bp(10, 1, 0, 0), card(20)],
            ..Bridge::default()
        };
        let v: serde_json::Value = serde_json::from_str(&bridge_chart_json(&b, 200)).unwrap();
        assert_eq!(v["axis"], "card to card, ms");
        assert_eq!(v["sources"][0]["label"], "SoundGrid → Dante");
        assert_eq!(v["sources"][0]["values"], serde_json::json!([null, 7.3]));
        assert_eq!(v["sources"][1]["label"], "Dante → SoundGrid");
        assert_eq!(v["sources"][1]["values"], serde_json::json!([null, 7.5]));
    }

    #[test]
    fn the_sources_on_one_chart_get_different_colours_none_red() {
        let names = ["a", "b", "c", "d", "e", "f", "g", "h"];
        let h = History {
            t: vec![10],
            flows: names
                .iter()
                .enumerate()
                .map(|(i, s)| from(s, i as u16 + 1, 1000, vec![Some(1)], vec![0]))
                .collect(),
            ..History::default()
        };
        let v: serde_json::Value = serde_json::from_str(&chart_json(&h, 300)).unwrap();
        assert_eq!(v["lateName"], "late packets");
        let colors: Vec<&str> = v["sources"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["color"].as_str().unwrap())
            .collect();
        let mut distinct = colors.clone();
        distinct.sort_unstable();
        distinct.dedup();
        assert_eq!(distinct.len(), 8);
        assert!(!colors.contains(&"#f87171"));
        assert_eq!(colors[0], chart_color(0));
    }

    #[test]
    fn flows_from_one_source_device_read_as_one_device_to_device() {
        let h = History {
            t: vec![10, 20, 30],
            flows: vec![
                from(
                    "mixer",
                    1,
                    1000,
                    vec![Some(100), None, Some(300)],
                    vec![0, 0, 2],
                ),
                from(
                    "desk",
                    2,
                    250,
                    vec![Some(50), Some(200), None],
                    vec![0, 1, 0],
                ),
                from(
                    "mixer",
                    3,
                    250,
                    vec![Some(200), Some(60), None],
                    vec![0, 4, 0],
                ),
                // The same slot again, after its flow changed: still one source.
                from("mixer", 1, 1000, vec![None, None, Some(400)], vec![0, 0, 1]),
            ],
            ..History::default()
        };
        let g = by_source(&h);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].source, "desk");
        let m = &g[1];
        assert_eq!(m.source, "mixer");
        assert_eq!(m.slots, vec![1, 3]);
        assert_eq!(m.channels, vec!["ch 1", "ch 3"]);
        assert_eq!(m.latencies, vec![250, 1000]);
        // Per bucket, the worst share of its own flow's latency.
        assert_eq!(m.share, vec![Some(80.0), Some(24.0), Some(40.0)]);
        assert_eq!(m.max_us, vec![Some(200), Some(60), Some(400)]);
        // The typical second: the mean of the peaks, here half of each.
        assert_eq!(m.typical, vec![Some(40.0), Some(12.0), Some(20.0)]);
        assert_eq!(m.typical_us, vec![Some(100), Some(30), Some(200)]);
        assert_eq!(m.late, vec![0, 4, 3]);
        assert_eq!(m.late_total, 7);
        // The worst peak is the one closest to its latency (200 of 250), not the largest.
        assert_eq!((m.peak_us, m.peak_latency_us), (200, 250));
        assert_eq!(m.histogram, vec![3; 11]);
    }

    #[test]
    fn the_chart_has_a_line_and_late_bars_per_source_device_and_a_threshold_per_latency() {
        let h = History {
            t: vec![10, 20, 30],
            flows: vec![
                flow(1, 1000, vec![Some(100), None, Some(300)], vec![0, 0, 2]),
                flow(2, 1000, vec![Some(50), Some(60), Some(70)], vec![0, 1, 0]),
                from("tascam", 3, 250, vec![None, None, Some(10)], vec![0, 0, 0]),
            ],
            ..History::default()
        };
        let v: serde_json::Value = serde_json::from_str(&chart_json(&h, 300)).unwrap();
        assert_eq!(v["t"], serde_json::json!([10, 20, 30]));
        assert_eq!(v["unit"], "ms");
        assert_eq!(v["sources"].as_array().unwrap().len(), 2);
        assert_eq!(v["sources"][0]["label"], "desk");
        assert_eq!(v["sources"][0]["color"], chart_color(0));
        assert_eq!(
            v["sources"][0]["values"],
            // The line is the typical second (the mean), not the worst one.
            serde_json::json!([0.05, 0.03, 0.15])
        );
        assert_eq!(v["sources"][0]["late"], serde_json::json!([0, 1, 2]));
        assert_eq!(v["sources"][1]["label"], "tascam");
        assert_eq!(v["sources"][1]["color"], chart_color(1));
        // A line per latency, named with the sources whose flows run at it.
        assert_eq!(
            v["thresholds"],
            serde_json::json!([
                {"label": "latency 0.25 ms · tascam", "color": "#f87171", "value": 0.25},
                {"label": "latency 1.00 ms · desk", "color": "#f87171", "value": 1.0}
            ])
        );
        assert_eq!(v["floor"], 0.2625);
        assert_eq!(v["height"], 300);
        // One latency: one line for all.
        let one = History {
            t: vec![10],
            flows: vec![
                flow(1, 5000, vec![Some(100)], vec![0]),
                from("tascam", 2, 5000, vec![Some(10)], vec![0]),
            ],
            ..History::default()
        };
        let o: serde_json::Value = serde_json::from_str(&chart_json(&one, 300)).unwrap();
        assert_eq!(o["thresholds"][0]["label"], "latency 5.00 ms · all sources");
    }

    #[test]
    fn a_read_that_never_answers_stops_holding_the_live_poll() {
        let mut r = HistReads::default();
        let _hung = r.start_at(1_000.0);
        assert!(r.busy_at(1_000.0 + 29_000.0));
        assert!(!r.busy_at(1_000.0 + 31_000.0));
    }

    #[test]
    fn a_slow_read_still_shows_when_live_polls_follow_it() {
        // Every read takes over 30 s: the polls after it ask the same range,
        // so the slow answer is still the page's to show.
        let mut r = HistReads::default();
        let slow = r.start_at(0.0);
        assert!(!r.busy_at(31_000.0));
        let poll = r.poll_at(31_000.0);
        assert!(r.done(slow));
        assert!(r.done(poll));
        // A choice made since (a range, a zoom) still drops an older answer.
        let year = r.start_at(40_000.0);
        let five = r.start_at(41_000.0);
        assert!(!r.done(year));
        assert!(r.done(five));
    }

    #[test]
    fn device_names_compare_case_aside() {
        assert!(same_name("Stage-1", "stage-1"));
        assert!(!same_name("stage-1", "stage-2"));
    }

    #[test]
    fn only_the_latest_read_may_show_and_a_live_poll_waits_for_it() {
        // A slow 1 y read answered after a newer 5 min read must not replace it.
        let mut r = HistReads::default();
        let year = r.start();
        let five = r.start();
        assert!(!r.done(year));
        // A live poll does not start while a read runs: a read slower than
        // the poll still gets shown.
        assert!(r.busy());
        assert!(r.done(five));
        assert!(!r.busy());
    }

    #[test]
    fn sparklines_break_at_gaps_and_scale_to_the_latency_at_least() {
        assert_eq!(
            spark_path(&[Some(0), Some(500), Some(1000)], 100.0, 10.0, 1000),
            "M0.0,10.0 L50.0,5.0 L100.0,0.0"
        );
        assert_eq!(
            spark_path(&[Some(500), None, Some(500)], 100.0, 10.0, 1000),
            "M0.0,5.0 M100.0,5.0"
        );
        // A peak past the latency raises the top.
        assert_eq!(
            spark_path(&[Some(2000), Some(1000)], 10.0, 10.0, 1000),
            "M0.0,0.0 L10.0,5.0"
        );
        assert_eq!(spark_path(&[None, None], 10.0, 10.0, 1000), "");
    }

    #[test]
    fn over_text_names_the_unit() {
        assert_eq!(over_text(3, 1), "3 s");
        assert_eq!(over_text(3, 60), "3 min");
        assert_eq!(over_text(3, 3600), "3 h");
        assert_eq!(source_of(&FlowHistory::default()), "?");
    }
}
