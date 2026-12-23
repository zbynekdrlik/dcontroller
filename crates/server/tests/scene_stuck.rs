//! #325 end to end: the follow of the last switch over a receiver that
//! answers over ARC and keeps a channel on "Unexpected system failure".

use std::sync::{Arc, RwLock};
use std::time::Instant;

use dcontroller::change::Changes;
use dcontroller::change::renew::SENDS;
use dcontroller::dante::{self, Read, Shared};
use dcontroller::history::Store;
use dcontroller::scenes::Scenes;
use dcontroller::scenes::stuck::{STUCK_PASSES, STUCK_TRIES};
use dcontroller_api as api;

// Its label renames are the carried rename's tests'.
#[allow(dead_code)]
#[path = "common/card.rs"]
mod card;

use card::{Card, Site};

const SPEAKERS: usize = 0;
const RENEWED: [&str; 2] = ["rx 2 removed", "rx 2 <- PA R@card"];

fn src(channel: &str) -> Option<api::Source> {
    Some(api::Source {
        channel: channel.into(),
        device: "card".into(),
    })
}

/// The scene `snv` followed: `speakers` RX1/2 on `card`'s `PA L/R`.
struct Rig {
    site: Site,
    dante: Shared,
    store: Store,
    scenes: Scenes,
    changes: Changes,
    _dir: tempfile::TempDir,
}

impl Rig {
    /// The speakers as `card` says, RX2 stuck.
    fn new(card: Card) -> Rig {
        let on = |tx: &str| Some((tx.to_owned(), "card".to_owned()));
        let speakers = Card {
            name: "speakers",
            rx: vec![("in".into(), on("PA L")), ("out".into(), on("PA R"))],
            stuck: vec![2],
            ..card
        };
        let source = Card {
            name: "card",
            tx: vec!["PA L".into(), "PA R".into(), "Talkback".into()],
            ..Card::default()
        };
        let (site, state) = Site::start(vec![speakers, source], 600);
        let store = Store::memory().unwrap();
        let row = |rx_channel, label: &str, tx| api::SceneRow {
            rx_device: "speakers".into(),
            rx_channel,
            rx_label: label.into(),
            source: src(tx),
        };
        store
            .add_scene(&api::Scene {
                name: "snv".into(),
                devices: vec!["speakers".into()],
                rows: vec![row(1, "in", "PA L"), row(2, "out", "PA R")],
                ..api::Scene::default()
            })
            .unwrap();
        store.set_last_switch("snv", 1, "op").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let rig = Rig {
            site,
            dante: Arc::new(RwLock::new(state)),
            store,
            scenes: Scenes::default(),
            changes: Changes::new(dir.path().join("changes.jsonl")),
            _dir: dir,
        };
        rig.read();
        rig
    }

    /// The periodic read of the speakers.
    fn read(&self) {
        let rx = dante::read_rx_now(&self.dante, "speakers").unwrap();
        let mut d = self.dante.write().unwrap();
        let (_, device) = d.target("speakers").unwrap();
        let read = Read {
            channels: api::Channels { tx: vec![], rx },
            ..Read::default()
        };
        d.record(&device, Ok(read), Instant::now(), 1);
    }

    fn passes(&self, n: u32) {
        for _ in 0..n {
            self.scenes
                .follow_pass(&self.store, &self.changes, &self.dante, true)
                .unwrap();
        }
    }

    fn sent(&self) -> Vec<String> {
        self.site.sent(SPEAKERS)
    }

    /// What Changes lists, oldest first: whether it went well, and the text.
    fn log(&self) -> Vec<(bool, String)> {
        let list = self.changes.list().unwrap();
        list.into_iter().rev().map(|e| (e.ok, e.message)).collect()
    }
}

#[test]
fn a_stuck_channel_is_removed_and_set_again_after_30_s() {
    let rig = Rig::new(Card::default());
    rig.passes(STUCK_PASSES - 1);
    assert!(rig.sent().is_empty());
    rig.passes(1);
    assert_eq!(rig.sent(), RENEWED);
    let e = &rig.changes.list().unwrap()[0];
    assert!(e.ok, "{e:?}");
    assert_eq!((e.rx_device.as_str(), e.rx_channel), ("speakers", 2));
    assert_eq!((&e.before, &e.after), (&src("PA R"), &src("PA R")));
    assert_eq!(e.user, "scene snv (op)");
    // It plays: nothing more is sent.
    rig.read();
    rig.passes(5 * STUCK_PASSES);
    assert_eq!(rig.sent().len(), 2);
    assert_eq!(rig.log().len(), 1);
}

