//! Renames over HTTP to devices that answer over ARC (#164): what is sent
//! to each, in order, and what the answer and the Changes log say.

use std::time::{Duration, Instant};

use axum::http::StatusCode;
use dcontroller::Shared;
use dcontroller::asked::Asked;
use dcontroller::carry::rxlabel;
use dcontroller::scenes::SceneError;
use dcontroller_api as api;
use serde::de::DeserializeOwned;

#[path = "common/card.rs"]
mod card;
mod common;

use card::{Card, Site};
use common::{off, post_as_op};

/// `mics` sends two channels, `band` hears the first.
fn mics_and_band(case_blind: bool) -> Vec<Card> {
    vec![
        Card {
            name: "mics",
            tx: vec!["PETKA mic".into(), "HAND 1".into()],
            case_blind,
            ..Card::default()
        },
        Card {
            name: "band",
            rx: vec![("Vocal".into(), Some(("PETKA mic".into(), "mics".into())))],
            case_blind,
            ..Card::default()
        },
    ]
}

/// The server over `cards`.
fn serve(cards: Vec<Card>) -> (Site, Shared) {
    let (site, state) = Site::start(cards, 600);
    let shared = off();
    *shared.dante.write().unwrap() = state;
    (site, shared)
}

async fn post<T: DeserializeOwned>(shared: &Shared, uri: &str, body: &impl serde::Serialize) -> T {
    let body = serde_json::to_string(body).unwrap();
    let (status, text) = post_as_op(shared.clone(), uri, &body).await;
    assert_eq!(status, StatusCode::OK, "{uri}: {text}");
    serde_json::from_str(&text).unwrap()
}

/// Plans `ask` and runs the plan.
async fn carry(shared: &Shared, ask: &api::ChannelRename) -> (api::ChannelPlan, api::RenameResult) {
    let plan: api::RenameReply<api::ChannelPlan> =
        post(shared, "/api/rename/channel/plan", ask).await;
    let plan = plan.value.unwrap_or_else(|| panic!("{}", plan.message));
    let run: api::RenameReply<api::RenameResult> = post(shared, "/api/rename/channel", &plan).await;
    let run = run.value.unwrap_or_else(|| panic!("{}", run.message));
    (plan, run)
}

#[tokio::test]
async fn a_tx_label_in_another_case_reaches_a_card_that_compares_case_aside() {
    let (site, shared) = serve(mics_and_band(true));
    let ask = api::ChannelRename {
        device: "mics".into(),
        channel: 1,
        name: "PETKA MIC".into(),
        ..api::ChannelRename::default()
    };
    let (_, run) = carry(&shared, &ask).await;
    assert!(run.ok, "{run:?}");
    assert_eq!(run.name, "PETKA MIC");
    assert_eq!(site.cards()[0].tx, ["PETKA MIC", "HAND 1"]);
    // Kept, so through a temporary label; the receiver sent once, after it.
    assert_eq!(
        site.sent(0),
        ["tx 1 PETKA MIC", "tx 1 PETKA MIC X1", "tx 1 PETKA MIC"]
    );
    assert_eq!(site.sent(1), ["rx 1 <- PETKA MIC@mics"]);
    assert_eq!(run.rows[0].state.as_deref(), Some("connected"));
}

#[tokio::test]
async fn an_rx_label_in_another_case_reaches_a_card_that_compares_case_aside() {
    let (site, shared) = serve(mics_and_band(true));
    let ask = api::Rename {
        device: "band".into(),
        target: api::RenameTarget::Rx(1),
        name: Some("VOCAL".into()),
    };
    let r: api::ChangeResult = post(&shared, "/api/rename", &ask).await;
    assert!(r.ok, "{r:?}");
    assert_eq!(site.cards()[1].rx[0].0, "VOCAL");
    assert_eq!(site.sent(1), ["rx 1 VOCAL", "rx 1 VOCAL X1", "rx 1 VOCAL"]);
    // A card that takes the new case at once is sent it once.
    let (site, shared) = serve(mics_and_band(false));
    let r: api::ChangeResult = post(&shared, "/api/rename", &ask).await;
    assert!(r.ok, "{r:?}");
    assert_eq!(site.sent(1), ["rx 1 VOCAL"]);
}

