//! The dsync service reader (dcontroller #124): the PCs' dsync clock
//! services, named in the box's config (`dsync_nodes`, site facts stay on
//! the box), asked `GET /status` over the LAN every [`READ_EVERY`] and kept
//! as the newest answer per node for `GET /api/clocks`.
//!
//! dsync's contract is additive: only the health fields it names are read
//! (phase error, lock, mode, the last PTP packet's age, the grandmaster,
//! drift, the clock alarm, the fallback role). `offset_ns` and `settled`
//! are never read: dsync says they are no measure of health.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use dcontroller_api as api;
use serde_json::Value;
use tracing::{info, warn};

/// How often every node is asked.
pub const READ_EVERY: Duration = Duration::from_secs(5);
/// How long one ask waits.
pub const WAIT: Duration = Duration::from_secs(2);
/// Unanswered asks in a row after which an answering node is taken as
/// silent (one lost ask is no outage).
pub const MISSES: u32 = 3;
/// How often every node's state is stored for its chart (#124 2c), as the
/// bridge's figures.
pub const STORE_EVERY: i64 = 10;
/// dsync's status port, when the config names a host alone.
pub const PORT: u16 = 8898;

/// The newest read per configured node, in the config's order, and when
/// it last answered.
pub type Latest = Arc<RwLock<Vec<(api::DsyncNode, Option<Instant>)>>>;

/// A config entry as its address and whether it may be off: a trailing `?`
/// marks a travelling node (a laptop), which is no alarm while it is away.
pub fn named(entry: &str) -> (String, bool) {
    let entry = entry.trim();
    match entry.strip_suffix('?') {
        Some(name) => (address(name), true),
        None => (address(entry), false),
    }
}

/// `name` as `host:port` (dsync's port when it names none).
pub fn address(name: &str) -> String {
    let name = name.trim();
    if name
        .rsplit_once(':')
        .is_some_and(|(_, p)| p.parse::<u16>().is_ok())
    {
        name.to_owned()
    } else {
        format!("{name}:{PORT}")
    }
}

/// A grandmaster id as dsync gives it (six bytes, or text) as a MAC.
fn gm(v: &Value) -> Option<String> {
    match v {
        Value::Array(bytes) if !bytes.is_empty() => Some(
            bytes
                .iter()
                .map(|b| format!("{:02x}", b.as_u64().unwrap_or(0) & 0xff))
                .collect::<Vec<_>>()
                .join(":"),
        ),
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

/// A status body as the API gives it; `Err` when it is no JSON object.
pub fn parse(node: &str, body: &str) -> Result<api::DsyncNode, String> {
    let v: Value = serde_json::from_str(body).map_err(|e| format!("status is no JSON: {e}"))?;
    let o = v.as_object().ok_or("status is no JSON object")?;
    let text = |k: &str| match o.get(k) {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    };
    let num = |k: &str| o.get(k).and_then(Value::as_f64);
    // A newer contract is not read field by field: what its fields mean
    // may have changed (#124). The node is named with its schema only.
    let schema = o
        .get("schema")
        .and_then(Value::as_u64)
        .map(|n| u32::try_from(n).unwrap_or(u32::MAX));
    if let Some(n) = schema.filter(|n| *n > api::DSYNC_SCHEMA) {
        return Ok(api::DsyncNode {
            node: node.to_owned(),
            age_s: Some(0),
            version: text("version"),
            schema: Some(n),
            ..api::DsyncNode::default()
        });
    }
    let alarm = o
        .get("clock_alarm")
        .and_then(Value::as_object)
        .and_then(|a| {
            a.get("active")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                .then(|| {
                    a.get("reason")
                        .and_then(Value::as_str)
                        .filter(|r| !r.is_empty())
                        .unwrap_or("active, no reason given")
                        .to_owned()
                })
        });
    Ok(api::DsyncNode {
        node: node.to_owned(),
        age_s: Some(0),
        error: None,
        version: text("version"),
        mode: text("mode"),
        ptp_phase_locked: o.get("ptp_phase_locked").and_then(Value::as_bool),
        ptp_phase_error_us: num("ptp_phase_error_us"),
        last_ptp_rx_age_s: num("last_ptp_rx_age_s"),
        ptp_rx_pps: num("ptp_rx_pps"),
        gm_uuid: o.get("gm_uuid").and_then(gm),
        gm_source_ip: text("gm_source_ip"),
        drift_ppm: num("drift_ppm"),
        fallback_role: text("fallback_role"),
        alarm,
        may_be_off: false,
        schema,
        unwell_ms: None,
    })
}

/// One ask: the node's status, or why there is none.
fn ask(agent: &ureq::Agent, node: &str) -> Result<api::DsyncNode, String> {
    let body = agent
        .get(&format!("http://{node}/status"))
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(code, _) => format!("HTTP {code}"),
            // Without the URL: the node is named next to it.
            ureq::Error::Transport(t) => crate::noanswer::words(&t),
        })?
        .into_string()
        .map_err(|e| format!("status not read: {e}"))?;
    parse(node, &body)
}

