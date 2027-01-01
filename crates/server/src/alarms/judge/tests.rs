use super::*;
use api::{ReadKind, VideoConn, VideoNode};
use serde_json::json;

/// The shape of SNV's rig (20.12.2026), its names kept, its addresses not:
/// two cameras into strih, strih's program into stream, graphics into
/// strih, OBS's Dante audio, every service of the event set.
const STRIH: &str = "10.0.0.22";
const STREAM: &str = "10.0.0.24";
const CAM2: &str = "10.0.0.62";
const CAM3: &str = "10.0.0.63";
const PGM: &str = "jxs:stream-snv:JXS PGM src";
const GRAPHICS: &str = "ndi:strih-snv:CG-obs";
const LINE2: &str = "jxs:strih-snv:JXS cam2 src";
const LINE3: &str = "jxs:strih-snv:JXS cam3 src";
const SOUND: &str = "dante:strih-snv:dante-input";

fn event_set() -> Vec<Entry> {
    let toml = format!(
        r#"
        e = [
          {{ name = "cam2", service = "{CAM2}:8896" }},
          {{ name = "cam3", service = "{CAM3}:8896" }},
          {{ name = "graphics", video_line = "{GRAPHICS}" }},
          {{ name = "program", video_line = "{PGM}" }},
          {{ name = "shading", service = "{STRIH}:8770" }},
          {{ name = "strih PC", device = "strih-snv-obs" }},
          {{ name = "stream PC", device = "stream-snv-obs" }},
          {{ name = "restreamer", service = "{STREAM}:8910", pointer = "/ingest_listening" }},
          {{ name = "mixer", device = "dsg" }},
          {{ name = "TV 2", service = "10.0.0.5:80", pointer = "/tv/2/health", equals = "ok" }},
          {{ name = "TV 3", service = "10.0.0.5:80", pointer = "/tv/3/health", equals = "ok" }},
          {{ name = "cam2 shading", service = "{STRIH}:8770", pointer = "/cameras/cam2/control", equals = "ok" }},
          {{ name = "cam3 shading", service = "{STRIH}:8770", pointer = "/cameras/cam3/control", equals = "ok" }},
          {{ name = "cam3 screen", screen = "cam3" }},
        ]"#
    );
    #[derive(serde::Deserialize)]
    struct All {
        e: Vec<Entry>,
    }
    toml::from_str::<All>(&toml).unwrap().e
}

fn service(id: &str, status: serde_json::Value) -> svc::Service {
    let mut s = crate::services::parse(id, &status.to_string()).unwrap();
    s.age_s = Some(1);
    s
}

fn node(name: &str, kind: &str, host: &str, port: u16) -> VideoNode {
    VideoNode {
        name: name.into(),
        kind: kind.into(),
        age_s: Some(2),
        host: Some(host.into()),
        port: Some(port),
        capture: (kind == "cambox").then(api::VideoCapture::default),
        screen: (kind == "cambox").then_some(api::VideoScreen {
            connected: true,
            drawing: true,
            source: None,
        }),
        ..VideoNode::default()
    }
}

fn line(id: &str, node: &str, source: &str) -> VideoConn {
    VideoConn {
        id: id.into(),
        node: node.into(),
        source: source.into(),
        sink: node.into(),
        sink_input: id.rsplit(':').next().unwrap().into(),
        kind: id.split(':').next().unwrap().into(),
        direction: "in".into(),
        age_s: Some(2),
        received: Some(300),
        counts_received: true,
        ..VideoConn::default()
    }
}

/// Everything on and well, read a moment ago.
fn well() -> Reads {
    let mut r = unstored();
    stored(&mut r);
    r
}

/// [`well`] with no read stored yet.
fn unstored() -> Reads {
    let machine = |name: &str, host: &str| json!({"name": name, "addresses": [host]});
    let cam = |name: &str, host: &str| {
        service(
            &format!("{host}:8896"),
            json!({"app": "vcapture", "health": "ok", "machine": machine(name, host)}),
        )
    };
    let mut sound = line(SOUND, "strih-snv", "");
    sound.received = None;
    sound.counts_received = false;
    Reads {
        links: links::Links::default(),
        ran: Duration::from_secs(3600),
        services: vec![
            cam("cam2", CAM2),
            cam("cam3", CAM3),
            service(
                &format!("{STRIH}:8770"),
                json!({"app": "bkshading", "health": "ok", "machine": machine("strih-snv", STRIH),
                    "cameras": {"cam2": {"control": "ok"}, "cam3": {"control": "ok"}}}),
            ),
            service(
                &format!("{STREAM}:8910"),
                json!({"app": "restreamer", "health": "ok", "ingest_listening": true}),
            ),
            service(
                "10.0.0.5:80",
                json!({"app": "presenter", "health": "ok",
                    "tv": {"2": {"health": "ok"}, "3": {"health": "ok"}}}),
            ),
            hub("strih-snv", STRIH, "10.7.0.22"),
        ],
        dante: Listed {
            devices: api::Devices {
                enabled: true,
                interface: Some("eth1".into()),
                devices: ["strih-snv-obs", "stream-snv-obs", "dsg"]
                    .into_iter()
                    .map(|n| api::Device {
                        name: n.into(),
                        ..api::Device::default()
                    })
                    .collect(),
                ..api::Devices::default()
            },
            ran: Duration::from_secs(3600),
            silent: Duration::from_secs(1),
        },
        video: api::VideoReport {
            nodes: vec![
                node("strih-snv", "obs", STRIH, 8899),
                node("stream-snv", "obs", STREAM, 8899),
                node("cam2", "cambox", CAM2, 8896),
                node("cam3", "cambox", CAM3, 8896),
            ],
            connections: vec![
                line(LINE2, "strih-snv", "cam2"),
                line(LINE3, "strih-snv", "cam3"),
                line(GRAPHICS, "strih-snv", ""),
                line(PGM, "stream-snv", "strih-snv"),
                sound,
            ],
            ..api::VideoReport::default()
        },
        losses: Some(std::collections::HashMap::new()),
        receives: vec![receiver("stream-snv-obs", 0, 0), receiver("dsg", 4, 200)],
        list_host: Some(STRIH.into()),
        clocks: api::Clocks {
            nodes: ["dsg", "strih-snv-obs", "stream-snv-obs", "mbc-snv", "amp"]
                .into_iter()
                .map(|n| clock(n, true))
                .collect(),
            services: vec![api::DsyncNode {
                node: format!("{STRIH}:8898"),
                age_s: Some(1),
                ptp_phase_locked: Some(true),
                mode: Some("NANO".into()),
                ..api::DsyncNode::default()
            }],
            ..api::Clocks::default()
        },
        clocks_silent: Some(Duration::from_secs(1)),
        production_service: None,
        production_silent: None,
        history: None,
        unix: 1_797_000_000,
        restarts: Vec::new(),
        starting: Vec::new(),
        dante_gone: Vec::new(),
        dante_at: [
            ("strih-snv-obs", "10.7.0.22:4440"),
            ("stream-snv-obs", "10.7.0.24:4440"),
            ("dsg", "10.7.0.5:4440"),
        ]
        .map(|(n, a)| (n.to_owned(), a.to_owned()))
        .into(),
    }
}

/// A dstack device with `gaps` in its last five minutes, the newest `ago` s
/// before its read.
fn receiver(device: &str, gaps: u64, ago: u64) -> api::losses::LossNode {
    let read = 1_797_000_000_000;
    api::losses::LossNode {
        device: device.into(),
        read_unix_ms: read,
        rx: api::losses::RxLosses {
            last_lost_unix_ms: (gaps > 0).then(|| read - ago * 1000),
            ..api::losses::RxLosses::default()
        },
        recent: Some(api::losses::Recent {
            secs: 300,
            packets: 26_000_000,
            gaps,
            lost_frames: 4 * gaps,
        }),
        ..api::losses::LossNode::default()
    }
}

/// Flagged connections of the receiver `to`, which is on the list: transmitter and RX channel.
fn unfed(r: &mut Reads, to: &str, from: &[(&str, u16)]) {
    let devices = &mut r.dante.devices.devices;
    devices.retain(|d| d.name != to);
    devices.push(api::Device {
        name: to.into(),
        ..api::Device::default()
    });
    devices.last_mut().expect("pushed").carriage = from
        .iter()
        .map(|&(device, rx_channel)| api::Carriage {
            rx_channel,
            rx_label: format!("in {rx_channel}"),
            source: api::Source {
                channel: "01".into(),
                device: device.into(),
            },
            state: "silent".into(),
            flagged: true,
            ..api::Carriage::default()
        })
        .collect();
}

/// SNV, 1.1.2027: nothing of SongPlayer arrived at the FOH card for 16
/// minutes, and no alarm could have started (#473).
#[test]
fn a_receiver_that_gets_nothing_is_one_alarm_that_names_who_it_hears_nothing_of() {
    let mut r = well();
    unfed(
        &mut r,
        "dsg",
        &[
            ("songplayer-snv", 27),
            ("songplayer-snv", 28),
            ("band-snv", 3),
        ],
    );
    let dsg = |r: &Reads| judge(&[], r, &[]).remove("unfed:dsg");
    let Some(Verdict::Wrong(w)) = dsg(&r) else {
        panic!("no alarm");
    };
    assert_eq!(
        w.words,
        "dsg gets nothing of band-snv (3 · in 3), songplayer-snv (27 · in 27, 28 · in 28)"
    );
    // Not confirmed yet, and carried again.
    for c in &mut r
        .dante
        .devices
        .devices
        .iter_mut()
        .flat_map(|d| &mut d.carriage)
    {
        c.flagged = false;
    }
    assert!(matches!(dsg(&r), Some(Verdict::Over(""))));
    // A list that stands still tells nothing of it.
    r.dante.silent = STUCK + Duration::from_secs(1);
    assert!(dsg(&r).is_none());
}

/// SNV, 27.12.2026: 4 % of what `iem-snv` received never came for an hour,
/// and no alarm could start.
#[test]
fn a_device_that_loses_what_it_receives_is_an_alarm_while_it_does() {
    let with = |n| {
        let mut r = well();
        r.receives = vec![n];
        r.dante.devices.devices.push(api::Device {
            name: "iem-snv".into(),
            ..api::Device::default()
        });
        judge(&[], &r, &[]).remove("losing:iem-snv")
    };
    let Some(Verdict::Wrong(w)) = with(receiver("iem-snv", 1_104_000, 0)) else {
        panic!("no alarm");
    };
    assert_eq!(
        w.words,
        "iem-snv loses what it receives: 1104k dropouts in 5 min"
    );
    // dstack 1.4.0 says whose flow it is (dstack #710).
    let mut n = receiver("iem-snv", 1_104_000, 0);
    let from = |name: &str, gaps| api::losses::FromRecent {
        from: Some(name.into()),
        recent: api::losses::Recent {
            gaps,
            ..n.recent.clone().unwrap()
        },
        ..api::losses::FromRecent::default()
    };
    let flows = vec![from("band-snv", 0), from("stage-rack-snv", 1_104_000)];
    n.flows = Some(flows);
    let Some(Verdict::Wrong(w)) = with(n) else {
        panic!("no alarm");
    };
    assert_eq!(
        w.words,
        "iem-snv loses what comes from stage-rack-snv: 1104k dropouts in 5 min"
    );
    // What it lost before (the production has just begun), a gap now and
    // then, and amber: no alarm.
    for (gaps, ago) in [(1_104_000, 31), (5, 0), (14, 0), (0, 0)] {
        let v = with(receiver("iem-snv", gaps, ago));
        assert!(matches!(v, Some(Verdict::Over(_))), "{gaps} {ago}");
    }
    // Read once since it started: nobody can tell.
    let mut one = receiver("iem-snv", 9, 0);
    one.recent = None;
    assert!(with(one).is_none());
}

