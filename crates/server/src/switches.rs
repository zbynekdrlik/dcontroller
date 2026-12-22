//! The switch reader (#215): every MikroTik on the box's LAN, found by
//! MNDP (never listed in the config: the rig is cabled differently at every
//! event), read over SNMP v2c with the config's community, read-only. Every
//! [`READ_EVERY`] each switch's port counters (rates, FCS errors, drops)
//! go to the history DB; every [`TABLES_EVERY`]th read also its port names
//! and MAC table, from which the uplinks, the device on each port and its
//! moves are worked out (`reader.rs`). A switch that does not answer is said
//! once in the log, shown as `no answer` and asked again; it never holds up
//! the others; one MNDP no longer hears for [`SILENT_LONG`] is forgotten.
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
mod reader;
pub mod snmp;
pub mod store;
pub mod topo;

use std::collections::{BTreeMap, BTreeSet};
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use dcontroller_api::switch::PortMac;
use serde::Deserialize;
use tracing::{error, info};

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
/// A switch that never answered is taken as not read (SNMP off) only once
/// it was heard this long: at power-on SNMP can come up after MNDP.
pub const NEVER_AFTER: Duration = Duration::from_secs(120);
/// A switch silent this long is not read (the devices behind it are on the
/// port leading to it); one MNDP has not heard this long is forgotten; a
/// MikroTik only a neighbour table names is not read once the reader has
/// run this long.
pub const SILENT_LONG: Duration = Duration::from_secs(600);
/// A device seen on a port this recently is on it now.
pub const NOW_S: i64 = 3 * TABLES_EVERY_S;
/// How often a missing LAN or a taken MNDP port is tried again.
pub const RETRY: Duration = Duration::from_secs(5);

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
    /// Its name on the page and in the history: its identity.
    pub name: String,
    /// Every MAC it announced from (a switch can from several interfaces):
    /// a rename is found by them.
    pub macs: BTreeSet<String>,
    pub address: Ipv4Addr,
    /// When MNDP first and last heard it.
    pub found: Instant,
    pub last_heard: Instant,
    pub answered: Option<Instant>,
    /// When its ports last got their devices from its MAC table.
    pub learned: Option<Instant>,
    pub error: Option<String>,
    pub misses: u32,
    pub ports: Vec<PortNow>,
}

impl Seen {
    /// A switch MNDP just announced, not asked yet.
    pub fn new(heard: mndp::Announce, address: Ipv4Addr, now: Instant) -> Self {
        Seen {
            name: heard.identity.clone(),
            macs: (!heard.mac.is_empty())
                .then(|| heard.mac.clone())
                .into_iter()
                .collect(),
            heard,
            address,
            found: now,
            last_heard: now,
            answered: None,
            learned: None,
            error: None,
            misses: 0,
            ports: Vec::new(),
        }
    }

    /// `ok`, `no answer` or `not asked yet`: one that answered stays `ok`
    /// until [`MISSES`] failed reads in a row; one that never did is `no
    /// answer` after its first.
    pub fn state(&self) -> &'static str {
        match (self.answered, self.misses, &self.error) {
            (_, _, None) if self.answered.is_none() => dcontroller_api::switch::NOT_ASKED,
            (Some(_), m, _) if m < MISSES => dcontroller_api::switch::OK,
            _ => dcontroller_api::switch::NO_ANSWER,
        }
    }

    /// Whether it is forgotten: MNDP has not heard it for [`SILENT_LONG`]
    /// and it does not answer (one still answering stays, MNDP may be off
    /// on it).
    pub fn gone(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.last_heard) >= SILENT_LONG
            && (self.unread(now) || self.misses >= MISSES)
    }

    /// Whether it is not read now: it never answered though heard for
    /// [`NEVER_AFTER`] and asked [`MISSES`] times, or it has been silent for
    /// [`SILENT_LONG`].
    pub fn unread(&self, now: Instant) -> bool {
        match self.answered {
            None => {
                self.misses >= MISSES && now.saturating_duration_since(self.found) >= NEVER_AFTER
            }
            Some(t) => now.saturating_duration_since(t) >= SILENT_LONG,
        }
    }
}

