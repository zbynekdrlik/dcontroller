//! What a join may do to a machine (#260, the join-name line): a part held
//! by its named machine takes no other name. SNV's shape as read 14.12.2026
//! (strih-snv: a video node, two rig services at its host, two Dante
//! devices at one address; the Ableton PC: three Dante devices at one
//! address).

use super::*;

fn part(name: &str, kind: Kind, dante: Option<&str>, host: Option<&str>) -> Part {
    Part {
        name: name.into(),
        kind,
        dante: dante.map(Into::into),
        host: host.map(Into::into),
        under: None,
        listed: true,
        macs: Vec::new(),
        said: None,
        addresses: Vec::new(),
    }
}

fn join(part: &str, machine: &str) -> MachineJoin {
    MachineJoin {
        part: part.into(),
        machine: machine.into(),
    }
}

fn snv() -> Vec<Part> {
    vec![
        part("strih-snv", Kind::Video, None, Some("10.77.9.202")),
        part("10.77.9.202:8790", Kind::Service, None, Some("10.77.9.202")),
        part("10.77.9.202:9240", Kind::Service, None, Some("10.77.9.202")),
        part("strih-snv-obs", Kind::Dante, Some("10.77.7.115"), None),
        part("strih-snv-intercom", Kind::Dante, Some("10.77.7.115"), None),
        part("ABLETON-FOH-dlisten", Kind::Dante, Some("10.77.7.30"), None),
        part("ABLETON-FOH-dsend", Kind::Dante, Some("10.77.7.30"), None),
        part("band-asio-dante", Kind::Dante, Some("10.77.7.30"), None),
        part("foh-abl-yamaha", Kind::Dante, Some("10.77.7.10"), None),
    ]
}

fn ask(parts: &[&str], machine: &str, was: Option<&str>) -> MachineSet {
    MachineSet {
        parts: parts.iter().map(|p| (*p).to_owned()).collect(),
        machine: machine.into(),
        was: was.map(Into::into),
    }
}

#[test]
fn a_part_held_by_its_named_machine_is_one_its_join_does_not_keep_there() {
    let parts = snv();
    let joined = [join("strih-snv-obs", "strih-snv")];
    // A service at the video node's host: held by strih-snv, its join or
    // none. The Dante side's two devices: the obs one is there by its own
    // join only (taken out, both leave), the intercom by its address to it.
    assert_eq!(
        held(&parts, &joined, "10.77.9.202:8790").as_deref(),
        Some("strih-snv")
    );
    assert_eq!(held(&parts, &joined, "strih-snv-obs"), None);
    assert_eq!(
        held(&parts, &joined, "STRIH-SNV-INTERCOM").as_deref(),
        Some("strih-snv")
    );
    // The video node carries the name the Dante side is joined to: a join
    // of its own takes it and the services at its host out (a split, not a
    // rename), so it is not held. With no join to its name the services at
    // its host keep it: held.
    assert_eq!(held(&parts, &joined, "strih-snv"), None);
    assert_eq!(held(&parts, &[], "strih-snv").as_deref(), Some("strih-snv"));
    // The Ableton PC has no name yet (its address): none of it is held, a
    // join gives it its first name.
    for p in [
        "ABLETON-FOH-dlisten",
        "ABLETON-FOH-dsend",
        "band-asio-dante",
    ] {
        assert_eq!(held(&parts, &joined, p), None, "{p}");
    }
    // Named by one join: every part of it is held, the joined one too
    // (joined to any other name, the three stay one machine).
    let named = [join("ABLETON-FOH-dsend", "fohabl")];
    for p in [
        "ABLETON-FOH-dlisten",
        "ABLETON-FOH-dsend",
        "band-asio-dante",
    ] {
        assert_eq!(held(&parts, &named, p).as_deref(), Some("fohabl"), "{p}");
    }
    // A part alone, or one no box has: in no machine.
    assert_eq!(held(&parts, &named, "foh-abl-yamaha"), None);
    assert_eq!(held(&parts, &named, "nobody"), None);
    // The Yamaha card joined to the name the strih-snv video node carries:
    // the card is there by its own join only, the node by carrying the
    // name (a join of its own would take it and its services out): neither
    // is held, while the services at the node's host are.
    let carried = [join("foh-abl-yamaha", "strih-snv")];
    let m = group(&parts, &carried);
    assert!(
        m.iter()
            .any(|m| m.name == "strih-snv" && m.parts.len() == 4)
    );
    assert_eq!(held(&parts, &carried, "foh-abl-yamaha"), None);
    assert_eq!(held(&parts, &carried, "strih-snv"), None);
    assert_eq!(
        held(&parts, &carried, "10.77.9.202:9240").as_deref(),
        Some("strih-snv")
    );
    // A service that carries the name another service is joined to (no
    // address between them): a join of its own moves it, so not held.
    let two = [
        part("10.0.0.1:80", Kind::Service, None, Some("10.0.0.1")),
        part("10.0.0.2:80", Kind::Service, None, Some("10.0.0.2")),
    ];
    let j = [join("10.0.0.2:80", "10.0.0.1:80")];
    assert_eq!(group(&two, &j).len(), 1);
    assert_eq!(held(&two, &j, "10.0.0.1:80"), None);
    assert_eq!(held(&two, &j, "10.0.0.2:80"), None);
}

