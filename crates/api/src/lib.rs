//! The JSON the server's `/api/devices` sends and the web app reads. One
//! definition for both sides, so they cannot drift apart.

use serde::{Deserialize, Serialize};

pub mod chan;
pub mod clock;
mod events;
pub use events::*;
mod locks;
pub use locks::*;
pub mod losses;
pub mod netcfg;
mod rename;
pub mod resend;
pub use rename::*;
mod mapshow;
pub use mapshow::*;
mod maychange;
pub use maychange::*;
mod machine;
pub use machine::*;
mod scene;
pub use scene::*;
mod readiness;
pub use readiness::*;
mod rules;
pub use rules::*;
mod alarms;
pub use alarms::*;
mod addresses;
pub use addresses::*;
mod lipsync;
pub use lipsync::*;
pub mod machines;
pub mod rigtest;
pub mod service;
pub mod switch;

/// `GET /api/devices`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Devices {
    /// Discovery runs (a Dante interface is configured and has an IPv4).
    pub enabled: bool,
    /// The Dante interface from the config, if any.
    pub interface: Option<String>,
    /// Why discovery does not run, when it does not.
    pub error: Option<String>,
    /// The devices, sorted by name (case aside).
    pub devices: Vec<Device>,
    /// When this discovery started (unix seconds): a device seen within
    /// its first sweep was already on the network then.
    #[serde(default)]
    pub started_at: u64,
    /// Devices this server listed before that are not listed now (#122):
    /// switched off or gone. Each with its last record, so the Map keeps its
    /// box, its place and its last subscriptions.
    #[serde(default)]
    pub absent: Vec<Absent>,
    /// Names two or more devices answer under at once (#169): dstack's
    /// warning (`Discovery::same_names`, dstack#527), never derived here.
    #[serde(default)]
    pub same_names: Vec<SameName>,
    /// Devices seen under a new name while listed receivers still
    /// subscribe to the old one (#217: Dante routes by name, a rename
    /// outside mcontrol leaves them without a source). Shown with a
    /// confirmed re-route; nothing moves by itself.
    #[serde(default)]
    pub renamed: Vec<Renamed>,
}

/// Two or more devices answering under one Dante name at once (#169).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SameName {
    /// The name, case aside (as the first answer has it).
    pub name: String,
    /// Each device answering under it, by device id.
    pub devices: Vec<SameNameDevice>,
}

impl SameName {
    /// Each device's addresses, as the warning and its log entry name
    /// them: `a, b / c` (its ARC address when no source was heard).
    pub fn addresses(&self) -> String {
        self.devices
            .iter()
            .map(|d| match d.addresses.as_slice() {
                [] => d.arc.clone().unwrap_or_else(|| "no address".to_owned()),
                a => a.join(", "),
            })
            .collect::<Vec<_>>()
            .join(" / ")
    }
}

/// One of the devices of a [`SameName`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SameNameDevice {
    /// Its mDNS instance name (`X (2)` after an mDNS conflict's rename).
    pub instance: String,
    /// The addresses its answers came from.
    pub addresses: Vec<String>,
    /// Its ARC address (`ip:port`), when heard.
    pub arc: Option<String>,
    /// Its device id (hex), the `_netaudio-cmc` record's `id`.
    pub device_id: Option<String>,
    /// When it was first and last heard (unix seconds).
    pub first_seen: u64,
    pub last_seen: u64,
}

/// A device that was on the network and is not now.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Absent {
    /// Its last record, as read while it was listed.
    pub device: Device,
    /// When it was last listed (unix seconds), and how long ago that is.
    pub last_seen: u64,
    pub ago_s: u64,
    /// Heard now on another network the box listens on (#188), not on the
    /// Dante network: never controlled from there.
    #[serde(default)]
    pub elsewhere: Option<Elsewhere>,
}

/// Where a device is heard instead of the Dante network (#188).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Elsewhere {
    /// Its address there.
    pub address: String,
    /// The box's interface it is heard on.
    pub interface: String,
}

/// `POST /api/forget`: a device that is gone for good leaves the Map.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Forget {
    pub device: String,
}

/// One Dante device: what its mDNS records say, and its last ARC read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    pub name: String,
    /// When discovery first listed it (unix seconds), kept while it stays
    /// listed: how a just-connected device is found.
    #[serde(default)]
    pub seen_at: u64,
    /// Its ARC address, `ip:port`.
    pub address: String,
    /// mDNS `mf`.
    pub manufacturer: Option<String>,
    /// The model: mDNS `router_info` (board name), else `model`.
    pub model: Option<String>,
    /// The last complete read; `None` before the first one.
    pub channels: Option<Channels>,
    /// The device's settings, as last read; `None` before the first read
    /// or when the device does not answer the settings read.
    pub settings: Option<Settings>,
    /// What the device says it is (product and board info, encoding);
    /// `None` until it answers.
    pub info: Option<Info>,
    /// Its clock status at the last read; `None` before it or when it did
    /// not answer (`clock_error` says why).
    pub clock: Option<Clock>,
    pub clock_error: Option<String>,
    /// Its network interfaces at the last read, primary first; `None`
    /// before it or when it did not answer (`network_error` says why).
    pub network: Option<Vec<NetPort>>,
    pub network_error: Option<String>,
    /// Its port mode, read with the network info (#268): `None` when that
    /// read failed, its mode does not read, or it lists one interface.
    #[serde(default)]
    pub port_mode: Option<netcfg::PortModes>,
    /// Its PC's Dante-leg filter as its ARC record says (#272, dstack
    /// v0.6.298 `dstack_leg_filter`): `open` (a datagram to a non-Dante
    /// port left the leg: the alarm) or `unknown` (the check could not be
    /// made); `None` while filtered, not checked, or a device that does not
    /// say.
    #[serde(default)]
    pub leg_filter: Option<String>,
    /// Why its lost packets are not asked again, as its ARC record says
    /// (#164, dstack v0.6.313 `dstack_resend`, the worst of its links):
    /// `silent`, `no_flow`, `too_wide`, `no_record` or `not_asked` once a
    /// linked source has given no lease for 60 s; `None` while every link
    /// works, or a device that does not say.
    #[serde(default)]
    pub resend_missing: Option<String>,
    /// Where its mDNS runs, as its ARC record says (#307, dstack v0.6.298
    /// `dstack_mdns`): `process` while its application announces itself
    /// and not through its PC's hub; `None` through the hub, or a device
    /// that does not say.
    #[serde(default)]
    pub mdns_via: Option<String>,
    /// The dstack it runs, as its ARC record says (`dstack_vers`, #277);
    /// `None` on other makers' devices.
    #[serde(default)]
    pub dstack: Option<String>,
    /// The dstack the rig's pin names for it (#277, `[[dstack_pins]]`);
    /// `None` when no pin names its model: its version is not judged.
    #[serde(default)]
    pub dstack_pin: Option<String>,
    /// Unix seconds of the last complete read.
    pub read_at: Option<u64>,
    /// The last read's error, when it failed (the previous read stays).
    pub error: Option<String>,
    /// Its connected subscriptions checked against the transmitters' TX
    /// flows (#163): whether a live flow to it carries each one.
    #[serde(default)]
    pub carriage: Vec<Carriage>,
}

/// One connected subscription checked against its transmitter's TX flows
/// (#163): a receiver can say `Subscribed` while the flow to it carries
/// the channel in no slot (an empty slot after a transmitter restart).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Carriage {
    /// The RX channel (from 1) and its label.
    pub rx_channel: u16,
    pub rx_label: String,
    /// The subscribed TX channel and device.
    pub source: Source,
    /// The TX channel's number on its device, when its name resolves.
    pub tx_channel: Option<u16>,
    /// The flow that carries it, or the flow to the receiver that does
    /// not (`slot 2 unicast -,3,12,14 -> 10.0.0.5:4321`, `-` an empty
    /// slot); `None` when no flow goes to the receiver.
    pub flow: Option<String>,
    /// `carried`, `empty-slot` (the flow to the receiver has an empty slot
    /// and no slot carries it), `missing` (no slot carries it) or
    /// `no-flow` (no flow goes to the receiver), `silent` (a flow carries it
    /// and not one packet of it arrives, #473), or `unknown` (not checked,
    /// never flagged: `note` says why).
    pub state: String,
    /// Still not carried after the receiver and the transmitter were both
    /// read again: the alarm.
    pub flagged: bool,
    /// For `unknown` (not checked): why.
    pub note: Option<String>,
}

impl Carriage {
    /// Whether a flow carries it and nothing arrives (#473).
    pub fn silent(&self) -> bool {
        self.state == "silent"
    }

    /// The alarm's words: receiver channel, TX channel and flow.
    pub fn text(&self) -> String {
        let tx = match self.tx_channel {
            Some(n) => chan::on(&self.source.device, n, &self.source.channel),
            None => chan::unnumbered(&self.source.device, &self.source.channel),
        };
        let why = match (self.state.as_str(), &self.flow) {
            ("empty-slot", Some(f)) => format!("an empty slot in {f}"),
            (_, Some(f)) => format!("in no slot of {f}"),
            _ => "no flow to the receiver".to_owned(),
        };
        let what = if self.silent() {
            format!(
                "nothing arrives, {}",
                self.flow.as_deref().unwrap_or_default()
            )
        } else {
            format!("not carried, {why}")
        };
        format!(
            "{} ← {tx}: {what}",
            chan::channel(self.rx_channel, &self.rx_label)
        )
    }
}

/// A device's settings (ARC 0x1100), each `None` when the device does not
/// report it. Latencies in µs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub sample_rate: Option<u32>,
    pub pullup: Option<u32>,
    pub latency_configured_us: Option<u32>,
    pub latency_active_us: Option<u32>,
    pub latency_default_us: Option<u32>,
    pub latency_min_us: Option<u32>,
    pub latency_max_us: Option<u32>,
}

