//! The switch reader (#215): every MikroTik on the box's LAN, found by
//! MNDP (never listed in the config: the rig is cabled differently at every
//! event), read over SNMP v2c with the config's community, read-only. Every
//! [`READ_EVERY`] each switch's port counters (rates, FCS errors, drops)
//! go to the history DB; every [`TABLES_EVERY`]th read also its port names
//! and MAC table, from which the uplinks, the device on each port and its
//! moves are worked out. A switch that does not answer is said once in the
//! log, shown as `no answer` and asked again; it never holds up the others.
//!
//! The config's `[switches]` section turns it on: `community` (a site fact,
//! one for every switch), optional `exclude` (identities to leave out) and
//! `interface` (the LAN; the default route's when unset, never the Dante
//! leg). No section: nothing is read and the page shows no switches.

pub mod api;
pub mod mndp;
pub mod names;
pub mod plugs;
pub mod rates;
pub mod snmp;
pub mod store;
pub mod topo;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use dcontroller_api::switch::PortMac;
use serde::Deserialize;
use tracing::{debug, error, info, warn};

use rates::Counters;
use snmp::{Iface, Tables};

/// How often every switch's counters are read.
pub const READ_EVERY: Duration = Duration::from_secs(10);
/// Every this many reads, also the port names and the MAC table.
pub const TABLES_EVERY: u32 = 3;
/// The MAC table's period, seconds.
pub const TABLES_EVERY_S: i64 = 30;
/// One SNMP request's wait, and how often it is sent again.
pub const WAIT: Duration = Duration::from_secs(2);
pub const RETRIES: usize = 1;
/// The longest a switch's whole read may take: the next round is never
/// held up by one switch.
pub const READ_BUDGET: Duration = Duration::from_secs(8);
/// Failed reads in a row after which a switch that answered is silent.
pub const MISSES: u32 = 3;
/// A switch silent this long (or the reader this young, for a MikroTik
/// MNDP never heard) is not read: the devices behind it are placed on the
/// port leading to it.
pub const SILENT_LONG: Duration = Duration::from_secs(600);
/// A device seen on a port this recently is on it now.
pub const NOW_S: i64 = 3 * TABLES_EVERY_S;

/// The `[switches]` section of the box's config.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The SNMP v2c read community of every switch.
    pub community: String,
    /// Identities never read (case aside).
    #[serde(default)]
    pub exclude: Vec<String>,
    /// The LAN interface MNDP is heard and SNMP asked on; unset: the
    /// default route's.
    #[serde(default)]
    pub interface: Option<String>,
}

/// What is wrong with the section, if anything.
pub fn check(cfg: &Config, dante_interface: Option<&str>) -> Result<(), String> {
    if cfg.community.is_empty() || cfg.community.chars().any(char::is_control) {
        return Err("[switches] community is empty or not plain text".to_owned());
    }
    if let (Some(i), Some(d)) = (cfg.interface.as_deref(), dante_interface)
        && i == d
    {
        return Err(format!(
            "[switches] interface {i} is the Dante interface: the switches are read on the LAN, never on the Dante leg"
        ));
    }
    Ok(())
}

/// One port as last read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PortNow {
    pub name: String,
    pub alias: String,
    pub up: bool,
    pub speed_mbit: u32,
    pub in_bps: Option<u64>,
    pub out_bps: Option<u64>,
    pub uplink: bool,
    pub uplink_to: Option<String>,
    pub mac_count: u32,
    pub macs: Vec<PortMac>,
}

/// One switch as MNDP announced it and as its reads gave it.
#[derive(Debug, Clone)]
pub struct Seen {
    pub heard: mndp::Announce,
    pub address: Ipv4Addr,
    pub answered: Option<Instant>,
    pub error: Option<String>,
    pub misses: u32,
    pub ports: Vec<PortNow>,
}