#[test]
fn a_join_that_would_rename_a_named_machine_through_a_part_is_refused() {
    let parts = snv();
    let joins = [
        join("strih-snv-obs", "strih-snv"),
        join("ABLETON-FOH-dsend", "fohabl"),
    ];
    // Another name on a part its machine holds: refused, in words that
    // name the part and its machine.
    let why = refused(&parts, &joins, &ask(&["band-asio-dante"], "abl2", None)).unwrap();
    assert!(why.contains("band-asio-dante"), "{why}");
    assert!(why.contains("fohabl"), "{why}");
    // The part that names it, named anew through its join: refused too.
    assert!(
        refused(
            &parts,
            &joins,
            &ask(&["ABLETON-FOH-dsend"], "abl2", Some("fohabl"))
        )
        .is_some()
    );
    // The intercom (at the obs side's address) to another name: refused;
    // the hub at the video node's host: refused.
    assert!(refused(&parts, &joins, &ask(&["strih-snv-intercom"], "regie", None)).is_some());
    assert!(refused(&parts, &joins, &ask(&["10.77.9.202:8790"], "regie", None)).is_some());
    // Allowed: the machine's own name (any spelling); the part there by
    // its own join moved to another machine; a take-out; a part alone; the
    // machine renamed whole ("Set name…": every row, the name it had); a
    // first name for a machine with none.
    for ok in [
        ask(&["band-asio-dante"], "FOHABL", None),
        ask(&["strih-snv-obs"], "regie", None),
        ask(&["band-asio-dante"], "", None),
        ask(&["foh-abl-yamaha"], "fohabl", None),
        ask(
            &[
                "ABLETON-FOH-dlisten",
                "ABLETON-FOH-dsend",
                "band-asio-dante",
            ],
            "abl2",
            Some("fohabl"),
        ),
        ask(&["band-asio-dante"], "fohabl", None),
    ] {
        assert_eq!(refused(&parts, &joins, &ok), None, "{ok:?}");
    }
    let unnamed = [join("strih-snv-obs", "strih-snv")];
    assert_eq!(
        refused(
            &parts,
            &unnamed,
            &ask(&["ABLETON-FOH-dsend"], "fohabl", Some("10.77.7.30"))
        ),
        None
    );
    // A rename that leaves a row out is no whole rename: refused.
    assert!(
        refused(
            &parts,
            &joins,
            &ask(
                &["ABLETON-FOH-dlisten", "ABLETON-FOH-dsend"],
                "abl2",
                Some("fohabl")
            )
        )
        .is_some()
    );
}

/// A rig service under contract v2 at `id`, saying its machine `machine`
/// with `addresses` (`None`: an older service), listed by `by`.
fn service(id: &str, machine: Option<(&str, &[&str])>, by: Option<&str>) -> Service {
    Service {
        id: id.into(),
        host: id.rsplit_once(':').map_or(id, |(h, _)| h).into(),
        app: Some("svc".into()),
        health: Some("ok".into()),
        age_s: Some(1),
        machine: machine.map(|(name, addresses)| crate::service::ServiceMachine {
            name: name.into(),
            addresses: addresses.iter().map(|a| (*a).to_owned()).collect(),
        }),
        listed_by: by.map(Into::into),
        ..Service::default()
    }
}

fn device(name: &str, ip: &str) -> Device {
    Device {
        name: name.into(),
        address: format!("{ip}:4440"),
        ..Device::default()
    }
}

/// SNV with contract v2: strih-snv's OBS service says its machine and both
/// its addresses; the hub is an older service at the video node's host; a
/// mediabox (cam7, borrowed from PP) has a machine service listing its
/// capture (off) and its vdisplay (down: no answer, says nothing).
fn snv_v2() -> (Devices, VideoReport, Vec<Service>) {
    let d = Devices {
        devices: vec![
            device("strih-snv-obs", "10.77.7.115"),
            device("strih-snv-intercom", "10.77.7.115"),
            device("ABLETON-FOH-dlisten", "10.77.7.30"),
            device("ABLETON-FOH-dsend", "10.77.7.30"),
        ],
        ..Devices::default()
    };
    let node = |name: &str, host: &str| crate::VideoNode {
        name: name.into(),
        kind: "obs".into(),
        host: Some(host.into()),
        ..crate::VideoNode::default()
    };
    let conn = |source: &str, sink: &str| crate::VideoConn {
        source: source.into(),
        sink: sink.into(),
        node: sink.into(),
        kind: "jxs".into(),
        direction: "in".into(),
        ..crate::VideoConn::default()
    };
    let v = VideoReport {
        nodes: vec![
            node("strih-snv", "10.77.9.202"),
            node("stream-snv", "10.77.9.204"),
        ],
        connections: vec![conn("strih-snv", "stream-snv")],
        ..VideoReport::default()
    };
    let services = vec![
        service(
            "10.77.9.202:4455",
            Some(("strih-snv", &["10.77.9.202", "10.77.7.115"])),
            None,
        ),
        service("10.77.9.202:8790", None, None),
        service("10.77.9.67:8893", Some(("cam7", &["10.77.9.67"])), None),
        service(
            "10.77.9.67:8794",
            Some(("cam7", &["10.77.9.67"])),
            Some("10.77.9.67:8893"),
        ),
        service("10.77.9.67:8795", None, Some("10.77.9.67:8893")),
    ];
    (d, v, services)
}

fn machines_of(parts: &[Part], joins: &[MachineJoin]) -> Vec<(String, bool, Vec<String>)> {
    group(parts, joins)
        .into_iter()
        .map(|m| {
            let names = m.parts.iter().map(|&i| parts[i].name.clone()).collect();
            (m.name, m.said, names)
        })
        .collect()
}

