//! The machine joins' store, their moves and their log entries (#260).

use dcontroller_api::{self as api, MachineJoin};

use super::{Joined, Kept, entries, validate};
use crate::history::Store;

fn join(part: &str, machine: &str) -> MachineJoin {
    MachineJoin {
        part: part.into(),
        machine: machine.into(),
    }
}

fn ask(parts: &[&str], machine: &str) -> api::MachineSet {
    api::MachineSet {
        parts: parts.iter().map(|p| (*p).to_owned()).collect(),
        machine: machine.into(),
        was: None,
    }
}

fn set(st: &Store, parts: &[&str], machine: &str, at: i64) -> Vec<Option<String>> {
    st.set_machine(&ask(parts, machine), at, "owner")
        .unwrap()
        .before
}

#[test]
fn a_part_is_joined_to_nothing_until_set_and_an_empty_name_takes_it_out() {
    let st = Store::memory().unwrap();
    assert!(st.machines().unwrap().is_empty());
    assert!(st.places().unwrap().machines.is_empty());

    // SNV: the control side and the Dante side of one PC.
    assert_eq!(
        set(
            &st,
            &["strih-snv", "strih-snv-obs", "strih-snv-intercom"],
            "strih-snv",
            100
        ),
        [None, None, None]
    );
    assert_eq!(set(&st, &["band-asio-dante"], "fohabl", 110), [None]);
    let p = st.places().unwrap();
    // By machine, then part.
    assert_eq!(
        p.machines,
        [
            join("band-asio-dante", "fohabl"),
            join("strih-snv", "strih-snv"),
            join("strih-snv-intercom", "strih-snv"),
            join("strih-snv-obs", "strih-snv"),
        ]
    );
    assert_eq!(p.machine_of("STRIH-SNV-OBS"), Some("strih-snv"));
    assert_eq!(p.machine_names(), ["fohabl", "strih-snv"]);

    // Joined to another machine: the one before is said.
    assert_eq!(
        set(&st, &["strih-snv-intercom"], "fohabl", 120),
        [Some("strih-snv".to_owned())]
    );
    // Case aside, as Dante compares names: the same part, its newest
    // spelling kept.
    assert_eq!(
        set(&st, &["Band-ASIO-Dante"], "fohabl", 130),
        [Some("fohabl".to_owned())]
    );
    assert_eq!(
        st.machines().unwrap(),
        [
            join("Band-ASIO-Dante", "fohabl"),
            join("strih-snv-intercom", "fohabl"),
            join("strih-snv", "strih-snv"),
            join("strih-snv-obs", "strih-snv"),
        ]
    );

    // Out of its machine: no row, as before it was joined.
    assert_eq!(
        set(&st, &["strih-snv-intercom", "never-joined"], "", 140),
        [Some("fohabl".to_owned()), None]
    );
    assert_eq!(
        st.machines().unwrap(),
        [
            join("Band-ASIO-Dante", "fohabl"),
            join("strih-snv", "strih-snv"),
            join("strih-snv-obs", "strih-snv"),
        ]
    );
}

#[test]
fn a_machines_name_takes_its_newest_spelling_on_every_part() {
    let st = Store::memory().unwrap();
    set(&st, &["ableton-dlisten", "ableton-dsend"], "fohabl", 1);
    // One more part, the name typed with capitals: one machine still, and
    // every part says the name the same way.
    set(&st, &["band-asio-dante"], "FohAbl", 2);
    assert_eq!(
        st.machines().unwrap(),
        [
            join("ableton-dlisten", "FohAbl"),
            join("ableton-dsend", "FohAbl"),
            join("band-asio-dante", "FohAbl"),
        ]
    );
    assert_eq!(st.places().unwrap().machine_names(), ["FohAbl"]);
    // Naming a machine: the same request with all its parts.
    assert_eq!(
        set(
            &st,
            &["ableton-dlisten", "ableton-dsend", "band-asio-dante"],
            "foh-ableton",
            3
        ),
        [
            Some("FohAbl".to_owned()),
            Some("FohAbl".to_owned()),
            Some("FohAbl".to_owned())
        ]
    );
    assert_eq!(st.places().unwrap().machine_names(), ["foh-ableton"]);
}