/// The reader's state, behind a lock for the API.
#[derive(Debug, Default)]
pub struct State {
    pub enabled: bool,
    /// Why no switch can be found (no LAN, MNDP port taken).
    pub error: Option<String>,
    /// By [`key_of`]: its identity, case aside (a renamed switch is found
    /// by its MAC and moves to its new key, `reader.rs`).
    pub switches: BTreeMap<String, Seen>,
    /// The ones the config leaves out, never read.
    pub excluded: BTreeMap<String, Seen>,
    /// Each Dante device's MACs as last read in this run, by its name in
    /// lower case: its card stays where it is while the device is gone.
    pub dante_macs: BTreeMap<String, BTreeSet<String>>,
    /// The closed stretches' figures for the Devices list (`store.rs`).
    pub stints: Arc<store::StintCache>,
}

pub type Latest = Arc<RwLock<State>>;

/// What the reader names the devices with: the other readers' state.
#[derive(Clone)]
pub struct Sources {
    pub dante: crate::dante::Shared,
    pub video: crate::video::Latest,
    pub services: Arc<crate::services::Services>,
}

/// The key a switch is kept under: its identity, case aside, the name its
/// port history is kept by (owner 8.12.2026: keyed by identity or MAC,
/// never by its address).
pub fn key_of(a: &mndp::Announce) -> String {
    a.identity.to_lowercase()
}

/// What an announcement is to the switches kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fate {
    /// A switch kept under its identity: updated.
    Known,
    /// A switch kept under another identity, found by one of its MACs:
    /// renamed from that key (`left_out`: it was in the left-out map).
    Renamed { from: String, left_out: bool },
    /// Another switch under an identity already kept: another MAC at
    /// another address (two left at RouterOS's default "MikroTik"). Not
    /// read: it would mix its counters with the first one's under one name.
    Twin,
    /// A new switch.
    New,
}

/// The [`Fate`] of announcement `a`, heard at `address`.
pub fn fate(st: &State, a: &mndp::Announce, address: Ipv4Addr) -> Fate {
    let key = key_of(a);
    if let Some(s) = st.switches.get(&key).or_else(|| st.excluded.get(&key)) {
        let other = !a.mac.is_empty() && !s.macs.is_empty() && !s.macs.contains(&a.mac);
        return if other && s.address != address {
            Fate::Twin
        } else {
            Fate::Known
        };
    }
    if !a.mac.is_empty() {
        for (left_out, map) in [(false, &st.switches), (true, &st.excluded)] {
            if let Some((k, _)) = map.iter().find(|(_, s)| s.macs.contains(&a.mac)) {
                return Fate::Renamed {
                    from: k.clone(),
                    left_out,
                };
            }
        }
    }
    Fate::New
}

/// The address SNMP asks a switch on: the one its announcement names when
/// that lies on the LAN, else the one it came from (never off the LAN).
pub fn address_of(a: &mndp::Announce, src: Ipv4Addr, lan: Ipv4Addr, mask: Ipv4Addr) -> Ipv4Addr {
    a.ipv4
        .filter(|ip| mndp::on_network(*ip, lan, mask))
        .unwrap_or(src)
}

/// The MikroTiks not read now: the ones left out, the ones [`Seen::unread`]
/// says so, and, once the reader has run [`SILENT_LONG`], the ones only a
/// neighbour table names (MNDP never heard them on the LAN). `named` is
/// every MikroTik identity known by MAC.
pub fn unread_of<'a>(
    st: &State,
    named: impl Iterator<Item = &'a String>,
    running: Duration,
    now: Instant,
) -> BTreeSet<String> {
    let mut out: BTreeSet<String> = st.excluded.values().map(|s| s.name.clone()).collect();
    out.extend(
        st.switches
            .values()
            .filter(|s| s.unread(now))
            .map(|s| s.name.clone()),
    );
    if running >= SILENT_LONG {
        let heard: BTreeSet<String> = st
            .switches
            .values()
            .chain(st.excluded.values())
            .map(|s| s.heard.identity.to_lowercase())
            .collect();
        out.extend(
            named
                .filter(|id| !heard.contains(&id.to_lowercase()))
                .cloned(),
        );
    }
    out
}

/// Whether a port that learned `learned` leads to the switch `to` (it
/// learned one of its MACs).
pub fn behind(
    learned: &BTreeSet<String>,
    was_on: &str,
    mikrotiks: &BTreeMap<String, String>,
) -> bool {
    learned.iter().any(|m| {
        mikrotiks
            .get(m)
            .is_some_and(|id| id.eq_ignore_ascii_case(was_on))
    })
}

/// What the MAC round does with a device the tables place on `to`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placing {
    /// On that port, as the tables say (a move when it was elsewhere).
    Place,
    /// Not placed this round: it shows behind the port leading to the switch
    /// it was on, which is silent now (within a stretch's gap).
    Hold,
    /// On that port with no change entry: its switch has been silent past
    /// the gap (it shows on the port leading to it), or it is back on its
    /// switch after such a stretch. It did not move.
    Quiet,
}

