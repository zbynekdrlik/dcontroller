//! The Dante side: device discovery and read-only channel reads through
//! dstack. Nothing here writes to any device: no write call
//! of `arc::control` is used.
//!
//! One thread owns discovery and the reads. A device is read when it is
//! listed, when its records change, and every [`REFRESH`] after its last
//! read. The HTTP side only reads the shared [`State`].

use std::collections::{BTreeMap, BTreeSet};
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use dstack::arc::client::{Exchange, REPLY_TIMEOUT, ReadError, Udp, read_directory};
use dstack::arc::control::{self, Call};
use dstack::arc::flows::{Flows, ListForm};
use dstack::ctl::Requests;
use dstack::discover::{Change, Device, Discovery};
use dstack::info::client::{
    self as info_client, Board, ClockStatus, NetInterface, Product, SampleRate,
};
use mcontrol_api as api;
use tracing::{debug, info, warn};

use crate::history::FlowInfo;
use crate::{carriage, samename};

/// How often a listed device is read again.
pub const REFRESH: Duration = Duration::from_secs(30);
/// How long the thread waits for a discovery change before it looks for due reads.
const TICK: Duration = Duration::from_millis(500);
/// How long a product or board info ask waits for its reply.
const INFO_WAIT: Duration = Duration::from_secs(1);

/// Discovery's table plus each device's last read.
#[derive(Debug, Default)]
pub struct State {
    enabled: bool,
    /// When this discovery started (unix seconds).
    started_at: u64,
    /// The Dante interface's netmask, once known.
    netmask: Option<Ipv4Addr>,
    /// Our address on the Dante interface while discovery runs.
    ip: Option<Ipv4Addr>,
    interface: Option<String>,
    error: Option<String>,
    devices: BTreeMap<String, Entry>,
    /// Whether live flows carry the connected subscriptions (#163).
    carriage: crate::carriage::Tracker,
    /// Per receiver (lower case): its checked subscriptions.
    carried: BTreeMap<String, Vec<api::Carriage>>,
    /// Per receiver (lower case): its flows that get nothing, as its own
    /// heartbeats say (#473, `latency::Quiet`).
    silent: BTreeMap<String, Vec<FlowInfo>>,
    /// dstack's same-name warning as last asked (#169).
    same_names: Vec<api::SameName>,
    /// When this discovery started and when its thread last showed life (a
    /// device read, the same names asked every [`samename::ASK`]), on the
    /// monotonic clock: what the alarms go by (#259).
    begun: Option<Instant>,
    alive: Option<Instant>,
}

#[derive(Debug)]
struct Entry {
    device: Device,
    /// When discovery first listed it (unix seconds).
    seen_at: u64,
    channels: Option<api::Channels>,
    settings: Option<api::Settings>,
    /// Read once per listing (again when its records change).
    info: Option<api::Info>,
    /// The last clock read: the status, or why there is none.
    clock: Option<Result<api::Clock, String>>,
    /// The last network read: the interfaces, or why there are none.
    network: Option<Result<Vec<api::NetPort>, String>>,
    /// The port mode that read gave, when the device offers one (#268).
    port_mode: Option<api::netcfg::PortModes>,
    read_at: Option<u64>,
    error: Option<String>,
    /// When the next read is due; `None` = now.
    due: Option<Instant>,
    /// When mcontrol itself last changed the device: a read begun
    /// before that is dropped (it would log our change back as foreign).
    own_at: Option<Instant>,
    /// RX channels whose subscription stopped receiving (logged), so its
    /// recovery is logged too.
    down: BTreeSet<u16>,
    /// Status changes a read outside the periodic loop found (after our own
    /// change), logged with the next periodic read.
    pending_status: Vec<api::ChangeEntry>,
    /// Its TX flows at the last read, while a listed receiver subscribes to
    /// it (#163); `None` when not read then. The list form that answered
    /// is asked first next time.
    flows: Option<Result<Flows, String>>,
    flow_form: ListForm,
    /// Its good reads so far: a flow check is confirmed by a later read.
    reads: u64,
    /// Until when it is read every [`carriage::FAST`] instead of every
    /// [`REFRESH`] (#163).
    watch_until: Option<Instant>,
}

pub use mcontrol_api::OUTSIDE;

/// The changes-log kind of a subscription that stopped or started
/// receiving again.
pub const STATUS: &str = "status";
/// Who a status change is logged as: the device reported it.
pub const DEVICE_STATUS: &str = "device status";

/// The subscriptions of `device` that stopped receiving between two reads,
/// and those that receive again after a logged stop (`down` keeps which
/// stopped). A new or removed subscription, or a first read, is no status
/// change; a subscription that never received (pending since it was made)
/// logs nothing until it has received once.
pub fn status_changes(
    device: &str,
    before: Option<&api::Channels>,
    after: &api::Channels,
    down: &mut BTreeSet<u16>,
    unix: u64,
) -> Vec<api::ChangeEntry> {
    let mut out = Vec::new();
    let Some(old) = before else {
        return out;
    };
    for new in &after.rx {
        let was = old.rx.iter().find(|r| r.channel == new.channel);
        let same = was.is_some_and(|w| w.source.is_some() && w.source == new.source);
        let Some(was) = was.filter(|_| same) else {
            down.remove(&new.channel);
            continue;
        };
        let entry = |ok: bool, message: String| api::ChangeEntry {
            at: unix,
            user: DEVICE_STATUS.into(),
            kind: STATUS.into(),
            what: "rx".into(),
            rx_device: device.to_owned(),
            rx_channel: new.channel,
            rx_label: new.label.clone(),
            before: was.source.clone(),
            after: new.source.clone(),
            name_before: was.status.clone(),
            name_after: new.status.clone(),
            ok,
            message,
            ..api::ChangeEntry::default()
        };
        if was.receiving() && !new.receiving() {
            down.insert(new.channel);
            let why = new.status.clone().unwrap_or_else(|| "no status".into());
            out.push(entry(false, format!("stopped receiving: {why}")));
        } else if !was.receiving() && new.receiving() && down.remove(&new.channel) {
            out.push(entry(true, "receiving again".into()));
        }
    }
    out
}

/// Where changes seen on the network go (the changes log).
pub type ChangeSink = Arc<dyn Fn(&[api::ChangeEntry]) + Send + Sync>;