#[test]
fn a_rename_moves_the_join_and_a_forget_drops_it() {
    let st = Store::memory().unwrap();
    set(&st, &["strih-obs", "strih-snv"], "strih-snv", 1);
    // A join left under the new name by a device gone long ago gives way.
    set(&st, &["strih-snv-obs"], "old-pc", 1);
    let m = st.carry_name("strih-obs", "strih-snv-obs").unwrap();
    assert_eq!(m.machine.as_deref(), Some("strih-snv"));
    assert!(
        m.text().contains("; machine strih-snv; Map setting none"),
        "{}",
        m.text()
    );
    assert_eq!(
        st.machines().unwrap(),
        [
            join("strih-snv", "strih-snv"),
            join("strih-snv-obs", "strih-snv")
        ]
    );

    // Seen under a new name (#217): the join follows at once.
    let m = st.follow_name("strih-snv-obs", "strih-obs-2").unwrap();
    assert_eq!(m.machine.as_deref(), Some("strih-snv"));
    assert_eq!(
        st.places().unwrap().machine_of("strih-obs-2"),
        Some("strih-snv")
    );
    // A case-only rename keeps it, in the new spelling.
    st.follow_name("strih-obs-2", "Strih-OBS-2").unwrap();
    assert!(
        st.machines()
            .unwrap()
            .contains(&join("Strih-OBS-2", "strih-snv"))
    );
    // Nothing joined: nothing moved, said so.
    let m = st.carry_name("tascam", "stage-rack-tascam").unwrap();
    assert_eq!(m.machine, None);
    assert!(m.text().contains("; machine none;"), "{}", m.text());

    // A forgotten device that comes back is joined to nothing.
    st.forget("strih-obs-2").unwrap();
    assert_eq!(st.machines().unwrap(), [join("strih-snv", "strih-snv")]);
}

#[test]
fn the_rename_plan_names_the_machine_and_a_changed_join_stops_the_run() {
    use crate::carry::{changed_since, plan};
    let dev = |name: &str| api::Device {
        name: name.into(),
        channels: Some(api::Channels::default()),
        ..api::Device::default()
    };
    let d = api::Devices {
        devices: vec![dev("strih-obs")],
        ..api::Devices::default()
    };
    let places = api::Places {
        machines: vec![join("Strih-OBS", "strih-snv")],
        ..api::Places::default()
    };
    let ask = api::DeviceRename {
        device: "strih-obs".into(),
        name: "strih-snv-obs".into(),
    };
    let p = plan(&d, &[], &places, api::HistoryKeys::default(), &ask).unwrap();
    assert_eq!(p.machine.as_deref(), Some("strih-snv"));
    // Not joined: none.
    let bare = plan(
        &d,
        &[],
        &api::Places::default(),
        api::HistoryKeys::default(),
        &ask,
    )
    .unwrap();
    assert_eq!(bare.machine, None);
    assert_eq!(changed_since(&p, &p), None);
    assert_eq!(
        changed_since(&p, &bare).as_deref(),
        Some("its machine on the Map changed since the plan")
    );
}