/// Every configured node, each with its answer's age. A node that stopped
/// answering keeps its last answer's fields with the error on top.
pub fn snapshot(latest: &Latest, now: Instant) -> Vec<api::DsyncNode> {
    latest
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|(n, at)| api::DsyncNode {
            age_s: at.map(|t| {
                i64::try_from(now.saturating_duration_since(t).as_secs()).unwrap_or(i64::MAX)
            }),
            unwell_ms: n.unwell_ms.map(crate::unwell::said),
            ..n.clone()
        })
        .collect()
}

/// A node's state as its chart stores it: an error on top is no answer
/// (one lost ask is none: [`take`] keeps the last answer until [`MISSES`]).
pub fn point_of(n: &api::DsyncNode, t: i64) -> api::DsyncPoint {
    api::DsyncPoint {
        t,
        answered: n.error.is_none(),
        locked: n.ptp_phase_locked,
        phase_error_us: n.ptp_phase_error_us,
        mode: n.mode.clone(),
    }
}

/// Starts the reader thread; nothing runs without configured nodes. Every
/// node's state goes to `history` every [`STORE_EVERY`] seconds.
pub fn start(
    nodes: &[String],
    latest: Latest,
    history: Arc<crate::history::Store>,
    stop: Arc<AtomicBool>,
) {
    let nodes: Vec<(String, bool)> = nodes.iter().map(|n| named(n)).collect();
    if nodes.is_empty() {
        info!("dsync: no service node configured (`dsync_nodes`), none asked");
        return;
    }
    info!(nodes = ?nodes, "dsync: asking the service nodes");
    *latest.write().unwrap_or_else(|e| e.into_inner()) = nodes
        .iter()
        .map(|(n, may_be_off)| {
            let mut n = api::DsyncNode {
                node: n.clone(),
                error: Some("not asked yet".to_owned()),
                may_be_off: *may_be_off,
                ..api::DsyncNode::default()
            };
            // Counted from here: a start puts no node in trouble at once.
            n.unwell_ms = crate::unwell::count(n.ill(), None, Duration::ZERO);
            (n, None)
        })
        .collect();
    let nodes: Vec<String> = nodes.into_iter().map(|(n, _)| n).collect();
    std::thread::Builder::new()
        .name("dsync".into())
        .spawn(move || run(&nodes, &latest, &history, &stop))
        .expect("spawn the dsync reader");
}

/// A name's addresses, looked up.
type Lookup = Arc<dyn Fn(&str) -> std::io::Result<Vec<std::net::SocketAddr>> + Send + Sync>;

/// The reader's name resolver: a name is looked up once and its addresses
/// kept, since a lookup on every ask (every 5 s per node) timed out now
/// and then on the LAN's DNS and read as a failed ask. A failed ask
/// forgets the name, so a node that moved is found again.
#[derive(Clone)]
pub struct Names {
    lookup: Lookup,
    kept: Arc<std::sync::Mutex<std::collections::HashMap<String, Vec<std::net::SocketAddr>>>>,
}