/// What changed on device `device` between two reads, as changes made
/// outside mcontrol at `unix`: RX subscription sources and labels, TX
/// labels (by channel number), the configured latency and the sample rate.
/// Nothing for the first read, or a setting a read did not answer.
pub fn detect(
    device: &str,
    before: (Option<&api::Channels>, Option<&api::Settings>),
    after: (&api::Channels, Option<&api::Settings>),
    unix: u64,
) -> Vec<api::ChangeEntry> {
    let mut out = Vec::new();
    let base = || api::ChangeEntry {
        at: unix,
        user: OUTSIDE.into(),
        rx_device: device.to_owned(),
        ok: true,
        message: "seen on the network: changed outside mcontrol".into(),
        ..api::ChangeEntry::default()
    };
    if let Some(old) = before.0 {
        for new in &after.0.rx {
            let Some(was) = old.rx.iter().find(|r| r.channel == new.channel) else {
                continue;
            };
            if was.label != new.label {
                out.push(api::ChangeEntry {
                    kind: "rename".into(),
                    what: "rx".into(),
                    rx_channel: new.channel,
                    rx_label: new.label.clone(),
                    name_before: Some(was.label.clone()),
                    name_after: Some(new.label.clone()),
                    ..base()
                });
            }
            if was.source != new.source {
                out.push(api::ChangeEntry {
                    kind: "subscription".into(),
                    rx_channel: new.channel,
                    rx_label: new.label.clone(),
                    before: was.source.clone(),
                    after: new.source.clone(),
                    ..base()
                });
            }
        }
        for new in &after.0.tx {
            if let Some(was) = old.tx.iter().find(|t| t.channel == new.channel)
                && was.label != new.label
            {
                out.push(api::ChangeEntry {
                    kind: "rename".into(),
                    what: "tx".into(),
                    rx_channel: new.channel,
                    rx_label: new.label.clone(),
                    name_before: Some(was.label.clone()),
                    name_after: Some(new.label.clone()),
                    ..base()
                });
            }
        }
    }
    if let (Some(old), Some(new)) = (before.1, after.1) {
        let setting = |what: &str, was: Option<String>, now: Option<String>| api::ChangeEntry {
            kind: "setting".into(),
            what: what.into(),
            name_before: was,
            name_after: now,
            ..base()
        };
        let lat = |s: &api::Settings| {
            s.latency_configured_us
                .map(|us| crate::change::setting_text(api::Setting::LatencyUs(us)))
        };
        if old.latency_configured_us.is_some()
            && new.latency_configured_us.is_some()
            && old.latency_configured_us != new.latency_configured_us
        {
            out.push(setting("latency", lat(old), lat(new)));
        }
        let rate = |s: &api::Settings| {
            s.sample_rate
                .map(|hz| crate::change::setting_text(api::Setting::SampleRateHz(hz)))
        };
        if old.sample_rate.is_some()
            && new.sample_rate.is_some()
            && old.sample_rate != new.sample_rate
        {
            out.push(setting("sample_rate", rate(old), rate(new)));
        }
    }
    out
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The state the HTTP side reads.
pub type Shared = Arc<RwLock<State>>;

impl State {
    /// Discovery is off: `error` says why (`None` when no interface is configured).
    pub fn off(interface: Option<String>, error: Option<String>) -> Self {
        State {
            enabled: false,
            started_at: unix_now(),
            netmask: None,
            ip: None,
            interface,
            error,
            devices: BTreeMap::new(),
            carriage: carriage::Tracker::default(),
            carried: BTreeMap::new(),
            silent: BTreeMap::new(),
            same_names: Vec::new(),
            begun: None,
            alive: None,
        }
    }

    /// Discovery runs on `interface`, from our address `ip`.
    pub fn on(interface: String, ip: Ipv4Addr) -> Self {
        Self::on_at(interface, ip, unix_now())
    }

    /// [`State::on`], started at unix second `unix`.
    pub fn on_at(interface: String, ip: Ipv4Addr, unix: u64) -> Self {
        State {
            enabled: true,
            started_at: unix,
            netmask: None,
            ip: Some(ip),
            interface: Some(interface),
            error: None,
            devices: BTreeMap::new(),
            carriage: carriage::Tracker::default(),
            carried: BTreeMap::new(),
            silent: BTreeMap::new(),
            same_names: Vec::new(),
            begun: Some(Instant::now()),
            alive: Some(Instant::now()),
        }
    }

    /// The Dante interface's netmask: a device whose ARC address is
    /// outside its subnet is not listed. A host-only mask (/32, a networkd
    /// leg whose subnet route sits in its own table) names no subnet, so it
    /// filters nothing (#115).
    pub fn set_netmask(&mut self, mask: Ipv4Addr) {
        self.netmask = (mask != Ipv4Addr::BROADCAST).then_some(mask);
    }

    /// Whether `ip` is in the Dante interface's subnet (always, until the
    /// netmask is known).
    fn in_subnet(&self, ip: Ipv4Addr) -> bool {
        match (self.ip, self.netmask) {
            (Some(ours), Some(mask)) => {
                u32::from(ours) & u32::from(mask) == u32::from(ip) & u32::from(mask)
            }
            _ => true,
        }
    }

    /// Applies one discovery change now. A new or changed device is due
    /// for a read.
    pub fn apply(&mut self, change: Change) {
        self.apply_at(change, unix_now());
    }

    /// [`State::apply`] at unix second `unix`: a newly listed device is
    /// seen from then on.
    pub fn apply_at(&mut self, change: Change, unix: u64) {
        match change {
            Change::Added(device) | Change::Changed(device) => {
                let key = device.name.to_ascii_lowercase();
                if !self.in_subnet(*device.arc.ip()) {
                    // Seen through an mDNS reflector from another subnet:
                    // not reachable over the Dante leg.
                    if self.devices.remove(&key).is_some() {
                        info!(device = %device.name, arc = %device.arc, "dante: device left the Dante subnet, not listed");
                    } else {
                        debug!(device = %device.name, arc = %device.arc, "dante: device outside the Dante subnet, not listed");
                    }
                    return;
                }
                // A transmitter that re-announces (a restart) may come back
                // with its flows changed: watch it and its receivers (#163).
                let watched = self.listeners(&device.name);
                match self.devices.get_mut(&key) {
                    Some(e) => {
                        e.device = device;
                        e.info = None;
                        e.due = None;
                    }
                    None => {
                        self.devices.insert(
                            key.clone(),
                            Entry {
                                device,
                                seen_at: unix,
                                channels: None,
                                settings: None,
                                info: None,
                                clock: None,
                                network: None,
                                port_mode: None,
                                own_at: None,
                                down: BTreeSet::new(),
                                pending_status: Vec::new(),
                                flows: None,
                                flow_form: ListForm::default(),
                                reads: 0,
                                watch_until: None,
                                read_at: None,
                                error: None,
                                due: None,
                            },
                        );
                    }
                }
                if !watched.is_empty() {
                    let name = self.devices.get(&key).map(|e| e.device.name.clone());
                    self.watch(watched.iter().cloned().chain(name), Instant::now());
                }
            }
            Change::Removed(name) => {
                self.devices.remove(&name.to_ascii_lowercase());
            }
        }
    }

    /// The devices whose read is due at `now`.
    pub fn due(&self, now: Instant) -> Vec<Device> {
        self.devices
            .values()
            .filter(|e| e.due.is_none_or(|d| d <= now))
            .map(|e| e.device.clone())
            .collect()
    }

    /// Stores a read of `device` (still listed under that name) made at
    /// `now`; the next is due [`REFRESH`] later. A failed read keeps the
    /// previous channels and records the error.
    pub fn record(
        &mut self,
        device: &Device,
        result: Result<Read, String>,
        now: Instant,
        unix: u64,
    ) {
        let found = self.record_read(device, result, now, now, unix);
        // Our own change's read: only its status changes are kept, for the
        // next periodic read to log.
        if let Some(e) = self.devices.get_mut(&device.name.to_ascii_lowercase()) {
            e.pending_status
                .extend(found.into_iter().filter(|c| c.kind == STATUS));
        }
    }

    /// Stores dstack's same-name warning (#169), as shown on every page.
    pub fn set_same_names(&mut self, list: Vec<api::SameName>) {
        self.same_names = list;
        self.alive = Some(Instant::now());
    }

    /// Marks that mcontrol itself is changing `device` now: a read begun
    /// before this is dropped, so our change is never logged back as one
    /// made outside.
    pub fn own_change(&mut self, device: &Device) {
        if let Some(e) = self.devices.get_mut(&device.name.to_ascii_lowercase()) {
            e.own_at = Some(Instant::now());
        }
    }

    /// Our own rename of device `old` to `new` went through. The device moves
    /// its own subscriptions to the new name (other devices keep theirs), so
    /// what is kept of it, under either name while discovery catches up,
    /// moves too: the next read must not log that as a foreign change. A read
    /// begun before now may hold either state and is dropped.
    pub fn own_rename(&mut self, old: &str, new: &str) {
        let now = Instant::now();
        for name in [old, new] {
            let Some(e) = self.devices.get_mut(&name.to_ascii_lowercase()) else {
                continue;
            };
            e.own_at = Some(now);
            for r in e.channels.iter_mut().flat_map(|c| c.rx.iter_mut()) {
                if let Some(s) = &mut r.source
                    && s.device.eq_ignore_ascii_case(old)
                {
                    new.clone_into(&mut s.device);
                }
            }
        }
    }

    /// As [`State::record`] for a read begun at `started`, returning what it
    /// shows changed since the last read (made outside mcontrol). A read
    /// begun before our own last change is dropped whole.
    pub fn record_read(
        &mut self,
        device: &Device,
        result: Result<Read, String>,
        started: Instant,
        now: Instant,
        unix: u64,
    ) -> Vec<api::ChangeEntry> {
        self.alive = Some(now);
        let Some(e) = self.devices.get_mut(&device.name.to_ascii_lowercase()) else {
            return Vec::new();
        };
        if e.device != *device {
            // Its records changed during the read: the change already made it due.
            return Vec::new();
        }
        if e.own_at.is_some_and(|own| own >= started) {
            // It may hold the state before our own change: read it again.
            e.due = None;
            return Vec::new();
        }
        let watched = e.watch_until.is_some_and(|w| w > now);
        e.due = Some(now + if watched { carriage::FAST } else { REFRESH });
        let mut found = Vec::new();
        let mut moved = Vec::new();
        match result {
            Ok(r) => {
                moved = carriage::moved(e.channels.as_ref(), &r.channels);
                e.reads += 1;
                match r.flows {
                    Some(Ok((f, form))) => {
                        e.flows = Some(Ok(f));
                        e.flow_form = form;
                    }
                    Some(Err(err)) => {
                        if !matches!(&e.flows, Some(Err(was)) if *was == err) {
                            warn!(device = %device.name, error = %err, "dante: TX flows not read");
                        }
                        e.flows = Some(Err(err));
                    }
                    None => e.flows = None,
                }
                found = detect(
                    &device.name,
                    (e.channels.as_ref(), e.settings.as_ref()),
                    (&r.channels, r.settings.as_ref()),
                    unix,
                );
                found.append(&mut e.pending_status);
                found.extend(status_changes(
                    &device.name,
                    e.channels.as_ref(),
                    &r.channels,
                    &mut e.down,
                    unix,
                ));
                e.channels = Some(r.channels);
                // A device that does not answer the settings read keeps what it last said.
                if r.settings.is_some() {
                    e.settings = r.settings;
                }
                if r.info.is_some() {
                    e.info = r.info;
                }
                if r.clock.is_some() {
                    e.clock = r.clock;
                }
                if let Some(network) = r.network {
                    // A failed network read takes the mode with it; a
                    // board info not read keeps the last one.
                    match (&network, r.port_mode) {
                        (Err(_), _) => e.port_mode = None,
                        (Ok(_), Some(m)) => e.port_mode = m,
                        (Ok(_), None) => {}
                    }
                    e.network = Some(network);
                }
                e.read_at = Some(unix);
                e.error = None;
            }
            Err(err) => e.error = Some(err),
        }
        if !moved.is_empty() {
            // A subscription that changed its state or source: watch its
            // receiver and transmitter, a flow (re)starts now (#163).
            let me = device.name.clone();
            self.watch(moved.into_iter().chain([me]), now);
        }
        found
    }

    /// The listed devices with a subscription to `name` (case aside).
    fn listeners(&self, name: &str) -> Vec<String> {
        self.devices
            .values()
            .filter(|e| {
                e.channels.as_ref().is_some_and(|c| {
                    c.rx.iter().any(|r| {
                        r.source
                            .as_ref()
                            .is_some_and(|s| s.device.eq_ignore_ascii_case(name))
                    })
                })
            })
            .map(|e| e.device.name.clone())
            .collect()
    }

    /// The TX flow list form the listed device `name` answered last.
    pub fn flow_form(&self, name: &str) -> ListForm {
        self.devices
            .get(&name.to_ascii_lowercase())
            .map_or(ListForm::default(), |e| e.flow_form)
    }

    /// Whether a listed receiver subscribes to `device`: its TX flows are
    /// read with it (#163). With the form to ask first.
    pub fn flows_wanted(&self, device: &Device) -> Option<ListForm> {
        let e = self.devices.get(&device.name.to_ascii_lowercase())?;
        (!self.listeners(&device.name).is_empty()).then_some(e.flow_form)
    }

    /// Reads the devices `names` every [`carriage::FAST`] for the next
    /// [`carriage::WATCH`], the next read within [`carriage::FAST`].
    pub fn watch(&mut self, names: impl IntoIterator<Item = String>, now: Instant) {
        for n in names {
            if let Some(e) = self.devices.get_mut(&n.to_ascii_lowercase()) {
                if !e.watch_until.is_some_and(|w| w > now) {
                    info!(device = %e.device.name, s = carriage::WATCH.as_secs(), "dante: watching flows");
                }
                e.watch_until = Some(now + carriage::WATCH);
                let soon = now + carriage::FAST;
                e.due = Some(e.due.map_or(soon, |d| d.min(soon)));
            }
        }
    }

    /// The flows of `receiver` that get nothing now (none: all receive, or
    /// it is not known).
    pub fn set_silent(&mut self, receiver: &str, flows: Vec<FlowInfo>) {
        let key = receiver.to_ascii_lowercase();
        if flows.is_empty() {
            self.silent.remove(&key);
        } else {
            self.silent.insert(key, flows);
        }
    }

    /// Whether RX channel `r` of `receiver` is fed by one of its silent flows.
    fn gets_nothing(&self, receiver: &str, r: &api::RxChannel, source: &api::Source) -> bool {
        let same = |a: &String, b: &str| a.eq_ignore_ascii_case(b);
        self.silent
            .get(&receiver.to_ascii_lowercase())
            .is_some_and(|flows| {
                flows.iter().any(|f| {
                    f.channels.iter().any(|c| same(c, &r.label))
                        && f.sources.iter().any(|s| same(s, &source.device))
                })
            })
    }

    /// Checks every connected subscription against its transmitter's last
    /// read flows (#163), and one the receiver only looks for against its
    /// transmitter's word (#476): the log entries of subscriptions flagged or no
    /// longer flagged. A subscription first read as not carried makes its
    /// receiver and transmitter due within [`carriage::RECHECK`] and
    /// watched.
    pub fn check_carriage(&mut self, now: Instant, unix: u64) -> Vec<api::ChangeEntry> {
        let mut checked = Vec::new();
        for e in self.devices.values() {
            let Some(ch) = e.channels.as_ref() else {
                continue;
            };
            let addrs = carriage::addresses(
                *e.device.arc.ip(),
                e.network.as_ref().and_then(|n| n.as_deref().ok()),
            );
            for r in &ch.rx {
                let Some(source) = r.source.as_ref() else {
                    continue;
                };
                let connected = r.state.as_deref() == Some("connected");
                if !connected && r.state.as_deref() != Some("pending") {
                    continue;
                }
                let tx = self
                    .devices
                    .get(&source.device.to_ascii_lowercase())
                    .and_then(|t| {
                        Some(carriage::Tx {
                            device: &t.device.name,
                            channels: &t.channels.as_ref()?.tx,
                            flows: t.flows.as_ref().and_then(|f| f.as_ref().ok()),
                            unheard: t.device.unheard(),
                            read_failed: t.error.is_some(),
                        })
                    });
                let found = if connected {
                    let kind = carriage::Kind::of(r.status.as_deref());
                    carriage::check(&e.device.name, &addrs, source, kind, tx)
                } else if let Some(v) = carriage::unresolved(&addrs, source, tx) {
                    v
                } else {
                    continue;
                };
                let (tx_channel, verdict) = if e.error.is_some() {
                    // Its kept rows may be old: nothing to confirm with.
                    (
                        None,
                        carriage::Verdict::Unknown("the receiver's last read failed"),
                    )
                } else {
                    found
                };
                let verdict = match verdict {
                    carriage::Verdict::Carried(f)
                        if self.gets_nothing(&e.device.name, r, source) =>
                    {
                        carriage::Verdict::Silent(f)
                    }
                    v => v,
                };
                checked.push(carriage::Checked {
                    rx_device: e.device.name.clone(),
                    rx_channel: r.channel,
                    rx_label: r.label.clone(),
                    source: source.clone(),
                    tx_channel,
                    verdict,
                });
            }
        }
        let devices = &self.devices;
        let reads = |n: &str| devices.get(&n.to_ascii_lowercase()).map_or(0, |e| e.reads);
        let up = self.carriage.update(&checked, reads, unix);
        self.carried = up.shown;
        if !up.recheck.is_empty() {
            self.watch(up.recheck.iter().cloned(), now);
            let soon = now + carriage::RECHECK;
            for n in &up.recheck {
                if let Some(e) = self.devices.get_mut(&n.to_ascii_lowercase()) {
                    e.due = Some(e.due.map_or(soon, |d| d.min(soon)));
                }
            }
        }
        up.entries
    }

    /// Our address and the ARC of the listed device `name` (case aside),
    /// with its listed name: where a change goes.
    pub fn target(&self, name: &str) -> Option<(Ipv4Addr, Device)> {
        let ip = self.ip?;
        let e = self.devices.get(&name.to_ascii_lowercase())?;
        Some((ip, e.device.clone()))
    }

    /// The TX channel numbers of the listed device `name` as last read
    /// (empty when not read yet).
    pub fn tx_channels(&self, name: &str) -> Vec<u16> {
        self.devices
            .get(&name.to_ascii_lowercase())
            .and_then(|e| e.channels.as_ref())
            .map(|c| c.tx.iter().map(|t| t.channel).collect())
            .unwrap_or_default()
    }

    /// Whether `device`'s product info is still to be read.
    pub fn needs_info(&self, device: &Device) -> bool {
        self.devices
            .get(&device.name.to_ascii_lowercase())
            .is_some_and(|e| e.info.is_none())
    }

    /// Our address on the Dante interface while discovery runs.
    pub fn our_ip(&self) -> Option<Ipv4Addr> {
        self.ip
    }

    /// The listed devices' names.
    pub fn names(&self) -> Vec<String> {
        self.devices
            .values()
            .map(|e| e.device.name.clone())
            .collect()
    }

    /// The listed devices that are no dstack device (their ARC record
    /// names no `dstack_vers`), by name.
    pub fn hardware(&self) -> Vec<String> {
        self.devices
            .values()
            .filter(|e| !e.device.txt.contains_key(dstack::announce::VERSION_KEY))
            .map(|e| e.device.name.clone())
            .collect()
    }

    /// The listed devices at `ip`, sorted by name (case aside).
    pub fn names_at(&self, ip: Ipv4Addr) -> Vec<String> {
        let mut out: Vec<String> = self
            .devices
            .values()
            .filter(|e| *e.device.arc.ip() == ip)
            .map(|e| e.device.name.clone())
            .collect();
        out.sort_by_key(|n| n.to_ascii_lowercase());
        out
    }

    /// The local dstack clients below the network floor that the listed
    /// devices announce (`dstack_old_client`, dstack #323), each named by
    /// its device at the device's ARC address. Peers below the floor come
    /// from the mDNS meter, which keeps them an hour (`mdns`).
    pub fn old_clients(&self) -> Vec<dstack::network_floor::Below> {
        let devices: Vec<Device> = self.devices.values().map(|e| e.device.clone()).collect();
        dstack::network_floor::below_of(&devices, dstack::network_floor::now_ns())
            .into_iter()
            .filter(|b| b.kind == dstack::network_floor::Kind::Client)
            .collect()
    }

    /// Our address and every listed device with RX channels (as last read):
    /// the receivers the recorder records.
    pub fn receivers(&self) -> Vec<(Ipv4Addr, Device)> {
        let Some(ip) = self.ip else {
            return Vec::new();
        };
        self.devices
            .values()
            .filter(|e| e.channels.as_ref().is_some_and(|c| !c.rx.is_empty()))
            .map(|e| (ip, e.device.clone()))
            .collect()
    }

    /// Every listed device with its active latency (µs, when read): the
    /// devices the bridge reader asks (`bridge`).
    pub fn with_latency(&self) -> Vec<(Device, Option<u32>)> {
        self.devices
            .values()
            .map(|e| {
                let lat = e
                    .settings
                    .as_ref()
                    .and_then(|s| s.latency_active_us.or(s.latency_configured_us));
                (e.device.clone(), lat)
            })
            .collect()
    }

    /// The Dante interface's name, when discovery runs on one.
    pub fn interface(&self) -> Option<String> {
        self.interface.clone().filter(|_| self.enabled)
    }

    /// The last read channels of the listed device `name`.
    pub fn channels(&self, name: &str) -> Option<api::Channels> {
        self.devices
            .get(&name.to_ascii_lowercase())
            .and_then(|e| e.channels.clone())
    }

    /// The last read settings and info of the listed device `name`.
    pub fn known(&self, name: &str) -> (Option<api::Settings>, Option<api::Info>) {
        self.devices
            .get(&name.to_ascii_lowercase())
            .map_or((None, None), |e| (e.settings.clone(), e.info.clone()))
    }

    /// Makes `device` due for a read now (after a change to it).
    pub fn mark_due(&mut self, device: &Device) {
        if let Some(e) = self.devices.get_mut(&device.name.to_ascii_lowercase()) {
            e.due = None;
        }
    }

    /// Replaces the RX channels of `device` (still listed with the same
    /// records) with a fresh read, as after a change. A subscription that
    /// changed is watched as when an ordinary read finds it: its flow is
    /// seldom up yet at the read-back (#368).
    pub fn set_rx(&mut self, device: &Device, rx: Vec<api::RxChannel>) {
        let Some(e) = self.devices.get_mut(&device.name.to_ascii_lowercase()) else {
            return;
        };
        if e.device != *device {
            return;
        }
        let Some(c) = e.channels.as_mut() else {
            return;
        };
        let after = api::Channels {
            tx: std::mem::take(&mut c.tx),
            rx,
        };
        let moved = carriage::moved(Some(c), &after);
        *c = after;
        if !moved.is_empty() {
            let me = device.name.clone();
            self.watch(moved.into_iter().chain([me]), Instant::now());
        }
    }

    /// The JSON view.
    pub fn view(&self) -> api::Devices {
        // A computer has one Dante-leg filter, whatever runs there, and a
        // program built before a rule of it changed reads the new one as
        // open (dstack 1.8.1, #464): the newest dstack at an address says.
        let mut newest: BTreeMap<Ipv4Addr, Vec<u32>> = BTreeMap::new();
        for e in self.devices.values() {
            if let Some(v) = stack_version(&e.device) {
                let n = newest.entry(*e.device.arc.ip()).or_default();
                *n = v.max(std::mem::take(n));
            }
        }
        let speaks =
            |d: &Device| stack_version(d).is_none_or(|v| newest.get(d.arc.ip()) == Some(&v));
        api::Devices {
            enabled: self.enabled,
            interface: self.interface.clone(),
            error: self.error.clone(),
            started_at: self.started_at,
            // Filled by the server from what it remembers (`history`).
            absent: Vec::new(),
            same_names: self.same_names.clone(),
            renamed: Vec::new(),
            devices: self
                .devices
                .values()
                .map(|e| api::Device {
                    name: e.device.name.clone(),
                    seen_at: e.seen_at,
                    address: e.device.arc.to_string(),
                    manufacturer: e
                        .info
                        .as_ref()
                        .and_then(|i| i.manufacturer.clone())
                        .or_else(|| e.device.txt.get("mf").cloned()),
                    model: e
                        .info
                        .as_ref()
                        .and_then(|i| i.model.clone())
                        .or_else(|| model(&e.device)),
                    channels: e.channels.clone(),
                    settings: e.settings.clone(),
                    info: e.info.clone(),
                    clock: e.clock.clone().and_then(Result::ok),
                    clock_error: e.clock.clone().and_then(Result::err),
                    network: e.network.clone().and_then(Result::ok),
                    network_error: e.network.clone().and_then(Result::err),
                    port_mode: e.port_mode,
                    leg_filter: e
                        .device
                        .leg_filter()
                        .filter(|_| speaks(&e.device))
                        .map(|v| v.word().to_owned()),
                    resend_missing: e.device.resend_missing().map(|m| m.word().to_owned()),
                    mdns_via: e.device.mdns_via().map(|v| v.word().to_owned()),
                    dstack: e.device.txt.get(dstack::announce::VERSION_KEY).cloned(),
                    // Filled by the server (`dstackver`).
                    dstack_pin: None,
                    read_at: e.read_at,
                    error: e.error.clone(),
                    carriage: self
                        .carried
                        .get(&e.device.name.to_ascii_lowercase())
                        .cloned()
                        .unwrap_or_default(),
                })
                .collect(),
        }
    }
}

/// The dstack version a device says it runs, its numbers in order; `None`
/// when it says none, or not one of numbers.
fn stack_version(d: &Device) -> Option<Vec<u32>> {
    let v = d.txt.get(dstack::announce::VERSION_KEY)?;
    v.split('.').map(|n| n.parse().ok()).collect()
}

/// The model name to show: mDNS `router_info` (the board name, readable),
/// else `model` (often a Dante model id such as `_000000000000000b`).
fn model(d: &Device) -> Option<String> {
    d.txt
        .get("router_info")
        .or_else(|| d.txt.get("model"))
        .filter(|m| !m.is_empty())
        .cloned()
}

/// The subscription's status in Dante Controller's words (its code in hex
/// when dstack does not know it) and its state for the colours; `None` when
/// the channel is not subscribed.
pub fn status_text(rx: &control::RxChannel) -> Option<(String, Option<String>)> {
    use dstack::subscribe::SubState;
    rx.tx_channel.as_ref()?;
    Some(match rx.sub_status() {
        Some(s) => {
            let state = match s.state() {
                SubState::Idle => "idle",
                SubState::Pending => "pending",
                SubState::Connected => "connected",
                SubState::Error => "error",
            };
            (s.label().to_owned(), Some(state.to_owned()))
        }
        None => (format!("0x{:x}", rx.status), None),
    })
}

/// One read of a device: its channels and, when it answers, its settings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Read {
    pub channels: api::Channels,
    pub settings: Option<api::Settings>,
    /// `None`: not read this time (the last one stays).
    pub info: Option<api::Info>,
    /// `None`: not read this time (the last one stays).
    pub clock: Option<Result<api::Clock, String>>,
    /// `None`: not read this time (the last one stays).
    pub network: Option<Result<Vec<api::NetPort>, String>>,
    /// The port mode read with `network` (#268): `Some(None)` when that
    /// read failed, the mode does not read or the device offers no choice;
    /// `None`: not known this time (its board info did not read: the last
    /// stays).
    pub port_mode: Option<Option<api::netcfg::PortModes>>,
    /// Its TX flows and the list form that answered, when a listed
    /// receiver subscribes to it (#163); `None`: not read this time.
    pub flows: Option<Result<(Flows, ListForm), String>>,
}