#[test]
fn a_request_names_boxes_and_a_plain_name_and_each_part_is_logged() {
    assert!(validate(&ask(&["strih-snv-obs", "10.77.9.202:8790"], "strih-snv")).is_ok());
    assert!(validate(&ask(&["strih-snv-obs"], "")).is_ok());
    // A part is a box's name, up to 64 characters, as a place's device.
    assert!(validate(&ask(&[&"x".repeat(64)], "pc")).is_ok());
    for bad in ["", "a\nb", &"x".repeat(65)] {
        assert_eq!(
            validate(&ask(&[bad], "pc")),
            Err("not a box name".to_owned()),
            "{bad:?}"
        );
    }
    assert_eq!(validate(&ask(&[], "pc")), Err("no part named".to_owned()));
    assert_eq!(
        validate(&ask(&["dsg", "DSG"], "pc")),
        Err("a part named twice".to_owned())
    );
    let many: Vec<String> = (0..=api::MACHINE_PARTS).map(|i| format!("d{i}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    assert_eq!(
        validate(&ask(&many, "pc")),
        Err("at most 64 parts at once".to_owned())
    );
    // A machine's name: plain text as a place's, at most 40 characters.
    assert!(validate(&ask(&["dsg"], &"x".repeat(40))).is_ok());
    assert_eq!(
        validate(&ask(&["dsg"], &"x".repeat(41))),
        Err("a machine's name has at most 40 characters".to_owned())
    );
    for bad in [" pc", "pc ", "p\tc"] {
        assert_eq!(
            validate(&ask(&["dsg"], bad)),
            Err("a machine's name is plain text with no space at its ends".to_owned()),
            "{bad:?}"
        );
    }

    // The name a machine had: a box's name or an address, never control
    // characters.
    let named = |was: &str| api::MachineSet {
        was: Some(was.into()),
        ..ask(&["dsg"], "pc")
    };
    assert!(validate(&named("10.77.7.30")).is_ok());
    assert_eq!(
        validate(&named("a\nb")),
        Err("not a machine's name before".to_owned())
    );
    let joined = |before: Vec<Option<String>>| -> Result<Joined, String> {
        Ok(Joined {
            before,
            ..Joined::default()
        })
    };

    let req = ask(&["strih-snv-obs", "strih-snv-intercom"], "strih-snv");
    let done = joined(vec![None, Some("old-pc".to_owned())]);
    let log = entries("owner@x", 1_800_000_000, &req, &done);
    assert_eq!(log.len(), 2);
    let e = &log[0];
    assert_eq!((e.kind.as_str(), e.what.as_str()), ("place", "machine"));
    assert_eq!(e.rx_device, "strih-snv-obs");
    assert_eq!(e.user, "owner@x");
    assert_eq!(e.at, 1_800_000_000);
    assert_eq!(e.name_before, None);
    assert_eq!(e.name_asked.as_deref(), Some("strih-snv"));
    assert_eq!(e.name_after.as_deref(), Some("strih-snv"));
    assert!(e.ok);
    assert_eq!(e.message, "joined to the machine strih-snv");
    assert_eq!(log[1].rx_device, "strih-snv-intercom");
    assert_eq!(log[1].name_before.as_deref(), Some("old-pc"));

    // Taken out, and asked again: unchanged.
    let out = ask(&["strih-snv-obs", "never-joined"], "");
    let log = entries(
        "o",
        1,
        &out,
        &joined(vec![Some("strih-snv".to_owned()), None]),
    );
    assert_eq!(log[0].message, "taken out of its machine");
    assert_eq!(log[0].name_before.as_deref(), Some("strih-snv"));
    assert_eq!(log[0].name_asked, None);
    assert_eq!(log[0].name_after, None);
    assert_eq!(log[1].message, "unchanged");
    let same = entries(
        "o",
        1,
        &req,
        &joined(vec![Some("strih-snv".to_owned()), None]),
    );
    assert_eq!(same[0].message, "unchanged");

    let failed = entries("o", 1, &req, &Err("disk full".into()));
    assert_eq!(failed.len(), 2);
    assert!(failed.iter().all(|e| !e.ok));
    assert_eq!(failed[0].name_before, None);
    assert_eq!(failed[0].name_after, None);
    assert_eq!(failed[0].message, "not stored: disk full");
}

fn places(st: &Store) -> Vec<(String, String)> {
    st.places()
        .unwrap()
        .places
        .into_iter()
        .map(|p| (p.device, p.place))
        .collect()
}

fn pair(name: &str, place: &str) -> (String, String) {
    (name.to_owned(), place.to_owned())
}

fn named(parts: &[&str], machine: &str, was: &str) -> api::MachineSet {
    api::MachineSet {
        was: Some(was.into()),
        ..ask(parts, machine)
    }
}

#[test]
fn a_machine_named_anew_keeps_when_it_is_drawn() {
    use api::MapShow;
    let st = Store::memory().unwrap();
    let shows = |st: &Store| -> Vec<(String, MapShow)> {
        let all = st.shows().unwrap();
        all.into_iter().map(|s| (s.device, s.show)).collect()
    };
    let pc = |name: &str| api::machine_key(name);
    st.set_show(&pc("10.77.7.30"), MapShow::OnProblem, 1, "owner")
        .unwrap();
    // Its row of the new name has a setting of its own.
    st.set_show("fohabl", MapShow::WhenOn, 1, "owner").unwrap();
    let abl = ["ableton-dlisten", "ableton-dsend"];
    // What the request's Changes say of the setting.
    let log = |req: &api::MachineSet, done: Joined| -> Vec<[String; 4]> {
        let all = entries("o", 1, req, &Ok(done));
        let said = all.into_iter().filter(|e| e.what == "show");
        let of = |e: api::ChangeEntry| {
            let words = |w: Option<String>| w.unwrap_or_default();
            [
                e.rx_device,
                e.rx_label,
                words(e.name_before),
                words(e.name_after),
            ]
        };
        said.map(of).collect()
    };
    let entry = |device: &str, before: &str, after: &str| {
        [device, "machine", before, after].map(str::to_owned)
    };
    let anew = named(&abl, "fohabl", "10.77.7.30");
    let done = st.set_machine(&anew, 10, "owner").unwrap();
    assert_eq!(
        log(&anew, done),
        [entry("fohabl", "always", "only on a problem")]
    );
    assert_eq!(
        shows(&st),
        [
            ("fohabl".into(), MapShow::WhenOn),
            (pc("fohabl"), MapShow::OnProblem)
        ]
    );
    // Its name taken off while one of its parts carries it: the machine is
    // still called so, and is drawn as set.
    let still = named(&["fohabl", "ableton-dsend"], "", "fohabl");
    let done = st.set_machine(&still, 11, "owner").unwrap();
    assert_eq!(done.show, None);
    assert_eq!(shows(&st).len(), 2);
    // No part carries it: drawn always again, the row's setting stays.
    let off = named(&abl, "", "fohabl");
    let done = st.set_machine(&off, 12, "owner").unwrap();
    assert_eq!(
        log(&off, done),
        [entry("fohabl", "only on a problem", "always")]
    );
    assert_eq!(shows(&st), [("fohabl".into(), MapShow::WhenOn)]);
}

#[test]
fn a_machine_named_anew_keeps_its_place() {
    // A place belongs to a name. The Ableton PC, still named by its
    // address, was dragged to FOH1; then it is named.
    let st = Store::memory().unwrap();
    st.set_place("10.77.7.30", "FOH1", None).unwrap();
    st.set_place("mbc-snv", "FOH2", None).unwrap();
    let abl = ["ableton-dlisten", "ableton-dsend"];
    let first = named(&abl, "fohabl", "10.77.7.30");
    let done = st.set_machine(&first, 10, "owner").unwrap();
    assert_eq!(done.before, [None, None]);
    let kept = Kept {
        place: "FOH1".into(),
        under: "fohabl".into(),
        gave_way: None,
    };
    assert_eq!(done.place, Some(kept));
    assert_eq!(
        places(&st),
        [pair("fohabl", "FOH1"), pair("mbc-snv", "FOH2")]
    );
    // Logged with the joins: the place, under the new name, which had none.
    let log = entries("owner@x", 10, &first, &Ok(done));
    assert_eq!(log.len(), 3);
    let e = &log[2];
    assert_eq!((e.kind.as_str(), e.what.as_str()), ("place", "place"));
    assert_eq!(e.rx_device, "fohabl");
    assert_eq!(e.name_before, None);
    assert_eq!(e.name_after.as_deref(), Some("FOH1"));
    assert_eq!(
        e.message,
        "place kept with the machine's new name (was 10.77.7.30)"
    );

    // Named again, only its spelling: the place follows, no place is lost.
    let respelled = named(&abl, "FohAbl", "fohabl");
    let done = st.set_machine(&respelled, 11, "owner").unwrap();
    assert_eq!(
        done.place.map(|k| (k.place, k.gave_way)),
        Some(("FOH1".into(), None))
    );
    assert_eq!(places(&st)[0], pair("FohAbl", "FOH1"));
    // Named as a name that has a place of its own (a device gone long
    // ago): that place gives way, and the log says which.
    let done = st.set_machine(&named(&abl, "mbc-snv", "FohAbl"), 12, "owner");
    let kept = done.as_ref().unwrap().place.clone().unwrap();
    assert_eq!(kept.gave_way.as_deref(), Some("FOH2"));
    assert_eq!(places(&st), [pair("mbc-snv", "FOH1")]);
    let log = entries("o", 12, &named(&abl, "mbc-snv", "FohAbl"), &done);
    assert_eq!(log[2].name_before.as_deref(), Some("FOH2"));
    assert_eq!(log[2].name_after.as_deref(), Some("FOH1"));
    // A machine with no place and a join (no name before) move none.
    let bare = named(&["strih-snv-obs"], "strih-snv", "10.77.7.115");
    assert_eq!(st.set_machine(&bare, 13, "owner").unwrap().place, None);
    let join = ask(&["dsg"], "lv1");
    assert_eq!(st.set_machine(&join, 14, "owner").unwrap().place, None);
    assert_eq!(places(&st), [pair("mbc-snv", "FOH1")]);
}

#[test]
fn a_machine_whose_name_is_taken_off_stands_where_it_stood() {
    let st = Store::memory().unwrap();
    let abl = ["ableton-dlisten", "ableton-dsend"];
    // Named by a join, in a place of its own; each part has a place from
    // before it was a part (not shown since: a row stands in its machine).
    set(&st, &abl, "fohabl", 1);
    st.set_place("fohabl", "FOH1", None).unwrap();
    st.set_place("ableton-dlisten", "Stage", None).unwrap();
    st.set_place("ableton-dsend", "Stage", None).unwrap();
    // Its name off: the joins are cleared and its place goes to its first
    // part, so the machine (by its address now, standing by its first
    // part's place) stands where it stood. That part's own gives way.
    let off = named(&abl, "", "fohabl");
    let done = st.set_machine(&off, 2, "owner").unwrap();
    assert_eq!(done.before, [Some("fohabl".into()), Some("fohabl".into())]);
    assert_eq!(
        done.place,
        Some(Kept {
            place: "FOH1".into(),
            under: "ableton-dlisten".into(),
            gave_way: Some("Stage".into()),
        })
    );
    assert!(st.places().unwrap().machines.is_empty());
    assert_eq!(
        places(&st),
        [
            pair("ableton-dlisten", "FOH1"),
            pair("ableton-dsend", "Stage")
        ]
    );
    let log = entries("o", 2, &off, &Ok(done));
    assert_eq!(log.len(), 3);
    assert_eq!(log[2].rx_device, "ableton-dlisten");
    assert_eq!(log[2].name_before.as_deref(), Some("Stage"));
    assert_eq!(log[2].name_after.as_deref(), Some("FOH1"));
    assert_eq!(
        log[2].message,
        "place kept with the part (the machine's name fohabl taken off)"
    );

    // A machine named by its video node, named, then its name taken off:
    // the place is the node's again (the node's name is the machine's).
    let st = Store::memory().unwrap();
    let cam = ["cam1", "10.9.9.9:8790", "cam1-dante"];
    st.set_place("cam1", "Regie", None).unwrap();
    st.set_machine(&named(&cam, "ob-van", "cam1"), 1, "owner")
        .unwrap();
    assert_eq!(places(&st), [pair("ob-van", "Regie")]);
    let off = named(&cam, "", "ob-van");
    let done = st.set_machine(&off, 2, "owner").unwrap();
    assert_eq!(done.place.unwrap().under, "cam1");
    assert_eq!(places(&st), [pair("cam1", "Regie")]);

    // One part joined to a machine by the name its video node carries; the
    // name taken off: the place stays under that name, nothing is said of
    // a place, and only the part that had a join is logged.
    let st = Store::memory().unwrap();
    st.set_place("cam1", "Regie", None).unwrap();
    set(&st, &["cam1-dante"], "CAM1", 1);
    let off = named(&cam, "", "CAM1");
    let done = st.set_machine(&off, 2, "owner").unwrap();
    assert_eq!(done.place, None);
    assert_eq!(places(&st), [pair("cam1", "Regie")]);
    let log = entries("o", 2, &off, &Ok(done));
    assert_eq!(log.len(), 1, "{log:?}");
    assert_eq!(log[0].rx_device, "cam1-dante");
    assert_eq!(log[0].message, "taken out of its machine");
    // No part had a join: the request still leaves its trace.
    let again = st.set_machine(&off, 3, "owner");
    assert_eq!(entries("o", 3, &off, &again).len(), 3);

    // A machine with no place of its own: nothing moves.
    let st = Store::memory().unwrap();
    set(&st, &abl, "fohabl", 1);
    st.set_place(abl[1], "Stage", None).unwrap();
    let done = st.set_machine(&named(&abl, "", "fohabl"), 2, "owner");
    assert_eq!(done.unwrap().place, None);
    assert_eq!(places(&st), [pair(abl[1], "Stage")]);
}

#[test]
fn a_part_joined_to_its_own_name_with_the_name_it_had_stands_where_its_machine_stood() {
    // Every PC reads as a PC (#260): iem-mixer joined alone to its PC's
    // name is that machine of one row; the machine was put in FOH (kept
    // under its name), the device kept STAGE from before. Joined to its own
    // name in its field (no machine after), the page sends the machine's
    // name as `was`: the place moves to the device's own name, the old one
    // gives way, and the box stands where the machine stood.
    let st = Store::memory().unwrap();
    set(&st, &["iem-mixer"], "iemmixer-snv", 1);
    st.set_place("iem-mixer", "STAGE", None).unwrap();
    st.set_place("iemmixer-snv", "FOH", None).unwrap();
    let own = named(&["iem-mixer"], "IEM-MIXER", "iemmixer-snv");
    let done = st.set_machine(&own, 2, "owner").unwrap();
    assert_eq!(done.before, [Some("iemmixer-snv".into())]);
    assert_eq!(done.also, Vec::<String>::new());
    assert_eq!(
        done.place,
        Some(Kept {
            place: "FOH".into(),
            under: "IEM-MIXER".into(),
            gave_way: Some("STAGE".into()),
        })
    );
    assert_eq!(places(&st), [pair("IEM-MIXER", "FOH")]);
    assert_eq!(st.machines().unwrap(), [join("iem-mixer", "IEM-MIXER")]);
    let log = entries("o", 2, &own, &Ok(done));
    assert_eq!(log.len(), 2);
    assert_eq!(log[0].message, "joined to the machine IEM-MIXER");
    assert_eq!(log[1].rx_device, "IEM-MIXER");
    assert_eq!(log[1].name_before.as_deref(), Some("STAGE"));
    assert_eq!(log[1].name_after.as_deref(), Some("FOH"));
}

#[test]
fn a_part_not_on_the_map_follows_its_machines_new_name() {
    // The request names the parts the Map shows; one joined to the same
    // machine that is not listed now (a video node while the list is not
    // read) takes the new name too, or it would come back as a second
    // machine under the old one.
    let st = Store::memory().unwrap();
    set(
        &st,
        &["strih-snv-obs", "strih-snv", "10.77.9.202:8790"],
        "regie",
        1,
    );
    let req = named(&["strih-snv-obs"], "Rezia", "REGIE");
    st.set_machine(&req, 2, "owner").unwrap();
    let p = st.places().unwrap();
    assert_eq!(p.machine_names(), ["Rezia"]);
    assert_eq!(p.machine_of("strih-snv"), Some("Rezia"));
    assert_eq!(p.machine_of("10.77.9.202:8790"), Some("Rezia"));
    // Each has its Changes entry: a change nobody named is still logged.
    let again = named(&["strih-snv-obs"], "regie", "Rezia");
    let done = st.set_machine(&again, 3, "owner").unwrap();
    assert_eq!(done.also, ["10.77.9.202:8790", "strih-snv"]);
    let log = entries("owner@x", 3, &again, &Ok(done));
    assert_eq!(log.len(), 3, "{log:?}");
    let e = &log[2];
    assert_eq!((e.kind.as_str(), e.what.as_str()), ("place", "machine"));
    assert_eq!(
        (e.rx_device.as_str(), e.user.as_str()),
        ("strih-snv", "owner@x")
    );
    assert_eq!(e.name_before.as_deref(), Some("Rezia"));
    assert_eq!(e.name_after.as_deref(), Some("regie"));
    assert_eq!(
        e.message,
        "joined to the machine regie (with its machine's new name)"
    );
    // The same name spelled anew is no change of theirs.
    let respelled = named(&["strih-snv-obs"], "Regie", "regie");
    assert!(
        st.set_machine(&respelled, 4, "owner")
            .unwrap()
            .also
            .is_empty()
    );
    assert_eq!(st.places().unwrap().machine_names(), ["Regie"]);
    // A join (no name before) moves no other part.
    set(&st, &["strih-snv-obs"], "elsewhere", 5);
    assert_eq!(st.places().unwrap().machine_of("strih-snv"), Some("Regie"));
    // The machine's name taken off: its parts that are not on the Map are
    // taken out too (the name would come back with them), each logged.
    set(&st, &["strih-snv-obs"], "Regie", 6);
    let off = named(&["strih-snv-obs"], "", "Regie");
    let done = st.set_machine(&off, 7, "owner").unwrap();
    assert_eq!(done.also, ["10.77.9.202:8790", "strih-snv"]);
    assert!(st.places().unwrap().machines.is_empty());
    let log = entries("o", 7, &off, &Ok(done));
    assert_eq!(log.len(), 3);
    assert_eq!(log[1].rx_device, "10.77.9.202:8790");
    assert_eq!(log[1].name_before.as_deref(), Some("Regie"));
    assert_eq!(log[1].name_after, None);
    assert_eq!(
        log[1].message,
        "taken out of its machine (its name taken off)"
    );
}

#[test]
fn a_name_has_one_place_its_case_aside() {
    // Dante compares names case aside, and a join may spell a machine's
    // name anew: a place set under another spelling replaces the row, it
    // never adds a second one (which a rename could then not move).
    let st = Store::memory().unwrap();
    st.set_place("stream-snv", "FOH", None).unwrap();
    assert_eq!(
        st.set_place("STREAM-SNV", "Stage", None)
            .unwrap()
            .as_deref(),
        Some("FOH")
    );
    assert_eq!(places(&st), [pair("STREAM-SNV", "Stage")]);
    assert_eq!(
        st.set_place("Stream-SNV", "", None).unwrap().as_deref(),
        Some("Stage")
    );
    assert!(places(&st).is_empty());
    // Its position in its place is its own whatever the spelling: set
    // again in the place it is in, it stays where it is; and a box is put
    // before another by that one's name, its case aside.
    for name in ["PLAYER", "desk", "rack"] {
        st.set_place(name, "FOH", None).unwrap();
    }
    st.set_place("player", "FOH", None).unwrap();
    assert_eq!(
        places(&st),
        [
            pair("player", "FOH"),
            pair("desk", "FOH"),
            pair("rack", "FOH")
        ]
    );
    st.set_place("rack", "FOH", Some("DESK")).unwrap();
    assert_eq!(
        places(&st),
        [
            pair("player", "FOH"),
            pair("rack", "FOH"),
            pair("desk", "FOH")
        ]
    );
    for name in ["player", "desk", "rack"] {
        st.set_place(name, "", None).unwrap();
    }

    // Two rows of one name from before this rule: a rename of the device
    // or of the machine moves the place of the exact spelling and leaves
    // one row, never a failed write.
    let two = || {
        let st = Store::memory().unwrap();
        st.set_place("stream-snv", "FOH", None).unwrap();
        st.set_place("other", "Stage", None).unwrap();
        st.conn()
            .execute(
                "INSERT INTO place (device, place, ord) VALUES ('STREAM-SNV', 'Stage', 9)",
                [],
            )
            .unwrap();
        assert_eq!(places(&st).len(), 3);
        st
    };
    let st = two();
    let moved = st.carry_name("stream-snv", "stream-pp").unwrap();
    assert_eq!(moved.place.as_deref(), Some("FOH"));
    assert_eq!(
        places(&st),
        [pair("stream-pp", "FOH"), pair("other", "Stage")]
    );
    let st = two();
    let done = st
        .set_machine(
            &named(&["stream-snv", "x"], "ob-van", "STREAM-SNV"),
            1,
            "owner",
        )
        .unwrap();
    assert_eq!(done.place.unwrap().place, "Stage");
    assert_eq!(
        places(&st),
        [pair("other", "Stage"), pair("ob-van", "Stage")]
    );
}

#[test]
fn a_name_given_up_moves_only_the_parts_off_the_map_and_its_place() {
    // A placed `foh-snv` machine its service now names `fohabl` (#260): the
    // last row still joined to `foh-snv` is joined to the word with
    // `was: foh-snv`. A box on the Map still joined to `foh-snv` that the
    // request does not name (the Yamaha card) keeps its join: the confirm
    // never asked for it. One off the Map follows the name, as when a
    // machine is named anew; the place goes to the word.
    let rows = ["ableton-dlisten", "band-asio-dante"];
    let on_map = ["ableton-dlisten", "band-asio-dante", "yamaha-card"];
    let joined = |st: &Store| -> Vec<(String, String)> {
        st.machines()
            .unwrap()
            .into_iter()
            .map(|j| (j.part, j.machine))
            .collect()
    };
    let st = Store::memory().unwrap();
    set(&st, &rows[..1], "fohabl", 1);
    set(&st, &rows[1..], "foh-snv", 1);
    set(&st, &["yamaha-card", "old-laptop"], "foh-snv", 1);
    st.set_place("foh-snv", "FOH", None).unwrap();
    let req = named(&rows[1..], "fohabl", "foh-snv");
    let done = st.set_machine_on(&req, 2, "owner", &on_map).unwrap();
    assert_eq!(done.also, ["old-laptop"]);
    assert_eq!(done.place.unwrap().under, "fohabl");
    assert_eq!(places(&st), [pair("fohabl", "FOH")]);
    let mut now = joined(&st);
    now.sort();
    assert_eq!(
        now,
        [
            pair("ableton-dlisten", "fohabl"),
            pair("band-asio-dante", "fohabl"),
            pair("old-laptop", "fohabl"),
            pair("yamaha-card", "foh-snv"),
        ]
    );

    // Taken out instead: the place goes to the part, the card keeps its
    // join, the one off the Map is taken out with the name.
    let st = Store::memory().unwrap();
    set(&st, &rows[..1], "fohabl", 1);
    set(&st, &rows[1..], "foh-snv", 1);
    set(&st, &["yamaha-card", "old-laptop"], "foh-snv", 1);
    st.set_place("foh-snv", "FOH", None).unwrap();
    let req = named(&rows[1..], "", "foh-snv");
    let done = st.set_machine_on(&req, 2, "owner", &on_map).unwrap();
    assert_eq!(done.also, ["old-laptop"]);
    assert_eq!(places(&st), [pair("band-asio-dante", "FOH")]);
    let mut now = joined(&st);
    now.sort();
    assert_eq!(
        now,
        [
            pair("ableton-dlisten", "fohabl"),
            pair("yamaha-card", "foh-snv"),
        ]
    );
}