#[tokio::test]
async fn a_temporary_label_the_card_has_already_is_not_taken() {
    // TX: another channel has it, in another case.
    let mut cards = mics_and_band(true);
    cards[0].tx[1] = "petka mic x1".into();
    let (site, shared) = serve(cards);
    let ask = api::ChannelRename {
        device: "mics".into(),
        channel: 1,
        name: "PETKA MIC".into(),
        ..api::ChannelRename::default()
    };
    let (_, run) = carry(&shared, &ask).await;
    assert!(run.ok, "{run:?}");
    assert_eq!(
        site.sent(0),
        ["tx 1 PETKA MIC", "tx 1 PETKA MIC X2", "tx 1 PETKA MIC"]
    );
    assert_eq!(site.cards()[0].tx, ["PETKA MIC", "petka mic x1"]);
    // RX, the same.
    let mut cards = mics_and_band(true);
    cards[1].rx.push(("VOCAL X1".into(), None));
    let (site, shared) = serve(cards);
    let ask = api::Rename {
        device: "band".into(),
        target: api::RenameTarget::Rx(1),
        name: Some("VOCAL".into()),
    };
    let r: api::ChangeResult = post(&shared, "/api/rename", &ask).await;
    assert!(r.ok, "{r:?}");
    assert_eq!(site.sent(1), ["rx 1 VOCAL", "rx 1 VOCAL X2", "rx 1 VOCAL"]);
}

/// A request that came in `s` seconds ago and waited for its turn since.
fn waited(s: u64) -> Asked<'static> {
    Asked {
        user: "op@example.com",
        since: Instant::now().checked_sub(Duration::from_secs(s)).unwrap(),
    }
}

/// What a late turn's refusal begins with (a slow test may add a second).
fn is_late(m: &str, s: u64, undone: &str) -> bool {
    (s..s + 5)
        .any(|s| m == format!("waited {s} s for another rename or a scene switch to end: {undone}"))
}

#[tokio::test]
async fn a_carried_rename_whose_turn_comes_too_late_changes_nothing() {
    const UNDONE: &str = "nothing changed, ask again";
    let (site, shared) = serve(mics_and_band(false));
    // A TX channel's label.
    let ask = api::ChannelRename {
        device: "mics".into(),
        channel: 1,
        name: "LEAD".into(),
        ..api::ChannelRename::default()
    };
    let plan: api::RenameReply<api::ChannelPlan> =
        post(&shared, "/api/rename/channel/plan", &ask).await;
    let plan = plan.value.unwrap();
    let (h, sc, ch, d) = (
        &shared.history,
        &shared.scenes,
        &shared.changes,
        &shared.dante,
    );
    let late = shared.carry.run_channel(h, sc, ch, d, waited(26), &plan);
    let m = late.unwrap_err();
    assert!(is_late(&m, 26, UNDONE), "{m}");
    // A device's name.
    let ask = api::DeviceRename {
        device: "mics".into(),
        name: "stage-mics".into(),
    };
    let device: api::RenameReply<api::RenamePlan> =
        post(&shared, "/api/rename/device/plan", &ask).await;
    let late = shared
        .carry
        .run(h, sc, ch, d, waited(60), &device.value.unwrap());
    let m = late.unwrap_err();
    assert!(is_late(&m, 60, UNDONE), "{m}");
    assert!(site.sent(0).is_empty() && site.sent(1).is_empty());
    assert_eq!(shared.changes.list().unwrap(), vec![]);
    // In time (the waits still fit): it runs.
    let r = shared.carry.run_channel(h, sc, ch, d, waited(15), &plan);
    assert!(r.unwrap().ok);
    assert_eq!(site.sent(0), ["tx 1 LEAD"]);
}