#[test]
fn a_service_that_names_its_machine_goes_by_its_word_before_a_join_and_an_address() {
    let (d, v, s) = snv_v2();
    let parts = parts_of(&d, Some(&v), &s);
    // The OBS service's word names strih-snv; its addresses bring the Dante
    // devices of 10.77.7.115 (no join needed); the older hub at the video
    // node's host is there by its address. cam7: its machine service, its
    // capture, and its vdisplay, which does not answer, by the machine
    // service's word. The Ableton PC as before: by its address, unnamed.
    assert_eq!(
        machines_of(&parts, &[]),
        [
            (
                "strih-snv".to_owned(),
                true,
                vec![
                    "strih-snv".to_owned(),
                    "strih-snv-intercom".to_owned(),
                    "strih-snv-obs".to_owned(),
                    "10.77.9.202:4455".to_owned(),
                    "10.77.9.202:8790".to_owned(),
                ]
            ),
            (
                "10.77.7.30".to_owned(),
                false,
                vec![
                    "ABLETON-FOH-dlisten".to_owned(),
                    "ABLETON-FOH-dsend".to_owned()
                ]
            ),
            (
                "cam7".to_owned(),
                true,
                vec![
                    "10.77.9.67:8794".to_owned(),
                    "10.77.9.67:8795".to_owned(),
                    "10.77.9.67:8893".to_owned(),
                ]
            ),
        ]
    );
    // The word before the operator's join: the OBS service and a Dante
    // device of its machine joined elsewhere stay; the join stays stored
    // and is said beside the name.
    let joins = [
        join("10.77.9.202:4455", "regie"),
        join("strih-snv-obs", "regie"),
    ];
    let m = group(&parts, &joins);
    let strih = m.iter().find(|m| m.name == "strih-snv").unwrap();
    assert_eq!(strih.parts.len(), 5);
    assert_eq!(strih.stored.as_deref(), Some("regie"));
    assert!(!m.iter().any(|m| m.name == "regie"));
    // The word before an address: a service at stream-snv's host that
    // names another machine is that machine's, alone; stream-snv stays a
    // box of its own. A service with a word is a machine even alone.
    let mut s2 = s.clone();
    s2.push(service("10.77.9.204:4455", Some(("mbc-snv", &[])), None));
    let parts = parts_of(&d, Some(&v), &s2);
    let m = machines_of(&parts, &[]);
    assert!(m.contains(&(
        "mbc-snv".to_owned(),
        true,
        vec!["10.77.9.204:4455".to_owned()]
    )));
    assert!(
        !m.iter()
            .any(|(_, _, p)| p.contains(&"stream-snv".to_owned()))
    );
    // A part with no word joined to the word, or carrying it, is with it.
    let mut s3 = s.clone();
    s3.push(service("10.77.9.99:80", None, None));
    let parts = parts_of(&d, Some(&v), &s3);
    let m = group(&parts, &[join("10.77.9.99:80", "cam7")]);
    let cam7 = m.iter().find(|m| m.name == "cam7").unwrap();
    assert!(cam7.parts.iter().any(|&i| parts[i].name == "10.77.9.99:80"));
    // Older services only (no word anywhere): today's grouping, unchanged.
    let old: Vec<Service> = s
        .iter()
        .map(|x| Service {
            machine: None,
            listed_by: None,
            ..x.clone()
        })
        .collect();
    let parts = parts_of(&d, Some(&v), &old);
    let names: Vec<String> = group(&parts, &[]).into_iter().map(|m| m.name).collect();
    assert_eq!(names, ["10.77.7.115", "10.77.7.30", "strih-snv"]);
}

/// SNV, 25.12.2026 (#345): OBS on the strih was closed while its intercom
/// ran; its Dante device, off the network, stood in a box of its own called
/// `10.77.7.22` beside `strih-snv`.
#[test]
fn a_closed_apps_device_stays_with_its_pc_that_a_service_names() {
    let mac = |mut d: Device, mac: &str| {
        d.network = Some(vec![crate::NetPort {
            mac: mac.into(),
            ..crate::NetPort::default()
        }]);
        d
    };
    let gone = |device: Device| crate::Absent {
        device,
        last_seen: 1000,
        ago_s: 196,
        elsewhere: None,
    };
    let strih = |absent: Vec<Device>, here: Vec<Device>| {
        let d = Devices {
            devices: here,
            absent: absent.into_iter().map(gone).collect(),
            ..Devices::default()
        };
        let hub = service(
            "10.77.9.22:8790",
            Some(("strih-snv", &["10.77.9.22", "10.77.7.22"])),
            None,
        );
        machines_of(&parts_of(&d, None, &[hub]), &[])
    };
    let (pc, other) = ("00:24:27:15:e4:da", "00:1d:c1:bb:00:02");
    let intercom = || mac(device("strih-snv-intercom", "10.77.7.22"), pc);
    let obs = || mac(device("strih-snv-obs", "10.77.7.22"), "00:24:27:15:E4:DA");
    let vswitcher = || mac(device("strih-snv-vswitcher", "10.77.7.22"), pc);
    assert_eq!(
        strih(vec![obs(), vswitcher()], vec![intercom()]),
        [(
            "strih-snv".to_owned(),
            true,
            [
                "strih-snv-intercom",
                "strih-snv-obs",
                "strih-snv-vswitcher",
                "10.77.9.22:8790",
            ]
            .map(str::to_owned)
            .to_vec()
        )]
    );
    // Another network card, or none read: the address may have been
    // another box's, so no part of the PC.
    for stranger in [
        mac(device("old", "10.77.7.22"), other),
        device("old", "10.77.7.22"),
    ] {
        let machines = strih(vec![stranger], vec![intercom()]);
        assert_eq!(machines.len(), 1, "{machines:?}");
        assert_eq!(machines[0].2, ["strih-snv-intercom", "10.77.9.22:8790"]);
    }
}