impl Seen {
    /// `ok`, `no answer` or `not asked yet`: one that answered stays `ok`
    /// until [`MISSES`] failed reads in a row; one that never did is `no
    /// answer` after its first.
    pub fn state(&self) -> &'static str {
        match (self.answered, self.misses, &self.error) {
            (_, _, None) if self.answered.is_none() => "not asked yet",
            (Some(_), m, _) if m < MISSES => "ok",
            _ => "no answer",
        }
    }
}

/// The reader's state, behind a lock for the API.
#[derive(Debug, Default)]
pub struct State {
    pub enabled: bool,
    /// Why no switch can be found (no LAN, MNDP port taken).
    pub error: Option<String>,
    /// By identity, lower case.
    pub switches: BTreeMap<String, Seen>,
}

pub type Latest = Arc<RwLock<State>>;

/// What the reader names the devices with: the other readers' state.
#[derive(Clone)]
pub struct Sources {
    pub dante: crate::dante::Shared,
    pub video: crate::video::Latest,
    pub services: Arc<crate::services::Services>,
}

/// The interface of the default route (`/proc/net/route`).
pub fn default_route_iface(table: &str) -> Option<String> {
    table.lines().skip(1).find_map(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        (f.len() > 2 && f[1] == "00000000").then(|| f[0].to_owned())
    })
}

/// The LAN the switches are read on: its name, IPv4 and netmask.
fn lan(cfg: &Config) -> Result<(String, Ipv4Addr, Ipv4Addr), String> {
    let iface = match &cfg.interface {
        Some(i) => i.clone(),
        None => std::fs::read_to_string("/proc/net/route")
            .ok()
            .as_deref()
            .and_then(default_route_iface)
            .ok_or("no default route to find the LAN by (set [switches] interface)")?,
    };
    let ip = crate::dante::interface_ipv4(&iface)?;
    let mask = crate::dante::interface_netmask(&iface, ip)
        .ok_or_else(|| format!("interface {iface} has no netmask for {ip}"))?;
    Ok((iface, ip, mask))
}

/// Starts the reader on its own thread when the config has `[switches]`.
pub fn start(
    cfg: Option<Config>,
    dante_interface: Option<String>,
    latest: Latest,
    history: Arc<crate::history::Store>,
    changes: Arc<crate::change::Changes>,
    sources: Sources,
    stop: Arc<AtomicBool>,
) {
    let Some(cfg) = cfg else {
        info!("switches: no [switches] in the config, none read");
        return;
    };
    latest.write().unwrap_or_else(|e| e.into_inner()).enabled = true;
    let lan = match lan(&cfg) {
        Ok(l) if Some(l.0.as_str()) == dante_interface.as_deref() => Err(format!(
            "the LAN interface {} is the Dante interface: no switch is read on the Dante leg",
            l.0
        )),
        other => other,
    };
    let lan = match lan {
        Ok(l) => l,
        Err(e) => {
            error!(error = %e, "switches: no LAN to read the switches on");
            latest.write().unwrap_or_else(|e| e.into_inner()).error = Some(e);
            return;
        }
    };
    info!(interface = %lan.0, address = %lan.1, exclude = ?cfg.exclude, "switches: reading the MikroTiks on the LAN");
    std::thread::Builder::new()
        .name("switches".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    error!(error = %e, "switches: no runtime, nothing read");
                    latest.write().unwrap_or_else(|e| e.into_inner()).error =
                        Some(format!("no runtime: {e}"));
                    return;
                }
            };
            let reader = Reader::new(cfg, lan, latest, history, changes, sources);
            rt.block_on(reader.run(stop));
        })
        .expect("spawn the switch reader");
}

/// What the reader keeps per switch between rounds.
#[derive(Default)]
struct Kept {
    client: Option<(Ipv4Addr, Arc<csnmp::Snmp2cClient>)>,
    /// The last counters by `ifIndex`, and when they were read.
    counters: Option<(Instant, BTreeMap<u32, Counters>)>,
    ifaces: Vec<Iface>,
    tables: Option<(Instant, Tables)>,
}

