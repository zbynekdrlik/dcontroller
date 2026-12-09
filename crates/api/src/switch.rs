//! The switch ports (#215): every MikroTik switch on the box's LAN, found
//! by MNDP and read over SNMP v2c, its ports' speed, load, FCS errors and
//! drops, and the devices behind each port named by their MAC. The history
//! follows a port and a device: a device is a MAC, wherever it is plugged.

use serde::{Deserialize, Serialize};

/// `GET /api/switches?secs=`: the switches now, each port's figures over
/// the last `secs`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Switches {
    /// False when the box's config has no `[switches]`: nothing is read.
    pub enabled: bool,
    /// The range the figures cover, seconds back from now.
    pub secs: i64,
    /// Why the switches are not found (MNDP), when they are not.
    pub error: Option<String>,
    /// By identity, case aside.
    pub switches: Vec<Switch>,
}

/// A switch's states.
pub const OK: &str = "ok";
pub const NO_ANSWER: &str = "no answer";
pub const NOT_ASKED: &str = "not asked yet";

/// One switch, as MNDP names it and as its last SNMP read gave it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Switch {
    /// Its identity: the key, never its address.
    pub identity: String,
    pub board: String,
    pub version: String,
    /// Its IPv4, as it last announced it.
    pub address: String,
    pub mac: String,
    /// `ok`, `no answer`, `not asked yet`.
    pub state: String,
    /// Why the last read failed.
    pub error: Option<String>,
    /// Whether it ever answered since this server started: one that never
    /// did has SNMP off (or another community) and is no trouble.
    pub answered: bool,
    /// Seconds since its last answer; `None`: never.
    pub age_s: Option<i64>,
    /// Its physical ports (ethernet), in its own order.
    pub ports: Vec<Port>,
}

/// One port: now, and over the range asked for.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Port {
    pub name: String,
    /// The comment the switch carries for it (`ifAlias`).
    pub alias: String,
    pub up: bool,
    /// Its link speed, Mbit/s (0: no link).
    pub speed_mbit: u32,
    /// Bits per second over the last read (10 s); `None` until two reads.
    pub in_bps: Option<u64>,
    pub out_bps: Option<u64>,
    /// Over the range: the busier way's mean and its busiest 10 s.
    pub typical_bps: Option<u64>,
    pub peak_bps: Option<u64>,
    /// Over the range: FCS errors, frames dropped on the way out, receive
    /// errors (FCS among them).
    pub fcs: u64,
    pub drops: u64,
    pub errors: u64,
    /// Another switch behind it.
    pub uplink: bool,
    /// The switch it leads to, when it is known.
    pub uplink_to: Option<String>,
    /// MACs the switch learned on it.
    pub mac_count: u32,
    /// The devices plugged into it (or behind a switch nobody reads).
    pub macs: Vec<PortMac>,
}

/// A device on a port, named from what the box knows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PortMac {
    pub mac: String,
    /// The name shown: its PC or switch name, its Dante devices, its
    /// address, its maker.
    pub name: String,
    /// The Dante devices that report this MAC (one PC can carry several).
    pub dante: Vec<String>,
    pub ip: Option<String>,
    /// The maker from the IEEE register.
    pub vendor: Option<String>,
}

/// `GET /api/switches/port?switch=&port=&from=&to=`: one port's history.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PortHistory {
    pub switch: String,
    pub port: String,
    pub from: i64,
    pub to: i64,
    /// The bucket, seconds.
    pub step_s: i64,
    /// The buckets' starts, unix seconds; the values below line up.
    pub t: Vec<i64>,
    /// The busiest 10 s of each bucket, bits per second; `None`: no read.
    pub in_bps: Vec<Option<u64>>,
    pub out_bps: Vec<Option<u64>>,
    /// The link speed then, Mbit/s.
    pub speed_mbit: Vec<Option<u32>>,
    pub fcs: Vec<u64>,
    pub drops: Vec<u64>,
    pub errors: Vec<u64>,
    /// The busier way's busiest 10 s over the range, and over 7 days.
    pub peak_bps: Option<u64>,
    pub peak_7d_bps: Option<u64>,
}

/// `GET /api/switches/devices?secs=`: every device (a MAC) plugged in
/// within the range, with where it was plugged over the year.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetDevices {
    pub secs: i64,
    pub devices: Vec<NetDevice>,
}

/// One device, by its MAC.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetDevice {
    pub mac: String,
    pub name: String,
    pub dante: Vec<String>,
    pub ip: Option<String>,
    pub vendor: Option<String>,
    /// Where it is plugged now; `None`: not seen in the last reads.
    pub now: Option<Plug>,
    /// The busier way's busiest 10 s of the ports it was on, over the
    /// range, and that port's speed then.
    pub peak_bps: Option<u64>,
    pub peak_speed_mbit: Option<u32>,
    /// FCS errors and drops on its ports while it was there, in the range.
    pub fcs: u64,
    pub drops: u64,
    /// Where it was plugged, the newest first (a year at most).
    pub stints: Vec<Stint>,
}

/// A switch port.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Plug {
    pub switch: String,
    pub port: String,
    pub speed_mbit: u32,
}

/// One stretch of time a device was on one port.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Stint {
    pub switch: String,
    pub port: String,
    /// Unix seconds: first and last seen there.
    pub from: i64,
    pub last: i64,
    /// Still there.
    pub now: bool,
    pub speed_mbit: Option<u32>,
    /// The port's busier way's busiest 10 s while it was there.
    pub peak_bps: Option<u64>,
    pub fcs: u64,
}