/// The network interfaces as the API shows them.
pub fn network_view(ports: &[NetInterface]) -> Vec<api::NetPort> {
    ports
        .iter()
        .map(|p| api::NetPort {
            link_mbit: p.link_mbit,
            mac: mac(&p.mac),
            ip: p.ip.to_string(),
            netmask: p.netmask.to_string(),
            gateway: p.gateway.to_string(),
            dns: p.dns.to_string(),
            static_ip: p.is_static(),
            configured: p.configured.map(crate::netcfg::view),
            reboot_needed: p.reboot_needed(),
        })
        .collect()
}

/// Asks `device` for its network interfaces from our address `our` (UDP
/// 8700, read-only), and its port mode (#268) from the same reply where
/// the device offers the choice (its board info, `netcfg::read_net`):
/// `None` when the board info did not read (not known: `Read::port_mode`).
pub fn read_network(
    our: Ipv4Addr,
    device: &Device,
) -> (
    Result<Vec<api::NetPort>, String>,
    Option<Option<api::netcfg::PortModes>>,
) {
    match crate::netcfg::read_net(our, *device.arc.ip(), device.device_id, INFO_WAIT) {
        Ok(n) => (
            Ok(network_view(&n.list)),
            n.unread
                .is_none()
                .then(|| n.modes.map(crate::netcfg::modes_view)),
        ),
        Err(e) => (Err(e.to_string()), Some(None)),
    }
}

/// A clock id as a MAC.
fn mac(id: &[u8; 6]) -> String {
    id.iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(":")
}

/// The clock status as the API shows it.
pub fn clock_view(c: &ClockStatus) -> api::Clock {
    let named = |name: Option<&str>, what: &str, code: u16| {
        name.map_or_else(|| format!("{what} {code}"), str::to_owned)
    };
    api::Clock {
        leader: c.is_leader(),
        grandmaster: c.is_grandmaster(),
        state: named(c.clock_state_name(), "state", c.clock_state),
        sync: named(c.servo_state_name(), "servo", c.servo_state),
        stratum: c.stratum,
        frequency_ppb: c.frequency_ppb,
        max_drift_ppb: c.max_drift_ppb,
        id: mac(&c.device),
        master: mac(&c.master),
        grandmaster_id: mac(&c.grandmaster),
        ports: c
            .ports
            .iter()
            .map(|&p| named(info_client::port_state_name(p), "state", p))
            .collect(),
        word_clock: c.word_clock.map(|w| match w {
            0 => "unknown".to_owned(),
            1 => "none".to_owned(),
            3 => "valid".to_owned(),
            n => format!("state {n}"),
        }),
        preferred: c.preferred_leader,
    }
}

/// Asks `device` for its clock status from our address `our` (UDP 8700,
/// read-only).
pub fn read_clock(our: Ipv4Addr, device: &Device) -> Result<api::Clock, String> {
    info_client::clock_status(our, *device.arc.ip(), device.device_id, INFO_WAIT)
        .map(|c| clock_view(&c))
        .map_err(|e| e.to_string())
}

/// What the device says it is, from the replies it gave; `None` when it
/// gave none.
pub fn info_view(
    product: Option<&Product>,
    board: Option<&Board>,
    encoding: Option<u32>,
    rates: Option<&SampleRate>,
) -> Option<api::Info> {
    if product.is_none() && board.is_none() && encoding.is_none() && rates.is_none() {
        return None;
    }
    let text = |s: &String| (!s.is_empty()).then(|| s.clone());
    let ver = |v: Option<info_client::Version>| v.map(|v| v.to_string());
    Some(api::Info {
        manufacturer: product.and_then(|p| text(&p.manufacturer)),
        model: product.and_then(|p| text(&p.model)),
        product_version: product.and_then(|p| ver(p.version)),
        software_version: product.and_then(|p| ver(p.software)),
        firmware_version: product.and_then(|p| ver(p.firmware)),
        platform: board.and_then(|b| text(&b.model).or_else(|| text(&b.board))),
        platform_software: board.and_then(|b| ver(b.software)),
        platform_hardware: board.and_then(|b| ver(b.hardware)),
        encoding_bits: encoding,
        sample_rates: rates.map(|r| r.supported.clone()).unwrap_or_default(),
        sample_rate_pending: rates.and_then(|r| r.pending),
    })
}

/// Asks `device` for its product and board info from our address `our`
/// (UDP 8700, read-only) and reads its encoding through `ex`. A part that
/// does not answer is logged and left out.
pub fn read_info(our: Ipv4Addr, device: &Device, ex: &mut impl Exchange) -> Option<api::Info> {
    let ip = *device.arc.ip();
    let product = info_client::product_info(our, ip, device.device_id, INFO_WAIT)
        .inspect_err(|e| warn!(device = %device.name, error = %e, "dante: product info not read"))
        .ok();
    let board = info_client::board_info(our, ip, device.device_id, INFO_WAIT)
        .inspect_err(|e| warn!(device = %device.name, error = %e, "dante: board info not read"))
        .ok();
    let encoding = read_directory(ex)
        .inspect_err(|e| warn!(device = %device.name, error = %e, "dante: encoding not read"))
        .ok()
        .and_then(|d| d.encoding());
    let rates = info_client::sample_rate(our, ip, device.device_id, INFO_WAIT)
        .inspect_err(|e| warn!(device = %device.name, error = %e, "dante: sample rates not read"))
        .ok();
    let info = info_view(product.as_ref(), board.as_ref(), encoding, rates.as_ref());
    info!(device = %device.name, info = ?info, "dante: device info read");
    info
}

