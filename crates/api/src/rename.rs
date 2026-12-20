//! A device rename that carries along everything that names the device
//! (#164): the receivers subscribed to it, its place on the Map, the saved
//! scenes that name it and the history kept under its name. A TX channel
//! rename carries its receivers and scene rows the same way.

use serde::{Deserialize, Serialize};

use crate::{ApplyRow, SceneReply};

/// The answer of a carried rename's plan and run: a refusal is a `200`
/// with `ok: false` and the reason, as a scene's (the browser logs nothing).
pub type RenameReply<T> = SceneReply<T>;

/// `POST /api/rename/device/plan`: what renaming `device` to `name` would
/// change, read live.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceRename {
    pub device: String,
    pub name: String,
}

/// One receiver channel subscribed to the device: re-subscribed to the same
/// TX channel at the new name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Carried {
    pub rx_device: String,
    /// From 1.
    pub rx_channel: u16,
    pub rx_label: String,
    /// The TX channel's label (it stays).
    pub channel: String,
    /// Its state when planned (`connected`, `pending`, ...): a connected
    /// one must be connected again after the rename.
    pub state: Option<String>,
}

/// A saved scene that names the device, and how many of its rows do.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SceneRefs {
    pub name: String,
    /// Its rows naming the device as receiver or source (its addresses and
    /// receiver list move along, uncounted).
    pub refs: usize,
}

/// The history kept under the device's name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryKeys {
    /// Its own latency history as a receiver.
    pub receiver: bool,
    /// Flow records of receivers that name it as a source (the Latency
    /// page's series per source device).
    pub flows: usize,
    /// Its last record (its box while it is switched off).
    pub known: bool,
    /// Views of it in the record of use (`device/…`, `link/…`, `bridge/…`).
    pub uses: usize,
}

/// `POST /api/rename/device/plan`'s answer, and the body of `POST
/// /api/rename/device`: the plan the operator confirmed. A run whose live
/// state now gives another plan is refused, nothing changed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RenamePlan {
    pub device: String,
    pub name: String,
    pub subscriptions: Vec<Carried>,
    /// Receivers not on the network whose last read names the device, as
    /// `rx 3 · Label`: they cannot be re-subscribed now.
    pub not_carried: Vec<String>,
    pub scenes: Vec<SceneRefs>,
    /// Its place on the Map.
    pub place: Option<String>,
    /// When it is drawn on the Map (#255): it moves with the name.
    pub show: crate::MapShow,
    /// The machine it is joined to on the Map (#260): the join moves with
    /// the name.
    pub machine: Option<String>,
    pub history: HistoryKeys,
}

/// One step of a run, in the order it ran.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RenameStep {
    /// `rename`, `subscription`, `read back`, `left` (an input somebody
    /// re-patched during the run), `store`, `restore name`,
    /// `restore subscription`, `restore store`, `restore read back`.
    pub what: String,
    pub ok: bool,
    pub message: String,
}

/// `POST /api/rename/device`'s and `POST /api/rename/channel`'s result
/// (`name`: the device's name, or the TX channel's label).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RenameResult {
    /// The device's name read back at the end.
    pub name: String,
    pub ok: bool,
    /// A step failed and what had changed was put back.
    pub restored: bool,
    /// The rename back failed and the device kept the new name: its
    /// receivers and stored names went on to it instead of back.
    pub kept_new: bool,
    pub steps: Vec<RenameStep>,
    /// Each carried subscription as read back at the end (`asked`: the
    /// source it should have now).
    pub rows: Vec<ApplyRow>,
}

/// `POST /api/rename/channel/plan`: what renaming TX channel `channel` of
/// `device` to `name` would change, read live. `was`: a label the channel
/// had before (renamed earlier): when the channel reads `name` already, no
/// rename is sent and the receivers and scene rows naming `was` move.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChannelRename {
    pub device: String,
    /// From 1.
    pub channel: u16,
    pub name: String,
    pub was: Option<String>,
    /// A reset to the device's default label (#164): no `name`; the
    /// default is read back after the reset, then the receivers and scene
    /// rows move to it.
    pub reset: bool,
    /// The channel was renamed from `was` to `name` while its device is on
    /// another network: a device that is not on this one is planned only
    /// with this (it may as well be just switched off, still with `was`).
    pub elsewhere: bool,
}

/// `POST /api/rename/channel/plan`'s answer, and the body of `POST
/// /api/rename/channel`: the plan the operator confirmed. A receiver
/// subscribes by `<TX label>@<device>`, so every receiver channel and
/// scene row naming `label` at `device` moves to `name`. A run whose live
/// state now gives another plan is refused, nothing changed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChannelPlan {
    pub device: String,
    /// The TX channel, from 1.
    pub channel: u16,
    /// The label the receivers and the scene rows name now: the channel's,
    /// or the `was` asked.
    pub label: String,
    /// The label the channel reads when planned: the rename starts from it
    /// and a restore puts it back (`label`, unless `was` names an earlier
    /// one).
    pub reads: String,
    pub name: String,
    /// The channel reads `name` already (renamed earlier): no rename is
    /// sent, none is put back.
    pub renamed: bool,
    /// The device is not on this network (asked with `was` and
    /// `elsewhere`): its channel was not read, `renamed` and `reads` are
    /// the request's word. The receivers only have to be subscribed, not
    /// connected.
    pub absent: bool,
    /// As asked ([`ChannelRename::elsewhere`]).
    pub elsewhere: bool,
    /// Each receiver channel subscribed to `label` at the device (`channel`
    /// is the label as the receiver names it).
    pub subscriptions: Vec<Carried>,
    /// Receivers not on the network whose last read names it, as
    /// `rx 3 · Label`: they cannot be re-subscribed now.
    pub not_carried: Vec<String>,
    /// The saved scenes with rows naming it, and how many rows.
    pub scenes: Vec<SceneRefs>,
    /// Receiver channels subscribed to `name` at the device already (left
    /// unresolved by an earlier rename away from that label): they hear
    /// the channel once it is renamed. None while the channel reads `name`
    /// already (case aside): they hear it now. Nothing is sent to them, nor
    /// put back.
    pub joining: Vec<Carried>,
    /// The saved scenes with rows naming `name` at the device already.
    pub joining_scenes: Vec<SceneRefs>,
    /// A reset to the device's default (`name` empty until it is read
    /// back after the reset).
    pub reset: bool,
}

/// A device renamed outside dcontroller (Dante Controller, a far
/// sender's dtray with "Rename only"; #217): the same device (its clock id
/// on its ARC port, else its MAC at its ARC address) listed under `new`
/// while `receivers` still subscribe to `old`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Renamed {
    pub old: String,
    pub new: String,
    pub receivers: Vec<Carried>,
}

/// `POST /api/reroute`: the receivers of `old` the operator confirmed,
/// re-subscribed to the same TX channel at `new` (each as
/// [`crate::chan::on`] names it). Refused, nothing changed, unless the
/// server still sees `old` renamed to `new` and exactly these receivers
/// on `old`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reroute {
    pub old: String,
    pub new: String,
    pub receivers: Vec<String>,
}

/// `POST /api/far/plan` (the far bridge's host, #217): which receivers a
/// rename of `sender`'s bridge from `old` to `new` would re-route.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FarPlan {
    pub sender: String,
    pub old: String,
    pub new: String,
}

/// `POST /api/far/reroute` (the far bridge's host, #217): the bridge is
/// renamed already; re-route the receivers its plan returned.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FarReroute {
    pub sender: String,
    pub old: String,
    pub new: String,
    pub receivers: Vec<String>,
}