/// What a device says it is: its product info and board info (UDP 8700)
/// and its encoding (from its TX channels). Each `None` when not reported.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Info {
    pub manufacturer: Option<String>,
    pub model: Option<String>,
    pub product_version: Option<String>,
    pub software_version: Option<String>,
    pub firmware_version: Option<String>,
    /// The Dante platform (`Brooklyn II`, `UltimoX2`).
    pub platform: Option<String>,
    pub platform_software: Option<String>,
    pub platform_hardware: Option<String>,
    /// Bits per sample, shared by all its TX channels.
    pub encoding_bits: Option<u32>,
    /// The sample rates the device takes (UDP 8700); empty when it does
    /// not say.
    #[serde(default)]
    pub sample_rates: Vec<u32>,
    /// A rate set but not yet in effect (applied at the device's next start).
    #[serde(default)]
    pub sample_rate_pending: Option<u32>,
}

/// `POST /api/setting`: one setting of one device, confirmed by the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingChange {
    pub device: String,
    pub setting: Setting,
}

/// The setting to write and its new value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Setting {
    LatencyUs(u32),
    SampleRateHz(u32),
    EncodingBits(u32),
}

impl Setting {
    /// Its name in the changes log.
    pub fn what(self) -> &'static str {
        match self {
            Setting::LatencyUs(_) => "latency",
            Setting::SampleRateHz(_) => "sample_rate",
            Setting::EncodingBits(_) => "encoding",
        }
    }
}

/// A device's clock status (UDP 8700, Dante's clock stats). States the
/// stack has no name for read as their code (`state 4`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Clock {
    /// Some PTP port leads.
    pub leader: bool,
    /// The device is the grandmaster.
    pub grandmaster: bool,
    /// The clock state: `disciplined`, `undisciplined`.
    pub state: String,
    /// The servo state: `synchronized`, `none`.
    pub sync: String,
    pub stratum: u8,
    pub frequency_ppb: i32,
    pub max_drift_ppb: u32,
    /// Clock ids as MACs, `aa:bb:cc:dd:ee:ff`.
    pub id: String,
    pub master: String,
    pub grandmaster_id: String,
    /// Each PTP port's state: `leader`, `follower`, `disabled`.
    pub ports: Vec<String>,
    /// `none`, `valid`, `unknown`; `None` when the device does not say.
    pub word_clock: Option<String>,
    /// Its "preferred leader" setting (#334); `None`: it has none.
    #[serde(default)]
    pub preferred: Option<bool>,
}

impl Clock {
    /// Whether it leads the Dante clock. One that follows on a port and
    /// leads on another (a boundary clock: the FOH card gives the cameras'
    /// network its clock, #334) is a follower.
    pub fn leads(&self) -> bool {
        self.leader && (self.grandmaster || !self.ports.iter().any(|p| p == "follower"))
    }
}

/// One network interface of a device (UDP 8700 network info).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetPort {
    /// Mbit/s; 0: no link.
    pub link_mbit: u16,
    pub mac: String,
    pub ip: String,
    pub netmask: String,
    pub gateway: String,
    pub dns: String,
    /// It runs a fixed address, not DHCP (#224, dstack v0.6.276).
    #[serde(default)]
    pub static_ip: bool,
    /// What its next reboot takes, when the device says (#224).
    #[serde(default)]
    pub configured: Option<netcfg::Addressing>,
    /// The configuration differs from what runs: a reboot applies it.
    #[serde(default)]
    pub reboot_needed: bool,
}

/// A device's channels, read over ARC.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Channels {
    pub tx: Vec<TxChannel>,
    pub rx: Vec<RxChannel>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TxChannel {
    /// From 1.
    pub channel: u16,
    pub label: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RxChannel {
    /// From 1.
    pub channel: u16,
    pub label: String,
    /// The subscribed TX channel and device; `None` when not subscribed.
    pub source: Option<Source>,
    /// The subscription's status in Dante Controller's words
    /// (`Subscribed (unicast)`, `Unresolved`, ...), or its code in hex when
    /// unknown; `None` when not subscribed.
    pub status: Option<String>,
    /// What the status means for the audio: `connected`, `pending`, `idle`
    /// or `error`; `None` when not subscribed or the code is unknown.
    pub state: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub channel: String,
    pub device: String,
}

/// `POST /api/subscription`: set (`source` given) or remove (`None`) the
/// subscription of one RX channel. The page sends it only after the user
/// confirmed the change.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubscriptionChange {
    pub rx_device: String,
    /// From 1.
    pub rx_channel: u16,
    pub source: Option<Source>,
}

/// The answer to a [`SubscriptionChange`]: the channel as the device
/// reports it after the change (read back), or why it failed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeResult {
    /// The device reports the requested subscription now.
    pub ok: bool,
    pub message: String,
    /// The channel read back from the device, when the read worked.
    pub channel: Option<RxChannel>,
}

/// `POST /api/rename`: a new label for a TX or RX channel (`name` `None`
/// resets it to the channel's default), or a new device name. Sent only
/// after the user confirmed it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rename {
    pub device: String,
    pub target: RenameTarget,
    pub name: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RenameTarget {
    /// TX channel (from 1).
    Tx(u16),
    /// RX channel (from 1).
    Rx(u16),
    /// The device's own name.
    #[default]
    Device,
}

/// `GET /api/flows/{device}`: the device's TX flows, as it lists them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TxFlows {
    pub device: String,
    pub flows: Vec<TxFlow>,
    /// Records the device listed that did not read.
    pub unread: usize,
    /// How many TX flows the device has room for.
    pub slots: u16,
}

/// One TX flow.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TxFlow {
    /// The flow's global id.
    pub id: u16,
    /// Its media-local slot.
    pub slot: u16,
    pub multicast: bool,
    /// The TX channels it carries (from 1), in order.
    pub channels: Vec<u16>,
    /// Where it goes, `ip:port`: a multicast flow's group, a unicast flow's
    /// receiver.
    pub destinations: Vec<String>,
}

/// `POST /api/multicast`: a new multicast flow of these TX channels (from
/// 1, at most 8) on `device`. Sent only after the user confirmed it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MulticastCreate {
    pub device: String,
    pub channels: Vec<u16>,
}

/// `POST /api/multicast/delete`: delete the multicast flow in media-local
/// slot `slot` of `device`. Sent only after the user confirmed it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MulticastDelete {
    pub device: String,
    pub slot: u16,
}

/// One logged change (`GET /api/changes`, newest first): a subscription
/// change, or a rename (`kind` `rename`, the names in `name_*`).
/// Who a change seen on the network is logged as ([`ChangeEntry::user`]).
pub const OUTSIDE: &str = "outside mcontrol";
/// The same in the lines logged before 28.12.2026, when this project was
/// called dcontroller (#197).
const OUTSIDE_BEFORE: &str = "outside dcontroller";

impl ChangeEntry {
    /// The change was seen on the network, nobody made it here.
    pub fn outside(&self) -> bool {
        [OUTSIDE, OUTSIDE_BEFORE].contains(&self.user.as_str())
    }

    /// Who made it, in the words of today.
    pub fn by(&self) -> &str {
        if self.outside() { OUTSIDE } else { &self.user }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChangeEntry {
    /// Unix seconds.
    pub at: u64,
    /// The Cloudflare Access e-mail, or `local` without Access.
    pub user: String,
    /// `subscription` (also when empty, as in the first log lines),
    /// `rename`, `setting` or `multicast` (a new TX multicast flow: the
    /// channels in `name_asked`, the flow read back in `name_after`).
    pub kind: String,
    /// For a rename: `tx`, `rx` or `device`; for a setting: `latency`,
    /// `sample_rate` or `encoding`.
    pub what: String,
    /// The device the change went to (for a subscription, the receiver).
    pub rx_device: String,
    /// The channel (0 for a device rename).
    pub rx_channel: u16,
    pub rx_label: String,
    /// For a rename: the name before, asked for (`None` = default) and
    /// after; for a setting: its value before, asked for and after, as text.
    pub name_before: Option<String>,
    pub name_asked: Option<String>,
    pub name_after: Option<String>,
    /// The subscription before, as read before the change.
    pub before: Option<Source>,
    /// The subscription asked for (`None` = remove).
    pub requested: Option<Source>,
    /// The subscription read back after the change.
    pub after: Option<Source>,
    pub ok: bool,
    pub message: String,
    /// For a subscription changed outside mcontrol: the controller that
    /// asked for it, `ip:port` as the device recorded it, then the Dante
    /// device at that IP in brackets when one is listed (#175). `None` when
    /// the device keeps no such record (no dstack device, or an older one)
    /// or its record does not hold the change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub controller: Option<String>,
}

/// `GET /api/places`: where the owner put each device on the Map (#122),
/// the places in the order their areas stand (as first used).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Places {
    pub places: Vec<Place>,
    /// The places in use, in the order of their first use: what the page
    /// offers.
    pub names: Vec<String>,
    /// When each device is drawn on the Map (#255), only those set to
    /// other than [`MapShow::Always`], by name.
    pub shows: Vec<DeviceShow>,
    /// The parts the operator joined to a machine (#260), by machine, then
    /// part.
    pub machines: Vec<MachineJoin>,
}

/// A device's place; as `POST /api/place`, an empty `place` takes it away.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    pub device: String,
    pub place: String,
    /// Only in a `POST`: where in its place the device goes. The device it
    /// stands before; `""` for the end; `None` leaves a device that is
    /// already in that place where it is, and puts a new one at the end.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
}

/// `POST /api/place-order`: puts a place before another among the places
/// (`before` empty: last).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlaceOrder {
    pub place: String,
    pub before: String,
}

