//! A machine's place when its services name it anew (#260, contract v2):
//! the operator named and placed a machine; later its services say another
//! name (`machine.name`). The machine keeps the place stored under the name
//! it went by until its new name has a place of its own, read off the store
//! as it is: nothing is moved or deleted there by reading. On SNV's shape.

use dcontroller_api::service::{Service, ServiceMachine};
use dcontroller_api::{DeviceShow, MachineJoin, MapShow};

use super::super::show::{self, Reveal};
use super::super::{
    Graph, Layer, Span, build, layout, machine_node_of, only, place_of, placed_as, placed_under,
    rows_of, svg, with_video,
};
use super::tests::{at, join, snv_devices, snv_services, snv_video};
use super::*;

/// The Ableton PC's Dante side (10.77.7.30), its rows in their order.
const ABL: [&str; 3] = [
    "ABLETON-FOH-dlisten",
    "ABLETON-FOH-dsend",
    "band-asio-dante",
];

/// A rig service at `id` (`host:port`); with `word`, it speaks contract v2
/// and says its machine and the machine's `addresses`.
fn service(id: &str, word: Option<&str>, addresses: &[&str]) -> Service {
    Service {
        id: id.into(),
        host: id.rsplit_once(':').map_or(id, |(h, _)| h).into(),
        app: Some("dlisten".into()),
        version: Some("2.0".into()),
        health: Some("ok".into()),
        age_s: Some(1),
        machine: word.map(|name| ServiceMachine {
            name: name.into(),
            addresses: addresses.iter().map(|a| (*a).to_owned()).collect(),
        }),
        contract: word.map(|_| 2),
        state: word.map(|_| "on".into()),
        ..Service::default()
    }
}

/// The Ableton PC's service on its control side (10.77.9.30), saying
/// `word` (or nothing) and both of the PC's addresses.
fn abl(word: Option<&str>) -> Service {
    service("10.77.9.30:9250", word, &["10.77.9.30", "10.77.7.30"])
}

/// SNV's whole rig with its machines: the devices `d`, SNV's services and
/// `more`, the operator's `joins` and the places as the store keeps them,
/// in the page's order: the places are on the graph before the machines
/// are made (`with_machines` reads them: who keeps a name's place).
fn rig(
    d: &dcontroller_api::Devices,
    more: &[Service],
    joins: &[MachineJoin],
    places: &[(&str, &str)],
) -> Graph {
    let mut services = snv_services();
    services.extend_from_slice(more);
    let mut g = build(d, None, Span::H1);
    with_video(&mut g, &snv_video(), Span::H1);
    crate::services::with_services(&mut g, &services, d);
    g.places = places
        .iter()
        .map(|(n, p)| ((*n).to_owned(), (*p).to_owned()))
        .collect();
    with_machines(&g, d, Some(&snv_video()), &services, joins)
}

/// The place machine `name` stands in as the panel says it (`place_of`).
fn standing<'a>(g: &'a Graph, name: &str) -> Option<&'a str> {
    let i = machine_node_of(g, name).unwrap_or_else(|| panic!("no machine {name}"));
    place_of(g, i)
}

