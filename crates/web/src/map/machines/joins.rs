//! What a change of one part's join does to the machine it stands in
//! (#260), asked of the grouping on SNV's shape: `after_join`,
//! `named_anew_by`, `unnamed_by_out`.

use dcontroller_api::{Devices, MachineJoin};

use super::super::{Layer, NodeKind, Span, build, only};
use super::tests::{at, join, snv_boxes, snv_devices, snv_services, snv_video};
use super::*;

#[test]
fn what_a_join_or_a_take_out_does_to_a_machines_name_is_asked_of_the_grouping() {
    let d = snv_devices();
    let boxes = snv_boxes(&d);
    let rig = |joins: &[MachineJoin]| {
        with_machines(&boxes, &d, Some(&snv_video()), &snv_services(), joins)
    };
    let abl = [
        "ABLETON-FOH-dlisten",
        "ABLETON-FOH-dsend",
        "band-asio-dante",
    ];
    let lone = "foh-abl-yamaha-accelerator";
    let some = |name: &str| Some(name.to_owned());

    // No join yet. A join gives the Ableton PC (by its address so far) its
    // first name: the name it had goes with the join, its place follows.
    let g = rig(&[]);
    assert_eq!(named_anew_by(&g, &[], abl[1], "fohabl"), some("10.77.7.30"));
    // Joined to what is there (a machine, a box alone, another machine's
    // address): that one's place stands.
    for name in ["STRIH-SNV", "Stream-SNV", "10.77.7.115"] {
        assert_eq!(named_anew_by(&g, &[], abl[1], name), None, "{name}");
    }
    // A part of the machine its video node names: the node's place stays
    // the node's. A box alone names no machine anew.
    assert_eq!(named_anew_by(&g, &[], "10.77.9.202:8790", "regie"), None);
    assert_eq!(named_anew_by(&g, &[], lone, "regie"), None);
    assert_eq!(unnamed_by_out(&g, &[], abl[1]), None);

    // The PC named by one join. That join changed names it anew; the same
    // name spelled anew, or another part joined to another name (the PC
    // then carries two join names), does not.
    let one = [join(abl[1], "fohabl")];
    let g = rig(&one);
    assert_eq!(named_anew_by(&g, &one, abl[1], "abl2"), some("fohabl"));
    assert_eq!(named_anew_by(&g, &one, abl[1], "FohAbl"), None);
    assert_eq!(named_anew_by(&g, &one, abl[2], "abl2"), None);
    // The last join taken out: the name goes, the PC is by its address
    // again; asked with every row and the name it had.
    let all: Vec<String> = abl.iter().map(|n| (*n).to_owned()).collect();
    assert_eq!(
        unnamed_by_out(&g, &one, abl[1]),
        Some(Change {
            was: "fohabl".into(),
            rows: all.clone(),
            after: vec![("10.77.7.30".to_owned(), all.clone())],
            kept: false,
        })
    );
    // A join to the name one of its own rows has names the machine anew
    // too (nothing joins in from outside): the place follows.
    assert_eq!(
        named_anew_by(&rig(&[]), &[], abl[1], "band-asio-dante"),
        some("10.77.7.30")
    );
    // A part with no join has none to take out.
    assert_eq!(unnamed_by_out(&g, &one, abl[2]), None);
    // Not the last join: another row has one, or a part off the Map does.
    let two = [join(abl[1], "fohabl"), join(abl[2], "fohabl")];
    assert_eq!(unnamed_by_out(&rig(&two), &two, abl[2]), None);
    let hidden = [join(abl[1], "fohabl"), join("not-listed", "fohabl")];
    assert_eq!(unnamed_by_out(&rig(&hidden), &hidden, abl[1]), None);

    // Two join names in one machine: the first joined row names it. That
    // join taken out clears that join only: the other rows keep theirs.
    let mixed = [
        join(abl[0], "abl2"),
        join(abl[1], "fohabl"),
        join(lone, "fohabl"),
    ];
    let g = rig(&mixed);
    assert_eq!(standing_in(&g, lone), Some("abl2"));
    assert_eq!(unnamed_by_out(&g, &mixed, abl[0]), None);
    assert_eq!(named_anew_by(&g, &mixed, abl[0], "abl3"), None);

    // A box joined to a machine by the machine's own address: the machine
    // goes by that address with or without it. Taken out, or joined
    // elsewhere, the machine keeps its name and its place.
    let by_address = [join(lone, "10.77.7.30")];
    let g = rig(&by_address);
    assert_eq!(standing_in(&g, lone), Some("10.77.7.30"));
    assert_eq!(unnamed_by_out(&g, &by_address, lone), None);
    assert_eq!(named_anew_by(&g, &by_address, lone, "truck"), None);

    // The Dante side joined to the name the control side's video node
    // carries: taken out, the machine keeps that name.
    let side = [join("strih-snv-obs", "strih-snv")];
    assert_eq!(unnamed_by_out(&rig(&side), &side, "strih-snv-obs"), None);
    // A join that names the video node's machine: taken out, the machine
    // goes by its node again, so its name is taken off.
    let named = [join("10.77.9.202:8790", "regie")];
    let off = unnamed_by_out(&rig(&named), &named, "10.77.9.202:8790").unwrap();
    let control = ["strih-snv", "10.77.9.202:8790", "10.77.9.202:9240"];
    assert_eq!((off.was.as_str(), off.kept), ("regie", false));
    assert_eq!(off.rows, control);
    assert_eq!(off.after.len(), 1);
    assert_eq!(
        (off.after[0].0.as_str(), &off.after[0].1[..]),
        ("strih-snv", &control.map(str::to_owned)[..])
    );

    // A part with siblings by facts, joined to another machine by that
    // machine's address: the two are one frame by that address. Taken out,
    // or joined elsewhere, the rows part again and the Dante side still
    // goes by its address: its place is its own, nothing follows the part.
    for part in ["10.77.9.202:8790", abl[1]] {
        let tied = [join(part, "10.77.7.115")];
        let g = rig(&tied);
        assert_eq!(standing_in(&g, "strih-snv-obs"), Some("10.77.7.115"));
        assert_eq!(standing_in(&g, part), Some("10.77.7.115"));
        assert_eq!(unnamed_by_out(&g, &tied, part), None, "{part}");
        assert_eq!(named_anew_by(&g, &tied, part, "regie"), None, "{part}");
    }

    // Over every state one join makes of the SNV shape and every next
    // click on a part: a name is given up only when no machine goes by it
    // after, and a machine is named anew only as a whole.
    let (parts, _) = facts(&boxes, &d, Some(&snv_video()), &snv_services());
    let mut words: Vec<String> = parts.iter().map(|p| p.name.clone()).collect();
    words.extend(
        [
            "10.77.7.30",
            "10.77.7.115",
            "10.77.9.202",
            "fohabl",
            "regie",
        ]
        .map(str::to_owned),
    );
    let mut states: Vec<Vec<MachineJoin>> = vec![Vec::new()];
    for p in &parts {
        for w in &words {
            states.push(vec![join(&p.name, w)]);
            states.push(vec![join(&p.name, w), join(abl[0], "abl2")]);
        }
    }
    let mut asked = 0;
    for joins in &states {
        let g = rig(joins);
        let goes_by = |joins: &[MachineJoin], name: &str| {
            group(&g.parts, joins)
                .iter()
                .any(|m| m.name.eq_ignore_ascii_case(name))
        };
        let without = |part: &str| -> Vec<MachineJoin> {
            joins
                .iter()
                .filter(|j| !j.part.eq_ignore_ascii_case(part))
                .cloned()
                .collect()
        };
        for p in &parts {
            if let Some(c) = unnamed_by_out(&g, joins, &p.name) {
                asked += 1;
                assert!(
                    !goes_by(&without(&p.name), &c.was),
                    "{joins:?} out {}",
                    p.name
                );
            }
            for w in &words {
                if let Some(was) = named_anew_by(&g, joins, &p.name, w) {
                    asked += 1;
                    let mut then = without(&p.name);
                    then.push(join(&p.name, w));
                    assert!(!goes_by(&then, &was), "{joins:?} {} to {w}", p.name);
                    assert!(goes_by(&then, w), "{joins:?} {} to {w}", p.name);
                    assert!(!goes_by(joins, w), "{joins:?} {} to {w}", p.name);
                }
            }
        }
    }
    assert!(asked > 20, "{asked}");

    // A part alone joined to a name is a machine of one row (#260, every
    // PC reads as a PC). Named anew in its own field: the name it had goes
    // with the join, so its place follows. Its join taken out: the machine
    // is gone, so the request takes its name off (the row, the name it
    // had), and a place kept under that name goes to the part.
    let alone = [join(lone, "foh-card")];
    let g = rig(&alone);
    assert_eq!(standing_in(&g, lone), Some("foh-card"));
    assert_eq!(
        named_anew_by(&g, &alone, lone, "yamaha-pc"),
        some("foh-card")
    );
    assert_eq!(named_anew_by(&g, &alone, lone, "STRIH-SNV"), None);
    assert_eq!(
        unnamed_by_out(&g, &alone, lone),
        Some(Change {
            was: "foh-card".into(),
            rows: vec![lone.to_owned()],
            after: Vec::new(),
            kept: false,
        })
    );
    // Not the last join to its name (a part off the Map carries it too):
    // the part alone.
    let shared = [join(lone, "foh-card"), join("not-listed", "foh-card")];
    assert_eq!(unnamed_by_out(&rig(&shared), &shared, lone), None);
    // Joined to its own name (case aside) in its field: no machine after
    // either, so that join sends the name it had too, and the place kept
    // under it goes to the part's own name (review of the "every PC" line:
    // the place was left under a name no box goes by).
    use crate::machine::join_request;
    use dcontroller_api::{MachineSet, Places};
    let store = |joins: &[MachineJoin]| Places {
        machines: joins.to_vec(),
        ..Places::default()
    };
    let own = "FOH-ABL-YAMAHA-ACCELERATOR";
    assert_eq!(
        join_request(&g, Some(&store(&alone)), lone, own),
        MachineSet {
            parts: vec![lone.to_owned()],
            machine: own.to_owned(),
            was: some("foh-card"),
        }
    );
    // A machine of two boxes only by a join to the other's name (the card
    // joined to the lone stream-snv node): the name it had is that box's
    // own, whose place stays the box's. Its join to its own name sends no
    // other name; its take-out names both rows, so the server keeps the
    // place with the box that carries the name.
    let carried = [join(lone, "stream-snv")];
    let g = rig(&carried);
    assert_eq!(standing_in(&g, lone), Some("stream-snv"));
    assert_eq!(
        join_request(&g, Some(&store(&carried)), lone, lone).was,
        None
    );
    assert_eq!(
        crate::machine::out_request(&g, Some(&store(&carried)), lone).parts,
        ["stream-snv", lone]
    );
    // The card joined to the name of a box that stands in another machine
    // by a join of its own (the Ableton PC's dlisten, joined to `abl2`):
    // the card alone is the machine of that name. Whose place is kept
    // under that name is asked of `machines::goes_by`, the one rule: while
    // `abl2` has no place of its own it stands in its first placed row's,
    // dlisten's, so the place is the PC's and the take-out sends no name
    // to move; once `abl2` has its own, only the card's machine reads it,
    // so the take-out carries it to the card.
    let foreign = [join(lone, abl[0]), join(abl[0], "abl2")];
    let placed = |places: &[(&str, &str)]| {
        let mut g = rig(&foreign);
        g.places = places
            .iter()
            .map(|(n, p)| ((*n).to_owned(), (*p).to_owned()))
            .collect();
        g
    };
    // With no place stored at all nobody keeps it: the name goes with the
    // take-out (the server then has nothing to move).
    let g = placed(&[]);
    assert_eq!(
        crate::machine::out_request(&g, Some(&store(&foreign)), lone).was,
        some(abl[0])
    );
    let g = placed(&[(abl[0], "FOH")]);
    assert_eq!(standing_in(&g, lone), Some(abl[0]));
    assert_eq!(standing_in(&g, abl[0]), Some("abl2"));
    assert_eq!(unnamed_by_out(&g, &foreign, lone), None);
    assert_eq!(
        crate::machine::out_request(&g, Some(&store(&foreign)), lone),
        MachineSet {
            parts: vec![lone.to_owned()],
            machine: String::new(),
            was: None,
        }
    );
    let g = placed(&[(abl[0], "FOH"), ("abl2", "Regie")]);
    assert_eq!(
        crate::machine::out_request(&g, Some(&store(&foreign)), lone),
        MachineSet {
            parts: vec![lone.to_owned()],
            machine: String::new(),
            was: some(abl[0]),
        }
    );

    // The facts ride on every view's graph, and on a rig with no machine.
    assert_eq!(only(&g, Layer::Audio).parts, g.parts);
    let bare = Devices {
        devices: vec![at("desk", "10.0.7.21", 0, &[])],
        ..Devices::default()
    };
    let none = with_machines(&build(&bare, None, Span::H1), &bare, None, &[], &[]);
    assert_eq!(none.parts.len(), 1);
    assert!(none.nodes.iter().all(|n| n.kind != NodeKind::Machine));
}