#[test]
fn a_machine_its_services_name_takes_no_other_name_from_here() {
    let (d, v, s) = snv_v2();
    let parts = parts_of(&d, Some(&v), &s);
    // Every part of it is held; another name is refused in its own words,
    // its whole rename too (the services say its name); its own name is
    // no change.
    for p in ["strih-snv-obs", "10.77.9.202:4455", "10.77.9.202:8790"] {
        assert_eq!(held(&parts, &[], p).as_deref(), Some("strih-snv"), "{p}");
    }
    assert_eq!(
        refused(&parts, &[], &ask(&["strih-snv-obs"], "regie", None)).as_deref(),
        Some("strih-snv-obs is in the machine strih-snv, which its services name")
    );
    let all = [
        "strih-snv",
        "strih-snv-intercom",
        "strih-snv-obs",
        "10.77.9.202:4455",
        "10.77.9.202:8790",
    ];
    assert!(refused(&parts, &[], &ask(&all, "regie", Some("strih-snv"))).is_some());
    assert_eq!(
        refused(&parts, &[], &ask(&["strih-snv-obs"], "STRIH-SNV", None)),
        None
    );
    // The video node and the older hub at 10.77.9.202, an address the
    // OBS service says its machine has: they take its word too, so the
    // node joined elsewhere stays and the machine keeps its name.
    let regie = [join("strih-snv", "regie")];
    let m = group(&parts, &regie);
    let strih = m.iter().find(|m| m.name == "strih-snv").unwrap();
    assert_eq!(strih.parts.len(), 5);
    assert!(!m.iter().any(|m| m.name == "regie"));
    for p in ["strih-snv", "10.77.9.202:8790"] {
        assert_eq!(held(&parts, &[], p).as_deref(), Some("strih-snv"), "{p}");
    }
    assert_eq!(
        refused(&parts, &[], &ask(&["strih-snv"], "regie", None)).as_deref(),
        Some("strih-snv is in the machine strih-snv, which its services name")
    );
}

#[test]
fn a_join_that_keeps_a_part_in_its_machine_under_another_name_is_refused() {
    // A machine named X by a join of its Dante side to its video node's
    // name, with an older service at the node's host joined to Y (stored
    // before the node was listed). The Dante side is there by its join
    // only, so it is not held; but joined to Y it stays (with the service)
    // and the machine would go by Y: refused, as a rename through a part.
    // Joined to a name nobody uses it leaves: stored.
    let parts = [
        part("X", Kind::Video, None, Some("10.0.9.2")),
        part("10.0.9.2:80", Kind::Service, None, Some("10.0.9.2")),
        part("desk", Kind::Dante, Some("10.0.7.2"), None),
    ];
    let joins = [join("10.0.9.2:80", "Y"), join("desk", "X")];
    let m = group(&parts, &joins);
    assert_eq!((m.len(), m[0].name.as_str(), m[0].parts.len()), (1, "X", 3));
    assert_eq!(held(&parts, &joins, "desk"), None);
    assert_eq!(
        refused(&parts, &joins, &ask(&["desk"], "Y", None)).as_deref(),
        Some("joined to Y, desk would rename the machine X")
    );
    assert_eq!(refused(&parts, &joins, &ask(&["desk"], "Z", None)), None);
    // With a service hanging from the Dante side (it moves with it), the
    // alias is still a rename: refused.
    let mut hung = part("10.0.7.2:80", Kind::Service, None, Some("10.0.7.2"));
    hung.under = Some(2);
    let with_hung = [parts[0].clone(), parts[1].clone(), parts[2].clone(), hung];
    assert_eq!(
        refused(&with_hung, &joins, &ask(&["desk"], "Y", None)).as_deref(),
        Some("joined to Y, desk would rename the machine X")
    );
    // The machine renamed whole (every row, the name it had): allowed.
    assert_eq!(
        refused(
            &parts,
            &joins,
            &ask(&["X", "desk", "10.0.9.2:80"], "Y", Some("X"))
        ),
        None
    );
}

#[test]
fn a_part_moved_to_another_machine_takes_what_hangs_from_it_and_renames_nothing() {
    // The test device joined to the camera's name, an older service at the
    // device's address hanging from it; a machine K of two Dante devices
    // joined to K. The device joined to K goes there with its service: no
    // rename of the camera's machine (review round 3).
    let mut svc = part("10.0.7.2:80", Kind::Service, None, Some("10.0.7.2"));
    svc.under = Some(1);
    let parts = [
        part("cam", Kind::Video, None, Some("10.0.9.9")),
        part("device", Kind::Dante, Some("10.0.7.2"), None),
        svc,
        part("a", Kind::Dante, Some("10.0.7.5"), None),
        part("b", Kind::Dante, Some("10.0.7.6"), None),
    ];
    let joins = [join("device", "cam"), join("a", "K"), join("b", "K")];
    let m = group(&parts, &joins);
    let cam = m.iter().find(|m| m.name == "cam").unwrap();
    assert_eq!(cam.parts.len(), 3);
    assert_eq!(refused(&parts, &joins, &ask(&["device"], "K", None)), None);
    let moved = [join("device", "K"), join("a", "K"), join("b", "K")];
    let k = group(&parts, &moved);
    let k = k.iter().find(|m| m.name == "K").unwrap();
    assert!(k.parts.contains(&2), "the service went with its device");
}