/// The mDNS hub (#307) of the PC `name` at `host`, its Dante address
/// `dante`.
fn hub(name: &str, host: &str, dante: &str) -> svc::Service {
    service(
        &format!("{host}:8712"),
        json!({"app": "dmdns", "health": "ok", "addresses": [dante],
            "machine": {"name": name, "addresses": [dante, host]}}),
    )
}

/// The Dante device `name` left the network a moment ago.
fn left(r: &mut Reads, name: &str) {
    r.dante.devices.devices.retain(|d| d.name != name);
    r.dante_gone.push((name.into(), Duration::from_secs(20)));
}

/// Every line's and camera's read stored a moment ago, nothing lost.
fn stored(r: &mut Reads) {
    let ids: Vec<String> = r
        .video
        .connections
        .iter()
        .map(|c| c.id.clone())
        .chain(
            r.video
                .nodes
                .iter()
                .map(|n| crate::video::capture_id(&n.name)),
        )
        .collect();
    let newest = r.unix - 5;
    let losses = r.losses.get_or_insert_with(Default::default);
    for id in ids {
        losses.insert(
            id,
            Lost {
                newest,
                ..Lost::default()
            },
        );
    }
}

fn clock(device: &str, locked: bool) -> api::ClockNode {
    api::ClockNode {
        device: device.into(),
        source: "follower".into(),
        ready: true,
        follower: Some(api::Follower {
            locked,
            settled: true,
            ..api::Follower::default()
        }),
        ..api::ClockNode::default()
    }
}

fn down(s: &mut svc::Service) {
    s.error = Some("timed out".into());
    s.age_s = Some(60);
}

/// The services on `host` stop answering.
fn host_down(r: &mut Reads, host: &str) {
    for s in r.services.iter_mut().filter(|s| s.host == host) {
        down(s);
    }
}

fn node_down(r: &mut Reads, name: &str) {
    let n = r.video.nodes.iter_mut().find(|n| n.name == name).unwrap();
    n.error = Some("timed out".into());
    n.age_s = Some(60);
    for c in r.video.connections.iter_mut().filter(|c| c.node == name) {
        c.age_s = Some(60);
    }
}

fn conn<'a>(r: &'a mut Reads, id: &str) -> &'a mut VideoConn {
    r.video.connections.iter_mut().find(|c| c.id == id).unwrap()
}

/// What `id` lost, its newest read a moment ago unless `l` says another.
fn lost(r: &mut Reads, id: &str, l: Lost) {
    let newest = if l.newest == 0 { r.unix - 5 } else { l.newest };
    r.losses
        .as_mut()
        .unwrap()
        .insert(id.into(), Lost { newest, ..l });
}

fn look(r: &Reads) -> Look {
    judge(&event_set(), r, &[])
}

/// What is wrong: key, words, project.
fn wrongs(l: &Look) -> Vec<(&str, &str, &str)> {
    l.iter()
        .filter_map(|(k, v)| match v {
            Verdict::Wrong(w) => Some((k.as_str(), w.words.as_str(), w.project.as_str())),
            _ => None,
        })
        .collect()
}

fn keys(l: &Look) -> Vec<&str> {
    wrongs(l).into_iter().map(|w| w.0).collect()
}

fn part<'a>(l: &'a Look, key: &str) -> Option<&'a str> {
    match l.get(key) {
        Some(Verdict::Part(of)) => Some(of),
        _ => None,
    }
}

#[test]
fn a_rig_that_runs_has_nothing_wrong_and_everything_is_judged() {
    let l = look(&well());
    assert_eq!(wrongs(&l), []);
    assert!(l.values().all(|v| *v == Verdict::Over("")), "{l:?}");
    for key in [
        "event:cam3 screen",
        "silent:strih-snv",
        "list",
        &format!("still:{LINE2}"),
        &format!("lost:{SOUND}"),
        "capture:cam3",
        "clock:dsg",
        &format!("clock-service:{STRIH}:8898"),
        "clocks",
        "reader:video",
        "reader:dante",
    ] {
        assert!(l.contains_key(key), "{key} is not judged");
    }
}

#[test]
fn an_entry_of_the_event_off_or_not_working_is_one_with_who_can_act() {
    let mut r = well();
    r.dante.devices.devices.retain(|d| d.name != "dsg");
    r.services[4].status["tv"]["3"]["health"] = json!("bad");
    r.services[3].status["ingest_listening"] = json!(false);
    r.services[0].health = Some("bad".into());
    r.services[0].problems = vec!["the picture is black".into()];
    let l = look(&r);
    assert_eq!(
        wrongs(&l),
        [
            (
                "event:TV 3",
                "TV 3 not working: /tv/3/health is \"bad\", wanted \"ok\"",
                "presenter"
            ),
            (
                "event:cam2",
                "cam2 not working: health bad: the picture is black",
                "vstack"
            ),
            (
                "event:mixer",
                "mixer off: not on the Dante network",
                "dcontroller"
            ),
            (
                "event:restreamer",
                "restreamer not working: /ingest_listening is false, wanted true",
                "restreamer"
            ),
        ]
    );
    let Some(Verdict::Wrong(w)) = l.get("event:mixer") else {
        panic!()
    };
    assert_eq!(
        (w.confirm, w.clear),
        (Duration::from_secs(60), Duration::from_secs(60))
    );
    assert_eq!(
        w.read.as_ref().map(|r| (r.kind, r.target.as_str())),
        Some((ReadKind::Device, "dsg"))
    );
}

#[test]
fn a_line_is_wrong_by_the_maps_red_rule_for_lost_pictures() {
    let mut r = well();
    let repeated = Lost {
        duplicated: 90,
        ..Lost::default()
    };
    lost(&mut r, LINE2, repeated);
    assert_eq!(wrongs(&look(&r)), [], "repeated pictures are amber");
    let one = Lost {
        lost: 1,
        ..Lost::default()
    };
    lost(&mut r, LINE2, one);
    lost(&mut r, GRAPHICS, Lost { lost: 7, ..one });
    lost(
        &mut r,
        SOUND,
        Lost {
            lost: 473_114,
            ..one
        },
    );
    assert_eq!(
        wrongs(&look(&r)),
        [
            (
                "lost:dante:strih-snv:dante-input",
                "strih-snv Dante audio: 473114 samples lost in 5 min",
                "obs"
            ),
            (
                "lost:jxs:strih-snv:JXS cam2 src",
                "cam2 → strih-snv: never arrived 0 · late 0 · damaged 1 in 5 min",
                "obs"
            ),
            (
                "lost:ndi:strih-snv:CG-obs",
                "CG-obs → strih-snv: never arrived 0 · late 0 · lost 7 in 5 min",
                "obs"
            ),
        ]
    );
    // A camera left out of the Map is no part of the rig.
    r.video.left_out = vec!["cam2".into()];
    assert!(!look(&r).contains_key("lost:jxs:strih-snv:JXS cam2 src"));
    assert!(!look(&r).contains_key("capture:cam2"));
    // The DB did not say: nobody knows, nothing is over.
    r.losses = None;
    let l = look(&r);
    assert!(
        !l.keys()
            .any(|k| k.starts_with("lost:") || k.starts_with("capture:"))
    );
    assert!(l.contains_key(&format!("still:{LINE3}")));
}

#[test]
fn a_picture_that_never_arrived_or_came_late_is_a_loss_said_by_its_kind() {
    // SNV 19.12.2026 06:03: one 10 s read, 193 of cam2's pictures and 159
    // of cam3's never arrived, none lost: a 6 s freeze in the program.
    let mut r = well();
    lost(
        &mut r,
        LINE2,
        Lost {
            nothing: 193,
            ..Lost::default()
        },
    );
    lost(
        &mut r,
        LINE3,
        Lost {
            nothing: 159,
            ..Lost::default()
        },
    );
    // 20.12.2026 10:52: 13 taken too late by stream's OBS.
    lost(
        &mut r,
        PGM,
        Lost {
            late: 13,
            ..Lost::default()
        },
    );
    assert_eq!(
        wrongs(&look(&r)),
        [
            (
                "lost:jxs:stream-snv:JXS PGM src",
                "strih-snv → stream-snv: never arrived 0 · late 13 · damaged 0 in 5 min",
                "obs"
            ),
            (
                "lost:jxs:strih-snv:JXS cam2 src",
                "cam2 → strih-snv: never arrived 193 · late 0 · damaged 0 in 5 min",
                "obs"
            ),
            (
                "lost:jxs:strih-snv:JXS cam3 src",
                "cam3 → strih-snv: never arrived 159 · late 0 · damaged 0 in 5 min",
                "obs"
            ),
        ]
    );
}

#[test]
fn a_line_whose_frames_stand_still_is_one_alarm_by_its_entry_when_it_has_one() {
    let mut r = well();
    let one = Lost {
        lost: 5,
        ..Lost::default()
    };
    for id in [LINE3, PGM] {
        conn(&mut r, id).received = Some(0);
        lost(&mut r, id, one);
    }
    let l = look(&r);
    assert_eq!(
        wrongs(&l),
        [
            (
                "event:program",
                "program not working: no frames received in the newest read",
                "obs"
            ),
            (
                "still:jxs:strih-snv:JXS cam3 src",
                "cam3 → strih-snv: no frames received in the newest read",
                "obs"
            ),
        ]
    );
    // What it lost beside it is the same fault.
    assert_eq!(part(&l, &format!("lost:{PGM}")), Some("event:program"));
    assert_eq!(part(&l, &format!("still:{PGM}")), Some("event:program"));
    let still = format!("still:{LINE3}");
    assert_eq!(part(&l, &format!("lost:{LINE3}")), Some(still.as_str()));
    let Some(Verdict::Wrong(w)) = l.get("event:program") else {
        panic!()
    };
    assert_eq!(w.confirm, Duration::from_secs(30), "as any line's");
    // The first read of a node has nothing to compare: nobody knows yet.
    for id in [LINE3, PGM] {
        conn(&mut r, id).received = None;
    }
    let l = look(&r);
    assert_eq!(wrongs(&l), []);
    assert!(!l.contains_key(&still) && !l.contains_key("event:program"));
}

#[test]
fn a_cameras_own_loss_is_wrong_at_the_maps_red_rate() {
    let mut r = well();
    let capture = |lost, covered| Lost {
        lost,
        covered,
        ..Lost::default()
    };
    lost(&mut r, "capture:cam2", capture(14, 300));
    lost(&mut r, "capture:cam3", capture(3, 60));
    assert_eq!(
        wrongs(&look(&r)),
        [(
            "capture:cam3",
            "cam3 capture: 3 pictures lost in 5 min",
            "vstack"
        )]
    );
}

