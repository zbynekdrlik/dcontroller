//! Dante patch scenes (#168): a named set of RX subscriptions, saved from
//! the devices' live state and switched to only on an operator's confirmed
//! click; and the settings of the rig services ticked beside them (#252).
//! Never renames, latency, clock or multicast flows.

use serde::{Deserialize, Serialize};
use serde_json::Value;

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
}

/// A device's ARC address when the scene was saved: a different one now
/// may be another device under the same name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SceneAddress {
    pub device: String,
    pub address: String,
}

/// One rig service's settings in a scene (#252): its whole config as it
/// was read at the save.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SceneSetting {
    /// `host:port`, as the service is known here.
    pub service: String,
    /// The app that answered there then.
    pub app: String,
    pub config: Value,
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
    /// The ticked rig services' settings (#252); none in a scene saved
    /// before they were part of one.
    pub settings: Vec<SceneSetting>,
}

/// A service a scene can hold: it serves settings (`GET
/// /api/scenes/services`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SceneService {
    pub service: String,
    /// Its app and the machine it runs on.
    pub name: String,
}

/// One value of a service's settings that a switch changes; in a draft,
/// one the scene will hold (`now` and `scene` are the same).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SettingRow {
    pub service: String,
    pub keys: Vec<String>,
    /// The field by its schema's titles (`JPEG XS › Target`).
    pub title: String,
    pub now: String,
    pub scene: String,
}

/// One service of a scene read now.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SettingsPreview {
    pub service: String,
    /// Its app and the machine it runs on.
    pub name: String,
    /// The values that differ from the scene: what a switch sends.
    pub rows: Vec<SettingRow>,
    /// Why nothing is sent to it (no answer, another app, another config
    /// shape); empty when its settings were read and can be set.
    pub trouble: String,
    /// It did not answer: a switch now sets it once it answers again.
    pub waits: bool,
    /// Its fields the scene does not know, left as they are.
    pub kept: Vec<String>,
}

/// `POST /api/scenes/draft`'s answer: the scene a save would store, and
/// its services' values with their titles.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SceneDraft {
    #[serde(flatten)]
    pub scene: Scene,
    pub values: Vec<SettingsPreview>,
    /// The stored scene of this name a save replaces (#252).
    pub over: Option<SceneOver>,
}

/// The scene a draft's save would replace.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SceneOver {
    pub saved_at: u64,
    /// Its receivers and services the new one does not hold.
    pub gone: Vec<String>,
    /// Its receivers off the network now, whose stored rows stay (#324).
    pub kept: Vec<String>,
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
    /// Only in a draft: the ticked services, by id.
    pub services: Vec<String>,
    /// Only in a save: the settings of the draft the operator confirmed.
    pub settings: Vec<SceneSetting>,
    /// Only in a save: when the scene it replaces was saved, as the
    /// operator confirmed it ([`SceneOver::saved_at`]); 0 = a new name.
    pub over: u64,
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
    /// The rows the confirmed preview showed as changing: a live state that
    /// now gives other rows is refused (preview again).
    pub rows: Vec<RowKey>,
    /// The settings values it showed as changing, compared the same way.
    pub settings: Vec<SettingRow>,
}

/// One RX channel of a receiver and the source a switch sets it to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RowKey {
    pub rx_device: String,
    pub rx_channel: u16,
    pub source: Option<Source>,
}

impl PreviewRow {
    pub fn key(&self) -> RowKey {
        RowKey {
            rx_device: self.rx_device.clone(),
            rx_channel: self.rx_channel,
            source: self.scene.clone(),
        }
    }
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
    /// A switch sends this row (the live state differs from the scene).
    pub change: bool,
    /// The receiver or its channel is not there now (not listed, not
    /// answering, no such channel): a switch cannot set this row.
    pub missing: bool,
    /// A name of this row is not on the network under the scene's name
    /// (#251): its source was renamed outside dcontroller, is not surely
    /// one device, or was never listed here; or its receiver was renamed.
    /// Never sent, never a change; the reason is its first warning.
    pub held: bool,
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
    /// The devices the scene names that answer under a new name now,
    /// matched (#251): the scene takes their new names only on a confirm.
    pub renames: Vec<SceneRename>,
    /// The scene's services, read now (#252).
    pub settings: Vec<SettingsPreview>,
}

