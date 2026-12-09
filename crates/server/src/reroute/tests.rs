use super::*;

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

fn rig() -> Vec<api::Device> {
    vec![
        dev(
            "repraciky-zbor",
            &[
                ("RX 1", Some(("zbynek-nb-bridge", "L"))),
                ("RX 2", Some(("ZBYNEK-NB-bridge", "R"))),
                ("RX 3", Some(("marek-nb-bridge", "L"))),
            ],
        ),
        dev("iem-mixer", &[("In 1", None), ("In 2", Some(("dsg", "1")))]),
        dev("zbynek-studio", &[]),
    ]
}

#[test]
fn the_receivers_on_the_old_name_are_named_by_their_rx_channel() {
    let on = subscribed_to(&rig(), "zbynek-nb-bridge");
    assert_eq!(
        on.iter().map(receiver).collect::<Vec<_>>(),
        ["repraciky-zbor 1 · RX 1", "repraciky-zbor 2 · RX 2"]
    );
    // Each keeps its TX channel (it stays at the new name).
    assert_eq!(on[1].channel, "R");
    assert_eq!(on[1].state.as_deref(), Some("pending"));
    assert!(subscribed_to(&rig(), "nobody").is_empty());
}

#[test]
fn a_plan_lists_the_receivers_and_says_when_it_cannot_tell() {
    let p = plan_of(Ok(rig()), "zbynek-nb-bridge", "zbynek-studio").unwrap();
    assert_eq!(p, ["repraciky-zbor 1 · RX 1", "repraciky-zbor 2 · RX 2"]);
    // A receiver that did not answer: the server cannot tell.
    let e = plan_of(
        Err("not read just now: iem-mixer; ask again".into()),
        "zbynek-nb-bridge",
        "zbynek-studio",
    )
    .unwrap_err();
    assert!(e.contains("iem-mixer"), "{e}");
    assert!(plan_of(Ok(rig()), "zbynek-nb-bridge", "-bad-").is_err());
    assert!(plan_of(Ok(rig()), "zbynek-nb-bridge", "ZBYNEK-nb-bridge").is_err());
}

#[test]
fn the_receivers_changed_since_the_plan_only_when_the_list_differs() {
    let live = subscribed_to(&rig(), "zbynek-nb-bridge");
    let planned = [
        "repraciky-zbor 2 · RX 2".to_owned(),
        "repraciky-zbor 1 · RX 1".to_owned(),
    ];
    // The same list in another order.
    assert_eq!(changed_since("zbynek-nb-bridge", &planned, &live), None);
    let why = changed_since("zbynek-nb-bridge", &planned[..1], &live).unwrap();
    assert!(why.contains("2 now, 1 planned"), "{why}");
    let other = [
        "repraciky-zbor 1 · RX 1".to_owned(),
        "iem-mixer 1 · In 1".to_owned(),
    ];
    assert!(changed_since("zbynek-nb-bridge", &other, &live).is_some());
}

/// A stand-in network: the devices it reads, the subscriptions asked, and
/// the receivers that refuse.
struct Fake {
    listed: Result<Vec<api::Device>, String>,
    asked: Vec<api::SubscriptionChange>,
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

    fn subscribe(&mut self, change: &api::SubscriptionChange) -> api::ChangeResult {
        self.asked.push(change.clone());
        let refused = self
            .refuse
            .contains(&(change.rx_device.clone(), change.rx_channel));
        api::ChangeResult {
            ok: !refused,
            message: if refused {
                "device refused: busy".into()
            } else {
                "done".into()
            },
            channel: None,
        }
    }
}

fn planned() -> Vec<String> {
    vec![
        "repraciky-zbor 1 · RX 1".into(),
        "repraciky-zbor 2 · RX 2".into(),
    ]
}

