//! The video network reader (dcontroller #124 phase 1): camera-box's video
//! nodes (camboxes, the OBS boxes), found through the discovery URL the
//! box's config names (`video_nodes_url`, a site fact), each asked its
//! `GET` every [`READ_EVERY`]. The contract is camera-box's (#1540,
//! schema 1): every connection's counters are cumulative since its
//! `counters_since` within the node's `run_id`; the reader stores what each
//! read added, so a restart or a reconnect counts its new values from zero.
//! A loss is lost frames, lost JPEG XS slices and Dante receive holes;
//! concealed slices count as lost too.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use dcontroller_api as api;
use serde::Deserialize;
use tracing::{info, warn};

/// How often every node is asked (and its connections stored).
pub const READ_EVERY: Duration = Duration::from_secs(10);
/// How often the node list is read again.
pub const DISCOVER_EVERY: Duration = Duration::from_secs(60);
/// How long one ask waits.
pub const WAIT: Duration = Duration::from_secs(2);
/// Unanswered asks in a row after which a node is taken as silent.
pub const MISSES: u32 = 3;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Listed {
    pub name: String,
    #[serde(default)]
    pub kind: String,
    pub url: String,
}

#[derive(Deserialize)]
struct Discovery {
    #[serde(default)]
    schema: Option<u64>,
    #[serde(default)]
    nodes: Vec<Listed>,
}

/// A text field; `null` reads as empty, as a missing field does
/// (camera-box gives an NDI output's `sink` as `null`).
fn text<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.unwrap_or_default())
}

/// One connection as a node's read gives it.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct ConnRead {
    pub id: String,
    #[serde(default, deserialize_with = "text")]
    pub source: String,
    #[serde(default, deserialize_with = "text")]
    pub sink: String,
    #[serde(default, deserialize_with = "text")]
    pub sink_input: String,
    #[serde(default, deserialize_with = "text")]
    pub kind: String,
    #[serde(default, deserialize_with = "text")]
    pub direction: String,
    #[serde(default)]
    pub latency_ms: Option<f64>,
    #[serde(default)]
    pub frames_lost: u64,
    /// JPEG XS slices lost on the way (camera-box's OBS reads).
    #[serde(default)]
    pub slices_lost: u64,
    /// Dante receive holes (camera-box's OBS reads).
    #[serde(default)]
    pub rx_holes: u64,
    #[serde(default)]
    pub frames_duplicated: u64,
    #[serde(default)]
    pub frames_skipped: u64,
    #[serde(default)]
    pub slices_concealed: u64,
    #[serde(default, deserialize_with = "text")]
    pub counters_since: String,
    /// A JPEG XS link's quality in its node's newest 5 s window (#245,
    /// camera-box issue 1589): bits per pixel, frames per second, the
    /// node's own line for it, its health and what it finds wrong. Absent
    /// (or `null`) on other links and older nodes.
    #[serde(default)]
    pub bpp: Option<f64>,
    #[serde(default)]
    pub fps: Option<f64>,
    #[serde(default, deserialize_with = "text")]
    pub quality_detail: String,
    #[serde(default, deserialize_with = "text")]
    pub quality_health: String,
    #[serde(default, deserialize_with = "texts")]
    pub quality_problems: Vec<String>,
}

/// A list of texts; `null` reads as empty, and an item that is no text as
/// its JSON (a problem is said, never a read refused for it).
fn texts<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    Ok(Option::<Vec<serde_json::Value>>::deserialize(d)?
        .unwrap_or_default()
        .into_iter()
        .map(|v| match v {
            serde_json::Value::String(s) => s,
            other => other.to_string(),
        })
        .collect())
}

/// A text that is empty as none.
fn some(text: String) -> Option<String> {
    (!text.trim().is_empty()).then_some(text)
}

/// A node's read.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct NodeRead {
    #[serde(default)]
    pub schema: Option<u64>,
    #[serde(default, deserialize_with = "text")]
    pub run_id: String,
    /// A camera node's own counters (camera-box 1.8.19 on, cambox only):
    /// frames lost, dropped and corrupted at its capture, since
    /// `counters_since`.
    #[serde(default)]
    pub capture_lost: Option<u64>,
    #[serde(default)]
    pub capture_dropped: Option<u64>,
    #[serde(default)]
    pub capture_corrupted: Option<u64>,
    #[serde(default, deserialize_with = "text")]
    pub counters_since: String,
    #[serde(default)]
    pub connections: Vec<ConnRead>,
}