#[test]
fn a_machine_its_services_name_went_by_the_operators_name_else_the_name_the_map_showed() {
    // The Ableton PC's services at 10.77.9.30 say `fohabl` and both of the
    // PC's addresses: its three Dante devices take that word by address.
    let speaking = |ports: std::ops::Range<u16>| {
        let mut parts = snv();
        for port in ports {
            let id = format!("10.77.9.30:{port}");
            let mut s = part(&id, Kind::Service, None, Some("10.77.9.30"));
            s.said = Some("fohabl".into());
            s.addresses = vec!["10.77.9.30".into(), "10.77.7.30".into()];
            parts.push(s);
        }
        parts
    };
    let went = |parts: &[Part], joins: &[MachineJoin], name: &str| {
        let m = group(parts, joins);
        let k = m.iter().position(|m| m.name == name).unwrap();
        went_by(parts, joins, &m).swap_remove(k)
    };
    let one = speaking(9250..9251);
    let fohabl = group(&one, &[]);
    let fohabl = fohabl.iter().find(|m| m.name == "fohabl").unwrap();
    assert_eq!(fohabl.parts.len(), 4);
    // Named by the operator (every row joined, as "Set name…" stores it):
    // that name, also when one of its parts is joined to the word itself.
    let named = [
        join("ABLETON-FOH-dlisten", "foh-snv"),
        join("ABLETON-FOH-dsend", "foh-snv"),
        join("band-asio-dante", "foh-snv"),
    ];
    assert_eq!(went(&one, &named, "fohabl").as_deref(), Some("foh-snv"));
    let mut word_first = named.clone();
    word_first[0] = join("ABLETON-FOH-dlisten", "fohabl");
    assert_eq!(
        went(&one, &word_first, "fohabl").as_deref(),
        Some("foh-snv")
    );
    // Not named yet: the address the Map showed it by, its Dante side's,
    // however many of its services speak at its control address.
    assert_eq!(went(&one, &[], "fohabl").as_deref(), Some("10.77.7.30"));
    let four = speaking(9250..9254);
    assert_eq!(went(&four, &[], "fohabl").as_deref(), Some("10.77.7.30"));
    // A part joined to the services' word (case aside; its panel offers
    // only that name) names nothing it went by: the address the Map showed
    // it by before stays, and the same once every operator's join is the
    // word.
    assert_eq!(
        went(&one, &[join("ABLETON-FOH-dsend", "FOHABL")], "fohabl").as_deref(),
        Some("10.77.7.30")
    );
    let all_word: Vec<MachineJoin> = named.iter().map(|j| join(&j.part, "fohabl")).collect();
    assert_eq!(
        went(&one, &all_word, "fohabl").as_deref(),
        Some("10.77.7.30")
    );
    // strih-snv's tally says `strih`: it went by its video node's name; a
    // word that is that name went by nothing else.
    let tally = |word: &str| {
        let mut parts = snv();
        let s = parts
            .iter_mut()
            .find(|p| p.name == "10.77.9.202:9240")
            .unwrap();
        s.said = Some(word.into());
        s.addresses = vec!["10.77.9.202".into()];
        parts
    };
    assert_eq!(
        went(&tally("strih"), &[], "strih").as_deref(),
        Some("strih-snv")
    );
    assert_eq!(went(&tally("strih-snv"), &[], "strih-snv"), None);
    // A machine no service names: none.
    assert_eq!(went(&snv(), &named, "foh-snv"), None);
}

#[test]
fn a_box_keeps_a_names_place_as_a_machine_called_so_or_a_part_named_so_that_reads_it() {
    let mut parts = snv();
    parts.push(part("foh-snv", Kind::Dante, Some("10.77.7.40"), None));
    let m = group(&parts, &[]);
    let none = vec![None; m.len()];
    let every = |_: &str| true;
    let at = |m: &[Machine], name: &str| m.iter().position(|x| x.name == name);
    // strih-snv is a machine called so, whichever machine is asked from.
    assert!(goes_by(&parts, &m, &none, &every, "STRIH-SNV", None));
    assert!(goes_by(
        &parts,
        &m,
        &none,
        &every,
        "strih-snv",
        at(&m, "10.77.7.30")
    ));
    assert!(!goes_by(
        &parts,
        &m,
        &none,
        &every,
        "strih-snv",
        at(&m, "strih-snv")
    ));
    // The lone device foh-snv: a part named so, standing alone.
    assert!(goes_by(
        &parts,
        &m,
        &none,
        &every,
        "foh-snv",
        at(&m, "10.77.7.30")
    ));
    // A part named so inside the machine asked from does not count.
    let mut inside = snv();
    inside.push(part("foh-snv", Kind::Dante, Some("10.77.7.30"), None));
    let mi = group(&inside, &[]);
    let abl = at(&mi, "10.77.7.30");
    assert!(abl.is_some());
    let none_i = vec![None; mi.len()];
    assert!(!goes_by(&inside, &mi, &none_i, &every, "foh-snv", abl));
    assert!(!goes_by(&inside, &mi, &none_i, &every, "nobody", None));
    // In another machine (a PC at .40 with dsend-foh): it keeps the name's
    // place only while that machine reads its place under it (no place of
    // its own, none under the name it went by, no earlier row with one).
    let mut pc = snv();
    pc.push(part("dsend-foh", Kind::Dante, Some("10.77.7.40"), None));
    pc.push(part("foh-snv", Kind::Dante, Some("10.77.7.40"), None));
    let mp = group(&pc, &[]);
    let none_p = vec![None; mp.len()];
    let abl = at(&mp, "10.77.7.30");
    let placed = |names: &[&str]| {
        let names: Vec<String> = names.iter().map(|n| (*n).to_owned()).collect();
        move |n: &str| names.iter().any(|x| x.eq_ignore_ascii_case(n))
    };
    assert!(goes_by(
        &pc,
        &mp,
        &none_p,
        &placed(&["foh-snv"]),
        "foh-snv",
        abl
    ));
    for other in [["foh-snv", "dsend-foh"], ["foh-snv", "10.77.7.40"]] {
        let reads_other = placed(&other);
        assert!(
            !goes_by(&pc, &mp, &none_p, &reads_other, "foh-snv", abl),
            "{other:?}"
        );
    }
    let pc40 = at(&mp, "10.77.7.40").unwrap();
    let mut went = none_p.clone();
    went[pc40] = Some("old-pc".to_owned());
    let old = placed(&["foh-snv", "old-pc"]);
    assert!(!goes_by(&pc, &mp, &went, &old, "foh-snv", abl));
    // The name it went by has no place: it reads its first placed row's,
    // `foh-snv`, so it keeps that name's place.
    let unplaced = placed(&["foh-snv"]);
    assert!(goes_by(&pc, &mp, &went, &unplaced, "foh-snv", abl));
}

/// SNV as read 15.12.2026: [`snv`] with the PCs dcontroller knows one
/// Dante device of (`iem-mixer` on PC iemmixer-snv, `stream-snv-obs` on PC
/// stream-snv) and a lone device that is no PC's (`wireless-mics`).
fn snv_lone() -> Vec<Part> {
    let mut parts = snv();
    parts.push(part("iem-mixer", Kind::Dante, Some("10.77.7.31"), None));
    parts.push(part(
        "stream-snv-obs",
        Kind::Dante,
        Some("10.77.7.116"),
        None,
    ));
    parts.push(part("wireless-mics", Kind::Dante, Some("10.77.7.50"), None));
    parts
}