#[test]
fn an_obs_box_that_does_not_answer_is_one_alarm() {
    let mut r = well();
    node_down(&mut r, "strih-snv");
    host_down(&mut r, STRIH);
    r.dante
        .devices
        .devices
        .retain(|d| d.name != "strih-snv-obs");
    // The program into stream comes from it: its frames stand still.
    conn(&mut r, PGM).received = Some(0);
    lost(
        &mut r,
        LINE2,
        Lost {
            lost: 9,
            ..Lost::default()
        },
    );
    let l = look(&r);
    assert_eq!(
        wrongs(&l),
        [("silent:strih-snv", "strih-snv: no answer: timed out", "obs")]
    );
    for key in [
        "event:graphics",
        "event:program",
        "event:shading",
        "event:strih PC",
        "event:cam2 shading",
        "event:cam3 shading",
        &format!("still:{LINE2}"),
        &format!("lost:{LINE2}"),
        &format!("lost:{PGM}"),
        &format!("lost:{SOUND}"),
    ] {
        assert_eq!(part(&l, key), Some("silent:strih-snv"), "{key}");
    }
    // What is not its own is judged as before.
    assert_eq!(l.get("event:stream PC"), Some(&Verdict::Over("")));
    assert_eq!(l.get("event:cam3"), Some(&Verdict::Over("")));
}

#[test]
fn a_camera_switched_off_is_one_alarm_with_its_line_and_its_shading() {
    let mut r = well();
    node_down(&mut r, "cam3");
    host_down(&mut r, CAM3);
    conn(&mut r, LINE3).received = Some(0);
    r.services[2].status["cameras"]["cam3"]["control"] = json!("relay-unreachable");
    let l = look(&r);
    assert_eq!(
        wrongs(&l),
        [("event:cam3", "cam3 off: no answer: timed out", "vstack")]
    );
    for key in [
        "event:cam3 shading",
        "event:cam3 screen",
        "capture:cam3",
        &format!("still:{LINE3}"),
        &format!("lost:{LINE3}"),
    ] {
        assert_eq!(part(&l, key), Some("event:cam3"), "{key}");
    }
    // The shading of a camera that is on is a fault of its own.
    let mut r = well();
    r.services[2].status["cameras"]["cam3"]["control"] = json!("relay-unreachable");
    assert_eq!(keys(&look(&r)), ["event:cam3 shading"]);
    // A camera the event does not name: its line says it.
    let mut r = well();
    node_down(&mut r, "cam3");
    conn(&mut r, LINE3).received = Some(0);
    let entries: Vec<Entry> = event_set()
        .into_iter()
        .filter(|e| !e.name.starts_with("cam3"))
        .collect();
    assert_eq!(
        keys(&judge(&entries, &r, &[])),
        [format!("still:{LINE3}").as_str()]
    );
}

/// The config names a machine's services by the machine's name
/// (`stream-snv.lan:8910`), and the machine is off since before mcontrol
/// started: no service of it ever said whose it is.
#[test]
fn a_machine_named_by_its_name_and_never_heard_is_one_alarm() {
    let named = |r: &mut Reads, set: &mut Vec<Entry>, old: &str, new: &str| {
        for s in r.services.iter_mut().filter(|s| s.host == old) {
            let id = s.id.replace(old, new);
            *s = svc::Service {
                host: new.into(),
                error: Some("timed out".into()),
                id,
                ..svc::Service::default()
            };
        }
        for id in set.iter_mut().filter_map(|e| e.service.as_mut()) {
            *id = id.replace(old, new);
        }
    };
    let (mut r, mut set) = (well(), event_set());
    node_down(&mut r, "stream-snv");
    r.dante
        .devices
        .devices
        .retain(|d| d.name != "stream-snv-obs");
    named(&mut r, &mut set, STREAM, "stream-snv.lan");
    let l = judge(&set, &r, &[]);
    assert_eq!(keys(&l), ["silent:stream-snv"]);
    assert_eq!(part(&l, "event:restreamer"), Some("silent:stream-snv"));

    // A camera: the entry of the service at its own port says it, whatever
    // other service of it the event names first.
    let (mut r, mut set) = (well(), event_set());
    node_down(&mut r, "cam3");
    r.services.insert(
        0,
        service(&format!("{CAM3}:8793"), json!({"app": "intercom-cambox"})),
    );
    let mut first = set[1].clone();
    first.name = "cam3 intercom".into();
    first.service = Some(format!("{CAM3}:8793"));
    set.insert(0, first);
    named(&mut r, &mut set, CAM3, "cam3.lan");
    let l = judge(&set, &r, &[]);
    assert_eq!(keys(&l), ["event:cam3"]);
    assert_eq!(part(&l, "event:cam3 intercom"), Some("event:cam3"));

    // Another machine's name that only begins alike is not it.
    let (mut r, mut set) = (well(), event_set());
    node_down(&mut r, "stream-snv");
    named(&mut r, &mut set, STREAM, "stream-snv2.lan");
    assert_eq!(part(&judge(&set, &r, &[]), "event:restreamer"), None);
}

#[test]
fn a_service_that_is_off_is_one_alarm_for_all_its_entries() {
    let mut r = well();
    down(&mut r.services[4]);
    down(&mut r.services[2]);
    let l = look(&r);
    assert_eq!(
        wrongs(&l),
        [
            ("event:TV 2", "TV 2 off: no answer: timed out", "presenter"),
            (
                "event:shading",
                "shading off: no answer: timed out",
                "shading"
            ),
        ]
    );
    assert_eq!(part(&l, "event:TV 3"), Some("event:TV 2"));
    assert_eq!(part(&l, "event:cam2 shading"), Some("event:shading"));
}

#[test]
fn a_clock_that_lost_its_lock_is_one_and_many_at_once_are_one_together() {
    let mut r = well();
    r.clocks.nodes[0] = clock("dsg", false);
    r.clocks.services[0].ptp_phase_locked = Some(false);
    let node = format!("clock-service:{STRIH}:8898");
    let l = look(&r);
    assert_eq!(
        wrongs(&l),
        [
            (
                node.as_str(),
                "strih-snv clock: PTP not locked (mode NANO)",
                "dsync"
            ),
            ("clock:dsg", "dsg clock: follower not locked", "dsync"),
        ]
    );
    assert_eq!(l.get("clock:amp"), Some(&Verdict::Over("")));
    // Half of the six, three at once: the network's clock.
    r.clocks.nodes[1] = clock("strih-snv-obs", false);
    let l = look(&r);
    assert_eq!(
        wrongs(&l),
        [(
            "clocks",
            "3 clocks lost their lock: dsg, strih-snv-obs, strih-snv",
            "dsync"
        )]
    );
    assert_eq!(part(&l, "clock:dsg"), Some("clocks"));
    assert_eq!(part(&l, &node), Some("clocks"));
    // Three of many are three faults.
    r.clocks
        .nodes
        .extend(["a", "b", "c"].map(|n| clock(n, true)));
    assert_eq!(keys(&look(&r)).len(), 3);
    // One that no longer answers says nothing of its lock.
    let mut r = well();
    r.clocks.services[0].ptp_phase_locked = Some(false);
    r.clocks.services[0].error = Some("timed out".into());
    assert!(!look(&r).contains_key(&node));
}

#[test]
fn clocks_in_holdover_count_with_the_many_and_a_long_one_lost_its_lock() {
    // 20 clocks: 8 not locked and 12 followers in holdover (no PTP heard,
    // a few seconds each) are the network's clock, one alarm.
    let held = |name: &str, ms: u64| {
        let mut c = clock(name, true);
        c.follower.as_mut().unwrap().holdover = true;
        c.unwell_ms = Some(ms);
        c
    };
    let mut r = well();
    r.clocks.services.clear();
    r.clocks.nodes = (0..8)
        .map(|i| clock(&format!("u{i}"), false))
        .chain((0..12).map(|i| held(&format!("h{i:02}"), 5_000)))
        .collect();
    let l = look(&r);
    assert_eq!(keys(&l), ["clocks"]);
    let Some(Verdict::Wrong(w)) = l.get("clocks") else {
        panic!()
    };
    assert!(
        w.words.starts_with("20 clocks lost their lock: "),
        "{}",
        w.words
    );
    assert_eq!(part(&l, "clock:h00"), Some("clocks"));
    // One in holdover for a minute and more lost its lock: its own alarm.
    let mut r = well();
    r.clocks.nodes[4] = held("amp", 61_000);
    assert_eq!(keys(&look(&r)), ["clock:amp"]);
    // A short one alone is nothing yet.
    r.clocks.nodes[4] = held("amp", 5_000);
    assert_eq!(keys(&look(&r)), Vec::<&str>::new());
    // Counted against what answers: 3 of the 4 that answer, beside a
    // service node that does not.
    let mut r = well();
    r.clocks.nodes.truncate(4);
    for n in &mut r.clocks.nodes[..3] {
        n.follower.as_mut().unwrap().locked = false;
    }
    r.clocks.services[0].error = Some("timed out".into());
    assert_eq!(keys(&look(&r)), ["clocks"]);
}

#[test]
fn the_production_service_in_trouble_or_silent_during_a_yes_is_its_own_alarm() {
    // 20.12.2026: stream's OBS did not stream, restreamer said so in its
    // health, its event entry reads another field: nothing said it.
    let id = format!("{STREAM}:8910");
    let mut r = well();
    r.production_service = Some(id.clone());
    let key = format!("production:{id}");
    assert_eq!(look(&r).get(&key), Some(&Verdict::Over("")));
    r.services[3].health = Some("bad".into());
    r.services[3].problems = vec!["stream OBS is not streaming".into()];
    let l = look(&r);
    assert_eq!(
        wrongs(&l),
        [(
            key.as_str(),
            "restreamer: stream OBS is not streaming",
            "restreamer"
        )]
    );
    // A warning with a problem too.
    r.services[3].health = Some("warn".into());
    assert_eq!(keys(&look(&r)), [key.as_str()]);
    // Silent after its "yes": nothing until ten minutes, then its alarm.
    let mut r = well();
    r.production_service = Some(id.clone());
    down(&mut r.services[3]);
    r.production_silent = Some(Duration::from_secs(599));
    let entries: Vec<Entry> = event_set()
        .into_iter()
        .filter(|e| e.name != "restreamer")
        .collect();
    assert!(!judge(&entries, &r, &[]).contains_key(&key));
    r.production_silent = Some(Duration::from_secs(601));
    assert_eq!(
        wrongs(&judge(&entries, &r, &[])),
        [(
            key.as_str(),
            "restreamer: production not read for 10 min",
            "restreamer"
        )]
    );
    // Its event entry says it already: a part of that.
    assert_eq!(part(&look(&r), &key), Some("event:restreamer"));
}

#[test]
fn most_of_what_answered_going_silent_at_once_is_one_network_alarm() {
    // The box's own link down for 75 s made 14 alarms: everything it
    // reads over the LAN fell silent within a minute.
    let mut r = well();
    for s in &mut r.services {
        s.error = Some("timed out".into());
        s.age_s = Some(75);
    }
    for n in &mut r.video.nodes {
        n.error = Some("timed out".into());
        n.age_s = Some(80);
    }
    for c in &mut r.video.connections {
        c.age_s = Some(80);
    }
    r.clocks.services[0].error = Some("timed out".into());
    r.clocks.services[0].age_s = Some(70);
    let l = look(&r);
    assert_eq!(
        wrongs(&l),
        [(
            "network",
            "mcontrol hears nothing from 11 of 11",
            "dcontroller"
        )]
    );
    for key in [
        "silent:strih-snv",
        "silent:stream-snv",
        "event:cam2",
        "event:shading",
        "event:TV 2",
        &format!("still:{LINE2}"),
    ] {
        assert_eq!(part(&l, key), Some("network"), "{key}");
    }
    // An hour on, the same.
    for s in &mut r.services {
        s.age_s = Some(3675);
    }
    for n in &mut r.video.nodes {
        n.age_s = Some(3680);
    }
    r.clocks.services[0].age_s = Some(3670);
    assert_eq!(keys(&look(&r)), ["network"]);
    // One box gone is no network: it is its own.
    let mut r = well();
    node_down(&mut r, "strih-snv");
    host_down(&mut r, STRIH);
    assert_eq!(keys(&look(&r)), ["silent:strih-snv"]);
}