/// A device a scene names that was renamed outside dcontroller (#251):
/// the one device that is its box now.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SceneRename {
    pub old: String,
    pub new: String,
    /// How it is known: the same box on its ARC port, or the one device at
    /// the scene's saved address.
    pub by: String,
}

/// `old → new` for each rename, in one line (#251).
pub fn renames_words(renames: &[SceneRename]) -> String {
    renames
        .iter()
        .map(|r| format!("{} → {}", r.old, r.new))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `POST /api/scenes/rename`: the scene takes the new names its preview
/// showed, after the operator confirmed them. Refused when the renames
/// found now are not these (preview again).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SceneRenames {
    pub name: String,
    pub renames: Vec<SceneRename>,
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
    /// `changed` (sent), `kept` (already as the scene), `failed` or
    /// `held` (not sent: a name of the row is not on the network, #251).
    pub action: String,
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
    /// Rows not sent because a name of theirs is not on the network (#251).
    pub held: usize,
    /// Rows read back as the scene asks.
    pub ok: usize,
    /// Rows not as the scene asks after the switch.
    pub not_ok: usize,
}

impl ApplyTotals {
    /// `2 changed, 1 kept, 0 failed`, and `, 3 held` when rows were held
    /// (#251): the counts of a switch or an arrival, for the log and the page.
    pub fn counts(&self) -> String {
        let held = if self.held > 0 {
            format!(", {} held", self.held)
        } else {
            String::new()
        };
        format!(
            "{} changed, {} kept, {} failed{held}",
            self.changed, self.kept, self.failed
        )
    }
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
    /// The scene's services, one result each (#252).
    pub settings: Vec<SettingsResult>,
}

/// What a switch did with one service's settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SettingsResult {
    pub service: String,
    pub name: String,
    /// `changed` (the service took them), `kept` (already as the scene),
    /// `failed` (refused, or not sent), `held` (another app or config
    /// shape, or it serves no settings) or `waiting` (no answer: set once it answers again).
    pub action: String,
    /// It reads back as the scene asks.
    pub ok: bool,
    /// The save's words, a refusal in the service's own.
    pub message: String,
}

/// `services: 1 changed, 1 kept, 0 failed`, and the held and waiting ones
/// when there are any; empty for a scene with no service.
pub fn settings_counts(results: &[SettingsResult]) -> String {
    if results.is_empty() {
        return String::new();
    }
    let n = |a: &str| results.iter().filter(|r| r.action == a).count();
    let mut out = format!(
        "services: {} changed, {} kept, {} failed",
        n("changed"),
        n("kept"),
        n("failed")
    );
    for a in ["held", "waiting"] {
        if n(a) > 0 {
            out.push_str(&format!(", {} {a}", n(a)));
        }
    }
    out
}

/// The answer of a scene draft, save or switch: the result, or why it was
/// refused before anything was stored or sent (a name in use, a state that
/// moved since it was shown). A refusal is an answer, not an HTTP error:
/// the page shows it and the browser logs nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SceneReply<T> {
    pub ok: bool,
    pub message: String,
    pub value: Option<T>,
}

impl<T> From<Result<T, String>> for SceneReply<T> {
    /// `Ok`: the value; `Err`: the refusal's words.
    fn from(r: Result<T, String>) -> Self {
        match r {
            Ok(v) => SceneReply {
                ok: true,
                message: String::new(),
                value: Some(v),
            },
            Err(message) => SceneReply {
                ok: false,
                message,
                value: None,
            },
        }
    }
}

impl<T: Default> SceneReply<T> {
    /// The value (its default when none came), or the refusal's words.
    pub fn into_result(self) -> Result<T, String> {
        if self.ok {
            Ok(self.value.unwrap_or_default())
        } else {
            Err(self.message)
        }
    }
}

/// A receiver of the last scene that came online after the switch, and
/// what was set on it then (#252).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SceneArrival {
    pub device: String,
    /// Unix seconds.
    pub at: u64,
    pub totals: ApplyTotals,
    pub message: String,
}