/// The settings as the API shows them (latencies in µs).
pub fn settings_view(s: &control::Settings) -> api::Settings {
    let us = |ns: Option<u32>| ns.map(|n| n / 1000);
    api::Settings {
        sample_rate: s.sample_rate,
        pullup: s.pullup,
        latency_configured_us: us(s.latency_configured_ns),
        latency_active_us: us(s.latency_active_ns),
        latency_default_us: us(s.latency_default_ns),
        latency_min_us: us(s.latency_min_ns),
        latency_max_us: us(s.latency_max_ns),
    }
}

/// A device's channels and settings. A settings read that fails is logged
/// and leaves `settings` `None`; the channels read decides the result.
pub fn read_device(c: &mut impl Call, name: &str) -> Result<Read, ReadError> {
    let channels = read_channels(c)?;
    let settings = match control::settings(c) {
        Ok(s) => Some(settings_view(&s)),
        Err(e) => {
            warn!(device = %name, error = %e, "dante: settings not read");
            None
        }
    };
    Ok(Read {
        channels,
        settings,
        info: None,
        clock: None,
        network: None,
        port_mode: None,
        flows: None,
    })
}

/// A device's channels: TX labels and RX channels with their subscriptions.
/// Read-only: two read requests' worth of pages.
pub fn read_channels(c: &mut impl Call) -> Result<api::Channels, ReadError> {
    let labels = control::labels(c)?;
    let rx = control::rx_channels(c)?;
    Ok(api::Channels {
        tx: labels
            .tx
            .into_iter()
            .map(|(channel, label)| api::TxChannel { channel, label })
            .collect(),
        rx: rx_view(&rx),
    })
}

/// Reads the RX channels of the listed device `name` over ARC now, as the
/// API shows them, without touching the shown state (the periodic read
/// compares against that to log changes made outside mcontrol). A
/// change (`change.rs`) reads before and after on the one socket of its
/// write instead.
pub fn read_rx_now(dante: &Shared, name: &str) -> Result<Vec<api::RxChannel>, String> {
    let target = State::target(&dante.read().unwrap_or_else(|e| e.into_inner()), name);
    let Some((ip, device)) = target else {
        return Err(format!("{name} is not listed"));
    };
    read_rx_at(ip, &device)
}

/// Reads the RX channels of `device` over ARC from our address `ip` now,
/// as the API shows them (a carried rename (#164) reads the renamed device
/// at the address it was listed at, under either name).
pub fn read_rx_at(ip: Ipv4Addr, device: &Device) -> Result<Vec<api::RxChannel>, String> {
    let seq = AtomicU16::new(1);
    let requests = Requests::default();
    let stop = AtomicBool::new(false);
    let mut udp = Udp::open(ip, device.arc, &seq, REPLY_TIMEOUT, &requests, &stop)
        .map_err(|e| format!("socket: {e}"))?;
    let rx = control::rx_channels(&mut udp).map_err(|e| format!("read: {e}"))?;
    Ok(rx_view(&rx))
}

/// Reads the name `device` has now over ARC from our address `ip`.
pub fn read_name_at(ip: Ipv4Addr, device: &Device) -> Result<String, String> {
    let seq = AtomicU16::new(1);
    let requests = Requests::default();
    let stop = AtomicBool::new(false);
    let mut udp = Udp::open(ip, device.arc, &seq, REPLY_TIMEOUT, &requests, &stop)
        .map_err(|e| format!("socket: {e}"))?;
    control::device_name(&mut udp).map_err(|e| format!("read: {e}"))
}

/// Reads every label `device` has now, TX and RX, over ARC from our address
/// `ip`.
pub fn read_labels_at(ip: Ipv4Addr, device: &Device) -> Result<control::Labels, String> {
    let seq = AtomicU16::new(1);
    let requests = Requests::default();
    let stop = AtomicBool::new(false);
    let mut udp = Udp::open(ip, device.arc, &seq, REPLY_TIMEOUT, &requests, &stop)
        .map_err(|e| format!("socket: {e}"))?;
    control::labels(&mut udp).map_err(|e| format!("read: {e}"))
}

/// Every label in `l`, TX and RX.
pub fn all_labels(l: control::Labels) -> Vec<String> {
    l.tx.into_values().chain(l.rx.into_values()).collect()
}

/// Makes the listed devices `names` due for their next periodic read.
pub fn mark_all_due(dante: &Shared, names: &[String]) {
    let mut st = dante.write().unwrap_or_else(|e| e.into_inner());
    for n in names {
        if let Some((_, d)) = st.target(n) {
            st.mark_due(&d);
        }
    }
}

/// The RX channels as the API shows them.
pub fn rx_view(rx: &[control::RxChannel]) -> Vec<api::RxChannel> {
    rx.iter()
        .map(|r| api::RxChannel {
            channel: r.channel,
            label: r.label.clone(),
            source: match (&r.tx_channel, &r.tx_device) {
                (Some(c), Some(d)) => Some(api::Source {
                    channel: c.clone(),
                    device: d.clone(),
                }),
                _ => None,
            },
            status: status_text(r).map(|(t, _)| t),
            state: status_text(r).and_then(|(_, s)| s),
        })
        .collect()
}

/// The IPv4 address of `iface`.
pub fn interface_ipv4(iface: &str) -> Result<Ipv4Addr, String> {
    let addrs = if_addrs::get_if_addrs().map_err(|e| format!("list interfaces: {e}"))?;
    addrs
        .iter()
        .filter(|a| a.name == iface)
        .find_map(|a| match a.ip() {
            std::net::IpAddr::V4(ip) => Some(ip),
            std::net::IpAddr::V6(_) => None,
        })
        .ok_or_else(|| format!("interface {iface} has no IPv4 address"))
}

/// The IPv4 netmask of `iface`'s address `ip`.
pub fn interface_netmask(iface: &str, ip: Ipv4Addr) -> Option<Ipv4Addr> {
    if_addrs::get_if_addrs()
        .ok()?
        .into_iter()
        .filter(|a| a.name == iface)
        .find_map(|a| match a.addr {
            if_addrs::IfAddr::V4(v4) if v4.ip == ip => Some(v4.netmask),
            _ => None,
        })
}

/// Starts discovery and the reads on `iface` in a thread of their own, and
/// returns the shared state. The thread waits for the interface's IPv4
/// (a USB NIC may come up after the service), restarts discovery when that
/// address changes or discovery ends, and says why in the state meanwhile.
pub fn start(iface: Option<String>, stop: Arc<AtomicBool>, sink: ChangeSink) -> Shared {
    let Some(iface) = iface else {
        info!("dante: no dante_interface configured, discovery off");
        return Arc::new(RwLock::new(State::off(None, None)));
    };
    let shared = Arc::new(RwLock::new(State::off(
        Some(iface.clone()),
        Some(format!("waiting for {iface}")),
    )));
    let state = Arc::clone(&shared);
    std::thread::Builder::new()
        .name("dante".into())
        .spawn(move || supervise(&iface, &state, &stop, &sink))
        .expect("spawn the dante thread");
    shared
}

/// How long the thread waits before it tries the interface or discovery again.
const RETRY: Duration = Duration::from_secs(5);
/// How often a running discovery checks that the interface keeps its address.
const ADDRESS_CHECK: Duration = Duration::from_secs(10);

fn supervise(iface: &str, state: &Shared, stop: &Arc<AtomicBool>, sink: &ChangeSink) {
    let mut last_error = String::new();
    // Kept across discovery restarts: a restart is no end of a warning.
    let mut same = samename::Tracker::default();
    let mut off = |e: String| {
        if e != last_error {
            warn!(interface = %iface, error = %e, "dante: discovery off, retrying every {}s", RETRY.as_secs());
            last_error.clone_from(&e);
        }
        *write(state) = State::off(Some(iface.to_owned()), Some(e));
    };
    while !stop.load(Ordering::Relaxed) {
        let ip = match interface_ipv4(iface) {
            Ok(ip) => ip,
            Err(e) => {
                off(e);
                sleep_unless_stopped(RETRY, stop);
                continue;
            }
        };
        let started = match Discovery::start(ip) {
            Ok(d) => d,
            Err(e) => {
                off(format!("discovery did not start on {ip}: {e}"));
                sleep_unless_stopped(RETRY, stop);
                continue;
            }
        };
        info!(interface = %iface, %ip, "dante: discovery started");
        let mut on = State::on(iface.to_owned(), ip);
        match interface_netmask(iface, ip) {
            Some(mask) if mask == Ipv4Addr::BROADCAST => {
                info!(interface = %iface, %ip, %mask, "dante: host-only leg address, devices from any subnet listed");
                on.set_netmask(mask);
            }
            Some(mask) => {
                info!(interface = %iface, %ip, %mask, "dante: devices listed from this subnet only");
                on.set_netmask(mask);
            }
            None => {
                warn!(interface = %iface, %ip, "dante: no netmask read, devices from any subnet listed")
            }
        }
        *write(state) = on;
        let ended = run(iface, ip, started, state, stop, sink, &mut same);
        if let Some(why) = ended {
            off(why);
            sleep_unless_stopped(RETRY, stop);
        }
    }
    info!("dante: stopped");
}

fn sleep_unless_stopped(d: Duration, stop: &AtomicBool) {
    let until = Instant::now() + d;
    while !stop.load(Ordering::Relaxed) && Instant::now() < until {
        std::thread::sleep(TICK);
    }
}

/// Runs discovery and the reads until `stop` (returns `None`) or until
/// discovery ends or the interface's address changes (returns why).
fn run(
    iface: &str,
    ip: Ipv4Addr,
    (discovery, changes): (Discovery, std::sync::mpsc::Receiver<Change>),
    state: &Shared,
    stop: &AtomicBool,
    sink: &ChangeSink,
    same: &mut samename::Tracker,
) -> Option<String> {
    let seq = AtomicU16::new(1);
    let begun = Instant::now();
    let mut asked: Option<Instant> = None;
    same.restarted();
    let requests = Requests::default();
    let mut checked = Instant::now();
    let mut ended = None;
    while !stop.load(Ordering::Relaxed) {
        if checked.elapsed() >= ADDRESS_CHECK {
            checked = Instant::now();
            match interface_ipv4(iface) {
                Ok(now) if now == ip => {}
                Ok(now) => {
                    ended = Some(format!("{iface} changed address from {ip} to {now}"));
                    break;
                }
                Err(e) => {
                    ended = Some(e);
                    break;
                }
            }
        }
        // Asked here, before the changes: a burst of them must not hold it.
        if asked.is_none_or(|a| a.elapsed() >= samename::ASK) {
            asked = Some(Instant::now());
            ask_same_names(&discovery, state, sink, same, begun.elapsed());
        }
        match changes.recv_timeout(TICK) {
            Ok(change) => {
                match &change {
                    Change::Added(d) => {
                        info!(device = %d.name, arc = %d.arc, "dante: device added")
                    }
                    Change::Changed(d) => {
                        info!(device = %d.name, arc = %d.arc, "dante: device changed")
                    }
                    Change::Removed(n) => info!(device = %n, "dante: device removed"),
                }
                // Its PC's Dante-leg filter, as its record says (#272).
                if let Change::Added(d) | Change::Changed(d) = &change {
                    match d.leg_filter() {
                        Some(dstack::host::leg_filter::Verdict::Open) => {
                            warn!(device = %d.name, arc = %d.arc, "dante: the device's PC has no working Dante-leg filter (dstack_leg_filter=open)")
                        }
                        Some(v) => {
                            info!(device = %d.name, arc = %d.arc, leg_filter = v.word(), "dante: the device's PC could not check its Dante-leg filter")
                        }
                        None => {}
                    }
                }
                // A receiver its sound does not reach (#476), one off our
                // list too.
                if let Change::Added(d) | Change::Changed(d) = &change
                    && let Some(to) = d.unheard()
                {
                    warn!(device = %d.name, receiver = %to, "dante: the device says its sound does not reach a receiver (dstack_unheard)");
                }
                // Why its lost packets are not asked again (#164).
                if let Change::Added(d) | Change::Changed(d) = &change
                    && let Some(m) = d.resend_missing()
                {
                    warn!(device = %d.name, arc = %d.arc, reason = m.word(), "dante: a source gives the device no resends (dstack_resend)")
                }
                write(state).apply(change);
                continue; // take every queued change before reading
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                ended = Some("discovery ended".to_owned());
                break;
            }
        }
        let due = read(state).due(Instant::now());
        for device in due {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let started = Instant::now();
            let want_info = read(state).needs_info(&device);
            let want_flows = read(state).flows_wanted(&device);
            let result = Udp::open(ip, device.arc, &seq, REPLY_TIMEOUT, &requests, stop)
                .map_err(|e| format!("socket: {e}"))
                .and_then(|mut udp| {
                    let mut r = read_device(&mut udp, &device.name).map_err(|e| e.to_string())?;
                    if want_info {
                        r.info = read_info(ip, &device, &mut udp);
                    }
                    r.clock = Some(read_clock(ip, &device));
                    let (network, port_mode) = read_network(ip, &device);
                    r.network = Some(network);
                    r.port_mode = port_mode;
                    if let Some(form) = want_flows {
                        r.flows = Some(
                            dstack::arc::flows::read_tx_flows(&mut udp, form)
                                .map_err(|e| e.to_string()),
                        );
                    }
                    Ok(r)
                });
            match &result {
                Ok(r) => {
                    info!(device = %device.name, tx = r.channels.tx.len(), rx = r.channels.rx.len(),
                    settings = ?r.settings,
                    clock = ?r.clock,
                    network = ?r.network,
                    port_mode = ?r.port_mode,
                    flows = ?r.flows.as_ref().map(|f| f.as_ref().map(|(f, _)| f.flows.len())),
                    ms = started.elapsed().as_millis() as u64, "dante: channels read")
                }
                Err(e) => warn!(device = %device.name, error = %e, "dante: channel read failed"),
            }
            let unix = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            let mut found =
                write(state).record_read(&device, result, started, Instant::now(), unix);
            if crate::who::wanted(&found) {
                // Who asked for it, from the device's own record (#175).
                let record =
                    crate::who::read_record(ip, *device.arc.ip(), device.device_id, INFO_WAIT);
                match &record {
                    Ok(r) => {
                        info!(device = %device.name, held = r.changes.len(), newest = r.newest, "dante: subscription change record read")
                    }
                    Err(e) => {
                        info!(device = %device.name, error = %e, "dante: no subscription change record: unknown controller")
                    }
                }
                let st = read(state);
                crate::who::attribute(&mut found, &record, |at| {
                    if at == ip {
                        return Some("this mcontrol".to_owned());
                    }
                    let names = st.names_at(at);
                    (!names.is_empty()).then(|| names.join(", "))
                });
                for e in found.iter().filter(|e| e.controller.is_some()) {
                    info!(device = %device.name, channel = e.rx_channel, controller = ?e.controller, "dante: outside subscription change by");
                }
            }
            if !found.is_empty() {
                info!(device = %device.name, changes = found.len(), "dante: changes made outside mcontrol");
                sink(&found);
            }
            let flagged = write(state).check_carriage(Instant::now(), unix);
            for e in &flagged {
                if e.ok {
                    info!(device = %e.rx_device, channel = e.rx_channel, message = %e.message, "dante: flow check cleared");
                } else {
                    warn!(device = %e.rx_device, channel = e.rx_channel, message = %e.message, "dante: subscription not carried by any live flow");
                }
            }
            if !flagged.is_empty() {
                sink(&flagged);
            }
        }
    }
    if let Err(e) = discovery.stop() {
        warn!(error = %e, "dante: discovery stop");
    }
    info!(interface = %iface, %ip, why = ?ended, "dante: discovery stopped");
    ended
}