/// One switch's read in a round.
struct Got {
    key: String,
    at: Instant,
    t: i64,
    read: Result<(snmp::Read, Option<Tables>), String>,
}

struct Reader {
    cfg: Config,
    lan: (String, Ipv4Addr, Ipv4Addr),
    latest: Latest,
    history: Arc<crate::history::Store>,
    changes: Arc<crate::change::Changes>,
    sources: Sources,
    kept: HashMap<String, Kept>,
    plugs: plugs::Plugs,
    /// The names last stored per MAC.
    named: BTreeMap<String, PortMac>,
    oui: names::Oui,
    host: String,
    own: Vec<String>,
    started: Instant,
}

impl Reader {
    fn new(
        cfg: Config,
        lan: (String, Ipv4Addr, Ipv4Addr),
        latest: Latest,
        history: Arc<crate::history::Store>,
        changes: Arc<crate::change::Changes>,
        sources: Sources,
    ) -> Self {
        let oui = match names::load_oui(std::path::Path::new(names::OUI_FILE)) {
            Ok(o) => {
                info!(makers = o.len(), "switches: IEEE register read");
                o
            }
            Err(e) => {
                warn!(error = %e, "switches: no IEEE register, devices are not named by their maker");
                names::Oui::new()
            }
        };
        let open = history.open_plugs().unwrap_or_else(|e| {
            warn!(error = %e, "switches: stored plugs not read, devices start anew");
            BTreeMap::new()
        });
        info!(devices = open.len(), "switches: stored plugs read");
        Reader {
            cfg,
            lan,
            latest,
            history,
            changes,
            sources,
            kept: HashMap::new(),
            plugs: plugs::Plugs::with(open),
            named: BTreeMap::new(),
            oui,
            host: std::fs::read_to_string("/proc/sys/kernel/hostname")
                .map(|h| h.trim().to_owned())
                .unwrap_or_default(),
            own: own_macs(),
            started: Instant::now(),
        }
    }

    fn excluded(&self, identity: &str) -> bool {
        self.cfg
            .exclude
            .iter()
            .any(|x| x.eq_ignore_ascii_case(identity))
    }