/// `GET /api/scenes/last`: the last scene switched to (`null` before the
/// first switch), and every row where the live state now differs from it
/// (an app restart can bring back an old subscription from its config).
/// A receiver that comes online after the switch gets its rows set (#252);
/// one that stays on is never re-set by itself: the page offers to switch
/// again.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LastSwitch {
    pub name: String,
    /// Unix seconds.
    pub at: u64,
    pub user: String,
    /// The scene was deleted since: nothing to compare.
    pub gone: bool,
    /// The rows that differ now, as a preview shows them.
    pub differs: Vec<PreviewRow>,
    /// The preview's warnings (receivers missing, offline, not answering).
    pub warnings: Vec<String>,
    /// Rows a switch would not send: a name of theirs is not on the
    /// network under the scene's name (#251, `PreviewRow::held`).
    pub held: usize,
    /// The receivers not on yet: their rows are set when they come online.
    pub waiting: Vec<String>,
    /// The receivers that came online since the switch, the newest last.
    pub arrivals: Vec<SceneArrival>,
    /// The scene's services that differ from it now or could not be
    /// compared (#252).
    pub settings: Vec<SettingsPreview>,
    /// The services that did not answer at the switch, by name: set once
    /// when they answer again.
    pub settings_waiting: Vec<String>,
    /// The ones set so since (`message` says what was done).
    pub settings_arrivals: Vec<SceneArrival>,
    /// Its way back by itself, when the box's `[standby]` has one for this
    /// scene (#375).
    pub standby: Option<Standby>,
}

/// The scene a box goes to by itself when the last one's source falls
/// silent (#375, `[standby]` in its config).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Standby {
    pub back: String,
    /// The source listened to; empty when the scene has no single one.
    pub source: String,
    /// So many seconds of silence.
    pub after_s: u32,
    /// The source was heard: only then can it fall silent.
    pub heard: bool,
    /// Why it cannot go back at all, else empty.
    pub cannot: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scene_stored_before_the_services_reads_with_none_and_a_draft_reads_as_a_scene() {
        let old = r#"{"name":"snv","saved_at":5,"saved_by":"op","devices":["a"],
            "rows":[{"rx_device":"a","rx_channel":1,"rx_label":"L","source":null}],"addresses":[]}"#;
        let s: Scene = serde_json::from_str(old).unwrap();
        assert!(s.settings.is_empty() && s.rows.len() == 1);
        let draft = SceneDraft {
            scene: s.clone(),
            values: vec![SettingsPreview::default()],
            over: Some(SceneOver::default()),
        };
        let text = serde_json::to_string(&draft).unwrap();
        assert_eq!(serde_json::from_str::<Scene>(&text).unwrap(), s);
        assert_eq!(serde_json::from_str::<SceneDraft>(&text).unwrap(), draft);
        // A page of the version before asks with no settings.
        let ask: SceneApply = serde_json::from_str(r#"{"name":"snv","at":"","rows":[]}"#).unwrap();
        assert!(ask.settings.is_empty());
    }

    #[test]
    fn the_services_counts_name_held_and_waiting_ones_only_when_there_are_any() {
        let r = |a: &str| SettingsResult {
            action: a.into(),
            ..SettingsResult::default()
        };
        assert_eq!(settings_counts(&[]), "");
        assert_eq!(
            settings_counts(&[r("changed"), r("kept")]),
            "services: 1 changed, 1 kept, 0 failed"
        );
        assert_eq!(
            settings_counts(&[r("failed"), r("waiting"), r("held"), r("waiting")]),
            "services: 0 changed, 0 kept, 1 failed, 1 held, 2 waiting"
        );
    }

    #[test]
    fn a_reply_carries_the_value_or_the_refusals_words() {
        let ok: SceneReply<Vec<String>> = Ok(vec!["a".to_owned()]).into();
        assert!(ok.ok && ok.message.is_empty());
        assert_eq!(ok.into_result().unwrap(), ["a"]);
        let no: SceneReply<Vec<String>> = Err("changed since".to_owned()).into();
        assert!(!no.ok && no.value.is_none());
        assert_eq!(no.into_result().unwrap_err(), "changed since");
        // An ok with no value is the default.
        let empty = SceneReply::<Vec<String>> {
            ok: true,
            message: String::new(),
            value: None,
        };
        assert!(empty.into_result().unwrap().is_empty());
    }
}
