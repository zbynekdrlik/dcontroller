//! The map's test fixtures, shared by its modules' tests.

use dcontroller_api::{Channels, Device, LinkSummary, RxChannel, Source, TxChannel};

/// A device with `tx` channels and one RX channel per entry of `rx`,
/// subscribed to channel `01` of the device it names.
pub fn dev(name: &str, tx: usize, rx: &[Option<&str>]) -> Device {
    Device {
        name: name.into(),
        channels: Some(Channels {
            tx: (1..=tx)
                .map(|c| TxChannel {
                    channel: c as u16,
                    label: format!("{c:02}"),
                })
                .collect(),
            rx: rx
                .iter()
                .enumerate()
                .map(|(i, s)| RxChannel {
                    channel: i as u16 + 1,
                    label: format!("{:02}", i + 1),
                    source: s.map(|d| Source {
                        channel: "01".into(),
                        device: d.into(),
                    }),
                    ..RxChannel::default()
                })
                .collect(),
        }),
        ..Device::default()
    }
}

/// A link's figures for the window: its latency, its peak, late packets in
/// the hour and in 6 h.
pub fn sum(from: &str, to: &str, lat: u32, peak: u32, late_1h: u64, late_6h: u64) -> LinkSummary {
    LinkSummary {
        from: from.into(),
        to: to.into(),
        latency_us: lat,
        peak_us: peak,
        late_1h,
        late_6h,
        ..LinkSummary::default()
    }
}

/// A rig with every kind of box and line the Map draws (#213): Dante
/// devices (`desk` at 10.0.7.21, `player`, the bridge `bridge` and its ASIO
/// side `SoundGrid`), a source not on the network (`gone`), video nodes
/// (`cam1` and `cam2` into `strih`, `cam2`'s latency not measured), a
/// vdisplay under the desk's PC with a leg to a screen the Map has no box
/// for, and an intercom hub on a PC with no box, its legs to the desk, a
/// camera, the vdisplay and a phone.
pub fn rig() -> super::Graph {
    rig_facts().0
}

/// [`rig`], with the facts it was built from: the devices, the video
/// network and the services (#260: the machines are grouped from them).
pub fn rig_facts() -> (
    super::Graph,
    dcontroller_api::Devices,
    dcontroller_api::VideoReport,
    Vec<dcontroller_api::service::Service>,
) {
    use dcontroller_api::service::Service;
    use dcontroller_api::{
        BridgePoint, BridgeSummary, Devices, Links, VideoConn, VideoNode, VideoReport,
    };
    let mut desk = dev("desk", 4, &[Some("player"), Some("gone")]);
    desk.address = "10.0.7.21:4440".into();
    let d = Devices {
        devices: vec![
            desk,
            dev("player", 2, &[]),
            dev("bridge", 2, &[Some("player")]),
        ],
        ..Devices::default()
    };
    let links = Links {
        now: 0,
        links: vec![sum("player", "desk", 1000, 410, 0, 0)],
        bridges: vec![BridgeSummary {
            device: "bridge".into(),
            last: BridgePoint {
                card_asio_to_dante_us: Some(7300),
                card_dante_to_asio_us: Some(7500),
                driver: Some("SoundGrid".into()),
                ..BridgePoint::default()
            },
            ..BridgeSummary::default()
        }],
        ..Links::default()
    };
    let mut g = super::build(&d, Some(&links), super::Span::H1);
    let conn = |id: &str, source: &str, latency_ms: Option<f64>| VideoConn {
        id: id.into(),
        node: "strih".into(),
        source: source.into(),
        sink: "strih".into(),
        kind: "jxs".into(),
        direction: "in".into(),
        latency_ms,
        ..VideoConn::default()
    };
    let node = |name: &str, kind: &str| VideoNode {
        name: name.into(),
        kind: kind.into(),
        ..VideoNode::default()
    };
    let v = VideoReport {
        nodes: vec![
            node("cam1", "cambox"),
            node("cam2", "cambox"),
            node("strih", "obs"),
        ],
        connections: vec![conn("v1", "cam1", Some(36.0)), conn("v2", "cam2", None)],
        ..VideoReport::default()
    };
    super::with_video(&mut g, &v, super::Span::H1);
    let service = |id: &str, app: &str, links: serde_json::Value| Service {
        id: id.into(),
        host: id.rsplit_once(':').map_or(id, |(h, _)| h).into(),
        app: Some(app.into()),
        version: Some("1.0".into()),
        health: Some("ok".into()),
        status: serde_json::json!({"app": app, "health": "ok", "links": links}),
        age_s: Some(1),
        ..Service::default()
    };
    let services = [
        service(
            "10.0.7.21:9000",
            "vdisplay",
            serde_json::json!([{"id": "hdmi", "to": "screen-1", "kind": "hdmi", "direction": "down", "health": "ok"}]),
        ),
        service(
            "10.9.9.9:8790",
            "intercom-hub",
            serde_json::json!([
                {"id": "desk", "to": "desk", "kind": "dante", "direction": "both", "health": "ok"},
                {"id": "cam1", "to": "cam1", "kind": "vban", "direction": "both", "health": "warn"},
                {"id": "screen", "to": "10.0.7.21:9000", "kind": "hdmi", "direction": "down", "health": "ok"},
                {"id": "ana", "to": "phone-ana", "kind": "webrtc", "direction": "up", "health": "ok"}
            ]),
        ),
    ];
    crate::services::with_services(&mut g, &services, &d, None);
    (g, d, v, services.to_vec())
}

