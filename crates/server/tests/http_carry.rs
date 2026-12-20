//! Renames over HTTP to devices that answer over ARC (#164): what is sent
//! to each, in order, and what the answer and the Changes log say.

use axum::http::StatusCode;
use dcontroller::Shared;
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
    let (site, state) = Site::start(cards);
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