/// The place machine `name`'s head is drawn in, in `layer`'s drawing as the
/// page makes it: the Audio view through the devices' show settings
/// (`show::apply`, which keeps a machine's place under its own name in the
/// drawn graph; one setting here, so it runs).
fn drawn_in(g: &Graph, layer: Layer, name: &str) -> String {
    let mut v = only(g, layer);
    if layer == Layer::Audio {
        let always = DeviceShow {
            device: "foh-abl-yamaha-accelerator".into(),
            show: MapShow::Always,
        };
        v = show::apply(&v, &[always], Reveal::default()).graph;
    }
    let s = svg(&v, &layout(&v), None);
    let at = s
        .find(&format!(r#"data-machine="{name}""#))
        .unwrap_or_else(|| panic!("{name} not drawn in {layer:?}"));
    let tag = &s[at..at + s[at..].find('>').unwrap()];
    let place = tag.split(r#"data-place=""#).nth(1).unwrap();
    place[..place.find('"').unwrap()].to_owned()
}

/// The names of machine `name`'s rows.
fn rows(g: &Graph, name: &str) -> Vec<String> {
    let i = machine_node_of(g, name).unwrap();
    rows_of(g, i)
        .into_iter()
        .map(|r| g.nodes[r].name.clone())
        .collect()
}

#[test]
fn a_placed_machine_its_services_name_anew_keeps_its_place_until_the_new_name_has_one() {
    let d = snv_devices();
    // The operator named the Ableton PC `foh-snv` (every row joined, as
    // "Set name…" stores it) and put it in FOH.
    let joins: Vec<MachineJoin> = ABL.iter().map(|p| join(p, "foh-snv")).collect();
    let places = [("strih-snv", "Regie"), ("foh-snv", "FOH")];
    let before = rig(&d, &[abl(None)], &joins, &places);
    assert_eq!(rows(&before, "foh-snv"), ABL);
    assert_eq!(standing(&before, "foh-snv"), Some("FOH"));
    assert_eq!(drawn_in(&before, Layer::Audio, "foh-snv"), "FOH");

    // Its service then speaks contract v2 and says `fohabl`: the machine
    // goes by that word, its service a row of it.
    let g = rig(&d, &[abl(Some("fohabl"))], &joins, &places);
    assert!(machine_node_of(&g, "foh-snv").is_none());
    assert_eq!(
        rows(&g, "fohabl"),
        [ABL[0], ABL[1], ABL[2], "10.77.9.30:9250"]
    );
    // It stands where the operator put it, in every view it is drawn in,
    // and the panel says so.
    assert_eq!(standing(&g, "fohabl"), Some("FOH"));
    assert_eq!(drawn_in(&g, Layer::Audio, "fohabl"), "FOH");
    assert_eq!(drawn_in(&g, Layer::Video, "fohabl"), "FOH");
    // A box dropped before it lands before it: its place is kept under
    // `foh-snv`. Its place taken away takes that one too, or it would stay.
    assert_eq!(placed_as(&g, "fohabl"), "foh-snv");
    assert_eq!(placed_under(&g, "fohabl"), ["foh-snv"]);

    // One of its parts joined to the services' word itself (its panel
    // offers only that name): the operator's name stays the one it went by.
    let mut word_first = joins.clone();
    word_first[0] = join(ABL[0], "fohabl");
    let g = rig(&d, &[abl(Some("fohabl"))], &word_first, &places);
    assert_eq!(standing(&g, "fohabl"), Some("FOH"));

    // Once its new name has a place of its own, that one wins.
    let mut own = places.to_vec();
    own.push(("fohabl", "Stage"));
    let g = rig(&d, &[abl(Some("fohabl"))], &joins, &own);
    assert_eq!(standing(&g, "fohabl"), Some("Stage"));
    assert_eq!(drawn_in(&g, Layer::Audio, "fohabl"), "Stage");
    assert_eq!(placed_as(&g, "fohabl"), "fohabl");
    assert_eq!(placed_under(&g, "fohabl"), ["fohabl", "foh-snv"]);
}

#[test]
fn a_machine_placed_by_its_address_keeps_that_place_when_its_services_name_it() {
    let d = snv_devices();
    // Not named yet: the Ableton PC goes by its Dante address, and the
    // operator put it in FOH under that name.
    let places = [("10.77.7.30", "FOH")];
    let before = rig(&d, &[abl(None)], &[], &places);
    assert_eq!(standing(&before, "10.77.7.30"), Some("FOH"));
    // Four of its services speak v2 (more of them at its control address
    // than Dante devices at its Dante one): the address it went by is still
    // the one the Map showed, the Dante side's.
    let words: Vec<Service> = (9250..9254)
        .map(|port| {
            service(
                &format!("10.77.9.30:{port}"),
                Some("fohabl"),
                &["10.77.9.30", "10.77.7.30"],
            )
        })
        .collect();
    let g = rig(&d, &words, &[], &places);
    assert_eq!(rows(&g, "fohabl").len(), 7);
    assert_eq!(standing(&g, "fohabl"), Some("FOH"));
    assert_eq!(drawn_in(&g, Layer::Audio, "fohabl"), "FOH");
    assert_eq!(drawn_in(&g, Layer::Video, "fohabl"), "FOH");
    assert_eq!(placed_as(&g, "fohabl"), "10.77.7.30");
    // A part of it then joined to the services' word (its panel offers
    // only that name; nothing moves a place): it still stands in FOH.
    let g = rig(
        &d,
        &[abl(Some("fohabl"))],
        &[join(ABL[0], "fohabl")],
        &places,
    );
    assert_eq!(standing(&g, "fohabl"), Some("FOH"));
    assert_eq!(drawn_in(&g, Layer::Audio, "fohabl"), "FOH");
}

#[test]
fn a_name_another_box_goes_by_keeps_its_place_for_that_box() {
    // A Dante device that carries the name `foh-snv` itself: while the PC's
    // parts are joined to that name it is one machine with them; once the
    // PC's service says `fohabl`, the device stands alone under its own
    // name, and the place kept under that name is its own, not the PC's.
    let mut d = snv_devices();
    d.devices.push(at("foh-snv", "10.77.7.40", 2, &[]));
    let joins: Vec<MachineJoin> = ABL.iter().map(|p| join(p, "foh-snv")).collect();
    let places = [("foh-snv", "FOH")];
    let before = rig(&d, &[abl(None)], &joins, &places);
    assert_eq!(standing(&before, "foh-snv"), Some("FOH"));
    let g = rig(&d, &[abl(Some("fohabl"))], &joins, &places);
    let lone = g.nodes.iter().position(|n| n.name == "foh-snv").unwrap();
    assert!(machine_node_of(&g, "foh-snv").is_none());
    assert_eq!(place_of(&g, lone), Some("FOH"));
    assert_eq!(standing(&g, "fohabl"), None);
    assert_eq!(placed_as(&g, "fohabl"), "fohabl");
    assert_eq!(placed_under(&g, "fohabl"), ["fohabl"]);
}

#[test]
fn a_name_two_machines_went_by_keeps_its_place_for_the_first() {
    // The Ableton PC and the Yamaha card's PC were both joined to `foh-snv`
    // (one machine) and placed in FOH; then each one's service says its own
    // machine. The place stays with the first (the Ableton PC, by its first
    // part), the same in every view and in the panel; the other stands in
    // none, and taking its place away leaves the first's alone.
    let d = snv_devices();
    let mut joins: Vec<MachineJoin> = ABL.iter().map(|p| join(p, "foh-snv")).collect();
    joins.push(join("foh-abl-yamaha-accelerator", "foh-snv"));
    let places = [("foh-snv", "FOH")];
    let yam = |word: Option<&str>| service("10.77.9.10:9250", word, &["10.77.9.10", "10.77.7.10"]);
    let before = rig(&d, &[abl(None), yam(None)], &joins, &places);
    assert_eq!(rows(&before, "foh-snv").len(), 4);
    let g = rig(
        &d,
        &[abl(Some("fohabl")), yam(Some("fohyam"))],
        &joins,
        &places,
    );
    assert_eq!(standing(&g, "fohabl"), Some("FOH"));
    assert_eq!(standing(&g, "fohyam"), None);
    for layer in [Layer::Audio, Layer::Video] {
        assert_eq!(drawn_in(&g, layer, "fohabl"), "FOH", "{layer:?}");
        assert_eq!(drawn_in(&g, layer, "fohyam"), "", "{layer:?}");
    }
    assert_eq!(placed_under(&g, "fohabl"), ["foh-snv"]);
    assert_eq!(placed_under(&g, "fohyam"), ["fohyam"]);

    // The Ableton PC's rows joined to its word one by one: the last one's
    // join gives the name up, so it asks for the row alone with that name
    // (the card stays its own machine's, its join untouched: the server
    // moves no part on the Map the request does not name), and the place
    // goes with the Ableton PC that stood there.
    use crate::machine::join_asked;
    use dcontroller_api::Places;
    let words = [abl(Some("fohabl")), yam(Some("fohyam"))];
    let mut last = joins.clone();
    last[0] = join(ABL[0], "fohabl");
    last[1] = join(ABL[1], "fohabl");
    let g = rig(&d, &words, &last, &places);
    let store = Places {
        machines: last.clone(),
        ..Places::default()
    };
    let asked = join_asked(&g, Some(&store), ABL[2], "fohabl").unwrap();
    assert_eq!(
        (asked.parts, asked.was.as_deref()),
        (vec![ABL[2].to_owned()], Some("foh-snv"))
    );
    // As the server stores it: the place moved to `fohabl`.
    last[2] = join(ABL[2], "fohabl");
    let g = rig(&d, &words, &last, &[("fohabl", "FOH")]);
    assert_eq!(standing(&g, "fohabl"), Some("FOH"));
    assert_eq!(standing(&g, "fohyam"), None);
}

#[test]
fn the_last_join_to_the_name_a_machine_stands_by_takes_its_place_along() {
    use crate::machine::{join_asked, out_request};
    use dcontroller_api::{MachineSet, Places};
    // The placed `foh-snv` machine its service names `fohabl`: each row's
    // panel offers only `fohabl` and "Take out…". While another row still
    // carries `foh-snv`, a row's change asks nothing more; the last one's
    // gives that name up, so its request carries it (`was`) and the server
    // moves the place along: to the word on a join, to the part on a
    // take-out (logged, as every place that follows a name).
    let d = snv_devices();
    let words = [abl(Some("fohabl"))];
    let joins: Vec<MachineJoin> = ABL.iter().map(|p| join(p, "foh-snv")).collect();
    let places = [("foh-snv", "FOH")];
    let store = |joins: &[MachineJoin]| Places {
        machines: joins.to_vec(),
        ..Places::default()
    };
    let ask = |part: &str, machine: &str, was: Option<&str>| MachineSet {
        parts: vec![part.to_owned()],
        machine: machine.to_owned(),
        was: was.map(str::to_owned),
    };
    let g = rig(&d, &words, &joins, &places);
    assert_eq!(
        join_asked(&g, Some(&store(&joins)), ABL[0], "fohabl"),
        Ok(ask(ABL[0], "fohabl", None))
    );
    assert_eq!(
        out_request(&g, Some(&store(&joins)), ABL[0]),
        ask(ABL[0], "", None)
    );
    // Two rows on the word, the last one still on `foh-snv`.
    let mut two = joins.clone();
    two[0] = join(ABL[0], "fohabl");
    two[1] = join(ABL[1], "fohabl");
    let g = rig(&d, &words, &two, &places);
    assert_eq!(standing(&g, "fohabl"), Some("FOH"));
    assert_eq!(
        join_asked(&g, Some(&store(&two)), ABL[2], "fohabl"),
        Ok(ask(ABL[2], "fohabl", Some("foh-snv")))
    );
    assert_eq!(
        out_request(&g, Some(&store(&two)), ABL[2]),
        ask(ABL[2], "", Some("foh-snv"))
    );
    // As the server stores either: the machine still stands in FOH.
    let all_word: Vec<MachineJoin> = ABL.iter().map(|p| join(p, "fohabl")).collect();
    let g = rig(&d, &words, &all_word, &[("fohabl", "FOH")]);
    assert_eq!(standing(&g, "fohabl"), Some("FOH"));
    let g = rig(&d, &words, &two[..2], &[(ABL[2], "FOH")]);
    assert_eq!(standing(&g, "fohabl"), Some("FOH"));

    // A machine with a place of its own stands by none other: nothing more.
    let own = [("foh-snv", "FOH"), ("fohabl", "Regie")];
    let g = rig(&d, &words, &two, &own);
    assert_eq!(standing(&g, "fohabl"), Some("Regie"));
    assert_eq!(
        join_asked(&g, Some(&store(&two)), ABL[2], "fohabl"),
        Ok(ask(ABL[2], "fohabl", None))
    );
    assert_eq!(
        out_request(&g, Some(&store(&two)), ABL[2]),
        ask(ABL[2], "", None)
    );

    // Another box on the Map still joined to `foh-snv`, outside the machine:
    // strih-snv's OBS Dante side, held in strih-snv by its address. It does
    // not keep the machine's place, so the last row's join or take-out
    // still gives the name up and asks for the row alone: the server moves
    // no part on the Map the request does not name (the OBS side keeps its
    // join), and the machine stands where it stood, as the server stores
    // either.
    for (other, also) in [(
        "strih-snv-obs",
        Some(join("strih-snv-intercom", "strih-snv")),
    )] {
        let mut with = two.clone();
        with.push(join(other, "foh-snv"));
        with.extend(also);
        let g = rig(&d, &words, &with, &places);
        assert_eq!(standing(&g, "fohabl"), Some("FOH"), "{other}");
        assert_eq!(
            join_asked(&g, Some(&store(&with)), ABL[2], "fohabl"),
            Ok(ask(ABL[2], "fohabl", Some("foh-snv"))),
            "{other}"
        );
        assert_eq!(
            out_request(&g, Some(&store(&with)), ABL[2]),
            ask(ABL[2], "", Some("foh-snv")),
            "{other}"
        );
        let mut joined = with.clone();
        joined[2] = join(ABL[2], "fohabl");
        let g = rig(&d, &words, &joined, &[("fohabl", "FOH")]);
        assert_eq!(standing(&g, "fohabl"), Some("FOH"), "{other}");
        let out: Vec<MachineJoin> = with.iter().filter(|j| j.part != ABL[2]).cloned().collect();
        let g = rig(&d, &words, &out, &[(ABL[2], "FOH")]);
        assert_eq!(standing(&g, "fohabl"), Some("FOH"), "{other}");
    }

    // The Yamaha card left alone joined to `foh-snv` (it is at no address
    // the service names) is the machine of that name, of one row (#260,
    // every PC reads as a PC), as two boxes joined to it would be: a
    // machine called `foh-snv` keeps that name's place (`goes_by`). The
    // PC of the word stands by none, and its rows' changes give nothing up.
    let card = "foh-abl-yamaha-accelerator";
    let mut with = two.clone();
    with.push(join(card, "foh-snv"));
    let g = rig(&d, &words, &with, &places);
    assert_eq!(rows(&g, "foh-snv"), [card]);
    assert_eq!(standing(&g, "foh-snv"), Some("FOH"));
    assert_eq!(standing(&g, "fohabl"), None);
    assert_eq!(
        join_asked(&g, Some(&store(&with)), ABL[2], "fohabl"),
        Ok(ask(ABL[2], "fohabl", None))
    );
    assert_eq!(
        out_request(&g, Some(&store(&with)), ABL[2]),
        ask(ABL[2], "", None)
    );
    // The card joined to the word too: it is a row of `fohabl`, no machine
    // goes by `foh-snv` any more, and the PC stands by that name's place
    // again (the operator's name stored on its last row).
    let mut home = with.clone();
    home[3] = join(card, "fohabl");
    let g = rig(&d, &words, &home, &places);
    assert!(rows(&g, "fohabl").iter().any(|r| r == card));
    assert_eq!(standing(&g, "fohabl"), Some("FOH"));

    // A box in the machine only by its join to the word (the Yamaha card
    // joined to `fohabl`) that leaves it, taken out or joined elsewhere:
    // the rows it leaves still go by the name the machine stands by, so
    // nothing is given up (all the rows are read, never the one leaving).
    // So too for a machine placed by its address.
    let card = "foh-abl-yamaha-accelerator";
    for (joins, places) in [
        (two.clone(), places.to_vec()),
        (Vec::new(), vec![("10.77.7.30", "FOH")]),
    ] {
        let mut with = joins.clone();
        with.push(join(card, "fohabl"));
        let g = rig(&d, &words, &with, &places);
        assert!(rows(&g, "fohabl").iter().any(|r| r == card));
        assert_eq!(standing(&g, "fohabl"), Some("FOH"));
        assert_eq!(
            out_request(&g, Some(&store(&with)), card),
            ask(card, "", None)
        );
        assert_eq!(
            join_asked(&g, Some(&store(&with)), card, "regie"),
            Ok(ask(card, "regie", None))
        );
        // As the server stores the take-out: the machine stays in FOH.
        let g = rig(&d, &words, &joins, &places);
        assert_eq!(standing(&g, "fohabl"), Some("FOH"));
    }

    // The service lists only its control address, so the Dante side takes
    // no word and is in `fohabl` by one device's join to it; the other two
    // devices, tied to it by their Dante address, still carry `foh-snv`.
    // That device taken out or joined elsewhere leaves with them: they are
    // a machine called `foh-snv` again, whose place it is. Nothing is given
    // up (a name is given up only by a part that stays in the machine of
    // the services' word).
    let control = [service("10.77.9.30:9250", Some("fohabl"), &["10.77.9.30"])];
    let mut split = joins.clone();
    split[0] = join(ABL[0], "fohabl");
    let g = rig(&d, &control, &split, &places);
    assert_eq!(rows(&g, "fohabl").len(), 4);
    assert_eq!(standing(&g, "fohabl"), Some("FOH"));
    assert_eq!(
        out_request(&g, Some(&store(&split)), ABL[0]),
        ask(ABL[0], "", None)
    );
    assert_eq!(
        join_asked(&g, Some(&store(&split)), ABL[0], "regie").map(|r| r.was),
        Ok(None)
    );
    // As the server stores the take-out: `foh-snv` stands in FOH.
    let g = rig(&d, &control, &split[1..], &places);
    assert_eq!(standing(&g, "foh-snv"), Some("FOH"));

    // After the last row's change a box still goes by `foh-snv` as its own
    // name, so the place is its: nothing is given up. Either the boxes left
    // joined to it (the Yamaha card and a spare device, with the device of
    // that name: a machine of that name), or a device that carries the name
    // itself, standing alone.
    let mut more = snv_devices();
    more.devices.push(at("foh-spare", "10.77.7.41", 2, &[]));
    more.devices.push(at("foh-snv", "10.77.7.40", 2, &[]));
    let card = "foh-abl-yamaha-accelerator";
    let mut last = joins.clone();
    last[0] = join(ABL[0], "fohabl");
    last[1] = join(ABL[1], "fohabl");
    let mut pair = last.clone();
    pair.push(join(card, "foh-snv"));
    pair.push(join("foh-spare", "foh-snv"));
    for (with, keeper) in [(pair, "machine"), (last, "device")] {
        let g = rig(&more, &control, &with, &places);
        assert_eq!(standing(&g, "fohabl"), Some("FOH"), "{keeper}");
        assert_eq!(
            join_asked(&g, Some(&store(&with)), ABL[2], "fohabl").map(|r| r.was),
            Ok(None),
            "{keeper}"
        );
        assert_eq!(
            out_request(&g, Some(&store(&with)), ABL[2]).was,
            None,
            "{keeper}"
        );
        // As the server stores the join: that box stands in FOH.
        let mut joined = with.clone();
        joined[2] = join(ABL[2], "fohabl");
        let g = rig(&more, &control, &joined, &places);
        let owner = g.nodes.iter().position(|n| n.name == "foh-snv").unwrap();
        assert_eq!(place_of(&g, owner), Some("FOH"), "{keeper}");
    }

    // The device `foh-snv` with a second device at its Dante address (a PC
    // with dlisten and dsend): after the change the two are a machine by
    // that address, which stands in the place by its row `foh-snv`, so it
    // is still read there: nothing is given up either.
    let mut pc = snv_devices();
    pc.devices.push(at("foh-snv", "10.77.7.40", 2, &[]));
    pc.devices.push(at("foh-snv-dsend", "10.77.7.40", 2, &[]));
    let mut last = joins.clone();
    last[0] = join(ABL[0], "fohabl");
    last[1] = join(ABL[1], "fohabl");
    let g = rig(&pc, &control, &last, &places);
    assert_eq!(standing(&g, "fohabl"), Some("FOH"));
    assert_eq!(
        join_asked(&g, Some(&store(&last)), ABL[2], "fohabl").map(|r| r.was),
        Ok(None)
    );
    assert_eq!(out_request(&g, Some(&store(&last)), ABL[2]).was, None);
    let mut joined = last.clone();
    joined[2] = join(ABL[2], "fohabl");
    let g = rig(&pc, &control, &joined, &places);
    assert_eq!(standing(&g, "10.77.7.40"), Some("FOH"));

    // A device called `foh-snv` that stays a row of the machine (at the
    // PC's own Dante address) reads no place of its own: the last row's
    // join gives the name up, and the machine keeps the place either way.
    let mut row = snv_devices();
    row.devices.push(at("foh-snv", "10.77.7.30", 2, &[]));
    let g = rig(&row, &control, &last, &places);
    assert!(rows(&g, "fohabl").iter().any(|r| r == "foh-snv"));
    assert_eq!(
        join_asked(&g, Some(&store(&last)), ABL[2], "fohabl").map(|r| r.was),
        Ok(Some("foh-snv".to_owned()))
    );
}

#[test]
fn a_services_leg_named_like_the_name_it_went_by_takes_no_place() {
    // A service elsewhere has a leg to `foh-snv` (an intercom client by an
    // old host name): a small box of the leg's own, under its service,
    // which reads no place of its own. It does not carry the name: the
    // placed machine its services now name `fohabl` keeps FOH.
    let d = snv_devices();
    let joins: Vec<MachineJoin> = ABL.iter().map(|p| join(p, "foh-snv")).collect();
    let mut hub = service("10.77.9.99:8790", None, &[]);
    hub.host = "10.77.9.99".into();
    hub.status = serde_json::json!({
        "app": "intercom-hub",
        "health": "ok",
        "links": [{"id": "old", "to": "foh-snv", "kind": "vban", "direction": "both"}],
    });
    let g = rig(
        &d,
        &[abl(Some("fohabl")), hub],
        &joins,
        &[("foh-snv", "FOH")],
    );
    assert!(
        g.nodes
            .iter()
            .any(|n| n.kind == super::super::NodeKind::Leg && n.name == "foh-snv")
    );
    assert_eq!(standing(&g, "fohabl"), Some("FOH"));
}

#[test]
fn a_part_named_so_in_a_machine_that_reads_another_place_keeps_no_name() {
    // A PC at 10.77.7.40 with two Dante devices, `dsend-foh` (placed in
    // Stage, its first row) and `foh-snv`: their machine stands in Stage,
    // so the place under `foh-snv` is read by nobody there. It stays the
    // Ableton PC's, whose services now say `fohabl`, in the drawing and in
    // what a row's change gives up. (A box keeps a name's place only when
    // it reads it, as `placed_at` reads: its own name, the name it went by,
    // then its first row that has one.)
    use crate::machine::{join_asked, out_request};
    use dcontroller_api::Places;
    let mut d = snv_devices();
    d.devices.push(at("dsend-foh", "10.77.7.40", 2, &[]));
    d.devices.push(at("foh-snv", "10.77.7.40", 2, &[]));
    let places = [("foh-snv", "FOH"), ("dsend-foh", "Stage")];
    // Read side: the PC at .40 is a machine of its own (joined to `pc40`).
    let mut joins: Vec<MachineJoin> = ABL.iter().map(|p| join(p, "foh-snv")).collect();
    joins.push(join("foh-snv", "pc40"));
    let g = rig(&d, &[abl(Some("fohabl"))], &joins, &places);
    assert_eq!(standing(&g, "pc40"), Some("Stage"));
    assert_eq!(standing(&g, "fohabl"), Some("FOH"));
    // With no place of its own on `dsend-foh`, the PC at .40 reads FOH
    // through its row `foh-snv`: the place is its, the Ableton PC none.
    let g = rig(&d, &[abl(Some("fohabl"))], &joins, &places[..1]);
    assert_eq!(standing(&g, "pc40"), Some("FOH"));
    assert_eq!(standing(&g, "fohabl"), None);
    // Give-up side: the service lists only its control address; the device
    // `foh-snv` is in the machine by the last row's join to its name. That
    // row's join to the word leaves the PC at .40 in Stage: the name is
    // given up, so the place goes along with `fohabl`.
    let control = [service("10.77.9.30:9250", Some("fohabl"), &["10.77.9.30"])];
    let mut last: Vec<MachineJoin> = ABL.iter().map(|p| join(p, "fohabl")).collect();
    last[2] = join(ABL[2], "foh-snv");
    let g = rig(&d, &control, &last, &places);
    assert_eq!(standing(&g, "fohabl"), Some("FOH"));
    let store = Places {
        machines: last.clone(),
        ..Places::default()
    };
    assert_eq!(
        join_asked(&g, Some(&store), ABL[2], "fohabl").map(|r| r.was),
        Ok(Some("foh-snv".to_owned()))
    );
    assert_eq!(
        out_request(&g, Some(&store), ABL[2]).was.as_deref(),
        Some("foh-snv")
    );
}