/// The [`Placing`] of a device whose last stretch is `open` (`None`: never
/// seen), placed on `to` at `now`; `learned_to` is what the new port
/// learned this round, `learned_from` what the old port learned in its
/// switch's last tables (up to [`SILENT_LONG`] old: where a port leads is
/// topology); `None`: not read.
pub fn placing(
    open: Option<&plugs::Open>,
    to: &topo::PortKey,
    learned_to: Option<&BTreeSet<String>>,
    learned_from: Option<&BTreeSet<String>>,
    mikrotiks: &BTreeMap<String, String>,
    now: i64,
) -> Placing {
    let Some(o) = open else {
        return Placing::Place;
    };
    if o.at.0.eq_ignore_ascii_case(&to.0) {
        return Placing::Place;
    }
    if learned_to.is_some_and(|l| behind(l, &o.at.0, mikrotiks)) {
        return if now - o.last <= plugs::GAP_S {
            Placing::Hold
        } else {
            Placing::Quiet
        };
    }
    // Its last stretch was on a port leading to the switch it shows on
    // now: it was only seen from there while that switch was silent.
    if learned_from.is_some_and(|l| behind(l, &to.0, mikrotiks)) {
        return Placing::Quiet;
    }
    Placing::Place
}

/// The interface of the default route (`/proc/net/route`).
pub fn default_route_iface(table: &str) -> Option<String> {
    table.lines().skip(1).find_map(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        (f.len() > 2 && f[1] == "00000000").then(|| f[0].to_owned())
    })
}

/// The LAN the switches are read on: its name, IPv4 and netmask; never the
/// Dante leg.
fn lan(cfg: &Config, dante: Option<&str>) -> Result<(String, Ipv4Addr, Ipv4Addr), String> {
    let iface = match &cfg.interface {
        Some(i) => i.clone(),
        None => std::fs::read_to_string("/proc/net/route")
            .ok()
            .as_deref()
            .and_then(default_route_iface)
            .ok_or("no default route to find the LAN by (set [switches] interface)")?,
    };
    if Some(iface.as_str()) == dante {
        return Err(format!(
            "the LAN interface {iface} is the Dante interface: no switch is read on the Dante leg"
        ));
    }
    let ip = crate::dante::interface_ipv4(&iface)?;
    let mask = crate::dante::interface_netmask(&iface, ip)
        .ok_or_else(|| format!("interface {iface} has no netmask for {ip}"))?;
    Ok((iface, ip, mask))
}

