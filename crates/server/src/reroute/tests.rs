use super::*;
use std::cell::Cell;

/// A device with RX channels subscribed as `rx` says (`(label, source
/// device, source channel)`, the source `None` for none).
fn dev(name: &str, rx: &[(&str, Option<(&str, &str)>)]) -> api::Device {
    api::Device {
        name: name.into(),
        channels: Some(api::Channels {
            tx: Vec::new(),
            rx: rx
                .iter()
                .enumerate()
                .map(|(i, (label, src))| api::RxChannel {
                    channel: u16::try_from(i + 1).unwrap(),
                    label: (*label).into(),
                    source: src.map(|(d, c)| api::Source {
                        channel: c.into(),
                        device: d.into(),
                    }),
                    state: src.map(|_| "pending".to_owned()),
                    ..api::RxChannel::default()
                })
                .collect(),
        }),
        ..api::Device::default()
    }
}

/// Two far bridges (`nb-bridge` renamed to `nb-studio`, `pc-bridge`) and
/// their receivers.
fn rig() -> Vec<api::Device> {
    vec![
        dev(
            "stage-rx",
            &[
                ("In 1", Some(("nb-bridge", "L"))),
                ("In 2", Some(("NB-bridge", "R"))),
                ("In 3", Some(("pc-bridge", "L"))),
            ],
        ),
        dev("mixer", &[("Ch 1", None), ("Ch 2", Some(("desk", "1")))]),
        dev("nb-studio", &[]),
    ]
}

fn planned() -> Vec<String> {
    vec!["stage-rx 1 · In 1".into(), "stage-rx 2 · In 2".into()]
}

const NEVER: fn() -> bool = || false;

#[test]
fn the_receivers_on_the_old_name_are_named_by_their_rx_channel() {
    let on = subscribed_to(&rig(), "nb-bridge");
    assert_eq!(on.iter().map(receiver).collect::<Vec<_>>(), planned());
    // Each keeps its TX channel (it stays at the new name).
    assert_eq!(on[1].channel, "R");
    assert_eq!(on[1].state.as_deref(), Some("pending"));
    assert!(subscribed_to(&rig(), "nobody").is_empty());
}

#[test]
fn a_plan_lists_the_receivers_and_says_when_it_cannot_tell() {
    assert_eq!(
        plan_of(Ok(rig()), "nb-bridge", "nb-studio").unwrap(),
        planned()
    );
    // A receiver that did not answer: the server cannot tell.
    let e = plan_of(
        Err("not read just now: mixer; ask again".into()),
        "nb-bridge",
        "nb-studio",
    )
    .unwrap_err();
    assert!(e.contains("mixer"), "{e}");
    assert!(plan_of(Ok(rig()), "nb-bridge", "-bad-").is_err());
    // Letter case only: a name resolves case aside, nobody to re-route.
    assert_eq!(plan_of(Ok(rig()), "nb-bridge", "NB-Bridge"), Ok(Vec::new()));
}

#[test]
fn the_receivers_changed_since_the_plan_only_when_the_list_differs() {
    let live = subscribed_to(&rig(), "nb-bridge");
    let mut shuffled = planned();
    shuffled.reverse();
    // The same list in another order.
    assert_eq!(changed_since("nb-bridge", &shuffled, &live), None);
    let why = changed_since("nb-bridge", &planned()[..1], &live).unwrap();
    assert!(why.contains("2 now, 1 planned"), "{why}");
    let other = ["stage-rx 1 · In 1".to_owned(), "mixer 1 · Ch 1".to_owned()];
    assert!(changed_since("nb-bridge", &other, &live).is_some());
}

/// A stand-in network: the devices it reads, the subscriptions asked (with
/// the source each expects), and the receivers that refuse.
struct Fake {
    listed: Result<Vec<api::Device>, String>,
    asked: Vec<(api::SubscriptionChange, api::Source)>,
    refuse: Vec<(String, u16)>,
}

impl Fake {
    fn new(listed: Vec<api::Device>) -> Fake {
        Fake {
            listed: Ok(listed),
            asked: Vec::new(),
            refuse: Vec::new(),
        }
    }
}

impl Net for Fake {
    fn read(&mut self) -> Result<Vec<api::Device>, String> {
        self.listed.clone()
    }