/// Asks discovery which names two or more devices answer under (#169),
/// stores the list for the page and logs each start and end.
fn ask_same_names(
    discovery: &Discovery,
    state: &Shared,
    sink: &ChangeSink,
    same: &mut samename::Tracker,
    running: Duration,
) {
    let list = samename::view(&discovery.same_names());
    let found = same.take(&list, unix_now(), running);
    for e in &found {
        if e.ok {
            info!(name = %e.rx_device, addresses = %e.rx_label, "dante: same-name warning cleared");
        } else {
            warn!(name = %e.rx_device, addresses = %e.rx_label, "dante: two or more devices answer under one name");
        }
    }
    write(state).set_same_names(list);
    if !found.is_empty() {
        sink(&found);
    }
}

fn read(s: &Shared) -> std::sync::RwLockReadGuard<'_, State> {
    s.read().unwrap_or_else(|e| e.into_inner())
}

fn write(s: &Shared) -> std::sync::RwLockWriteGuard<'_, State> {
    s.write().unwrap_or_else(|e| e.into_inner())
}

/// What the alarms read of discovery (#259), without every device's
/// channels: whether it runs and why not, the names listed now, how long
/// it has run and how long its thread has been silent.
#[derive(Debug, Clone, Default)]
pub struct Listed {
    /// Its `devices` carry their names and addresses alone.
    pub devices: api::Devices,
    pub ran: Duration,
    pub silent: Duration,
}

/// The devices listed at `now` ([`Listed`]).
pub fn listed(s: &Shared, now: Instant) -> Listed {
    let st = read(s);
    let since = |t: Option<Instant>| t.map_or(Duration::ZERO, |t| now.saturating_duration_since(t));
    Listed {
        devices: api::Devices {
            enabled: st.enabled,
            interface: st.interface.clone(),
            error: st.error.clone(),
            devices: st
                .devices
                .values()
                .map(|e| api::Device {
                    name: e.device.name.clone(),
                    address: e.device.arc.to_string(),
                    ..api::Device::default()
                })
                .collect(),
            ..api::Devices::default()
        },
        ran: since(st.begun),
        silent: since(st.alive),
    }
}

