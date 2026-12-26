//! The Map setting's store, its moves and its log entry (#255).

use dcontroller_api::{self as api, MapShow};

use super::{entry, validate};
use crate::history::Store;

fn ask(device: &str, show: MapShow) -> api::DeviceShow {
    api::DeviceShow {
        device: device.into(),
        show,
    }
}

#[test]
fn a_device_is_drawn_always_until_set_and_always_takes_its_row_away() {
    let st = Store::memory().unwrap();
    assert!(st.shows().unwrap().is_empty());
    assert!(st.places().unwrap().shows.is_empty());

    assert_eq!(
        st.set_show("dsg", MapShow::WhenOn, 100, "owner").unwrap(),
        MapShow::Always
    );
    assert_eq!(
        st.set_show("repraciky-zbor", MapShow::OnProblem, 110, "owner")
            .unwrap(),
        MapShow::Always
    );
    // Case aside, as Dante compares names: the same device, its newest
    // spelling kept.
    assert_eq!(
        st.set_show("DSG", MapShow::OnProblem, 120, "owner")
            .unwrap(),
        MapShow::WhenOn
    );
    let p = st.places().unwrap();
    assert_eq!(
        p.shows,
        [
            ask("DSG", MapShow::OnProblem),
            ask("repraciky-zbor", MapShow::OnProblem)
        ]
    );
    assert_eq!(p.show_of("dsg"), MapShow::OnProblem);
    assert_eq!(p.show_of("stage-rack-tascam"), MapShow::Always);

    // Back to always: no row, as before it was set.
    assert_eq!(
        st.set_show("dsg", MapShow::Always, 130, "owner").unwrap(),
        MapShow::OnProblem
    );
    assert_eq!(
        st.shows().unwrap(),
        [ask("repraciky-zbor", MapShow::OnProblem)]
    );
    assert_eq!(
        st.set_show("dsg", MapShow::Always, 140, "owner").unwrap(),
        MapShow::Always
    );
}

#[test]
fn a_stored_setting_this_build_does_not_know_is_drawn_always() {
    let st = Store::memory().unwrap();
    st.conn()
        .execute(
            "INSERT INTO map_show (device, show, at, user) VALUES ('dsg', 'sometimes', 1, 'x')",
            [],
        )
        .unwrap();
    st.set_show("tascam", MapShow::WhenOn, 2, "owner").unwrap();
    assert_eq!(st.shows().unwrap(), [ask("tascam", MapShow::WhenOn)]);
    // Set again, the unknown word is replaced.
    assert_eq!(
        st.set_show("dsg", MapShow::WhenOn, 3, "owner").unwrap(),
        MapShow::Always
    );
    assert_eq!(st.shows().unwrap().len(), 2);
}

#[test]
fn a_rename_moves_the_setting_and_a_forget_drops_it() {
    let st = Store::memory().unwrap();
    st.set_show("mics", MapShow::WhenOn, 1, "owner").unwrap();
    // A setting left under the new name by a device gone long ago gives way.
    st.set_show("wireless-mics", MapShow::OnProblem, 1, "owner")
        .unwrap();
    let m = st.carry_name("mics", "wireless-mics").unwrap();
    assert_eq!(m.show, Some(MapShow::WhenOn));
    assert!(
        m.text().ends_with("; Map setting only when on"),
        "{}",
        m.text()
    );
    assert_eq!(st.shows().unwrap(), [ask("wireless-mics", MapShow::WhenOn)]);

    // Seen under a new name (#217): the setting follows at once.
    let m = st.follow_name("wireless-mics", "mics-2").unwrap();
    assert_eq!(m.show, Some(MapShow::WhenOn));
    assert_eq!(st.shows().unwrap(), [ask("mics-2", MapShow::WhenOn)]);
    // A case-only rename keeps it, in the new spelling.
    st.follow_name("mics-2", "Mics-2").unwrap();
    assert_eq!(st.shows().unwrap(), [ask("Mics-2", MapShow::WhenOn)]);
    // Nothing set: nothing moved, said so.
    let m = st.carry_name("tascam", "stage-rack-tascam").unwrap();
    assert_eq!(m.show, None);
    assert!(m.text().ends_with("; Map setting none"), "{}", m.text());

    // A forgotten device that comes back is drawn always.
    st.forget("mics-2").unwrap();
    assert!(st.shows().unwrap().is_empty());
}

#[test]
fn a_setting_names_a_device_and_its_change_is_logged_with_both_words() {
    assert!(validate(&ask("dsg", MapShow::WhenOn)).is_ok());
    // Up to 64 characters, as a place's device.
    assert!(validate(&ask(&"x".repeat(64), MapShow::WhenOn)).is_ok());
    for bad in ["", "a\nb", &"x".repeat(65)] {
        assert_eq!(
            validate(&ask(bad, MapShow::WhenOn)),
            Err("not a device name".to_owned()),
            "{bad:?}"
        );
    }

    let req = ask("dsg", MapShow::WhenOn);
    let e = entry("owner@x".into(), 1_800_000_000, &req, &Ok(MapShow::Always));
    assert_eq!((e.kind.as_str(), e.what.as_str()), ("place", "show"));
    assert_eq!(e.rx_device, "dsg");
    assert_eq!(e.user, "owner@x");
    assert_eq!(e.at, 1_800_000_000);
    assert_eq!(e.name_before.as_deref(), Some("always"));
    assert_eq!(e.name_asked.as_deref(), Some("only when on"));
    assert_eq!(e.name_after.as_deref(), Some("only when on"));
    assert!(e.ok);
    assert_eq!(e.message, "on the Map: only when on");

    assert_eq!(e.rx_label, "");

    // A PC's (#385): by its own name, marked as one.
    let pc = ask(&api::machine_key("dev2"), MapShow::OnProblem);
    let e = entry("o".into(), 1, &pc, &Ok(MapShow::Always));
    assert_eq!(
        (e.rx_device.as_str(), e.rx_label.as_str()),
        ("dev2", "machine")
    );

    let same = entry("o".into(), 1, &req, &Ok(MapShow::WhenOn));
    assert_eq!(same.message, "unchanged");

    let failed = entry("o".into(), 1, &req, &Err("disk full".into()));
    assert!(!failed.ok);
    assert_eq!(failed.name_before, None);
    assert_eq!(failed.name_after, None);
    assert_eq!(failed.message, "not stored: disk full");
}