/// The id a camera node's own loss is stored under, next to its
/// connections in the history's `video` table (#124): one row per read,
/// as a connection's, so a cambox adds one row per read to its outputs'.
pub fn capture_id(node: &str) -> String {
    format!("capture:{node}")
}

/// A camera node's capture counters as one loss, or `None` when the node
/// counts none (an OBS box).
pub fn capture_of(n: &NodeRead) -> Option<Counters> {
    let all = [n.capture_lost, n.capture_dropped, n.capture_corrupted];
    if all.iter().all(Option::is_none) {
        return None;
    }
    Some(Counters {
        run_id: n.run_id.clone(),
        since: n.counters_since.clone(),
        lost: all.iter().map(|c| c.unwrap_or(0)).sum(),
        ..Counters::default()
    })
}

fn schema_ok(schema: Option<u64>) -> Result<(), String> {
    match schema {
        Some(n) if n > u64::from(api::VIDEO_SCHEMA) => Err(format!(
            "its read is schema {n}, newer than this dcontroller reads ({}): update dcontroller",
            api::VIDEO_SCHEMA
        )),
        _ => Ok(()),
    }
}

/// The node list; a newer schema is refused, not misread.
pub fn parse_discovery(body: &str) -> Result<Vec<Listed>, String> {
    let d: Discovery =
        serde_json::from_str(body).map_err(|e| format!("node list is no JSON: {e}"))?;
    schema_ok(d.schema)?;
    Ok(d.nodes)
}

/// A node's read; a newer schema is refused, not misread.
pub fn parse_node(body: &str) -> Result<NodeRead, String> {
    let n: NodeRead = serde_json::from_str(body).map_err(|e| format!("read is no JSON: {e}"))?;
    schema_ok(n.schema)?;
    Ok(n)
}

/// A connection's counters at a read, with what they count from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Counters {
    pub run_id: String,
    pub since: String,
    pub lost: u64,
    pub duplicated: u64,
    pub skipped: u64,
    pub concealed: u64,
}

impl Counters {
    pub fn of(run_id: &str, c: &ConnRead) -> Self {
        Counters {
            run_id: run_id.to_owned(),
            since: c.counters_since.clone(),
            lost: c.frames_lost + c.slices_lost + c.rx_holes,
            duplicated: c.frames_duplicated,
            skipped: c.frames_skipped,
            concealed: c.slices_concealed,
        }
    }
}

/// What `now` added since `before`: frames lost (concealed slices too),
/// duplicated, skipped. A new run or a reconnect (`counters_since`), or a
/// counter that fell, counts its new value from zero; the first read of a
/// connection adds nothing (what it counted came before dcontroller looked).
pub fn delta(before: Option<&Counters>, now: &Counters) -> (u64, u64, u64) {
    let Some(b) = before else {
        return (0, 0, 0);
    };
    let fresh = b.run_id != now.run_id || b.since != now.since;
    let d = |a: u64, z: u64| if fresh || z < a { z } else { z - a };
    (
        d(b.lost, now.lost) + d(b.concealed, now.concealed),
        d(b.duplicated, now.duplicated),
        d(b.skipped, now.skipped),
    )
}

/// A connection as last read, and when.
#[derive(Debug, Clone)]
pub struct Seen {
    pub node: String,
    pub conn: ConnRead,
    pub at: Instant,
}

/// What the reader last saw: the discovery's error, the nodes with when
/// each last answered, every connection by id.
#[derive(Debug, Default)]
pub struct State {
    pub discovery_error: Option<String>,
    pub nodes: Vec<(api::VideoNode, Option<Instant>)>,
    pub conns: HashMap<String, Seen>,
    /// Each listed node's name and the host of its URL: the switch
    /// ports name a device by its address with it (#215).
    pub hosts: Vec<(String, String)>,
}

/// The host of `url` (`http://10.77.9.62:8899/video.json` → `10.77.9.62`).
pub fn url_host(url: &str) -> Option<&str> {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let netloc = rest.split('/').next()?;
    let host = netloc.rsplit_once(':').map_or(netloc, |(h, _)| h);
    (!host.is_empty()).then_some(host)
}

pub type Latest = Arc<RwLock<State>>;

/// A node's connections are those of its last answer (6.12: strih-snv's
/// OBS dropped cam1/4/6/7, and the Map kept their lines): what `node` no
/// longer reports goes.
fn keep_reported(conns: &mut HashMap<String, Seen>, node: &str, ids: &[&str]) {
    conns.retain(|id, s| {
        let keep = s.node != node || ids.contains(&id.as_str());
        if !keep {
            info!(node = %node, conn = %id, "video: connection no longer reported");
        }
        keep
    });
}