/// The machine `parts` and `joins` put the part `part` in: its name,
/// named, its parts' names; `None` for a part in no machine.
fn machine_with(
    parts: &[Part],
    joins: &[MachineJoin],
    part: &str,
) -> Option<(String, bool, Vec<String>)> {
    group(parts, joins)
        .into_iter()
        .find(|m| m.parts.iter().any(|&i| parts[i].name == part))
        .map(|m| {
            let names = m.parts.iter().map(|&i| parts[i].name.clone()).collect();
            (m.name, m.named, names)
        })
}

#[test]
fn a_part_alone_joined_to_a_name_not_its_own_is_the_machine_of_that_name() {
    let parts = snv_lone();
    // Every PC reads as a PC (#260, owner 15.12.2026): the one device of
    // PC iemmixer-snv joined to the PC's name is the machine of that name,
    // the device its one row.
    let joins = [join("iem-mixer", "iemmixer-snv")];
    let m = group(&parts, &joins);
    let pc = m.iter().find(|m| m.name == "iemmixer-snv").expect("the PC");
    assert!(pc.named && !pc.said);
    assert_eq!(pc.parts, [parts.len() - 3]);
    assert_eq!(pc.addresses, "Dante 10.77.7.31");
    // Each of the two PCs joined: two machines of one row each.
    let both = [
        join("iem-mixer", "iemmixer-snv"),
        join("stream-snv-obs", "stream-snv-pc"),
    ];
    assert_eq!(
        machine_with(&parts, &both, "stream-snv-obs"),
        Some((
            "stream-snv-pc".to_owned(),
            true,
            vec!["stream-snv-obs".to_owned()]
        ))
    );
    assert_eq!(
        machine_with(&parts, &both, "iem-mixer"),
        Some((
            "iemmixer-snv".to_owned(),
            true,
            vec!["iem-mixer".to_owned()]
        ))
    );
    // A lone device with no join (wireless-mics, the Yamaha card): no
    // machine, as today; nor a part joined to its own name, case aside.
    assert_eq!(machine_with(&parts, &joins, "wireless-mics"), None);
    assert_eq!(machine_with(&parts, &joins, "foh-abl-yamaha"), None);
    for own in ["iem-mixer", "IEM-MIXER"] {
        assert_eq!(
            machine_with(&parts, &[join("iem-mixer", own)], "iem-mixer"),
            None,
            "{own}"
        );
    }
    // The rest of SNV as before.
    let names: Vec<String> = m.into_iter().map(|m| m.name).collect();
    assert_eq!(
        names,
        ["strih-snv", "10.77.7.115", "10.77.7.30", "iemmixer-snv"]
    );
}

#[test]
fn what_hangs_from_a_part_alone_joined_to_a_name_is_a_row_of_that_machine() {
    // A service at iem-mixer's address hangs from it: once the device is
    // the PC's machine, the service is a row of it too (as it is of every
    // machine its box stands in).
    let mut parts = snv_lone();
    let iem = parts.iter().position(|p| p.name == "iem-mixer").unwrap();
    let mut svc = part("10.77.7.31:9000", Kind::Service, None, Some("10.77.7.31"));
    svc.under = Some(iem);
    parts.push(svc);
    let pc = Some((
        "iemmixer-snv".to_owned(),
        true,
        vec!["iem-mixer".to_owned(), "10.77.7.31:9000".to_owned()],
    ));
    assert_eq!(machine_with(&parts, &[], "iem-mixer"), None);
    assert_eq!(
        machine_with(
            &parts,
            &[join("iem-mixer", "iemmixer-snv")],
            "10.77.7.31:9000"
        ),
        pc
    );
    // The service joined to the PC's name: the box it hangs from with it.
    assert_eq!(
        machine_with(
            &parts,
            &[join("10.77.7.31:9000", "iemmixer-snv")],
            "iem-mixer"
        ),
        pc
    );
}

#[test]
fn a_device_alone_joined_to_a_name_with_what_hangs_from_it_is_held_by_nothing() {
    // iem-mixer joined to its PC's name with a service at its address
    // hanging from it: the machine is the two, but only the device's own
    // join makes it one (taken out, both are boxes again). The device is
    // not held: it takes another name in its own field, with the name it
    // had or without, and moves into strih-snv with its service.
    let mut parts = snv_lone();
    let iem = parts.iter().position(|p| p.name == "iem-mixer").unwrap();
    let mut svc = part("10.77.7.31:9000", Kind::Service, None, Some("10.77.7.31"));
    svc.under = Some(iem);
    parts.push(svc);
    let joins = [join("iem-mixer", "iemmixer-snv")];
    assert_eq!(held(&parts, &joins, "iem-mixer"), None);
    // The service goes where the box it hangs from goes: held, as under a
    // device of any named machine.
    assert_eq!(
        held(&parts, &joins, "10.77.7.31:9000").as_deref(),
        Some("iemmixer-snv")
    );
    for ok in [
        ask(&["iem-mixer"], "iem-pc", Some("iemmixer-snv")),
        ask(&["iem-mixer"], "iem-pc", None),
        ask(&["iem-mixer"], "strih-snv", None),
    ] {
        assert_eq!(refused(&parts, &joins, &ok), None, "{ok:?}");
    }
    // The service joined alone to the PC's name brings the box it hangs
    // from: only its own join makes the machine, so it is held by nothing;
    // the device is there by the service's join (another name on it would
    // rename the machine: held).
    let by_service = [join("10.77.7.31:9000", "iemmixer-snv")];
    assert_eq!(held(&parts, &by_service, "10.77.7.31:9000"), None);
    assert_eq!(
        held(&parts, &by_service, "iem-mixer").as_deref(),
        Some("iemmixer-snv")
    );
    assert_eq!(
        refused(
            &parts,
            &by_service,
            &ask(&["10.77.7.31:9000"], "strih-snv", None)
        ),
        None
    );
    // Both joined to the name: each is held by the other's join (the
    // service brings its box, the device's join is what names it), so
    // another name on one of them is a rename through a part: refused.
    let both = [
        join("iem-mixer", "iemmixer-snv"),
        join("10.77.7.31:9000", "iemmixer-snv"),
    ];
    for p in ["iem-mixer", "10.77.7.31:9000"] {
        assert_eq!(
            held(&parts, &both, p).as_deref(),
            Some("iemmixer-snv"),
            "{p}"
        );
    }
    assert!(refused(&parts, &both, &ask(&["iem-mixer"], "iem-pc", None)).is_some());
}