    fn subscribe(
        &mut self,
        change: &api::SubscriptionChange,
        expect: &api::Source,
    ) -> api::ChangeResult {
        self.asked.push((change.clone(), expect.clone()));
        let refused = self
            .refuse
            .contains(&(change.rx_device.clone(), change.rx_channel));
        api::ChangeResult {
            ok: !refused,
            message: if refused {
                "not sent: RX 1 is on 1@desk now, not L@nb-bridge".into()
            } else {
                "done".into()
            },
            channel: None,
        }
    }
}

#[test]
fn a_run_reroutes_exactly_the_planned_receivers_to_the_same_tx_channel() {
    let mut net = Fake::new(rig());
    let o = run_with(&mut net, "nb-bridge", "nb-studio", &planned(), NEVER).unwrap();
    assert_eq!(o.rerouted, planned());
    assert!(o.failed.is_empty());
    assert_eq!(o.touched, ["stage-rx"]);
    let asked: Vec<(String, u16, String, String, String)> = net
        .asked
        .iter()
        .map(|(c, was)| {
            let s = c.source.clone().unwrap();
            (
                c.rx_device.clone(),
                c.rx_channel,
                s.channel,
                s.device,
                format!("{}@{}", was.channel, was.device),
            )
        })
        .collect();
    // Each sent only while it still names the old device.
    assert_eq!(
        asked,
        [
            (
                "stage-rx".into(),
                1,
                "L".into(),
                "nb-studio".into(),
                "L@nb-bridge".into()
            ),
            (
                "stage-rx".into(),
                2,
                "R".into(),
                "nb-studio".into(),
                "R@nb-bridge".into()
            ),
        ]
    );
    // pc-bridge's receiver is not touched.
    assert!(net.asked.iter().all(|(c, _)| c.rx_channel != 3));
}

#[test]
fn a_run_whose_receivers_moved_since_the_plan_sends_nothing() {
    // In 2 was re-patched since the plan: the user's new choice.
    let mut moved = rig();
    moved[0].channels.as_mut().unwrap().rx[1].source = Some(api::Source {
        channel: "1".into(),
        device: "desk".into(),
    });
    let mut net = Fake::new(moved);
    let e = run_with(&mut net, "nb-bridge", "nb-studio", &planned(), NEVER).unwrap_err();
    assert!(e.contains("changed since the plan"), "{e}");
    assert!(net.asked.is_empty());
    // A receiver that did not answer: nothing sent either.
    let mut net = Fake::new(rig());
    net.listed = Err("not read just now: mixer; ask again".into());
    assert!(run_with(&mut net, "nb-bridge", "nb-studio", &planned(), NEVER).is_err());
    assert!(net.asked.is_empty());
    // A name that is no Dante name: nothing read or sent.
    let mut net = Fake::new(rig());
    assert!(run_with(&mut net, "nb-bridge", "a b", &planned(), NEVER).is_err());
    assert!(net.asked.is_empty());
    // Letter case only: nothing to re-route, nothing sent.
    let mut net = Fake::new(rig());
    assert_eq!(
        run_with(&mut net, "nb-bridge", "NB-BRIDGE", &planned(), NEVER),
        Ok(Outcome::default())
    );
    assert!(net.asked.is_empty());
}

#[test]
fn a_run_goes_on_past_a_refused_receiver_and_says_which() {
    let mut net = Fake::new(rig());
    net.refuse.push(("stage-rx".into(), 1));
    let r = run_with(&mut net, "nb-bridge", "nb-studio", &planned(), NEVER);
    let o = r.clone().unwrap();
    assert_eq!(o.rerouted, ["stage-rx 2 · In 2"]);
    assert_eq!(o.failed[0].0, "stage-rx 1 · In 1");
    let (ok, message) = summary("nb-bridge", "nb-studio", &r);
    assert!(!ok);
    assert_eq!(
        message,
        "re-routed 1 of 2 receiver(s) from nb-bridge to nb-studio; not: stage-rx 1 · In 1 (not sent: RX 1 is on 1@desk now, not L@nb-bridge)"
    );
}