impl Default for Names {
    fn default() -> Self {
        Names {
            lookup: Arc::new(|netloc| {
                std::net::ToSocketAddrs::to_socket_addrs(netloc).map(Iterator::collect)
            }),
            kept: Arc::default(),
        }
    }
}

impl Names {
    /// Drops what is kept for `netloc`.
    pub fn forget(&self, netloc: &str) {
        self.kept
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(netloc);
    }
}

impl ureq::Resolver for Names {
    fn resolve(&self, netloc: &str) -> std::io::Result<Vec<std::net::SocketAddr>> {
        if let Some(found) = self
            .kept
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(netloc)
        {
            return Ok(found.clone());
        }
        let found = (self.lookup)(netloc)?;
        self.kept
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(netloc.to_owned(), found.clone());
        Ok(found)
    }
}

/// The HTTP client of the reader.
fn agent_with(names: Names) -> ureq::Agent {
    crate::noanswer::agent()
        .timeout(WAIT)
        .resolver(names)
        .build()
}

/// Whether a node's state changed between two reads: worth a log line.
pub fn turned(before: &api::DsyncNode, after: &api::DsyncNode) -> bool {
    // The state, not its wording: the reason carries the phase error,
    // which moves on every read.
    before.health().0 != after.health().0
}

/// Takes one ask's outcome into a node's slot: an answer replaces it; a
/// failed ask leaves the last answer's fields, and after [`MISSES`] in a
/// row puts the error over them.
pub fn take(
    slot: &mut api::DsyncNode,
    at: &mut Option<Instant>,
    misses: &mut u32,
    read: Result<api::DsyncNode, String>,
    now: Instant,
) {
    match read {
        Ok(n) => {
            // What the config says of the node stays.
            let may_be_off = slot.may_be_off;
            *slot = api::DsyncNode { may_be_off, ..n };
            *at = Some(now);
            *misses = 0;
        }
        Err(e) => {
            *misses += 1;
            // One lost ask is no outage: an answering node turns silent
            // after [`MISSES`] in a row; one that never answered says why
            // at once.
            if at.is_none() || *misses >= MISSES {
                slot.error = Some(e);
            }
        }
    }
}

/// A node's reads this far apart say nothing of the time between them:
/// three rounds with every one of `nodes` silent, asked one after another.
/// Less, and a rig that is off as a whole would start every count anew.
fn gap(nodes: usize) -> Duration {
    let waits =
        crate::noanswer::CONNECT_WAIT.saturating_mul(u32::try_from(nodes).unwrap_or(u32::MAX));
    READ_EVERY.saturating_add(waits).saturating_mul(3)
}

/// Counts for how long the node has been in trouble (#345), its newest
/// ask's outcome just taken in at `now` ([`take`]): `before` is its count
/// before that, `asked` when the ask before it was taken in.
fn counted(
    slot: &mut api::DsyncNode,
    before: Option<u64>,
    asked: &mut Option<Instant>,
    now: Instant,
    gap: Duration,
) {
    let ago = asked.map(|t| now.saturating_duration_since(t));
    slot.unwell_ms = crate::unwell::count(slot.ill(), ago.map(|ago| (before, ago)), gap);
    *asked = Some(now);
}