#[test]
fn a_change_by_hand_since_the_last_read_stands() {
    for by_hand in [Some(("Talkback".to_owned(), "card".to_owned())), None] {
        let rig = Rig::new(Card::default());
        rig.passes(STUCK_PASSES - 1);
        rig.site.cards()[SPEAKERS].rx[1].1 = by_hand.clone();
        rig.passes(3 * STUCK_PASSES);
        assert!(rig.sent().is_empty(), "{:?}", rig.sent());
        assert_eq!(rig.site.cards()[SPEAKERS].rx[1].1, by_hand);
        assert!(rig.log().is_empty());
        // The periodic read still finds that change, to log it.
        let shown = dante::snapshot(&rig.dante);
        let speakers = shown.devices.iter().find(|d| d.name == "speakers").unwrap();
        let rx = &speakers.channels.as_ref().unwrap().rx;
        assert_eq!(rx[1].source, src("PA R"));
    }
}

#[test]
fn a_channel_left_empty_is_set_later_and_the_one_beside_it_is_not_touched() {
    let rig = Rig::new(Card {
        drops: 2 * usize::try_from(SENDS).unwrap(),
        ..Card::default()
    });
    // Patched by hand while the receiver is on.
    let talkback = Some(("Talkback".to_owned(), "card".to_owned()));
    rig.site.cards()[SPEAKERS].rx[0].1 = talkback.clone();
    rig.read();
    rig.passes(2 * STUCK_PASSES);
    assert_eq!(rig.site.cards()[SPEAKERS].rx[1].1, None);
    rig.read();
    rig.passes(STUCK_PASSES);
    let cards = rig.site.cards();
    assert_eq!(
        cards[SPEAKERS].rx[1].1,
        Some(("PA R".into(), "card".into()))
    );
    assert_eq!(cards[SPEAKERS].rx[0].1, talkback);
    drop(cards);
    // The removal went out once; the failure and its end are one entry each.
    let removed = rig.sent().iter().filter(|s| *s == RENEWED[0]).count();
    assert_eq!(removed, 1);
    let ok: Vec<bool> = rig.log().iter().map(|(ok, _)| *ok).collect();
    assert_eq!(ok, [false, true], "{:?}", rig.log());
}

#[test]
fn a_channel_that_stays_stuck_is_given_up_and_said_once() {
    let rig = Rig::new(Card {
        incurable: true,
        ..Card::default()
    });
    rig.passes(10 * STUCK_PASSES);
    let tries = usize::try_from(STUCK_TRIES).unwrap();
    assert_eq!(rig.sent().len(), tries * RENEWED.len());
    let log = rig.log();
    assert_eq!(log.len(), tries + 1, "{log:?}");
    let (ok, message) = &log[tries];
    assert!(
        !ok && message.contains("left as it is after 3 tries"),
        "{message}"
    );
}

#[test]
fn a_channel_left_empty_and_then_patched_by_hand_keeps_that_patch() {
    let rig = Rig::new(Card {
        drops: usize::try_from(SENDS).unwrap(),
        ..Card::default()
    });
    rig.passes(STUCK_PASSES);
    let talkback = Some(("Talkback".to_owned(), "card".to_owned()));
    rig.site.cards()[SPEAKERS].rx[1].1 = talkback.clone();
    let sent = rig.sent().len();
    rig.passes(3 * STUCK_PASSES);
    assert_eq!(rig.sent().len(), sent);
    assert_eq!(rig.site.cards()[SPEAKERS].rx[1].1, talkback);
}

#[test]
fn a_lost_removal_is_sent_again_and_one_never_taken_is_no_success() {
    let sends = usize::try_from(SENDS).unwrap();
    let rig = Rig::new(Card {
        keeps: sends - 1,
        ..Card::default()
    });
    rig.passes(STUCK_PASSES);
    assert_eq!(rig.sent().len(), sends + 1);
    assert_eq!(rig.sent()[sends], RENEWED[1]);
    assert!(rig.log()[0].0);

    let rig = Rig::new(Card {
        keeps: usize::MAX,
        ..Card::default()
    });
    rig.passes(10 * STUCK_PASSES);
    // It has its subscription still: nothing to set.
    assert!(rig.sent().iter().all(|s| s == RENEWED[0]));
    let log = rig.log();
    assert_eq!(log.len(), usize::try_from(STUCK_TRIES).unwrap() + 1);
    assert!(log.iter().all(|(ok, _)| !ok), "{log:?}");
}

#[test]
fn a_patch_made_elsewhere_between_two_sends_stands() {
    let talkback = Some(("Talkback".to_owned(), "card".to_owned()));
    let rig = Rig::new(Card {
        drops: 1,
        patch: talkback.clone(),
        ..Card::default()
    });
    rig.passes(3 * STUCK_PASSES);
    assert_eq!(rig.sent(), RENEWED);
    assert_eq!(rig.site.cards()[SPEAKERS].rx[1].1, talkback);
}