#[test]
fn nothing_is_sent_past_the_bridges_wait() {
    // Out of time after the first subscription: the second is not sent.
    let sent = Cell::new(0);
    let mut net = Fake::new(rig());
    let r = run_with(&mut net, "nb-bridge", "nb-studio", &planned(), || {
        let n = sent.get();
        sent.set(n + 1);
        n >= 1
    })
    .unwrap();
    assert_eq!(net.asked.len(), 1);
    assert_eq!(r.rerouted, ["stage-rx 1 · In 1"]);
    assert_eq!(
        r.failed,
        [(
            "stage-rx 2 · In 2".to_owned(),
            "not sent: the bridge's wait ran out".to_owned()
        )]
    );
    // The first refused, then out of time: no error, both named.
    let sent = Cell::new(0);
    let mut net = Fake::new(rig());
    net.refuse.push(("stage-rx".into(), 1));
    let r = run_with(&mut net, "nb-bridge", "nb-studio", &planned(), || {
        let n = sent.get();
        sent.set(n + 1);
        n >= 1
    })
    .unwrap();
    assert!(r.rerouted.is_empty());
    assert_eq!(r.touched, ["stage-rx"]);
    assert_eq!(r.failed.len(), 2);
    assert_eq!(r.failed[1].1, crate::change::NOT_IN_TIME);
    // Out of time before the first: an error, nothing sent.
    let mut net = Fake::new(rig());
    let e = run_with(&mut net, "nb-bridge", "nb-studio", &planned(), || true).unwrap_err();
    assert!(e.contains("nothing re-routed"), "{e}");
    assert!(net.asked.is_empty());
}

#[test]
fn the_summary_says_what_was_done_or_why_not() {
    let done = Ok(Outcome {
        rerouted: planned(),
        ..Outcome::default()
    });
    assert_eq!(
        summary("a", "b", &done),
        (true, "re-routed 2 receiver(s) from a to b".to_owned())
    );
    assert_eq!(
        summary("a", "b", &Err("no".into())),
        (false, "refused: no".to_owned())
    );
}

#[test]
fn a_rename_is_seen_by_both_names_case_aside() {
    let renamed = [api::Renamed {
        old: "nb-bridge".into(),
        new: "nb-studio".into(),
        receivers: Vec::new(),
    }];
    assert!(seen_renamed(&renamed, "NB-bridge", "nb-STUDIO"));
    assert!(!seen_renamed(&renamed, "nb-bridge", "desk"));
    assert!(!seen_renamed(&renamed, "desk", "nb-studio"));
}

#[test]
fn only_a_request_cloudflared_did_not_forward_is_from_the_box() {
    let mut h = HeaderMap::new();
    assert!(from_box(&h));
    for header in [
        "cf-access-authenticated-user-email",
        "cf-ray",
        "cf-connecting-ip",
    ] {
        h.insert(header, "x".parse().unwrap());
        assert!(!from_box(&h), "{header}");
        h.clear();
    }
    // A LAN client on a TLS listener (#247) is not the box either.
    let mut h = HeaderMap::new();
    crate::tls::peer::mark(
        &mut h,
        crate::tls::peer::Peer {
            remote: "10.77.9.31:50000".parse().unwrap(),
            local: None,
        },
    );
    assert!(!from_box(&h));
    // The box itself on the TLS listener's loopback address is.
    let mut h = HeaderMap::new();
    crate::tls::peer::mark(
        &mut h,
        crate::tls::peer::Peer {
            remote: "127.0.0.1:50000".parse().unwrap(),
            local: None,
        },
    );
    assert!(from_box(&h));
}

#[test]
fn the_scenes_move_only_after_a_re_route_that_ran() {
    let st = crate::history::Store::memory().unwrap();
    st.add_scene(&api::Scene {
        name: "show".into(),
        devices: vec!["stage-rx".into()],
        rows: vec![api::SceneRow {
            rx_device: "stage-rx".into(),
            rx_channel: 1,
            rx_label: "In 1".into(),
            source: Some(api::Source {
                channel: "L".into(),
                device: "nb-bridge".into(),
            }),
        }],
        ..api::Scene::default()
    })
    .unwrap();
    let source = |st: &crate::history::Store| {
        st.scene("show").unwrap().unwrap().rows[0]
            .source
            .clone()
            .unwrap()
            .device
    };
    // Refused (the receivers changed since the plan): nothing moves.
    let refused: Result<Outcome, String> = Err("the receivers changed".into());
    assert_eq!(scenes_after(&st, "nb-bridge", "nb-studio", &refused), None);
    assert_eq!(source(&st), "nb-bridge");
    // Every receiver failed: nothing moved to the new name.
    let failed = Ok(Outcome {
        failed: vec![("stage-rx 1 · In 1".into(), "refused".into())],
        ..Outcome::default()
    });
    assert_eq!(scenes_after(&st, "nb-bridge", "nb-studio", &failed), None);
    assert_eq!(source(&st), "nb-bridge");
    // A case-only rename is the same name: nothing to move.
    assert_eq!(
        scenes_after(&st, "nb-bridge", "NB-Bridge", &Ok(Outcome::default())),
        None
    );
    assert_eq!(source(&st), "nb-bridge");
    // The confirmed re-route ran: the scene follows.
    let ran = Ok(Outcome {
        rerouted: vec!["stage-rx 1 · In 1".into()],
        ..Outcome::default()
    });
    assert_eq!(
        scenes_after(&st, "nb-bridge", "nb-studio", &ran),
        Some(vec!["show".to_owned()])
    );
    assert_eq!(source(&st), "nb-studio");
}