#[test]
fn a_strih_that_vswitcher_cuts_is_judged_as_an_obs_box_by_its_own_name() {
    // #329: silent, it takes its lines' alarms, for vswitcher to act on.
    let mut r = well();
    let n = r.video.nodes.iter_mut().find(|n| n.name == "strih-snv");
    n.unwrap().kind = "vswitcher".into();
    r.services.push(service(
        &format!("{STRIH}:8780"),
        json!({"app": "vswitcher", "health": "ok",
            "machine": {"name": "strih-snv", "addresses": [STRIH]}}),
    ));
    let i = r.services.len() - 1;
    let mut still = r.clone();
    down(&mut r.services[i]);
    for id in [LINE2, LINE3] {
        conn(&mut r, id).received = Some(0);
    }
    let l = look(&r);
    assert_eq!(
        l.get("silent:strih-snv").map(|v| match v {
            Verdict::Wrong(w) => (w.words.as_str(), w.project.as_str()),
            _ => ("", ""),
        }),
        Some(("vswitcher on strih-snv does not answer", "vswitcher"))
    );
    assert_eq!(
        part(&l, &format!("still:{LINE2}")),
        Some("silent:strih-snv")
    );
    // One line that stands still is vswitcher's to look at too.
    conn(&mut still, LINE2).received = Some(0);
    let l = look(&still);
    assert!(
        wrongs(&l).iter().any(|w| w.2 == "vswitcher") && !wrongs(&l).iter().any(|w| w.2 == "obs"),
        "{:?}",
        wrongs(&l)
    );
}

#[test]
fn a_stream_pc_that_streamer_has_is_judged_by_streamers_own_words() {
    // #434: OBS is installed beside it, off, as the way back.
    let mut r = well();
    let on = |port: u16, app: &str, state: &str| {
        service(
            &format!("{STREAM}:{port}"),
            json!({"app": app, "health": "ok", "contract": 2, "state": state,
                "machine": {"name": "stream-snv", "addresses": [STREAM]}}),
        )
    };
    r.services.push(on(8899, "obs", "off"));
    r.services.push(on(8893, "machine", "on"));
    assert_eq!(
        keys(&look(&r)),
        ["silent:stream-snv"],
        "as an OBS box it would be dead"
    );
    r.services.push(on(8785, "streamer", "on"));
    let i = r.services.len() - 1;
    let n = r.video.nodes.iter_mut().find(|n| n.name == "stream-snv");
    n.unwrap().kind = "streamer".into();
    assert_eq!(keys(&look(&r)), [] as [&str; 0]);
    // Its trouble is said in its words, for it to act on.
    let mut bad = r.clone();
    bad.services[i].health = Some("bad".into());
    bad.services[i].problems = vec!["Vysielanie nejde von, streamer sa pripája znova".into()];
    assert_eq!(
        wrongs(&look(&bad)),
        [(
            "obs:stream-snv",
            "streamer on stream-snv: Vysielanie nejde von, streamer sa pripája znova",
            "streamer"
        )]
    );
    let said = |r: &Reads| match look(r).get("silent:stream-snv") {
        Some(Verdict::Wrong(w)) => (w.words.clone(), w.project.clone()),
        v => panic!("{v:?}"),
    };
    // It runs, and does not say what comes to it.
    node_down(&mut r, "stream-snv");
    let e = node_gone(
        r.video
            .nodes
            .iter()
            .find(|n| n.name == "stream-snv")
            .unwrap(),
    );
    let words = format!(
        "streamer on stream-snv: what comes to it is not read: {}",
        e.unwrap()
    );
    assert_eq!(said(&r), (words, "streamer".into()));
    // It ended: the PC's other services answer on.
    down(&mut r.services[i]);
    assert_eq!(
        said(&r),
        (
            "streamer on stream-snv does not run".into(),
            "streamer".into()
        )
    );
}

#[test]
fn a_dead_vswitcher_is_not_its_whole_pc_while_another_service_there_answers() {
    // #329: the node is read from vswitcher's own port, so it falls silent
    // with it, where OBS's follower answers on.
    let mut r = well();
    let n = r.video.nodes.iter_mut().find(|n| n.name == "strih-snv");
    n.unwrap().kind = "vswitcher".into();
    let on = |port: u16, app: &str| {
        service(
            &format!("{STRIH}:{port}"),
            json!({"app": app, "health": "ok",
                "machine": {"name": "strih-snv", "addresses": [STRIH]}}),
        )
    };
    r.services.push(on(8780, "vswitcher"));
    let i = r.services.len() - 1;
    r.services.push(on(8893, "machine"));
    node_down(&mut r, "strih-snv");
    down(&mut r.services[i]);
    let said = |r: &Reads| match look(r).get("silent:strih-snv") {
        Some(Verdict::Wrong(w)) => (w.words.clone(), w.project.clone()),
        v => panic!("{v:?}"),
    };
    assert_eq!(
        said(&r),
        (
            "vswitcher on strih-snv does not run".into(),
            "vswitcher".into()
        )
    );
    // Another program of that PC that fails then is said by itself.
    let shading = format!("{STRIH}:8770");
    let mut two = r.clone();
    down(two.services.iter_mut().find(|s| s.id == shading).unwrap());
    let l = look(&two);
    assert!(
        matches!(l.get("event:shading"), Some(Verdict::Wrong(_))),
        "{:?}",
        l.get("event:shading")
    );
    // With nothing on that PC answering, the PC is what is gone.
    host_down(&mut r, STRIH);
    assert!(
        said(&r).0.starts_with("strih-snv: no answer"),
        "{:?}",
        said(&r)
    );
}

#[test]
fn an_obs_that_does_not_run_on_a_box_that_answers_is_the_boxs_one_alarm() {
    // 20.12.2026 20:26:03-20:29:54 strih's OBS was down while camera-box's
    // log follower on its port answered: five alarms, none said OBS.
    let obs = |r: &mut Reads| {
        r.services.push(service(
            &format!("{STRIH}:8899"),
            json!({"app": "obs", "health": "ok",
                "machine": {"name": "strih-snv", "addresses": [STRIH]}}),
        ));
        r.services.len() - 1
    };
    let mut r = well();
    let i = obs(&mut r);
    down(&mut r.services[i]);
    for id in [LINE2, LINE3, GRAPHICS] {
        conn(&mut r, id).received = Some(0);
    }
    r.dante
        .devices
        .devices
        .retain(|d| d.name != "strih-snv-obs");
    let l = look(&r);
    assert_eq!(
        wrongs(&l),
        [(
            "silent:strih-snv",
            // Its status is silent: OBS may be down or its whole box away
            // (trial of 25.12.2026: "does not run" of an OBS that ran on).
            "OBS on strih-snv does not answer",
            "obs"
        )]
    );
    for key in [
        &format!("still:{LINE2}"),
        "event:graphics",
        "event:strih PC",
    ] {
        assert_eq!(part(&l, key), Some("silent:strih-snv"), "{key}");
    }
    // What else runs on the box is judged as before: its own fault.
    assert_eq!(l.get("event:shading"), Some(&Verdict::Over("")));
    down(&mut r.services[2]);
    let l = look(&r);
    assert!(
        matches!(l.get("event:shading"), Some(Verdict::Wrong(_))),
        "{:?}",
        l.get("event:shading")
    );
    // Its own trouble is said apart and takes nothing (second review).
    let mut r = well();
    let i = obs(&mut r);
    r.services[i].health = Some("bad".into());
    r.services[i].problems = vec!["the program froze".into()];
    assert_eq!(
        wrongs(&look(&r)),
        [(
            "obs:strih-snv",
            "OBS on strih-snv: the program froze",
            "obs"
        )]
    );
    // Without its service: every input that counts frames stands still.
    let mut r = well();
    for id in [LINE2, LINE3, GRAPHICS] {
        conn(&mut r, id).received = Some(0);
    }
    let l = look(&r);
    assert_eq!(
        wrongs(&l),
        [(
            "silent:strih-snv",
            "OBS on strih-snv: no input receives frames",
            "obs"
        )]
    );
    // One input of several standing still is that line's.
    let mut r = well();
    conn(&mut r, LINE2).received = Some(0);
    assert_eq!(keys(&look(&r)), [format!("still:{LINE2}").as_str()]);
}

#[test]
fn a_line_with_no_stored_read_cannot_be_told_and_the_store_that_failed_is_said() {
    // A DB that took no writes: an open loss alarm ended "over" while the
    // line lost 40 pictures every 10 s.
    let mut r = well();
    stored(&mut r);
    r.losses.as_mut().unwrap().remove(LINE2);
    let l = look(&r);
    assert!(!l.contains_key(&format!("lost:{LINE2}")));
    assert_eq!(
        wrongs(&l),
        [(
            "reader:history",
            "history DB: video reads not stored",
            "dcontroller"
        )]
    );
    // An old row is no read of now either.
    let mut r = well();
    stored(&mut r);
    r.losses.as_mut().unwrap().get_mut(LINE3).unwrap().newest = r.unix - 120;
    assert!(!look(&r).contains_key(&format!("lost:{LINE3}")));
    // The DB answered with an error.
    let mut r = well();
    r.history = Some("disk I/O error".into());
    assert_eq!(
        wrongs(&look(&r)),
        [(
            "reader:history",
            "history DB: disk I/O error",
            "dcontroller"
        )]
    );
}

#[test]
fn a_camera_left_out_of_the_map_is_not_judged_nor_what_names_it() {
    // A camera switched off and left out (not today): its entry, its
    // shading and its screen made three alarms.
    let mut r = well();
    node_down(&mut r, "cam3");
    host_down(&mut r, CAM3);
    r.services[2].status["cameras"]["cam3"]["control"] = json!("relay-unreachable");
    r.video.left_out = vec!["cam3".into()];
    let l = look(&r);
    assert_eq!(wrongs(&l), []);
    for key in ["event:cam3", "event:cam3 shading", "event:cam3 screen"] {
        assert_eq!(
            l.get(key),
            Some(&Verdict::Over("left out of the Map")),
            "{key}"
        );
    }
}

/// OBS on strih as a rig service of its box (`:8899`), its status `status`.
fn strih_obs(r: &mut Reads, status: serde_json::Value) -> usize {
    let mut s = json!({"app": "obs", "health": "ok",
        "machine": {"name": "strih-snv", "addresses": [STRIH]}});
    for (k, v) in status.as_object().unwrap() {
        s[k] = v.clone();
    }
    r.services.push(service(&format!("{STRIH}:8899"), s));
    r.services.len() - 1
}

