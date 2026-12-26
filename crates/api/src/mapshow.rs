//! When a box is drawn on the Map (#255, owner 14.12.2026: nothing leaves
//! the Map by a blanket rule, each device by the owner's own setting;
//! #385, 26.12.2026: any box, in every view). `GET /api/places` carries the settings
//! ([`crate::Places::shows`]); `POST /api/map-show` sets one.

use serde::{Deserialize, Serialize};

use crate::Places;

/// When a device is drawn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MapShow {
    /// Online and offline, as before #255: every device until set.
    #[default]
    Always,
    /// Not while it is off the network (a chip draws it again).
    WhenOn,
    /// Only while it or one of its lines is amber or red (a chip draws it
    /// again).
    OnProblem,
}

impl MapShow {
    pub const ALL: [MapShow; 3] = [MapShow::Always, MapShow::WhenOn, MapShow::OnProblem];

    /// Its word in the page and in the Changes log.
    pub fn words(self) -> &'static str {
        match self {
            MapShow::Always => "always",
            MapShow::WhenOn => "only when on",
            MapShow::OnProblem => "only on a problem",
        }
    }

    /// Its stored and sent form (`"when-on"`).
    pub fn key(self) -> &'static str {
        match self {
            MapShow::Always => "always",
            MapShow::WhenOn => "when-on",
            MapShow::OnProblem => "on-problem",
        }
    }

    /// The setting a stored or sent key names.
    pub fn of_key(key: &str) -> Option<MapShow> {
        MapShow::ALL.into_iter().find(|s| s.key() == key)
    }
}

/// What a machine's setting is kept by, before its name (#385): a PC often
/// carries the name of its own Dante device or video node, whose setting is
/// that row's. No Dante name has a `:`, and a service's id ends with a port.
const MACHINE: &str = "machine:";

/// The name machine `name`'s setting is kept by ([`DeviceShow::device`]).
pub fn machine_key(name: &str) -> String {
    format!("{MACHINE}{name}")
}

/// The machine a setting's name is of; `None` for a box's own name.
pub fn machine_of_key(key: &str) -> Option<&str> {
    key.strip_prefix(MACHINE)
}

/// A box's Map setting: a Dante device's or a video node's by its name, a
/// rig service's by its id, a machine's by [`machine_key`]. As
/// `POST /api/map-show`, sets it. Both fields
/// are required: a request with no `show` is refused, never taken as
/// "always".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceShow {
    pub device: String,
    pub show: MapShow,
}

impl Places {
    /// When `device` is drawn (case aside): [`MapShow::Always`] unless set.
    pub fn show_of(&self, device: &str) -> MapShow {
        self.shows
            .iter()
            .find(|s| s.device.eq_ignore_ascii_case(device))
            .map_or(MapShow::Always, |s| s.show)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_devices_map_setting_reads_as_the_page_sends_it_and_defaults_to_always() {
        // An older server's places carry no settings: every device always.
        let p: Places = serde_json::from_str(r#"{"places":[],"names":[]}"#).unwrap();
        assert!(p.shows.is_empty());
        assert_eq!(p.show_of("dsg"), MapShow::Always);
        let s: DeviceShow = serde_json::from_str(r#"{"device":"dsg","show":"when-on"}"#).unwrap();
        assert_eq!(s.show, MapShow::WhenOn);
        // A request with no setting is refused, never "always".
        assert!(serde_json::from_str::<DeviceShow>(r#"{"device":"dsg"}"#).is_err());
        let p = Places {
            shows: vec![
                s,
                DeviceShow {
                    device: "repraciky-zbor".into(),
                    show: MapShow::OnProblem,
                },
            ],
            ..Places::default()
        };
        assert_eq!(p.show_of("DSG"), MapShow::WhenOn);
        assert_eq!(p.show_of("repraciky-zbor"), MapShow::OnProblem);
        assert_eq!(p.show_of("stage-rack-tascam"), MapShow::Always);
        assert!(
            serde_json::to_string(&p)
                .unwrap()
                .contains(r#""show":"on-problem""#)
        );
        for s in MapShow::ALL {
            assert_eq!(MapShow::of_key(s.key()), Some(s));
            assert_eq!(
                serde_json::to_string(&s).unwrap(),
                format!("\"{}\"", s.key())
            );
        }
        assert_eq!(MapShow::of_key("sometimes"), None);
        assert_eq!(MapShow::WhenOn.words(), "only when on");
    }

    #[test]
    fn a_machines_setting_is_not_its_rows_of_the_same_name() {
        let p = Places {
            shows: vec![DeviceShow {
                device: machine_key("strih-snv"),
                show: MapShow::OnProblem,
            }],
            ..Places::default()
        };
        assert_eq!(p.show_of("strih-snv"), MapShow::Always);
        assert_eq!(p.show_of(&machine_key("STRIH-snv")), MapShow::OnProblem);
        assert_eq!(machine_of_key(&machine_key("dev2")), Some("dev2"));
        // A device, a service by its id.
        assert_eq!(machine_of_key("dev2"), None);
        assert_eq!(machine_of_key("10.77.9.12:9898"), None);
    }
}