fn refused<T: std::fmt::Debug>(r: Result<T, SceneError>) -> String {
    match r {
        Err(SceneError::Refused(m)) => m,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_scene_whose_turn_comes_too_late_is_not_saved_switched_or_renamed() {
    let (site, shared) = serve(mics_and_band(false));
    let (h, sc, ch, d) = (
        &shared.history,
        &shared.scenes,
        &shared.changes,
        &shared.dante,
    );
    let ask = api::SceneSave {
        name: "snv".into(),
        devices: vec!["band".into()],
        ..api::SceneSave::default()
    };
    let draft: api::SceneReply<api::Scene> = post(&shared, "/api/scenes/draft", &ask).await;
    let ask = api::SceneSave {
        rows: draft.value.unwrap().rows,
        ..ask
    };
    let m = refused(sc.save(h, ch, d, waited(85), &ask));
    assert!(is_late(&m, 85, "nothing saved, ask again"), "{m}");
    assert_eq!(h.scenes().unwrap(), vec![]);
    assert_eq!(ch.list().unwrap(), vec![]);
    sc.save(h, ch, d, waited(60), &ask).unwrap();

    // The receiver is on another channel now: the switch would send it back.
    site.cards()[1].rx[0].1 = Some(("HAND 1".into(), "mics".into()));
    let name = api::SceneName { name: "snv".into() };
    let preview: api::ScenePreview = post(&shared, "/api/scenes/preview", &name).await;
    assert_eq!(preview.changes, 1);
    let ask = api::SceneApply {
        name: "snv".into(),
        at: "14:00".into(),
        rows: preview.rows.iter().map(api::PreviewRow::key).collect(),
        ..api::SceneApply::default()
    };
    let m = refused(sc.apply(h, ch, d, waited(55), &ask));
    assert!(is_late(&m, 55, "nothing sent, preview again"), "{m}");
    assert!(site.sent(1).is_empty());
    assert_eq!(h.scenes().unwrap().len(), 1, "no way back saved");
    assert_eq!(h.last_switch_waiting().unwrap(), None);
    let done = sc.apply(h, ch, d, waited(40), &ask).unwrap();
    assert_eq!(done.totals.ok, 1);
    assert_eq!(site.sent(1), ["rx 1 <- PETKA mic@mics"]);

    let ask = api::SceneRenames {
        name: "snv".into(),
        ..api::SceneRenames::default()
    };
    let m = refused(sc.rename(h, ch, d, waited(85), &ask));
    assert!(is_late(&m, 85, "nothing stored, preview again"), "{m}");
}

#[tokio::test]
async fn an_rx_rename_whose_turn_comes_too_late_changes_nothing() {
    let (site, shared) = serve(mics_and_band(false));
    let ask = api::Rename {
        device: "band".into(),
        target: api::RenameTarget::Rx(1),
        name: Some("LEAD".into()),
    };
    let r = rxlabel::rename(&shared, waited(85), &ask);
    assert!(!r.ok);
    assert!(
        is_late(&r.message, 85, "nothing changed, ask again"),
        "{}",
        r.message
    );
    assert!(site.sent(1).is_empty());
    assert_eq!(shared.changes.list().unwrap(), vec![]);
    let r = rxlabel::rename(&shared, waited(60), &ask);
    assert!(r.ok, "{r:?}");
    assert_eq!(site.sent(1), ["rx 1 LEAD"]);
}

/// `band` hears a channel of `dsg`, which is not on this network.
fn band_alone() -> Vec<Card> {
    vec![Card {
        name: "band",
        rx: vec![
            ("Keys".into(), Some(("KEYS L mix".into(), "dsg".into()))),
            ("Vocal".into(), Some(("PETKA mic".into(), "mics".into()))),
        ],
        ..Card::default()
    }]
}

fn was_keys() -> api::ChannelRename {
    api::ChannelRename {
        device: "dsg".into(),
        channel: 5,
        name: "KEYS L".into(),
        was: Some("KEYS L mix".into()),
        elsewhere: true,
        ..api::ChannelRename::default()
    }
}

#[tokio::test]
async fn a_channel_renamed_on_a_device_not_on_this_network_moves_its_receivers_and_scene_rows() {
    let (site, shared) = serve(band_alone());
    let row = api::SceneRow {
        rx_device: "band".into(),
        rx_channel: 1,
        rx_label: "Keys".into(),
        source: Some(api::Source {
            channel: "KEYS L mix".into(),
            device: "dsg".into(),
        }),
    };
    let scene = api::Scene {
        name: "snv".into(),
        devices: vec!["band".into()],
        rows: vec![row],
        ..api::Scene::default()
    };
    shared.history.add_scene(&scene).unwrap();
    let (plan, run) = carry(&shared, &was_keys()).await;
    assert!(plan.absent);
    assert_eq!(plan.subscriptions.len(), 1);
    assert_eq!(plan.scenes[0].refs, 1);
    assert!(run.ok, "{run:?}");
    assert_eq!(run.name, "KEYS L");
    // Subscribed, read back; its source is away, so not connected.
    assert_eq!(site.sent(0), ["rx 1 <- KEYS L@dsg"]);
    assert_eq!(run.rows.len(), 1);
    assert!(run.rows[0].ok);
    assert_eq!(run.rows[0].state.as_deref(), Some("pending"));
    let scene = shared.history.scene("snv").unwrap().unwrap();
    assert_eq!(scene.rows[0].source.as_ref().unwrap().channel, "KEYS L");
    let log = shared.changes.list().unwrap();
    let entry = log.iter().find(|e| e.what == "carry tx").unwrap();
    assert!(entry.ok);
    assert_eq!((entry.rx_device.as_str(), entry.rx_channel), ("dsg", 5));
    assert_eq!(
        entry.message,
        "dsg was not on the network; rows named KEYS L mix; no rename sent; \
         1 subscription(s) at dsg 5 \u{b7} KEYS L read back; scene rows snv 1"
    );
    // No rename of any device is in the log.
    assert!(!log.iter().any(|e| e.kind == "rename" && e.what == "tx"));
}

#[tokio::test]
async fn a_device_that_may_only_be_off_keeps_its_receivers() {
    let (site, shared) = serve(band_alone());
    let ask = api::ChannelRename {
        elsewhere: false,
        ..was_keys()
    };
    let plan: api::RenameReply<api::ChannelPlan> =
        post(&shared, "/api/rename/channel/plan", &ask).await;
    assert!(!plan.ok && plan.value.is_none());
    assert!(
        plan.message.starts_with("dsg is not on this network now: ")
            && plan.message.contains("\"elsewhere\": true"),
        "{}",
        plan.message
    );
    // A plan made up without it is refused the same way.
    let plan = api::ChannelPlan {
        device: "dsg".into(),
        channel: 5,
        label: "KEYS L mix".into(),
        reads: "KEYS L".into(),
        name: "KEYS L".into(),
        renamed: true,
        absent: true,
        ..api::ChannelPlan::default()
    };
    let run: api::RenameReply<api::RenameResult> =
        post(&shared, "/api/rename/channel", &plan).await;
    assert!(
        run.message.contains("\"elsewhere\": true"),
        "{}",
        run.message
    );
    assert!(site.sent(0).is_empty());
    assert_eq!(shared.changes.list().unwrap(), vec![]);
}

#[tokio::test]
async fn a_device_not_listed_yet_after_a_start_is_not_taken_as_away() {
    let (site, state) = Site::start(band_alone(), 5);
    let shared = off();
    *shared.dante.write().unwrap() = state;
    let plan: api::RenameReply<api::ChannelPlan> =
        post(&shared, "/api/rename/channel/plan", &was_keys()).await;
    assert!(!plan.ok && plan.value.is_none());
    assert!(
        plan.message.starts_with("dsg is not listed yet: "),
        "{}",
        plan.message
    );
    assert!(site.sent(0).is_empty());
}
