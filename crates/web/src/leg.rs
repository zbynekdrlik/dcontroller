//! A PC's Dante-leg filter on the Map (#272, dstack v0.6.298
//! `dstack_leg_filter`, dstack#609): an open leg is its box's trouble (red,
//! and so its machine's) and the Network tile's; a check that could not be
//! made is said in its panel only. Pure.

/// A box's words for an open leg (≤ 20 characters, `machines::said`).
pub const OPEN: &str = "Dante firewall off";

/// The panel's words for a check that could not be made.
pub const UNKNOWN: &str = "Dante firewall unchecked";

/// What an open leg means, in the box's and the tile's hover.
pub const LEG_HOVER: &str = "this PC's firewall does not keep other programs' traffic off the Dante network, so it can disturb Dante audio; its Dante-leg filter file needs updating (dstack#609)";

/// Whether a device's word (`/api/devices` `leg_filter`) is the alarm.
pub fn open(leg_filter: Option<&str>) -> bool {
    leg_filter == Some("open")
}

/// The panel's words for a device's leg: `None` while filtered or not said.
pub fn panel_words(leg_filter: Option<&str>) -> Option<&'static str> {
    match leg_filter? {
        "open" => Some(OPEN),
        "unknown" => Some(UNKNOWN),
        _ => None,
    }
}

/// A box's hover `base` with an open leg's meaning after it, whatever
/// else the box says (a second name, a tally light).
pub fn with_hover(base: String, open: bool) -> String {
    if open {
        format!("{base} ({OPEN}: {LEG_HOVER})")
    } else {
        base
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcontroller_api::{Device, Devices};

    fn dev(name: &str, leg: Option<&str>) -> Device {
        Device {
            name: name.into(),
            leg_filter: leg.map(str::to_owned),
            ..Device::default()
        }
    }

    #[test]
    fn only_open_is_the_alarm_and_unknown_is_said_in_the_panel() {
        assert!(open(Some("open")));
        assert!(!open(Some("unknown")));
        assert!(!open(None));
        assert_eq!(panel_words(Some("open")), Some(OPEN));
        assert_eq!(panel_words(Some("unknown")), Some(UNKNOWN));
        assert_eq!(panel_words(Some("filtered")), None);
        assert_eq!(panel_words(None), None);
        assert!(OPEN.len() <= 20);
    }

    #[test]
    fn the_hover_says_an_open_leg_beside_anything_else() {
        let same = "desk (same name: 2 devices)".to_owned();
        assert_eq!(with_hover(same.clone(), false), same);
        let h = with_hover(same, true);
        assert!(
            h.starts_with("desk (same name: 2 devices) (Dante firewall off: "),
            "{h}"
        );
        assert!(h.contains(LEG_HOVER));
    }

    #[test]
    fn an_open_leg_is_one_of_the_maps_problems_by_its_device() {
        use crate::map::{self, Layer, Span, State, problems::problems};
        let at = |leg: &str| {
            let d = Devices {
                devices: vec![dev("desk", None), dev("listen", Some(leg))],
                ..Devices::default()
            };
            problems(&map::only(
                &map::build(&d, None, Span::default()),
                Layer::Audio,
            ))
        };
        let found = at("open");
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(
            (
                found[0].state,
                found[0].name.as_str(),
                found[0].hash.as_str()
            ),
            (State::Bad, "listen", "#map/device/listen")
        );
        assert_eq!(found[0].words, OPEN);
        // Not known is no alarm.
        assert_eq!(at("unknown"), []);
    }
}