/// The longest place name kept.
pub const PLACE_LEN: usize = 40;

/// `GET /api/meters/{device}`: the device's channel levels, as Dante
/// Controller's meters show them, from the frames it sends while someone
/// watches.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MeterReport {
    pub device: String,
    /// Milliseconds since the last frame; `None` before the first.
    pub age_ms: Option<u64>,
    pub frames: u64,
    pub tx: Vec<ChannelLevel>,
    pub rx: Vec<ChannelLevel>,
    /// Why there are no levels, when there are none.
    pub error: Option<String>,
    /// While the watch has neither a frame nor an error yet (#178): it
    /// runs, the first frame is not here. Absent in older servers' answers.
    #[serde(default)]
    pub note: Option<String>,
}

/// One channel's level in a meter frame.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ChannelLevel {
    /// From 1.
    pub channel: u16,
    pub label: String,
    /// dBFS (0 when clipping); `None` muted or not sent.
    pub dbfs: Option<f32>,
    pub clip: bool,
    pub muted: bool,
}

/// `GET /api/bridge/{device}?from=&to=`: a dasio bridge device's own
/// figures over a time range (dcontroller #108, read with dstack #391's
/// info request), at most [`HISTORY_POINTS`] points, oldest first. Empty
/// for a device that never answered.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bridge {
    pub device: String,
    pub from: i64,
    pub to: i64,
    pub points: Vec<BridgePoint>,
}

/// One stored read of a bridge device's figures. Targets and converter
/// delays in µs (0: no driver open yet); underruns since the device's
/// start; late callbacks and the lateness bins this driver run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BridgePoint {
    /// Unix seconds.
    pub t: i64,
    /// The device's own Dante latency (P) then, µs; 0 when not known.
    pub latency_us: u32,
    pub to_asio_target_us: u32,
    pub from_asio_target_us: u32,
    pub to_asio_converter_delay_us: u32,
    pub from_asio_converter_delay_us: u32,
    pub to_asio_underruns: u64,
    pub from_asio_underruns: u64,
    /// The latest underrun's cause per side: none, bridge, driver, unknown.
    pub to_asio_cause: String,
    pub from_asio_cause: String,
    pub late_callbacks: u64,
    /// Driver callbacks per 0.25 ms lateness bin (250 µs .. 2000 µs, the top one open).
    pub late_bins: Vec<u64>,
    /// When the device's figures started (ms since 1970): a change is a restart.
    pub run_start_unix_ms: u64,
    /// The bridge's own card-to-card time each way (dcontroller #117): a
    /// sample's time from its arrival at one card until it leaves the
    /// other, µs; `None` while the device does not say (figures v1).
    #[serde(default)]
    pub card_asio_to_dante_us: Option<u32>,
    #[serde(default)]
    pub card_dante_to_asio_us: Option<u32>,
    /// The ASIO driver's name, when the device says.
    #[serde(default)]
    pub driver: Option<String>,
}

impl BridgePoint {
    /// Dante to ASIO: the device's latency, the to-ASIO target and the
    /// to-ASIO converter delay, µs.
    pub fn dante_to_asio_us(&self) -> u32 {
        self.latency_us + self.to_asio_target_us + self.to_asio_converter_delay_us
    }

    /// ASIO to Dante: the from-ASIO target and converter delay, µs.
    pub fn asio_to_dante_us(&self) -> u32 {
        self.from_asio_target_us + self.from_asio_converter_delay_us
    }

    /// Both card-to-card times (ASIO to Dante, Dante to ASIO), µs, when
    /// the device gives both (#117).
    pub fn card_us(&self) -> Option<(u32, u32)> {
        Some((self.card_asio_to_dante_us?, self.card_dante_to_asio_us?))
    }

    /// The ASIO side's name for the panel: the driver's, else "ASIO".
    pub fn asio_name(&self) -> &str {
        self.driver.as_deref().unwrap_or("ASIO")
    }
}

/// `GET /api/history/{device}?from=&to=`: a receiver's packet latency per
/// RX flow over a time range, from the server's recorder, bucketed to at
/// most [`HISTORY_POINTS`] points.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct History {
    pub device: String,
    /// The range asked for, unix seconds.
    pub from: i64,
    pub to: i64,
    /// Seconds per bucket.
    pub step_s: i64,
    /// The stored resolution the buckets come from, seconds (1, 60, 3600).
    pub tier_s: i64,
    /// Each bucket's start, unix seconds; the flows' series align with it.
    pub t: Vec<i64>,
    pub flows: Vec<FlowHistory>,
    /// Every source device recorded so far, on any receiver, first seen
    /// first: a device's place here gives it its colour on every chart.
    pub source_order: Vec<String>,
    /// Why there is nothing, when there is nothing.
    pub error: Option<String>,
    /// The resend counts per source device into this receiver (#219), on
    /// the same buckets as the flows; only sources with counts.
    #[serde(default)]
    pub resend: Vec<resend::ResendSeries>,
}

/// `GET /api/overview`: every recorded receiver's latency over the last
/// hour, for the latency dialog.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Overview {
    /// Unix seconds the summary ends at.
    pub now: i64,
    pub receivers: Vec<ReceiverSummary>,
}

/// One receiver's latency, summed over its flows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceiverSummary {
    pub device: String,
    /// Flows recorded in the last hour.
    pub flows: u16,
    /// The largest per-second peak in the last hour, µs, and the latency of
    /// the flow it came from.
    pub peak_us: u32,
    pub latency_us: u32,
    /// Late packets in the last hour.
    pub late_1h: u64,
    /// Seconds with late packets in the last hour and the last 5 minutes:
    /// how much of the time was hit, not how many packets (one late packet
    /// is a fraction of a millisecond of audio).
    pub late_s_1h: u64,
    pub late_s_5m: u64,
    /// The last hour in [`SPARK_POINTS`] buckets: the typical second (the
    /// mean of the per-second peaks, as the latency chart draws it), largest
    /// over all flows, as a share of that flow's latency, per mille (1000 =
    /// at the latency); `None` with nothing recorded.
    pub spark: Vec<Option<u32>>,
    /// Seconds since the last sample.
    pub age_s: Option<i64>,
}

/// Buckets in a receiver's overview sparkline.
pub const SPARK_POINTS: i64 = 60;

/// `GET /api/clocks`: every dstack device's own clock figures (dsync's
/// follower in the device and its view of the PC's dsync service), as last
/// read with dstack's clock figures request (dcontroller #124, dstack #429).
/// A device that does not answer the request is not listed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Clocks {
    /// Unix seconds.
    pub now: i64,
    pub nodes: Vec<ClockNode>,
    /// The dsync service nodes the box's config names, each as it last
    /// answered `:8898/status` over the LAN.
    #[serde(default)]
    pub services: Vec<DsyncNode>,
}

/// One dsync service node (a PC's clock service): the health fields of its
/// status, as dsync names them. `offset_ns` and `settled` are not here:
/// dsync says they are no measure of health.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DsyncNode {
    /// As the box's config names it (`host:port`).
    pub node: String,
    /// Seconds since its last answer; `None` when it never answered.
    pub age_s: Option<i64>,
    /// Why the last ask failed; `None` when it answered.
    pub error: Option<String>,
    pub version: Option<String>,
    /// ACQ, PROD, LOCK, NANO, NTP-only, FALLBACK.
    pub mode: Option<String>,
    pub ptp_phase_locked: Option<bool>,
    /// The lock's quality, µs (dsync alarms at 50).
    pub ptp_phase_error_us: Option<f64>,
    /// Seconds since the last PTP packet; `None`: never.
    pub last_ptp_rx_age_s: Option<f64>,
    pub ptp_rx_pps: Option<f64>,
    /// The grandmaster's id, `aa:bb:cc:dd:ee:ff`, and where it was heard.
    pub gm_uuid: Option<String>,
    pub gm_source_ip: Option<String>,
    pub drift_ppm: Option<f64>,
    pub fallback_role: Option<String>,
    /// The clock alarm's reason while it is active.
    pub alarm: Option<String>,
    /// A travelling node (the box's config says so): no alarm while it
    /// does not answer; one that refuses is ([`DsyncNode::stopped`]).
    #[serde(default)]
    pub may_be_off: bool,
    /// The `/status` contract's version the node states (dsync v1.35.15 on);
    /// `None`: an older dsync that names none (#124).
    #[serde(default)]
    pub schema: Option<u32>,
    /// For how long it has been in trouble ([`DsyncNode::ill`]) for any
    /// cause without a break, ms, as the server saw it read after read, in
    /// steps of 10 s up to [`HELD_MS`] (#345); `None` while it is not.
    #[serde(default)]
    pub unwell_ms: Option<u64>,
}

/// A dsync service node's stored states from `from` to `to` (unix
/// seconds), at most [`HISTORY_POINTS`], oldest first (#124 2c).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DsyncHistory {
    pub node: String,
    pub from: i64,
    pub to: i64,
    pub points: Vec<DsyncPoint>,
}

/// One stored state of a dsync service node.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DsyncPoint {
    pub t: i64,
    /// It answered the last ask (a newer-schema node answers with no figures).
    pub answered: bool,
    pub locked: Option<bool>,
    pub phase_error_us: Option<f64>,
    pub mode: Option<String>,
}

impl DsyncPoint {
    /// Its clock had no usable lock then: it did not answer, or said it is
    /// not locked.
    pub fn lost(&self) -> bool {
        !self.answered || self.locked == Some(false)
    }
}

