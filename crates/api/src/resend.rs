//! Resend links (dcontroller #219, dstack #524): a dstack receiver asks
//! its source device again for the packets the network lost, per link
//! (receiver ← source device). The server reads every answering
//! receiver's state over the info port (dstack's `resend_state`, `d5 b7`)
//! and keeps what each read added; the Map shows it on the line and in
//! its chart, and its panel switches a link (`resend_switch`, `d5 b9`).

use serde::{Deserialize, Serialize};

/// The Map's windows, in the order of [`ResendLine::recovered`]: 5 min,
/// 1 h, 3 h, 6 h, seconds (the web's `map::Span::ALL`).
pub const WINDOWS: [i64; 4] = [300, 3600, 3 * 3600, 6 * 3600];

/// A receiver that answers the resend state: what it can do.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ResendDevice {
    pub device: String,
    /// `asks` (a `normal` device whose resend endpoint asks: a switch takes
    /// effect), `low_latency` (it never asks: a switch is refused) or
    /// `no_endpoint` (no endpoint asks: a switch is refused).
    pub ability: String,
    /// It serves resends of its own flows to dstack receivers.
    pub serves: bool,
    /// Its links on.
    pub links_on: u16,
    /// Every dstack source is linked by itself and only the links switched
    /// off are kept (dstack v0.6.313, #164); false for an older one, whose
    /// links are switched on one by one.
    pub automatic: bool,
}

/// One line receiver ← source device: its link on now, a slot the
/// receiver lists for it (a slot keeps its counts since the device's
/// start, even with the link off), or counts stored in the last 6 hours.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ResendLine {
    /// The source device and the receiver, as the Map's line names them.
    pub from: String,
    pub to: String,
    /// The link is on (the receiver's last read).
    pub on: bool,
    /// What the link does now (dstack#524's slot states): `off`,
    /// `granted` (on and working), `asking` (on, not working yet),
    /// `silent` (on, not working), `multicast`, `no_dstack`, `no_flow`,
    /// `too_wide` (on, not supported), `no_slot` (on, no flow from the
    /// source now); empty when the receiver does not answer now, and when
    /// an `automatic` one does not list the source (Dante hardware, no flow
    /// from it now, or a `low_latency` receiver).
    pub state: String,
    /// The receiver's links are automatic ([`ResendDevice::automatic`]).
    pub automatic: bool,
    /// Packets lost on the wire, asked again and played in time, per
    /// window ([`WINDOWS`]).
    pub recovered: [u64; 4],
    /// Packets lost and not recovered in time (gaps the audio had), per
    /// window: the receiver's own count of packets given up (dstack
    /// v0.6.278, [`ResendLine::exact`]), else about `lost - recovered`, a
    /// hole counted once it is open at two reads in a row (the counts are
    /// per slot, not per hole).
    pub missing: [u64; 4],
    /// Packets lost on the wire at first whose late original still came in
    /// time (`lost - recovered - given_up`), per window; 0 from a receiver
    /// older than dstack v0.6.278.
    pub filled_late: [u64; 4],
    /// The receiver's last read gives still missing exactly (its state
    /// body is version 2, dstack v0.6.278).
    pub exact: bool,
}

/// The resend counts of one source device into a receiver over a range,
/// per bucket of the receiver's history (`History::t`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ResendSeries {
    pub source: String,
    pub recovered: Vec<u64>,
    pub missing: Vec<u64>,
    /// What the late originals filled, per bucket, signed (a hole lost in
    /// one bucket and given up in the next counts +1 then -1): a sum over
    /// buckets, clamped at 0, is the range's figure.
    pub filled_late: Vec<i64>,
}

/// `POST /api/resend`: switch one link on or off, confirmed by the user.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResendSwitch {
    pub receiver: String,
    pub source: String,
    pub on: bool,
}

/// The answer to a switch: the link's state read back after it (`value`:
/// on), or the refusal's words (`ok: false`, a `200`, so the browser logs
/// nothing).
pub type ResendReply = crate::SceneReply<bool>;