fn run(nodes: &[String], latest: &Latest, history: &crate::history::Store, stop: &AtomicBool) {
    let names = Names::default();
    let agent = agent_with(names.clone());
    let mut misses = vec![0u32; nodes.len()];
    let mut asked: Vec<Option<Instant>> = vec![None; nodes.len()];
    let mut stored = 0i64;
    while !stop.load(Ordering::Relaxed) {
        for (i, node) in nodes.iter().enumerate() {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let read = ask(&agent, node);
            if read.is_err() {
                // Looked up again on the next ask.
                names.forget(node);
            }
            let mut all = latest.write().unwrap_or_else(|e| e.into_inner());
            let Some((slot, at)) = all.get_mut(i) else {
                continue;
            };
            let was = slot.clone();
            let now = Instant::now();
            take(slot, at, &mut misses[i], read, now);
            counted(slot, was.unwell_ms, &mut asked[i], now, gap(nodes.len()));
            let after = slot.health();
            // A change of state is the event worth a line.
            if turned(&was, slot) {
                if after.0 == "ok" {
                    info!(node = %node, state = after.0, why = %after.1, "dsync: node state changed");
                } else {
                    warn!(node = %node, state = after.0, why = %after.1, "dsync: node state changed");
                }
            }
        }
        let now = crate::history::unix_now();
        if now - stored >= STORE_EVERY {
            stored = now;
            let all = latest.read().unwrap_or_else(|e| e.into_inner()).clone();
            for (n, _) in &all {
                if let Err(e) = history.add_dsync(&n.node, &point_of(n, now)) {
                    warn!(node = %n.node, error = %e, "dsync: state not stored");
                }
            }
        }
        let until = Instant::now() + READ_EVERY;
        while Instant::now() < until && !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATUS: &str = r#"{
        "schema": 1, "version": "0.9.4", "mode": "LOCK",
        "ptp_phase_error_us": 3.25, "ptp_phase_locked": true,
        "last_ptp_rx_age_s": 0.4, "ptp_rx_pps": 8.0,
        "gm_uuid": [0, 29, 193, 170, 187, 204], "gm_source_ip": "10.0.7.200",
        "drift_ppm": -1.75, "fallback_role": "none",
        "clock_alarm": {"active": false, "since": null, "reason": ""},
        "offset_ns": 123456789012, "settled": true, "something_new": [1, 2]
    }"#;

    #[test]
    fn a_nodes_stored_state_is_no_answer_while_an_error_is_on_top() {
        let n = parse("pc:8898", STATUS).unwrap();
        let p = point_of(&n, 100);
        assert_eq!(
            (
                p.t,
                p.answered,
                p.locked,
                p.phase_error_us,
                p.mode.as_deref()
            ),
            (100, true, Some(true), Some(3.25), Some("LOCK"))
        );
        assert!(!p.lost());
        let silent = api::DsyncNode {
            error: Some("no reply".into()),
            ..n
        };
        let p = point_of(&silent, 110);
        assert!(!p.answered);
        assert!(p.lost());
    }

    #[test]
    fn a_status_names_its_schema_and_a_newer_one_is_not_misread() {
        assert_eq!(parse("pc:8898", STATUS).unwrap().schema, Some(1));
        // An older dsync states none: read as before, named old.
        let old = STATUS.replace(r#""schema": 1, "#, "");
        let n = parse("pc:8898", &old).unwrap();
        assert_eq!(n.schema, None);
        assert_eq!(n.mode.as_deref(), Some("LOCK"));
        assert_eq!(n.health().0, "ok");
        // A newer one: none of its fields is taken, the node says why.
        let new = STATUS.replace(r#""schema": 1, "#, r#""schema": 2, "#);
        let n = parse("pc:8898", &new).unwrap();
        assert_eq!(n.schema, Some(2));
        assert_eq!(n.version.as_deref(), Some("0.9.4"));
        assert_eq!(
            (n.mode.as_deref(), n.ptp_phase_locked, n.ptp_phase_error_us),
            (None, None, None)
        );
        let (state, why) = n.health();
        assert_eq!(state, "bad");
        assert!(
            why.contains("schema 2, newer than this dcontroller reads (1)"),
            "{why}"
        );
    }

    #[test]
    fn a_status_reads_its_health_fields_and_nothing_else() {
        let n = parse("pc:8898", STATUS).unwrap();
        assert_eq!(n.node, "pc:8898");
        assert_eq!(
            (n.version.as_deref(), n.mode.as_deref()),
            (Some("0.9.4"), Some("LOCK"))
        );
        assert_eq!(
            (n.ptp_phase_locked, n.ptp_phase_error_us),
            (Some(true), Some(3.25))
        );
        assert_eq!((n.last_ptp_rx_age_s, n.ptp_rx_pps), (Some(0.4), Some(8.0)));
        assert_eq!(n.gm_uuid.as_deref(), Some("00:1d:c1:aa:bb:cc"));
        assert_eq!(n.gm_source_ip.as_deref(), Some("10.0.7.200"));
        assert_eq!(
            (n.drift_ppm, n.fallback_role.as_deref()),
            (Some(-1.75), Some("none"))
        );
        assert_eq!((n.alarm.clone(), n.error.clone()), (None, None));
        assert_eq!(n.health().0, "ok");
    }

    #[test]
    fn an_active_alarm_a_never_heard_ptp_and_a_bare_answer_read_as_they_are() {
        let n = parse(
            "pc:8898",
            r#"{"mode": "FALLBACK", "ptp_phase_locked": false, "last_ptp_rx_age_s": null,
                "gm_uuid": "", "clock_alarm": {"active": true, "since": "2026-11-19T01:00:00Z", "reason": "no PTP for 10 s"}}"#,
        )
        .unwrap();
        assert_eq!(n.alarm.as_deref(), Some("no PTP for 10 s"));
        assert_eq!((n.last_ptp_rx_age_s, n.gm_uuid.clone()), (None, None));
        assert_eq!(
            n.health(),
            ("bad", "clock alarm: no PTP for 10 s".to_owned())
        );
        // An answer with none of the fields is still an answer.
        let bare = parse("pc:8898", "{}").unwrap();
        assert_eq!(bare.health().0, "warn");
        assert!(parse("pc:8898", "<html>").is_err());
        assert!(parse("pc:8898", "[1]").is_err());
    }

    /// A node as dsync's own server behaves on some PCs: it answers one
    /// request and closes the connection without saying so.
    fn closing_server(answers: usize) -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        std::thread::spawn(move || {
            for _ in 0..answers {
                let Ok((mut c, _)) = listener.accept() else {
                    return;
                };
                let mut buf = [0u8; 2048];
                let _ = c.read(&mut buf);
                let body = STATUS.as_bytes();
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
                    body.len()
                );
                let _ = c.write_all(head.as_bytes());
                let _ = c.write_all(body);
                // Closed here, with no `Connection: close` sent.
            }
        });
        addr
    }

    #[test]
    fn a_node_that_closes_after_each_answer_is_read_every_time() {
        // Seen live: a node answering curl at once read "Network Error" on
        // every other ask (a kept connection the node had closed).
        let node = closing_server(3);
        let agent = agent_with(Names::default());
        for round in 1..=3 {
            let n = ask(&agent, &node).unwrap_or_else(|e| panic!("ask {round}: {e}"));
            assert_eq!(n.mode.as_deref(), Some("LOCK"), "ask {round}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn one_unanswered_ask_does_not_make_an_answering_node_silent() {
        // Seen live: about one ask in twenty to a healthy node fails with a
        // network error (the node serves one client at a time), and each
        // one turned the node red for five seconds.
        let now = Instant::now();
        let mut slot = parse("pc:8898", STATUS).unwrap();
        let (mut at, mut misses) = (Some(now), 0);
        for _ in 1..MISSES {
            take(
                &mut slot,
                &mut at,
                &mut misses,
                Err("Network Error".into()),
                now,
            );
            assert_eq!(slot.error, None, "still taken as answering");
            assert_eq!(slot.health().0, "ok");
        }
        take(
            &mut slot,
            &mut at,
            &mut misses,
            Err("Network Error".into()),
            now,
        );
        assert_eq!(slot.error.as_deref(), Some("Network Error"));
        // An answer clears it and the count.
        take(
            &mut slot,
            &mut at,
            &mut misses,
            parse("pc:8898", STATUS),
            now,
        );
        assert_eq!((slot.error.clone(), misses), (None, 0));
        // A node that never answered says why at once.
        let mut fresh = api::DsyncNode {
            node: "new:8898".into(),
            error: Some("not asked yet".into()),
            ..api::DsyncNode::default()
        };
        let (mut at, mut misses) = (None, 0);
        take(
            &mut fresh,
            &mut at,
            &mut misses,
            Err("connection refused".into()),
            now,
        );
        assert_eq!(fresh.error.as_deref(), Some("connection refused"));
    }

    #[test]
    fn how_long_a_node_is_in_trouble_goes_on_through_a_change_of_cause() {
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        let mut slot = parse("pc:8898", STATUS).unwrap();
        let (mut answered, mut misses, mut asked) = (Some(start), 0, Some(start));
        let mut read = |status: Result<&str, &str>, s: u64| {
            let was = slot.unwell_ms;
            let status = status
                .map_err(str::to_owned)
                .and_then(|b| parse("pc:8898", b));
            take(&mut slot, &mut answered, &mut misses, status, at(s));
            counted(&mut slot, was, &mut asked, at(s), gap(1));
            slot.unwell_ms
        };
        let lost = STATUS.replace(
            r#""ptp_phase_locked": true"#,
            r#""ptp_phase_locked": false"#,
        );
        assert_eq!(read(Ok(STATUS), 5), None);
        assert_eq!(read(Ok(&lost), 10), Some(0));
        assert_eq!(read(Ok(&lost), 15), Some(5_000));
        // Its asks fail: first its last answer stands, then the error.
        assert_eq!(read(Err("timed out"), 22), Some(12_000));
        assert_eq!(read(Err("timed out"), 29), Some(19_000));
        assert_eq!(read(Err("timed out"), 36), Some(26_000));
        assert_eq!(read(Ok(&lost), 41), Some(31_000));
        // The reader stood still for longer than three rounds.
        assert_eq!(read(Ok(&lost), 41 + gap(1).as_secs() + 1), Some(0));
        assert_eq!(read(Ok(STATUS), 70), None);
        // One lost ask of a node that is well is no trouble.
        assert_eq!(read(Err("timed out"), 77), None);
    }

    #[test]
    fn a_rig_off_as_a_whole_is_still_counted_from_read_to_read() {
        // Every node silent: a round takes a wait for a connection each.
        for n in [1, 8, 20] {
            let round = READ_EVERY + crate::noanswer::CONNECT_WAIT * n;
            assert!(gap(n as usize) >= round * 2, "{n} nodes");
        }
    }

    #[test]
    fn a_node_that_answers_no_connection_holds_its_ask_for_seconds_only() {
        // 25.12.2026, stream-snv dropped: each ask of it stood 30 s, ureq's
        // own wait for a connection. Shorter than the kernel's word for an
        // address nobody is at (3.06-3.11 s, measured at SNV) it may not be:
        // that one names a PC that is off (#345).
        let (at, _held) = crate::noanswer::black_hole();
        let t = Instant::now();
        let said = ask(&agent_with(Names::default()), &at.to_string()).unwrap_err();
        let took = t.elapsed();
        assert!(took >= Duration::from_millis(3500), "{took:?}: {said}");
        assert!(took < Duration::from_secs(6), "{took:?}: {said}");
    }

    #[test]
    fn a_nodes_name_is_looked_up_once_and_again_only_after_a_failure() {
        // dsync traced the one-in-twenty failed asks to DNS lookups timing
        // out on the client: the reader looked the name up on every ask.
        use std::sync::atomic::AtomicUsize;
        use ureq::Resolver;
        let count = Arc::new(AtomicUsize::new(0));
        let names = Names {
            lookup: {
                let count = Arc::clone(&count);
                Arc::new(move |netloc: &str| {
                    count.fetch_add(1, Ordering::Relaxed);
                    if netloc.starts_with("gone") {
                        return Err(std::io::Error::other("no such host"));
                    }
                    Ok(vec!["10.0.9.5:8898".parse().unwrap()])
                })
            },
            ..Names::default()
        };
        for _ in 0..5 {
            assert_eq!(names.resolve("pc.lan:8898").unwrap().len(), 1);
        }
        assert_eq!(count.load(Ordering::Relaxed), 1, "one lookup for five asks");
        // After a failed ask the name is looked up again (its address may
        // have changed).
        names.forget("pc.lan:8898");
        names.resolve("pc.lan:8898").unwrap();
        assert_eq!(count.load(Ordering::Relaxed), 2);
        // A lookup that fails is not kept.
        assert!(names.resolve("gone.lan:8898").is_err());
        assert!(names.resolve("gone.lan:8898").is_err());
        assert_eq!(count.load(Ordering::Relaxed), 4);
    }

    #[test]
    fn a_node_marked_as_travelling_is_never_an_alarm_when_it_is_off() {
        // A travel laptop on the roster: off most days, at another site
        // on others. Named with a trailing `?` in the config.
        assert_eq!(named("10.0.7.109?"), ("10.0.7.109:8898".to_owned(), true));
        assert_eq!(named("mixer.lan"), ("mixer.lan:8898".to_owned(), false));
        let off = api::DsyncNode {
            node: "10.0.7.109:8898".into(),
            may_be_off: true,
            error: Some("timed out".into()),
            ..api::DsyncNode::default()
        };
        assert_eq!(
            off.health(),
            (
                "none",
                "not there (a travelling node, may be off)".to_owned()
            )
        );
        // There and locked, it reads like any node; there and not locked,
        // it is a fault like any node's.
        let mut on = parse("10.0.7.109:8898", STATUS).unwrap();
        on.may_be_off = true;
        assert_eq!(on.health().0, "ok");
        on.ptp_phase_locked = Some(false);
        assert_eq!(on.health().0, "bad");
    }

    #[test]
    fn a_new_reading_of_the_same_state_is_no_change() {
        let a = parse("pc:8898", STATUS).unwrap();
        let mut b = a.clone();
        b.ptp_phase_error_us = Some(-0.4);
        // The phase error moves on every read: the state did not.
        assert!(!turned(&a, &b));
        b.ptp_phase_locked = Some(false);
        assert!(turned(&a, &b));
        let mut gone = a.clone();
        gone.error = Some("timed out".into());
        assert!(turned(&a, &gone));
        // Still not answering, for another reason: still bad, no new line.
        let mut still = gone.clone();
        still.error = Some("connection refused".into());
        assert!(!turned(&gone, &still));
    }

    #[test]
    fn a_node_named_without_a_port_gets_dsyncs() {
        assert_eq!(address("mixer.lan"), "mixer.lan:8898");
        assert_eq!(address(" 10.0.9.5:9000 "), "10.0.9.5:9000");
        assert_eq!(address("10.0.9.5"), "10.0.9.5:8898");
    }

    #[test]
    fn a_node_that_stopped_answering_keeps_its_last_fields_under_the_error() {
        let latest: Latest = Latest::default();
        let now = Instant::now();
        let mut n = parse("pc:8898", STATUS).unwrap();
        n.error = Some("timed out".into());
        *latest.write().unwrap() = vec![
            (n, Some(now - Duration::from_secs(42))),
            (
                api::DsyncNode {
                    node: "new:8898".into(),
                    error: Some("not asked yet".into()),
                    ..api::DsyncNode::default()
                },
                None,
            ),
        ];
        latest.write().unwrap()[0].0.unwell_ms = Some(34_567);
        let s = snapshot(&latest, now);
        // Said in steps: the page compares two answers.
        assert_eq!((s[0].unwell_ms, s[1].unwell_ms), (Some(30_000), None));
        assert_eq!((s[0].age_s, s[0].mode.as_deref()), (Some(42), Some("LOCK")));
        assert_eq!(s[0].health(), ("bad", "no answer: timed out".to_owned()));
        assert_eq!((s[1].age_s, s[1].health().0), (None, "bad"));
    }
}