#[test]
fn a_far_re_route_answers_a_refusal_or_the_receivers_with_why_not_all() {
    // Refused: the host's `HostError::Refused`, its words.
    let r = far_reply(
        "nb-bridge",
        "nb-studio",
        Err("the receivers changed".into()),
    );
    assert_eq!(
        (r.ok, r.message.as_str(), r.value),
        (false, "the receivers changed", None)
    );
    // All of them: nothing to say.
    let all = Ok(Outcome {
        rerouted: vec!["stage-rx 1 · In 1".into()],
        ..Outcome::default()
    });
    let r = far_reply("nb-bridge", "nb-studio", all);
    assert_eq!(
        (r.ok, r.message.as_str(), r.value),
        (true, "", Some(vec!["stage-rx 1 · In 1".to_owned()]))
    );
    // Some of them: the ones that moved, and why not the rest.
    let some = Ok(Outcome {
        rerouted: vec!["stage-rx 1 · In 1".into()],
        failed: vec![("stage-rx 2 · In 2".into(), "no reply".into())],
        ..Outcome::default()
    });
    let r = far_reply("nb-bridge", "nb-studio", some);
    assert!(r.ok);
    assert_eq!(r.value, Some(vec!["stage-rx 1 · In 1".to_owned()]));
    assert_eq!(
        r.message,
        "re-routed 1 of 2 receiver(s) from nb-bridge to nb-studio; not: stage-rx 2 · In 2 (no reply)"
    );
    // None of them, each tried: re-routed none, refused with why (dstack's
    // `NOT_REROUTED`: "reached and re-routed none").
    let none = Ok(Outcome {
        failed: vec![("stage-rx 2 · In 2".into(), "no reply".into())],
        ..Outcome::default()
    });
    let r = far_reply("nb-bridge", "nb-studio", none);
    assert_eq!((r.ok, r.value), (false, None));
    assert!(
        r.message.contains("not: stage-rx 2 · In 2 (no reply)"),
        "{}",
        r.message
    );
    // Nobody planned: nothing to say.
    let r = far_reply("nb-bridge", "nb-studio", Ok(Outcome::default()));
    assert_eq!(
        (r.ok, r.message.as_str(), r.value),
        (true, "", Some(Vec::new()))
    );
}

#[test]
fn a_run_names_each_receiving_device_it_re_routed_a_channel_of_once() {
    // Two channels of stage-rx and one of mixer on the old name; mixer
    // refuses: only stage-rx's links follow (#217).
    let listed = vec![
        dev(
            "stage-rx",
            &[
                ("In 1", Some(("nb-bridge", "L"))),
                ("In 2", Some(("nb-bridge", "R"))),
            ],
        ),
        dev("mixer", &[("Ch 1", Some(("nb-bridge", "L")))]),
    ];
    let mut net = Fake::new(listed);
    net.refuse.push(("mixer".into(), 1));
    let planned = [
        "stage-rx 1 · In 1".to_owned(),
        "stage-rx 2 · In 2".to_owned(),
        "mixer 1 · Ch 1".to_owned(),
    ];
    let o = run_with(&mut net, "nb-bridge", "nb-studio", &planned, NEVER).unwrap();
    assert_eq!(o.moved, ["stage-rx"]);
    assert_eq!(o.touched, ["stage-rx", "mixer"]);
    // A refused run moves no device.
    let mut net = Fake::new(rig());
    let o = run_with(&mut net, "nb-bridge", "nb-studio", &planned[..1], NEVER);
    assert!(o.is_err());
}