    async fn run(mut self, stop: Arc<AtomicBool>) {
        let socket = match tokio::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, mndp::PORT)).await {
            Ok(s) => Some(s),
            Err(e) => {
                let e = format!("MNDP port {} not open: {e}", mndp::PORT);
                error!(error = %e, "switches: no switch can be found");
                self.latest.write().unwrap_or_else(|e| e.into_inner()).error = Some(e);
                None
            }
        };
        match self.history.catch_up_ports(crate::history::unix_now()) {
            Ok(()) => info!("switches: rollup caught up"),
            Err(e) => warn!(error = %e, "switches: catch-up rollup failed"),
        }
        let mut tick = tokio::time::interval(READ_EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut round: u32 = 0;
        let mut rolled = Instant::now();
        let mut buf = vec![0u8; 2048];
        while !stop.load(Ordering::Relaxed) {
            tokio::select! {
                got = async { socket.as_ref().expect("checked").recv_from(&mut buf).await }, if socket.is_some() => {
                    match got {
                        Ok((n, from)) => self.heard(&buf[..n], from),
                        Err(e) => warn!(error = %e, "switches: MNDP receive failed"),
                    }
                }
                _ = tick.tick() => {
                    self.round(round.is_multiple_of(TABLES_EVERY)).await;
                    round = round.wrapping_add(1);
                    if rolled.elapsed() >= Duration::from_secs(60) {
                        rolled = Instant::now();
                        if let Err(e) = self.history.roll_ports(crate::history::unix_now(), 600) {
                            warn!(error = %e, "switches: rollup failed");
                        }
                    }
                }
            }
        }
        info!("switches: reader stopped");
    }

    /// An MNDP packet from `from`.
    fn heard(&mut self, packet: &[u8], from: SocketAddr) {
        let IpAddr::V4(src) = from.ip() else { return };
        if !mndp::on_network(src, self.lan.1, self.lan.2) {
            debug!(%from, "switches: MNDP from another network, not read");
            return;
        }
        let Some(a) = mndp::parse(packet) else {
            debug!(%from, len = packet.len(), "switches: MNDP packet with no announcement");
            return;
        };
        let address = a.ipv4.unwrap_or(src);
        let key = a.identity.to_lowercase();
        let mut st = self.latest.write().unwrap_or_else(|e| e.into_inner());
        match st.switches.get_mut(&key) {
            Some(s) => {
                if s.address != address {
                    info!(switch = %a.identity, was = %s.address, now = %address, "switches: a switch's address changed");
                    s.address = address;
                }
                s.heard = a;
            }
            None => {
                if self.excluded(&a.identity) {
                    if !st.switches.contains_key(&format!("-{key}")) {
                        info!(switch = %a.identity, %address, "switches: found, left out by the config");
                    }
                    // Kept under a key the page never shows, so it is
                    // said once.
                    st.switches.insert(
                        format!("-{key}"),
                        Seen {
                            heard: a,
                            address,
                            answered: None,
                            error: None,
                            misses: 0,
                            ports: Vec::new(),
                        },
                    );
                    return;
                }
                info!(switch = %a.identity, board = %a.board, version = %a.version, %address, mac = %a.mac, "switches: found");
                st.switches.insert(
                    key,
                    Seen {
                        heard: a,
                        address,
                        answered: None,
                        error: None,
                        misses: 0,
                        ports: Vec::new(),
                    },
                );
            }
        }
    }

    /// One round: every switch's counters (and its tables when `tables`),
    /// all at once, each within [`READ_BUDGET`].
    async fn round(&mut self, tables: bool) {
        let targets: Vec<(String, Ipv4Addr)> = {
            let st = self.latest.read().unwrap_or_else(|e| e.into_inner());
            st.switches
                .iter()
                .filter(|(k, _)| !k.starts_with('-'))
                .map(|(k, s)| (k.clone(), s.address))
                .collect()
        };
        if targets.is_empty() {
            return;
        }
        let mut set = tokio::task::JoinSet::new();
        for (key, address) in targets {
            let client = match self.client(&key, address).await {
                Ok(c) => c,
                Err(e) => {
                    self.failed(&key, &e);
                    continue;
                }
            };
            // A switch never read whole yet is asked its names first.
            let want_tables = tables || self.kept.get(&key).is_none_or(|k| k.ifaces.is_empty());
            set.spawn(async move {
                let at = Instant::now();
                let t = crate::history::unix_now();
                let read = tokio::time::timeout(READ_BUDGET, async {
                    let counters = snmp::parse_read(&snmp::walk(&client, snmp::COUNTERS).await?);
                    let tables = if want_tables {
                        Some(snmp::parse_tables(
                            &snmp::walk(&client, snmp::TABLES).await?,
                        ))
                    } else {
                        None
                    };
                    Ok::<_, String>((counters, tables))
                })
                .await
                .unwrap_or_else(|_| {
                    Err(format!("read took more than {} s", READ_BUDGET.as_secs()))
                });
                Got { key, at, t, read }
            });
        }
        let mut samples = Vec::new();
        let mut fresh = false;
        while let Some(done) = set.join_next().await {
            match done {
                Ok(got) => {
                    fresh |= matches!(&got.read, Ok((_, Some(_))));
                    samples.extend(self.take(got));
                }
                Err(e) => error!(error = %e, "switches: a read's task failed"),
            }
        }
        if !samples.is_empty()
            && let Err(e) = self.history.add_port_samples(&samples)
        {
            warn!(error = %e, samples = samples.len(), "switches: port reads not stored");
        }
        if fresh {
            self.mac_round(crate::history::unix_now());
        }
    }

    /// The SNMP client of `key`, made anew when its address changed.
    async fn client(
        &mut self,
        key: &str,
        address: Ipv4Addr,
    ) -> Result<Arc<csnmp::Snmp2cClient>, String> {
        let kept = self.kept.entry(key.to_owned()).or_default();
        if let Some((a, c)) = &kept.client
            && *a == address
        {
            return Ok(Arc::clone(c));
        }
        let c = csnmp::Snmp2cClient::new(
            SocketAddr::new(IpAddr::V4(address), 161),
            self.cfg.community.as_bytes().to_vec(),
            Some(SocketAddr::new(IpAddr::V4(self.lan.1), 0)),
            Some(WAIT),
            RETRIES,
        )
        .await
        .map_err(|e| format!("SNMP socket: {}", snmp::brief(&e)))?;
        let c = Arc::new(c);
        kept.client = Some((address, Arc::clone(&c)));
        Ok(c)
    }

    /// A switch's read failed: said once, kept as `no answer`.
    fn failed(&mut self, key: &str, e: &str) {
        let mut st = self.latest.write().unwrap_or_else(|e| e.into_inner());
        let Some(s) = st.switches.get_mut(key) else {
            return;
        };
        s.misses = s.misses.saturating_add(1);
        let was = s.error.replace(e.to_owned());
        if s.answered.is_some() && s.misses == MISSES {
            warn!(switch = %s.heard.identity, address = %s.address, error = %e, "switches: a switch stopped answering");
        } else if s.answered.is_none() && was.is_none() {
            warn!(switch = %s.heard.identity, address = %s.address, error = %e,
                "switches: a switch does not answer SNMP (off, or another community)");
        }
    }

    /// Takes one switch's read: its ports now, and the samples to store.
    fn take(&mut self, got: Got) -> Vec<store::Sample> {
        let (read, tables) = match got.read {
            Ok(r) => r,
            Err(e) => {
                self.failed(&got.key, &e);
                return Vec::new();
            }
        };
        let kept = self.kept.entry(got.key.clone()).or_default();
        if let Some(t) = tables {
            kept.ifaces = t.ifaces.clone();
            kept.tables = Some((got.at, t));
        }
        let before = kept.counters.replace((got.at, read.counters.clone()));
        let dt = before
            .as_ref()
            .map(|(at, _)| got.at.saturating_duration_since(*at).as_secs_f64());
        let mut st = self.latest.write().unwrap_or_else(|e| e.into_inner());
        let Some(s) = st.switches.get_mut(&got.key) else {
            return Vec::new();
        };
        if s.answered.is_none() || s.misses >= MISSES {
            info!(switch = %s.heard.identity, address = %s.address, ports = kept.ifaces.iter().filter(|i| i.physical).count(),
                "switches: a switch answers");
        }
        s.answered = Some(got.at);
        s.misses = 0;
        s.error = None;
        let identity = s.heard.identity.clone();
        let mut samples = Vec::new();
        let old_ports = std::mem::take(&mut s.ports);
        for i in kept.ifaces.iter().filter(|i| i.physical) {
            let up = read.up.get(&i.index).copied().unwrap_or(false);
            let speed = if up {
                read.speed_mbit.get(&i.index).copied().unwrap_or(0)
            } else {
                0
            };
            let step = match (&before, dt, read.counters.get(&i.index)) {
                (Some((_, old)), Some(dt), Some(new)) => {
                    old.get(&i.index).and_then(|o| rates::step(o, new, dt))
                }
                _ => None,
            };
            if let Some(st) = step
                && (up || st.fcs + st.drops + st.errors > 0)
            {
                samples.push(store::Sample {
                    switch: identity.clone(),
                    port: i.name.clone(),
                    t: got.t,
                    in_bps: st.in_bps,
                    out_bps: st.out_bps,
                    speed_mbit: speed,
                    fcs: st.fcs,
                    drops: st.drops,
                    errors: st.errors,
                });
            }
            // What the MAC round said of the port stays until the next.
            let was = old_ports.iter().find(|p| p.name == i.name);
            s.ports.push(PortNow {
                name: i.name.clone(),
                alias: i.alias.clone(),
                up,
                speed_mbit: speed,
                in_bps: step.map(|x| x.in_bps),
                out_bps: step.map(|x| x.out_bps),
                uplink: was.is_some_and(|p| p.uplink),
                uplink_to: was.and_then(|p| p.uplink_to.clone()),
                mac_count: was.map_or(0, |p| p.mac_count),
                macs: was.map(|p| p.macs.clone()).unwrap_or_default(),
            });
        }
        samples
    }

    /// The MAC round: the uplinks, each device's port and name, the moves.
    fn mac_round(&mut self, now: i64) {
        let fresh_after = Instant::now() - READ_EVERY * 2;
        let stale_after = Instant::now() - SILENT_LONG;
        // Every switch read (or to be read), each MikroTik's MAC and
        // address, and the MikroTiks not read: left out, never answered,
        // or silent for long.
        let mut identities: BTreeMap<String, String> = BTreeMap::new();
        let mut mikrotiks: BTreeMap<String, String> = BTreeMap::new();
        let mut addresses: Vec<(Ipv4Addr, String)> = Vec::new();
        let mut unread: BTreeSet<String> = BTreeSet::new();
        {
            let st = self.latest.read().unwrap_or_else(|e| e.into_inner());
            for (k, s) in &st.switches {
                if !s.heard.mac.is_empty() {
                    mikrotiks.insert(s.heard.mac.clone(), s.heard.identity.clone());
                }
                addresses.push((s.address, s.heard.identity.clone()));
                let silent = match s.answered {
                    None => s.misses > 0,
                    Some(t) => t < stale_after,
                };
                if k.starts_with('-') || silent {
                    unread.insert(s.heard.identity.clone());
                } else {
                    identities.insert(k.clone(), s.heard.identity.clone());
                }
            }
        }
        let as_macs = |id: &str, t: &Tables| topo::SwitchMacs {
            identity: id.to_owned(),
            ports: t
                .ifaces
                .iter()
                .filter(|i| i.physical)
                .map(|i| {
                    (
                        i.name.clone(),
                        t.learned.get(&i.index).cloned().unwrap_or_default(),
                    )
                })
                .collect(),
        };
        let mut fresh = Vec::new();
        let mut known_tables = Vec::new();
        for (key, id) in &identities {
            let Some((at, t)) = self.kept.get(key).and_then(|k| k.tables.as_ref()) else {
                continue;
            };
            for (m, n) in &t.neighbours {
                mikrotiks.entry(names::norm(m)).or_insert_with(|| n.clone());
            }
            if *at >= stale_after {
                known_tables.push(as_macs(id, t));
            }
            if *at >= fresh_after {
                fresh.push(as_macs(id, t));
            }
        }
        // A MikroTik only a neighbour table names (MNDP never heard it on
        // the LAN) is not read: once the reader has heard a few rounds of
        // MNDP, the devices behind it are on the port leading to it.
        if self.started.elapsed() >= SILENT_LONG {
            let heard: Vec<String> = addresses.iter().map(|(_, id)| id.to_lowercase()).collect();
            for id in mikrotiks.values() {
                if !heard.contains(&id.to_lowercase()) {
                    unread.insert(id.clone());
                }
            }
        }
        let up = topo::uplinks(&known_tables, &mikrotiks);
        let placed = topo::place(&fresh, &unread, &mikrotiks);
        let k = self.known(&mikrotiks, &addresses);
        let acts = self.plugs.take(now, &placed);
        let mut changed = Vec::new();
        let mut by_port: BTreeMap<topo::PortKey, Vec<PortMac>> = BTreeMap::new();
        for (mac, at) in &placed {
            let n = k.name(mac);
            if self.named.get(mac) != Some(&n) {
                changed.push(n.clone());
                self.named.insert(mac.clone(), n.clone());
            }
            by_port.entry(at.clone()).or_default().push(n);
        }
        if let Err(e) = self.history.take_plugs(now, &acts, &changed) {
            warn!(error = %e, "switches: plugs not stored");
        }
        let moves: Vec<dcontroller_api::ChangeEntry> = acts
            .iter()
            .filter_map(|a| match a {
                plugs::Act::Move { mac, from, to } => Some(move_entry(now, &k.name(mac), from, to)),
                _ => None,
            })
            .collect();
        if !moves.is_empty() {
            self.changes.log_detected(&moves);
        }
        debug!(
            devices = placed.len(),
            uplinks = up.len(),
            names = changed.len(),
            "switches: MAC round"
        );
        let mut st = self.latest.write().unwrap_or_else(|e| e.into_inner());
        for sw in &fresh {
            let Some(s) = st.switches.get_mut(&sw.identity.to_lowercase()) else {
                continue;
            };
            for p in &mut s.ports {
                let key = (sw.identity.clone(), p.name.clone());
                let u = up.get(&key);
                p.uplink = u.is_some();
                p.uplink_to = u.and_then(|u| u.to.clone());
                p.mac_count = sw
                    .ports
                    .iter()
                    .find(|(n, _)| *n == p.name)
                    .map_or(0, |(_, m)| u32::try_from(m.len()).unwrap_or(u32::MAX));
                let mut macs = by_port.remove(&key).unwrap_or_default();
                macs.sort_by(|a, b| {
                    a.dante
                        .is_empty()
                        .cmp(&b.dante.is_empty())
                        .then(a.name.cmp(&b.name))
                });
                p.macs = macs;
            }
        }
    }

    /// What the box knows to name devices with, now.
    fn known(
        &self,
        mikrotiks: &BTreeMap<String, String>,
        addresses: &[(Ipv4Addr, String)],
    ) -> names::Known {
        let mut k = names::Known {
            oui: self.oui.clone(),
            arp: std::fs::read_to_string("/proc/net/arp")
                .map(|t| names::parse_arp(&t, &self.lan.0))
                .unwrap_or_default(),
            ..names::Known::default()
        };
        for (mac, id) in mikrotiks {
            k.hosts.insert(mac.clone(), id.clone());
        }
        // A MikroTik's other MACs (each port has its own) by its address.
        for (ip, id) in addresses {
            k.by_ip.insert(*ip, id.clone());
        }
        if !self.host.is_empty() {
            for m in &self.own {
                k.hosts.insert(m.clone(), self.host.clone());
            }
        }
        for s in self.sources.services.snapshot(Instant::now()) {
            if let (Ok(ip), Some(app)) = (s.host.parse::<Ipv4Addr>(), s.app) {
                k.by_ip.insert(ip, app);
            }
        }
        for (name, host) in &self
            .sources
            .video
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .hosts
        {
            if let Ok(ip) = host.parse::<Ipv4Addr>() {
                k.by_ip.insert(ip, name.clone());
            }
        }
        for d in crate::dante::snapshot(&self.sources.dante).devices {
            for p in d.network.iter().flatten() {
                if !p.mac.is_empty() {
                    k.dante
                        .entry(names::norm(&p.mac))
                        .or_default()
                        .push(d.name.clone());
                }
            }
            if let Some(ip) = d
                .address
                .split(':')
                .next()
                .and_then(|a| a.parse::<Ipv4Addr>().ok())
            {
                k.by_ip.insert(ip, d.name.clone());
            }
        }
        k
    }
}