#[test]
fn a_run_reroutes_exactly_the_planned_receivers_to_the_same_tx_channel() {
    let mut net = Fake::new(rig());
    let o = run_with(&mut net, "zbynek-nb-bridge", "zbynek-studio", &planned()).unwrap();
    assert_eq!(o.rerouted, planned());
    assert!(o.failed.is_empty());
    let asked: Vec<(String, u16, String, String)> = net
        .asked
        .iter()
        .map(|c| {
            let s = c.source.clone().unwrap();
            (c.rx_device.clone(), c.rx_channel, s.channel, s.device)
        })
        .collect();
    assert_eq!(
        asked,
        [
            (
                "repraciky-zbor".into(),
                1,
                "L".into(),
                "zbynek-studio".into()
            ),
            (
                "repraciky-zbor".into(),
                2,
                "R".into(),
                "zbynek-studio".into()
            ),
        ]
    );
    // marek-nb-bridge's receiver is not touched.
    assert!(net.asked.iter().all(|c| c.rx_channel != 3));
}

#[test]
fn a_run_whose_receivers_moved_since_the_plan_sends_nothing() {
    // RX 2 was re-patched since the plan: the user's new choice.
    let mut moved = rig();
    moved[0].channels.as_mut().unwrap().rx[1].source = Some(api::Source {
        channel: "1".into(),
        device: "dsg".into(),
    });
    let mut net = Fake::new(moved);
    let e = run_with(&mut net, "zbynek-nb-bridge", "zbynek-studio", &planned()).unwrap_err();
    assert!(e.contains("changed since the plan"), "{e}");
    assert!(net.asked.is_empty());
    // A receiver that did not answer: nothing sent either.
    let mut net = Fake::new(rig());
    net.listed = Err("not read just now: iem-mixer; ask again".into());
    assert!(run_with(&mut net, "zbynek-nb-bridge", "zbynek-studio", &planned()).is_err());
    assert!(net.asked.is_empty());
    // A name that is no Dante name: nothing read or sent.
    let mut net = Fake::new(rig());
    assert!(run_with(&mut net, "zbynek-nb-bridge", "a b", &planned()).is_err());
    assert!(net.asked.is_empty());
}

#[test]
fn a_run_goes_on_past_a_refused_receiver_and_says_which() {
    let mut net = Fake::new(rig());
    net.refuse.push(("repraciky-zbor".into(), 1));
    let r = run_with(&mut net, "zbynek-nb-bridge", "zbynek-studio", &planned());
    let o = r.clone().unwrap();
    assert_eq!(o.rerouted, ["repraciky-zbor 2 · RX 2"]);
    assert_eq!(o.failed[0].0, "repraciky-zbor 1 · RX 1");
    let (ok, message) = summary("zbynek-nb-bridge", "zbynek-studio", &r);
    assert!(!ok);
    assert_eq!(
        message,
        "re-routed 1 of 2 receiver(s) from zbynek-nb-bridge to zbynek-studio; not: repraciky-zbor 1 · RX 1 (device refused: busy)"
    );
}

#[test]
fn the_summary_says_what_was_done_or_why_not() {
    let done = Ok(Outcome {
        rerouted: planned(),
        failed: Vec::new(),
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
fn the_receiving_devices_of_a_run_are_read_again() {
    let names = subscribed_names(&[
        "repraciky-zbor 1 · RX 1".into(),
        "repraciky-zbor 2 · RX 2".into(),
        "iem-mixer 3 · In 3".into(),
    ]);
    assert_eq!(names, ["iem-mixer", "repraciky-zbor"]);
}

#[test]
fn a_rename_is_seen_by_both_names_case_aside() {
    let renamed = [api::Renamed {
        old: "zbynek-nb-bridge".into(),
        new: "zbynek-studio".into(),
        receivers: Vec::new(),
    }];
    assert!(seen_renamed(&renamed, "ZBYNEK-nb-bridge", "zbynek-STUDIO"));
    assert!(!seen_renamed(&renamed, "zbynek-nb-bridge", "dsg"));
    assert!(!seen_renamed(&renamed, "dsg", "zbynek-studio"));
}