/// The video network as camera-box's nodes report it (#124 phase 1): the
/// nodes and every video connection with its windows (5 min, 1 h, 3 h, 6 h).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct VideoReport {
    /// Unix seconds the figures end at.
    pub now: i64,
    /// Why the node list could not be read; `None` when it was (or no
    /// discovery URL is configured: then `nodes` is empty too).
    pub discovery_error: Option<String>,
    pub nodes: Vec<VideoNode>,
    pub connections: Vec<VideoConn>,
    /// The video nodes left out of the Map on this box (#182): not part of
    /// the editing rig (a camera with another role).
    #[serde(default)]
    pub left_out: Vec<String>,
    /// The cameras whose tally light may run on WiFi (#292): the box's
    /// config `tally_wifi`, as written there.
    #[serde(default)]
    pub tally_wifi: Vec<String>,
}

impl VideoReport {
    /// `name` is left out of the Map (#182), the case aside.
    /// A WiFi tally light is this camera's own way (#292, `tally_wifi`),
    /// the case aside.
    pub fn wifi_tally(&self, name: &str) -> bool {
        self.tally_wifi.iter().any(|x| x.eq_ignore_ascii_case(name))
    }

    pub fn left_out(&self, name: &str) -> bool {
        self.left_out.iter().any(|x| x.eq_ignore_ascii_case(name))
    }

    /// The `in` connections the Map draws as video lines: no Dante audio,
    /// none with an end left out (#182).
    pub fn drawn(&self) -> impl Iterator<Item = &VideoConn> {
        self.connections.iter().filter(|c| {
            c.direction == "in"
                && c.kind != "dante"
                && ![c.node.as_str(), c.from_name(), c.sink.as_str()]
                    .iter()
                    .any(|n| self.left_out(n))
        })
    }
}

/// `POST /api/video/leave-out` (#182): a video node leaves the Map
/// (`out`), or comes back.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LeaveOut {
    pub node: String,
    pub out: bool,
}

/// A video node (a cambox, an OBS box) as discovery names it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoNode {
    pub name: String,
    /// `cambox`, `obs`; `vswitcher` while a strih is read from it (#329),
    /// `streamer` while a stream PC is (#434).
    pub kind: String,
    /// Seconds since its last answer; `None`: never.
    pub age_s: Option<i64>,
    /// Why the last ask failed (or its schema is newer than read here).
    pub error: Option<String>,
    /// A camera node's own loss (#124): the pictures its capture never
    /// delivered or delivered corrupted (`video::capture_of`); `None` for
    /// a node that counts none (an OBS box).
    #[serde(default)]
    pub capture: Option<VideoCapture>,
    /// The host of its URL in the node list (#260): the machine it runs
    /// on, so the Map puts the rig services at that host in its box.
    /// `None` from a server before it.
    #[serde(default)]
    pub host: Option<String>,
    /// The port of its URL in the node list, when it names one: vcapture
    /// serves its status on the same port, so two cameras on one PC are
    /// told apart by it (#289).
    #[serde(default)]
    pub port: Option<u16>,
    /// The cameraman's screen on a camera node (vstack#106, vcapture
    /// 1.9.12 on): `None` for a node that says nothing about one.
    #[serde(default)]
    pub screen: Option<VideoScreen>,
    /// Its newest read's run (`run_id`): an OBS box's changes when OBS
    /// starts again (#259).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    /// A camera whose picture is black: it is off or gives no signal (#454);
    /// `None` for a node that does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub black: Option<bool>,
}

/// The kinds of a node that cuts pictures: OBS, or in its place vswitcher
/// on a strih (#329) and streamer on a stream PC (#434).
pub const OBS: &str = "obs";
pub const VSWITCHER: &str = "vswitcher";
pub const STREAMER: &str = "streamer";

impl VideoNode {
    /// Its newest asks found nothing at its address
    /// ([`service::no_host`]): what it last said is no reading of now, and
    /// that nothing comes from it is no fault.
    pub fn away(&self) -> bool {
        self.error.as_deref().is_some_and(service::no_host)
    }

    /// It does not answer, for longer than what passes by itself
    /// ([`HELD_MS`]).
    pub fn silent(&self) -> bool {
        self.error
            .as_deref()
            .is_some_and(|e| e != service::NOT_ASKED)
            && self
                .age_s
                .is_none_or(|s| s.saturating_mul(1000) >= HELD_MS.cast_signed())
    }

    /// Its PC is off or not on the network: [`Self::away`] and
    /// [`Self::silent`].
    pub fn gone(&self) -> bool {
        self.away() && self.silent()
    }

    /// The program that cuts on this node, as people call it; `None` for a
    /// camera.
    pub fn cuts(&self) -> Option<&'static str> {
        if self.kind.eq_ignore_ascii_case(OBS) {
            Some("OBS")
        } else if self.kind.eq_ignore_ascii_case(VSWITCHER) {
            Some(VSWITCHER)
        } else if self.kind.eq_ignore_ascii_case(STREAMER) {
            Some(STREAMER)
        } else {
            None
        }
    }
}

/// A camera node's HDMI screen for the cameraman, as the node's `display`
/// says it (#294).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoScreen {
    /// A monitor is connected.
    pub connected: bool,
    /// A picture was written to it in the last 2 s.
    pub drawing: bool,
    /// What it shows: the NDI source, or `local` (the camera's own picture).
    pub source: Option<String>,
}

/// A camera node's pictures lost at its capture in the last 5 minutes,
/// hour, 3 hours and 6 hours, the Map's windows (#200): vcapture's
/// `capture_lost_pictures` + `capture_corrupted` (#292, vstack#93), an
/// older camera's `capture_lost` + `capture_dropped` + `capture_corrupted`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoCapture {
    pub lost_5m: u64,
    pub lost_1h: u64,
    pub lost_3h: u64,
    /// The last 6 hours (#200).
    #[serde(default)]
    pub lost_6h: u64,
    /// The time the window's reads of it covered, s (`video::read_time`:
    /// each read's covered time whole, as its loss; windows as `lost_*`):
    /// the rate a minute is their loss over this (#292). 0 with no read there
    /// or from a server before it: the whole window.
    #[serde(default)]
    pub covered_s: [u64; 4],
}

/// One video connection: a source into a sink, as the node that reports it
/// counts it. `lost_*` are pictures: a JPEG XS link's damaged ones (at
/// least one slice concealed), another link's frames lost; the slices a
/// JPEG XS link lost are `slices` (#281).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct VideoConn {
    /// camera-box's id, stable across reads.
    pub id: String,
    /// The node that reports it.
    pub node: String,
    pub source: String,
    pub sink: String,
    pub sink_input: String,
    /// `jxs`, `ndi`, `dante`.
    pub kind: String,
    /// `in` or `out` (of the node that reports it).
    pub direction: String,
    /// Its latency at the last read, ms.
    pub latency_ms: Option<f64>,
    pub lost_1h: u64,
    pub duplicated_1h: u64,
    pub skipped_1h: u64,
    pub lost_3h: u64,
    pub duplicated_3h: u64,
    pub skipped_3h: u64,
    /// The same in the last 5 minutes: what is wrong now (#122).
    pub lost_5m: u64,
    pub duplicated_5m: u64,
    pub skipped_5m: u64,
    /// The last 6 hours (#200).
    #[serde(default)]
    pub lost_6h: u64,
    #[serde(default)]
    pub duplicated_6h: u64,
    #[serde(default)]
    pub skipped_6h: u64,
    /// The last hour's latency, [`SPARK_POINTS`] buckets, ms.
    pub spark: Vec<Option<f64>>,
    /// Seconds since its node last reported it.
    pub age_s: Option<i64>,
    /// A JPEG XS link's bits per pixel in its node's newest 5 s window
    /// (#245, camera-box issue 1589); `None` on other links and older
    /// nodes.
    #[serde(default)]
    pub bpp: Option<f64>,
    /// Its frames per second in that window.
    #[serde(default)]
    pub fps: Option<f64>,
    /// camera-box's own line for that window, e.g. `4 bpp (cap 4) · 30.0
    /// fps · lost 0/5 s`.
    #[serde(default)]
    pub quality_detail: Option<String>,
    /// `ok`, `warn` or `bad`, as its node judges the window.
    #[serde(default)]
    pub quality_health: Option<String>,
    /// What its node finds wrong in the window; empty when nothing.
    #[serde(default)]
    pub quality_problems: Vec<String>,
    /// A JPEG XS link's lost slices (parts of a picture, #281) in the Map's
    /// windows: 5 minutes, 1, 3 and 6 hours.
    #[serde(default)]
    pub slices: [u64; 4],
    /// The reserve its receiver waits for a resend, ms (0: off); `None`
    /// while its node publishes none.
    #[serde(default)]
    pub resend_hold_ms: Option<u64>,
    /// What its resend did in the same windows; `None` while its node
    /// publishes no resend counts (never 0 then).
    #[serde(default)]
    pub resend: Option<[VideoResend; 4]>,
    /// The frames its node counted received in its newest read (#294):
    /// what its `frames_received` grew by since the read before (a new
    /// run or reconnect counts from zero). `None` while its node counts
    /// none, and on its first read.
    #[serde(default)]
    pub received: Option<u64>,
    /// The pictures OBS took too late and those that never arrived (#283)
    /// in the Map's windows, as `slices`; 0 while its node publishes none.
    #[serde(default)]
    pub late: [u64; 4],
    #[serde(default)]
    pub nothing: [u64; 4],
    /// Its node counts the frames it received (its newest read carried
    /// `frames_received`): with `received` still `None`, a first read with
    /// nothing to compare yet, never "counts none".
    #[serde(default)]
    pub counts_received: bool,
}

/// One loss on a video node's PC, as the node timed it: packets per
/// stage, how busy the PC was (%) and the programs behind it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct VideoLoss {
    pub t: i64,
    pub card: u64,
    pub kernel: u64,
    /// Every socket's, and of those the JPEG XS ones'.
    pub queue: u64,
    pub queue_video: u64,
    pub busy_pct: Option<f64>,
    pub top: Vec<String>,
}

