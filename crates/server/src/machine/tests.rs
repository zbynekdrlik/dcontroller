//! The machine joins' store, their moves and their log entries (#260).

use dcontroller_api::{self as api, MachineJoin};

use super::{Joined, entries, validate};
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
            place: None,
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

#[test]
fn a_machine_named_anew_keeps_its_place() {
    // A place belongs to a name. The Ableton PC, still named by its
    // address, was dragged to FOH1; then it is named.
    let st = Store::memory().unwrap();
    st.set_place("10.77.7.30", "FOH1", None).unwrap();
    st.set_place("mbc-snv", "FOH2", None).unwrap();
    let named = api::MachineSet {
        was: Some("10.77.7.30".into()),
        ..ask(&["ableton-dlisten", "ableton-dsend"], "fohabl")
    };
    let done = st.set_machine(&named, 10, "owner").unwrap();
    assert_eq!(done.before, [None, None]);
    assert_eq!(done.place.as_deref(), Some("FOH1"));
    let places = |st: &Store| -> Vec<(String, String)> {
        st.places()
            .unwrap()
            .places
            .into_iter()
            .map(|p| (p.device, p.place))
            .collect()
    };
    assert_eq!(
        places(&st),
        [
            ("fohabl".to_owned(), "FOH1".to_owned()),
            ("mbc-snv".to_owned(), "FOH2".to_owned())
        ]
    );
    // Logged with the joins: the place stayed, under the new name.
    let log = entries("owner@x", 10, &named, &Ok(done));
    assert_eq!(log.len(), 3);
    let e = &log[2];
    assert_eq!((e.kind.as_str(), e.what.as_str()), ("place", "place"));
    assert_eq!(e.rx_device, "fohabl");
    assert_eq!(e.name_before.as_deref(), Some("FOH1"));
    assert_eq!(e.name_after.as_deref(), Some("FOH1"));
    assert_eq!(
        e.message,
        "place kept with the machine's new name (was 10.77.7.30)"
    );

    // Named again, only its spelling: the place follows, no place is lost.
    let respelled = api::MachineSet {
        was: Some("fohabl".into()),
        ..ask(&["ableton-dlisten", "ableton-dsend"], "FohAbl")
    };
    assert_eq!(
        st.set_machine(&respelled, 11, "owner")
            .unwrap()
            .place
            .as_deref(),
        Some("FOH1")
    );
    assert_eq!(places(&st)[0], ("FohAbl".to_owned(), "FOH1".to_owned()));
    // A machine with no place, a join (no name before) and a name taken
    // off move none; the name taken off leaves the place where it is.
    let bare = api::MachineSet {
        was: Some("10.77.7.115".into()),
        ..ask(&["strih-snv-obs"], "strih-snv")
    };
    assert_eq!(st.set_machine(&bare, 12, "owner").unwrap().place, None);
    assert_eq!(
        st.set_machine(&ask(&["mbc-snv"], "mbc"), 13, "owner")
            .unwrap()
            .place,
        None
    );
    let off = api::MachineSet {
        was: Some("FohAbl".into()),
        ..ask(&["ableton-dlisten", "ableton-dsend"], "")
    };
    assert_eq!(st.set_machine(&off, 14, "owner").unwrap().place, None);
    assert_eq!(places(&st).len(), 2);
    assert_eq!(entries("o", 14, &off, &Ok(Joined::default())).len(), 2);
}
