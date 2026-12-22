//! A PC's Dante-leg filter on the Map (#272, dstack v0.6.298
//! `dstack_leg_filter`, dstack#609): an open leg is its box's trouble (red,
//! and so its machine's) and the Network tile's; a check that could not be
//! made is said in its panel only. Pure.

use dcontroller_api::Devices;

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

/// The devices whose leg is open, by name, in the list's order.
pub fn open_devices(d: &Devices) -> Vec<&str> {
    d.devices
        .iter()
        .filter(|x| open(x.leg_filter.as_deref()))
        .map(|x| x.name.as_str())
        .collect()
}

/// The Network tile's words for `n` open legs (`n` > 0).
pub fn tile_words(n: usize) -> String {
    match n {
        1 => "1 Dante firewall off".to_owned(),
        n => format!("{n} Dante firewalls off"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcontroller_api::Device;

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
    fn the_open_devices_and_their_count() {
        let d = Devices {
            devices: vec![
                dev("a", Some("open")),
                dev("b", Some("unknown")),
                dev("c", None),
                dev("d", Some("open")),
            ],
            ..Devices::default()
        };
        assert_eq!(open_devices(&d), ["a", "d"]);
        assert_eq!(tile_words(1), "1 Dante firewall off");
        assert_eq!(tile_words(2), "2 Dante firewalls off");
    }

    #[test]
    fn an_open_leg_makes_the_network_tile_bad_and_links_to_the_device() {
        let mut d = Devices {
            devices: vec![dev("desk", None), dev("listen", Some("open"))],
            ..Devices::default()
        };
        let [_, _, _, net] = crate::pages::device_tiles(&d, None, &[]);
        // The headline says it (the sub shows only on hover), the sub names
        // the device.
        assert_eq!(net.class, "bad");
        assert_eq!(net.value, "1 Dante firewall off");
        assert!(net.sub.starts_with("listen · "), "{}", net.sub);
        assert_eq!(net.href, "#map/device/listen");
        // Not known is no alarm.
        d.devices[1].leg_filter = Some("unknown".into());
        let [_, _, _, net] = crate::pages::device_tiles(&d, None, &[]);
        assert_eq!(net.class, "ok");
        assert!(net.value.ends_with(" links"), "{}", net.value);
        assert_eq!(net.href, "#network");
    }
}