/// What a JPEG XS link's resend did (#281, camera-box issue 1553): what
/// its receiver asked for a first time (packets, and whole slices whose
/// packets it cannot count), the packets that then came in time, and the
/// slices still missing at the deadline.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoResend {
    pub asked_packets: u64,
    pub asked_slices: u64,
    pub recovered: u64,
    pub too_late: u64,
}

impl std::ops::AddAssign for VideoResend {
    fn add_assign(&mut self, o: Self) {
        self.asked_packets += o.asked_packets;
        self.asked_slices += o.asked_slices;
        self.recovered += o.recovered;
        self.too_late += o.too_late;
    }
}

impl VideoConn {
    /// Where it comes from: its source, or for an input without a named
    /// source the input's name (else its kind).
    pub fn from_name(&self) -> &str {
        [&self.source, &self.sink_input, &self.kind]
            .into_iter()
            .find(|s| !s.is_empty())
            .map_or("video", String::as_str)
    }
}

/// A JPEG XS link's quality as its node judges its newest 5 s window
/// (#245, camera-box issue 1589): the one reading of `quality_health`
/// for the server's log and the Map's colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum QualityHealth {
    Ok,
    Warn,
    Bad,
}

impl QualityHealth {
    /// `ok`, `warn`, `bad`; `None` for a word it does not know.
    pub fn of(word: &str) -> Option<Self> {
        match word {
            "ok" => Some(Self::Ok),
            "warn" => Some(Self::Warn),
            "bad" => Some(Self::Bad),
            _ => None,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Warn => "warn",
            Self::Bad => "bad",
        }
    }
}

/// A video connection's stored figures over a range, at most
/// [`HISTORY_POINTS`], oldest first; a thinned point sums its frames.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct VideoHistory {
    pub conn: String,
    pub from: i64,
    pub to: i64,
    pub points: Vec<VideoPoint>,
    /// The losses on its receiver's PC in the range, oldest first (#283).
    #[serde(default)]
    pub losses: Vec<VideoLoss>,
    /// The spans in which that PC counted its losses (every counter read),
    /// `(from, to)`: a picture lost in one with no loss beside it was not
    /// lost by the PC; outside them nobody knows.
    #[serde(default)]
    pub measured: Vec<(i64, i64)>,
    /// The last read before the range: what its first one holds may be as
    /// old.
    #[serde(default)]
    pub before: Option<i64>,
    /// Whatever the range: the PC's losses and the pictures lost in the
    /// last [`LOSS_DAYS_S`], each summed by the minute, the newest [`LOSS_MOST`] of each,
    /// oldest first, so a service is read back the next day.
    #[serde(default)]
    pub recent: Vec<VideoLoss>,
    #[serde(default)]
    pub recent_points: Vec<VideoPoint>,
}

/// One stored read of a video connection: its latency then and the frames
/// lost (a JPEG XS link's damaged pictures), duplicated and skipped since
/// the read before, with its lost slices and its resend's counts (#281;
/// `None`: not published).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct VideoPoint {
    pub t: i64,
    pub latency_ms: Option<f64>,
    pub lost: u64,
    pub duplicated: u64,
    pub skipped: u64,
    #[serde(default)]
    pub slices: u64,
    #[serde(default)]
    pub resend: Option<VideoResend>,
    /// Pictures that arrived and were taken too late, and those nothing of
    /// arrived (#283); `None`: not published.
    #[serde(default)]
    pub late: Option<u64>,
    #[serde(default)]
    pub nothing: Option<u64>,
    /// A camera's capture read (#292): the time it covers, s
    /// (`video::CaptureReads::read`: since its run's last read; a new run
    /// since its start, at most since the last read, since the last read
    /// when its start does not read; a first read one read's interval);
    /// `None`: not stored (an older row, a connection).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub covered: Option<u64>,
}

/// A picture lost within this many seconds of a loss on its receiver's PC
/// was lost by it (#283): the node samples its PC every 10 s, sums its
/// pictures every 5 s, and is read every 10 s.
pub const LOSS_NEAR_S: i64 = 30;
/// How far back the list of losses goes, seconds, and its most.
pub const LOSS_DAYS_S: i64 = 48 * 3600;
pub const LOSS_MOST: usize = 500;

impl VideoLoss {
    /// Whether it can have hit the video: another program's queue alone
    /// cannot.
    pub fn hits_video(&self) -> bool {
        self.card + self.kernel + self.queue_video > 0
    }
}

/// The newest video read contract this mcontrol reads (camera-box#1540).
pub const VIDEO_SCHEMA: u32 = 1;

/// The newest dsync `/status` contract this mcontrol reads: a node on a
/// newer one is not misread, it is named as such (#124).
pub const DSYNC_SCHEMA: u32 = 1;

/// dsync's own line for the phase error, µs: at or over it, it alarms.
pub const DSYNC_PHASE_ALARM_US: f64 = 50.0;

impl DsyncNode {
    /// Its PC is off or not on the network ([`service::no_host`]), for
    /// longer than what passes by itself ([`HELD_MS`]).
    pub fn gone(&self) -> bool {
        self.error.as_deref().is_some_and(service::no_host) && self.lasting().0 == "bad"
    }

    /// Its PC runs and dsync does not ([`service::refused`], #259).
    pub fn stopped(&self) -> bool {
        self.error.as_deref().is_some_and(service::refused)
    }

    /// `ok`, `warn` or `bad`, and why, from what the node says and dsync's
    /// own alarm line; `none` for a travelling node that is away.
    pub fn health(&self) -> (&'static str, String) {
        if let Some(n) = self.schema.filter(|n| *n > DSYNC_SCHEMA) {
            return (
                "bad",
                format!(
                    "its status is schema {n}, newer than this mcontrol reads ({DSYNC_SCHEMA}): update mcontrol"
                ),
            );
        }
        if self.stopped() {
            return ("bad", "dsync does not run".to_owned());
        }
        if self.error.is_some() && self.may_be_off {
            return (
                "none",
                "not there (a travelling node, may be off)".to_owned(),
            );
        }
        if let Some(e) = &self.error {
            return ("bad", format!("no answer: {e}"));
        }
        if let Some(a) = &self.alarm {
            return ("bad", format!("clock alarm: {a}"));
        }
        let mode = self.mode.as_deref().unwrap_or("?");
        if self.ptp_phase_locked == Some(false) {
            return ("bad", format!("PTP not locked (mode {mode})"));
        }
        if let Some(e) = self.ptp_phase_error_us
            && e.abs() >= DSYNC_PHASE_ALARM_US
        {
            return ("bad", format!("phase error {e:.1} µs (dsync alarms at 50)"));
        }
        if matches!(mode, "FALLBACK" | "NTP-only") {
            return ("warn", format!("mode {mode}: not on PTP"));
        }
        match (self.ptp_phase_locked, self.ptp_phase_error_us) {
            (Some(true), Some(e)) => ("ok", format!("locked · phase error {e:.1} µs")),
            (Some(true), None) => ("ok", "locked".to_owned()),
            _ => ("warn", "its answer names no lock state".to_owned()),
        }
    }
}

/// One device's clock, as it says itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClockNode {
    pub device: String,
    /// Seconds since its last reply.
    pub age_s: i64,
    /// What its media clock runs on: `none` (nothing ready), `follower`
    /// (dsync's follower in the device), `service` (the PC's dsync
    /// service), `system` (the test system clock, no PTP).
    pub source: String,
    /// The media clock has a time.
    pub ready: bool,
    pub follower: Option<Follower>,
    pub service: Option<ServicePoll>,
    /// For how long its clock is not at its best for one cause
    /// ([`ClockNode::unwell`]), ms, as the server saw it read after read;
    /// `None` while it is.
    #[serde(default)]
    pub unwell_ms: Option<u64>,
    /// For how long its health has not been ok ([`ClockNode::ill`]) for any
    /// cause without a break, as [`DsyncNode::unwell_ms`] counts: a clock
    /// that goes from one trouble into another is still in trouble (#345).
    #[serde(default)]
    pub ill_ms: Option<u64>,
}

/// A clock locked and still settling is said once it lasts this long: after
/// a PC's start it takes a few minutes (#277).
const SETTLING_MS: u64 = 600_000;
/// The PC's dsync service unusable for a device that runs on it is said
/// once it lasts this long: one lost reply is no fault (#277).
const LOST_POLL_MS: u64 = 10_000;

/// dsync's follower inside a device.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Follower {
    pub locked: bool,
    pub settled: bool,
    pub holdover: bool,
    /// Why the clock does not use it (`stopped`, `no PTP heard`, `not
    /// locked`, `not settled`, `waits to agree`); `None` while in use.
    pub waiting: Option<String>,
    /// The grandmaster of the last Sync it heard, `aa:bb:cc:dd:ee:ff`.
    pub grandmaster: Option<String>,
    /// Its runs in holdover since the device started.
    pub holdovers: u32,
    pub freq_ppb: i32,
    /// The p90 of its error over its last windows, ns.
    pub error_p90_ns: Option<i64>,
}

/// A device's poll of the PC's dsync service.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServicePoll {
    /// The last poll: `usable`, `no reply`, `not locked`, `no date state`,
    /// `step near`, `slewing`.
    pub poll: String,
    /// ms since the service's last reply.
    pub reply_age_ms: Option<u32>,
    pub locked: bool,
    pub settled: bool,
    pub holdover: bool,
    pub holdovers: u32,
    pub freq_ppb: i32,
    pub grandmaster: Option<String>,
}

