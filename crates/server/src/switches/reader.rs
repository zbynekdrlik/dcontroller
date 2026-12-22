//! The switch reader's loop (#215): MNDP announcements and a read round
//! every [`READ_EVERY`] on one thread's own runtime; every switch of a
//! round is read at once, each within [`READ_BUDGET`]. A round's counters
//! become each port's rates and stored samples; a MAC round works out the
//! uplinks, each device's port and name and the moves (`topo`, `names`,
//! `plugs`).

use std::collections::{BTreeMap, HashMap};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use dcontroller_api::switch::PortMac;
use tracing::{debug, error, info, warn};

use super::rates::Counters;
use super::snmp::{Iface, Tables};
use super::{
    Config, Latest, MISSES, PortNow, READ_BUDGET, READ_EVERY, RETRIES, RETRY, SILENT_LONG, Seen,
    Sources, TABLES_EVERY, WAIT, mndp, names, plugs, rates, snmp, store, topo,
};

/// What the reader keeps per switch between rounds.
#[derive(Default)]
struct Kept {
    client: Option<(Ipv4Addr, Arc<csnmp::Snmp2cClient>)>,
    /// The last counters by `ifIndex`, and when they were read.
    counters: Option<(Instant, BTreeMap<u32, Counters>)>,
    ifaces: Vec<Iface>,
    tables: Option<(Instant, Tables)>,
    /// The last tables read's error, said once.
    tables_error: Option<String>,
}

/// One switch's read in a round: its counters, and its tables when asked
/// (a failed tables read keeps the counters).
struct Got {
    key: String,
    at: Instant,
    t: i64,
    read: Result<(snmp::Read, Option<Result<Tables, String>>), String>,
}

pub(super) struct Reader {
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

/// The MNDP socket, or why it is not there.
async fn bind_mndp() -> Result<tokio::net::UdpSocket, String> {
    tokio::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, mndp::PORT))
        .await
        .map_err(|e| format!("MNDP port {} not open: {e}", mndp::PORT))
}

