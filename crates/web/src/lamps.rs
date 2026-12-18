//! A camera's tally light on the Map (#265, tally#1, owner 8.12.2026:
//! "tam kde budu pripojene priamo do camboxu cez usb tak wifi bude len
//! fallback"): every light of a camera that has a cambox runs on that
//! cambox's USB at an event; WiFi is for the hand cameras with no cambox.
//! Only dcontroller knows both halves: the cameras with a cambox (the
//! video node list, kind [`CAMBOX`]) and the lamps a tally service reports
//! ([`Service::lamps`]). A camera with a cambox whose light is on WiFi, or
//! that has no light at all while a tally service answers, warns on its
//! box ([`with_lamps`], through `views::node_state` like every box's
//! trouble) and in the strip's connections tile; a lamp on a weak WiFi
//! warns on its leg ([`weak_words`], `services::with_legs`). No tally
//! service answering is unknown, never a fault. Pure, so it is tested on
//! the host.

use dcontroller_api::VideoReport;
use dcontroller_api::service::{Lamp, Service};

use crate::map::{Graph, NodeKind};

/// The video node kind of a camera with a cambox (camera-box's node list).
pub const CAMBOX: &str = "cambox";

/// The box's hover for a light that is not on its cambox (#192: the
/// explanation goes in a hover, the box says only the state).
pub const LAMP_HOVER: &str = "Plug the light into its cambox's USB; WiFi is for hand cameras";

/// What is wrong with a cambox camera's tally light.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    /// A light for it runs on WiFi: one says so, even beside one on its
    /// cambox's USB; or only old lights that name no driver are there.
    Wifi,
    /// No light for it is connected.
    Missing,
}

impl Trouble {
    /// Its words on the box, in its panel and in the strip: short enough
    /// for a machine's row (`machines::said`, 20 characters).
    pub fn words(self) -> &'static str {
        match self {
            Trouble::Wifi => "tally light on WiFi",
            Trouble::Missing => "no tally light",
        }
    }

    /// Its key on the drawing (`data-lamp`): `wifi` or `none`.
    pub fn key(self) -> &'static str {
        match self {
            Trouble::Wifi => "wifi",
            Trouble::Missing => "none",
        }
    }
}

/// Every camera with a cambox in the node list (`v`, the layout on this
/// box; one left out of the Map, #182, is none) whose lights are not all on
/// its cambox, by its name as the list writes it, in the list's order (its
/// lamps: those a tally service reports with its `to`, the case aside, the
/// name the lamp's leg ends at): none at all ([`Trouble::Missing`]); one
/// that says `wifi`, even beside one on the cambox's USB (every light of
/// such a camera runs on its USB, tally#1); or only old lights that name no
/// driver (they reach the service over WiFi, [`Lamp::on_wifi`]). An old
/// light beside the cambox's own is unknown, no fault: it may be the one on
/// the USB until the cambox updates it. A camera whose light may run on
/// WiFi (the box's `tally_wifi`, #292: cam1, cam3, cam4) warns only with
/// no light at all. Nothing while no tally service answers
/// ([`Service::lamps`] `None`): unknown is no fault.
pub fn troubles(v: &VideoReport, services: &[Service]) -> Vec<(String, Trouble)> {
    let known: Vec<Vec<Lamp>> = services.iter().filter_map(Service::lamps).collect();
    if known.is_empty() {
        return Vec::new();
    }
    let lamps: Vec<&Lamp> = known.iter().flatten().collect();
    v.nodes
        .iter()
        .filter(|n| n.kind == CAMBOX && !v.left_out(&n.name))
        .filter_map(|n| {
            let mine: Vec<&Lamp> = lamps
                .iter()
                .copied()
                .filter(|l| l.to.eq_ignore_ascii_case(&n.name))
                .collect();
            if mine.is_empty() {
                Some((n.name.clone(), Trouble::Missing))
            } else if v.wifi_tally(&n.name) {
                // Its light may run on WiFi (#292, the box's `tally_wifi`).
                None
            } else if mine.iter().any(|l| l.says_wifi()) {
                Some((n.name.clone(), Trouble::Wifi))
            } else if mine.iter().any(|l| l.on_cambox()) {
                None
            } else {
                Some((n.name.clone(), Trouble::Wifi))
            }
        })
        .collect()
}