#[test]
fn an_obs_that_says_one_input_lost_its_picture_is_that_inputs_fault_never_obs_down() {
    // 20.12.2026: cam2 switched off, strih's OBS said "Kamera 2: obraz
    // vypadol" (health bad), and the judge took it for OBS down: cam3's
    // 193 pictures that never came and the program's 100 were its parts.
    let mut r = well();
    strih_obs(
        &mut r,
        json!({"health": "bad", "problems": ["Kamera 2: obraz vypadol"]}),
    );
    node_down(&mut r, "cam2");
    host_down(&mut r, CAM2);
    conn(&mut r, LINE2).received = Some(0);
    let missing = |n| Lost {
        nothing: n,
        ..Lost::default()
    };
    lost(&mut r, LINE3, missing(193));
    lost(&mut r, PGM, missing(100));
    let l = look(&r);
    assert_eq!(
        keys(&l),
        [
            "event:cam2",
            &format!("lost:{PGM}"),
            &format!("lost:{LINE3}"),
        ]
    );
    assert_eq!(l.get("silent:strih-snv"), Some(&Verdict::Over("")));
    assert_eq!(part(&l, "obs:strih-snv"), Some("event:cam2"));
    // Any other trouble of OBS is its own alarm and takes nothing.
    let mut r = well();
    let why = "OBS beží, ale už 20 s nevykresľuje program";
    strih_obs(&mut r, json!({"health": "bad", "problems": [why]}));
    lost(&mut r, LINE3, missing(193));
    let words = format!("OBS on strih-snv: {why}");
    assert_eq!(
        wrongs(&look(&r)),
        [
            (
                format!("lost:{LINE3}").as_str(),
                "cam3 → strih-snv: never arrived 193 · late 0 · damaged 0 in 5 min",
                "obs"
            ),
            ("obs:strih-snv", words.as_str(), "obs"),
        ]
    );
    // strih's OBS dead: stream's OBS saying its program from strih lost
    // its picture is strih's alarm.
    let mut r = well();
    let i = strih_obs(&mut r, json!({}));
    down(&mut r.services[i]);
    for id in [LINE2, LINE3, GRAPHICS, PGM] {
        conn(&mut r, id).received = Some(0);
    }
    r.services.push(service(
        &format!("{STREAM}:8899"),
        json!({"app": "obs", "health": "bad",
            "problems": ["Program zo strih-snv: obraz vypadol"],
            "machine": {"name": "stream-snv", "addresses": [STREAM]}}),
    ));
    let l = look(&r);
    assert_eq!(keys(&l), ["silent:strih-snv"]);
    assert_eq!(part(&l, "obs:stream-snv"), Some("silent:strih-snv"));
}

#[test]
fn obs_started_again_during_a_production_is_its_own_alarm_with_the_time_and_count() {
    // An OBS that crashed and was back within 30 s was said nowhere.
    let at = 1_797_881_979; // 21.12.2026 20:39:39 in Bratislava
    let mut r = well();
    r.restarts = vec![("stream-snv".into(), at, 1)];
    let l = look(&r);
    assert_eq!(
        wrongs(&l),
        [(
            "restart:stream-snv",
            "OBS on stream-snv started again at 20:39",
            "obs"
        )]
    );
    let Some(Verdict::Wrong(w)) = l.get("restart:stream-snv") else {
        panic!()
    };
    assert_eq!(
        (w.confirm, w.clear),
        (Duration::ZERO, Duration::from_secs(600)),
        "a second one within 10 minutes is the same row"
    );
    r.restarts = vec![("stream-snv".into(), at + 300, 2)];
    assert_eq!(
        wrongs(&look(&r)),
        [(
            "restart:stream-snv",
            "OBS on stream-snv started again at 20:44, 2 times in 10 min",
            "obs"
        )]
    );
    // The looks after: over, so it ends after its clear time.
    r.restarts.clear();
    assert_eq!(look(&r).get("restart:stream-snv"), Some(&Verdict::Over("")));
}

#[test]
fn a_time_is_said_by_bratislavas_clock_summer_and_winter() {
    assert_eq!(local_hhmm(1_797_881_979), "20:39");
    assert_eq!(local_hhmm(1_782_929_100), "20:05");
    // The night the clocks go forward and back.
    assert_eq!(local_hhmm(1_774_745_940), "01:59");
    assert_eq!(local_hhmm(1_774_746_000), "03:00");
    assert_eq!(local_hhmm(1_792_889_940), "02:59");
    assert_eq!(local_hhmm(1_792_890_000), "02:00");
}

#[test]
fn most_of_the_dante_devices_vanishing_together_is_one_alarm() {
    // The switch behind the box's card: every device entry was an alarm.
    let mut r = well();
    r.dante.devices.devices.retain(|d| d.name == "dsg");
    r.dante.devices.devices[0].name = "wireless-mics".into();
    let mut ago = 20;
    for name in ["dsg", "strih-snv-obs", "stream-snv-obs", "amp", "mbc-snv"] {
        r.dante_gone.push((name.into(), Duration::from_secs(ago)));
        ago += 5;
    }
    // One gone yesterday is not of it.
    r.dante_gone
        .push(("old-amp".into(), Duration::from_secs(86_400)));
    let l = look(&r);
    assert_eq!(
        wrongs(&l),
        [("dante", "Dante network: 5 of 6 devices gone", "dcontroller")]
    );
    for key in ["event:mixer", "event:strih PC", "event:stream PC"] {
        assert_eq!(part(&l, key), Some("dante"), "{key}");
    }
    // Minutes later one more leaves: still the one fault.
    for g in &mut r.dante_gone {
        g.1 += Duration::from_secs(300);
    }
    r.dante_gone.push(("late".into(), Duration::from_secs(5)));
    assert_eq!(keys(&look(&r)), ["dante"]);
    // One device gone is its own.
    let mut r = well();
    r.dante.devices.devices.retain(|d| d.name != "dsg");
    r.dante_gone.push(("dsg".into(), Duration::from_secs(20)));
    assert_eq!(keys(&look(&r)), ["event:mixer"]);
    assert_eq!(look(&r).get("dante"), Some(&Verdict::Over("")));
}

/// The graphics PC (#307): one application, its Dante device under a name
/// that does not say the PC's, and the PC's mDNS hub.
const GFX: &str = "10.0.0.41";

fn graphics_pc(r: &mut Reads) {
    let mut app = service(
        &format!("{GFX}:8920"),
        json!({"app": "songplayer", "health": "ok",
            "machine": {"name": "resolume-snv", "addresses": [GFX]}}),
    );
    app.age_s = Some(1);
    r.services.push(app);
    r.services.push(hub("resolume-snv", GFX, "10.7.0.41"));
    r.dante.devices.devices.push(api::Device {
        name: "songplayer-snv".into(),
        ..api::Device::default()
    });
    r.dante_at
        .insert("songplayer-snv".into(), "10.7.0.41:4440".into());
}

fn gfx_hub(r: &mut Reads) -> &mut svc::Service {
    let id = format!("{GFX}:8712");
    r.services.iter_mut().find(|s| s.id == id).unwrap()
}

/// The event set with entries of the graphics PC.
fn look_gfx(r: &Reads, more: &[&str]) -> Look {
    let mut entries = event_set();
    for toml in more {
        entries.push(toml::from_str(toml).unwrap());
    }
    judge(&entries, r, &[])
}

const MUSIC: &str = "name = \"music\"\ndevice = \"songplayer-snv\"";
const PLAYER: &str = "name = \"player\"\nservice = \"10.0.0.41:8920\"";
const GFX_HUB: &str = "mdns-hub:10.0.0.41:8712";

#[test]
fn a_pcs_mdns_hub_that_died_is_one_alarm_with_its_pcs_devices() {
    let mut r = well();
    graphics_pc(&mut r);
    let l = look_gfx(&r, &[MUSIC, PLAYER]);
    assert_eq!(wrongs(&l), []);
    assert_eq!(l.get(GFX_HUB), Some(&Verdict::Over("")));
    // Silent: its PC's device leaves the network with it.
    down(gfx_hub(&mut r));
    left(&mut r, "songplayer-snv");
    let l = look_gfx(&r, &[MUSIC, PLAYER]);
    let words = "mDNS hub on resolume-snv does not answer";
    assert_eq!(wrongs(&l), [(GFX_HUB, words, "dstack")]);
    assert_eq!(part(&l, "event:music"), Some(GFX_HUB));
    let Some(Verdict::Wrong(w)) = l.get(GFX_HUB) else {
        panic!()
    };
    assert_eq!(
        w.read.as_ref().map(|r| (r.kind, r.target.as_str())),
        Some((ReadKind::Service, "10.0.0.41:8712"))
    );
    // Another PC's device that leaves is its own.
    left(&mut r, "dsg");
    assert_eq!(
        keys(&look_gfx(&r, &[MUSIC, PLAYER])),
        ["event:mixer", GFX_HUB]
    );
}

#[test]
fn a_mdns_hub_that_reads_bad_is_an_alarm_in_its_words() {
    let mut r = well();
    graphics_pc(&mut r);
    let h = gfx_hub(&mut r);
    h.health = Some("bad".into());
    h.problems = vec!["a device's lookups got no query socket (not bound)".into()];
    left(&mut r, "songplayer-snv");
    let l = look_gfx(&r, &[MUSIC, PLAYER]);
    let words = "mDNS hub on resolume-snv: a device's lookups got no query socket (not bound)";
    assert_eq!(wrongs(&l), [(GFX_HUB, words, "dstack")]);
    assert_eq!(part(&l, "event:music"), Some(GFX_HUB));
    // `warn` is amber on the Map, no alarm; its reader stands still:
    // nobody can tell.
    gfx_hub(&mut r).health = Some("warn".into());
    assert_eq!(keys(&look_gfx(&r, &[MUSIC, PLAYER])), ["event:music"]);
    gfx_hub(&mut r).age_s = Some(i64::try_from(STUCK.as_secs()).unwrap() + 1);
    assert!(!look_gfx(&r, &[]).contains_key(GFX_HUB));
}

#[test]
fn a_pc_that_is_off_as_a_whole_is_one_alarm_with_its_hub_a_part() {
    let mut r = well();
    graphics_pc(&mut r);
    host_down(&mut r, GFX);
    left(&mut r, "songplayer-snv");
    // The event needs its application: that entry says it.
    let l = look_gfx(&r, &[MUSIC, PLAYER]);
    assert_eq!(keys(&l), ["event:player"]);
    for key in [GFX_HUB, "event:music"] {
        assert_eq!(part(&l, key), Some("event:player"), "{key}");
    }
    // It needs the device alone: the hub's says that the PC is off.
    assert_eq!(
        wrongs(&look_gfx(&r, &[MUSIC])),
        [(GFX_HUB, "resolume-snv does not answer", "dstack")]
    );
    // It needs nothing there: off is no fault of the event.
    assert_eq!(keys(&look_gfx(&r, &[])), Vec::<String>::new());
    // An OBS box: its node's silence says it.
    let mut r = well();
    node_down(&mut r, "strih-snv");
    host_down(&mut r, STRIH);
    left(&mut r, "strih-snv-obs");
    let l = look(&r);
    assert_eq!(keys(&l), ["silent:strih-snv"]);
    let its = format!("mdns-hub:{STRIH}:8712");
    assert_eq!(part(&l, &its), Some("silent:strih-snv"));
}

#[test]
fn a_mdns_hub_on_a_box_left_out_of_the_map_is_not_judged() {
    let mut r = well();
    r.video.left_out = vec!["strih-snv".into()];
    node_down(&mut r, "strih-snv");
    host_down(&mut r, STRIH);
    let its = format!("mdns-hub:{STRIH}:8712");
    assert_eq!(
        look(&r).get(&its),
        Some(&Verdict::Over("left out of the Map"))
    );
}

#[test]
fn devices_that_left_with_their_pcs_hub_are_not_the_dante_network() {
    // Three on the hub's PC, as many as are still listed.
    let mut r = well();
    graphics_pc(&mut r);
    down(gfx_hub(&mut r));
    r.dante.devices.devices.truncate(3);
    r.dante_gone.clear();
    for name in ["songplayer-snv", "arena", "keys"] {
        r.dante_at.insert(name.into(), "10.7.0.41:4440".into());
        r.dante_gone.push((name.into(), Duration::from_secs(20)));
    }
    let l = look_gfx(&r, &[MUSIC]);
    assert_eq!(l.get("dante"), Some(&Verdict::Over("")));
    assert!(matches!(l.get(GFX_HUB), Some(Verdict::Wrong(_))));
}