/// Starts the reader on its own thread when the config has `[switches]`.
/// A LAN with no IPv4 yet (a late DHCP) is tried again every [`RETRY`].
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
    std::thread::Builder::new()
        .name("switches".into())
        .spawn(move || {
            let mut said: Option<String> = None;
            let lan = loop {
                match lan(&cfg, dante_interface.as_deref()) {
                    Ok(l) => break l,
                    Err(e) => {
                        if said.as_deref() != Some(e.as_str()) {
                            error!(error = %e, "switches: no LAN to read the switches on, trying again");
                            latest.write().unwrap_or_else(|e| e.into_inner()).error = Some(e.clone());
                            said = Some(e);
                        }
                        if stop.load(Ordering::Relaxed) {
                            return;
                        }
                        std::thread::sleep(RETRY);
                    }
                }
            };
            latest.write().unwrap_or_else(|e| e.into_inner()).error = None;
            info!(interface = %lan.0, address = %lan.1, exclude = ?cfg.exclude, "switches: reading the MikroTiks on the LAN");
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
            let r = reader::Reader::new(cfg, lan, latest, history, changes, sources);
            rt.block_on(r.run(stop));
        })
        .expect("spawn the switch reader");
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
        let e = lan(&leg, Some("enp2s0.70")).unwrap_err();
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

    fn seen(id: &str, at: Instant) -> Seen {
        Seen::new(
            mndp::Announce {
                identity: id.into(),
                ..mndp::Announce::default()
            },
            Ipv4Addr::LOCALHOST,
            at,
        )
    }

    #[test]
    fn a_switch_is_ok_while_it_answers_and_no_answer_once_silent() {
        let t0 = Instant::now();
        let mut s = seen("sw", t0);
        assert_eq!(s.state(), "not asked yet");
        s.error = Some("no answer".into());
        s.misses = 1;
        assert_eq!(s.state(), "no answer");
        s.answered = Some(t0);
        assert_eq!(s.state(), "ok");
        s.misses = MISSES;
        assert_eq!(s.state(), "no answer");
    }

    #[test]
    fn a_switch_is_unread_only_once_it_is_known_not_to_answer() {
        let t0 = Instant::now();
        let later = |d: Duration| t0 + d;
        let mut st = State::default();
        // Not asked yet; asked and missed once (SNMP may come up after
        // MNDP at power-on): read, its devices wait.
        let mut fresh = seen("stage_av_switch", t0);
        st.switches.insert("stage_av_switch".into(), fresh.clone());
        let none: Vec<String> = Vec::new();
        assert!(
            unread_of(
                &st,
                none.iter(),
                Duration::ZERO,
                later(Duration::from_secs(1))
            )
            .is_empty()
        );
        fresh.misses = MISSES;
        st.switches.insert("stage_av_switch".into(), fresh.clone());
        assert!(
            unread_of(
                &st,
                none.iter(),
                Duration::ZERO,
                later(Duration::from_secs(60))
            )
            .is_empty()
        );
        // Never answered, heard for two minutes, asked three times: SNMP off.
        assert_eq!(
            unread_of(&st, none.iter(), Duration::ZERO, later(NEVER_AFTER)),
            ["stage_av_switch".to_owned()].into()
        );
        // Answered, then silent: read for ten minutes, then not.
        let mut silent = seen("foh1", t0);
        silent.answered = Some(t0);
        silent.misses = 50;
        st.switches.insert("foh1".into(), silent);
        assert!(
            !unread_of(
                &st,
                none.iter(),
                Duration::ZERO,
                later(Duration::from_secs(300))
            )
            .contains("foh1")
        );
        assert!(unread_of(&st, none.iter(), Duration::ZERO, later(SILENT_LONG)).contains("foh1"));
        // Left out by the config: never read.
        st.excluded
            .insert("poe-switch".into(), seen("poe-switch", t0));
        assert!(unread_of(&st, none.iter(), Duration::ZERO, t0).contains("poe-switch"));
        // Only a neighbour table names it: read (unplaced) until the reader
        // has heard MNDP for ten minutes.
        let named = ["far-away".to_owned(), "FOH1".to_owned()];
        assert!(!unread_of(&st, named.iter(), Duration::from_secs(60), t0).contains("far-away"));
        let u = unread_of(&st, named.iter(), SILENT_LONG, t0);
        assert!(u.contains("far-away"));
        // One MNDP hears is not named twice.
        assert!(!u.contains("FOH1"));
    }

    fn announce(id: &str, mac: &str) -> mndp::Announce {
        mndp::Announce {
            identity: id.into(),
            mac: mac.into(),
            ..mndp::Announce::default()
        }
    }

    #[test]
    fn an_announcement_is_known_renamed_a_twin_or_new() {
        let t0 = Instant::now();
        let at = |n: u8| Ipv4Addr::new(10, 0, 0, n);
        let mut st = State::default();
        assert_eq!(fate(&st, &announce("stage", "aa"), at(1)), Fate::New);
        st.switches.insert(
            "stage".into(),
            Seen::new(announce("stage", "aa"), at(1), t0),
        );
        assert_eq!(fate(&st, &announce("stage", "aa"), at(1)), Fate::Known);
        // A case-only rename is the same key.
        assert_eq!(fate(&st, &announce("STAGE", "aa"), at(1)), Fate::Known);
        // The same switch from another interface at its address.
        assert_eq!(fate(&st, &announce("stage", "ab"), at(1)), Fate::Known);
        // Another switch under the same identity elsewhere: a twin.
        assert_eq!(fate(&st, &announce("stage", "bb"), at(2)), Fate::Twin);
        // Renamed: its MAC under a new identity.
        assert_eq!(
            fate(&st, &announce("stage_av_switch", "aa"), at(1)),
            Fate::Renamed {
                from: "stage".into(),
                left_out: false
            }
        );
        // Also by a second MAC it announced from before.
        st.switches
            .get_mut("stage")
            .unwrap()
            .macs
            .insert("ab".into());
        assert_eq!(
            fate(&st, &announce("stage_av_switch", "ab"), at(1)),
            Fate::Renamed {
                from: "stage".into(),
                left_out: false
            }
        );
        // A left-out one renamed is found in its map.
        st.excluded
            .insert("poe".into(), Seen::new(announce("poe", "cc"), at(3), t0));
        assert_eq!(
            fate(&st, &announce("poe-switch", "cc"), at(3)),
            Fate::Renamed {
                from: "poe".into(),
                left_out: true
            }
        );
        assert_eq!(key_of(&announce("Stage_AV", "aa")), "stage_av");
    }

    #[test]
    fn a_device_behind_its_silent_switch_is_held_then_placed_quietly_and_back_quietly() {
        let mikrotiks: BTreeMap<String, String> = [
            ("st".to_owned(), "stage_av_switch".to_owned()),
            ("r".to_owned(), "router_snv".to_owned()),
        ]
        .into();
        let on_stage = plugs::Open {
            at: ("stage_av_switch".into(), "ether8".into()),
            first: 0,
            last: 1000,
        };
        let up: topo::PortKey = ("router_snv".into(), "sfp-sfpplus2".into());
        let towards_stage: BTreeSet<String> = ["st".to_owned(), "mics".to_owned()].into();
        // Never seen: placed. The same switch: placed (a move or not).
        assert_eq!(
            placing(None, &up, None, None, &mikrotiks, 1030),
            Placing::Place
        );
        let same: topo::PortKey = ("stage_av_switch".into(), "ether5".into());
        assert_eq!(
            placing(Some(&on_stage), &same, None, None, &mikrotiks, 1030),
            Placing::Place
        );
        // Its switch silent: held within the gap, then placed quietly.
        assert_eq!(
            placing(
                Some(&on_stage),
                &up,
                Some(&towards_stage),
                None,
                &mikrotiks,
                1030
            ),
            Placing::Hold
        );
        assert_eq!(
            placing(
                Some(&on_stage),
                &up,
                Some(&towards_stage),
                None,
                &mikrotiks,
                1000 + plugs::GAP_S + 1
            ),
            Placing::Quiet
        );
        // Its switch read again: back on its port, quietly.
        let quiet_up = plugs::Open {
            at: up.clone(),
            first: 2000,
            last: 9000,
        };
        assert_eq!(
            placing(
                Some(&quiet_up),
                &("stage_av_switch".into(), "ether8".into()),
                None,
                Some(&towards_stage),
                &mikrotiks,
                9030
            ),
            Placing::Quiet
        );
        // A real move to another switch's port that leads nowhere near it.
        let foh: topo::PortKey = ("foh1_audio_switch".into(), "ether5".into());
        let alone: BTreeSet<String> = ["mics".to_owned()].into();
        assert_eq!(
            placing(
                Some(&on_stage),
                &foh,
                Some(&alone),
                Some(&alone),
                &mikrotiks,
                1030
            ),
            Placing::Place
        );
    }

    #[test]
    fn a_switch_is_asked_only_on_the_lan() {
        let lan = (
            Ipv4Addr::new(10, 77, 9, 205),
            Ipv4Addr::new(255, 255, 254, 0),
        );
        let src = Ipv4Addr::new(10, 77, 9, 2);
        let mut a = announce("sw", "aa");
        a.ipv4 = Some(Ipv4Addr::new(10, 77, 8, 1));
        assert_eq!(
            address_of(&a, src, lan.0, lan.1),
            Ipv4Addr::new(10, 77, 8, 1)
        );
        // An address off the LAN (spoofed, another leg) is not taken.
        a.ipv4 = Some(Ipv4Addr::new(8, 8, 8, 8));
        assert_eq!(address_of(&a, src, lan.0, lan.1), src);
        a.ipv4 = None;
        assert_eq!(address_of(&a, src, lan.0, lan.1), src);
    }

    #[test]
    fn a_switch_mndp_no_longer_hears_is_forgotten_once_it_does_not_answer() {
        let t0 = Instant::now();
        let mut s = seen("sw", t0);
        let later = t0 + SILENT_LONG;
        // Still answering SNMP this round: kept (MNDP may be off on it).
        s.answered = Some(later);
        assert!(!s.gone(later));
        s.misses = MISSES;
        assert!(s.gone(later));
        // Heard a minute ago: kept.
        s.last_heard = later - Duration::from_secs(60);
        assert!(!s.gone(later));
    }

    #[test]
    fn a_device_showing_behind_the_port_to_its_silent_switch_has_not_moved() {
        let mikrotiks: BTreeMap<String, String> =
            [("st".to_owned(), "stage_av_switch".to_owned())].into();
        let towards_stage: BTreeSet<String> = ["st".to_owned(), "mics".to_owned()].into();
        assert!(behind(&towards_stage, "Stage_AV_Switch", &mikrotiks));
        let elsewhere: BTreeSet<String> = ["mics".to_owned()].into();
        assert!(!behind(&elsewhere, "stage_av_switch", &mikrotiks));
    }
}