/// Each trouble on its camera's box (`Node.lamp`): the box of its name, a
/// video node or a Dante device of that name, as its capture is put there
/// (`map::with_video`); never a leg's own box or an ASIO side. A camera
/// with no box on the Map (no line drawn to it) still counts in the strip.
pub fn with_lamps(g: &mut Graph, troubles: &[(String, Trouble)]) {
    for (name, t) in troubles {
        if let Some(b) = g.nodes.iter_mut().find(|b| {
            matches!(b.kind, NodeKind::Device | NodeKind::Video)
                && b.name.eq_ignore_ascii_case(name)
        }) {
            b.lamp = Some(*t);
        }
    }
}

/// The strip's words for the cameras' lights (#265): each kind of trouble
/// with every camera it has, WiFi first (`tally light on WiFi: cam3, cam5 ·
/// no tally light: cam7`); `None` for none.
pub fn tile_words(troubles: &[(String, Trouble)]) -> Option<String> {
    let said: Vec<String> = [Trouble::Wifi, Trouble::Missing]
        .into_iter()
        .filter_map(|kind| {
            let names: Vec<&str> = troubles
                .iter()
                .filter(|(_, t)| *t == kind)
                .map(|(n, _)| n.as_str())
                .collect();
            (!names.is_empty()).then(|| format!("{}: {}", kind.words(), names.join(", ")))
        })
        .collect();
    (!said.is_empty()).then(|| said.join(" · "))
}

/// A box's hover (`title`, what the pointer shows over it): its own, then
/// [`LAMP_HOVER`] on a line of its own while its camera's light is not on
/// its cambox (#265, #192: the action in a hover, never on the page).
pub fn with_hover(n: &crate::map::Node, hover: String) -> String {
    match n.lamp {
        Some(_) => format!("{hover}\n{LAMP_HOVER}"),
        None => hover,
    }
}

/// The hover of box `i`'s state in its panel (`map-state`): the action
/// while its camera's light, or a light of one of its rows (a machine's
/// head says its rows' troubles, #260), is not on its cambox; else none.
pub fn state_hover(g: &Graph, i: usize) -> Option<&'static str> {
    let rows = match g.nodes[i].kind {
        NodeKind::Machine => crate::map::rows_of(g, i),
        _ => Vec::new(),
    };
    std::iter::once(i)
        .chain(rows)
        .any(|b| g.nodes[b].lamp.is_some())
        .then_some(LAMP_HOVER)
}