/// The JSON view of `s`.
pub fn snapshot(s: &Shared) -> api::Devices {
    read(s).view()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddrV4;

    fn dev(name: &str, last: u8) -> Device {
        let mut txt = BTreeMap::new();
        txt.insert("mf".into(), "Acme".into());
        txt.insert("model".into(), "Box".into());
        Device {
            name: name.into(),
            arc: SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, last), 4440),
            dbc: None,
            cmc: None,
            device_id: None,
            txt,
        }
    }

    fn channels(label: &str) -> api::Channels {
        api::Channels {
            tx: vec![api::TxChannel {
                channel: 1,
                label: label.into(),
            }],
            rx: vec![],
        }
    }

    fn read(label: &str) -> Read {
        Read {
            channels: channels(label),
            settings: None,
            info: None,
            clock: None,
            network: None,
            port_mode: None,
            flows: None,
        }
    }

    #[test]
    fn a_device_outside_the_dante_subnet_is_not_listed() {
        // A device seen through an mDNS reflector from another subnet (a
        // test device on the LAN) cannot be reached over the Dante leg.
        let mut s = State::on("eth1".into(), Ipv4Addr::new(10, 0, 0, 100));
        s.set_netmask(Ipv4Addr::new(255, 255, 255, 0));
        let mut far = dev("far", 5);
        far.arc = SocketAddrV4::new(Ipv4Addr::new(10, 0, 1, 5), 4440);
        s.apply(Change::Added(far.clone()));
        s.apply(Change::Added(dev("near", 7)));
        let names: Vec<String> = s.view().devices.into_iter().map(|d| d.name).collect();
        assert_eq!(names, ["near"]);
        // One that moves out of the subnet leaves the list.
        let mut moved = dev("near", 7);
        moved.arc = SocketAddrV4::new(Ipv4Addr::new(10, 0, 1, 7), 4440);
        s.apply(Change::Changed(moved));
        assert!(s.view().devices.is_empty());
    }

    #[test]
    fn a_host_only_leg_address_hides_no_device() {
        // A netplan/networkd leg holds its address as a /32, with the subnet
        // route in its own table only (dstack two-networks.md): that mask
        // says nothing about the Dante subnet (#115).
        let mut s = State::on("eth1".into(), Ipv4Addr::new(10, 0, 0, 100));
        s.set_netmask(Ipv4Addr::new(255, 255, 255, 255));
        s.apply(Change::Added(dev("near", 7)));
        let names: Vec<String> = s.view().devices.into_iter().map(|d| d.name).collect();
        assert_eq!(names, ["near"]);
    }

    #[test]
    fn a_device_is_seen_from_when_discovery_first_listed_it() {
        let mut s = State::on("eth1".into(), Ipv4Addr::new(10, 0, 0, 100));
        s.apply_at(Change::Added(dev("Card", 3)), 100);
        let seen = |s: &State| s.view().devices[0].seen_at;
        assert_eq!(seen(&s), 100);
        // A changed record keeps it; gone and back starts again.
        s.apply_at(Change::Changed(dev("Card", 4)), 200);
        assert_eq!(seen(&s), 100);
        s.apply_at(Change::Removed("Card".into()), 250);
        s.apply_at(Change::Added(dev("Card", 4)), 300);
        assert_eq!(seen(&s), 300);
        assert!(s.view().started_at > 0);
    }

    fn rxs(state: &str, status: &str, source: Option<&str>) -> api::Channels {
        api::Channels {
            tx: vec![],
            rx: vec![api::RxChannel {
                channel: 2,
                label: "Vox".into(),
                source: source.map(|d| api::Source {
                    channel: "Mic".into(),
                    device: d.into(),
                }),
                status: Some(status.into()),
                state: Some(state.into()),
            }],
        }
    }

    #[test]
    fn a_subscription_that_stops_and_recovers_is_logged_both_ways() {
        let mut down = BTreeSet::new();
        let ok = rxs("connected", "Subscribed (multicast)", Some("mics"));
        let err = rxs("error", "No more flows (Tx)", Some("mics"));
        // A first read is no change.
        assert!(status_changes("band", None, &ok, &mut down, 1).is_empty());
        let stop = status_changes("band", Some(&ok), &err, &mut down, 10);
        assert_eq!(stop.len(), 1);
        let s = &stop[0];
        assert_eq!(
            (s.kind.as_str(), s.user.as_str(), s.rx_channel, s.ok, s.at),
            (STATUS, DEVICE_STATUS, 2, false, 10)
        );
        assert_eq!(s.message, "stopped receiving: No more flows (Tx)");
        assert_eq!(s.name_after.as_deref(), Some("No more flows (Tx)"));
        assert_eq!(s.after.as_ref().map(|x| x.device.as_str()), Some("mics"));
        // Still down: nothing new.
        assert!(status_changes("band", Some(&err), &err, &mut down, 20).is_empty());
        let back = status_changes("band", Some(&err), &ok, &mut down, 30);
        assert_eq!(back.len(), 1);
        assert_eq!(
            (back[0].ok, back[0].message.as_str()),
            (true, "receiving again")
        );
        assert!(down.is_empty());
    }

    #[test]
    fn a_new_subscription_coming_up_or_a_changed_source_is_no_status_change() {
        let mut down = BTreeSet::new();
        let pending = rxs("pending", "Unresolved", Some("mics"));
        let ok = rxs("connected", "Subscribed", Some("mics"));
        // Made pending, then receiving: it never stopped.
        assert!(status_changes("band", Some(&pending), &ok, &mut down, 1).is_empty());
        // Another source (a subscription change, logged as such elsewhere).
        let other = rxs("pending", "Unresolved", Some("desk"));
        assert!(status_changes("band", Some(&ok), &other, &mut down, 2).is_empty());
        // Unsubscribed: nothing either, and a stop is forgotten.
        down.insert(2);
        let none = rxs("none", "", None);
        assert!(status_changes("band", Some(&other), &none, &mut down, 3).is_empty());
        assert!(down.is_empty());
    }

    #[test]
    fn our_own_change_read_keeps_its_status_changes_for_the_next_periodic_read() {
        let mut s = State::on("eth1".into(), Ipv4Addr::new(10, 0, 0, 100));
        let d = dev("band", 7);
        s.apply(Change::Added(d.clone()));
        let at = |c: api::Channels| Read {
            channels: c,
            settings: None,
            info: None,
            clock: None,
            network: None,
            port_mode: None,
            flows: None,
        };
        let now = Instant::now();
        s.record(
            &d,
            Ok(at(rxs("connected", "Subscribed", Some("mics")))),
            now,
            1,
        );
        // mcontrol's own change re-reads the device: the stop is kept...
        s.record(
            &d,
            Ok(at(rxs("pending", "Unresolved", Some("mics")))),
            now,
            2,
        );
        // ...and logged with the next periodic read.
        let later = now + Duration::from_secs(1);
        let found = s.record_read(
            &d,
            Ok(at(rxs("pending", "Unresolved", Some("mics")))),
            later,
            later,
            3,
        );
        assert_eq!(found.iter().filter(|c| c.kind == STATUS).count(), 1);
        assert_eq!(found[0].message, "stopped receiving: Unresolved");
    }

    /// #368: SNV, 25.12.2026: a channel set at 18:03:11 stood by 18:03:15
    /// and said pending until its ordinary read at 18:03:31.
    #[test]
    fn a_read_back_after_our_own_change_has_both_ends_read_fast() {
        let mut s = State::on("eth1".into(), Ipv4Addr::new(10, 0, 0, 100));
        let (band, mics, desk) = (dev("band", 7), dev("mics", 8), dev("desk", 9));
        let now = Instant::now();
        for d in [&band, &mics, &desk] {
            s.apply(Change::Added(d.clone()));
            let read = Read {
                channels: rxs("connected", "Subscribed", (d == &band).then_some("mics")),
                settings: None,
                info: None,
                clock: None,
                network: None,
                port_mode: None,
                flows: None,
            };
            s.record(d, Ok(read), now, 1);
        }
        // Whatever the first reads had read fast is over.
        for e in s.devices.values_mut() {
            (e.watch_until, e.due) = (None, Some(now + REFRESH));
        }
        // Read back as it was: nothing starts, nothing to look at.
        s.set_rx(&band, rxs("connected", "Subscribed", Some("mics")).rx);
        assert!(s.due(Instant::now() + carriage::FAST).is_empty());

        s.set_rx(&band, rxs("pending", "Unresolved", Some("desk")).rx);
        let names = |due: Vec<Device>| due.into_iter().map(|d| d.name).collect::<Vec<_>>();
        assert_eq!(
            names(s.due(Instant::now() + carriage::FAST)),
            ["band", "desk", "mics"],
            "the receiver, the source it took and the one it left"
        );
    }

    /// SNV, 1.1.2027: SongPlayer's flow to the FOH card stood on both sides
    /// and not one packet of it arrived for 16 minutes; every view said
    /// connected (#473).
    #[test]
    fn a_connected_subscription_that_gets_nothing_is_flagged_and_cleared() {
        use dstack::arc::flows::{TxFlow, UNICAST};
        let mut s = State::on("eth1".into(), Ipv4Addr::new(10, 0, 0, 100));
        let (card, player) = (dev("foh-card", 7), dev("songplayer", 8));
        let now = Instant::now();
        let read = |s: &mut State, n: u64| {
            let flow = TxFlow {
                id: 101,
                local_id: 1,
                flags: UNICAST,
                channels: vec![1, 0],
                fpp: 16,
                bits: 24,
                destinations: vec![std::net::SocketAddrV4::new(*card.arc.ip(), 14593)],
            };
            let at = |channels, flows| Read {
                channels,
                settings: None,
                info: None,
                clock: None,
                network: None,
                port_mode: None,
                flows,
            };
            let rx = rxs("connected", "Subscribed (unicast)", Some("songplayer"));
            let tx = api::Channels {
                tx: vec![api::TxChannel {
                    channel: 1,
                    label: "Mic".into(),
                }],
                rx: vec![],
            };
            let flows = Flows {
                slots: 32,
                flows: vec![flow],
                unread: 0,
            };
            s.record(&card, Ok(at(rx, None)), now, n);
            s.record(
                &player,
                Ok(at(tx, Some(Ok((flows, ListForm::default()))))),
                now,
                n,
            );
        };
        for d in [&card, &player] {
            s.apply(Change::Added(d.clone()));
        }
        read(&mut s, 1);
        assert!(s.check_carriage(now, 1).is_empty());
        let shown = |s: &State| {
            let c = &s.carried["foh-card"][0];
            (c.state.clone(), c.flagged)
        };
        assert_eq!(shown(&s), ("carried".into(), false));

        let music = |source: &str, channel: &str| FlowInfo {
            channels: vec![channel.into()],
            sources: vec![source.into()],
            ..FlowInfo::default()
        };
        // Another channel's flow, and another sender's: not this one.
        s.set_silent(
            "foh-card",
            vec![music("songplayer", "Other"), music("band", "Vox")],
        );
        s.check_carriage(now, 2);
        assert_eq!(shown(&s), ("carried".into(), false));

        s.set_silent("FOH-card", vec![music("SongPlayer", "Vox")]);
        assert!(s.check_carriage(now, 3).is_empty(), "not before a new read");
        assert_eq!(shown(&s), ("silent".into(), false));
        read(&mut s, 4);
        let log = s.check_carriage(now, 4);
        assert_eq!(shown(&s), ("silent".into(), true));
        assert_eq!(log.len(), 1);
        assert!(!log[0].ok);
        assert_eq!(
            log[0].message,
            "2 · Vox ← songplayer 1 · Mic: nothing arrives, slot 1 unicast 1,- -> 10.0.0.7:14593"
        );

        s.set_silent("foh-card", vec![]);
        let log = s.check_carriage(now, 5);
        assert_eq!(shown(&s), ("carried".into(), false));
        assert!(log[0].ok);
        assert_eq!(
            log[0].message,
            "arrives again: slot 1 unicast 1,- -> 10.0.0.7:14593"
        );
    }

    /// #476: dstack's own receiver lets go of a flow that brings nothing
    /// after 6 s and says "Unresolved"; its transmitter (dstack 1.9.0) says
    /// that the sound does not reach it.
    #[test]
    fn a_receiver_its_transmitter_does_not_reach_is_flagged_and_cleared() {
        let mut s = State::on("eth1".into(), Ipv4Addr::new(10, 0, 0, 100));
        let (listener, player) = (dev("listener", 7), dev("songplayer", 8));
        let now = Instant::now();
        let read = |s: &mut State, rx: api::Channels, n: u64| {
            // As the list has it now: a read of an older record is dropped.
            let player = s.target("songplayer").unwrap().1;
            let at = |channels| Read {
                channels,
                ..Read::default()
            };
            let tx = api::Channels {
                tx: vec![api::TxChannel {
                    channel: 1,
                    label: "Mic".into(),
                }],
                rx: vec![],
            };
            s.record(&listener, Ok(at(rx)), now, n);
            s.record(&player, Ok(at(tx)), now, n);
        };
        let looks = || rxs("pending", "Unresolved", Some("songplayer"));
        for d in [&listener, &player] {
            s.apply(Change::Added(d.clone()));
        }
        read(&mut s, looks(), 1);
        assert!(s.check_carriage(now, 1).is_empty());
        assert!(!s.carried.contains_key("listener"), "its own word says it");

        let says = |to: Option<&str>| {
            let mut d = player.clone();
            if let Some(a) = to {
                let key = dstack::announce::UNHEARD_KEY;
                d.txt.insert(key.into(), a.into());
            }
            Change::Changed(d)
        };
        s.apply(says(Some("10.0.0.7:14401")));
        s.check_carriage(now, 2);
        assert!(!s.carried["listener"][0].flagged, "not before a new read");
        read(&mut s, looks(), 3);
        let log = s.check_carriage(now, 3);
        let shown = &s.carried["listener"][0];
        assert!(shown.flagged && shown.silent());
        assert_eq!(
            log[0].message,
            "2 · Vox ← songplayer 1 · Mic: nothing arrives, unicast -> 10.0.0.7:14401"
        );

        // A receiver whose subscription ended for a reason of its own says
        // that reason.
        read(
            &mut s,
            rxs("error", "No more flows (Tx)", Some("songplayer")),
            4,
        );
        s.check_carriage(now, 4);
        assert!(!s.carried.contains_key("listener"));

        read(&mut s, looks(), 5);
        s.check_carriage(now, 5);
        s.apply(says(None));
        s.check_carriage(now, 6);
        assert!(!s.carried.contains_key("listener"));
    }

    #[test]
    fn network_view_writes_addresses_and_a_read_replaces_the_last_one() {
        let ports = [
            NetInterface {
                link_mbit: 1000,
                flags: 1,
                mac: [0, 0x1d, 0xc1, 0x0a, 0x0b, 0x0c],
                ip: Ipv4Addr::new(10, 0, 0, 5),
                netmask: Ipv4Addr::new(255, 255, 255, 0),
                gateway: Ipv4Addr::new(10, 0, 0, 1),
                dns: Ipv4Addr::UNSPECIFIED,
                configured: None,
            },
            NetInterface {
                link_mbit: 0,
                flags: 0,
                mac: [0, 0x1d, 0xc1, 0x0a, 0x0b, 0x0d],
                ip: Ipv4Addr::UNSPECIFIED,
                netmask: Ipv4Addr::UNSPECIFIED,
                gateway: Ipv4Addr::UNSPECIFIED,
                dns: Ipv4Addr::UNSPECIFIED,
                configured: None,
            },
        ];
        let v = network_view(&ports);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].link_mbit, 1000);
        assert_eq!(v[0].mac, "00:1d:c1:0a:0b:0c");
        assert_eq!(v[0].ip, "10.0.0.5");
        assert_eq!(v[0].netmask, "255.255.255.0");
        assert_eq!(v[0].gateway, "10.0.0.1");
        assert_eq!(v[1].link_mbit, 0);
        assert_eq!(v[1].ip, "0.0.0.0");

        let mut s = State::on("eth1".into(), Ipv4Addr::new(10, 0, 0, 100));
        s.apply(Change::Added(dev("Desk", 1)));
        let now = Instant::now();
        let with = |network| Read {
            network,
            ..read("Vox")
        };
        s.record(&dev("Desk", 1), Ok(with(Some(Ok(v.clone())))), now, 1);
        assert_eq!(s.view().devices[0].network, Some(v.clone()));
        s.record(&dev("Desk", 1), Ok(with(None)), now, 2);
        assert_eq!(s.view().devices[0].network, Some(v));
        s.record(
            &dev("Desk", 1),
            Ok(with(Some(Err("no reply".into())))),
            now,
            3,
        );
        let d = &s.view().devices[0];
        assert_eq!(d.network, None);
        assert_eq!(d.network_error.as_deref(), Some("no reply"));
    }

    #[test]
    fn the_port_mode_comes_and_goes_with_the_network_read() {
        // #268: read with the network info, kept while the network is not
        // read, gone with a network read that failed.
        use api::netcfg::{PortMode, PortModes};
        let mut s = State::on("eth1".into(), Ipv4Addr::new(10, 0, 0, 100));
        s.apply(Change::Added(dev("Desk", 1)));
        let now = Instant::now();
        let modes = PortModes::new(PortMode::Redundant, PortMode::Switched);
        let with = |network, port_mode| Read {
            network,
            port_mode,
            ..read("Vox")
        };
        let ports = vec![api::NetPort::default(), api::NetPort::default()];
        s.record(
            &dev("Desk", 1),
            Ok(with(Some(Ok(ports.clone())), Some(Some(modes)))),
            now,
            1,
        );
        assert_eq!(s.view().devices[0].port_mode, Some(modes));
        s.record(&dev("Desk", 1), Ok(with(None, None)), now, 2);
        assert_eq!(s.view().devices[0].port_mode, Some(modes));
        // The network read, its board info not read: the mode stays.
        s.record(
            &dev("Desk", 1),
            Ok(with(Some(Ok(ports.clone())), None)),
            now,
            3,
        );
        assert_eq!(s.view().devices[0].port_mode, Some(modes));
        s.record(
            &dev("Desk", 1),
            Ok(with(Some(Err("no reply".into())), Some(None))),
            now,
            4,
        );
        assert_eq!(s.view().devices[0].port_mode, None);
        // A read with no mode offered (the board info's): none.
        s.record(
            &dev("Desk", 1),
            Ok(with(Some(Ok(ports.clone())), Some(Some(modes)))),
            now,
            5,
        );
        s.record(
            &dev("Desk", 1),
            Ok(with(Some(Ok(ports)), Some(None))),
            now,
            6,
        );
        assert_eq!(s.view().devices[0].port_mode, None);
    }

    fn status(ports: Vec<u16>, gm: [u8; 6]) -> ClockStatus {
        ClockStatus {
            clock_state: 3,
            servo_state: 3,
            stratum: 2,
            preferred_leader: Some(true),
            frequency_ppb: -1200,
            device: [0, 0x1d, 0xc1, 0, 0, 1],
            master: [0, 0x1d, 0xc1, 0, 0, 9],
            grandmaster: gm,
            ports,
            capabilities: 0,
            max_drift_ppb: 100_000,
            word_clock: Some(1),
        }
    }

    #[test]
    fn clock_view_names_roles_and_states_and_keeps_unknown_codes() {
        let f = clock_view(&status(vec![9, 3], [0, 0x1d, 0xc1, 0, 0, 9]));
        assert!(!f.leader);
        assert!(!f.grandmaster);
        assert_eq!(f.state, "disciplined");
        assert_eq!(f.sync, "synchronized");
        assert_eq!(f.ports, vec!["follower".to_owned(), "disabled".to_owned()]);
        assert_eq!(f.id, "00:1d:c1:00:00:01");
        assert_eq!(f.master, "00:1d:c1:00:00:09");
        assert_eq!(f.frequency_ppb, -1200);
        assert_eq!(f.word_clock.as_deref(), Some("none"));
        assert_eq!(f.preferred, Some(true));
        let mut c = status(vec![6, 4], [0, 0x1d, 0xc1, 0, 0, 1]);
        c.clock_state = 2;
        c.servo_state = 5;
        c.word_clock = None;
        let l = clock_view(&c);
        assert!(l.leader);
        assert!(l.grandmaster);
        assert_eq!(l.state, "undisciplined");
        assert_eq!(l.sync, "servo 5");
        assert_eq!(l.ports, vec!["leader".to_owned(), "state 4".to_owned()]);
        assert_eq!(l.word_clock, None);
    }

    #[test]
    fn a_clock_read_replaces_the_last_one_and_a_failure_shows_why() {
        let mut s = State::on("eth1".into(), Ipv4Addr::new(10, 0, 0, 100));
        s.apply(Change::Added(dev("Desk", 1)));
        let now = Instant::now();
        let c = clock_view(&status(vec![9], [0; 6]));
        let with = |clock| Read {
            clock,
            ..read("Vox")
        };
        s.record(&dev("Desk", 1), Ok(with(Some(Ok(c.clone())))), now, 1);
        assert_eq!(s.view().devices[0].clock, Some(c.clone()));
        // A read that did not ask (a change's read-back) keeps it.
        s.record(&dev("Desk", 1), Ok(with(None)), now, 2);
        assert_eq!(s.view().devices[0].clock, Some(c));
        s.record(
            &dev("Desk", 1),
            Ok(with(Some(Err("no reply".into())))),
            now,
            3,
        );
        let v = &s.view().devices[0];
        assert_eq!(v.clock, None);
        assert_eq!(v.clock_error.as_deref(), Some("no reply"));
    }

    fn version(major: u8, minor: u8, patch: u16, build: Option<u32>) -> info_client::Version {
        info_client::Version {
            major,
            minor,
            patch,
            build,
        }
    }

    fn rx(channel: u16, label: &str, src: Option<(&str, &str)>) -> api::RxChannel {
        api::RxChannel {
            channel,
            label: label.into(),
            source: src.map(|(c, d)| api::Source {
                channel: c.into(),
                device: d.into(),
            }),
            ..api::RxChannel::default()
        }
    }

    fn chans(tx: &[&str], rx: Vec<api::RxChannel>) -> api::Channels {
        api::Channels {
            tx: tx
                .iter()
                .enumerate()
                .map(|(i, l)| api::TxChannel {
                    channel: i as u16 + 1,
                    label: (*l).into(),
                })
                .collect(),
            rx,
        }
    }

    fn set(rate: u32, lat_us: u32) -> api::Settings {
        api::Settings {
            sample_rate: Some(rate),
            latency_configured_us: Some(lat_us),
            ..api::Settings::default()
        }
    }

    #[test]
    fn changes_between_two_reads_are_named_as_made_outside_mcontrol() {
        let before = chans(
            &["Mix L", "Mix R"],
            vec![rx(1, "Vox", Some(("Mix L", "desk"))), rx(2, "Gtr", None)],
        );
        let after = chans(
            &["Mix L", "Main R"],
            vec![
                rx(1, "Vox 1", Some(("Mix L", "desk"))),
                rx(2, "Gtr", Some(("Mix R", "desk"))),
            ],
        );
        let d = detect(
            "stage",
            (Some(&before), Some(&set(48000, 1000))),
            (&after, Some(&set(96000, 500))),
            7,
        );
        let kinds: Vec<(&str, &str)> = d
            .iter()
            .map(|e| (e.kind.as_str(), e.what.as_str()))
            .collect();
        assert_eq!(
            kinds,
            vec![
                ("rename", "rx"),
                ("subscription", ""),
                ("rename", "tx"),
                ("setting", "latency"),
                ("setting", "sample_rate"),
            ]
        );
        assert!(
            d.iter()
                .all(|e| e.user == OUTSIDE && e.ok && e.at == 7 && e.rx_device == "stage")
        );
        assert_eq!(
            (
                d[0].rx_channel,
                d[0].name_before.as_deref(),
                d[0].name_after.as_deref()
            ),
            (1, Some("Vox"), Some("Vox 1"))
        );
        assert_eq!(d[1].rx_channel, 2);
        assert_eq!(d[1].rx_label, "Gtr");
        assert_eq!(d[1].before, None);
        assert_eq!(
            d[1].after.as_ref().map(|s| s.channel.as_str()),
            Some("Mix R")
        );
        assert_eq!(
            (d[2].rx_channel, d[2].name_after.as_deref()),
            (2, Some("Main R"))
        );
        assert_eq!(
            (d[3].name_before.as_deref(), d[3].name_after.as_deref()),
            (Some("1.00 ms"), Some("0.50 ms"))
        );
        assert_eq!(
            (d[4].name_before.as_deref(), d[4].name_after.as_deref()),
            (Some("48000 Hz"), Some("96000 Hz"))
        );
        // Nothing changed, the first read, or settings not answered: nothing.
        assert!(
            detect(
                "stage",
                (Some(&after), Some(&set(96000, 500))),
                (&after, Some(&set(96000, 500))),
                8
            )
            .is_empty()
        );
        assert!(detect("stage", (None, None), (&after, Some(&set(96000, 500))), 8).is_empty());
        assert!(
            detect(
                "stage",
                (Some(&after), Some(&set(96000, 500))),
                (&after, None),
                8
            )
            .is_empty()
        );
    }

    #[test]
    fn our_rename_of_a_device_taking_its_own_channel_logs_no_outside_change() {
        let mut s = State::on("eth1".into(), Ipv4Addr::new(10, 0, 0, 100));
        // The old name's entry lives on while mDNS catches up, so the device
        // is read under both names; "other" takes the device's channel too.
        for d in [dev("home", 1), dev("away", 1), dev("other", 2)] {
            s.apply(Change::Added(d));
        }
        let own = |by: &str| Read {
            channels: chans(&["Mix"], vec![rx(1, "In", Some(("Mix", by)))]),
            ..read("x")
        };
        let t0 = Instant::now();
        s.record_read(&dev("home", 1), Ok(own("away")), t0, t0, 1);
        s.record_read(&dev("away", 1), Ok(own("away")), t0, t0, 1);
        s.record_read(&dev("other", 2), Ok(own("away")), t0, t0, 1);
        s.own_rename("away", "home");
        // A read begun before the rename ended is dropped, not logged.
        let late = Instant::now();
        assert!(
            s.record_read(&dev("home", 1), Ok(own("home")), t0, late, 2)
                .is_empty()
        );
        // Under the new name its own subscription follows: nothing to log.
        let t1 = Instant::now();
        assert!(
            s.record_read(&dev("home", 1), Ok(own("home")), t1, t1, 3)
                .is_empty()
        );
        // A device that takes the old name keeps it, and a real change still shows.
        let found = s.record_read(&dev("other", 2), Ok(own("home")), t1, t1, 4);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kind, "subscription");
    }

    #[test]
    fn a_read_that_started_before_our_own_change_is_dropped() {
        let mut s = State::on("eth1".into(), Ipv4Addr::new(10, 0, 0, 100));
        s.apply(Change::Added(dev("Desk", 1)));
        let t0 = Instant::now();
        let r = |label: &str| Read {
            channels: chans(&[label], vec![]),
            ..read("x")
        };
        assert!(
            s.record_read(&dev("Desk", 1), Ok(r("Vox")), t0, t0, 1)
                .is_empty()
        ); // the first read
        // Someone else renamed it: the next read says so.
        let found = s.record_read(&dev("Desk", 1), Ok(r("Lead")), t0, t0, 2);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name_after.as_deref(), Some("Lead"));
        // Our own change, then a read that began before it: dropped, nothing logged.
        let started = Instant::now();
        s.own_change(&dev("Desk", 1));
        assert!(
            s.record_read(&dev("Desk", 1), Ok(r("Vox")), started, Instant::now(), 3)
                .is_empty()
        );
        assert_eq!(s.view().devices[0].channels, Some(chans(&["Lead"], vec![])));
        // A read begun after it counts again.
        let after = Instant::now();
        assert_eq!(
            s.record_read(&dev("Desk", 1), Ok(r("Vox")), after, after, 4)
                .len(),
            1
        );
    }

    #[test]
    fn info_view_takes_product_board_and_encoding() {
        let product = Product {
            manufacturer_id: [0; 8],
            product_id: [0; 8],
            manufacturer: "Yamaha".into(),
            model: "Dante-MY16-AUD2".into(),
            software: Some(version(1, 2, 3, None)),
            firmware: Some(version(4, 2, 5, Some(1))),
            version: Some(version(2, 0, 0, None)),
        };
        let board = Board {
            board: "Bklyn2".into(),
            model: "Brooklyn II".into(),
            software: Some(version(4, 1, 6, Some(7))),
            hardware: Some(version(1, 0, 0, None)),
            api: None,
            boot: None,
        };
        let rates = SampleRate {
            current: 48000,
            pending: Some(96000),
            supported: vec![44100, 48000, 96000],
        };
        let i = info_view(Some(&product), Some(&board), Some(24), Some(&rates)).unwrap();
        assert_eq!(i.sample_rates, vec![44100, 48000, 96000]);
        assert_eq!(i.sample_rate_pending, Some(96000));
        assert_eq!(i.manufacturer.as_deref(), Some("Yamaha"));
        assert_eq!(i.model.as_deref(), Some("Dante-MY16-AUD2"));
        assert_eq!(i.software_version.as_deref(), Some("1.2.3"));
        assert_eq!(i.firmware_version.as_deref(), Some("4.2.5.1"));
        assert_eq!(i.product_version.as_deref(), Some("2.0.0"));
        assert_eq!(i.platform.as_deref(), Some("Brooklyn II"));
        assert_eq!(i.platform_software.as_deref(), Some("4.1.6.7"));
        assert_eq!(i.platform_hardware.as_deref(), Some("1.0.0"));
        assert_eq!(i.encoding_bits, Some(24));
        // An empty platform model falls back to the board's short name; an
        // empty text is absent.
        let short = Board {
            model: String::new(),
            ..board
        };
        let blank = Product {
            manufacturer: String::new(),
            ..product
        };
        let i = info_view(Some(&blank), Some(&short), None, None).unwrap();
        assert!(i.sample_rates.is_empty());
        assert_eq!(i.platform.as_deref(), Some("Bklyn2"));
        assert_eq!(i.manufacturer, None);
        assert_eq!(i.encoding_bits, None);
        assert_eq!(info_view(None, None, None, None), None);
        assert_eq!(
            info_view(None, None, Some(32), None).and_then(|i| i.encoding_bits),
            Some(32)
        );
    }

    #[test]
    fn info_is_read_once_kept_and_read_again_when_the_records_change() {
        let mut s = State::on("eth1".into(), Ipv4Addr::new(10, 0, 0, 100));
        s.apply(Change::Added(dev("Desk", 1)));
        assert!(s.needs_info(&dev("Desk", 1)));
        let info = api::Info {
            manufacturer: Some("Yamaha".into()),
            model: Some("RIO".into()),
            encoding_bits: Some(24),
            ..api::Info::default()
        };
        let now = Instant::now();
        s.record(
            &dev("Desk", 1),
            Ok(Read {
                info: Some(info.clone()),
                ..read("Vox")
            }),
            now,
            1,
        );
        assert!(!s.needs_info(&dev("Desk", 1)));
        let v = &s.view().devices[0];
        assert_eq!(v.info, Some(info.clone()));
        // The device's own word wins over mDNS.
        assert_eq!(v.manufacturer.as_deref(), Some("Yamaha"));
        assert_eq!(v.model.as_deref(), Some("RIO"));
        s.record(&dev("Desk", 1), Ok(read("Vox")), now + REFRESH, 2);
        assert_eq!(s.view().devices[0].info, Some(info));
        s.apply(Change::Changed(dev("Desk", 1)));
        assert!(s.needs_info(&dev("Desk", 1)));
        assert!(!s.needs_info(&dev("Nobody", 9)));
        s.record(
            &dev("Desk", 1),
            Ok(Read {
                info: Some(api::Info::default()),
                ..read("Vox")
            }),
            now,
            3,
        );
        assert_eq!(s.known("desk").1, Some(api::Info::default()));
        assert_eq!(s.known("nobody"), (None, None));
    }

    #[test]
    fn settings_are_shown_in_us_and_kept_when_a_read_has_none() {
        let mut s = State::on("eth1".into(), Ipv4Addr::new(10, 0, 0, 100));
        s.apply(Change::Added(dev("Desk", 1)));
        let set = control::Settings {
            sample_rate: Some(48000),
            pullup: Some(0),
            latency_configured_ns: Some(1_000_000),
            latency_active_ns: Some(1_000_000),
            latency_default_ns: Some(1_000_000),
            latency_min_ns: Some(150_000),
            latency_max_ns: Some(5_000_000),
            all: BTreeMap::new(),
        };
        let now = Instant::now();
        s.record(
            &dev("Desk", 1),
            Ok(Read {
                channels: channels("Vox"),
                settings: Some(settings_view(&set)),
                info: None,
                clock: None,
                network: None,
                port_mode: None,
                flows: None,
            }),
            now,
            1,
        );
        let v = s.view().devices[0].settings.clone().unwrap();
        assert_eq!(v.sample_rate, Some(48000));
        assert_eq!(v.latency_active_us, Some(1000));
        assert_eq!(v.latency_min_us, Some(150));
        assert_eq!(v.latency_max_us, Some(5000));
        s.record(&dev("Desk", 1), Ok(read("Vox")), now + REFRESH, 2);
        assert_eq!(s.view().devices[0].settings, Some(v));
    }

    #[test]
    fn added_device_is_listed_and_due_at_once() {
        let mut s = State::on("eth1".into(), Ipv4Addr::new(10, 0, 0, 100));
        s.apply(Change::Added(dev("Desk", 1)));
        let now = Instant::now();
        assert_eq!(s.due(now), vec![dev("Desk", 1)]);
        let v = s.view();
        assert!(v.enabled);
        assert_eq!(v.devices.len(), 1);
        assert_eq!(v.devices[0].name, "Desk");
        assert_eq!(v.devices[0].address, "10.0.0.1:4440");
        assert_eq!(v.devices[0].manufacturer.as_deref(), Some("Acme"));
        assert_eq!(v.devices[0].model.as_deref(), Some("Box"));
        // The readable board name wins over a model id.
        let mut d = dev("Desk", 1);
        d.txt.insert("router_info".into(), "Brooklyn II".into());
        s.apply(Change::Changed(d));
        assert_eq!(s.view().devices[0].model.as_deref(), Some("Brooklyn II"));
        assert!(v.devices[0].channels.is_none());
    }

    #[test]
    fn a_read_is_stored_and_the_next_is_due_after_refresh() {
        let mut s = State::on("eth1".into(), Ipv4Addr::new(10, 0, 0, 100));
        s.apply(Change::Added(dev("Desk", 1)));
        let now = Instant::now();
        s.record(&dev("Desk", 1), Ok(read("Vox")), now, 42);
        assert!(s.due(now).is_empty());
        assert!(s.due(now + REFRESH - Duration::from_millis(1)).is_empty());
        assert_eq!(s.due(now + REFRESH).len(), 1);
        let v = s.view();
        assert_eq!(v.devices[0].channels, Some(channels("Vox")));
        assert_eq!(v.devices[0].read_at, Some(42));
    }

    #[test]
    fn a_failed_read_keeps_the_previous_channels_and_shows_the_error() {
        let mut s = State::on("eth1".into(), Ipv4Addr::new(10, 0, 0, 100));
        s.apply(Change::Added(dev("Desk", 1)));
        let now = Instant::now();
        s.record(&dev("Desk", 1), Ok(read("Vox")), now, 42);
        s.record(&dev("Desk", 1), Err("no reply".into()), now + REFRESH, 99);
        let v = s.view();
        assert_eq!(v.devices[0].channels, Some(channels("Vox")));
        assert_eq!(v.devices[0].read_at, Some(42));
        assert_eq!(v.devices[0].error.as_deref(), Some("no reply"));
        s.record(&dev("Desk", 1), Ok(read("Bass")), now + REFRESH * 2, 100);
        assert_eq!(s.view().devices[0].error, None);
    }

    #[test]
    fn changed_records_make_it_due_and_drop_a_read_of_the_old_records() {
        let mut s = State::on("eth1".into(), Ipv4Addr::new(10, 0, 0, 100));
        s.apply(Change::Added(dev("Desk", 1)));
        let now = Instant::now();
        s.record(&dev("Desk", 1), Ok(read("Vox")), now, 42);
        s.apply(Change::Changed(dev("Desk", 2)));
        assert_eq!(s.due(now), vec![dev("Desk", 2)]);
        // A read that started before the change lands after it: ignored.
        s.record(&dev("Desk", 1), Ok(read("Old")), now, 43);
        assert_eq!(s.view().devices[0].channels, Some(channels("Vox")));
        assert_eq!(s.view().devices[0].address, "10.0.0.2:4440");
    }

    #[test]
    fn removed_device_leaves_the_list_case_aside() {
        let mut s = State::on("eth1".into(), Ipv4Addr::new(10, 0, 0, 100));
        s.apply(Change::Added(dev("Desk", 1)));
        s.apply(Change::Added(dev("amp", 3)));
        s.apply(Change::Removed("DESK".into()));
        let v = s.view();
        assert_eq!(v.devices.len(), 1);
        assert_eq!(v.devices[0].name, "amp");
        // A read of a removed device is dropped.
        s.record(&dev("Desk", 1), Ok(read("Vox")), Instant::now(), 1);
        assert_eq!(s.view().devices.len(), 1);
    }

    #[test]
    fn list_is_sorted_by_name_case_aside() {
        let mut s = State::on("eth1".into(), Ipv4Addr::new(10, 0, 0, 100));
        s.apply(Change::Added(dev("zeta", 1)));
        s.apply(Change::Added(dev("Alpha", 2)));
        s.apply(Change::Added(dev("beta", 3)));
        let names: Vec<_> = s.view().devices.into_iter().map(|d| d.name).collect();
        assert_eq!(names, ["Alpha", "beta", "zeta"]);
    }

    #[test]
    fn off_state_says_why() {
        let v = State::off(
            Some("eth9".into()),
            Some("interface eth9 has no IPv4 address".into()),
        )
        .view();
        assert!(!v.enabled);
        assert_eq!(v.interface.as_deref(), Some("eth9"));
        assert!(v.error.unwrap().contains("eth9"));
        assert!(v.devices.is_empty());
    }

    #[test]
    fn a_missing_interface_is_waited_for_and_the_thread_stops() {
        let stop = Arc::new(AtomicBool::new(false));
        let shared = start(
            Some("no-such-iface0".into()),
            Arc::clone(&stop),
            Arc::new(|_: &[api::ChangeEntry]| {}),
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let v = snapshot(&shared);
            if v.error
                .as_deref()
                .is_some_and(|e| e.contains("has no IPv4"))
            {
                assert!(!v.enabled);
                assert_eq!(v.interface.as_deref(), Some("no-such-iface0"));
                break;
            }
            assert!(Instant::now() < deadline, "{v:?}");
            std::thread::sleep(Duration::from_millis(50));
        }
        stop.store(true, Ordering::Relaxed);
    }

    #[test]
    fn missing_interface_is_an_error() {
        let e = interface_ipv4("no-such-iface0").unwrap_err();
        assert!(e.contains("no-such-iface0"), "{e}");
        assert!(interface_ipv4("lo").unwrap().is_loopback());
        assert_eq!(
            interface_netmask("lo", Ipv4Addr::LOCALHOST),
            Some(Ipv4Addr::new(255, 0, 0, 0))
        );
    }

    #[test]
    fn status_text_names_known_codes_and_only_for_subscribed_channels() {
        let mut rx = control::RxChannel {
            channel: 1,
            label: "In".into(),
            tx_channel: None,
            tx_device: None,
            status: 0,
        };
        assert_eq!(status_text(&rx), None);
        rx.tx_channel = Some("Vox".into());
        rx.tx_device = Some("desk".into());
        // Seen on site: status 9 with an unknown receiver detail.
        rx.status = 0x0301_0009;
        let (text, state) = status_text(&rx).unwrap();
        assert!(text.starts_with("Subscribed"), "{text}");
        assert_eq!(state.as_deref(), Some("connected"));
        rx.status = 4;
        assert_eq!(status_text(&rx).unwrap().0, "Subscribed (self)");
        rx.status = 1;
        let (text, state) = status_text(&rx).unwrap();
        assert_ne!(state.as_deref(), Some("connected"), "{text}");
        rx.status = 0x77;
        assert_eq!(status_text(&rx), Some(("0x77".to_owned(), None)));
    }

    #[test]
    fn a_devices_leg_filter_comes_from_its_arc_record() {
        // dstack v0.6.298 (#272, dstack#609): the ARC TXT says
        // `dstack_leg_filter` only while a checked leg is not filtered.
        let mut s = State::on("eth1".into(), Ipv4Addr::new(10, 0, 0, 100));
        let with = |name: &str, last: u8, word: Option<&str>| {
            let mut d = dev(name, last);
            if let Some(w) = word {
                d.txt
                    .insert(dstack::announce::LEG_FILTER_KEY.into(), w.into());
            }
            d
        };
        s.apply(Change::Added(with("open", 1, Some("open"))));
        s.apply(Change::Added(with("unknown", 2, Some("unknown"))));
        s.apply(Change::Added(with("filtered", 3, None)));
        // A value no device announces says nothing.
        s.apply(Change::Added(with("odd", 4, Some("filtered"))));
        let of = |s: &State, n: &str| {
            s.view()
                .devices
                .into_iter()
                .find(|d| d.name == n)
                .unwrap()
                .leg_filter
        };
        assert_eq!(of(&s, "open").as_deref(), Some("open"));
        assert_eq!(of(&s, "unknown").as_deref(), Some("unknown"));
        assert_eq!(of(&s, "filtered"), None);
        assert_eq!(of(&s, "odd"), None);
        // Filtered again: the key goes, and the word with it.
        s.apply(Change::Changed(with("open", 1, None)));
        assert_eq!(of(&s, "open"), None);
    }

    /// dstack 1.8.1 (#464, dstack issue 744): a program built with an older
    /// one reads the repaired rule of its Windows computer as an open filter.
    #[test]
    fn of_a_computers_filter_only_its_devices_with_the_newest_dstack_speak() {
        let mut s = State::on("eth1".into(), Ipv4Addr::new(10, 0, 0, 100));
        let with = |name: &str, last: u8, version: Option<&str>, open: bool| {
            let mut d = dev(name, last);
            if let Some(v) = version {
                let key = dstack::announce::VERSION_KEY;
                d.txt.insert(key.into(), v.into());
            }
            if open {
                let key = dstack::announce::LEG_FILTER_KEY;
                d.txt.insert(key.into(), "open".into());
            }
            d
        };
        let open = |s: &State| -> Vec<String> {
            let devices = s.view().devices.into_iter();
            let open = devices.filter(|d| d.leg_filter.as_deref() == Some("open"));
            open.map(|d| d.name).collect()
        };
        s.apply(Change::Added(with("songs", 1, Some("1.7.1"), true)));
        s.apply(Change::Added(with("wall", 1, Some("1.6.1"), true)));
        // Another computer's, and one that says no version.
        s.apply(Change::Added(with("other", 2, Some("1.6.1"), true)));
        s.apply(Change::Added(with("mute", 3, None, true)));
        assert_eq!(
            open(&s),
            ["mute", "other", "songs"],
            "the newest one's word"
        );
        // 1.10 is newer than 1.9 and 1.7.
        s.apply(Change::Added(with("send", 1, Some("1.10.0"), false)));
        assert_eq!(open(&s), ["mute", "other"]);
        // What the newest says stands.
        s.apply(Change::Changed(with("send", 1, Some("1.10.0"), true)));
        assert_eq!(open(&s), ["mute", "other", "send"]);
    }

    #[test]
    fn where_a_devices_mdns_runs_comes_from_its_arc_record() {
        // dstack v0.6.298 (#307, dstack#612): `dstack_mdns=process` only
        // while its application announces itself.
        let mut s = State::on("eth1".into(), Ipv4Addr::new(10, 0, 0, 100));
        for (name, last, word) in [
            ("own", 1, Some("process")),
            ("hub", 2, None),
            ("odd", 3, Some("service")),
        ] {
            let mut d = dev(name, last);
            if let Some(w) = word {
                d.txt.insert(dstack::announce::MDNS_KEY.into(), w.into());
            }
            s.apply(Change::Added(d));
        }
        let said: Vec<_> = s
            .view()
            .devices
            .into_iter()
            .map(|d| (d.name, d.mdns_via))
            .collect();
        assert_eq!(
            said,
            [
                ("hub".to_owned(), None),
                ("odd".to_owned(), None),
                ("own".to_owned(), Some("process".to_owned()))
            ]
        );
    }

    #[test]
    fn a_devices_dstack_version_comes_from_its_arc_record() {
        // #277: `dstack_vers` as the record says it; none on another
        // maker's device.
        let mut s = State::on("eth1".into(), Ipv4Addr::new(10, 0, 0, 100));
        let mut ours = dev("ours", 1);
        ours.txt
            .insert(dstack::announce::VERSION_KEY.into(), "0.6.280".into());
        s.apply(Change::Added(ours));
        s.apply(Change::Added(dev("theirs", 2)));
        let of = |n: &str| {
            s.view()
                .devices
                .into_iter()
                .find(|d| d.name == n)
                .unwrap()
                .dstack
        };
        assert_eq!(of("ours").as_deref(), Some("0.6.280"));
        assert_eq!(of("theirs"), None);
    }

    #[test]
    fn why_a_receiver_has_no_resends_comes_from_its_arc_record() {
        // dstack v0.6.313 (#164): `dstack_resend` only while a linked
        // source has given no lease for 60 s.
        let mut s = State::on("eth1".into(), Ipv4Addr::new(10, 0, 0, 100));
        let with = |name: &str, last: u8, word: Option<&str>| {
            let mut d = dev(name, last);
            if let Some(w) = word {
                d.txt.insert(dstack::announce::RESEND_KEY.into(), w.into());
            }
            d
        };
        for (k, word) in ["silent", "no_flow", "too_wide", "no_record", "not_asked"]
            .into_iter()
            .enumerate()
        {
            s.apply(Change::Added(with(word, k as u8 + 1, Some(word))));
        }
        s.apply(Change::Added(with("fine", 10, None)));
        s.apply(Change::Added(with("odd", 11, Some("granted"))));
        for d in s.view().devices {
            let want = (!["fine", "odd"].contains(&d.name.as_str())).then(|| d.name.clone());
            assert_eq!(d.resend_missing, want, "{}", d.name);
        }
        // The lease is back: the key goes, and the word with it.
        s.apply(Change::Changed(with("silent", 1, None)));
        let devices = s.view().devices;
        let back = devices.iter().find(|d| d.name == "silent").unwrap();
        assert_eq!(back.resend_missing, None);
    }
}
