//! A device that announces itself although its PC's mDNS hub runs (#307,
//! dstack's `dmdns`, dstack#612): an amber trouble of its box (its row in
//! a PC box) and the Network tile's, by the rule the server's judge shares
//! ([`dcontroller_api::service::past_hub`]). A hub that is silent or bad is
//! its own row's trouble instead. Pure.

use dcontroller_api::Devices;
use dcontroller_api::service::{Service, past_hub};

/// What its row and the strip say.
pub const PAST_HUB: &str = "mDNS not through the PC's hub: restart the application";

/// A box's hover `base` with [`PAST_HUB`] after it when it is `past`.
pub fn with_hover(base: String, past: bool) -> String {
    if past {
        format!("{base} ({PAST_HUB})")
    } else {
        base
    }
}

/// The listed devices past their PC's hub, by name, in the list's order.
pub fn past<'a>(d: &'a Devices, services: &[Service]) -> Vec<&'a str> {
    d.devices
        .iter()
        .filter(|x| past_hub(x, services))
        .map(|x| x.name.as_str())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::{self, Span, State, testkit};
    use dcontroller_api::Device;

    fn hub() -> Service {
        Service {
            id: "10.0.0.41:8712".into(),
            host: "10.0.0.41".into(),
            app: Some("dmdns".into()),
            version: Some("0.6.308".into()),
            health: Some("ok".into()),
            status: serde_json::json!({"addresses": ["10.7.0.41"]}),
            age_s: Some(1),
            ..Service::default()
        }
    }

    fn rig() -> Devices {
        let at = |name: &str, address: &str, via: Option<&str>| Device {
            address: address.into(),
            mdns_via: via.map(Into::into),
            ..testkit::dev(name, 2, &[])
        };
        Devices {
            devices: vec![
                at("player", "10.7.0.41:4440", Some("process")),
                at("tray", "10.7.0.41:4441", None),
                at("elsewhere", "10.7.0.42:4440", Some("process")),
            ],
            ..Devices::default()
        }
    }

    /// Each device's state and words on the Map, and the Map's problems
    /// (their box and their words).
    type Seen = (Vec<(State, String)>, Vec<(String, String)>);

    fn seen(services: &[Service]) -> Seen {
        let d = rig();
        let mut g = map::build(&d, None, Span::default());
        crate::services::with_services(&mut g, services, &d, None);
        let states = d
            .devices
            .iter()
            .map(|x| map::node_state(&g, map::node_of(&g, &x.name).unwrap()))
            .collect();
        let found = map::problems::problems(&map::only(&g, map::Layer::Audio))
            .into_iter()
            .map(|p| (p.name, p.words))
            .collect();
        (states, found)
    }

    #[test]
    fn a_device_past_its_pcs_hub_is_amber_on_its_box_and_in_the_strip() {
        let (states, found) = seen(&[hub()]);
        assert_eq!(states[0], (State::Warn, PAST_HUB.to_owned()));
        assert_eq!((states[1].0, states[2].0), (State::Ok, State::Ok));
        assert_eq!(found, [("player".to_owned(), PAST_HUB.to_owned())]);
    }

    #[test]
    fn no_hub_a_silent_or_a_bad_one_says_nothing_of_the_devices() {
        let mut silent = hub();
        silent.error = Some("timed out".into());
        let mut bad = hub();
        bad.health = Some("bad".into());
        for services in [vec![], vec![silent], vec![bad]] {
            let (states, found) = seen(&services);
            assert!(states.iter().all(|s| s.0 == State::Ok), "{states:?}");
            assert!(found.iter().all(|p| p.1 != PAST_HUB), "{found:?}");
        }
    }

    #[test]
    fn on_the_map_the_box_and_the_row_of_a_pc_say_it() {
        let d = rig();
        let mut g = map::build(&d, None, Span::default());
        crate::services::with_services(&mut g, &[hub()], &d, None);
        let s = map::svg(&g, &map::layout(&g), None);
        assert!(
            s.contains(r#"data-testid="map-node-mdns""#) && s.contains(PAST_HUB),
            "{s}"
        );
        // In a PC box: the line under its row, cut to the frame, its hover
        // whole; the head's one problem amber.
        let mut m = testkit::machine_rig();
        let row = map::node_of(&m, "bridge").unwrap();
        m.nodes[row].past_hub = true;
        let a = map::only(&m, map::Layer::Audio);
        let s = map::svg(&a, &map::layout(&a), None);
        assert!(s.contains(">mDNS not through the PC"), "{s}");
        assert!(s.contains(&format!("{PAST_HUB}</title>")), "{s}");
        let daw = a
            .nodes
            .iter()
            .position(|n| n.kind == map::NodeKind::Machine && n.name == "daw")
            .unwrap();
        assert_eq!(
            map::testkit::summary(&a, daw),
            ("1 problem".to_owned(), "warn")
        );
    }
}
