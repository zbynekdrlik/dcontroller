//! Rig services on the Map (#197): a box per configured service, coloured
//! by the service's own health, standing under the box of its host when
//! the Map has one. Pure, so it is tested on the host.

use dcontroller_api::Devices;
use dcontroller_api::service::Service;

use crate::map::{Graph, Node, NodeKind, State};

/// A service's state word as the Map's colour.
pub fn state_of(s: &Service) -> State {
    match s.state().0 {
        "ok" => State::Ok,
        "warn" => State::Warn,
        "bad" => State::Bad,
        _ => State::Unknown,
    }
}

/// The box of `host` on the map: a Dante device whose ARC address is that
/// IP or whose name it is, or a video node of that name. A host's first
/// label counts as its name (`cam2.lan` is `cam2`). Never an ASIO side, a
/// missing source or another service.
pub fn host_box(g: &Graph, host: &str, d: &Devices) -> Option<usize> {
    let short = host.split('.').next().unwrap_or(host);
    // A host given as an IP is no name: `10.0.0.5` is not `10`.
    let is_ip = host.parse::<std::net::IpAddr>().is_ok();
    let named = |name: &str| {
        name.eq_ignore_ascii_case(host) || (!is_ip && name.eq_ignore_ascii_case(short))
    };
    let at_ip = |name: &str| {
        d.devices.iter().any(|dev| {
            dev.name.eq_ignore_ascii_case(name)
                && dev
                    .address
                    .rsplit_once(':')
                    .map_or(dev.address.as_str(), |(ip, _)| ip)
                    == host
        })
    };
    g.nodes.iter().position(|n| {
        matches!(n.kind, NodeKind::Device | NodeKind::Video) && (named(&n.name) || at_ip(&n.name))
    })
}