/// A node off the list has no connections.
fn keep_listed(conns: &mut HashMap<String, Seen>, nodes: &[&str]) {
    conns.retain(|id, s| {
        let keep = nodes.contains(&s.node.as_str());
        if !keep {
            info!(node = %s.node, conn = %id, "video: node off the list, connection gone");
        }
        keep
    });
}

fn ask(agent: &ureq::Agent, url: &str) -> Result<String, String> {
    agent
        .get(url)
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(code, _) => format!("HTTP {code}"),
            ureq::Error::Transport(t) => {
                let cause = std::error::Error::source(&t).map(|s| format!(": {s}"));
                format!(
                    "{}{}{}",
                    t.kind(),
                    t.message().map_or_else(String::new, |m| format!(": {m}")),
                    cause.unwrap_or_default()
                )
            }
        })?
        .into_string()
        .map_err(|e| format!("not read: {e}"))
}

/// Starts the reader; nothing runs without a discovery URL.
pub fn start(
    url: Option<String>,
    latest: Latest,
    history: Arc<crate::history::Store>,
    stop: Arc<AtomicBool>,
) {
    let Some(url) = url.filter(|u| !u.trim().is_empty()) else {
        info!("video: no node list configured (`video_nodes_url`), none asked");
        return;
    };
    info!(url = %url, "video: reading the video nodes");
    std::thread::Builder::new()
        .name("video".into())
        .spawn(move || run(&url, &latest, &history, &stop))
        .expect("spawn the video reader");
}