#[test]
fn a_device_already_said_off_does_not_join_a_hub_that_fails_later() {
    let mut r = well();
    graphics_pc(&mut r);
    left(&mut r, "songplayer-snv");
    gfx_hub(&mut r).health = Some("bad".into());
    let mut entries = event_set();
    entries.push(toml::from_str(MUSIC).unwrap());
    // Also once the hub's own is open.
    for open in [&["event:music"][..], &["event:music", GFX_HUB]] {
        let open: Vec<String> = open.iter().map(|k| (*k).to_owned()).collect();
        assert_eq!(keys(&judge(&entries, &r, &open)), ["event:music", GFX_HUB]);
    }
}

#[test]
fn a_mdns_hub_the_event_names_is_its_entry_and_one_never_heard_is_not_judged() {
    let mut r = well();
    graphics_pc(&mut r);
    down(gfx_hub(&mut r));
    let named = "name = \"hub\"\nservice = \"10.0.0.41:8712\"";
    let l = look_gfx(&r, &[named]);
    assert_eq!(keys(&l), ["event:hub"]);
    assert_eq!(part(&l, GFX_HUB), Some("event:hub"));
    // Known by its last word of the run before (#345), not asked yet or
    // silent since: no verdict, so an alarm of it open from before stays,
    // and what leaves the network now is not its doing.
    for error in [svc::NOT_ASKED, "timed out"] {
        let h = gfx_hub(&mut r);
        (h.error, h.age_s, h.health) = (Some(error.into()), None, None);
        let l = judge(&event_set(), &r, &[GFX_HUB.to_owned()]);
        assert_eq!(l.get(GFX_HUB), None, "{error}");
        let mut off = r.clone();
        off.dante.devices.devices.truncate(3);
        for name in ["songplayer-snv", "arena", "keys"] {
            off.dante_at.insert(name.into(), "10.7.0.41:4440".into());
            off.dante_gone.push((name.into(), Duration::from_secs(20)));
        }
        assert!(
            matches!(look_gfx(&off, &[]).get("dante"), Some(Verdict::Wrong(_))),
            "{error}"
        );
    }
    // Its machine service lists it: it is there, and asked and silent it is
    // judged; before it was asked it is not.
    for (error, judged) in [(svc::NOT_ASKED, false), ("timed out", true)] {
        let h = gfx_hub(&mut r);
        (h.error, h.listed_by) = (Some(error.into()), Some(format!("{GFX}:8893")));
        let l = look_gfx(&r, &[]);
        assert_eq!(l.contains_key(GFX_HUB), judged, "{error}");
        assert_eq!(
            matches!(l.get(GFX_HUB), Some(Verdict::Wrong(_))),
            judged,
            "{error}"
        );
    }
    // Never heard: nobody knows it for a hub, and an alarm open from before
    // stays.
    let h = gfx_hub(&mut r);
    *h = svc::Service {
        id: h.id.clone(),
        host: h.host.clone(),
        error: Some("timed out".into()),
        ..svc::Service::default()
    };
    let l = judge(&event_set(), &r, &[GFX_HUB.to_owned()]);
    assert_eq!(l.get(GFX_HUB), None);
}

#[test]
fn a_lines_missing_pictures_while_its_camera_loses_them_at_capture_are_that_alarm() {
    let mut r = well();
    lost(
        &mut r,
        "capture:cam2",
        Lost {
            lost: 3,
            covered: 60,
            ..Lost::default()
        },
    );
    let line = |nothing| Lost {
        nothing,
        ..Lost::default()
    };
    lost(&mut r, LINE2, line(5));
    let l = look(&r);
    assert_eq!(keys(&l), ["capture:cam2"]);
    assert_eq!(part(&l, &format!("lost:{LINE2}")), Some("capture:cam2"));
    // Far more than the camera lost: the way there loses them too.
    lost(&mut r, LINE2, line(4_000));
    assert_eq!(
        keys(&look(&r)),
        ["capture:cam2".to_owned(), format!("lost:{LINE2}")]
    );
}

