//! A machine's place when its services name it anew (#260, contract v2):
//! the operator named and placed a machine; later its services say another
//! name (`machine.name`). The machine keeps the place stored under the name
//! it went by until its new name has a place of its own, read off the store
//! as it is: nothing is moved or deleted there by reading. On SNV's shape.

use dcontroller_api::MachineJoin;
use dcontroller_api::service::{Service, ServiceMachine};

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

/// A service on the Ableton PC's control side (10.77.9.30); with `word`,
/// it speaks contract v2 and says its machine and both of its addresses.
fn abl_service(word: Option<&str>) -> Service {
    Service {
        id: "10.77.9.30:9250".into(),
        host: "10.77.9.30".into(),
        app: Some("dlisten".into()),
        version: Some("2.0".into()),
        health: Some("ok".into()),
        age_s: Some(1),
        machine: word.map(|name| ServiceMachine {
            name: name.into(),
            addresses: vec!["10.77.9.30".into(), "10.77.7.30".into()],
        }),
        contract: word.map(|_| 2),
        state: word.map(|_| "on".into()),
        ..Service::default()
    }
}

/// SNV's whole rig with its machines: the devices `d`, the Ableton PC's
/// service saying `word` (or nothing), the operator's `joins` and the
/// places as the store keeps them.
fn rig(
    d: &dcontroller_api::Devices,
    word: Option<&str>,
    joins: &[MachineJoin],
    places: &[(&str, &str)],
) -> Graph {
    let mut services = snv_services();
    services.push(abl_service(word));
    let mut g = build(d, None, Span::H1);
    with_video(&mut g, &snv_video(), Span::H1);
    crate::services::with_services(&mut g, &services, d);
    let mut g = with_machines(&g, d, Some(&snv_video()), &services, joins);
    g.places = places
        .iter()
        .map(|(n, p)| ((*n).to_owned(), (*p).to_owned()))
        .collect();
    g
}

/// The place machine `name` stands in as the panel says it (`place_of`).
fn standing<'a>(g: &'a Graph, name: &str) -> Option<&'a str> {
    let i = machine_node_of(g, name).unwrap_or_else(|| panic!("no machine {name}"));
    place_of(g, i)
}

/// The place machine `name`'s head is drawn in, in `layer`'s drawing.
fn drawn_in(g: &Graph, layer: Layer, name: &str) -> String {
    let v = only(g, layer);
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
    let before = rig(&d, None, &joins, &places);
    assert_eq!(rows(&before, "foh-snv"), ABL);
    assert_eq!(standing(&before, "foh-snv"), Some("FOH"));
    assert_eq!(drawn_in(&before, Layer::Audio, "foh-snv"), "FOH");

    // Its service then speaks contract v2 and says `fohabl`: the machine
    // goes by that word, its service a row of it.
    let g = rig(&d, Some("fohabl"), &joins, &places);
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
    // Read, never written: the store keeps the place under `foh-snv`.
    assert_eq!(g.places, rig(&d, None, &joins, &places).places);
    // A box dropped before it lands before it: its place is kept under
    // `foh-snv`. Its place taken away takes that one too, or it would stay.
    assert_eq!(placed_as(&g, "fohabl"), "foh-snv");
    assert_eq!(placed_under(&g, "fohabl"), ["foh-snv"]);

    // Once its new name has a place of its own, that one wins.
    let mut own = places.to_vec();
    own.push(("fohabl", "Stage"));
    let g = rig(&d, Some("fohabl"), &joins, &own);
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
    let before = rig(&d, None, &[], &places);
    assert_eq!(standing(&before, "10.77.7.30"), Some("FOH"));
    let g = rig(&d, Some("fohabl"), &[], &places);
    assert_eq!(standing(&g, "fohabl"), Some("FOH"));
    assert_eq!(drawn_in(&g, Layer::Audio, "fohabl"), "FOH");
    assert_eq!(placed_as(&g, "fohabl"), "10.77.7.30");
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
    let before = rig(&d, None, &joins, &places);
    assert_eq!(standing(&before, "foh-snv"), Some("FOH"));
    let g = rig(&d, Some("fohabl"), &joins, &places);
    let lone = g.nodes.iter().position(|n| n.name == "foh-snv").unwrap();
    assert!(machine_node_of(&g, "foh-snv").is_none());
    assert_eq!(place_of(&g, lone), Some("FOH"));
    assert_eq!(standing(&g, "fohabl"), None);
    assert_eq!(placed_as(&g, "fohabl"), "fohabl");
    assert_eq!(placed_under(&g, "fohabl"), ["fohabl"]);
}