/// Every service into the graph: its box (its name is its id), under its
/// host's box when there is one, its lines the app and version and its
/// first problem (or why it says nothing).
pub fn with_services(g: &mut Graph, services: &[Service], d: &Devices) {
    for s in services {
        let of = host_box(g, &s.host, d);
        let app = match (&s.app, &s.version) {
            (Some(a), Some(v)) => format!("{a} {v}"),
            (Some(a), None) => a.clone(),
            _ => "service".to_owned(),
        };
        g.nodes.push(Node {
            name: s.id.clone(),
            kind: NodeKind::Service,
            lines: [app, s.state().1],
            badge: None,
            dsync: None,
            capture: None,
            same_name: None,
            health: Some(state_of(s)),
            of,
            tx: 0,
            rx: 0,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::{self, Sel};
    use dcontroller_api::Device;

    fn svc(id: &str, health: &str) -> Service {
        Service {
            id: id.into(),
            host: id.rsplit_once(':').unwrap().0.into(),
            app: Some("vdisplay".into()),
            version: Some("0.1.33".into()),
            health: Some(health.into()),
            problems: if health == "ok" {
                vec![]
            } else {
                vec!["NDI source not found".into()]
            },
            age_s: Some(1),
            ..Service::default()
        }
    }

    fn graph() -> (Graph, Devices) {
        let d = Devices {
            devices: vec![Device {
                name: "stage-io".into(),
                address: "10.0.7.21:4440".into(),
                ..Device::default()
            }],
            ..Devices::default()
        };
        let mut g = map::build(&d, None, map::Span::default());
        g.nodes.push(Node {
            name: "cambox2".into(),
            kind: NodeKind::Video,
            lines: ["video · cambox".into(), String::new()],
            badge: None,
            dsync: None,
            capture: None,
            same_name: None,
            health: None,
            of: None,
            tx: 0,
            rx: 0,
        });
        (g, d)
    }

    #[test]
    fn a_service_stands_under_the_box_of_its_host_or_alone() {
        let (mut g, d) = graph();
        let services = [
            svc("cambox2.lan:8790", "warn"),
            svc("10.0.7.21:9000", "ok"),
            svc("10.9.9.9:8790", "bad"),
        ];
        with_services(&mut g, &services, &d);
        let cam = g.nodes.iter().position(|n| n.name == "cambox2").unwrap();
        let dev = map::node_of(&g, "stage-io").unwrap();
        let at = |id: &str| &g.nodes[map::service_node_of(&g, id).unwrap()];
        assert_eq!(
            at("cambox2.lan:8790").of,
            Some(cam),
            "a video node by its name"
        );
        assert_eq!(
            at("10.0.7.21:9000").of,
            Some(dev),
            "a Dante device by its IP"
        );
        assert_eq!(
            at("10.9.9.9:8790").of,
            None,
            "no box at that host: one of its own"
        );
        assert_eq!(at("cambox2.lan:8790").health, Some(State::Warn));
        assert_eq!(at("10.0.7.21:9000").health, Some(State::Ok));
        assert_eq!(at("10.9.9.9:8790").health, Some(State::Bad));
        assert_eq!(
            at("cambox2.lan:8790").lines,
            [
                "vdisplay 0.1.33".to_owned(),
                "NDI source not found".to_owned()
            ]
        );
        assert!(map::has(
            &g,
            &Sel::Service {
                id: "10.9.9.9:8790".into()
            }
        ));
        // An IP is never taken for a name by its first part.
        assert_eq!(host_box(&g, "10.0.7.22", &d), None);
    }

    #[test]
    fn a_service_box_is_coloured_by_its_health_carries_its_id_and_is_laid_out_under_its_host() {
        let (mut g, d) = graph();
        with_services(
            &mut g,
            &[svc("10.0.7.21:9000", "warn"), svc("10.9.9.9:1", "ok")],
            &d,
        );
        let p = map::layout(&g);
        let dev = map::node_of(&g, "stage-io").unwrap();
        let s = map::service_node_of(&g, "10.0.7.21:9000").unwrap();
        assert_eq!(p.nodes[s].x, p.nodes[dev].x, "in its host's column");
        assert!(p.nodes[s].y > p.nodes[dev].y, "under its host");
        let svg = map::svg(&g, &p, None);
        assert!(
            svg.contains(r#"<g class="node service warn" data-testid="map-node" data-node="10.0.7.21:9000" data-service="10.0.7.21:9000""#),
            "{svg}"
        );
        assert!(svg.contains(">vdisplay 0.1.33</text>"));
        // Both layers show it where its host stands; one alone shows on both.
        for layer in [map::Layer::Audio, map::Layer::Video] {
            assert!(map::has(
                &map::only(&g, layer),
                &Sel::Service {
                    id: "10.9.9.9:1".into()
                }
            ));
        }
        assert!(map::has(
            &map::only(&g, map::Layer::Audio),
            &Sel::Service {
                id: "10.0.7.21:9000".into()
            }
        ));
    }

    #[test]
    fn a_service_in_trouble_stays_bright_with_problems_only_and_a_chosen_one_is_marked() {
        let (mut g, d) = graph();
        with_services(
            &mut g,
            &[svc("10.9.9.9:1", "bad"), svc("10.9.9.8:1", "ok")],
            &d,
        );
        let p = map::layout(&g);
        let show = map::Show {
            problems: true,
            ..map::Show::default()
        };
        let sel = Sel::Service {
            id: "10.9.9.8:1".into(),
        };
        let svg = map::svg_with(&g, &p, Some(&sel), &show);
        assert!(
            svg.contains(
                r#"<g class="node service bad" data-testid="map-node" data-node="10.9.9.9:1""#
            ),
            "{svg}"
        );
        assert!(svg.contains(r#"<g class="node service ok sel calm" data-testid="map-node" data-node="10.9.9.8:1""#), "{svg}");
    }

    #[test]
    fn a_service_selection_round_trips_through_the_hash() {
        let sel = Sel::Service {
            id: "cam2:8790".into(),
        };
        assert_eq!(sel.hash(), "#map/service/cam2%3A8790");
        assert_eq!(Sel::from_hash(&sel.hash()), Some(sel.clone()));
        assert_eq!(sel.device(), None);
        assert_eq!(map::Layer::of(&sel), None);
    }
}