/// The box's own MACs (`/sys/class/net/*/address`), loopback aside.
fn own_macs() -> Vec<String> {
    let Ok(dir) = std::fs::read_dir("/sys/class/net") else {
        return Vec::new();
    };
    dir.flatten()
        .filter(|e| e.file_name() != "lo")
        .filter_map(|e| std::fs::read_to_string(e.path().join("address")).ok())
        .map(|m| names::norm(&m))
        .filter(|m| m.len() == 17 && m != "00:00:00:00:00:00")
        .collect()
}

/// A port as its row in the changes log writes it.
pub fn port_text(p: &topo::PortKey) -> String {
    format!("{} {}", p.0, p.1)
}

/// The changes log's entry for a device seen on a new port.
pub fn move_entry(
    now: i64,
    who: &PortMac,
    from: &topo::PortKey,
    to: &topo::PortKey,
) -> dcontroller_api::ChangeEntry {
    dcontroller_api::ChangeEntry {
        at: u64::try_from(now).unwrap_or(0),
        user: "switch read".to_owned(),
        kind: "port".to_owned(),
        what: "move".to_owned(),
        rx_device: who.name.clone(),
        rx_label: who.mac.clone(),
        name_before: Some(port_text(from)),
        name_after: Some(port_text(to)),
        ok: true,
        message: format!("{}: {} → {}", who.name, port_text(from), port_text(to)),
        ..dcontroller_api::ChangeEntry::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_config_takes_a_community_and_never_the_dante_leg() {
        let ok = Config {
            community: "public".into(),
            ..Config::default()
        };
        assert_eq!(check(&ok, Some("enp2s0.70")), Ok(()));
        assert!(
            check(
                &Config {
                    community: String::new(),
                    ..ok.clone()
                },
                None
            )
            .is_err()
        );
        let leg = Config {
            interface: Some("enp2s0.70".into()),
            ..ok
        };
        let e = check(&leg, Some("enp2s0.70")).unwrap_err();
        assert!(e.contains("Dante interface"), "{e}");
    }

    #[test]
    fn the_lan_is_the_default_routes_interface() {
        let table = "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\n\
                     enp2s0.70\t00074D0A\t00000000\t0001\t0\t0\t0\t00FFFFFF\n\
                     enp2s0\t00000000\t01084D0A\t0003\t0\t0\t100\t00000000\n";
        assert_eq!(default_route_iface(table).as_deref(), Some("enp2s0"));
        assert_eq!(default_route_iface("Iface\tDestination\n"), None);
    }

    #[test]
    fn a_move_is_logged_with_the_device_and_both_ports() {
        let who = PortMac {
            mac: "00:1b:66:43:f9:ea".into(),
            name: "wireless-mics".into(),
            ..PortMac::default()
        };
        let e = move_entry(
            1_800_000_000,
            &who,
            &("stage_av_switch".into(), "ether8".into()),
            &("foh1_audio_switch".into(), "ether5".into()),
        );
        assert_eq!(
            e.message,
            "wireless-mics: stage_av_switch ether8 → foh1_audio_switch ether5"
        );
        assert_eq!(
            (e.kind.as_str(), e.what.as_str(), e.user.as_str()),
            ("port", "move", "switch read")
        );
        assert_eq!(e.name_before.as_deref(), Some("stage_av_switch ether8"));
        assert_eq!(e.rx_label, "00:1b:66:43:f9:ea");
    }

    #[test]
    fn a_switch_is_ok_while_it_answers_and_no_answer_once_silent() {
        let mut s = Seen {
            heard: mndp::Announce::default(),
            address: Ipv4Addr::LOCALHOST,
            answered: None,
            error: None,
            misses: 0,
            ports: Vec::new(),
        };
        assert_eq!(s.state(), "not asked yet");
        s.error = Some("no answer".into());
        s.misses = 1;
        assert_eq!(s.state(), "no answer");
        s.answered = Some(Instant::now());
        assert_eq!(s.state(), "ok");
        s.misses = MISSES;
        assert_eq!(s.state(), "no answer");
    }
}
