//! The venue's readiness for an event (#294, owner 18.12.2026: the stage
//! display, the shading notebook and resolume-pp were off during a rig
//! test and nothing said so): every machine and screen the box's config
//! names in its event set (`[[event]]`, a site fact), each judged by one
//! read mcontrol already makes, ok / off / idle with the reason in
//! plain words. The server judges (`readiness.rs`); `GET /api/readiness`
//! gives it; the Map's strip says the ones not ok by name; the rig test
//! reads it first.

use serde::{Deserialize, Serialize};

/// `GET /api/readiness`: every entry of the event set, in the config's
/// order. Empty when the box's config names none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Readiness {
    pub items: Vec<ReadyItem>,
    /// The venue is to be ready now: a production runs, or an event of the
    /// plan starts within two hours or runs ([`crate::event_due`]). Else what
    /// is not ok is only not switched on.
    #[serde(default)]
    pub due: bool,
}

impl Readiness {
    /// The entries whose trouble is their own, in order: not ok, and no
    /// part of another one's ([`ReadyItem::part_of`]).
    pub fn troubles(&self) -> impl Iterator<Item = &ReadyItem> {
        self.not_ok().filter(|i| i.part_of.is_none())
    }

    /// The entries that are not ok, in order.
    pub fn not_ok(&self) -> impl Iterator<Item = &ReadyItem> {
        self.items.iter().filter(|i| i.state != ReadyState::Ok)
    }
}

/// One thing the event needs, as judged now.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReadyItem {
    /// The owner's word for it, as the config names it.
    pub name: String,
    pub state: ReadyState,
    /// Why, in plain words: what the read says.
    pub why: String,
    /// The read that judged it.
    pub read: ReadyRead,
    /// The entry it hangs on, by its name, while that one is off or its
    /// camera gives no picture: that is this one's cause (#454).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part_of: Option<String>,
    /// The state's word its field holds in place of the `ok` the event wants
    /// (`relay-unreachable`): what a program goes by, whatever words `why`
    /// has for it (#454).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

/// What an entry's read says. An item that names none reads as off: a
/// missing word is never "ready".
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReadyState {
    /// On and doing its job.
    Ok,
    /// Not there: no answer, switched off, not listed, not reported.
    #[default]
    Off,
    /// It answers but does not do its job: its own health bad, the field
    /// the event needs not as wanted, no frames arriving.
    Idle,
}

impl ReadyState {
    /// `ok`, `off`, `idle`: the API's word.
    pub fn word(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Off => "off",
            Self::Idle => "idle",
        }
    }
}

/// Which read judges an entry: its kind and what it names.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReadyRead {
    pub kind: ReadKind,
    /// The service's id, the device's or video node's name, the video
    /// connection's id, the link's address, Dante device or port.
    pub target: String,
    /// A service's field that must hold (a JSON pointer into its status).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pointer: Option<String>,
}

/// The kinds of read, all reads the server already makes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadKind {
    /// A rig service's status (contract v2, `/api/services`).
    #[default]
    Service,
    /// A Dante device listed now (`/api/devices`).
    Device,
    /// A video node answering (`/api/video` nodes).
    Video,
    /// A video connection receiving (`/api/video` connections).
    VideoLine,
    /// A camera node's screen for the cameraman (`/api/video` nodes).
    Screen,
    /// A wired link's speed on its switch port (`/api/switches`).
    Link,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_reads_with_its_words_and_an_older_one_without_a_pointer() {
        let r = Readiness {
            items: vec![
                ReadyItem {
                    name: "stage display".into(),
                    state: ReadyState::Idle,
                    why: "/connected is false, wanted true".into(),
                    read: ReadyRead {
                        kind: ReadKind::Service,
                        target: "10.77.8.50:8792".into(),
                        pointer: Some("/connected".into()),
                    },
                    part_of: None,
                    value: None,
                },
                ReadyItem {
                    name: "resolume-pp".into(),
                    state: ReadyState::Ok,
                    why: "1 500 frames received in the newest read".into(),
                    read: ReadyRead {
                        kind: ReadKind::VideoLine,
                        target: "ndi:strih-pp:CG-obs".into(),
                        pointer: None,
                    },
                    part_of: None,
                    value: None,
                },
            ],
            due: true,
        };
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["due"], true);
        assert_eq!(v["items"][0]["state"], "idle");
        assert_eq!(v["items"][0]["read"]["kind"], "service");
        assert_eq!(v["items"][0]["read"]["pointer"], "/connected");
        assert_eq!(v["items"][1]["read"]["kind"], "video_line");
        assert!(v["items"][1]["read"].get("pointer").is_none());
        assert_eq!(serde_json::from_value::<Readiness>(v).unwrap(), r);
        let names: Vec<&str> = r.not_ok().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["stage display"]);
        assert_eq!(
            [ReadyState::Ok, ReadyState::Off, ReadyState::Idle].map(ReadyState::word),
            ["ok", "off", "idle"]
        );
        assert_eq!(
            serde_json::from_str::<Readiness>("{}").unwrap(),
            Readiness::default()
        );
        // What hangs on another entry's trouble is no trouble of its own
        // (#454: the shading control of a camera that is off).
        let hangs: Readiness = serde_json::from_str(
            r#"{"items": [{"name": "cam4", "state": "idle"},
                {"name": "cam4 shading control", "state": "idle", "part_of": "cam4"}]}"#,
        )
        .unwrap();
        let told: Vec<&str> = hangs.troubles().map(|i| i.name.as_str()).collect();
        assert_eq!((told, hangs.not_ok().count()), (vec!["cam4"], 2));
        // An item that names no state is never ready.
        let bare: Readiness = serde_json::from_str(r#"{"items": [{"name": "tv"}]}"#).unwrap();
        assert_eq!(bare.items[0].state, ReadyState::Off);
        assert!(!bare.due);
        assert_eq!(bare.not_ok().count(), 1);
    }
}
