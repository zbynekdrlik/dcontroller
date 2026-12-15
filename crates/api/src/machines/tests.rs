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
    // The video node is the machine's own name: held as well.
    assert_eq!(
        held(&parts, &joined, "strih-snv").as_deref(),
        Some("strih-snv")
    );
    // The Ableton PC has no name yet (its address): none of it is held, a
    // join gives it its first name.
    for p in [
        "ABLETON-FOH-dlisten",
        "ABLETON-FOH-dsend",
        "band-asio-dante",
    ] {
        assert_eq!(held(&parts, &joined, p), None, "{p}");
    }
    // Named by one join: every part of it is held, the joined one too (its
    // join taken out, the three stay one machine).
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