#[test]
fn a_part_only_its_own_join_and_its_carried_name_keep_in_a_machine_is_not_held() {
    // wireless-mics joined to iem-mixer's own name (it stands alone: the
    // two are no machine while iem-mixer has a join of its own), then
    // iem-mixer joined to its PC's name: iem-mixer is that machine alone.
    // Neither its own join nor the name it carries holds it: its field
    // takes any name and a move into strih-snv.
    let parts = snv_lone();
    let joins = [
        join("wireless-mics", "iem-mixer"),
        join("iem-mixer", "iemmixer-snv"),
    ];
    assert_eq!(
        machine_with(&parts, &joins, "iem-mixer").map(|m| m.2),
        Some(vec!["iem-mixer".to_owned()])
    );
    assert_eq!(held(&parts, &joins, "iem-mixer"), None);
    for ok in [
        ask(&["iem-mixer"], "strih-snv", None),
        ask(&["iem-mixer"], "iem-pc", None),
        ask(&["iem-mixer"], "iem-mixer", None),
    ] {
        assert_eq!(refused(&parts, &joins, &ok), None, "{ok:?}");
    }
    // So too with a service hanging from it, and when a service's word is
    // the device's own name (the word takes no part joined elsewhere).
    let mut hung = snv_lone();
    let iem = hung.iter().position(|p| p.name == "iem-mixer").unwrap();
    let mut svc = part("10.77.7.31:9000", Kind::Service, None, Some("10.77.7.31"));
    svc.under = Some(iem);
    hung.push(svc);
    assert_eq!(held(&hung, &joins, "iem-mixer"), None);
    let mut worded = snv_lone();
    let mut said = part("10.77.9.31:80", Kind::Service, None, Some("10.77.9.31"));
    said.said = Some("iem-mixer".into());
    worded.push(said);
    let pc = [join("iem-mixer", "iemmixer-snv")];
    assert_eq!(
        machine_with(&worded, &pc, "iem-mixer").map(|m| m.2),
        Some(vec!["iem-mixer".to_owned()])
    );
    assert_eq!(held(&worded, &pc, "iem-mixer"), None);
}

#[test]
fn a_machine_of_one_part_by_its_own_join_holds_nothing_and_takes_any_change() {
    let parts = snv_lone();
    let joins = [join("iem-mixer", "iemmixer-snv")];
    // Its own join is all that makes it: joined elsewhere it is no longer
    // that machine, so it is not held, and nothing a join asks is refused:
    // named anew in its own field (with the name it had, or without),
    // moved into strih-snv, taken out, joined to its own name.
    assert_eq!(held(&parts, &joins, "iem-mixer"), None);
    for ok in [
        ask(&["iem-mixer"], "iem-pc", Some("iemmixer-snv")),
        ask(&["iem-mixer"], "iem-pc", None),
        ask(&["iem-mixer"], "strih-snv", None),
        ask(&["iem-mixer"], "", Some("iemmixer-snv")),
        ask(&["iem-mixer"], "iem-mixer", None),
    ] {
        assert_eq!(refused(&parts, &joins, &ok), None, "{ok:?}");
    }
    // Moved into strih-snv it is a row there; the PC's name is gone.
    let moved = [join("iem-mixer", "strih-snv")];
    let strih = machine_with(&parts, &moved, "iem-mixer").unwrap();
    assert_eq!((strih.0.as_str(), strih.2.len()), ("strih-snv", 4));
    // A part joined to the one-part machine's name joins that machine, and
    // neither is held (each leaves by its own join).
    let two = [
        join("iem-mixer", "iemmixer-snv"),
        join("wireless-mics", "iemmixer-snv"),
    ];
    assert_eq!(
        machine_with(&parts, &two, "wireless-mics").map(|m| m.2),
        Some(vec!["iem-mixer".to_owned(), "wireless-mics".to_owned()])
    );
    assert_eq!(held(&parts, &two, "iem-mixer"), None);
    assert_eq!(held(&parts, &two, "wireless-mics"), None);
    // A machine its services name stays held when it is one part.
    let mut said = snv_lone();
    let svc = said
        .iter()
        .position(|p| p.name == "10.77.9.202:9240")
        .unwrap();
    said[svc].said = Some("strih".into());
    said[svc].addresses = vec!["10.0.0.99".into()];
    assert!(
        group(&said, &[])
            .iter()
            .any(|m| m.name == "strih" && m.parts == [svc])
    );
    assert_eq!(
        held(&said, &[], "10.77.9.202:9240").as_deref(),
        Some("strih")
    );
}