impl ClockNode {
    /// Why the clock is not at its best, `None` while it is: what
    /// [`ClockNode::unwell_ms`] counts, from the first read of one cause.
    /// The service's unusable polls are one cause, whatever each says.
    pub fn unwell(&self) -> Option<&'static str> {
        if !self.ready {
            return Some("not ready");
        }
        match (self.source.as_str(), &self.follower, &self.service) {
            ("follower", Some(f), _) if f.holdover => Some("holdover"),
            ("follower", Some(f), _) if !f.locked => Some("not locked"),
            ("follower", Some(f), _) if !f.settled => Some("not settled"),
            ("follower", Some(_), _) => None,
            ("service", _, Some(s)) if s.poll == "usable" && s.locked && !s.holdover => None,
            ("service", _, Some(_)) => Some("service"),
            _ => Some("source"),
        }
    }

    /// Its clock's word on the Map (at most 20 characters), by its cause.
    pub fn word(&self) -> &'static str {
        if self.health().0 == "ok" {
            return "dsync locked";
        }
        if !self.ready {
            return "dsync no time";
        }
        match (self.source.as_str(), &self.follower, &self.service) {
            ("follower", Some(f), _) if f.holdover => "dsync: no PTP",
            ("follower", Some(f), _) if !f.locked => "dsync not locked",
            ("follower", Some(_), _) => "dsync not settled",
            ("service", _, Some(s)) if s.poll == "no reply" => "dsync not answering",
            ("service", _, Some(s)) if !s.locked || s.poll == "not locked" => "dsync not locked",
            ("service", _, Some(_)) => "dsync not ready",
            ("system", ..) => "dsync: no PTP",
            _ => "dsync no time",
        }
    }

    /// Whether the device's clock is good (`ok`), limps (`warn`) or has no
    /// usable time (`bad`), and why, in words. A plain reading of what the
    /// device says; what passes by itself ([`SETTLING_MS`],
    /// [`LOST_POLL_MS`]) is no fault until it lasts. The words carry no
    /// number: each change of them is a line of the server's log.
    pub fn health(&self) -> (&'static str, String) {
        if !self.ready {
            return ("bad", "its media clock has no time yet".to_owned());
        }
        let lasts = |ms: u64| self.unwell_ms.is_some_and(|u| u >= ms);
        match self.source.as_str() {
            "follower" => match &self.follower {
                Some(f) if f.holdover => (
                    "warn",
                    "in holdover: no PTP heard, running on its own".to_owned(),
                ),
                Some(f) if !f.locked => ("bad", "follower not locked".to_owned()),
                Some(f) if !f.settled && lasts(SETTLING_MS) => {
                    ("warn", "locked, not settled for ten minutes".to_owned())
                }
                // Its last error still pulled in (minutes after a PC's
                // start): it plays as it should.
                Some(f) if !f.settled => ("ok", "locked, settling".to_owned()),
                Some(_) => ("ok", "locked".to_owned()),
                None => ("bad", "on its follower, which gives no figures".to_owned()),
            },
            "service" => match &self.service {
                Some(s) if s.poll == "usable" && s.locked && !s.holdover => {
                    ("ok", "locked through the PC's dsync service".to_owned())
                }
                // dstack calls every unusable poll a holdover.
                Some(s) if s.holdover && !lasts(LOST_POLL_MS) => (
                    "ok",
                    "on the PC's dsync service, its last poll not usable".to_owned(),
                ),
                Some(s) if s.holdover && s.poll == "no reply" => {
                    ("bad", "the PC's dsync service does not answer".to_owned())
                }
                Some(s) if s.holdover => ("warn", format!("dsync service: {}", s.poll)),
                Some(s) if s.poll == "usable" => {
                    ("bad", "the dsync service is not locked".to_owned())
                }
                Some(s) => ("bad", format!("dsync service: {}", s.poll)),
                None => ("bad", "on the dsync service, not polled yet".to_owned()),
            },
            "system" => ("warn", "test system clock: no PTP".to_owned()),
            _ => ("bad", "no clock source".to_owned()),
        }
    }
}

/// `GET /api/links`: the last hour of every recorded connection (one source
/// device into one receiver, dcontroller #122) and of every bridge device,
/// for the map.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Links {
    /// Unix seconds the summary ends at.
    pub now: i64,
    pub links: Vec<LinkSummary>,
    pub bridges: Vec<BridgeSummary>,
    /// The resend links (#219): each line with its link on, or with counts
    /// in the last 6 hours.
    #[serde(default)]
    pub resend: Vec<resend::ResendLine>,
    /// Every receiver that answers the resend state now: the lines into
    /// it can be switched (an `automatic` one's: those it lists).
    #[serde(default)]
    pub resend_devices: Vec<resend::ResendDevice>,
}

/// One connection's latency: a receiver's flows from one source device.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkSummary {
    /// The source device (`?` when the flow names none) and the receiver.
    pub from: String,
    pub to: String,
    /// Its late packets are accepted (#351): the box's config names its
    /// sender (`late_accepted`). They are counted, never a trouble.
    #[serde(default)]
    pub late_accepted: bool,
    /// Flows recorded in the last hour.
    pub flows: u16,
    /// The largest per-second peak in the last hour, µs, and the latency of
    /// the flow it came from (the flow closest to its latency).
    pub peak_us: u32,
    pub latency_us: u32,
    /// The mean of the per-second peaks over the hour, µs (the largest
    /// among the flows).
    pub typical_us: u32,
    /// Late packets in the last hour.
    pub late_1h: u64,
    /// Seconds of the last hour with a late packet, as the Overview's
    /// receivers count them (#130).
    #[serde(default)]
    pub late_s_1h: u64,
    /// The same seconds in the Map's other windows (#200): 5 minutes,
    /// 3 hours and 6 hours.
    #[serde(default)]
    pub late_s_5m: u64,
    #[serde(default)]
    pub late_s_3h: u64,
    #[serde(default)]
    pub late_s_6h: u64,
    /// Late packets in the last 5 minutes, and those minutes' peak closest
    /// to its latency with that latency (0: nothing came): what is wrong
    /// now, not what was wrong within the hour (#122).
    #[serde(default)]
    pub late_5m: u64,
    pub peak_5m_us: u32,
    pub latency_5m_us: u32,
    /// The last 3 hours as the hour's figures say it (#142): late packets,
    /// and the peak closest to its flow's latency with that latency. The
    /// Map colours a connection by the window shown.
    pub late_3h: u64,
    #[serde(default)]
    pub peak_3h_us: u32,
    #[serde(default)]
    pub latency_3h_us: u32,
    /// The last 6 hours the same way (#200: the Map's longest window).
    #[serde(default)]
    pub late_6h: u64,
    #[serde(default)]
    pub peak_6h_us: u32,
    #[serde(default)]
    pub latency_6h_us: u32,
    /// The last hour as [`ReceiverSummary::spark`], of this connection.
    pub spark: Vec<Option<u32>>,
    /// Seconds since the last sample.
    pub age_s: Option<i64>,
}

/// A page or thing opened in the app (#142): the view (`map`, `routing`
/// …) and what in it (a connection, a device, empty for the page).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UseEvent {
    pub view: String,
    #[serde(default)]
    pub target: String,
    /// Sent by an automated browser (`navigator.webdriver`: a Playwright
    /// run, a post-deploy check): not recorded (#223).
    #[serde(default)]
    pub automated: bool,
}

/// How often each view and thing was opened over the last [`Usage::days`],
/// and each control used (#200): per control and value, and per control
/// (#223, airuleset#1450: its uses, the days it was used on, its first and
/// last use). mcontrol has no live window, so there is no use in one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub days: u32,
    pub rows: Vec<UseCount>,
    #[serde(default)]
    pub controls: Vec<ControlCount>,
    #[serde(default)]
    pub per_control: Vec<ControlTotal>,
}

/// One use of a control (#200): the view it was on, the control (its
/// `data-testid`), the value chosen where it is a choice (`1 h`), and
/// the kind (`click`, `change`, `zoom`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlEvent {
    pub view: String,
    pub control: String,
    #[serde(default)]
    pub value: String,
    pub kind: String,
}

/// A batch of control uses, as the page sends them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlEvents {
    pub events: Vec<ControlEvent>,
    /// Sent by an automated browser (`navigator.webdriver`): not recorded
    /// (#223).
    #[serde(default)]
    pub automated: bool,
}

/// How often a control (and value) was used over the last [`Usage::days`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlCount {
    pub control: String,
    pub value: String,
    pub count: u64,
    /// Distinct days it was used on.
    pub days: u32,
    /// Unix seconds of the first and the last time (in [`Usage::days`]).
    #[serde(default)]
    pub first: i64,
    pub last: i64,
}

/// How often a control was used, all its values together (#223).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlTotal {
    pub control: String,
    pub count: u64,
    /// Distinct days it was used on.
    pub days: u32,
    /// Unix seconds of the first and the last time.
    pub first: i64,
    pub last: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UseCount {
    pub view: String,
    pub target: String,
    pub count: u64,
    /// Unix seconds of the last time.
    pub last: i64,
}

/// One bridge device now: its newest figures and its underruns in the last
/// hour, each way.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BridgeSummary {
    pub device: String,
    pub last: BridgePoint,
    pub to_asio_underruns_1h: u64,
    pub from_asio_underruns_1h: u64,
    /// The same in the last 5 minutes (#122).
    #[serde(default)]
    pub to_asio_underruns_5m: u64,
    #[serde(default)]
    pub from_asio_underruns_5m: u64,
    /// The same over the last 3 and 6 hours: the Map's windows (#200).
    #[serde(default)]
    pub to_asio_underruns_3h: u64,
    #[serde(default)]
    pub from_asio_underruns_3h: u64,
    #[serde(default)]
    pub to_asio_underruns_6h: u64,
    #[serde(default)]
    pub from_asio_underruns_6h: u64,
}