/// A fault put on SNV's rig: its name, what it does, what it must make.
type Fault = (&'static str, fn(&mut Reads), Vec<String>);

/// One fault each.
fn faults() -> Vec<Fault> {
    vec![
        (
            "strih's OBS dead",
            |r| {
                let i = strih_obs(r, json!({}));
                down(&mut r.services[i]);
                for id in [LINE2, LINE3, GRAPHICS, PGM] {
                    conn(r, id).received = Some(0);
                }
            },
            vec!["silent:strih-snv".into()],
        ),
        (
            "cam3 switched off",
            |r| {
                node_down(r, "cam3");
                host_down(r, CAM3);
                conn(r, LINE3).received = Some(0);
            },
            vec!["event:cam3".into()],
        ),
        (
            "cam2 loses pictures at its capture",
            |r| {
                lost(
                    r,
                    "capture:cam2",
                    Lost {
                        lost: 3,
                        covered: 60,
                        ..Lost::default()
                    },
                );
                lost(
                    r,
                    LINE2,
                    Lost {
                        nothing: 4,
                        ..Lost::default()
                    },
                );
            },
            vec!["capture:cam2".into()],
        ),
        (
            "the mixer off the Dante network",
            |r| {
                r.dante.devices.devices.retain(|d| d.name != "dsg");
                r.dante_gone.push(("dsg".into(), Duration::from_secs(20)));
            },
            vec!["event:mixer".into()],
        ),
        (
            "stream's sound card loses what it receives",
            |r| r.receives = vec![receiver("stream-snv-obs", 900, 1)],
            vec!["losing:stream-snv-obs".into()],
        ),
        (
            "nothing of the songs arrives at the FOH card",
            |r| {
                unfed(
                    r,
                    "foh-card-snv",
                    &[("songplayer-snv", 27), ("songplayer-snv", 28)],
                )
            },
            vec!["unfed:foh-card-snv".into()],
        ),
        (
            "strih's mDNS hub dead",
            |r| {
                let id = format!("{STRIH}:8712");
                down(r.services.iter_mut().find(|s| s.id == id).unwrap());
                left(r, "strih-snv-obs");
            },
            vec![format!("mdns-hub:{STRIH}:8712")],
        ),
        (
            "a stage TV without its page",
            |r| r.services[4].status["tv"]["3"]["health"] = json!("bad"),
            vec!["event:TV 3".into()],
        ),
        (
            "a clock lost its lock",
            |r| r.clocks.nodes[4] = clock("amp", false),
            vec!["clock:amp".into()],
        ),
        (
            "restreamer says stream's OBS does not stream",
            |r| {
                r.production_service = Some(format!("{STREAM}:8910"));
                r.services[3].health = Some("bad".into());
                r.services[3].problems = vec!["stream OBS is not streaming".into()];
            },
            vec![format!("production:{STREAM}:8910")],
        ),
        (
            "stream's OBS started again",
            |r| r.restarts.push(("stream-snv".into(), r.unix, 1)),
            vec!["restart:stream-snv".into()],
        ),
    ]
}

#[test]
fn each_fault_alone_and_any_two_independent_ones_are_each_said() {
    let said = |fs: &[fn(&mut Reads)]| {
        let mut r = well();
        for f in fs {
            f(&mut r);
        }
        let mut k: Vec<String> = keys(&look(&r)).into_iter().map(str::to_owned).collect();
        k.sort();
        k
    };
    let all = faults();
    for (name, f, want) in &all {
        assert_eq!(&said(&[*f]), want, "{name}");
    }
    for (i, (a, fa, wa)) in all.iter().enumerate() {
        for (b, fb, wb) in &all[i + 1..] {
            let mut want: Vec<String> = wa.iter().chain(wb).cloned().collect();
            want.sort();
            assert_eq!(said(&[*fa, *fb]), want, "{a} + {b}");
        }
    }
}

#[test]
fn a_reader_that_stands_still_is_the_alarm_and_its_last_good_values_say_nothing() {
    let old = Some(i64::try_from(STUCK.as_secs()).unwrap() + 1);
    let mut r = well();
    for s in &mut r.services {
        s.age_s = old;
    }
    for n in &mut r.video.nodes {
        n.age_s = old;
    }
    for c in &mut r.video.connections {
        c.age_s = old;
    }
    r.clocks.services[0].age_s = old;
    r.clocks.nodes.clear();
    r.clocks_silent = Some(STUCK + Duration::from_secs(1));
    r.dante.silent = STUCK + Duration::from_secs(1);
    let l = look(&r);
    assert_eq!(
        wrongs(&l),
        [
            ("reader:clocks", "device clocks: not read", "dcontroller"),
            ("reader:dante", "Dante network: not read", "dcontroller"),
            ("reader:dsync", "dsync services: not read", "dcontroller"),
            ("reader:services", "rig services: not read", "dcontroller"),
            ("reader:video", "video network: not read", "dcontroller"),
        ]
    );
    // Nothing else is judged but the devices the list still has (and the
    // node list itself).
    let rest: Vec<&str> = l
        .iter()
        .filter(|(k, v)| !k.starts_with("reader:") && !matches!(v, Verdict::Part(_)))
        .map(|(k, _)| k.as_str())
        .collect();
    assert_eq!(
        rest,
        ["event:mixer", "event:stream PC", "event:strih PC", "list"]
    );
    // A rig that is off is not a reader that stands still: each asked one
    // carries its error.
    let mut r = well();
    for h in [STRIH, STREAM, CAM2, CAM3, "10.0.0.5"] {
        host_down(&mut r, h);
    }
    for s in &mut r.services {
        s.age_s = Some(90_000);
    }
    assert!(!keys(&look(&r)).contains(&"reader:services"));
}

#[test]
fn discovery_that_does_not_run_is_the_alarm_of_all_its_devices() {
    let mut r = well();
    r.dante.devices.enabled = false;
    r.dante.devices.error = Some("eth1 has no IPv4 address".into());
    r.dante.devices.devices.clear();
    let l = look(&r);
    assert_eq!(
        wrongs(&l),
        [(
            "reader:dante",
            "Dante discovery does not run: eth1 has no IPv4 address",
            "dcontroller"
        )]
    );
    assert_eq!(part(&l, "event:mixer"), Some("reader:dante"));
}

#[test]
fn right_after_the_start_nothing_is_said_of_what_was_not_read() {
    let mut r = well();
    r.ran = Duration::from_secs(5);
    for s in &mut r.services {
        *s = svc::Service {
            id: s.id.clone(),
            host: s.host.clone(),
            error: Some(svc::NOT_ASKED.into()),
            ..svc::Service::default()
        };
    }
    r.dante.devices.devices.clear();
    r.dante.ran = Duration::from_secs(5);
    r.video = api::VideoReport::default();
    r.clocks = api::Clocks::default();
    r.clocks_silent = None;
    let l = look(&r);
    assert!(l.keys().all(|k| k.starts_with("reader:")), "{l:?}");
    assert_eq!(wrongs(&l), []);
    // The list read, its nodes not asked yet.
    r.video = well().video;
    r.video.connections.clear();
    for n in &mut r.video.nodes {
        n.error = Some(svc::NOT_ASKED.into());
        n.age_s = None;
    }
    let l = look(&r);
    assert_eq!(wrongs(&l), []);
    assert!(!l.contains_key("silent:strih-snv") && !l.contains_key("event:program"));
    // The same after the time a running reader needs: it stands still.
    r.ran = STUCK + Duration::from_secs(1);
    assert_eq!(keys(&look(&r)), ["reader:services", "reader:video"]);
    // Discovery has run long enough: what it does not list is off.
    r.dante.ran = SETTLE;
    let l = look(&r);
    assert!(keys(&l).contains(&"event:mixer"));
}

#[test]
fn a_node_list_never_read_is_the_alarm_of_all_it_names() {
    // strih-pp serves the list: off since before this server started.
    let mut r = well();
    host_down(&mut r, STRIH);
    r.video = api::VideoReport {
        discovery_error: Some("no route to host".into()),
        ..api::VideoReport::default()
    };
    let l = look(&r);
    assert_eq!(
        wrongs(&l),
        [("list", "video node list: not read: no route to host", "obs")]
    );
    for key in [
        "event:program",
        "event:shading",
        "event:cam2 shading",
        "event:cam3 screen",
    ] {
        assert_eq!(part(&l, key), Some("list"), "{key}");
    }
    // Read once, its nodes are asked one by one whatever the list says.
    let mut r = well();
    r.video.discovery_error = Some("no route to host".into());
    let l = look(&r);
    assert_eq!(wrongs(&l), []);
    assert_eq!(l.get("list"), Some(&Verdict::Over("")));
}

#[test]
fn an_open_alarm_whose_thing_is_gone_is_over_and_says_so() {
    let why = |r: &Reads, key: &str| match judge(&event_set(), r, &[key.to_owned()]).get(key) {
        Some(Verdict::Over(why)) => Some(*why),
        _ => None,
    };
    let r = well();
    for (key, want) in [
        ("event:old TV", Some("no longer in the event set")),
        (
            "lost:jxs:strih-snv:JXS cam9 src",
            Some("no longer reported"),
        ),
        (
            "still:jxs:strih-snv:JXS cam9 src",
            Some("no longer reported"),
        ),
        ("silent:strih-old", Some("no longer in the video node list")),
        ("capture:cam9", Some("no longer in the video node list")),
        ("clock:old-amp", Some("no longer on the network")),
        ("losing:old-amp", Some("no longer on the network")),
        ("unfed:old-amp", Some("no longer on the network")),
        ("clock-service:10.0.0.9:8898", Some("no longer asked")),
        ("mdns-hub:10.0.0.9:8712", Some("no longer asked")),
        ("a:word of a newer version", None),
    ] {
        assert_eq!(why(&r, key), want, "{key}");
    }
    let mut out = well();
    out.video.left_out = vec!["cam3".into(), "strih-snv".into()];
    for key in ["capture:cam3", "silent:strih-snv", &format!("lost:{LINE3}")] {
        assert_eq!(why(&out, key), Some("left out of the Map"), "{key}");
    }
    // A clock whose device is listed but silent, a travelling PC that left.
    let mut r = well();
    r.clocks.nodes.clear();
    assert_eq!(why(&r, "clock:dsg"), None);
    r.clocks.services[0].error = Some("timed out".into());
    let pc = format!("clock-service:{STRIH}:8898");
    assert_eq!(why(&r, &pc), None, "silence ends nothing");
    r.clocks.services[0].may_be_off = true;
    assert_eq!(why(&r, &pc), Some("not there"));
    // Not read yet, nobody can tell.
    let mut r = well();
    r.video = api::VideoReport::default();
    assert_eq!(why(&r, "lost:jxs:strih-snv:JXS cam9 src"), None);
    assert_eq!(why(&r, "capture:cam9"), None);
}

#[test]
fn an_app_s_project_is_its_own_name_but_for_the_ones_called_otherwise() {
    for (app, of) in [
        (Some("restreamer"), "restreamer"),
        (Some("bkshading"), "shading"),
        (Some("intercom-cambox"), "intercom"),
        (Some("vcapture"), "vstack"),
        (Some("OBS"), "obs"),
        (None, "dcontroller"),
    ] {
        assert_eq!(project(app), of, "{app:?}");
    }
}

#[test]
fn a_slow_link_is_an_alarm_and_one_seen_on_no_port_is_its_machines() {
    let set = {
        let mut e = event_set();
        e.push(Entry {
            name: "cam3 link".into(),
            link: Some(CAM3.into()),
            mbit: Some(1000),
            ..Entry::default()
        });
        e
    };
    let at = |speed_mbit: u32| links::Links {
        switches: vec![links::Switch {
            heard: true,
            name: "foh2".into(),
            answers: true,
            learned: true,
            stuck: false,
            ports: vec![crate::switches::PortNow {
                name: "ether1".into(),
                up: true,
                speed_mbit,
                macs: vec![api::switch::PortMac {
                    ip: Some(CAM3.into()),
                    ..Default::default()
                }],
                ..Default::default()
            }],
        }],
        ..Default::default()
    };
    let key = "event:cam3 link";
    let mut r = well();
    r.links = at(1000);
    assert_eq!(judge(&set, &r, &[]).get(key), Some(&Verdict::Over("")));
    r.links = at(10);
    assert_eq!(
        wrongs(&judge(&set, &r, &[])),
        [(
            key,
            "cam3 link not working: 10 Mbit/s on foh2 ether1, wanted 1000",
            "dcontroller"
        )]
    );
    // Switched off, or behind a switch nobody reads: its open alarm ends.
    let open = [key.to_owned()];
    r.links.switches[0].ports[0].macs.clear();
    assert_eq!(judge(&set, &r, &[]).get(key), None);
    assert_eq!(
        judge(&set, &r, &open).get(key),
        Some(&Verdict::Over("no longer on a switch port"))
    );
    // Right after a start its switch may not be found yet: the first "over"
    // would end an alarm open from before for good.
    r.ran = Duration::from_secs(60);
    assert_eq!(judge(&set, &r, &open).get(key), None);
    r.ran = Duration::from_secs(3600);
    r.links = at(10);
    // Its switch says nothing now: nobody can tell, never "over".
    r.links.switches[0].answers = false;
    assert_eq!(judge(&set, &r, &open).get(key), None);
    r.links.switches[0].stuck = true;
    assert_eq!(
        wrongs(&judge(&set, &r, &open)),
        [("reader:switches", "switch ports: not read", "dcontroller")]
    );
    // A camera left out of the Map is not today's.
    r.links = at(10);
    r.video.left_out = vec!["cam3".into()];
    let l = judge(&set, &r, &[]);
    assert_eq!(l.get(key), Some(&Verdict::Over("left out of the Map")));
    // A link by its Dante device is its box's too.
    let mut named = set.clone();
    named.last_mut().unwrap().link = Some("strih-snv-obs".into());
    let mut r = well();
    host_down(&mut r, STRIH);
    node_down(&mut r, "strih-snv");
    r.links = at(10);
    r.links.switches[0].ports[0].macs[0].mac = "aa".into();
    r.links
        .macs
        .insert("strih-snv-obs".into(), ["aa".to_owned()].into());
    assert_eq!(part(&judge(&named, &r, &[]), key), Some("silent:strih-snv"));
    // The camera itself is silent: one alarm, the camera's.
    for links in [at(10), links::Links::default()] {
        let mut r = well();
        r.links = links;
        host_down(&mut r, CAM3);
        node_down(&mut r, "cam3");
        let l = judge(&set, &r, &[]);
        assert_eq!(part(&l, key), Some("event:cam3"), "{l:?}");
        assert_eq!(keys(&l), ["event:cam3"]);
    }
}

#[test]
fn an_input_named_after_its_camera_is_that_inputs_line_too() {
    // 25.12.2026, cam5's packets dropped: OBS's status said "Kamera cam5:
    // obraz vypadol" (its words since OBS status v0.4.111), two alarms.
    for who in ["Kamera cam2", "Kamera 2"] {
        let mut r = well();
        let why = format!("{who}: obraz vypadol");
        strih_obs(&mut r, json!({"health": "bad", "problems": [why]}));
        conn(&mut r, LINE2).received = Some(0);
        let l = look(&r);
        assert_eq!(keys(&l), [format!("still:{LINE2}").as_str()], "{who}");
        assert_eq!(
            part(&l, "obs:strih-snv"),
            Some(format!("still:{LINE2}").as_str()),
            "{who}"
        );
    }
}

/// stream's own OBS as a rig service of its box.
fn stream_obs(r: &mut Reads, health: &str, problems: &[&str]) {
    r.services.push(service(
        &format!("{STREAM}:8899"),
        json!({"app": "obs", "state": "on", "health": health, "problems": problems,
            "machine": {"name": "stream-snv", "addresses": [STREAM]}}),
    ));
}

/// stream's second input, over NDI: its node names no source of it.
const BACKUP: &str = "ndi:stream-snv:Zaloha kamera";

/// [`well`] with stream's second input and its OBS's own status, strih's
/// OBS's status `strih`, and the inputs `still` standing still.
fn two_obs(strih: serde_json::Value, stream: (&str, &[&str]), still: &[&str]) -> Reads {
    let mut r = unstored();
    r.video.connections.push(line(BACKUP, "stream-snv", ""));
    stored(&mut r);
    strih_obs(&mut r, strih);
    stream_obs(&mut r, stream.0, stream.1);
    for id in still {
        conn(&mut r, id).received = Some(0);
    }
    r
}

#[test]
fn an_obs_that_is_off_is_its_boxs_one_alarm_though_its_status_answers() {
    // 25.12.2026, strih's OBS stopped: the status of an OBS is served by a
    // program of its own and answers on. Both inputs of stream's OBS come
    // from strih, and "OBS on stream-snv: no input receives frames" stood
    // beside strih's alarm while stream's OBS ran.
    let all = [LINE2, LINE3, GRAPHICS, PGM, BACKUP];
    let lost = ["Program zo strih-snv: obraz vypadol"];
    let closed = json!({"state": "off"});
    // A crash is said once OBS's log is silent for 30 s; until then the
    // status is well.
    let crashed = json!({"state": "on", "health": "bad",
        "problems": ["OBS nebeží alebo zamrzlo: nič nezapísalo už 31 s"]});
    let not_yet = json!({"state": "on"});
    let still = "OBS on strih-snv: no input receives frames";
    for (status, words) in [
        (closed.clone(), "OBS on strih-snv is off"),
        (crashed, still),
        (not_yet, still),
    ] {
        let r = two_obs(status, ("bad", &lost), &all);
        let l = look(&r);
        assert_eq!(wrongs(&l), [("silent:strih-snv", words, "obs")]);
        assert_eq!(l.get("silent:stream-snv"), Some(&Verdict::Over("")));
        for key in [
            "obs:stream-snv",
            "event:graphics",
            "event:program",
            &format!("still:{LINE2}"),
            &format!("still:{PGM}"),
            &format!("still:{BACKUP}"),
        ] {
            assert_eq!(part(&l, key), Some("silent:strih-snv"), "{key}");
        }
    }
    // Off says so before an input stands still; an old word says nothing.
    let mut r = two_obs(closed, ("ok", &[]), &[]);
    assert_eq!(keys(&look(&r)), ["silent:strih-snv"]);
    let s = r
        .services
        .iter_mut()
        .find(|s| s.id == format!("{STRIH}:8899"))
        .unwrap();
    s.age_s = Some(600);
    assert_eq!(keys(&look(&r)), ["reader:services"]);
}

#[test]
fn an_obs_whose_source_starts_again_is_not_down_while_the_pictures_are_on_their_way() {
    // strih's OBS runs again, its first read lists no input yet, and
    // stream's inputs stand still until its program is back: with a start
    // of 15 s that was a second "no input receives frames" (review of
    // 25.12.2026).
    let mut r = two_obs(json!({"state": "on"}), ("ok", &[]), &[PGM, BACKUP]);
    r.video.connections.retain(|c| c.node != "strih-snv");
    let silent = |r: &Reads| look(r).get("silent:stream-snv").cloned();
    assert!(matches!(silent(&r), Some(Verdict::Wrong(_))));
    r.starting = vec!["strih-snv".into()];
    assert_eq!(silent(&r), Some(Verdict::Over("")));
    // Its own start hides nothing, and another box's neither.
    for name in ["stream-snv", "strih-pp"] {
        r.starting = vec![name.into()];
        assert!(matches!(silent(&r), Some(Verdict::Wrong(_))), "{name}");
    }
}

#[test]
fn an_obs_already_said_to_be_down_stays_so_when_its_source_goes_off_too() {
    // stream's OBS is dead, and somebody restarts strih's to help: the end
    // of the first alarm and its second start would be told as a recovery.
    let all = [LINE2, LINE3, GRAPHICS, PGM, BACKUP];
    let r = two_obs(json!({"state": "off"}), ("bad", &["OBS nebeží"]), &all);
    let l = judge(&event_set(), &r, &["silent:stream-snv".to_owned()]);
    assert_eq!(keys(&l), ["silent:stream-snv", "silent:strih-snv"]);
    // Not said yet: strih's is the one.
    assert_eq!(l.get("obs:stream-snv"), None);
    assert_eq!(look(&r).get("silent:stream-snv"), Some(&Verdict::Over("")));
}

#[test]
fn an_obs_that_runs_though_it_is_switched_off_is_not_down() {
    // Started by hand beside its unit: camera-box says `off` and `bad`, the
    // pictures flow, and every fault of its lines was a part of "is off".
    let why = "OBS beží, hoci je vypnuté";
    let status = json!({"state": "off", "health": "bad", "problems": [why]});
    let r = two_obs(status.clone(), ("ok", &[]), &[LINE2]);
    let l = look(&r);
    assert_eq!(
        keys(&l),
        ["obs:strih-snv", format!("still:{LINE2}").as_str()]
    );
    // Its inputs tell, as ever.
    let r = two_obs(status, ("ok", &[]), &[LINE2, LINE3, GRAPHICS]);
    assert_eq!(keys(&look(&r)), ["silent:strih-snv"]);
}

#[test]
fn a_dead_obs_beside_another_that_is_off_and_a_fault_of_its_own_stay_said() {
    let lost: &[&str] = &["Program zo strih-snv: obraz vypadol"];
    let on = || json!({"state": "on"});
    let backup = format!("still:{BACKUP}");
    // strih's OBS runs, every input of stream's stands still: stream's.
    let r = two_obs(on(), ("bad", lost), &[PGM, BACKUP]);
    assert_eq!(keys(&look(&r)), ["silent:stream-snv"]);
    // strih's status is silent, its program still arrives: the backup input
    // that stands still by itself is no part of strih's alarm.
    let mut r = two_obs(on(), ("ok", &[]), &[BACKUP]);
    let i = r.services.len() - 2;
    down(&mut r.services[i]);
    assert_eq!(keys(&look(&r)), ["silent:strih-snv", backup.as_str()]);
    // Alone, too.
    let r = two_obs(on(), ("ok", &[]), &[BACKUP]);
    assert_eq!(keys(&look(&r)), [backup.as_str()]);
    // Two boxes that take from each other: one of them is the cause.
    let mut r = two_obs(on(), ("ok", &[]), &[LINE2, LINE3, GRAPHICS, PGM, BACKUP]);
    for id in [LINE2, LINE3] {
        conn(&mut r, id).source = "stream-snv".into();
    }
    let l = look(&r);
    let silent = keys(&l).iter().filter(|k| k.starts_with("silent:")).count();
    assert_eq!(silent, 1, "{:?}", keys(&l));
    // strih's two cameras are off, the graphics stand still for a cause of
    // their own (no event entry reads them here): said beside the cameras.
    let mut r = well();
    for (cam, host, id) in [("cam2", CAM2, LINE2), ("cam3", CAM3, LINE3)] {
        node_down(&mut r, cam);
        host_down(&mut r, host);
        conn(&mut r, id).received = Some(0);
    }
    let mut other = line("ndi:strih-snv:other", "strih-snv", "");
    other.received = Some(0);
    r.video.connections.push(other);
    let l = look(&r);
    assert!(
        matches!(l.get("still:ndi:strih-snv:other"), Some(Verdict::Wrong(_))),
        "{l:?}"
    );
}

#[test]
fn a_device_on_its_pcs_dsync_is_a_part_of_that_dsyncs_alarm() {
    // strih-snv-obs keeps time by its PC's dsync: that one stopped or
    // unlocked is one fault, not two (review of 25.12.2026).
    let mut r = well();
    let c = r
        .clocks
        .nodes
        .iter_mut()
        .find(|n| n.device == "strih-snv-obs")
        .unwrap();
    *c = api::ClockNode {
        device: "strih-snv-obs".into(),
        source: "service".into(),
        ready: true,
        service: Some(api::ServicePoll {
            poll: "no reply".into(),
            ..api::ServicePoll::default()
        }),
        ..api::ClockNode::default()
    };
    let key = format!("clock-service:{STRIH}:8898");
    // Its own alone while the service is well.
    assert_eq!(keys(&look(&r)), ["clock:strih-snv-obs"]);
    r.clocks.services[0].error =
        Some("Connection Failed: Connect error: Connection refused (os error 111)".into());
    let l = look(&r);
    assert_eq!(keys(&l), [key.as_str()]);
    assert_eq!(part(&l, "clock:strih-snv-obs"), Some(key.as_str()));
    // Named in the config, not addressed: its machine's name tells.
    r.clocks.services[0].node = "strih-snv.lan:8898".into();
    assert_eq!(keys(&look(&r)), ["clock-service:strih-snv.lan:8898"]);
    r.clocks.services[0].node = format!("{STRIH}:8898");
    // Another PC's device is not (more clocks: three of six are the
    // network's).
    let more = ["a", "b", "c"].map(|n| clock(n, true));
    r.clocks.nodes.extend(more);
    r.clocks.nodes[0] = clock("dsg", false);
    assert_eq!(keys(&look(&r)), [key.as_str(), "clock:dsg"]);
}

#[test]
fn a_dsync_that_does_not_run_on_a_pc_that_runs_is_an_alarm() {
    // 25.12.2026: cam5's dsync stopped 07:56:10-07:58:10, no alarm (every
    // camera may be off); its first came once it ran again, for the lock.
    let mut r = well();
    let key = format!("clock-service:{STRIH}:8898");
    let n = &mut r.clocks.services[0];
    n.may_be_off = true;
    n.error = Some("Connection Failed: Connect error: Connection refused (os error 111)".into());
    n.age_s = Some(3600);
    let l = look(&r);
    assert_eq!(
        wrongs(&l),
        [(key.as_str(), "strih-snv clock: dsync does not run", "dsync")]
    );
    // Open, it stays so; a PC switched off later ends it.
    let open = [key.clone()];
    let l = judge(&event_set(), &r, &open);
    assert!(matches!(l.get(&key), Some(Verdict::Wrong(_))));
    r.clocks.services[0].error =
        Some("Connection Failed: Connect error: No route to host (os error 113)".into());
    let l = judge(&event_set(), &r, &open);
    assert_eq!(l.get(&key), Some(&Verdict::Over("not there")));
}

#[test]
fn a_lost_clock_has_its_pcs_name_and_its_address_only_when_no_service_there_says_one() {
    // The trial of 28.12.2026: "10.77.9.67 clock: dsync does not run".
    let words = |r: &Reads| wrongs(&look(r)).first().map(|w| w.1.to_owned());
    let mut r = well();
    r.clocks.services[0].ptp_phase_locked = Some(false);
    let named = "strih-snv clock: PTP not locked (mode NANO)";
    assert_eq!(words(&r).as_deref(), Some(named));
    for s in &mut r.services {
        s.machine = None;
    }
    let bare = "10.0.0.22 clock: PTP not locked (mode NANO)";
    assert_eq!(words(&r).as_deref(), Some(bare));
}

/// Each app of the rig is told to a project that exists: the lip-sync
/// measurement is mediabox's, a relay and a camera's lamps are their
/// service's (27.12.2026: ten alarms of the lip-sync came to mcontrol,
/// "lipsync is not linked", during a service).
#[test]
fn an_apps_alarm_goes_to_the_project_that_owns_it() {
    for (app, owner) in [
        ("lipsync", "mediabox"),
        ("bkshading-relay", "shading"),
        ("cambox-tally", "tally"),
        ("dmdns", "dstack"),
        ("bkshading", "shading"),
        ("strih-tally", "tally"),
        ("machine", "mediabox"),
        ("vcapture", "vstack"),
        ("presenter", "presenter"),
    ] {
        assert_eq!(project(Some(app)), owner, "{app}");
    }
    assert_eq!(project(None), OURS);
}

#[test]
fn the_control_of_a_camera_that_is_off_is_no_alarm_of_its_own() {
    // PP, 30.12.2026 (#454): two cameras off were four alarms.
    let mut set = event_set();
    let hangs = |e: &mut Entry| {
        if let Some(cam) = e.name.strip_suffix(" shading") {
            e.part_of = Some(cam.to_owned());
        }
    };
    set.iter_mut().for_each(hangs);
    let mut r = well();
    r.services[0].health = Some("bad".into());
    r.services[0].problems = vec!["the picture is black".into()];
    r.services[2].status["cameras"]["cam2"]["control"] = json!("no-camera-link");
    // Bad with a picture: two troubles. Black: one.
    assert_eq!(
        keys(&judge(&set, &r, &[])),
        ["event:cam2", "event:cam2 shading"]
    );
    let cam = |n: &&mut VideoNode| n.name == "cam2";
    r.video.nodes.iter_mut().find(cam).unwrap().black = Some(true);
    let l = judge(&set, &r, &[]);
    assert_eq!(keys(&l), ["event:cam2"]);
    assert_eq!(part(&l, "event:cam2 shading"), Some("event:cam2"));
    // With a picture it is one, and so is the shading service that is gone,
    // whatever the camera does.
    r.services[0].health = Some("ok".into());
    r.services[0].problems.clear();
    assert_eq!(keys(&judge(&set, &r, &[])), ["event:cam2 shading"]);
    r.services[0].health = Some("bad".into());
    down(&mut r.services[2]);
    assert_eq!(keys(&judge(&set, &r, &[])), ["event:cam2", "event:shading"]);
}

#[test]
fn what_hangs_on_an_entry_nobody_can_judge_is_an_alarm_of_its_own() {
    // A link no switch says anything of is no alarm: nothing can be a part
    // of it.
    let mut set = event_set();
    set.push(Entry {
        name: "cam2 cable".into(),
        link: Some("10.99.0.9".into()),
        mbit: Some(1000),
        ..Entry::default()
    });
    let hangs = |e: &&mut Entry| e.name == "cam2 shading";
    set.iter_mut().find(hangs).unwrap().part_of = Some("cam2 cable".into());
    let mut r = well();
    r.services[2].status["cameras"]["cam2"]["control"] = json!("no-camera-link");
    assert_eq!(keys(&judge(&set, &r, &[])), ["event:cam2 shading"]);
}
