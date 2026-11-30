//! Dante patch scenes (#168): a named set of RX subscriptions, saved from
//! the devices' live state and switched to only on an operator's confirmed
//! click. Scenes hold subscriptions only: never renames, latency, clock or
//! multicast flows.

use serde::{Deserialize, Serialize};

use crate::Source;

/// The longest scene name kept.
pub const SCENE_NAME_MAX: usize = 80;

/// One RX channel of a scene: what it is subscribed to in that scene
/// (`None`: no subscription, removed on a switch).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SceneRow {
    pub rx_device: String,
    /// From 1.
    pub rx_channel: u16,
    /// The channel's label when the scene was saved (for reading only).
    pub rx_label: String,
    pub source: Option<Source>,
    /// "Managed elsewhere" and why (`switched by camera-box's config`): the
    /// row is shown and compared with the live state, never applied.
    pub elsewhere: Option<String>,
}

/// The longest "managed elsewhere" note kept.
pub const ELSEWHERE_MAX: usize = 120;

/// A device's ARC address when the scene was saved: a different one now
/// may be another device under the same name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SceneAddress {
    pub device: String,
    pub address: String,
}

/// A saved scene (`GET /api/scenes`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scene {
    pub name: String,
    /// Unix seconds.
    pub saved_at: u64,
    /// The Cloudflare Access e-mail, or `local`.
    pub saved_by: String,
    /// The receivers it covers, in the order chosen.
    pub devices: Vec<String>,
    pub rows: Vec<SceneRow>,
    /// The receivers' and the sources' addresses at save time.
    pub addresses: Vec<SceneAddress>,
}

/// `POST /api/scenes/draft` (the rows to show before saving) and
/// `POST /api/scenes/save` (store them). A save carries the rows the
/// operator saw; it is refused when the devices no longer report them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SceneSave {
    pub name: String,
    pub devices: Vec<String>,
    /// Only in a save: the rows of the draft the operator confirmed.
    pub rows: Vec<SceneRow>,
}

/// `POST /api/scenes/preview`, `POST /api/scenes/delete`: one scene by name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SceneName {
    pub name: String,
}

/// `POST /api/scenes/apply`: switch to a scene, sent only after the
/// operator confirmed its preview. `at` is the browser's local time, the
/// label of the "before …" scene saved first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SceneApply {
    pub name: String,
    pub at: String,
}

/// One row of a preview: the channel now and in the scene.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PreviewRow {
    pub rx_device: String,
    pub rx_channel: u16,
    pub rx_label: String,
    /// As the device reports it now; `None` also when it is not read.
    pub now: Option<Source>,
    pub scene: Option<Source>,
    /// A switch sends this row (it differs from the scene and is not
    /// managed elsewhere).
    pub change: bool,
    /// The live state differs from the scene (also for a row managed
    /// elsewhere, which a switch does not send).
    pub differs: bool,
    /// The row's "managed elsewhere" note, when it has one.
    pub elsewhere: Option<String>,
    /// What may go wrong with this row.
    pub warnings: Vec<String>,
}

/// `POST /api/scenes/preview`: what a switch would change.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScenePreview {
    pub name: String,
    pub rows: Vec<PreviewRow>,
    /// How many rows a switch sends.
    pub changes: usize,
    /// Warnings about the scene's devices (missing, offline, address).
    pub warnings: Vec<String>,
    /// What a switch cannot see or change (shown as one note line).
    pub note: String,
}

/// One row of a switch's result, read back from the device.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ApplyRow {
    pub rx_device: String,
    pub rx_channel: u16,
    pub rx_label: String,
    /// What the scene asked for.
    pub asked: Option<Source>,
    /// `changed` (sent), `kept` (already as the scene), `failed`, or
    /// `elsewhere` (managed elsewhere: compared, never sent).
    pub action: String,
    pub elsewhere: Option<String>,
    /// The subscription read back after the switch.
    pub after: Option<Source>,
    /// The subscription's state read back (`connected`, `pending`,
    /// `idle`, `error`) and its status in Dante Controller's words.
    pub state: Option<String>,
    pub status: Option<String>,
    /// The row is as the scene asks: the subscription read back matches,
    /// and a subscription is connected.
    pub ok: bool,
    pub message: String,
}

/// The totals of a switch.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ApplyTotals {
    pub rows: usize,
    pub changed: usize,
    pub kept: usize,
    pub failed: usize,
    /// Rows managed elsewhere (not sent, not in `ok` / `not_ok`).
    pub elsewhere: usize,
    /// Rows this switch owns read back as the scene asks.
    pub ok: usize,
    /// Rows this switch owns not as the scene asks after it.
    pub not_ok: usize,
}

/// `POST /api/scenes/apply`: the result, row by row.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SceneResult {
    pub name: String,
    /// The scene saved first from the receivers' state: the way back.
    pub before: String,
    pub rows: Vec<ApplyRow>,
    pub totals: ApplyTotals,
}