/// The most buckets a history answer has.
pub const HISTORY_POINTS: i64 = 1500;

/// One RX flow's history: its description and a value per bucket of
/// [`History::t`] (`None`: nothing recorded then). A slot whose flow changed
/// inside the range comes as one entry per flow, each with its own samples.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowHistory {
    pub slot: u16,
    pub latency_us: u32,
    pub rate: u32,
    pub channels: Vec<String>,
    pub sources: Vec<String>,
    /// The largest per-second peak lateness in each bucket, µs.
    pub max_us: Vec<Option<u32>>,
    /// The mean of the per-second peaks in each bucket, µs.
    pub mean_us: Vec<Option<u32>>,
    /// Late packets in each bucket.
    pub late: Vec<u64>,
    /// Over the whole range: the largest peak, the mean, the late packets,
    /// and how many stored values (of `tier_s` each) passed the latency.
    pub peak_us: u32,
    pub avg_us: u32,
    pub late_total: u64,
    pub over: u64,
    /// The stored values' distribution over [`latency_bins`]'s edges.
    pub histogram: Vec<u64>,
}

/// The histogram's upper edges for a flow of latency `latency_us`, µs:
/// eight up to the latency, then 1.5× and 2×; one more bin holds the rest.
pub fn latency_bins(latency_us: u32) -> Vec<u32> {
    let l = latency_us.max(8);
    let mut edges: Vec<u32> = (1..=8).map(|k| l * k / 8).collect();
    edges.push(l + l / 2);
    edges.push(l * 2);
    edges
}

/// The bin of `value_us` among `edges` (`edges.len()` for over the last);
/// a value on an edge belongs below it.
pub fn latency_bin(edges: &[u32], value_us: u32) -> usize {
    edges.partition_point(|&e| e < value_us)
}

impl RxChannel {
    /// `true` when the subscription receives audio.
    pub fn receiving(&self) -> bool {
        self.state.as_deref() == Some("connected")
    }
}

/// `GET /api/mdns`: who sends how much mDNS on the Dante leg, as dstack's
/// meter counts it on the server's own Dante address (dstack #289): one
/// closed minute at a time.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Mdns {
    /// The meter runs (discovery has our Dante address and the meter
    /// opened there).
    pub running: bool,
    /// Why it does not run, when it does not.
    pub error: Option<String>,
    /// A source over this many datagrams a second (averaged over the
    /// minute) is an alarm.
    pub cap_per_s: u64,
    /// The last closed minute; `None` before the first.
    pub minute: Option<MdnsMinute>,
    /// The lowest dstack version allowed on the network (dstack #321).
    pub floor: String,
    /// The dstack peers below the floor the meter heard within the last
    /// hour (dstack #321): an alarm while any is listed.
    #[serde(default)]
    pub below_floor: Vec<BelowFloor>,
}

/// A dstack binary below the network floor (dstack #321).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BelowFloor {
    /// `peer` (a dstack device on the network) or `client` (a local client
    /// of a device, e.g. dtray).
    pub kind: String,
    /// Its Dante name.
    pub name: String,
    /// The address its answer came from (a peer's).
    pub address: Option<String>,
    /// Its dstack version.
    pub version: String,
}

/// A host that refreshes Dante records every ~96 s (dstack #319): a
/// program there browses Dante, and every Dante host answers it at once.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MdnsBrowser {
    /// Its IPv4 address.
    pub source: String,
    /// The listed Dante devices at that address, as for a sender.
    pub devices: Vec<String>,
    /// Its refresh cycle as measured, seconds (one decimal).
    pub period_s: f64,
}

/// One closed minute of the mDNS meter.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MdnsMinute {
    /// When the server read it (unix seconds).
    pub at: u64,
    /// Every datagram to the group that minute, a second.
    pub per_s: f64,
    /// The loudest sources (at most 5), loudest first.
    pub top: Vec<MdnsSender>,
    /// Every source over the cap, loudest first: the alarm.
    pub over_cap: Vec<MdnsSender>,
    /// The hosts refreshing Dante records on the 96 s cycle, by address:
    /// an alarm while any is listed.
    #[serde(default)]
    pub browsers: Vec<MdnsBrowser>,
}

/// One source of mDNS datagrams.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MdnsSender {
    /// Its IPv4 address.
    pub source: String,
    /// The listed Dante devices at that address (the sender may be another
    /// program on the same PC), sorted; `this server` for our own address.
    pub devices: Vec<String>,
    pub per_s: f64,
}

/// `GET /api/far`: the far senders' bridges mcontrol hosts (#190). A far
/// sender (a PC on Wi-Fi, dsend `--bridge`) sends its audio over routed IP
/// to a bridge on this box, which plays it into a Dante TX device of its
/// own (dstack's `dstack-far`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Far {
    /// One per configured far sender, in the config's order.
    pub bridges: Vec<FarBridge>,
}

/// One far sender's bridge.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FarBridge {
    /// The far sender's name (the config's `sender`).
    pub sender: String,
    /// The bridge's Dante device name, `<sender>-bridge`.
    pub device: String,
    /// The far sender's address: the bridge takes only its datagrams.
    pub sender_ip: String,
    /// Where the bridge listens for the stream (`dsend --bridge <this>`).
    pub stream: String,
    /// Its process writes its status (within the last 5 s).
    pub running: bool,
    /// Why it ended by itself, when it did.
    pub ended: Option<String>,
    /// A stream plays (the sender sends).
    pub playing: bool,
    /// The far buffer and its fill now, ms.
    pub buffer_ms: f64,
    pub fill_ms: f64,
    /// The release line's rate move against the sender's clock, ppm.
    pub ppm: f64,
    /// The counts of the last minute, and since the bridge started.
    pub minute: FarCounts,
    pub total: FarCounts,
    /// `ok`, `warn`, `bad`, or `idle` (running, no stream).
    pub state: String,
    /// What is wrong, in a few words; empty when nothing is.
    pub note: String,
}

/// A bridge's counts (dstack-far's far buffer and player).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FarCounts {
    /// Packets that came.
    pub received: u64,
    /// Packets missing at first.
    pub lost: u64,
    /// Missing packets a resend brought in time.
    pub recovered: u64,
    /// Packets that came after their release.
    pub too_late: u64,
    /// Packets never heard: played as silence.
    pub concealed: u64,
    /// The Dante player's FIFO ran dry.
    pub underruns: u64,
    /// Times the far buffer waited and grew (a stall, or a resend after
    /// its release; dstack-far v0.6.286, #249): a gap each, nothing lost.
    #[serde(default)]
    pub holds: u64,
}

/// `POST /api/far`: start, stop or restart a far sender's bridge (#190).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FarAction {
    pub sender: String,
    /// `start`, `stop` or `restart`.
    pub action: String,
}