/// [`rig`] with two machines (#260), every kind of row and what hangs from
/// one: `strih` by an exact fact (the video node `strih` at 10.9.9.9, the
/// host of the intercom hub) and a join (the desk, whose vdisplay comes
/// with it); `daw` by joins alone (the bridge and the player; the bridge's
/// ASIO side hangs from its row). `cam1`, `cam2` and `gone` stay boxes.
pub fn machine_rig() -> super::Graph {
    machine_rig_with(|_| {})
}

/// [`machine_rig`] with `before` done to the rig's graph before the
/// machines are grouped (as the page puts what it reads on the boxes
/// before `with_machines`: the lamps, the event set, #294).
pub fn machine_rig_with(before: impl FnOnce(&mut super::Graph)) -> super::Graph {
    let (mut g, d, mut v, services) = rig_facts();
    before(&mut g);
    for n in v.nodes.iter_mut().filter(|n| n.name == "strih") {
        n.host = Some("10.9.9.9".into());
    }
    let join = |part: &str, machine: &str| dcontroller_api::MachineJoin {
        part: part.into(),
        machine: machine.into(),
    };
    let joins = [
        join("desk", "strih"),
        join("strih", "strih"),
        join("bridge", "daw"),
        join("player", "daw"),
    ];
    super::machines::with_machines(&g, &d, Some(&v), &services, &joins)
}

/// What a graph's list of problems says ([`super::problems`]): each one's
/// name, words and state.
pub(crate) fn wrong(g: &super::Graph) -> Vec<(String, String, super::State)> {
    super::problems::problems(g)
        .into_iter()
        .map(|p| (p.name, p.words, p.state))
        .collect()
}

/// What a drawing (or a part of it) says: the words of each of its texts,
/// whole, whatever lines they take (`text::wrap`), hovers aside.
pub(crate) fn texts(svg: &str) -> Vec<String> {
    svg.split("<text ")
        .skip(1)
        .filter_map(|t| t.split("</text>").next())
        .filter_map(|t| t.split_once('>').map(|(_, inner)| inner))
        .map(|inner| {
            let inner = inner.split_once("</title>").map_or(inner, |(_, w)| w);
            let mut words = String::new();
            let mut tag = false;
            for c in inner.chars() {
                match c {
                    '<' => tag = true,
                    '>' if tag => tag = false,
                    c if !tag => words.push(c),
                    _ => {}
                }
            }
            words
        })
        .collect()
}

/// An event set's entry on a box, saying `words`.
pub(crate) fn need(word: &'static str, words: &str) -> crate::readiness::Need {
    crate::readiness::Need {
        word,
        says: words.to_owned(),
        whole: words.to_owned(),
    }
}

/// Whether a drawing has a text saying exactly `words`.
pub(crate) fn says(svg: &str, words: &str) -> bool {
    texts(svg).iter().any(|t| t == words)
}

/// What machine `m`'s head says and the colour its frame is drawn in
/// (`off`: every row off and none needed).
pub(crate) fn summary(g: &super::Graph, m: usize) -> (String, &'static str) {
    let words = super::machines::rows::summary(g, m);
    let class = match super::node_state(g, m).0 {
        super::State::Ok | super::State::Unknown if words == "off" => "off",
        state => state.class(),
    };
    (words, class)
}
