//! Rig services on the Map (#197): a box per configured service, coloured
//! by the service's own health, standing under the box of its host when
//! the Map has one; a line per leg its status reports (#198), from its box
//! to what the leg reaches. Pure, so it is tested on the host.

use dcontroller_api::service::{Lamp, Link, Service};
use dcontroller_api::{Devices, VideoReport};

use crate::map::{self, Edge, Graph, LegLine, Node, NodeKind, Sel, State};

/// A service's state word as the Map's colour.
pub fn state_of(s: &Service) -> State {
    word_state(s.state().0)
}

fn word_state(word: &str) -> State {
    match word {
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

/// The box a leg's `to` names (#198): a Dante device, a video node, or
/// another service by its id or (when only one has it) its app; the names'
/// case aside. Never the leg's own service, never a leg's own box.
pub fn leg_target(g: &Graph, services: &[Service], from: usize, to: &str) -> Option<usize> {
    let by_app = || {
        let mut named = services
            .iter()
            .filter(|s| s.app.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(to)));
        match (named.next(), named.next()) {
            (Some(s), None) => map::service_node_of(g, &s.id),
            _ => None,
        }
    };
    map::node_of(g, to)
        .or_else(|| map::video_node_of(g, to))
        .or_else(|| map::service_node_of(g, to))
        .or_else(by_app)
        .filter(|&i| i != from)
}

/// A leg's state, on the Map and in its service's panel alike: its own
/// health as the service says it; a tally lamp on a weak WiFi (#265,
/// [`Lamp::weak`]; `lamps` is its service's [`Service::lamps`], none while
/// it does not answer) at least warn, with its signal in its words.
pub fn leg_state(lamps: &[Lamp], l: &Link) -> (State, Option<String>) {
    let state = word_state(l.state());
    match lamps.iter().find(|x| x.id == l.id).and_then(Lamp::weak) {
        Some(dbm) => (state.max(State::Warn), Some(crate::lamps::weak_words(dbm))),
        // A leg in trouble says why in the service's own words (owner
        // 16.12.2026: a red line with only its latency said nothing).
        None if state >= State::Warn => (state, l.problems.first().cloned()),
        None => (state, None),
    }
}

/// Every service's legs in trouble with their words, worst first, for the
/// strip's connections tile: (the leg's end, its words, its state).
pub fn leg_troubles(
    services: &[Service],
    _video: Option<&VideoReport>,
) -> Vec<(String, String, State)> {
    let mut out: Vec<(String, String, State)> = services
        .iter()
        .flat_map(|s| {
            let lamps = s.lamps().unwrap_or_default();
            s.links()
                .into_iter()
                .filter_map(move |l| {
                    let (state, words) = leg_state(&lamps, &l);
                    (state >= State::Warn).then(|| {
                        (
                            l.to.clone(),
                            words.unwrap_or_else(|| l.state().to_owned()),
                            state,
                        )
                    })
                })
                .collect::<Vec<_>>()
        })
        .collect();
    out.sort_by_key(|l| std::cmp::Reverse(l.2));
    out
}

/// One service's legs into the graph: a line from its box (`from`) to what
/// each reaches, else to a small box of the leg's own under the service
/// (one per name: two legs to one phone share it). Coloured by the leg's
/// state ([`leg_state`]), an arrow per way; drawn like every other line,
/// labelled with its latency when the service names it (#213) and no style
/// of its kind: the kind leads its hover (#206, owner 7.12.2026). A weak
/// lamp's words are also its label (#265).
fn with_legs(
    g: &mut Graph,
    services: &[Service],
    _video: Option<&VideoReport>,
    s: &Service,
    from: usize,
) {
    let lamps = s.lamps().unwrap_or_default();
    for l in s.links() {
        let (to, own) = match leg_target(g, services, from, &l.to) {
            Some(i) => (i, false),
            None => (own_box(g, from, &l), true),
        };
        let (state, weak) = leg_state(&lamps, &l);
        // A camera's JPEG XS leg (#289, vstack#98) and the strih's receive
        // record of the same link are one line: the receiver's, which alone
        // sees what arrived, the worse state on it, the sender's words.
        if !own && let Some(k) = jxs_line(g, s, from, to, &l) {
            let e = &mut g.edges[k];
            if state > e.state {
                e.state = state;
                e.trouble = weak.clone().or_else(|| e.trouble.clone());
            }
            if !l.detail.is_empty() {
                e.title.push_str(&format!(" · sender: {}", l.detail));
            }
            continue;
        }
        if own && state >= State::Warn {
            // What the leg reaches has a box of its own (a sound card, a
            // screen): it is down with its leg, in its words (owner
            // 16.12.2026: "aby to bolo vidiet ze to zariadenie je down").
            // Two legs to one name share the box: the worst wins, and at
            // the same state a leg's words beat a bare state word.
            let n = &mut g.nodes[to];
            let bare = n.lines[0] == state.class();
            if n.health.is_none_or(|h| h < state)
                || (n.health == Some(state) && bare && weak.is_some())
            {
                n.health = Some(state);
                n.lines[0] = weak.clone().unwrap_or_else(|| state.class().to_owned());
            }
        }
        g.edges.push(Edge {
            sel: Sel::Leg {
                service: s.id.clone(),
                id: l.id.clone(),
            },
            from,
            to,
            state,
            // Its latency when the service names it (#213: every line
            // carries its latency when it is known); else no label.
            label: l.latency_us.map_or_else(String::new, map::ms_short),
            lost: None,
            title: l.title(),
            weight: (0, 0),
            uncarried: 0,
            leg: Some(LegLine {
                kind: l.kind.clone(),
                arrows: l.arrows(),
            }),
            words: weak.clone(),
            more: String::new(),
            trouble: weak,
        });
    }
}

/// The video line a camera's JPEG XS leg is (#289): the strih's in record
/// from the leg's camera (the service's machine, else the box it hangs
/// from) to the box the leg reaches.
fn jxs_line(g: &Graph, s: &Service, from: usize, to: usize, l: &Link) -> Option<usize> {
    if !l.kind.eq_ignore_ascii_case("jpeg-xs") {
        return None;
    }
    let camera = |i: usize| {
        g.nodes[from].of == Some(i)
            || s.machine
                .as_ref()
                .is_some_and(|m| g.nodes[i].name.eq_ignore_ascii_case(&m.name))
    };
    g.edges
        .iter()
        .position(|e| matches!(e.sel, Sel::Video { .. }) && e.to == to && camera(e.from))
}

/// The leg's own box under its service, made when missing.
fn own_box(g: &mut Graph, service: usize, l: &Link) -> usize {
    if let Some(i) = g.nodes.iter().position(|n| {
        n.kind == NodeKind::Leg && n.of == Some(service) && n.name.eq_ignore_ascii_case(&l.to)
    }) {
        return i;
    }
    g.nodes.push(Node {
        of: Some(service),
        ..Node::new(l.to.clone(), NodeKind::Leg, [String::new(), String::new()])
    });
    g.nodes.len() - 1
}

/// Every service into the graph: its box (its name is its id), under its
/// host's box when there is one, its lines the app and version and its
/// first problem (or why it says nothing); then every service's legs, once
/// all the boxes a leg may reach are there.
pub fn with_services(
    g: &mut Graph,
    services: &[Service],
    d: &Devices,
    video: Option<&VideoReport>,
) {
    for s in services {
        let of = host_box(g, &s.host, d);
        let app = match (&s.app, &s.version) {
            (Some(a), Some(v)) => format!("{a} {v}"),
            (Some(a), None) => a.clone(),
            _ => "service".to_owned(),
        };
        // Contract v2 (#260): switched off, or not answering. An off one
        // that is fine says "off" on its second line, as its row does.
        let off = s.off() && !s.unreachable();
        let (state, words) = s.state();
        let second = if off && state == "ok" {
            "off".to_owned()
        } else {
            words
        };
        g.nodes.push(Node {
            health: Some(state_of(s)),
            app: s.app.clone(),
            of,
            off,
            unreachable: s.unreachable(),
            ..Node::new(s.id.clone(), NodeKind::Service, [app, second])
        });
    }
    for s in services {
        if let Some(from) = map::service_node_of(g, &s.id) {
            with_legs(g, services, video, s, from);
        }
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
        g.nodes.push(Node::new(
            "cambox2",
            NodeKind::Video,
            ["video · cambox".into(), String::new()],
        ));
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
        with_services(&mut g, &services, &d, None);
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
            None,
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
        // A service that is no intercom is the Video view's (#213), never
        // the Audio one's, wherever its host stands.
        for id in ["10.9.9.9:1", "10.0.7.21:9000"] {
            let sel = Sel::Service { id: id.into() };
            assert!(map::has(&map::only(&g, map::Layer::Video), &sel), "{id}");
            assert!(!map::has(&map::only(&g, map::Layer::Audio), &sel), "{id}");
        }
    }

    #[test]
    fn a_service_in_trouble_stays_bright_with_problems_only_and_a_chosen_one_is_marked() {
        let (mut g, d) = graph();
        with_services(
            &mut g,
            &[svc("10.9.9.9:1", "bad"), svc("10.9.9.8:1", "ok")],
            &d,
            None,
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
        // Ok is no colour of its own (#213): only trouble colours a frame.
        assert!(
            svg.contains(
                r#"<g class="node service sel calm" data-testid="map-node" data-node="10.9.9.8:1""#
            ),
            "{svg}"
        );
    }

    /// The intercom's hub at the stage box's address, with its legs.
    fn hub(links: serde_json::Value) -> Service {
        let mut s = svc("10.0.7.21:8790", "ok");
        s.app = Some("intercom".into());
        s.status = serde_json::json!({"app": "intercom", "health": "ok", "links": links});
        s
    }

    /// A vcapture status (vstack 1.9.8): its camera's JPEG XS leg.
    fn vcapture(id: &str, machine: &str, links: serde_json::Value) -> Service {
        let mut s = svc(id, "ok");
        s.app = Some("vcapture".into());
        s.machine = Some(dcontroller_api::service::ServiceMachine {
            name: machine.into(),
            addresses: vec![id.rsplit_once(':').unwrap().0.into()],
        });
        s.status = serde_json::json!({"app": "vcapture", "health": "ok", "links": links});
        s
    }

    #[test]
    fn a_cameras_jpeg_xs_leg_and_the_strihs_receive_record_are_one_line() {
        // #289 (vstack#98): vcapture's leg and the strih's in record of the
        // same camera -> strih link merge; the worse state wins; the
        // sender's detail and problem are said on the one line.
        use dcontroller_api::{VideoConn, VideoNode, VideoReport};
        let node = |name: &str, kind: &str| VideoNode {
            name: name.into(),
            kind: kind.into(),
            ..VideoNode::default()
        };
        let input = |cam: &str| VideoConn {
            id: format!("jxs:strih-snv:JXS {cam} src"),
            node: "strih-snv".into(),
            sink: "strih-snv".into(),
            sink_input: format!("JXS {cam} src"),
            source: cam.into(),
            kind: "jxs".into(),
            direction: "in".into(),
            latency_ms: Some(70.0),
            ..VideoConn::default()
        };
        let v = VideoReport {
            nodes: vec![
                node("cam2", "cambox"),
                node("cam3", "cambox"),
                node("cam5", "cambox"),
                node("strih-snv", "obs"),
            ],
            connections: vec![input("cam2"), input("cam3")],
            ..VideoReport::default()
        };
        let d = Devices::default();
        let mut g = map::build(&d, None, map::Span::default());
        map::with_video(&mut g, &v, map::Span::H1);
        let leg = |health: &str, problems: &[&str]| {
            serde_json::json!([{"id": "jxs", "to": "strih-snv", "kind": "jpeg-xs",
                "direction": "up", "health": health, "problems": problems,
                "detail": "4 bpp (cap 4) · 30.0 fps · lost 0/5 s"}])
        };
        let services = [
            vcapture(
                "10.77.9.62:8896",
                "cam2",
                leg("warn", &["the receiver caps the link at 4 bpp"]),
            ),
            // A camera on the older program: no leg.
            vcapture("10.77.9.63:8896", "cam3", serde_json::json!([])),
            // A leg the strih does not report: drawn on its own.
            vcapture("10.77.9.65:8896", "cam5", leg("ok", &[])),
        ];
        with_services(&mut g, &services, &d, None);
        let video = |cam: &str| {
            g.edges
                .iter()
                .find(|e| {
                    e.sel
                        == Sel::Video {
                            id: format!("jxs:strih-snv:JXS {cam} src"),
                        }
                })
                .unwrap()
        };
        let legs_of = |id: &str| {
            g.edges
                .iter()
                .filter(|e| matches!(&e.sel, Sel::Leg { service, .. } if service == id))
                .count()
        };
        // cam2: one line, the leg's warning on it, its detail in the hover.
        assert_eq!(legs_of("10.77.9.62:8896"), 0);
        let cam2 = video("cam2");
        assert_eq!(cam2.state, State::Warn);
        assert_eq!(
            cam2.trouble.as_deref(),
            Some("the receiver caps the link at 4 bpp")
        );
        assert!(
            cam2.title.contains("4 bpp (cap 4) · 30.0 fps · lost 0/5 s"),
            "{}",
            cam2.title
        );
        // cam3: as before.
        assert_eq!(video("cam3").state, State::Ok);
        assert!(!video("cam3").title.contains("cap 4"));
        // cam5: the leg itself, to the strih.
        assert_eq!(legs_of("10.77.9.65:8896"), 1);
        // A worse receive record keeps its own state and words.
        let mut g2 = map::build(&d, None, map::Span::default());
        map::with_video(&mut g2, &v, map::Span::H1);
        let k2 = g2
            .edges
            .iter()
            .position(|e| {
                e.sel
                    == Sel::Video {
                        id: "jxs:strih-snv:JXS cam2 src".into(),
                    }
            })
            .unwrap();
        g2.edges[k2].state = State::Bad;
        g2.edges[k2].trouble = Some("12 damaged".into());
        with_services(&mut g2, &services, &d, None);
        let e = &g2.edges[k2];
        assert_eq!(
            (e.state, e.trouble.as_deref()),
            (State::Bad, Some("12 damaged"))
        );
        assert!(e.title.contains("cap 4"), "{}", e.title);
    }

    #[test]
    fn a_leg_reaches_the_box_the_map_knows_else_one_of_its_own() {
        let (mut g, d) = graph();
        let links = serde_json::json!([
            {"id": "desk", "to": "STAGE-IO", "kind": "dante", "direction": "both", "health": "ok"},
            {"id": "cam2", "to": "cambox2", "kind": "vban", "direction": "both", "health": "warn",
                "detail": "48 kHz · 12 ms", "problems": ["loss 2%"]},
            {"id": "screen", "to": "vdisplay", "kind": "hdmi", "direction": "down", "health": "bad"},
            {"id": "ana", "to": "phone-ana", "kind": "webrtc", "direction": "up", "health": "ok"},
            {"id": "ana2", "to": "phone-ana", "kind": "webrtc", "direction": "up"},
            {"id": "self", "to": "intercom", "kind": "alsa"}
        ]);
        let display = svc("10.9.9.9:8790", "ok");
        let services = [hub(links), display];
        with_services(&mut g, &services, &d, None);
        let from = map::service_node_of(&g, "10.0.7.21:8790").unwrap();
        let leg = |id: &str| {
            g.edges
                .iter()
                .find(|e| {
                    e.sel
                        == Sel::Leg {
                            service: "10.0.7.21:8790".into(),
                            id: id.into(),
                        }
                })
                .unwrap()
        };
        let name = |i: usize| (g.nodes[i].name.as_str(), g.nodes[i].kind);
        assert_eq!(
            name(leg("desk").to),
            ("stage-io", NodeKind::Device),
            "a Dante device, case aside"
        );
        assert_eq!(
            name(leg("cam2").to),
            ("cambox2", NodeKind::Video),
            "a video node"
        );
        assert_eq!(
            name(leg("screen").to),
            ("10.9.9.9:8790", NodeKind::Service),
            "another service by its app"
        );
        assert_eq!(
            name(leg("ana").to),
            ("phone-ana", NodeKind::Leg),
            "a free label: a box of its own"
        );
        assert_eq!(
            leg("ana").to,
            leg("ana2").to,
            "two legs to one phone share its box"
        );
        assert_eq!(g.nodes[leg("ana").to].of, Some(from), "under its service");
        // Its own app is itself: never a line to its own box.
        assert_eq!(name(leg("self").to), ("intercom", NodeKind::Leg));
        assert!(
            g.edges
                .iter()
                .filter(|e| e.leg.is_some())
                .all(|e| e.from == from)
        );
        // Coloured by the leg's own health, never the service's.
        assert_eq!(leg("cam2").state, State::Warn);
        assert_eq!(leg("screen").state, State::Bad);
        assert_eq!(leg("ana2").state, State::Unknown);
        // No transport tag on the line (#206, owner 7.12.2026): its kind
        // goes first in its hover, before its values and problems.
        assert_eq!(leg("cam2").title, "vban\n48 kHz · 12 ms\nloss 2%");
        assert_eq!(leg("desk").title, "dante");
        assert!(
            g.edges
                .iter()
                .filter(|e| e.leg.is_some())
                .all(|e| e.label.is_empty())
        );
        assert_eq!(leg("ana").leg.as_ref().unwrap().arrows, (true, false));
        assert_eq!(leg("screen").leg.as_ref().unwrap().arrows, (false, true));
        assert_eq!(leg("self").leg.as_ref().unwrap().kind, "alsa");
        // A service with no links draws no leg.
        let (mut g2, d2) = graph();
        with_services(&mut g2, &[svc("10.9.9.9:8790", "warn")], &d2, None);
        assert!(g2.edges.iter().all(|e| e.leg.is_none()));
    }

    #[test]
    fn the_intercom_view_keeps_a_hub_that_names_itself_intercom_hub() {
        // A live hub (intercom v1.9.50) reports `app: "intercom-hub"`
        // (#198): its box and legs are the view.
        let (mut g, d) = graph();
        let links = serde_json::json!([
            {"id": "cam2", "to": "cambox2", "kind": "vban", "direction": "both", "health": "ok"}
        ]);
        let mut h = hub(links);
        h.app = Some("intercom-hub".into());
        h.status["app"] = serde_json::json!("intercom-hub");
        with_services(&mut g, &[h], &d, None);
        let ic = map::only(&g, map::Layer::Intercom);
        let names: Vec<&str> = ic.nodes.iter().map(|n| n.name.as_str()).collect();
        assert!(names.contains(&"10.0.7.21:8790"), "{names:?}");
        assert!(names.contains(&"cambox2"), "{names:?}");
        assert_eq!(ic.edges.len(), 1);
        assert!(ic.edges.iter().all(|e| e.leg.is_some()));
        // Another app is still left out.
        let (mut g2, d2) = graph();
        let mut other = hub(serde_json::json!([{"id": "x", "to": "cambox2", "kind": "vban"}]));
        other.app = Some("vdisplay".into());
        with_services(&mut g2, &[other], &d2, None);
        assert!(map::only(&g2, map::Layer::Intercom).edges.is_empty());
    }

    #[test]
    fn a_legs_own_box_is_down_only_with_a_leg_in_trouble_and_a_shared_one_takes_the_worst_words() {
        let (mut g, d) = graph();
        let links = serde_json::json!([
            {"id": "screen", "to": "tv", "kind": "hdmi", "direction": "down", "health": "ok",
                "problems": ["stale"]},
            {"id": "a", "to": "card", "kind": "alsa", "direction": "both", "health": "bad"},
            {"id": "b", "to": "card", "kind": "alsa", "direction": "both", "health": "bad",
                "problems": ["card MGXU is not on the box"]},
            {"id": "c", "to": "card", "kind": "alsa", "direction": "both", "health": "warn",
                "problems": ["late"]}
        ]);
        let mut h = hub(links);
        h.id = "10.0.7.99:8790".into();
        h.host = "10.0.7.99".into();
        with_services(&mut g, &[h], &d, None);
        let node = |name: &str| g.nodes.iter().find(|n| n.name == name).unwrap();
        // An ok leg's box: no state, no words, whatever its leg lists.
        assert_eq!(node("tv").health, None);
        assert_eq!(node("tv").lines[0], "");
        // The shared box: the worst state, the words of the bad leg that
        // has them (not the first one's bare word, not the warn's).
        assert_eq!(node("card").health, Some(State::Bad));
        assert_eq!(node("card").lines[0], "card MGXU is not on the box");
        let card = g.nodes.iter().position(|n| n.name == "card").unwrap();
        assert_eq!(
            map::node_state(&g, card),
            (State::Bad, "card MGXU is not on the box".to_owned())
        );
    }

    #[test]
    fn the_intercom_view_keeps_the_intercom_its_legs_and_what_they_reach() {
        let (mut g, d) = graph();
        let links = serde_json::json!([
            {"id": "cam2", "to": "cambox2", "kind": "vban", "direction": "both", "health": "ok"},
            {"id": "ana", "to": "phone-ana", "kind": "webrtc", "direction": "up", "health": "bad",
                "detail": "opus 32 kbit/s", "problems": ["no packets for 4 s"]}
        ]);
        // The hub at a host that is no box: it stands alone.
        let mut h = hub(links);
        h.id = "10.0.7.99:8790".into();
        h.host = "10.0.7.99".into();
        let other = svc("10.0.7.21:9000", "ok");
        with_services(&mut g, &[h, other], &d, None);
        let ic = map::only(&g, map::Layer::Intercom);
        let names: Vec<&str> = ic.nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["cambox2", "10.0.7.99:8790", "phone-ana"]);
        assert_eq!(ic.edges.len(), 2);
        assert!(ic.edges.iter().all(|e| e.leg.is_some()));
        let phone = ic.nodes.iter().position(|n| n.name == "phone-ana").unwrap();
        assert_eq!(ic.nodes[phone].of, Some(1), "under its service, re-indexed");
        // The intercom's legs are the Intercom view's only.
        for layer in [map::Layer::Audio, map::Layer::Video] {
            let v = map::only(&g, layer);
            assert!(v.edges.iter().all(|e| e.leg.is_none()), "{layer:?}");
            assert!(v.nodes.iter().all(|n| n.kind != NodeKind::Leg), "{layer:?}");
        }
        // Drawn like any line (#206): its colour, its arrow at the hub's end,
        // its hover with its kind first; no style of its kind; the phone's
        // box chooses its leg.
        let p = map::layout(&ic);
        assert!(p.nodes[phone].y > p.nodes[1].y, "the phone under its hub");
        assert_eq!(p.nodes[phone].x, p.nodes[1].x);
        let svg = map::svg(&ic, &p, None);
        assert!(
            svg.contains(r##"<g class="edge bad leg" data-testid="map-edge" data-edge="#map/leg/10.0.7.99%3A8790/ana" data-from="10.0.7.99:8790" data-to="phone-ana" data-state="bad" data-kind="webrtc" data-direction="up"><path class="line" d=""##),
            "{svg}"
        );
        assert!(
            svg.contains(r#"marker-start="url(#map-arrow-start-bad)"/>"#),
            "{svg}"
        );
        assert!(
            svg.contains("<title>webrtc\nopus 32 kbit/s\nno packets for 4 s</title>"),
            "{svg}"
        );
        // No style of its kind; in trouble its label says why in the
        // service's words (owner 16.12.2026), in the trouble's colour.
        assert!(
            !svg.contains("leg-webrtc") && !svg.contains("leg-vban"),
            "{svg}"
        );
        // What the bad leg reaches, in a box of its own, is down with it
        // and says why (owner 16.12.2026).
        assert!(
            svg.contains(r#"<g class="node leg bad" data-testid="map-node" data-node="phone-ana""#),
            "{svg}"
        );
        assert!(
            svg.contains(r#"data-testid="map-node-leg-down""#)
                && svg.contains(r#">no packets for 4 s</text>"#)
                && svg.contains("<title>phone-ana: no packets for 4 s</title>"),
            "{svg}"
        );
        // The ok leg's box (cambox2 is a video node here) stays as it was.
        assert_eq!(svg.matches("map-node-leg-down").count(), 1, "{svg}");
        assert!(
            svg.contains(r#"<tspan class="trouble bad">no packets for 4 s</tspan>"#),
            "{svg}"
        );
        assert!(
            svg.contains(r#"data-direction="both"><path class="line""#)
                && svg.contains(
                    r#"marker-start="url(#map-arrow-start-ok)" marker-end="url(#map-arrow-ok)"/>"#
                ),
            "{svg}"
        );
        assert!(
            svg.contains(r##"<g class="node leg bad" data-testid="map-node" data-node="phone-ana" data-edge="#map/leg/10.0.7.99%3A8790/ana""##),
            "{svg}"
        );
        // A leg chosen is in the Intercom view, and only there; it names no
        // view of its own (#213: a service's legs go where it goes).
        let sel = Sel::Leg {
            service: "10.0.7.99:8790".into(),
            id: "ana".into(),
        };
        assert!(map::has(&ic, &sel));
        assert!(!map::has(&map::only(&g, map::Layer::Audio), &sel));
        assert_eq!(map::Layer::of(&sel), None);
    }

    #[test]
    fn the_style_sheet_has_no_look_per_kind_of_leg() {
        // Owner 7.12.2026 (#206): no transport line styles; a leg is drawn
        // like every other line, its colour its state.
        let css = include_str!("../public/style.css");
        assert!(!css.contains(".leg-"), "a look per kind of leg");
        assert!(!css.contains(".edge.leg "), "a look for legs alone");
    }

    #[test]
    fn a_service_under_its_host_keeps_its_legs_under_it_in_its_column() {
        let (mut g, d) = graph();
        let links = serde_json::json!([
            {"id": "a", "to": "phone-a", "kind": "webrtc", "direction": "up", "health": "ok"},
            {"id": "desk", "to": "stage-io", "kind": "dante", "direction": "both", "health": "ok"}
        ]);
        with_services(&mut g, &[hub(links)], &d, None);
        let ic = map::only(&g, map::Layer::Intercom);
        let at = |n: &str| ic.nodes.iter().position(|x| x.name == n).unwrap();
        let p = map::layout(&ic);
        let (dev, hub, phone) = (at("stage-io"), at("10.0.7.21:8790"), at("phone-a"));
        assert_eq!(ic.nodes[hub].of, Some(dev), "its host is a leg's end: kept");
        assert!(p.nodes[dev].y < p.nodes[hub].y && p.nodes[hub].y < p.nodes[phone].y);
        assert_eq!(p.nodes[phone].x, p.nodes[dev].x);
        assert!(
            p.nodes[phone].h < p.nodes[hub].h,
            "a leg's own box is small"
        );
    }

    #[test]
    fn a_bad_leg_is_never_the_rigs_worst_connection() {
        let (mut g, d) = graph();
        let links = serde_json::json!([
            {"id": "ana", "to": "phone-ana", "kind": "webrtc", "direction": "up", "health": "bad"}
        ]);
        g.edges.push(Edge {
            sel: Sel::Link {
                from: "stage-io".into(),
                to: "cambox2".into(),
            },
            from: 0,
            to: 1,
            state: State::Warn,
            label: String::new(),
            lost: None,
            title: String::new(),
            weight: (0, 0),
            uncarried: 0,
            leg: None,
            words: None,
            more: String::new(),
            trouble: None,
        });
        with_services(&mut g, &[hub(links)], &d, None);
        assert!(
            map::worst(&g).unwrap().leg.is_some(),
            "the bad leg is worse"
        );
        assert!(matches!(
            map::worst_connection(&g).unwrap().sel,
            Sel::Link { .. }
        ));
        // Only legs: no connection of the rig's.
        let (mut g2, d2) = graph();
        with_services(
            &mut g2,
            &[hub(serde_json::json!([{"to": "phone-b", "health": "bad"}]))],
            &d2,
            None,
        );
        assert_eq!(map::worst_connection(&g2), None);
    }

    #[test]
    fn a_leg_selection_round_trips_through_the_hash() {
        let sel = Sel::Leg {
            service: "hub:8790".into(),
            id: "cam 1".into(),
        };
        assert_eq!(sel.hash(), "#map/leg/hub%3A8790/cam%201");
        assert_eq!(Sel::from_hash(&sel.hash()), Some(sel.clone()));
        assert_eq!(sel.device(), None);
        assert!(sel.same(&Sel::Leg {
            service: "HUB:8790".into(),
            id: "cam 1".into()
        }));
        assert!(!sel.same(&Sel::Leg {
            service: "hub:8790".into(),
            id: "cam 2".into()
        }));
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

#[cfg(test)]
mod leg_words {
    use super::*;

    fn link(id: &str, health: &str, problems: &[&str]) -> Link {
        Link {
            id: id.into(),
            to: id.into(),
            kind: "alsa".into(),
            direction: "both".into(),
            health: Some(health.into()),
            problems: problems.iter().map(|p| (*p).to_owned()).collect(),
            detail: String::new(),
            latency_us: None,
        }
    }

    #[test]
    fn a_leg_in_trouble_says_its_first_problem_an_ok_leg_says_nothing() {
        let bad = link("cutters", "bad", &["card MGXU is not on the box", "second"]);
        assert_eq!(
            leg_state(&[], &bad),
            (State::Bad, Some("card MGXU is not on the box".to_owned()))
        );
        let warn = link("phone", "warn", &["late"]);
        assert_eq!(
            leg_state(&[], &warn),
            (State::Warn, Some("late".to_owned()))
        );
        // Trouble with no words of the service's: no words.
        assert_eq!(leg_state(&[], &link("x", "bad", &[])), (State::Bad, None));
        // A healthy leg says nothing, whatever it lists.
        assert_eq!(
            leg_state(&[], &link("desk", "ok", &["stale"])),
            (State::Ok, None)
        );
    }
}
