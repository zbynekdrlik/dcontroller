//! The event plan's store and its log entries (#386).

use mcontrol_api::{self as api, EventSet, EventSlot, EventTimes};

use super::entry;
use crate::history::Store;

fn times(from: &str, to: &str) -> EventTimes {
    EventTimes {
        from: from.into(),
        to: to.into(),
        name: "Service".into(),
    }
}

fn ask(slot: &str, events: Option<&[EventTimes]>) -> EventSet {
    EventSet {
        slot: slot.into(),
        events: events.map(<[EventTimes]>::to_vec),
    }
}

/// 26.12.2026 22:27 CET.
const NOW: i64 = 1_798_320_420;

#[test]
fn a_slot_is_set_replaced_and_taken_out_and_the_plan_survives_a_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    let eight = [times("08:00", "13:00")];
    {
        let st = Store::open(&path).unwrap();
        assert!(st.event_plan().unwrap().is_empty());
        let set = |slot: &str, events: Option<&[EventTimes]>| {
            st.set_events(&ask(slot, events), NOW, "owner").unwrap()
        };
        assert_eq!(set("sunday", Some(&eight)), None);
        assert_eq!(set("2027-01-03", Some(&[])), None);
        let ten = [times("10:00", "13:00")];
        assert_eq!(set("sunday", Some(&ten)), Some(eight.to_vec()));
        assert_eq!(set("sunday", Some(&eight)), Some(ten.to_vec()));
        assert_eq!(set("2026-12-31", Some(&ten)), None);
        assert_eq!(set("2026-12-31", None), Some(ten.to_vec()));
    }
    let st = Store::open(&path).unwrap();
    let slot = |slot: &str, events: &[EventTimes]| EventSlot {
        slot: slot.into(),
        events: events.to_vec(),
    };
    assert_eq!(
        st.event_plan().unwrap(),
        [slot("2027-01-03", &[]), slot("sunday", &eight)]
    );
    // A date long over goes with a later change, one of last week stays.
    let later = NOW + 40 * 86_400;
    st.set_events(&ask("2027-02-01", Some(&eight)), NOW, "owner")
        .unwrap();
    st.set_events(&ask("monday", Some(&eight)), later, "owner")
        .unwrap();
    let left: Vec<String> = (st.event_plan().unwrap().into_iter())
        .map(|s| s.slot)
        .collect();
    assert_eq!(left, ["2027-02-01", "monday", "sunday"]);
}

#[test]
fn an_entry_this_build_cannot_read_is_left_out() {
    let st = Store::memory().unwrap();
    st.conn()
        .execute(
            "INSERT INTO event_plan (slot, events, at, user) VALUES ('sunday', '{', 1, 'x')",
            [],
        )
        .unwrap();
    assert!(st.event_plan().unwrap().is_empty());
    let told = super::answer(&st, NOW, false).unwrap();
    assert_eq!((told.running, told.unread), (None, 1), "the answer says so");
    let eight = [times("08:00", "13:00")];
    let before = st.set_events(&ask("sunday", Some(&eight)), NOW, "owner");
    assert_eq!(before, Ok(None));
    assert_eq!(st.event_plan().unwrap().len(), 1);
    assert_eq!(super::answer(&st, NOW, false).unwrap().unread, 0);
}

#[test]
fn a_change_of_the_plan_is_logged_with_both_words() {
    let eight = [times("08:00", "13:00")];
    let ten = [times("10:00", "13:00")];
    let e = entry(
        "owner@x".into(),
        NOW,
        &ask("2026-12-27", Some(&ten)),
        &Ok(None),
    );
    assert_eq!((e.kind.as_str(), e.what.as_str()), ("event", "plan"));
    assert_eq!(
        (e.rx_device.as_str(), e.rx_label.as_str()),
        ("", "2026-12-27")
    );
    assert_eq!(e.name_before.as_deref(), Some("as every week"));
    assert_eq!(e.name_after.as_deref(), Some("10:00\u{2013}13:00 Service"));
    assert!(e.ok && e.user == "owner@x");
    let off = entry("o".into(), 1, &ask("2026-12-27", Some(&[])), &Ok(None));
    assert_eq!(off.name_after.as_deref(), Some("no event"));
    let same = entry(
        "o".into(),
        1,
        &ask("sunday", Some(&eight)),
        &Ok(Some(eight.to_vec())),
    );
    assert_eq!(same.message, "unchanged");
    let first = entry("o".into(), 1, &ask("sunday", Some(&eight)), &Ok(None));
    assert_eq!(first.name_before.as_deref(), Some("no event"));
    let failed = entry(
        "o".into(),
        1,
        &ask("sunday", None),
        &Err("disk full".into()),
    );
    assert_eq!((failed.ok, failed.name_after), (false, None::<String>));
    assert_eq!(failed.message, "not stored: disk full");
    assert_eq!(api::event_words(&[]), "no event");
}