fn run(url: &str, latest: &Latest, history: &crate::history::Store, stop: &AtomicBool) {
    let agent = ureq::AgentBuilder::new().timeout(WAIT).build();
    let mut listed: Vec<Listed> = Vec::new();
    let mut discovered: Option<Instant> = None;
    let mut counters: HashMap<String, Counters> = HashMap::new();
    let mut misses: HashMap<String, u32> = HashMap::new();
    while !stop.load(Ordering::Relaxed) {
        // An unread list is asked again on the next round, not a minute on.
        let unread = latest
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .discovery_error
            .is_some();
        if unread || discovered.is_none_or(|t| t.elapsed() >= DISCOVER_EVERY) {
            discovered = Some(Instant::now());
            let read = ask(&agent, url).and_then(|b| parse_discovery(&b));
            let mut st = latest.write().unwrap_or_else(|e| e.into_inner());
            match read {
                Ok(nodes) => {
                    if nodes != listed {
                        info!(nodes = nodes.len(), "video: node list read");
                    }
                    st.discovery_error = None;
                    // Nodes keep their last state across a re-read.
                    st.nodes = nodes
                        .iter()
                        .map(|l| {
                            st.nodes
                                .iter()
                                .find(|(n, _)| n.name == l.name)
                                .cloned()
                                .unwrap_or_else(|| {
                                    (
                                        api::VideoNode {
                                            name: l.name.clone(),
                                            kind: l.kind.clone(),
                                            age_s: None,
                                            error: Some("not asked yet".into()),
                                            capture: None,
                                        },
                                        None,
                                    )
                                })
                        })
                        .collect();
                    let names: Vec<&str> = nodes.iter().map(|l| l.name.as_str()).collect();
                    keep_listed(&mut st.conns, &names);
                    st.hosts = nodes
                        .iter()
                        .filter_map(|l| url_host(&l.url).map(|h| (l.name.clone(), h.to_owned())))
                        .collect();
                    listed = nodes;
                }
                Err(e) => {
                    if st.discovery_error.as_deref() != Some(e.as_str()) {
                        warn!(url = %url, error = %e, "video: node list not read");
                    }
                    st.discovery_error = Some(e);
                }
            }
        }
        let t = crate::history::unix_now();
        for l in &listed {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let read = ask(&agent, &l.url).and_then(|b| parse_node(&b));
            let mut st = latest.write().unwrap_or_else(|e| e.into_inner());
            let Some(slot) = st.nodes.iter().position(|(n, _)| n.name == l.name) else {
                continue;
            };
            match read {
                Ok(r) => {
                    let was = st.nodes[slot].0.error.take();
                    if was.is_some() {
                        info!(node = %l.name, "video: node answers");
                    }
                    st.nodes[slot].1 = Some(Instant::now());
                    misses.insert(l.name.clone(), 0);
                    // The camera's own loss, stored like a connection's;
                    // the node counts one only while its read carries it
                    // (the report fills in the windows).
                    let capture = capture_of(&r);
                    st.nodes[slot].0.capture =
                        capture.as_ref().map(|_| api::VideoCapture::default());
                    if let Some(now) = capture {
                        let id = capture_id(&l.name);
                        let (lost, _, _) = delta(counters.get(&id), &now);
                        counters.insert(id.clone(), now);
                        let p = api::VideoPoint {
                            t,
                            lost,
                            ..api::VideoPoint::default()
                        };
                        if let Err(e) = history.add_video(&id, &p) {
                            warn!(node = %l.name, error = %e, "video: capture loss not stored");
                        }
                        if lost > 0 {
                            warn!(node = %l.name, lost, "video: frames lost at capture");
                        }
                    }
                    let ids: Vec<String> = r.connections.iter().map(|c| c.id.clone()).collect();
                    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
                    keep_reported(&mut st.conns, &l.name, &ids);
                    for c in r.connections {
                        let now = Counters::of(&r.run_id, &c);
                        let (lost, duplicated, skipped) = delta(counters.get(&c.id), &now);
                        counters.insert(c.id.clone(), now);
                        let p = api::VideoPoint {
                            t,
                            latency_ms: c.latency_ms,
                            lost,
                            duplicated,
                            skipped,
                        };
                        if let Err(e) = history.add_video(&c.id, &p) {
                            warn!(conn = %c.id, error = %e, "video: read not stored");
                        }
                        if lost > 0 {
                            warn!(conn = %c.id, lost, "video: frames lost");
                        }
                        // A JPEG XS link's quality, said when its health
                        // moves (#245): its node judges it every 5 s.
                        let was = st.conns.get(&c.id).map(|s| s.conn.quality_health.as_str());
                        if !c.quality_health.is_empty() && was != Some(c.quality_health.as_str()) {
                            let problems = c.quality_problems.join("; ");
                            if c.quality_health == "ok" {
                                info!(conn = %c.id, detail = %c.quality_detail, "video: quality ok");
                            } else {
                                warn!(conn = %c.id, health = %c.quality_health, detail = %c.quality_detail, problems = %problems, "video: quality in trouble");
                            }
                        }
                        st.conns.insert(
                            c.id.clone(),
                            Seen {
                                node: l.name.clone(),
                                conn: c,
                                at: Instant::now(),
                            },
                        );
                    }
                }
                Err(e) => {
                    let m = misses.entry(l.name.clone()).or_insert(0);
                    *m += 1;
                    let (node, at) = &mut st.nodes[slot];
                    if (at.is_none() || *m >= MISSES) && node.error.as_deref() != Some(e.as_str()) {
                        warn!(node = %l.name, error = %e, "video: node does not answer");
                        node.error = Some(e);
                    }
                }
            }
        }
        let until = Instant::now() + READ_EVERY;
        while Instant::now() < until && !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// The report `GET /api/video` gives: the nodes and each connection seen,
/// with its windows from the history store.
pub fn report(
    latest: &Latest,
    history: &crate::history::Store,
    now: i64,
) -> Result<api::VideoReport, String> {
    let (discovery_error, mut nodes, seen): (Option<String>, Vec<api::VideoNode>, Vec<Seen>) = {
        let st = latest.read().unwrap_or_else(|e| e.into_inner());
        (
            st.discovery_error.clone(),
            st.nodes
                .iter()
                .map(|(n, at)| api::VideoNode {
                    age_s: at.map(|a| i64::try_from(a.elapsed().as_secs()).unwrap_or(i64::MAX)),
                    ..n.clone()
                })
                .collect(),
            st.conns.values().cloned().collect(),
        )
    };
    // A camera node's own loss, from what was stored of it.
    for n in &mut nodes {
        if n.capture.is_some() {
            let w = history.video_windows(&capture_id(&n.name), now)?;
            n.capture = Some(api::VideoCapture {
                lost_5m: w[0].0,
                lost_1h: w[1].0,
                lost_3h: w[2].0,
                lost_6h: w[3].0,
            });
        }
    }
    let mut connections = Vec::with_capacity(seen.len());
    for s in seen {
        let w = history.video_windows(&s.conn.id, now)?;
        connections.push(api::VideoConn {
            id: s.conn.id.clone(),
            node: s.node,
            source: s.conn.source,
            sink: s.conn.sink,
            sink_input: s.conn.sink_input,
            kind: s.conn.kind,
            direction: s.conn.direction,
            latency_ms: s.conn.latency_ms,
            lost_5m: w[0].0,
            duplicated_5m: w[0].1,
            skipped_5m: w[0].2,
            lost_1h: w[1].0,
            duplicated_1h: w[1].1,
            skipped_1h: w[1].2,
            lost_3h: w[2].0,
            duplicated_3h: w[2].1,
            skipped_3h: w[2].2,
            lost_6h: w[3].0,
            duplicated_6h: w[3].1,
            skipped_6h: w[3].2,
            spark: history.video_spark(&s.conn.id, now)?,
            age_s: Some(i64::try_from(s.at.elapsed().as_secs()).unwrap_or(i64::MAX)),
            bpp: s.conn.bpp,
            fps: s.conn.fps,
            quality_detail: some(s.conn.quality_detail),
            quality_health: some(s.conn.quality_health),
            quality_problems: s.conn.quality_problems,
        });
    }
    connections.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(api::VideoReport {
        now,
        discovery_error,
        nodes,
        connections,
        left_out: history.left_out()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nodes_url_gives_its_host() {
        assert_eq!(
            url_host("http://10.77.9.62:8899/video.json"),
            Some("10.77.9.62")
        );
        assert_eq!(url_host("http://strih.lan/video.json"), Some("strih.lan"));
        assert_eq!(url_host("http:///x"), None);
    }

    #[test]
    fn a_connection_a_node_no_longer_reports_leaves_the_report() {
        let seen = |node: &str, id: &str| {
            (
                id.to_owned(),
                Seen {
                    node: node.into(),
                    conn: ConnRead {
                        id: id.into(),
                        ..ConnRead::default()
                    },
                    at: Instant::now(),
                },
            )
        };
        let mut conns: HashMap<String, Seen> = [
            seen("strih", "cam1"),
            seen("strih", "cam2"),
            seen("stream", "pgm"),
            seen("cam9", "cam9-out"),
        ]
        .into_iter()
        .collect();
        // strih answers without cam1: only its own connections move.
        keep_reported(&mut conns, "strih", &["cam2", "new"]);
        let mut ids: Vec<&str> = conns.keys().map(String::as_str).collect();
        ids.sort_unstable();
        assert_eq!(ids, ["cam2", "cam9-out", "pgm"]);
        // cam9 leaves the node list: its connections go with it.
        keep_listed(&mut conns, &["strih", "stream"]);
        let mut ids: Vec<&str> = conns.keys().map(String::as_str).collect();
        ids.sort_unstable();
        assert_eq!(ids, ["cam2", "pgm"]);
    }

    const NODE: &str = r#"{"schema": 1, "node": "strih", "kind": "obs",
        "read_at": "2026-11-20T09:30:05Z", "run_start": "2026-11-20T02:49:10Z",
        "run_id": "boot:1",
        "connections": [{"id": "jxs:cam3->strih:in", "source": "cam3", "sink": "strih",
            "sink_input": "JXS cam3 src", "kind": "jxs", "direction": "in",
            "latency_ms": 41.0, "frames_received": 98765, "frames_lost": 2,
            "frames_duplicated": 4, "frames_skipped": 1, "slices_lost": 0,
            "slices_concealed": 3, "relocks": 0, "decoder_opens": 1,
            "counters_since": "2026-11-20T02:49:12Z", "something_new": true}]}"#;

    #[test]
    fn a_node_list_and_a_nodes_read_parse_and_a_newer_schema_is_refused() {
        let l = parse_discovery(
            r#"{"schema": 1, "venue": "x", "nodes": [{"name": "cam2", "kind": "cambox", "url": "http://h:1/video.json"}]}"#,
        )
        .unwrap();
        assert_eq!(
            l[0],
            Listed {
                name: "cam2".into(),
                kind: "cambox".into(),
                url: "http://h:1/video.json".into()
            }
        );
        let e = parse_discovery(r#"{"schema": 2, "nodes": []}"#).unwrap_err();
        assert!(
            e.contains("schema 2, newer than this dcontroller reads (1)"),
            "{e}"
        );
        let n = parse_node(NODE).unwrap();
        assert_eq!(n.run_id, "boot:1");
        let c = &n.connections[0];
        assert_eq!(
            (c.source.as_str(), c.sink.as_str(), c.kind.as_str()),
            ("cam3", "strih", "jxs")
        );
        assert_eq!(
            (c.latency_ms, c.frames_lost, c.slices_concealed),
            (Some(41.0), 2, 3)
        );
        assert!(parse_node(&NODE.replace(r#""schema": 1"#, r#""schema": 3"#)).is_err());
        assert!(parse_node("not json").is_err());
    }

    /// An OBS box's read as camera-box serves it (strih-snv, 27.11.2026):
    /// a JPEG XS input names its loss in lost slices, a Dante input in
    /// receive holes; neither carries `frames_lost`.
    const OBS: &str = r#"{"schema": 1, "node": "strih-snv", "kind": "obs",
        "read_at": "2026-11-27T15:10:30+01:00", "run_start": "2026-11-27T11:17:16+01:00",
        "run_id": "2026-11-27 11-17-16.txt",
        "connections": [
          {"id": "jxs:strih-snv:JXS cam2 src", "sink": "strih-snv", "sink_input": "JXS cam2 src",
           "kind": "jxs", "direction": "in", "counters_since": "2026-11-27T11:17:22.633+01:00",
           "source": "cam2", "jxs_frames": 419601, "jxs_lost_slices": 61, "jxs_concealed": 1,
           "received": 419567, "underruns": 100, "relocks": 0, "latency_ms": 36,
           "frames_received": 419567, "frames_duplicated": 100, "slices_lost": 61,
           "slices_concealed": 1},
          {"id": "dante:strih-snv:mix", "sink": "strih-snv", "sink_input": "mix",
           "kind": "dante", "direction": "in", "counters_since": "2026-11-27T11:17:22.700+01:00",
           "rx_packets": 1000, "rx_gaps": 2, "rx_holes": 5, "rx_loss": 0.5}]}"#;

    #[test]
    fn an_obs_read_counts_lost_slices_and_dante_holes_as_lost() {
        let n = parse_node(OBS).unwrap();
        let jxs = Counters::of(&n.run_id, &n.connections[0]);
        assert_eq!((jxs.lost, jxs.duplicated, jxs.concealed), (61, 100, 1));
        assert_eq!(n.connections[0].latency_ms, Some(36.0));
        let dante = Counters::of(&n.run_id, &n.connections[1]);
        assert_eq!(dante.lost, 5);
    }

    /// A cambox's read as camera-box 1.8.19 serves it (cam2, 27.11.2026):
    /// its NDI output has no sink, given as `null`, not left out.
    const CAM: &str = r#"{"capture_corrupted":0,"capture_dropped":0,"capture_frames":176768,
        "capture_lost":169,"connections":[{"counters_since":"2026-11-27T18:58:29Z",
        "direction":"out","frames_duplicated":195,"frames_sent":176937,"frames_skipped":26,
        "id":"ndi:cam2->usb","kind":"ndi","latency_ms":null,"sink":null,"sink_input":null,
        "source":"cam2","stream_name":"usb"},{"bpp":4,"connected":true,
        "counters_since":"2026-11-27T18:58:30Z","direction":"out","frames_sent":88467,
        "id":"jxs:cam2->10.77.9.202:7002","kind":"jxs","latency_ms":15.969,
        "sink":"10.77.9.202:7002","sink_input":null,"source":"cam2","stream_name":null}],
        "counters_since":"2026-11-27T18:58:29Z","kind":"cambox","node":"cam2",
        "read_at":"2026-11-27T19:47:42Z","run_id":"7ccc8e30:8366881",
        "run_start":"2026-11-27T18:58:29Z","schema":1,"version":"1.8.19"}"#;

    #[test]
    fn a_cambox_read_with_null_fields_parses() {
        let n = parse_node(CAM).unwrap();
        let ndi = &n.connections[0];
        assert_eq!((ndi.sink.as_str(), ndi.sink_input.as_str()), ("", ""));
        assert_eq!(Counters::of(&n.run_id, ndi).skipped, 26);
        let jxs = &n.connections[1];
        assert_eq!(jxs.sink, "10.77.9.202:7002");
        assert_eq!(jxs.latency_ms, Some(15.969));
    }

    /// An OBS box's JPEG XS records with their quality (#245, camera-box
    /// issue 1589, as strih-snv serves it since 11.12.2026): an input at
    /// its receiver's cap, the program output stepping its bpp itself, and
    /// a record whose quality fields are `null`.
    const QUALITY: &str = r#"{"schema": 1, "node": "strih-snv", "kind": "obs", "run_id": "r1",
        "connections": [
          {"id": "jxs:strih-snv:JXS cam1 src", "source": "cam1", "sink": "strih-snv",
           "sink_input": "JXS cam1 src", "kind": "jxs", "direction": "in", "latency_ms": 36,
           "bpp": 4, "fps": 30.0, "bpp_cap": 4, "quality_at": "2026-12-11T22:10:05+01:00",
           "quality_detail": "4 bpp (cap 4) · 30.0 fps · lost 0/5 s",
           "quality_health": "ok", "quality_problems": []},
          {"id": "jxs:strih-snv:program", "source": "strih-snv", "sink": "stream-snv",
           "kind": "jxs", "direction": "out", "bpp": 8, "fps": 26.5, "bpp_auto": true,
           "encode_ms_avg": 28.2, "encode_ms_max": 33.4,
           "quality_detail": "8 bpp (auto) · 26.5 fps · encode 28.2/33.4 ms · dropped 0/5 s",
           "quality_health": "warn", "quality_problems": ["26.5 fps, under 27", 5]},
          {"id": "jxs:strih-snv:JXS cam3 src", "sink": "strih-snv", "kind": "jxs",
           "direction": "in", "bpp": null, "fps": null, "bpp_cap": null,
           "quality_detail": null, "quality_health": null, "quality_problems": null}]}"#;

    #[test]
    fn a_jpeg_xs_links_quality_is_read_with_nulls_and_without() {
        let n = parse_node(QUALITY).unwrap();
        let cam = &n.connections[0];
        assert_eq!((cam.bpp, cam.fps), (Some(4.0), Some(30.0)));
        assert_eq!(cam.quality_detail, "4 bpp (cap 4) · 30.0 fps · lost 0/5 s");
        assert_eq!(cam.quality_health, "ok");
        assert!(cam.quality_problems.is_empty());
        let pgm = &n.connections[1];
        assert_eq!((pgm.bpp, pgm.fps), (Some(8.0), Some(26.5)));
        assert_eq!(pgm.quality_health, "warn");
        // An item that is no text is said as its JSON, not a refused read.
        assert_eq!(pgm.quality_problems, ["26.5 fps, under 27", "5"]);
        let nulls = &n.connections[2];
        assert_eq!((nulls.bpp, nulls.fps), (None, None));
        assert_eq!(
            (nulls.quality_detail.as_str(), nulls.quality_health.as_str()),
            ("", "")
        );
        assert!(nulls.quality_problems.is_empty());
        // An older node, or a link of another kind: none of them.
        for c in parse_node(OBS)
            .unwrap()
            .connections
            .iter()
            .chain(&parse_node(CAM).unwrap().connections)
        {
            assert_eq!((c.fps, c.quality_health.as_str()), (None, ""), "{}", c.id);
            assert!(c.quality_detail.is_empty() && c.quality_problems.is_empty());
        }
        // camera-box 1.8.19's cambox gives a JPEG XS output's bpp alone.
        assert_eq!(parse_node(CAM).unwrap().connections[1].bpp, Some(4.0));
    }

    #[test]
    fn the_report_gives_each_link_its_quality_and_none_without() {
        let history = crate::history::Store::memory().unwrap();
        let latest: Latest = Arc::default();
        for c in parse_node(QUALITY).unwrap().connections {
            latest.write().unwrap().conns.insert(
                c.id.clone(),
                Seen {
                    node: "strih-snv".into(),
                    conn: c,
                    at: Instant::now(),
                },
            );
        }
        let r = report(&latest, &history, 1_800_000_000).unwrap();
        let by = |id: &str| r.connections.iter().find(|c| c.id == id).unwrap();
        let cam = by("jxs:strih-snv:JXS cam1 src");
        assert_eq!((cam.bpp, cam.fps), (Some(4.0), Some(30.0)));
        assert_eq!(
            cam.quality_detail.as_deref(),
            Some("4 bpp (cap 4) · 30.0 fps · lost 0/5 s")
        );
        assert_eq!(cam.quality_health.as_deref(), Some("ok"));
        let pgm = by("jxs:strih-snv:program");
        assert_eq!(pgm.quality_health.as_deref(), Some("warn"));
        assert_eq!(pgm.quality_problems, ["26.5 fps, under 27", "5"]);
        // Null fields are none, never an empty text.
        let nulls = by("jxs:strih-snv:JXS cam3 src");
        assert_eq!(
            (nulls.bpp, &nulls.quality_detail, &nulls.quality_health),
            (None, &None, &None)
        );
        assert!(nulls.quality_problems.is_empty());
        // The API's answer reads back the same, and an older server's
        // answer (no quality fields) reads as none.
        let json = serde_json::to_string(cam).unwrap();
        assert_eq!(&serde_json::from_str::<api::VideoConn>(&json).unwrap(), cam);
        let mut old = serde_json::to_value(cam).unwrap();
        for k in [
            "bpp",
            "fps",
            "quality_detail",
            "quality_health",
            "quality_problems",
        ] {
            old.as_object_mut().unwrap().remove(k);
        }
        let old: api::VideoConn = serde_json::from_value(old).unwrap();
        assert_eq!((old.bpp, old.quality_health), (None, None));
        assert!(old.quality_problems.is_empty());
    }

    #[test]
    fn a_cambox_reads_its_capture_loss_and_an_obs_box_has_none() {
        let n = parse_node(CAM).unwrap();
        let c = capture_of(&n).unwrap();
        // capture_lost 169 + capture_dropped 0 + capture_corrupted 0.
        assert_eq!(
            (c.run_id.as_str(), c.since.as_str(), c.lost),
            ("7ccc8e30:8366881", "2026-11-27T18:58:29Z", 169)
        );
        let more = parse_node(
            &CAM.replace(r#""capture_dropped":0"#, r#""capture_dropped":6"#)
                .replace(r#""capture_corrupted":0"#, r#""capture_corrupted":7"#),
        )
        .unwrap();
        let after = capture_of(&more).unwrap();
        assert_eq!(after.lost, 182);
        // Only what the read added counts, as for a connection.
        assert_eq!(delta(Some(&c), &after), (13, 0, 0));
        assert_eq!(capture_of(&parse_node(OBS).unwrap()), None);
        assert_eq!(capture_id("cam2"), "capture:cam2");
    }

    #[test]
    fn the_report_gives_a_camera_its_capture_loss_by_window() {
        let history = crate::history::Store::memory().unwrap();
        let now = 1_800_000_000;
        let p = |t, lost| api::VideoPoint {
            t,
            lost,
            ..api::VideoPoint::default()
        };
        history
            .add_video(&capture_id("cam2"), &p(now - 60, 3))
            .unwrap();
        history
            .add_video(&capture_id("cam2"), &p(now - 1800, 4))
            .unwrap();
        history
            .add_video(&capture_id("cam2"), &p(now - 7200, 5))
            .unwrap();
        // Older than the Map's longest window (#200): in no figure.
        history
            .add_video(&capture_id("cam2"), &p(now - 7 * 3600, 6))
            .unwrap();
        let node = |name: &str, capture| {
            (
                api::VideoNode {
                    name: name.into(),
                    kind: "cambox".into(),
                    capture,
                    ..api::VideoNode::default()
                },
                None,
            )
        };
        let latest: Latest = Arc::default();
        latest.write().unwrap().nodes = vec![
            node("cam2", Some(api::VideoCapture::default())),
            node("strih", None),
        ];
        let r = report(&latest, &history, now).unwrap();
        assert_eq!(
            r.nodes[0].capture,
            Some(api::VideoCapture {
                lost_5m: 3,
                lost_1h: 7,
                lost_3h: 12,
                lost_6h: 12
            })
        );
        assert_eq!(r.nodes[1].capture, None);
    }

    #[test]
    fn a_reads_frames_are_what_it_added_and_a_restart_counts_from_zero() {
        let c = |run: &str, since: &str, lost, dup, skip, conc| Counters {
            run_id: run.into(),
            since: since.into(),
            lost,
            duplicated: dup,
            skipped: skip,
            concealed: conc,
        };
        let a = c("r1", "s1", 2, 4, 1, 3);
        // The first read: what it counted came before.
        assert_eq!(delta(None, &a), (0, 0, 0));
        assert_eq!(delta(Some(&a), &c("r1", "s1", 5, 4, 2, 3)), (3, 0, 1));
        // Concealed slices are a loss too.
        assert_eq!(delta(Some(&a), &c("r1", "s1", 2, 4, 1, 7)), (4, 0, 0));
        // A node restart, a reconnect, or a counter that fell: from zero.
        assert_eq!(delta(Some(&a), &c("r2", "s1", 1, 0, 0, 0)), (1, 0, 0));
        assert_eq!(delta(Some(&a), &c("r1", "s2", 0, 2, 0, 0)), (0, 2, 0));
        assert_eq!(delta(Some(&a), &c("r1", "s1", 1, 4, 1, 3)), (1, 0, 0));
    }
}