impl Reader {
    pub(super) fn new(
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

    /// Opens the MNDP port, or says why not (once per reason).
    async fn open(&self, said: &mut Option<String>) -> Option<tokio::net::UdpSocket> {
        match bind_mndp().await {
            Ok(s) => {
                if said.take().is_some() {
                    info!("switches: MNDP port open");
                    self.latest.write().unwrap_or_else(|e| e.into_inner()).error = None;
                }
                Some(s)
            }
            Err(e) => {
                if said.as_deref() != Some(e.as_str()) {
                    error!(error = %e, "switches: no switch can be found, trying again");
                    self.latest.write().unwrap_or_else(|e| e.into_inner()).error = Some(e.clone());
                    *said = Some(e);
                }
                None
            }
        }
    }

    pub(super) async fn run(mut self, stop: Arc<AtomicBool>) {
        let mut said = None;
        let mut socket = self.open(&mut said).await;
        match self.history.catch_up_ports(crate::history::unix_now()) {
            Ok(()) => info!("switches: rollup caught up"),
            Err(e) => warn!(error = %e, "switches: catch-up rollup failed"),
        }
        let mut tick = tokio::time::interval(READ_EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut retry = tokio::time::interval(RETRY);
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
                _ = retry.tick(), if socket.is_none() => {
                    socket = self.open(&mut said).await;
                }
                _ = tick.tick() => {
                    self.forget();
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
        let (lan_ip, mask) = (self.lan.1, self.lan.2);
        if !mndp::on_network(src, lan_ip, mask) {
            debug!(%from, "switches: MNDP from another network, not read");
            return;
        }
        let Some(a) = mndp::parse(packet) else {
            debug!(%from, len = packet.len(), "switches: MNDP packet with no announcement");
            return;
        };
        let address = super::address_of(&a, src, lan_ip, mask);
        let now = Instant::now();
        let excluded = self.excluded(&a.identity);
        let key = super::key_of(&a);
        let mut st = self.latest.write().unwrap_or_else(|e| e.into_inner());
        match super::fate(&st, &a, address) {
            super::Fate::Twin => {
                // Kept left out under its own key and name, so the devices
                // behind it are placed on the port leading to it.
                let twin_key = format!("{key} {}", a.mac);
                if !st.excluded.contains_key(&twin_key) {
                    let kept = st.switches.get(&key).or_else(|| st.excluded.get(&key));
                    warn!(switch = %a.identity, mac = %a.mac, %address, kept_at = ?kept.map(|s| s.address),
                        "switches: a second switch announces an identity already read, not read (give it its own identity)");
                }
                let name = format!("{} ({})", a.identity, a.mac);
                let e = st
                    .excluded
                    .entry(twin_key)
                    .or_insert_with(|| Seen::new(a.clone(), address, now));
                e.name = name;
                e.address = address;
                e.last_heard = now;
                return;
            }
            super::Fate::Renamed { from, left_out } => {
                let map = if left_out {
                    &mut st.excluded
                } else {
                    &mut st.switches
                };
                if let Some(mut s) = map.remove(&from) {
                    info!(was = %s.name, now = %a.identity, mac = %a.mac, "switches: a switch was renamed");
                    let t = crate::history::unix_now();
                    let restart = match self.history.rename_switch(&s.name, &a.identity, t) {
                        Ok(store::Renamed::Ports) => {
                            info!(was = %s.name, now = %a.identity, "switches: its ports' history goes on under the new name");
                            None
                        }
                        Ok(store::Renamed::Stretches(n)) => {
                            info!(was = %s.name, now = %a.identity, devices = n,
                                "switches: the new name had ports: its devices start anew on them");
                            Some(t)
                        }
                        Ok(store::Renamed::Nothing) => None,
                        Err(e) => {
                            warn!(error = %e, "switches: its ports' history not renamed");
                            None
                        }
                    };
                    self.plugs.rename_switch(&s.name, &a.identity, restart);
                    if let Some(k) = self.kept.remove(&from) {
                        self.kept.insert(key.clone(), k);
                    }
                    s.name = a.identity.clone();
                    st.switches.insert(key.clone(), s);
                }
            }
            super::Fate::Known | super::Fate::New => {}
        }
        // Left out now, read before (or back in): kept in one map only, and
        // read anew when back.
        let other = if excluded {
            &mut st.switches
        } else {
            &mut st.excluded
        };
        if let Some(s) = other.remove(&key) {
            self.kept.remove(&key);
            let map = if excluded {
                &mut st.excluded
            } else {
                &mut st.switches
            };
            map.insert(key.clone(), s);
        }
        let map = if excluded {
            &mut st.excluded
        } else {
            &mut st.switches
        };
        match map.get_mut(&key) {
            Some(s) => {
                if s.address != address {
                    info!(switch = %s.name, was = %s.address, now = %address, "switches: a switch's address changed");
                    s.address = address;
                }
                if !a.mac.is_empty() {
                    s.macs.insert(a.mac.clone());
                }
                s.name = a.identity.clone();
                s.heard = a;
                s.last_heard = now;
            }
            None => {
                if excluded {
                    info!(switch = %a.identity, %address, "switches: found, left out by the config");
                } else {
                    info!(switch = %a.identity, board = %a.board, version = %a.version, %address, mac = %a.mac, "switches: found");
                }
                map.insert(key, Seen::new(a, address, now));
            }
        }
    }

    /// Forgets the switches MNDP has not heard for [`SILENT_LONG`] that do
    /// not answer ([`Seen::gone`]).
    fn forget(&mut self) {
        let now = Instant::now();
        let mut st = self.latest.write().unwrap_or_else(|e| e.into_inner());
        let gone: Vec<String> = st
            .switches
            .iter()
            .filter(|(_, s)| s.gone(now))
            .map(|(k, _)| k.clone())
            .collect();
        for k in &gone {
            if let Some(s) = st.switches.remove(k) {
                info!(switch = %s.name, address = %s.address, "switches: a switch is gone (MNDP silent, no answer)");
            }
            self.kept.remove(k);
        }
        st.excluded
            .retain(|_, s| now.saturating_duration_since(s.last_heard) < SILENT_LONG);
    }

    /// One round: every switch's counters (and its tables when `tables`),
    /// all at once, each within [`READ_BUDGET`].
    async fn round(&mut self, tables: bool) {
        let targets: Vec<(String, Ipv4Addr)> = {
            let st = self.latest.read().unwrap_or_else(|e| e.into_inner());
            st.switches
                .iter()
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
                // The counters first, then the tables in what is left of the
                // budget: tables that take too long keep the counters.
                let end = tokio::time::Instant::now() + READ_BUDGET;
                let read = match tokio::time::timeout_at(end, snmp::walk(&client, snmp::COUNTERS))
                    .await
                {
                    Err(_) => Err(format!("read took more than {} s", READ_BUDGET.as_secs())),
                    Ok(Err(e)) => Err(e),
                    Ok(Ok(w)) => {
                        let tables = if want_tables {
                            Some(
                                match tokio::time::timeout_at(
                                    end,
                                    snmp::walk(&client, snmp::TABLES),
                                )
                                .await
                                {
                                    Err(_) => Err(format!(
                                        "tables not read within what was left of the {} s budget",
                                        READ_BUDGET.as_secs()
                                    )),
                                    Ok(r) => r.map(|w| snmp::parse_tables(&w)),
                                },
                            )
                        } else {
                            None
                        };
                        Ok((snmp::parse_read(&w), tables))
                    }
                };
                Got { key, at, t, read }
            });
        }
        let mut samples = Vec::new();
        let mut fresh = false;
        while let Some(done) = set.join_next().await {
            match done {
                Ok(got) => {
                    fresh |= matches!(&got.read, Ok((_, Some(Ok(_)))));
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
            warn!(switch = %s.name, address = %s.address, error = %e, "switches: a switch stopped answering");
        } else if s.answered.is_none() && was.is_none() {
            warn!(switch = %s.name, address = %s.address, error = %e,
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
        match tables {
            Some(Ok(t)) => {
                if kept.tables_error.take().is_some() {
                    info!(switch = %got.key, "switches: a switch's tables read again");
                }
                kept.ifaces = t.ifaces.clone();
                kept.tables = Some((got.at, t));
            }
            Some(Err(e)) => {
                // The counters stay; the names and MAC table are the last.
                if kept.tables_error.as_deref() != Some(e.as_str()) {
                    warn!(switch = %got.key, error = %e, "switches: a switch's tables not read");
                    kept.tables_error = Some(e);
                }
            }
            None => {}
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
            info!(switch = %s.name, address = %s.address, ports = kept.ifaces.iter().filter(|i| i.physical).count(),
                "switches: a switch answers");
        }
        s.answered = Some(got.at);
        s.misses = 0;
        s.error = None;
        let identity = s.name.clone();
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
                (Some((_, old)), Some(dt), Some(new)) => old
                    .get(&i.index)
                    .and_then(|o| rates::step(o, new, dt, speed)),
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
        let at = Instant::now();
        let fresh_after = at - READ_EVERY * 2;
        let stale_after = at - SILENT_LONG;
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
        let mut mikrotiks: BTreeMap<String, String> = BTreeMap::new();
        let mut addresses: Vec<(Ipv4Addr, String)> = Vec::new();
        let mut fresh = Vec::new();
        let mut known_tables = Vec::new();
        let unread = {
            let st = self.latest.read().unwrap_or_else(|e| e.into_inner());
            // The left-out (and twins) first: a read switch's name wins for
            // a MAC both hold.
            for s in st.excluded.values().chain(st.switches.values()) {
                for m in &s.macs {
                    mikrotiks.insert(m.clone(), s.name.clone());
                }
                addresses.push((s.address, s.name.clone()));
            }
            for (key, s) in &st.switches {
                let Some((t_at, t)) = self.kept.get(key).and_then(|k| k.tables.as_ref()) else {
                    continue;
                };
                for (m, n) in &t.neighbours {
                    mikrotiks.entry(names::norm(m)).or_insert_with(|| n.clone());
                }
                if *t_at >= stale_after {
                    known_tables.push(as_macs(&s.name, t));
                }
                if *t_at >= fresh_after {
                    fresh.push(as_macs(&s.name, t));
                }
            }
            super::unread_of(&st, mikrotiks.values(), self.started.elapsed(), at)
        };
        let up = topo::uplinks(&known_tables, &mikrotiks);
        let mut placed = topo::place(&fresh, &unread, &mikrotiks);
        // A device behind its silent switch is held, then placed quietly,
        // and comes back quietly (`switches::placing`): it did not move.
        let learned = |tables: &[topo::SwitchMacs], k: &topo::PortKey| {
            tables
                .iter()
                .find(|s| s.identity.eq_ignore_ascii_case(&k.0))
                .and_then(|s| s.ports.iter().find(|(p, _)| p.eq_ignore_ascii_case(&k.1)))
                .map(|(_, l)| l.clone())
        };
        let mut quiet = std::collections::BTreeSet::new();
        placed.retain(|mac, to| {
            let open = self.plugs.open.get(mac);
            // Where a port leads is topology: an older read of the old
            // port's switch answers it (its last tables may have failed).
            let from = open.and_then(|o| learned(&known_tables, &o.at));
            let to_l = learned(&fresh, to);
            match super::placing(open, to, to_l.as_ref(), from.as_ref(), &mikrotiks, now) {
                super::Placing::Place => true,
                super::Placing::Hold => {
                    debug!(%mac, shows = %super::port_text(to), "switches: a device behind its silent switch, not moved");
                    false
                }
                super::Placing::Quiet => {
                    quiet.insert(mac.clone());
                    true
                }
            }
        });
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
        let mut moves = Vec::new();
        for a in &acts {
            match a {
                plugs::Act::Move { mac, from, to } if quiet.contains(mac) => {
                    info!(device = %k.name(mac).name, %mac, was = %super::port_text(from), port = %super::port_text(to),
                        "switches: a device seen through a silent switch's port, no move");
                }
                plugs::Act::Move { mac, from, to } => {
                    moves.push(super::move_entry(now, &k.name(mac), from, to));
                }
                plugs::Act::Start { mac, at } => {
                    info!(device = %k.name(mac).name, %mac, port = %super::port_text(at), "switches: a device plugged in");
                }
                plugs::Act::Extend { .. } => {}
            }
        }
        if !moves.is_empty() {
            self.changes.log_detected(&moves);
        }
        debug!(
            devices = placed.len(),
            uplinks = up.len(),
            unread = unread.len(),
            names = changed.len(),
            "switches: MAC round"
        );
        // Each Dante device's MACs as last read, kept while it is gone.
        let mut dante: BTreeMap<String, std::collections::BTreeSet<String>> = BTreeMap::new();
        for (mac, names) in &k.dante {
            for n in names {
                let of = dante.entry(n.to_ascii_lowercase()).or_default();
                of.insert(mac.clone());
            }
        }
        let mut st = self.latest.write().unwrap_or_else(|e| e.into_inner());
        st.dante_macs.append(&mut dante);
        for sw in &fresh {
            let Some(s) = st.switches.values_mut().find(|s| s.name == sw.identity) else {
                continue;
            };
            s.learned = Some(at);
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
        for (name, host, _) in &self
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_mndp_port_says_why() {
        // The reader binds 0.0.0.0:5678; a second bind of the same port
        // from this process fails with the reason in words.
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let first = bind_mndp().await;
            let second = bind_mndp().await;
            match (first, second) {
                (Ok(_), Err(e)) => assert!(e.starts_with("MNDP port 5678 not open: "), "{e}"),
                // The port is held by something else on this host: both say so.
                (Err(e), _) => assert!(e.starts_with("MNDP port 5678 not open: "), "{e}"),
                (Ok(_), Ok(_)) => panic!("the port bound twice"),
            }
        });
    }
}