/// A lamp leg's words while its WiFi is weak ([`Lamp::weak`]): its panel
/// chip and its Map label, with the light's own signal.
pub fn weak_words(dbm: i64) -> String {
    format!("weak WiFi {dbm} dBm")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::{self, Sel, State};
    use dcontroller_api::service::Service;
    use dcontroller_api::{Devices, VideoConn, VideoNode, VideoReport};
    use serde_json::{Value, json};

    /// The layout: cam3 and cam7 with a cambox, both feeding the strih, a
    /// hand camera (cam9) has none; cam4's cambox is left out of the Map.
    fn video() -> VideoReport {
        let node = |name: &str, kind: &str| VideoNode {
            name: name.into(),
            kind: kind.into(),
            ..VideoNode::default()
        };
        let conn = |source: &str| VideoConn {
            id: format!("jxs:{source}->strih"),
            node: "strih".into(),
            source: source.into(),
            sink: "strih".into(),
            kind: "jxs".into(),
            direction: "in".into(),
            ..VideoConn::default()
        };
        VideoReport {
            nodes: vec![
                node("cam3", "cambox"),
                node("cam7", "cambox"),
                node("cam4", "cambox"),
                node("strih", "obs"),
            ],
            connections: vec![conn("cam3"), conn("cam7")],
            left_out: vec!["CAM4".into()],
            ..VideoReport::default()
        }
    }

    /// strih-tally answering with `links` (tally v0.1.2's lamp shape).
    fn tally(links: Value) -> Service {
        Service {
            id: "10.77.9.22:9240".into(),
            host: "10.77.9.22".into(),
            app: Some("strih-tally".into()),
            health: Some("ok".into()),
            status: json!({"app": "strih-tally", "health": "ok", "problems": [],
                "set_number": "send the text `SET-ID-OF <A-Z> <1-99>` ...", "links": links}),
            ..Service::default()
        }
    }

    fn lamp(id: &str, to: &str, by: Option<&str>, rssi: Option<i64>) -> Value {
        json!({"id": id, "to": to, "kind": "tally", "direction": "down", "health": "ok",
            "detail": "off", "driven_by": by, "rssi_dbm": rssi})
    }

    #[test]
    fn a_cambox_camera_whose_light_is_on_wifi_warns_and_one_on_its_usb_does_not() {
        let s = tally(json!([
            lamp("ESP-412110-3", "cam3", Some("wifi"), Some(-62)),
            lamp("CAM7-usb", "cam7", Some("cambox"), None),
            lamp("ESP-DE3852-7", "CAM7", Some("cambox"), Some(-80)),
        ]));
        assert_eq!(
            troubles(&video(), &[s]),
            [("cam3".to_owned(), Trouble::Wifi)],
            "cam3 on WiFi warns; cam7 on its cambox, cam4 left out"
        );
        // Every light of a cambox camera runs on its USB: a second light that
        // says WiFi beside the one on the cambox (a hand light set to its
        // number) warns too.
        let beside = |second: Value| {
            let s = tally(json!([
                lamp("ESP-412110-3", "cam3", Some("cambox"), None),
                lamp("CAM7-usb", "cam7", Some("cambox"), None),
                second,
            ]));
            troubles(&video(), &[s])
        };
        assert_eq!(
            beside(lamp("ESP-HAND-7", "cam7", Some("wifi"), Some(-60))),
            [("cam7".to_owned(), Trouble::Wifi)]
        );
        // An old light naming no driver beside the cambox's own may be the
        // one on its USB until the cambox updates it: unknown, no fault.
        assert_eq!(beside(lamp("ESP-OLD-7", "cam7", None, None)), []);
    }

    #[test]
    fn a_camera_whose_light_may_run_on_wifi_warns_only_with_no_light() {
        // #292, owner 18.12.2026: cam1, cam3 and cam4 may have their light
        // on WiFi (the box's `tally_wifi`); every other camera keeps the
        // warning, and no light at all still warns.
        let mut v = video();
        v.tally_wifi = vec!["CAM3".into()];
        let s = tally(json!([
            lamp("ESP-412110-3", "cam3", Some("wifi"), Some(-62)),
            lamp("ESP-HAND-7", "cam7", Some("wifi"), Some(-60)),
        ]));
        assert_eq!(
            troubles(&v, std::slice::from_ref(&s)),
            [("cam7".to_owned(), Trouble::Wifi)]
        );
        let old = tally(json!([lamp("ESP-OLD-3", "cam3", None, None)]));
        assert_eq!(
            troubles(&v, &[old]),
            [("cam7".to_owned(), Trouble::Missing)],
            "an old light on cam3 is its WiFi way too"
        );
        let none = tally(json!([lamp("CAM7-usb", "cam7", Some("cambox"), None)]));
        assert_eq!(
            troubles(&v, &[none]),
            [("cam3".to_owned(), Trouble::Missing)],
            "no light at all warns whatever its way"
        );
    }

    #[test]
    fn a_cambox_camera_with_no_light_or_one_naming_no_driver_warns() {
        let s = tally(json!([lamp("ESP-OLD-3", "cam3", None, None)]));
        assert_eq!(
            troubles(&video(), &[s]),
            [
                ("cam3".to_owned(), Trouble::Wifi),
                ("cam7".to_owned(), Trouble::Missing)
            ]
        );
        assert_eq!(Trouble::Wifi.words(), "tally light on WiFi");
        assert_eq!(Trouble::Missing.words(), "no tally light");
        assert!(Trouble::Wifi.words().len() <= 20 && Trouble::Missing.words().len() <= 20);
    }

    #[test]
    fn a_camera_without_a_cambox_is_never_warned_for_wifi() {
        // cam9 (a hand camera behind a Teradek) has no cambox in the layout:
        // its WiFi light, even a weak one, warns no box.
        let s = tally(json!([
            lamp("ESP-9", "cam9", Some("wifi"), Some(-80)),
            lamp("CAM3-usb", "cam3", Some("cambox"), None),
            lamp("CAM7-usb", "cam7", Some("cambox"), None),
        ]));
        assert_eq!(troubles(&video(), &[s]), []);
    }

    #[test]
    fn no_tally_service_answering_warns_nothing() {
        let wifi = json!([lamp("ESP-3", "cam3", Some("wifi"), Some(-80))]);
        // None configured.
        assert_eq!(troubles(&video(), &[]), []);
        // Not answering (its last answer kept under the error), or off.
        let mut down = tally(wifi.clone());
        down.error = Some("connection refused".into());
        assert_eq!(troubles(&video(), &[down]), []);
        let mut off = tally(wifi.clone());
        off.state = Some("off".into());
        assert_eq!(troubles(&video(), &[off]), []);
        // A service that takes no tally numbers is no tally service.
        let mut other = tally(wifi.clone());
        other.status.as_object_mut().unwrap().remove("set_number");
        assert_eq!(troubles(&video(), &[other]), []);
        // One answering is enough: a second, down, changes nothing.
        let mut down = tally(json!([]));
        down.error = Some("timed out".into());
        assert_eq!(
            troubles(&video(), &[down, tally(wifi)]),
            [
                ("cam3".to_owned(), Trouble::Wifi),
                ("cam7".to_owned(), Trouble::Missing)
            ]
        );
    }

    /// The whole rig's graph as the page builds it (`mappage.rs` `all`).
    fn graph(services: &[Service]) -> Graph {
        let d = Devices::default();
        let v = video();
        let mut g = map::build(&d, None, map::Span::default());
        map::with_video(&mut g, &v, map::Span::default());
        crate::services::with_services(&mut g, services, &d, Some(&v));
        with_lamps(&mut g, &troubles(&v, services));
        g
    }

    #[test]
    fn the_warning_is_the_camera_boxs_own_state_and_its_third_line() {
        let s = tally(json!([
            lamp("ESP-3", "cam3", Some("wifi"), Some(-62)),
            lamp("CAM7-usb", "cam7", Some("cambox"), None),
        ]));
        let g = graph(&[s]);
        let cam3 = map::video_node_of(&g, "cam3").unwrap();
        let cam7 = map::video_node_of(&g, "cam7").unwrap();
        assert_eq!(g.nodes[cam3].lamp, Some(Trouble::Wifi));
        assert_eq!(g.nodes[cam7].lamp, None);
        assert_eq!(
            map::node_state(&g, cam3),
            (State::Warn, "tally light on WiFi".to_owned())
        );
        assert_eq!(map::node_state(&g, cam7), (State::Ok, "ok".to_owned()));
        assert!(map::in_trouble(&g, cam3));
        // The lamp's leg ends at the camera's box (the same name rule).
        assert!(
            g.edges
                .iter()
                .any(|e| e.to == cam3 && matches!(e.sel, Sel::Leg { .. }))
        );
        // Drawn: the box's frame in its state's colour, its third line the
        // words, the explanation in its hover; cam7 says nothing.
        let video_view = map::only(&g, map::Layer::Video);
        let svg = map::svg(&video_view, &map::layout(&video_view), None);
        assert!(
            svg.contains(r#"<g class="node video warn" data-testid="map-node" data-node="cam3""#),
            "{svg}"
        );
        assert!(
            svg.contains(r#"data-testid="map-node-lamp" data-lamp="wifi" "#),
            "{svg}"
        );
        // The action is the box's own hover (where the pointer lands), on a
        // line after its name; its third line carries no hover of its own.
        assert!(
            svg.contains(&format!(
                r##"data-node="cam3" data-place="" data-drag="cam3" data-top data-sel="#map/device/cam3"><title>cam3{}</title>"##,
                map::esc(&format!("\n{LAMP_HOVER}"))
            )),
            "{svg}"
        );
        assert!(svg.contains(">tally light on WiFi</text>"), "{svg}");
        assert_eq!(svg.matches(&map::esc(LAMP_HOVER)).count(), 1, "{svg}");
        assert!(
            svg.contains(r##"data-node="cam7" data-place="" data-drag="cam7" data-top data-sel="#map/device/cam7"><title>cam7</title>"##),
            "{svg}"
        );
        assert_eq!(svg.matches(r#"data-testid="map-node-lamp""#).count(), 1);
        // A capture loss beside it: the worse state, both said.
        let mut g2 = graph(&[tally(json!([]))]);
        let cam3 = map::video_node_of(&g2, "cam3").unwrap();
        g2.nodes[cam3].capture = Some(("capture 4 lost".into(), State::Bad));
        assert_eq!(
            map::node_state(&g2, cam3),
            (State::Bad, "capture 4 lost · no tally light".to_owned())
        );
    }

    #[test]
    fn the_strip_names_every_camera_by_its_kind_of_trouble() {
        let t = |n: &str, k| (n.to_owned(), k);
        assert_eq!(tile_words(&[]), None);
        assert_eq!(
            tile_words(&[t("cam7", Trouble::Missing)]).as_deref(),
            Some("no tally light: cam7")
        );
        assert_eq!(
            tile_words(&[
                t("cam2", Trouble::Missing),
                t("cam3", Trouble::Wifi),
                t("cam5", Trouble::Wifi),
                t("cam7", Trouble::Missing),
            ])
            .as_deref(),
            Some("tally light on WiFi: cam3, cam5 · no tally light: cam2, cam7")
        );
    }

    #[test]
    fn a_state_says_the_action_on_the_camera_and_on_its_machines_head() {
        let mut g = graph(&[tally(json!([]))]);
        let cam3 = map::video_node_of(&g, "cam3").unwrap();
        let strih = map::video_node_of(&g, "strih").unwrap();
        assert_eq!(state_hover(&g, cam3), Some(LAMP_HOVER));
        assert_eq!(state_hover(&g, strih), None);
        // cam3 a row of a machine: its head's state names the row's trouble,
        // so it gives the action too; a machine of calm rows gives none.
        let head = g.nodes.len();
        g.nodes.push(map::Node::new(
            "van",
            NodeKind::Machine,
            [String::new(), String::new()],
        ));
        g.nodes[cam3].of = Some(head);
        assert_eq!(state_hover(&g, head), Some(LAMP_HOVER));
        assert!(map::node_state(&g, head).1.contains("no tally light"));
        g.nodes[cam3].lamp = None;
        assert_eq!(state_hover(&g, head), None);
    }

    #[test]
    fn a_box_with_a_light_trouble_gives_the_action_in_its_hover_only() {
        let mut n = map::Node::new("cam3", NodeKind::Video, [String::new(), String::new()]);
        assert_eq!(with_hover(&n, "cam3".into()), "cam3");
        n.lamp = Some(Trouble::Missing);
        assert_eq!(
            with_hover(&n, "cam3 · video".into()),
            format!("cam3 · video\n{LAMP_HOVER}")
        );
        // #192: the hover is the one sentence; the words on the page are
        // short states.
        assert!(LAMP_HOVER.len() < 80);
    }

    #[test]
    fn a_weak_wifi_lamp_warns_on_its_leg_with_its_signal() {
        let s = tally(json!([
            lamp("ESP-3", "cam3", Some("wifi"), Some(-75)),
            lamp("ESP-9", "cam9", Some("wifi"), Some(-71)),
            lamp("ESP-5", "cam5", Some("wifi"), Some(-70)),
            lamp("ESP-8", "cam8", Some("wifi"), None),
            lamp("CAM7-usb", "cam7", Some("cambox"), None),
            lamp("ESP-7", "cam7", Some("cambox"), Some(-85)),
        ]));
        let g = graph(&[s]);
        let leg = |id: &str| {
            g.edges
                .iter()
                .find(|e| {
                    e.sel
                        == Sel::Leg {
                            service: "10.77.9.22:9240".into(),
                            id: id.into(),
                        }
                })
                .unwrap()
        };
        // Below -70 dBm on WiFi: warn, its signal in its words and on its
        // Map label (a hand camera's light too: the leg is the light's).
        for (id, words) in [
            ("ESP-3", "weak WiFi -75 dBm"),
            ("ESP-9", "weak WiFi -71 dBm"),
        ] {
            let e = leg(id);
            assert_eq!(e.state, State::Warn, "{id}");
            assert_eq!(e.words.as_deref(), Some(words), "{id}");
            assert_eq!(e.wrong(), Some(words), "{id}");
            assert!(e.has_text(), "{id}");
        }
        // -70 holds; no signal reported yet; a cambox's light: as the
        // service says, nothing added.
        for id in ["ESP-5", "ESP-8", "CAM7-usb", "ESP-7"] {
            let e = leg(id);
            assert_eq!(e.state, State::Ok, "{id}");
            assert_eq!((e.words.as_deref(), e.wrong()), (None, None), "{id}");
        }
        // A weak lamp the service already calls bad stays bad.
        let mut bad = lamp("ESP-3", "cam3", Some("wifi"), Some(-80));
        bad["health"] = json!("bad");
        let g = graph(&[tally(json!([bad]))]);
        let e = g.edges.iter().find(|e| e.leg.is_some()).unwrap();
        assert_eq!(
            (e.state, e.words.as_deref()),
            (State::Bad, Some("weak WiFi -80 dBm"))
        );
        // Its label on the drawing: the words in the state's colour.
        let v = map::only(&g, map::Layer::Video);
        let svg = map::svg(&v, &map::layout(&v), None);
        assert!(
            svg.contains(r#"<tspan class="trouble bad">weak WiFi -80 dBm</tspan>"#),
            "{svg}"
        );
    }

    #[test]
    fn a_lamp_of_a_service_that_does_not_answer_is_never_weak() {
        let mut s = tally(json!([lamp("ESP-3", "cam3", Some("wifi"), Some(-80))]));
        s.error = Some("connection refused".into());
        let g = graph(&[s]);
        let e = g.edges.iter().find(|e| e.leg.is_some()).unwrap();
        assert_eq!(e.words, None);
        assert_ne!(e.state, State::Warn);
        let cam3 = map::video_node_of(&g, "cam3").unwrap();
        assert_eq!(g.nodes[cam3].lamp, None);
    }

    #[test]
    fn a_trouble_finds_no_leg_box_or_asio_side_of_its_name() {
        // cam5 is in the list but feeds nothing: no box of its own; its
        // lamp's leg makes a leg box named cam5, which is never warned.
        let mut v = video();
        v.nodes.push(VideoNode {
            name: "cam5".into(),
            kind: "cambox".into(),
            ..VideoNode::default()
        });
        let s = tally(json!([lamp("ESP-5", "cam5", Some("wifi"), None)]));
        let d = Devices::default();
        let mut g = map::build(&d, None, map::Span::default());
        map::with_video(&mut g, &v, map::Span::default());
        crate::services::with_services(&mut g, std::slice::from_ref(&s), &d, Some(&v));
        let t = troubles(&v, &[s]);
        assert!(t.contains(&("cam5".to_owned(), Trouble::Wifi)), "{t:?}");
        with_lamps(&mut g, &t);
        let leg_box = g.nodes.iter().position(|n| n.name == "cam5").unwrap();
        assert_eq!(g.nodes[leg_box].kind, NodeKind::Leg);
        assert_eq!(g.nodes[leg_box].lamp, None);
    }
}