/// `POST /api/far`'s answer: always 200, `ok: false` with the reason for a
/// refusal (the page shows it; no error status the browser would log).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FarReply {
    pub ok: bool,
    pub message: String,
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_change_logged_before_the_new_name_is_read_as_the_same() {
        let by = |user: &str| ChangeEntry {
            user: user.into(),
            ..ChangeEntry::default()
        };
        for user in ["outside mcontrol", "outside dcontroller"] {
            let e = by(user);
            assert!(e.outside() && e.by() == "outside mcontrol", "{user}");
        }
        let e = by("lan:10.0.0.7");
        assert!(!e.outside() && e.by() == "lan:10.0.0.7");
    }

    #[test]
    fn a_dsync_nodes_health_follows_its_alarm_lock_and_phase_error() {
        let node = |locked: Option<bool>, err: Option<f64>, mode: &str| DsyncNode {
            node: "pc:8898".into(),
            ptp_phase_locked: locked,
            ptp_phase_error_us: err,
            mode: Some(mode.into()),
            ..DsyncNode::default()
        };
        assert_eq!(
            node(Some(true), Some(3.25), "LOCK").health(),
            ("ok", "locked · phase error 3.2 µs".to_owned())
        );
        assert_eq!(node(Some(false), Some(3.0), "ACQ").health().0, "bad");
        // dsync's own alarm line, either sign.
        assert_eq!(node(Some(true), Some(-50.0), "LOCK").health().0, "bad");
        assert_eq!(node(Some(true), Some(49.9), "LOCK").health().0, "ok");
        assert_eq!(node(Some(true), Some(1.0), "FALLBACK").health().0, "warn");
        assert_eq!(node(None, None, "LOCK").health().0, "warn");
        let mut alarmed = node(Some(true), Some(1.0), "LOCK");
        alarmed.alarm = Some("no PTP for 10 s".into());
        assert_eq!(
            alarmed.health(),
            ("bad", "clock alarm: no PTP for 10 s".to_owned())
        );
        // Not reachable beats everything.
        alarmed.error = Some("connection refused".into());
        assert_eq!(
            alarmed.health(),
            ("bad", "no answer: connection refused".to_owned())
        );
    }

    /// A clock node as the server gives it.
    fn clock_json(v: serde_json::Value) -> ClockNode {
        let mut whole = serde_json::to_value(ClockNode::default()).unwrap();
        let o = whole.as_object_mut().unwrap();
        o.insert("ready".into(), true.into());
        for (k, x) in v.as_object().unwrap() {
            o.insert(k.clone(), x.clone());
        }
        serde_json::from_value(whole).unwrap()
    }

    #[test]
    fn a_clock_fault_is_said_once_it_lasts_and_by_its_own_cause() {
        // On the PC's dsync service dstack calls any unusable poll a
        // holdover, one lost reply too (#277 review).
        let service = |poll: &str, unwell_ms: u64| {
            clock_json(serde_json::json!({
                "source": "service", "unwell_ms": unwell_ms,
                "service": {"poll": poll, "reply_age_ms": 1500, "locked": true,
                    "settled": true, "holdover": true, "holdovers": 1, "freq_ppb": 0,
                    "grandmaster": null},
            }))
            .health()
        };
        assert_eq!(service("no reply", 2_000).0, "ok");
        assert_eq!(
            service("no reply", 15_000),
            ("bad", "the PC's dsync service does not answer".to_owned())
        );
        assert_eq!(
            service("not locked", 15_000),
            ("warn", "dsync service: not locked".to_owned())
        );
        // Locked and never settling is a fault after ten minutes.
        let settling = |unwell_ms: u64| {
            clock_json(serde_json::json!({
                "source": "follower", "unwell_ms": unwell_ms,
                "follower": {"locked": true, "settled": false, "holdover": false,
                    "waiting": null, "grandmaster": null, "holdovers": 0, "freq_ppb": 0,
                    "error_p90_ns": 90_000},
            }))
            .health()
            .0
        };
        assert_eq!(settling(60_000), "ok");
        assert_eq!(settling(700_000), "warn");
    }

    #[test]
    fn a_clock_nodes_health_reads_what_the_device_says() {
        let follower = |locked, settled, holdover| ClockNode {
            ready: true,
            source: "follower".into(),
            follower: Some(Follower {
                locked,
                settled,
                holdover,
                ..Follower::default()
            }),
            ..ClockNode::default()
        };
        assert_eq!(
            follower(true, true, false).health(),
            ("ok", "locked".to_owned())
        );
        // Locked, still pulling in after a PC's start: it plays as it
        // should (#277).
        assert_eq!(
            follower(true, false, false).health(),
            ("ok", "locked, settling".to_owned())
        );
        assert_eq!(
            follower(false, false, false).health(),
            ("bad", "follower not locked".to_owned())
        );
        assert_eq!(follower(true, true, true).health().0, "warn");
        let service = |poll: &str, locked| ClockNode {
            ready: true,
            source: "service".into(),
            service: Some(ServicePoll {
                poll: poll.into(),
                locked,
                ..ServicePoll::default()
            }),
            ..ClockNode::default()
        };
        assert_eq!(service("usable", true).health().0, "ok");
        assert_eq!(service("usable", false).health().0, "bad");
        assert_eq!(
            service("no reply", false).health(),
            ("bad", "dsync service: no reply".to_owned())
        );
        // No time at all beats everything else.
        let mut cold = follower(true, true, false);
        cold.ready = false;
        assert_eq!(cold.health().0, "bad");
        let system = ClockNode {
            ready: true,
            source: "system".into(),
            ..ClockNode::default()
        };
        assert_eq!(system.health().0, "warn");
        assert_eq!(
            ClockNode {
                ready: true,
                ..ClockNode::default()
            }
            .health()
            .0,
            "bad"
        );
    }

    use super::*;

    #[test]
    fn bridge_path_totals_add_their_parts() {
        let p = BridgePoint {
            latency_us: 1000,
            to_asio_target_us: 1000,
            to_asio_converter_delay_us: 167,
            from_asio_target_us: 1667,
            from_asio_converter_delay_us: 167,
            ..BridgePoint::default()
        };
        assert_eq!(p.dante_to_asio_us(), 2167);
        assert_eq!(p.asio_to_dante_us(), 1834);
    }

    #[test]
    fn a_meter_report_from_an_older_server_has_no_note() {
        let r: MeterReport = serde_json::from_str(
            r#"{"device":"dsg","age_ms":null,"frames":0,"tx":[],"rx":[],"error":null}"#,
        )
        .unwrap();
        assert_eq!(r.note, None);
        let r = MeterReport {
            note: Some("meter starting".into()),
            ..MeterReport::default()
        };
        let text = serde_json::to_string(&r).unwrap();
        assert!(text.contains(r#""note":"meter starting""#), "{text}");
        assert_eq!(serde_json::from_str::<MeterReport>(&text).unwrap(), r);
    }

    #[test]
    fn devices_from_an_older_server_have_no_same_names() {
        let d: Devices =
            serde_json::from_str(r#"{"enabled":true,"interface":null,"error":null,"devices":[]}"#)
                .unwrap();
        assert!(d.same_names.is_empty());
    }

    #[test]
    fn devices_round_trip_through_json() {
        let d = Devices {
            enabled: true,
            interface: Some("eth1".into()),
            error: None,
            started_at: 1_700_000_000,
            absent: vec![Absent {
                device: Device {
                    name: "obs-pc".into(),
                    ..Device::default()
                },
                last_seen: 1_700_000_050,
                ago_s: 60,
                elsewhere: None,
            }],
            same_names: vec![SameName {
                name: "strih-obs".into(),
                devices: vec![SameNameDevice {
                    instance: "strih-obs (2)".into(),
                    addresses: vec!["10.0.0.7".into()],
                    arc: Some("10.0.0.7:4440".into()),
                    device_id: Some("001dc10000000007".into()),
                    first_seen: 1_700_000_000,
                    last_seen: 1_700_000_030,
                }],
            }],
            renamed: vec![Renamed {
                old: "nb-bridge".into(),
                new: "nb-studio".into(),
                receivers: vec![Carried {
                    rx_device: "stage-box".into(),
                    rx_channel: 1,
                    rx_label: "In 1".into(),
                    channel: "L".into(),
                    state: Some("pending".into()),
                }],
            }],
            devices: vec![Device {
                name: "stage-box".into(),
                seen_at: 1_700_000_100,
                address: "10.0.0.5:4440".into(),
                manufacturer: Some("Yamaha".into()),
                model: Some("Rio".into()),
                channels: Some(Channels {
                    tx: vec![TxChannel {
                        channel: 1,
                        label: "Vox".into(),
                    }],
                    rx: vec![RxChannel {
                        channel: 1,
                        label: "In 1".into(),
                        source: Some(Source {
                            channel: "Vox".into(),
                            device: "desk".into(),
                        }),
                        status: Some("Subscribed (unicast)".into()),
                        state: Some("connected".into()),
                    }],
                }),
                settings: Some(Settings {
                    sample_rate: Some(48000),
                    latency_active_us: Some(1000),
                    ..Settings::default()
                }),
                info: Some(Info {
                    firmware_version: Some("4.2.5.1".into()),
                    encoding_bits: Some(24),
                    ..Info::default()
                }),
                clock: Some(Clock {
                    leader: true,
                    ports: vec!["leader".into()],
                    ..Clock::default()
                }),
                clock_error: None,
                network: Some(vec![NetPort {
                    link_mbit: 1000,
                    ip: "10.0.0.5".into(),
                    ..NetPort::default()
                }]),
                network_error: None,
                port_mode: Some(netcfg::PortModes::new(
                    netcfg::PortMode::Redundant,
                    netcfg::PortMode::Switched,
                )),
                leg_filter: Some("open".into()),
                resend_missing: Some("silent".into()),
                mdns_via: Some("process".into()),
                dstack: Some("0.6.298".into()),
                dstack_pin: Some("0.6.298".into()),
                read_at: Some(1),
                error: None,
                carriage: vec![Carriage {
                    rx_channel: 1,
                    rx_label: "In 1".into(),
                    source: Source {
                        channel: "Vox".into(),
                        device: "desk".into(),
                    },
                    tx_channel: Some(1),
                    flow: Some("slot 1 unicast 1 -> 10.0.0.5:4321".into()),
                    state: "carried".into(),
                    flagged: false,
                    note: None,
                }],
            }],
        };
        let text = serde_json::to_string(&d).unwrap();
        assert_eq!(serde_json::from_str::<Devices>(&text).unwrap(), d);
        assert!(d.devices[0].channels.as_ref().unwrap().rx[0].receiving());
    }

    #[test]
    fn a_device_from_before_the_flow_check_reads_with_no_checks() {
        let d: Device = serde_json::from_str(r#"{"name":"amp","address":"10.0.0.5:4440","manufacturer":null,"model":null,"channels":null,"settings":null,"info":null,"clock":null,"clock_error":null,"network":null,"network_error":null,"read_at":null,"error":null}"#).unwrap();
        assert!(d.carriage.is_empty());
        // Nor a port mode (#268).
        assert_eq!(d.port_mode, None);
    }

    #[test]
    fn a_setting_change_reads_as_the_page_sends_it() {
        let c: SettingChange =
            serde_json::from_str(r#"{"device":"desk","setting":{"latency_us":500}}"#).unwrap();
        assert_eq!(c.setting, Setting::LatencyUs(500));
        assert_eq!(c.setting.what(), "latency");
        assert_eq!(Setting::SampleRateHz(48000).what(), "sample_rate");
        assert_eq!(Setting::EncodingBits(24).what(), "encoding");
        let back = serde_json::to_string(&c).unwrap();
        assert_eq!(serde_json::from_str::<SettingChange>(&back).unwrap(), c);
    }

    #[test]
    fn latency_bins_split_at_eighths_then_past_the_latency() {
        let e = latency_bins(1000);
        assert_eq!(e, vec![125, 250, 375, 500, 625, 750, 875, 1000, 1500, 2000]);
        assert_eq!(latency_bin(&e, 0), 0);
        assert_eq!(latency_bin(&e, 125), 0);
        assert_eq!(latency_bin(&e, 126), 1);
        assert_eq!(latency_bin(&e, 1000), 7);
        assert_eq!(latency_bin(&e, 1001), 8);
        assert_eq!(latency_bin(&e, 5000), 10);
        assert_eq!(latency_bins(0).len(), 10);
    }

    #[test]
    fn only_the_connected_state_counts_as_receiving() {
        let mut rx = RxChannel::default();
        assert!(!rx.receiving());
        rx.state = Some("pending".into());
        assert!(!rx.receiving());
        rx.state = Some("connected".into());
        assert!(rx.receiving());
    }
}