/// SNV on 20.12.2026 (#259): strih-snv and stream-snv each a video node and
/// an OBS service, both served at :8899, with their machine services; cam2
/// a camera.
fn snv_obs() -> (Devices, VideoReport, Vec<Service>) {
    let node = |name: &str, kind: &str, host: &str, port: u16| crate::VideoNode {
        name: name.into(),
        kind: kind.into(),
        host: Some(host.into()),
        port: Some(port),
        ..crate::VideoNode::default()
    };
    let conn = |source: &str, sink: &str| crate::VideoConn {
        source: source.into(),
        sink: sink.into(),
        node: sink.into(),
        kind: "jxs".into(),
        direction: "in".into(),
        ..crate::VideoConn::default()
    };
    let d = Devices {
        devices: vec![device("strih-snv-obs", "10.77.7.22")],
        ..Devices::default()
    };
    let v = VideoReport {
        nodes: vec![
            node("cam2", "cambox", "10.77.9.62", 8896),
            node("strih-snv", "obs", "10.77.9.22", 8899),
            node("stream-snv", "obs", "10.77.9.204", 8899),
        ],
        connections: vec![conn("cam2", "strih-snv"), conn("strih-snv", "stream-snv")],
        ..VideoReport::default()
    };
    let strih: (&str, &[&str]) = ("strih-snv", &["10.77.9.22", "10.77.7.22"]);
    let stream: (&str, &[&str]) = ("stream-snv", &["10.77.9.204", "10.77.7.116"]);
    let app = |id: &str, app: &str, machine, by| Service {
        app: Some(app.into()),
        ..service(id, machine, by)
    };
    let s = vec![
        app("10.77.9.22:8893", "machine", Some(strih), None),
        app(
            "10.77.9.22:8899",
            "obs",
            Some(strih),
            Some("10.77.9.22:8893"),
        ),
        app("10.77.9.204:8893", "machine", Some(stream), None),
        app("10.77.9.204:8899", "obs", Some(stream), None),
    ];
    (d, v, s)
}

fn part_names(parts: &[Part]) -> Vec<&str> {
    parts.iter().map(|p| p.name.as_str()).collect()
}

#[test]
fn an_obs_service_and_the_video_node_of_its_box_are_one_part() {
    let (d, v, s) = snv_obs();
    let parts = parts_of(&d, Some(&v), &s);
    assert_eq!(
        part_names(&parts),
        [
            "strih-snv-obs",
            "cam2",
            "strih-snv",
            "stream-snv",
            "10.77.9.22:8893",
            "10.77.9.204:8893",
        ]
    );
    // The node's part carries what the service says: its machine's word.
    let strih = &parts[2];
    assert_eq!(strih.kind, Kind::Video);
    assert_eq!(strih.said.as_deref(), Some("strih-snv"));
    assert_eq!(strih.addresses, ["10.77.9.22", "10.77.7.22"]);
    // So it alone makes the machine its services name, without its machine
    // service too.
    let obs: Vec<Service> = s
        .iter()
        .filter(|x| x.app.as_deref() == Some("obs"))
        .cloned()
        .collect();
    let parts = parts_of(&d, Some(&v), &obs);
    assert_eq!(
        machines_of(&parts, &[]),
        [
            (
                "strih-snv".to_owned(),
                true,
                vec!["strih-snv".to_owned(), "strih-snv-obs".to_owned()]
            ),
            ("stream-snv".to_owned(), true, vec!["stream-snv".to_owned()]),
        ]
    );
    assert_eq!(
        held(&parts, &[], "stream-snv").as_deref(),
        Some("stream-snv")
    );
    // A node the Map draws no box for (left out, #182): the service is a
    // part of its own.
    let mut out = v.clone();
    out.left_out = vec!["stream-snv".into()];
    let parts = parts_of(&d, Some(&out), &s);
    assert!(part_names(&parts).contains(&"10.77.9.204:8899"));
    assert!(!part_names(&parts).contains(&"stream-snv"));
    // So is every service while no video is read, and a camera's service
    // beside its camera (another app than the node's kind).
    assert_eq!(parts_of(&d, None, &s).len(), 1 + s.len());
    let vcapture = Service {
        app: Some("vcapture".into()),
        ..service("10.77.9.62:8896", None, None)
    };
    let parts = parts_of(&d, Some(&v), &[vcapture]);
    assert!(part_names(&parts).contains(&"10.77.9.62:8896"));
}

#[test]
fn an_obs_box_with_lost_dante_audio_and_no_video_line_is_one_part_too() {
    // The Map draws a box for the node whose Dante input lost samples, also
    // while no video line ends at it: its OBS service is that box's part,
    // in its PC.
    let (d, mut v, s) = snv_obs();
    let dante = |sink: &str, lost: [u64; 4]| crate::VideoConn {
        node: sink.into(),
        sink: sink.into(),
        sink_input: "dante-input".into(),
        kind: "dante".into(),
        direction: "in".into(),
        lost_5m: lost[0],
        lost_1h: lost[1],
        lost_3h: lost[2],
        lost_6h: lost[3],
        ..crate::VideoConn::default()
    };
    // Whatever window the page shows: the server knows none.
    for lost in [[7, 7, 7, 7], [0, 0, 0, 7]] {
        v.connections = vec![dante("strih-snv", lost)];
        let parts = parts_of(&d, Some(&v), &s);
        assert_eq!(
            part_names(&parts),
            [
                "strih-snv-obs",
                "strih-snv",
                "10.77.9.22:8893",
                "10.77.9.204:8893",
                "10.77.9.204:8899",
            ]
        );
        assert_eq!(parts[1].kind, Kind::Video);
        assert_eq!(parts[1].said.as_deref(), Some("strih-snv"));
    }
    // Nothing lost, or the node left out of the Map: no box of its own.
    v.connections = vec![dante("strih-snv", [0; 4])];
    assert!(!part_names(&parts_of(&d, Some(&v), &s)).contains(&"strih-snv"));
    v.connections = vec![dante("strih-snv", [7; 4])];
    v.left_out = vec!["strih-snv".into()];
    assert!(!part_names(&parts_of(&d, Some(&v), &s)).contains(&"strih-snv"));
}

#[test]
fn a_service_asked_by_its_machines_name_is_with_its_video_node_unheard() {
    let of = |host: &str| {
        let parts = [
            part("stream-snv", Kind::Video, None, Some("10.0.0.24")),
            part(&format!("{host}:8910"), Kind::Service, None, Some(host)),
        ];
        group(&parts, &[]).iter().map(|m| m.parts.len()).max()
    };
    assert_eq!(of("stream-snv.lan"), Some(2));
    assert_eq!(of("10.0.0.24"), Some(2));
    // Another name, and an address: no name of a machine.
    assert_ne!(of("stream-snv2.lan"), Some(2));
    assert_ne!(of("10.0.0.25"), Some(2));
}
