//! Unit tests of a carried rename (#164): the plan, the run and its
//! restore over a stand-in Dante network, and the stored names' move.

use std::collections::BTreeMap;

use rusqlite::params;

use super::run::{Dante, Waits, run};
use super::store::{rename_in_scene, renamed_sources, renamed_target, scene_refs};
use super::*;
use crate::scenes::SETTLE_EVERY;

fn src(c: &str, d: &str) -> Option<api::Source> {
    Some(api::Source {
        channel: c.into(),
        device: d.into(),
    })
}

fn rx(ch: u16, label: &str, s: Option<api::Source>, state: Option<&str>) -> api::RxChannel {
    api::RxChannel {
        channel: ch,
        label: label.into(),
        status: state.map(|s| format!("status {s}")),
        state: state.map(Into::into),
        source: s,
    }
}

fn dev(name: &str, rx: Vec<api::RxChannel>) -> api::Device {
    api::Device {
        name: name.into(),
        address: format!("10.0.0.{}:4440", name.len()),
        channels: Some(api::Channels { tx: vec![], rx }),
        ..api::Device::default()
    }
}

/// A stage case: two wireless mics on `mics`, three receivers.
fn site() -> api::Devices {
    api::Devices {
        enabled: true,
        devices: vec![
            dev("mics", vec![]),
            dev(
                "band",
                vec![
                    rx(6, "Vocal mic", src("Vocal mic", "mics"), Some("connected")),
                    rx(7, "Hand mic", src("Hand mic", "mics"), Some("connected")),
                    rx(8, "Click", src("Click", "player"), Some("connected")),
                ],
            ),
            dev(
                "foh",
                vec![rx(1, "Hand 1", src("Hand mic", "MICS"), Some("connected"))],
            ),
            dev(
                "iem",
                vec![rx(3, "Vocal 02", src("Vocal mic", "mics"), Some("pending"))],
            ),
        ],
        absent: vec![api::Absent {
            device: dev(
                "stage",
                vec![rx(2, "Spare", src("Vocal mic", "mics"), None)],
            ),
            ..api::Absent::default()
        }],
        ..api::Devices::default()
    }
}

fn scene(name: &str, rows: Vec<api::SceneRow>) -> api::Scene {
    api::Scene {
        name: name.into(),
        devices: rows.iter().map(|r| r.rx_device.clone()).collect(),
        rows,
        ..api::Scene::default()
    }
}

fn srow(d: &str, ch: u16, s: Option<api::Source>) -> api::SceneRow {
    api::SceneRow {
        rx_device: d.into(),
        rx_channel: ch,
        rx_label: format!("{d} {ch}"),
        source: s,
    }
}

fn ask(device: &str, name: &str) -> api::DeviceRename {
    api::DeviceRename {
        device: device.into(),
        name: name.into(),
    }
}

fn places() -> api::Places {
    api::Places {
        places: vec![api::Place {
            device: "Mics".into(),
            place: "STAGE".into(),
            before: None,
        }],
        names: vec!["STAGE".into()],
        shows: vec![api::DeviceShow {
            device: "MICS".into(),
            show: api::MapShow::WhenOn,
        }],
        ..api::Places::default()
    }
}

#[test]
fn the_plan_lists_every_receiver_scene_place_and_the_ones_off_the_network() {
    let mut mixed = scene(
        "mixed",
        vec![
            srow("foh", 1, src("Hand mic", "mics")),
            srow("band", 6, src("Vocal mic", "mics")),
        ],
    );
    // A saved scene also keeps its sources' addresses: the plan counts the
    // rows that name the device, not every mention of it.
    mixed.addresses.push(api::SceneAddress {
        device: "mics".into(),
        address: "10.0.0.4:4440".into(),
    });
    let scenes = vec![
        mixed,
        scene("other", vec![srow("band", 8, src("Click", "player"))]),
    ];
    let history = api::HistoryKeys {
        flows: 3,
        ..api::HistoryKeys::default()
    };
    let p = plan(
        &site(),
        &scenes,
        &places(),
        history.clone(),
        &ask("mics", "wireless-mics"),
    )
    .unwrap();
    assert_eq!(p.device, "mics");
    assert_eq!(p.name, "wireless-mics");
    let rows: Vec<(&str, u16, &str, Option<&str>)> = p
        .subscriptions
        .iter()
        .map(|r| {
            (
                r.rx_device.as_str(),
                r.rx_channel,
                r.channel.as_str(),
                r.state.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            ("band", 6, "Vocal mic", Some("connected")),
            ("band", 7, "Hand mic", Some("connected")),
            ("foh", 1, "Hand mic", Some("connected")),
            ("iem", 3, "Vocal mic", Some("pending")),
        ]
    );
    assert_eq!(p.not_carried, vec!["stage 2 · Spare".to_string()]);
    assert_eq!(
        p.scenes,
        vec![api::SceneRefs {
            name: "mixed".into(),
            refs: 2
        }]
    );
    assert_eq!(p.place.as_deref(), Some("STAGE"));
    // Its Map setting (#255), case aside, moves with it.
    assert_eq!(p.show, api::MapShow::WhenOn);
    assert_eq!(p.history, history);
}

#[test]
fn a_plan_is_refused_for_a_bad_name_a_taken_one_or_an_unread_device() {
    let none = |d: &api::Devices, a: api::DeviceRename| {
        plan(
            d,
            &[],
            &api::Places::default(),
            api::HistoryKeys::default(),
            &a,
        )
        .unwrap_err()
    };
    let s = site();
    assert!(none(&s, ask("nobody", "x")).contains("nobody is not listed"));
    assert!(none(&s, ask("mics", "wireless mics")).contains("not a Dante device name"));
    assert!(none(&s, ask("mics", "-mics")).contains("not a Dante device name"));
    assert!(none(&s, ask("mics", "mics")).contains("is its name already"));
    assert!(none(&s, ask("mics", "FOH")).contains("another device on the network"));
    assert!(none(&s, ask("mics", "Stage")).contains("remembered as switched off"));
    let mut unread = site();
    unread.devices[2].channels = None;
    assert_eq!(
        none(&unread, ask("mics", "wireless-mics")),
        "not read just now: foh; nothing changed, ask again"
    );
    // Two boxes answering under the old name (#169): which receiver hears
    // which one is not known, so none is moved.
    let mut twins = site();
    twins.same_names = vec![api::SameName {
        name: "Mics".into(),
        devices: vec![
            api::SameNameDevice {
                arc: Some("10.0.0.4:4440".into()),
                ..api::SameNameDevice::default()
            },
            api::SameNameDevice {
                arc: Some("10.0.0.9:4440".into()),
                ..api::SameNameDevice::default()
            },
        ],
    }];
    let m = none(&twins, ask("mics", "wireless-mics"));
    assert!(m.starts_with("2 devices answer as mics"), "{m}");
    assert!(m.ends_with("nothing changed"), "{m}");
    // A case-only rename is one.
    let p = plan(
        &s,
        &[],
        &api::Places::default(),
        api::HistoryKeys::default(),
        &ask("MICS", "Mics"),
    )
    .unwrap();
    assert_eq!((p.device.as_str(), p.name.as_str()), ("mics", "Mics"));
}

#[test]
fn a_confirmed_plan_runs_only_when_the_live_one_is_the_same() {
    let p = plan(
        &site(),
        &[],
        &places(),
        api::HistoryKeys::default(),
        &ask("mics", "wireless-mics"),
    )
    .unwrap();
    let mut live = p.clone();
    // States and history counts move by themselves.
    live.subscriptions[3].state = Some("connected".into());
    live.history.flows = 9;
    assert_eq!(changed_since(&p, &live), None);
    let mut moved = p.clone();
    moved.subscriptions.pop();
    assert_eq!(
        changed_since(&p, &moved).unwrap(),
        "the subscriptions to mics changed since the plan (3 now, 4 planned)"
    );
    let mut placed = p.clone();
    placed.place = None;
    assert!(changed_since(&p, &placed).unwrap().contains("place"));
    let mut shown = p.clone();
    shown.show = api::MapShow::Always;
    assert_eq!(
        changed_since(&p, &shown).unwrap(),
        "its Map setting changed since the plan"
    );
    let mut scened = p.clone();
    scened.scenes.push(api::SceneRefs {
        name: "new".into(),
        refs: 1,
    });
    assert!(changed_since(&p, &scened).unwrap().contains("scenes"));
    let mut other = p.clone();
    other.name = "mics-2".into();
    assert!(
        changed_since(&p, &other)
            .unwrap()
            .contains("another rename")
    );
}

/// Somebody else re-patches a receiver channel (device, RX) to `to` right
/// after the `nth` call that starts with `at`.
#[derive(Clone)]
pub struct Repatch {
    pub at: &'static str,
    pub nth: usize,
    pub row: (&'static str, u16),
    pub to: Option<api::Source>,
}

impl Repatch {
    /// Applies it to `rx` when `calls` has just come to its moment.
    pub fn apply(&self, calls: &[String], rx: &mut BTreeMap<String, Vec<api::RxChannel>>) {
        let now = calls.last().is_some_and(|c| c.starts_with(self.at))
            && calls.iter().filter(|c| c.starts_with(self.at)).count() == self.nth;
        if now {
            let rows = rx.get_mut(self.row.0).unwrap();
            let row = rows.iter_mut().find(|c| c.channel == self.row.1).unwrap();
            row.source.clone_from(&self.to);
        }
    }
}

/// A stand-in Dante network: one renamed device (`tx`, with TX channels
/// and, when it is a receiver too, its own RX in `rx` under its name) and
/// receivers. A subscription is connected when its source names `tx`'s
/// current name and a channel it has, after `settle` reads.
struct Net {
    tx: String,
    tx_channels: Vec<String>,
    rx: BTreeMap<String, Vec<api::RxChannel>>,
    /// Reads left before a fresh subscription connects.
    pending: BTreeMap<(String, u16), usize>,
    settle: usize,
    refuse_rename: bool,
    /// Refuses only the rename back to the first name.
    refuse_back: bool,
    /// Keeps a name that only changes its case, and answers OK.
    keeps_case: bool,
    /// The name a rename reads back instead of the real one.
    rename_reads: Option<Option<String>>,
    /// Its name does not read on its own either.
    name_unread: bool,
    refuse_subscribe: Vec<(String, u16)>,
    never_connects: Vec<(String, u16)>,
    calls: Vec<String>,
    /// The time gone: the waits, and what each read and write takes.
    clock: Duration,
    read_takes: Duration,
    write_takes: Duration,
    repatch: Option<Repatch>,
    /// A second one.
    repatch_too: Option<Repatch>,
    /// A receiver channel refuses its sends of these numbers (from 1).
    busy: Option<((&'static str, u16), std::ops::Range<usize>)>,
    /// What a refused send leaves such a channel on, when not as it was.
    breaks: Option<Option<api::Source>>,
    /// A receiver that does not answer these of its requests (reads and
    /// subscriptions, from 1): each costs a second.
    silent: Option<(&'static str, std::ops::Range<usize>)>,
    /// A send whose reply is lost is read back all the same.
    read_back: bool,
    /// A receiver channel whose sends of these numbers (from 1) are not
    /// answered, though its receiver's reads are.
    mute: Option<((&'static str, u16), std::ops::Range<usize>)>,
}

impl Net {
    fn new() -> Self {
        let mut rx = BTreeMap::new();
        let s = |c: &str| src(c, "mics");
        rx.insert(
            "band".to_string(),
            vec![
                rx_(6, "Vocal mic", s("Vocal mic")),
                rx_(7, "Hand mic", s("Hand mic")),
            ],
        );
        rx.insert("foh".to_string(), vec![rx_(1, "Hand 1", s("Hand mic"))]);
        // The renamed device hears itself: Dante moves that one by itself.
        rx.insert("mics".to_string(), vec![rx_(1, "Loop", s("Vocal mic"))]);
        Net {
            tx: "mics".into(),
            tx_channels: vec!["Vocal mic".into(), "Hand mic".into()],
            rx,
            pending: BTreeMap::new(),
            settle: 2,
            refuse_rename: false,
            refuse_back: false,
            keeps_case: false,
            rename_reads: None,
            name_unread: false,
            refuse_subscribe: Vec::new(),
            never_connects: Vec::new(),
            calls: Vec::new(),
            clock: Duration::ZERO,
            read_takes: Duration::ZERO,
            write_takes: Duration::ZERO,
            repatch: None,
            repatch_too: None,
            busy: None,
            breaks: None,
            silent: None,
            read_back: false,
            mute: None,
        }
    }

    fn plan(&self) -> api::RenamePlan {
        let mut devices: Vec<api::Device> =
            self.rx.keys().map(|n| dev(n, self.read_now(n))).collect();
        devices.push(dev("iem", vec![]));
        let d = api::Devices {
            devices,
            ..api::Devices::default()
        };
        plan(
            &d,
            &[],
            &api::Places::default(),
            api::HistoryKeys::default(),
            &ask("mics", "wireless-mics"),
        )
        .unwrap()
    }

    fn key(&self, device: &str) -> String {
        // The renamed device's RX is kept under its first name.
        if device.eq_ignore_ascii_case(&self.tx) {
            "mics".into()
        } else {
            device.to_ascii_lowercase()
        }
    }

    fn read_now(&self, device: &str) -> Vec<api::RxChannel> {
        let k = self.key(device);
        self.rx[&k]
            .iter()
            .map(|c| {
                let mut c = c.clone();
                let Some(s) = &c.source else {
                    return c;
                };
                let up = s.device.eq_ignore_ascii_case(&self.tx)
                    && self.tx_channels.contains(&s.channel)
                    && !self.never_connects.contains(&(k.clone(), c.channel))
                    && self
                        .pending
                        .get(&(k.clone(), c.channel))
                        .is_none_or(|n| *n == 0);
                let (state, status) = if up {
                    ("connected", "Subscribed (unicast)")
                } else {
                    ("pending", "Unresolved")
                };
                c.state = Some(state.into());
                c.status = Some(status.into());
                c
            })
            .collect()
    }

    /// Whether `device` does not answer the request just noted; the second
    /// it takes to find out is gone.
    fn no_answer(&mut self, device: &str) -> bool {
        let (read, sub) = (format!("read {device}"), format!("subscribe {device} "));
        let of = |c: &&String| **c == read || c.starts_with(&sub);
        let nth = self.calls.iter().filter(of).count();
        let silent = self
            .silent
            .as_ref()
            .is_some_and(|(d, n)| *d == device && n.contains(&nth));
        if silent {
            self.clock += Duration::from_secs(1);
        }
        silent
    }

    /// The re-patch, when its moment is now.
    fn somebody(&mut self) {
        for r in [&self.repatch, &self.repatch_too].into_iter().flatten() {
            r.apply(&self.calls, &mut self.rx);
        }
    }

    fn sources(&self, device: &str) -> Vec<Option<(String, String)>> {
        self.rx[device]
            .iter()
            .map(|c| {
                c.source
                    .as_ref()
                    .map(|s| (s.channel.clone(), s.device.clone()))
            })
            .collect()
    }
}

fn rx_(ch: u16, label: &str, s: Option<api::Source>) -> api::RxChannel {
    rx(ch, label, s, None)
}

impl Dante for Net {
    fn read_rx(&mut self, device: &str) -> Result<Vec<api::RxChannel>, String> {
        self.calls.push(format!("read {device}"));
        self.clock += self.read_takes;
        if self.no_answer(device) {
            return Err("read: 0x1000: no reply within the wait".into());
        }
        let out = self.read_now(device);
        let k = self.key(device);
        for ((d, _), n) in &mut self.pending {
            if *d == k {
                *n = n.saturating_sub(1);
            }
        }
        Ok(out)
    }

    fn rename(&mut self, from: &str, to: &str) -> Sent {
        self.calls.push(format!("rename {from} -> {to}"));
        self.clock += self.write_takes;
        let ok = !self.refuse_rename && !(self.refuse_back && to == "mics");
        let before = Some(self.tx.clone());
        if ok && self.keeps_case && self.tx.eq_ignore_ascii_case(to) {
            self.somebody();
            return Sent {
                result: api::ChangeResult {
                    ok: false,
                    message: format!("the device answered OK but reports {:?} now", self.tx),
                    channel: None,
                },
                back: before.clone(),
                before,
                answered: true,
            };
        }
        if ok {
            let old = std::mem::replace(&mut self.tx, to.to_owned());
            // Its own subscriptions move with it, as Dante devices do.
            for c in self.rx.get_mut("mics").into_iter().flatten() {
                if let Some(s) = c
                    .source
                    .as_mut()
                    .filter(|s| s.device.eq_ignore_ascii_case(&old))
                {
                    to.clone_into(&mut s.device);
                }
            }
        }
        self.somebody();
        let back = self
            .rename_reads
            .clone()
            .unwrap_or_else(|| Some(self.tx.clone()));
        Sent {
            result: api::ChangeResult {
                ok,
                message: if ok {
                    format!("done, read back from the device: {to}")
                } else {
                    "device refused: no".into()
                },
                channel: None,
            },
            before,
            back,
            answered: ok,
        }
    }

    fn name(&mut self, device: &str) -> Option<String> {
        self.calls.push(format!("name {device}"));
        (!self.name_unread).then(|| self.tx.clone())
    }

    fn labels(&mut self) -> Result<Vec<String>, String> {
        unreachable!("a device's name has no temporary one")
    }

    fn subscribe(&mut self, change: &api::SubscriptionChange) -> Subscribed {
        let k = self.key(&change.rx_device);
        let s = change.source.as_ref().unwrap();
        self.calls.push(format!(
            "subscribe {k} {} <- {}@{}",
            change.rx_channel, s.channel, s.device
        ));
        self.clock += self.write_takes;
        let sends = format!("subscribe {k} {} ", change.rx_channel);
        let nth = self.calls.iter().filter(|c| c.starts_with(&sends)).count();
        let mute = self
            .mute
            .as_ref()
            .is_some_and(|((d, ch), n)| *d == k && *ch == change.rx_channel && n.contains(&nth));
        if self.no_answer(&k) || mute {
            let rx = self.rx[&k].iter().find(|c| c.channel == change.rx_channel);
            return Subscribed {
                result: api::ChangeResult {
                    ok: false,
                    message: "device refused: 0x3010: no reply within the wait".into(),
                    channel: rx.filter(|_| self.read_back).cloned(),
                },
                answered: false,
            };
        }
        let busy = self
            .busy
            .as_ref()
            .is_some_and(|((d, ch), n)| *d == k && *ch == change.rx_channel && n.contains(&nth));
        if busy
            || self
                .refuse_subscribe
                .contains(&(k.clone(), change.rx_channel))
        {
            // Refused, and read back: as it was, or on something else.
            let rows = self.rx.get_mut(&k).unwrap();
            let now = rows.iter_mut().find(|c| c.channel == change.rx_channel);
            let now = now.map(|c| {
                if let Some(to) = self.breaks.as_ref().filter(|_| busy) {
                    c.source.clone_from(to);
                }
                c.clone()
            });
            self.somebody();
            return Subscribed {
                result: api::ChangeResult {
                    ok: false,
                    message: "device refused: busy".into(),
                    channel: now,
                },
                answered: true,
            };
        }
        let ch = self
            .rx
            .get_mut(&k)
            .unwrap()
            .iter_mut()
            .find(|c| c.channel == change.rx_channel)
            .unwrap();
        ch.source.clone_from(&change.source);
        self.pending.insert((k, change.rx_channel), self.settle);
        self.somebody();
        Subscribed {
            result: api::ChangeResult {
                ok: true,
                message: "done, read back from the device".into(),
                channel: None,
            },
            answered: true,
        }
    }

    fn wait(&mut self) {
        self.calls.push("wait".into());
        self.clock += SETTLE_EVERY;
        self.somebody();
    }

    fn elapsed(&mut self) -> Duration {
        self.clock
    }
}

fn stored(
    calls: &std::cell::Cell<usize>,
    r: Result<String, String>,
) -> impl FnOnce() -> Result<String, String> + '_ {
    move || {
        calls.set(calls.get() + 1);
        r
    }
}

/// `reads` read-backs at most, both ways ([`Net`] answers at once).
pub fn up_to(reads: u32) -> Waits {
    let limit = SETTLE_EVERY * reads;
    Waits {
        forward: limit,
        back: limit,
        ..WAITS
    }
}

fn whats(r: &api::RenameResult) -> Vec<(String, bool)> {
    r.steps.iter().map(|s| (s.what.clone(), s.ok)).collect()
}

#[test]
fn a_run_renames_resubscribes_reads_back_and_moves_the_stored_names() {
    let mut net = Net::new();
    let p = net.plan();
    assert_eq!(p.subscriptions.len(), 4);
    let n = std::cell::Cell::new(0);
    let r = run(&mut net, &p, up_to(20), stored(&n, Ok("moved".into())));
    assert!(r.ok, "{r:?}");
    assert!(!r.restored);
    assert_eq!(r.name, "wireless-mics");
    assert_eq!(n.get(), 1);
    assert_eq!(net.tx, "wireless-mics");
    for d in ["band", "foh", "mics"] {
        assert!(
            net.sources(d)
                .iter()
                .all(|s| s.as_ref().is_some_and(|(_, dev)| dev == "wireless-mics")),
            "{d}: {:?}",
            net.sources(d)
        );
    }
    // Its own subscription moved by itself: checked, never sent.
    assert!(!net.calls.iter().any(|c| c.starts_with("subscribe mics")));
    assert_eq!(
        net.calls
            .iter()
            .filter(|c| c.starts_with("subscribe"))
            .count(),
        3
    );
    assert!(
        r.rows
            .iter()
            .all(|row| row.ok && row.state.as_deref() == Some("connected"))
    );
    assert_eq!(
        r.rows[0].asked,
        src("Vocal mic", "wireless-mics"),
        "{:?}",
        r.rows[0]
    );
    let w = whats(&r);
    assert_eq!(w.first(), Some(&("rename".to_string(), true)));
    assert_eq!(
        w[w.len() - 2..],
        [("read back".to_string(), true), ("store".to_string(), true)]
    );
    // Read back again while a fresh subscription was still pending.
    assert!(net.calls.contains(&"wait".to_string()));
}

#[test]
fn a_refused_subscription_restores_the_name_and_every_row_sent() {
    let mut net = Net::new();
    net.refuse_subscribe = vec![("band".into(), 7)];
    let p = net.plan();
    let n = std::cell::Cell::new(0);
    let r = run(&mut net, &p, up_to(20), stored(&n, Ok("moved".into())));
    assert!(!r.ok);
    assert!(r.restored);
    assert_eq!(n.get(), 0, "nothing stored");
    assert_eq!(r.name, "mics");
    assert_eq!(net.tx, "mics");
    for d in ["band", "foh", "mics"] {
        assert!(
            net.sources(d)
                .iter()
                .all(|s| s.as_ref().is_some_and(|(_, dev)| dev == "mics")),
            "{d}: {:?}",
            net.sources(d)
        );
    }
    // band 6 went and is sent back. band 7 was refused and foh 1 never sent:
    // both still hear the old name, which is there again.
    let restores: Vec<&String> = net
        .calls
        .iter()
        .skip_while(|c| !c.starts_with("rename wireless-mics -> mics"))
        .filter(|c| c.starts_with("subscribe"))
        .collect();
    assert_eq!(restores, vec!["subscribe band 6 <- Vocal mic@mics"]);
    assert!(!net.calls.iter().any(|c| c.starts_with("subscribe foh")));
    let w = whats(&r);
    assert!(w.contains(&("subscription".to_string(), false)));
    assert!(w.contains(&("restore name".to_string(), true)));
    assert_eq!(w.last(), Some(&("restore read back".to_string(), true)));
    assert!(
        r.rows
            .iter()
            .all(|row| row.ok && row.asked.as_ref().unwrap().device == "mics")
    );
}

#[test]
fn a_connected_input_that_does_not_connect_again_restores_everything() {
    let mut net = Net::new();
    let p = net.plan();
    assert_eq!(p.subscriptions[2].state.as_deref(), Some("connected"));
    net.never_connects = vec![("foh".into(), 1)];
    let n = std::cell::Cell::new(0);
    let r = run(&mut net, &p, up_to(5), stored(&n, Ok("moved".into())));
    assert!(!r.ok && r.restored);
    assert_eq!(n.get(), 0);
    assert_eq!(net.tx, "mics");
    let failed = r.steps.iter().find(|s| !s.ok).unwrap();
    assert_eq!(failed.what, "read back");
    assert!(
        failed.message.contains("foh 1 · Hand 1 (Unresolved)"),
        "{}",
        failed.message
    );
    // Read back at most 5 times, then the restore.
    assert_eq!(
        net.calls
            .iter()
            .take_while(|c| !c.starts_with("rename wireless-mics"))
            .filter(|c| c.as_str() == "read foh")
            .count(),
        1 + 5
    );
    assert!(
        net.sources("foh")[0]
            .as_ref()
            .is_some_and(|(_, d)| d == "mics")
    );
    // foh never connects (stand-in): the restore says so honestly.
    assert_eq!(r.steps.last().unwrap().what, "restore read back");
    assert!(!r.steps.last().unwrap().ok);
}

/// The waits of a run before and after its rename back.
fn waits(net: &Net) -> (usize, usize) {
    let back = net
        .calls
        .iter()
        .position(|c| c.starts_with("rename wireless-mics"))
        .unwrap_or(net.calls.len());
    let n = |calls: &[String]| calls.iter().filter(|c| *c == "wait").count();
    (n(&net.calls[..back]), n(&net.calls[back..]))
}

#[test]
fn a_receiver_that_connects_after_46_s_is_waited_for_and_no_longer() {
    // Measured at SNV, 20.12.2026 (dstack #637): a receiver that misses a
    // late answer asks again every 10 s.
    let mut net = Net::new();
    net.settle = 46;
    let p = net.plan();
    let r = run(&mut net, &p, WAITS, || Ok(String::new()));
    assert!(r.ok, "{r:?}");
    assert_eq!(waits(&net), (46, 0));
}

#[test]
fn a_receiver_that_never_connects_is_waited_for_50_s_and_after_the_restore_20_s() {
    let mut net = Net::new();
    let p = net.plan();
    net.never_connects = vec![("foh".into(), 1)];
    let r = run(&mut net, &p, WAITS, || Ok(String::new()));
    assert!(!r.ok && r.restored, "{r:?}");
    // The last read is at the limit, not past it.
    assert_eq!(waits(&net), (49, 19));
}

#[test]
fn an_input_somebody_re_patches_during_the_wait_is_left_and_no_longer_waited_for() {
    {
        let (to, now) = (src("Click", "player"), "Click at player");
        let mut net = Net::new();
        let p = net.plan();
        // foh 1 would never connect: without the re-patch the run waits.
        net.never_connects = vec![("foh".into(), 1)];
        net.repatch = Some(Repatch {
            at: "wait",
            nth: 4,
            row: ("foh", 1),
            to: to.clone(),
        });
        let n = std::cell::Cell::new(0);
        let r = run(&mut net, &p, WAITS, stored(&n, Ok("moved".into())));
        assert!(r.ok && !r.restored, "{r:?}");
        assert_eq!((r.name.as_str(), n.get()), ("wireless-mics", 1));
        assert_eq!(waits(&net), (4, 0));
        // Nothing more is sent to it, and it is said, not counted.
        assert_eq!(net.rx["foh"][0].source, to);
        let left: Vec<&api::RenameStep> = r.steps.iter().filter(|s| s.what == "left").collect();
        assert_eq!(left.len(), 1, "{:?}", r.steps);
        assert!(left[0].ok);
        assert_eq!(
            left[0].message,
            format!("foh 1 · Hand 1: re-patched meanwhile (now {now}), left as it is")
        );
        assert_eq!(r.rows.len(), 3);
        assert!(r.rows.iter().all(|x| x.ok && x.rx_device != "foh"));
        let back = r.steps.iter().find(|s| s.what == "read back").unwrap();
        assert_eq!(back.message, "3 subscription(s) at wireless-mics");
        // The Changes entry says it too.
        let file = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        let changes = Changes::new(file.to_path_buf());
        let what = Subject::Device {
            old: "mics".into(),
            new: "wireless-mics".into(),
        };
        log(&changes, "op", &what, &p, &r);
        let entry = &changes.list().unwrap()[0];
        assert!(
            entry
                .message
                .starts_with("renamed; 3 subscription(s) at wireless-mics read back; "),
            "{entry:?}"
        );
        assert!(entry.message.ends_with(&left[0].message), "{entry:?}");
    }
}

#[test]
fn an_input_taken_off_after_the_run_sent_it_is_sent_again() {
    // Nothing tells it from a failed send that cleared it, so it is the
    // run's. One it has not sent yet is somebody's, and stays off.
    for (nth, stays) in [(1, false), (3, true)] {
        let mut net = Net::new();
        let p = net.plan();
        net.repatch = Some(Repatch {
            at: if stays { "rename" } else { "wait" },
            nth: if stays { 2 } else { nth },
            row: ("foh", 1),
            to: None,
        });
        if stays {
            net.refuse_subscribe = vec![("band".into(), 6)];
        }
        let r = run(&mut net, &p, WAITS, || Ok(String::new()));
        assert_eq!(r.ok, !stays, "{r:?}");
        assert!(says_all_is_well(&r), "{:?}", r.steps);
        let on = (!stays).then(|| ("Hand mic".into(), "wireless-mics".into()));
        assert_eq!(net.sources("foh")[0], on);
        let left = r.steps.iter().find(|s| s.what == "left");
        assert_eq!(
            left.map(|s| s.message.as_str()),
            stays.then_some(
                "foh 1 · Hand 1: re-patched meanwhile (now no subscription), left as it is"
            )
        );
    }
}

#[test]
fn a_restore_leaves_an_input_somebody_re_patched_meanwhile() {
    // During the wait (said once), and just before the rows go back.
    for (at, nth) in [("wait", 1), ("rename", 2)] {
        // The rename back goes through, or the device keeps the new name.
        for refuse_back in [false, true] {
            let mut net = Net::new();
            net.refuse_back = refuse_back;
            let p = net.plan();
            net.repatch = Some(Repatch {
                at,
                nth,
                row: ("foh", 1),
                to: src("Click", "player"),
            });
            let r = run(&mut net, &p, WAITS, || Err("disk full".into()));
            assert!(!r.ok && r.restored && r.kept_new == refuse_back, "{r:?}");
            assert_eq!(
                net.sources("foh")[0],
                Some(("Click".into(), "player".into())),
                "{at}"
            );
            let n = r.steps.iter().filter(|s| s.what == "left").count();
            assert_eq!(n, 1, "{:?}", r.steps);
            // The others are all there, with nothing to wait for but them.
            let last = r.steps.last().unwrap();
            assert!(last.ok, "{last:?}");
            assert_eq!(r.rows.len(), 3);
            assert!(waits(&net).1 <= 3, "{:?}", waits(&net));
        }
    }
}

#[test]
fn an_input_re_patched_to_another_channel_of_the_renamed_device_follows_its_name() {
    // While the run waits on the new name somebody patches foh 1 to another
    // channel of the device, under the name it had (an older page).
    let mut net = Net::new();
    let p = net.plan();
    net.repatch = Some(Repatch {
        at: "wait",
        nth: 1,
        row: ("foh", 1),
        to: src("Vocal mic", "mics"),
    });
    let r = run(&mut net, &p, WAITS, || Ok("moved".into()));
    assert!(r.ok, "{r:?}");
    assert_eq!(
        net.sources("foh")[0],
        Some(("Vocal mic".into(), "wireless-mics".into()))
    );
    assert!(!r.steps.iter().any(|s| s.what == "left"), "{:?}", r.steps);
    assert!(
        r.steps.iter().any(|s| s.what == "subscription"
            && s.message == "foh 1 · Hand 1: Vocal mic at wireless-mics"),
        "{:?}",
        r.steps
    );
    let row = r.rows.iter().find(|x| x.rx_device == "foh").unwrap();
    assert_eq!(row.asked, src("Vocal mic", "wireless-mics"));

    // And the reverse: patched to it under the new name, the run restores.
    for (at, nth) in [("wait", 1), ("rename", 2)] {
        let mut net = Net::new();
        let p = net.plan();
        net.repatch = Some(Repatch {
            at,
            nth,
            row: ("foh", 1),
            to: src("Vocal mic", "wireless-mics"),
        });
        let r = run(&mut net, &p, WAITS, || Err("disk full".into()));
        assert!(!r.ok && r.restored && !r.kept_new, "{r:?}");
        assert_eq!(
            net.sources("foh")[0],
            Some(("Vocal mic".into(), "mics".into())),
            "{at}"
        );
        assert!(r.steps.last().unwrap().ok, "{:?}", r.steps);
    }
}

#[test]
fn an_input_the_run_never_reached_is_not_left_on_the_new_name() {
    // band 6 is refused, so foh 1 is never sent; somebody patches it to the
    // new name before the old one is back.
    let mut net = Net::new();
    net.refuse_subscribe = vec![("band".into(), 6)];
    let p = net.plan();
    net.repatch = Some(Repatch {
        at: "rename",
        nth: 2,
        row: ("foh", 1),
        to: src("Hand mic", "wireless-mics"),
    });
    let r = run(&mut net, &p, WAITS, || Ok(String::new()));
    assert!(!r.ok && r.restored && !r.kept_new, "{r:?}");
    assert_eq!(
        net.sources("foh")[0],
        Some(("Hand mic".into(), "mics".into()))
    );
}

#[test]
fn a_channel_somebody_chose_meanwhile_need_not_connect() {
    // The device has no such channel: that is theirs, not the run's.
    let mut net = Net::new();
    let p = net.plan();
    net.repatch = Some(Repatch {
        at: "wait",
        nth: 1,
        row: ("foh", 1),
        to: src("No such", "mics"),
    });
    let r = run(&mut net, &p, WAITS, || Ok(String::new()));
    assert!(r.ok, "{r:?}");
    assert_eq!(
        net.sources("foh")[0],
        Some(("No such".into(), "wireless-mics".into()))
    );
    assert!(waits(&net).0 < 5, "{:?}", waits(&net));
}

#[test]
fn what_the_last_look_sends_is_looked_at_once_more() {
    // One look is all the time there is: foh 1, never reached, was patched
    // to the new name before the old one was back.
    let dead = src("Hand mic", "wireless-mics");
    let mut net = Net::new();
    net.settle = 0;
    net.refuse_subscribe = vec![("band".into(), 6)];
    let p = net.plan();
    net.repatch = Some(Repatch {
        at: "rename",
        nth: 2,
        row: ("foh", 1),
        to: dead.clone(),
    });
    let r = run(&mut net, &p, up_to(1), || Ok(String::new()));
    assert!(says_all_is_well(&r) && !r.ok, "{:?}", r.steps);
    let foh = r.rows.iter().find(|x| x.rx_device == "foh").unwrap();
    assert_eq!((foh.ok, &foh.after), (true, &src("Hand mic", "mics")));

    // And band 7 is patched so just before that look, which sends nothing
    // more: it is said.
    let mut net = Net::new();
    net.settle = 0;
    net.refuse_subscribe = vec![("band".into(), 6)];
    let p = net.plan();
    let (at, nth) = ("rename", 2);
    net.repatch = Some(Repatch {
        at,
        nth,
        row: ("foh", 1),
        to: dead.clone(),
    });
    net.repatch_too = Some(Repatch {
        at: "wait",
        nth: 1,
        row: ("band", 7),
        to: dead,
    });
    let r = run(&mut net, &p, up_to(1), || Ok(String::new()));
    assert!(!says_all_is_well(&r), "{:?}", r.steps);
    assert!(
        r.steps.last().unwrap().message.contains("band 7"),
        "{:?}",
        r.steps
    );
}

#[test]
fn an_input_a_failed_send_cleared_is_put_back_and_one_on_another_source_is_somebodys() {
    // band 7's send fails and leaves it on nothing: the run did that.
    let mut net = Net::new();
    let p = net.plan();
    net.busy = Some((("band", 7), 1..2));
    net.breaks = Some(None);
    let r = run(&mut net, &p, up_to(6), || Ok(String::new()));
    assert!(!r.ok && says_all_is_well(&r), "{:?}", r.steps);
    assert_eq!(
        net.sources("band")[1],
        Some(("Hand mic".into(), "mics".into()))
    );
    assert!(!r.steps.iter().any(|s| s.what == "left"), "{:?}", r.steps);
    // On a source the run never asked for it is somebody's, and said.
    let mut net = Net::new();
    let p = net.plan();
    net.busy = Some((("band", 7), 1..2));
    net.breaks = Some(src("Click", "player"));
    let r = run(&mut net, &p, up_to(6), || Ok(String::new()));
    assert!(!r.ok && r.restored, "{r:?}");
    assert_eq!(
        net.sources("band")[1],
        Some(("Click".into(), "player".into()))
    );
    assert!(
        r.steps
            .iter()
            .any(|s| s.what == "left" && s.message.starts_with("band 7 · Hand mic: ")),
        "{:?}",
        r.steps
    );
}

#[test]
fn an_input_a_failed_send_cleared_goes_back_to_the_channel_somebody_chose_for_it() {
    // During the wait band 7 is patched to another channel of the device,
    // and carried with it. The first send back is refused and clears it.
    let mut net = Net::new();
    let p = net.plan();
    net.repatch = Some(Repatch {
        at: "wait",
        nth: 1,
        row: ("band", 7),
        to: src("Vocal mic", "mics"),
    });
    net.busy = Some((("band", 7), 3..4));
    net.breaks = Some(None);
    let r = run(&mut net, &p, up_to(6), || Err("disk full".into()));
    assert!(!r.ok && says_all_is_well(&r), "{:?}", r.steps);
    assert_eq!(
        net.sources("band")[1],
        Some(("Vocal mic".into(), "mics".into())),
        "{:?}",
        net.calls
    );
}

#[test]
fn a_receiver_that_refuses_a_row_once_is_sent_it_again_and_no_more_than_that() {
    // The first send back to the old name is refused: it was busy.
    let mut net = Net::new();
    let p = net.plan();
    net.busy = Some((("band", 6), 2..3));
    let r = run(&mut net, &p, up_to(6), || Err("disk full".into()));
    assert!(!r.ok && says_all_is_well(&r), "{:?}", r.steps);
    assert_eq!(on_a_dead_name(&net, &p), Vec::<String>::new());
    // It goes on refusing: twice is all, and the step says why.
    let mut net = Net::new();
    let p = net.plan();
    net.busy = Some((("band", 6), 2..usize::MAX));
    let r = run(&mut net, &p, up_to(6), || Err("disk full".into()));
    let sends = net
        .calls
        .iter()
        .filter(|c| c.starts_with("subscribe band 6 "))
        .count();
    assert_eq!(sends, 1 + 2, "{:?}", net.calls);
    let last = r.steps.last().unwrap();
    assert_eq!(
        (last.ok, last.message.as_str()),
        (
            false,
            "not back at mics: band 6 · Vocal mic (device refused: busy)"
        )
    );
}

/// The planned inputs that hear a name of the device that it has no more.
fn on_a_dead_name(net: &Net, p: &api::RenamePlan) -> Vec<String> {
    p.subscriptions
        .iter()
        .filter_map(|r| {
            let rows = &net.rx[&net.key(&r.rx_device)];
            let now = rows.iter().find(|c| c.channel == r.rx_channel)?;
            let s = now.source.as_ref()?;
            let dead = [&p.device, &p.name].contains(&&s.device) && s.device != net.tx;
            dead.then(|| format!("{} {} on {s:?}", r.rx_device, r.rx_channel))
        })
        .collect()
}

/// Whether a run says that all is well: done, or all of it put back.
pub fn says_all_is_well(r: &api::RenameResult) -> bool {
    let mut back = r.steps.iter().filter(|s| s.what.starts_with("restore"));
    r.ok || r.restored && back.all(|s| s.ok)
}

/// A kind of run: its name, what the stand-in does, and whether the stored
/// names move.
type Mode = (&'static str, fn(&mut Net), bool);

#[test]
fn no_run_says_all_is_well_with_a_planned_input_on_a_name_it_made_dead() {
    // Somebody re-patches each planned input, to each kind of source, at
    // each moment of each kind of run.
    let modes: [Mode; 6] = [
        ("goes through", |_| {}, true),
        ("store fails", |_| {}, false),
        ("store fails, name kept", |n| n.refuse_back = true, false),
        (
            "an input refused",
            |n| n.refuse_subscribe = vec![("band".into(), 7)],
            true,
        ),
        (
            "an input refused, name kept",
            |n| {
                n.refuse_subscribe = vec![("band".into(), 7)];
                n.refuse_back = true;
            },
            true,
        ),
        (
            "an input never connects",
            |n| n.never_connects = vec![("foh".into(), 1)],
            true,
        ),
    ];
    let targets = [
        src("Vocal mic", "mics"),
        src("Hand mic", "mics"),
        src("Vocal mic", "wireless-mics"),
        src("Hand mic", "wireless-mics"),
        src("Click", "player"),
        None,
    ];
    for (mode, set, stores) in modes {
        for (at, nth) in ["rename", "subscribe", "wait"]
            .into_iter()
            .flat_map(|at| (1..=4).map(move |n| (at, n)))
        {
            for row in [("band", 6), ("band", 7), ("foh", 1), ("mics", 1)] {
                for to in &targets {
                    let mut net = Net::new();
                    let p = net.plan();
                    set(&mut net);
                    net.repatch = Some(Repatch {
                        at,
                        nth,
                        row,
                        to: to.clone(),
                    });
                    let r = run(&mut net, &p, up_to(6), || {
                        if stores {
                            Ok(String::new())
                        } else {
                            Err("disk full".into())
                        }
                    });
                    let case = format!("{mode}: {row:?} to {to:?} at {at} {nth}: {r:#?}");
                    let dead = on_a_dead_name(&net, &p);
                    assert!(dead.is_empty() || !says_all_is_well(&r), "{dead:?} {case}");
                    // Where every receiver takes what it is sent, none is.
                    if !mode.contains("refused") {
                        assert!(dead.is_empty(), "{dead:?} {case}");
                    }
                    // Another source somebody chose is never written over.
                    let came = net.calls.iter().filter(|c| c.starts_with(at)).count() >= nth;
                    if came && to.as_ref().is_some_and(|s| s.device == "player") {
                        let rows = &net.rx[row.0];
                        let now = rows.iter().find(|c| c.channel == row.1).unwrap();
                        assert_eq!(now.source, *to, "{case}");
                    }
                }
            }
        }
    }
}

#[test]
fn a_receiver_that_goes_off_costs_one_timeout_a_look_not_one_per_row() {
    // band is read and sent for its two rows and read back once. Then its
    // first read in the restore is lost, or the one just before its first
    // row is sent, or that send (and its read-back, or not).
    for (from, reads, sends) in [(6, 1, 0), (7, 2, 0), (8, 2, 1)] {
        for read_back in [false, true] {
            let mut net = Net::new();
            net.settle = 0;
            net.read_back = read_back;
            let p = net.plan();
            net.silent = Some(("band", from..usize::MAX));
            let r = run(&mut net, &p, up_to(1), || Err("disk full".into()));
            let look: Vec<&String> = net
                .calls
                .iter()
                .skip_while(|c| !c.starts_with("rename wireless-mics"))
                .take_while(|c| *c != "wait")
                .collect();
            let n = |what: &str| look.iter().filter(|c| c.starts_with(what)).count();
            assert_eq!(
                (n("read band"), n("subscribe band")),
                (reads, sends),
                "{from}: {look:?}"
            );
            // Both rows are named: they were not read in the last look.
            let last = r.steps.last().unwrap();
            assert!(!last.ok && r.restored, "{r:?}");
            for row in ["band 6 · Vocal mic (", "band 7 · Hand mic ("] {
                assert!(last.message.contains(row), "{last:?}");
            }
        }
    }
}

#[test]
fn an_input_whose_sends_are_never_answered_does_not_keep_the_next_from_its_turn() {
    // band answers its reads, but no send to its RX 6 in the restore: that
    // one is tried twice, and band 7 goes first the second time (there is
    // no third).
    for read_back in [false, true] {
        let mut net = Net::new();
        net.settle = 0;
        net.mute = Some((("band", 6), 2..usize::MAX));
        net.read_back = read_back;
        let p = net.plan();
        let r = run(&mut net, &p, up_to(2), || Err("disk full".into()));
        assert_eq!(
            net.sources("band"),
            [
                Some(("Vocal mic".into(), "wireless-mics".into())),
                Some(("Hand mic".into(), "mics".into())),
            ]
        );
        let sends = net
            .calls
            .iter()
            .filter(|c| c.starts_with("subscribe band 6 "))
            .count();
        assert_eq!(sends, 1 + 2, "{:?}", net.calls);
        let last = r.steps.last().unwrap();
        assert!(!last.ok, "{last:?}");
        assert!(last.message.contains("band 6 · Vocal mic ("), "{last:?}");
        assert!(!last.message.contains("band 7"), "{last:?}");
    }
}

#[test]
fn one_lost_reply_on_the_way_does_not_keep_a_receiver_from_the_restore() {
    // band took its first row and did not answer the read for its second;
    // it answers again by then, and the first goes back.
    let mut net = Net::new();
    let p = net.plan();
    net.silent = Some(("band", 3..4));
    let r = run(&mut net, &p, up_to(20), || Ok(String::new()));
    assert!(!r.ok && r.restored, "{r:?}");
    assert!(
        net.calls
            .contains(&"subscribe band 6 <- Vocal mic@wireless-mics".to_string())
    );
    assert_eq!(
        net.sources("band")[0],
        Some(("Vocal mic".into(), "mics".into()))
    );
    let last = r.steps.last().unwrap();
    assert!(last.ok, "{last:?}");
}

#[test]
fn a_receiver_that_answers_again_is_sent_its_rows_once_more() {
    // band: a read and a send for each of its two rows, one read-back, then
    // the restore's first read is lost. Its rows go back all the same.
    let mut net = Net::new();
    net.settle = 0;
    let p = net.plan();
    net.silent = Some(("band", 6..7));
    let r = run(&mut net, &p, up_to(6), || Err("disk full".into()));
    assert!(!r.ok && r.restored && !r.kept_new, "{r:?}");
    assert_eq!(on_a_dead_name(&net, &p), Vec::<String>::new());
    assert!(says_all_is_well(&r), "{:?}", r.steps);
    assert_eq!(r.rows.len(), 4);

    // The device keeps the new name: band's rows, never sent, follow it.
    let mut net = Net::new();
    net.settle = 0;
    net.refuse_back = true;
    let p = net.plan();
    net.silent = Some(("band", 1..3));
    let r = run(&mut net, &p, up_to(6), || Ok(String::new()));
    assert!(!r.ok && r.restored && r.kept_new, "{r:?}");
    assert_eq!(on_a_dead_name(&net, &p), Vec::<String>::new());
    let failed: Vec<&str> = r
        .steps
        .iter()
        .filter(|s| s.what.starts_with("restore") && !s.ok)
        .map(|s| s.what.as_str())
        .collect();
    assert_eq!(failed, ["restore name"], "{:?}", r.steps);

    // On the way there: an input patched back to the old name during the
    // wait is sent again, and one of those requests is lost. When that was
    // its second send, the run puts everything back instead.
    for lost in 7..10 {
        let mut net = Net::new();
        net.settle = 1;
        let p = net.plan();
        net.repatch = Some(Repatch {
            at: "wait",
            nth: 1,
            row: ("band", 6),
            to: src("Hand mic", "mics"),
        });
        net.silent = Some(("band", lost..lost + 1));
        let r = run(&mut net, &p, up_to(20), || Ok(String::new()));
        assert_eq!(r.ok, lost != 8, "{lost}: {r:?}");
        assert!(says_all_is_well(&r), "{lost}: {:?}", r.steps);
        assert_eq!(on_a_dead_name(&net, &p), Vec::<String>::new());
    }
}

#[test]
fn a_restore_is_not_well_before_every_planned_input_was_read() {
    // band 6 is refused, so foh 1 is never sent; somebody patches it to the
    // new name before the old one is back, and foh does not answer then.
    // It answers again: foh 1 goes back. It stays off: the step names it,
    // though the run never sent it anything.
    for (until, well) in [(3, true), (usize::MAX, false)] {
        let mut net = Net::new();
        net.refuse_subscribe = vec![("band".into(), 6)];
        let p = net.plan();
        net.repatch = Some(Repatch {
            at: "rename",
            nth: 2,
            row: ("foh", 1),
            to: src("Hand mic", "wireless-mics"),
        });
        net.silent = Some(("foh", 1..until));
        let r = run(&mut net, &p, up_to(12), || Ok(String::new()));
        assert!(!r.ok && r.restored, "{r:?}");
        assert_eq!(says_all_is_well(&r), well, "{:?}", r.steps);
        assert_eq!(on_a_dead_name(&net, &p).is_empty(), well);
        let last = r.steps.last().unwrap();
        assert_eq!(
            last.message.contains("foh 1 · Hand 1 (not read back: "),
            !well
        );
    }
}

#[test]
fn a_receiver_that_stays_off_costs_one_timeout_each_time_it_is_looked_at() {
    let mut net = Net::new();
    net.settle = 0;
    let p = net.plan();
    net.silent = Some(("band", 6..usize::MAX));
    let r = run(&mut net, &p, up_to(8), || Err("disk full".into()));
    assert!(!r.ok && r.restored && !says_all_is_well(&r), "{r:?}");
    let back: Vec<&String> = net
        .calls
        .iter()
        .skip_while(|c| !c.starts_with("rename wireless-mics"))
        .collect();
    let n = |what: &str| back.iter().filter(|c| c.starts_with(what)).count();
    // Once each look.
    assert_eq!(n("read band"), 1 + n("wait"), "{back:?}");
    assert_eq!(n("subscribe band"), 0);
}

#[test]
fn however_long_the_steps_took_the_receivers_get_20_s_and_after_a_restore_10_s() {
    // 60 s of steps (many rows): nothing is left of the request for a
    // wait, yet a good rename must not be put back for that.
    let mut net = Net::new();
    net.write_takes = Duration::from_secs(15);
    net.settle = 15;
    let p = net.plan();
    let r = run(&mut net, &p, WAITS, || Ok(String::new()));
    assert!(r.ok, "{r:?}");
    assert_eq!(waits(&net), (15, 0));
    // And a receiver that never connects is put back after them.
    let mut net = Net::new();
    net.write_takes = Duration::from_secs(15);
    let p = net.plan();
    net.never_connects = vec![("foh".into(), 1)];
    let r = run(&mut net, &p, WAITS, || Ok(String::new()));
    assert!(!r.ok && r.restored, "{r:?}");
    assert_eq!(waits(&net), (19, 9));
}

#[test]
fn slow_steps_shorten_the_wait_on_the_new_name_and_leave_the_restore_its_20_s() {
    // 20 s of steps (the rename and three receivers, 5 s each): as long
    // again for the way back, so 35 s are left for the wait there.
    let mut net = Net::new();
    net.write_takes = Duration::from_secs(5);
    let p = net.plan();
    net.never_connects = vec![("foh".into(), 1)];
    let r = run(&mut net, &p, WAITS, || Ok(String::new()));
    assert!(!r.ok && r.restored, "{r:?}");
    assert_eq!(waits(&net), (34, 19));
    assert_eq!(net.clock, Duration::from_secs(20 + 34 + 20 + 19));
}

#[test]
fn a_run_with_slow_steps_still_ends_within_the_100_s_of_a_request() {
    let s = Duration::from_secs;
    // What each read and each write takes: a site that answers slowly, and
    // receivers that answer only at the end of a read's one second.
    for (read, write) in [(s(0), s(5)), (s(1), s(1)), (s(1), s(3)), (s(2), s(2))] {
        let mut net = Net::new();
        net.read_takes = read;
        net.write_takes = write;
        let p = net.plan();
        net.never_connects = vec![("foh".into(), 1)];
        let r = run(&mut net, &p, WAITS, || Ok(String::new()));
        assert!(!r.ok && r.restored, "{r:?}");
        assert_eq!(net.tx, "mics");
        // No look is begun that would end after the request's time.
        let clock = net.clock;
        assert!(clock <= WAITS.request, "{read:?}, {write:?}: {clock:?}");
        // The wait is what gets shorter, on the way there.
        let (there, back) = waits(&net);
        assert!(
            there > 0 && back > 0,
            "{read:?}, {write:?}: {there}, {back}"
        );
    }
}

#[test]
fn a_failed_store_restores_the_dante_side() {
    let mut net = Net::new();
    let p = net.plan();
    let r = run(&mut net, &p, up_to(20), || Err("disk full".into()));
    assert!(!r.ok && r.restored);
    assert_eq!(net.tx, "mics");
    assert_eq!(
        r.steps.iter().find(|s| !s.ok).unwrap().message,
        "the stored names did not move: disk full"
    );
    assert_eq!(
        net.calls
            .iter()
            .skip_while(|c| !c.starts_with("rename wireless-mics -> mics"))
            .filter(|c| c.starts_with("subscribe"))
            .count(),
        3
    );
}

#[test]
fn a_refused_rename_that_reads_back_the_old_name_changes_nothing_more() {
    let mut net = Net::new();
    net.refuse_rename = true;
    let p = net.plan();
    let n = std::cell::Cell::new(0);
    let r = run(&mut net, &p, up_to(20), stored(&n, Ok("moved".into())));
    assert!(!r.ok && !r.restored);
    assert_eq!(n.get(), 0);
    assert_eq!(net.calls, vec!["rename mics -> wireless-mics"]);
}

#[test]
fn a_rename_whose_name_was_not_read_back_is_put_back_anyway() {
    let mut net = Net::new();
    net.rename_reads = Some(None);
    net.refuse_rename = true;
    let p = net.plan();
    let r = run(&mut net, &p, up_to(3), || Ok(String::new()));
    assert!(!r.ok && r.restored);
    assert_eq!(net.calls[0], "rename mics -> wireless-mics");
    assert!(
        net.calls
            .contains(&"rename wireless-mics -> mics".to_string())
    );
    assert!(!net.calls.iter().any(|c| c.starts_with("subscribe")));
}

#[test]
fn a_row_changed_since_the_plan_is_not_sent_and_stops_the_run() {
    let mut net = Net::new();
    let p = net.plan();
    // Someone re-patched foh 1 between the plan and the run.
    net.rx.get_mut("foh").unwrap()[0].source = src("Click", "player");
    let r = run(&mut net, &p, up_to(5), || Ok(String::new()));
    assert!(!r.ok && r.restored);
    let failed = r.steps.iter().find(|s| !s.ok).unwrap();
    assert!(
        failed
            .message
            .contains("changed since the plan (now Click at player)"),
        "{}",
        failed.message
    );
    // Its new source is left alone, and the restore checks only what it
    // put back: band 6 and 7, and the device's own row.
    assert_eq!(
        net.sources("foh")[0],
        Some(("Click".into(), "player".into()))
    );
    let last = r.steps.last().unwrap();
    assert_eq!(
        (last.what.as_str(), last.ok),
        ("restore read back", true),
        "{last:?}"
    );
    assert_eq!(r.rows.len(), 3, "{:?}", r.rows);
    assert!(!r.rows.iter().any(|row| row.rx_device == "foh"));
}

#[test]
fn a_rename_back_that_fails_leaves_every_input_on_the_new_name() {
    let mut net = Net::new();
    net.refuse_back = true;
    let p = net.plan();
    // Everything on the Dante side went; the stored names did not.
    let r = run(&mut net, &p, up_to(5), || Err("disk full".into()));
    assert!(!r.ok && r.restored && r.kept_new);
    assert_eq!(net.tx, "wireless-mics");
    assert_eq!(r.name, "wireless-mics");
    // No receiver is sent back to a name nobody has.
    assert!(
        !net.calls
            .iter()
            .skip_while(|c| !c.starts_with("rename wireless-mics -> mics"))
            .any(|c| c.starts_with("subscribe") && c.ends_with("@mics")),
        "{:?}",
        net.calls
    );
    for d in ["band", "foh", "mics"] {
        assert!(
            net.sources(d)
                .iter()
                .all(|s| s.as_ref().is_some_and(|(_, dev)| dev == "wireless-mics")),
            "{d}: {:?}",
            net.sources(d)
        );
    }
    let w = whats(&r);
    assert!(w.contains(&("restore name".to_string(), false)));
    // Their move was what failed: the step says where they stay.
    let st = r.steps.iter().find(|s| s.what == "restore store").unwrap();
    assert!(!st.ok);
    assert!(
        st.message
            .starts_with("place, scenes and history stay under mics"),
        "{}",
        st.message
    );
    let last = r.steps.last().unwrap();
    assert_eq!(
        (last.what.as_str(), last.ok),
        ("restore read back", true),
        "{last:?}"
    );
    assert_eq!(
        last.message,
        "4 subscription(s) at wireless-mics, the name was not put back"
    );
    assert!(
        r.rows
            .iter()
            .all(|row| row.ok && row.asked.as_ref().unwrap().device == "wireless-mics")
    );
}

#[test]
fn a_rename_back_that_fails_part_way_moves_the_rest_on_to_the_new_name() {
    let mut net = Net::new();
    net.refuse_back = true;
    // foh 1 is refused once on the way: band 6 and 7 are at the new name.
    net.refuse_subscribe = vec![("foh".into(), 1)];
    let p = net.plan();
    let r = run(&mut net, &p, up_to(5), || Ok(String::new()));
    assert!(!r.ok && r.restored);
    assert_eq!(net.tx, "wireless-mics");
    // band stays at the new name; foh, refused again, is said so.
    assert!(
        net.sources("band")
            .iter()
            .all(|s| s.as_ref().is_some_and(|(_, dev)| dev == "wireless-mics"))
    );
    let last = r.steps.last().unwrap();
    assert!(!last.ok && last.message.contains("foh 1"), "{last:?}");
}

#[test]
fn a_rename_back_that_fails_early_carries_the_rows_not_reached_and_the_stored_names() {
    let mut net = Net::new();
    net.refuse_back = true;
    // band 6 is refused on the way: nothing else was reached.
    net.refuse_subscribe = vec![("band".into(), 6)];
    let p = net.plan();
    let n = std::cell::Cell::new(0);
    let r = run(&mut net, &p, up_to(5), stored(&n, Ok("moved".into())));
    assert!(!r.ok && r.restored && r.kept_new);
    assert_eq!(r.name, "wireless-mics");
    // The rows the run never reached go on to the new name.
    assert_eq!(
        net.sources("band")[1],
        Some(("Hand mic".into(), "wireless-mics".into()))
    );
    assert_eq!(
        net.sources("foh")[0],
        Some(("Hand mic".into(), "wireless-mics".into()))
    );
    for (d, ch) in [("band", 7), ("foh", 1)] {
        let row = r
            .rows
            .iter()
            .find(|x| x.rx_device == d && x.rx_channel == ch)
            .unwrap();
        assert!(row.ok, "{row:?}");
    }
    // And so do the stored names, once.
    assert_eq!(n.get(), 1);
    let st = r.steps.iter().find(|s| s.what == "restore store").unwrap();
    assert!(st.ok, "{st:?}");
    // band 6, refused again, is said so and read back as not there.
    let last = r.steps.last().unwrap();
    assert!(!last.ok);
    assert!(
        last.message
            .starts_with("not at wireless-mics, the name was not put back: band 6"),
        "{}",
        last.message
    );
}

#[test]
fn a_case_only_rename_answered_with_an_error_but_taken_is_not_called_unchanged() {
    let mut net = Net::new();
    net.refuse_rename = true;
    // The device took the new case and still answered with an error.
    net.rename_reads = Some(Some("Mics".into()));
    let mut p = net.plan();
    p.name = "Mics".into();
    let n = std::cell::Cell::new(0);
    let r = run(&mut net, &p, up_to(3), stored(&n, Ok("moved".into())));
    assert!(!r.ok);
    assert!(r.restored && r.kept_new, "{r:?}");
    assert_eq!(r.name, "Mics");
    // "Mics" is the new name, not the old one: the stored names follow it.
    assert_eq!(n.get(), 1);
    assert!(r.steps.iter().any(|s| s.what == "restore store" && s.ok));
    assert_eq!(
        r.steps.last().unwrap().message,
        "4 subscription(s) at Mics, the name was not put back"
    );
}

#[test]
fn a_device_name_the_device_keeps_in_its_case_gets_no_temporary_one() {
    // A label goes through a temporary one (`channel/tests.rs`); a device
    // under another name would lose every flow it sends.
    let mut net = Net::new();
    net.keeps_case = true;
    let mut p = net.plan();
    p.name = "Mics".into();
    let r = run(&mut net, &p, up_to(3), || Ok(String::new()));
    assert!(!r.ok && !r.restored, "{r:?}");
    assert_eq!(r.name, "mics");
    assert_eq!(net.calls, ["rename mics -> Mics"]);
}

#[test]
fn a_store_that_fails_in_the_roll_forward_says_where_the_names_stay() {
    let mut net = Net::new();
    net.refuse_back = true;
    net.refuse_subscribe = vec![("band".into(), 6)];
    let p = net.plan();
    let r = run(&mut net, &p, up_to(3), || Err("disk full".into()));
    assert!(!r.ok && r.restored && r.kept_new);
    let st = r.steps.iter().find(|s| s.what == "restore store").unwrap();
    assert!(!st.ok);
    assert_eq!(
        st.message,
        "place, scenes and history stay under mics: disk full"
    );
}

#[test]
fn the_stored_names_do_not_move_while_the_name_is_unknown_or_another() {
    for reads in [None, Some("other".to_string())] {
        let mut net = Net::new();
        net.refuse_back = true;
        net.refuse_subscribe = vec![("band".into(), 6)];
        let p = net.plan();
        // The forward rename read back fine; only the rename back reads oddly.
        net.rename_reads = Some(reads.clone());
        net.name_unread = true;
        let n = std::cell::Cell::new(0);
        let r = run(&mut net, &p, up_to(3), stored(&n, Ok("moved".into())));
        assert!(!r.ok && r.restored && !r.kept_new, "{reads:?}: {r:?}");
        assert_eq!(n.get(), 0, "{reads:?}");
        assert!(
            !r.steps.iter().any(|s| s.what == "restore store"),
            "{reads:?}"
        );
    }
}

#[test]
fn a_name_that_does_not_read_back_leaves_the_subscriptions_as_they_are() {
    let mut net = Net::new();
    net.refuse_back = true;
    net.rename_reads = Some(None);
    net.name_unread = true;
    let p = net.plan();
    let r = run(&mut net, &p, up_to(3), || Err("disk full".into()));
    assert!(!r.ok && r.restored && !r.kept_new);
    // Its name is not known: nothing more is sent, the last name read stands.
    assert_eq!(r.name, "wireless-mics");
    assert!(
        !net.calls
            .iter()
            .skip_while(|c| !c.starts_with("rename wireless-mics -> mics"))
            .any(|c| c.starts_with("subscribe")),
        "{:?}",
        net.calls
    );
    let last = r.steps.last().unwrap();
    assert!(!last.ok);
    assert!(last.message.contains("name not read"), "{}", last.message);
}

#[test]
fn a_rename_never_sent_reports_the_old_name() {
    let mut net = Net::new();
    net.refuse_rename = true;
    net.rename_reads = Some(None);
    net.name_unread = true;
    let p = net.plan();
    let r = run(&mut net, &p, up_to(3), || Ok(String::new()));
    assert!(!r.ok);
    assert_eq!(r.name, "mics");
    assert!(!net.calls.iter().any(|c| c.starts_with("subscribe")));
}

#[test]
fn scenes_flows_and_views_name_the_device_case_aside() {
    let mut s = scene(
        "mixed",
        vec![
            srow("foh", 1, src("Hand mic", "MICS")),
            srow("mics", 1, src("Loop", "mics")),
        ],
    );
    s.addresses.push(api::SceneAddress {
        device: "mics".into(),
        address: "10.0.0.4:4440".into(),
    });
    assert_eq!(scene_refs(&s, "mics"), 1 + 1 + 2 + 1);
    assert_eq!(rename_in_scene(&mut s, "mics", "wireless-mics"), 5);
    assert_eq!(scene_refs(&s, "mics"), 0);
    assert_eq!(s.devices, ["foh", "wireless-mics"]);
    assert_eq!(s.rows[0].source, src("Hand mic", "wireless-mics"));

    let v = |l: &[&str]| l.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    assert_eq!(renamed_sources(&v(&["desk"]), "mics", "x"), None);
    assert_eq!(
        renamed_sources(&v(&["desk", "MICS"]), "mics", "wireless-mics"),
        Some(v(&["desk", "wireless-mics"]))
    );
    assert_eq!(
        renamed_sources(&v(&["mics", "wireless-mics"]), "mics", "wireless-mics"),
        Some(v(&["wireless-mics"]))
    );

    assert_eq!(
        renamed_target("device/mics", "mics", "w"),
        Some("device/w".into())
    );
    assert_eq!(
        renamed_target("link/MICS/foh", "mics", "w"),
        Some("link/w/foh".into())
    );
    assert_eq!(
        renamed_target("link/foh/mics", "mics", "w"),
        Some("link/foh/w".into())
    );
    assert_eq!(
        renamed_target("bridge/mics/to-dante", "mics", "w"),
        Some("bridge/w/to-dante".into())
    );
    assert_eq!(renamed_target("device/mics-2", "mics", "w"), None);
    assert_eq!(renamed_target("video/mics", "mics", "w"), None);
    assert_eq!(renamed_target("", "mics", "w"), None);
}

fn count(st: &Store, sql: &str, p: &str) -> i64 {
    st.conn().query_row(sql, params![p], |r| r.get(0)).unwrap()
}

#[test]
fn the_stored_names_move_in_one_go_and_the_latency_history_stays_whole() {
    use crate::history::{FlowInfo, Sample};
    let st = Store::memory().unwrap();
    let t0 = 1_800_000_000;
    // mics heard as a receiver (its own history) and as foh's source.
    st.add(
        "mics",
        &[Sample {
            slot: 1,
            t: t0,
            peak_us: 500,
            late: 1,
        }],
    )
    .unwrap();
    let flow = |s: &str| FlowInfo {
        latency_us: 1000,
        rate: 48000,
        channels: vec!["Hand 1".into()],
        sources: vec![s.into()],
    };
    st.set_flow("foh", 1, &flow("mics"), t0).unwrap();
    st.set_flow("foh", 2, &flow("player"), t0).unwrap();
    st.set_place("mics", "STAGE", None).unwrap();
    st.add_scene(&scene(
        "mixed",
        vec![srow("foh", 1, src("Hand mic", "mics"))],
    ))
    .unwrap();
    st.add_scene(&scene(
        "other",
        vec![srow("foh", 2, src("Click", "player"))],
    ))
    .unwrap();
    st.remember(t0, &[dev("mics", vec![])]).unwrap();
    for target in ["device/mics", "link/mics/foh", "device/foh"] {
        st.record_use(
            t0,
            "u",
            &api::UseEvent {
                view: "map".into(),
                target: target.into(),
                ..api::UseEvent::default()
            },
        )
        .unwrap();
    }
    // The recorder already wrote a second under the new name.
    st.add(
        "wireless-mics",
        &[
            Sample {
                slot: 1,
                t: t0,
                peak_us: 700,
                late: 2,
            },
            Sample {
                slot: 1,
                t: t0 + 1,
                peak_us: 300,
                late: 0,
            },
        ],
    )
    .unwrap();

    let keys = st.history_keys("mics").unwrap();
    assert_eq!(
        keys,
        api::HistoryKeys {
            receiver: true,
            flows: 1,
            known: true,
            uses: 2
        }
    );
    let m = st.carry_name("mics", "wireless-mics").unwrap();
    assert_eq!(m.place.as_deref(), Some("STAGE"));
    assert_eq!(m.scenes, ["mixed"]);
    assert!(m.receiver && m.known);
    assert_eq!((m.flows, m.uses), (1, 2));
    assert!(m.text().contains("place STAGE; scenes mixed"));

    let places = st.places().unwrap();
    assert_eq!(places.places.len(), 1);
    assert_eq!(places.places[0].device, "wireless-mics");
    let mixed = st.scene("mixed").unwrap().unwrap();
    assert_eq!(mixed.rows[0].source, src("Hand mic", "wireless-mics"));
    assert_eq!(
        st.scene("other").unwrap().unwrap().rows[0].source,
        src("Click", "player")
    );
    // One device row, under the new name, with both seconds: the first
    // merged (peak the larger, late added), the second kept.
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM device WHERE name = ?1 COLLATE NOCASE",
            "mics"
        ),
        0
    );
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM device WHERE name = ?1",
            "wireless-mics"
        ),
        1
    );
    let (peak, late): (i64, i64) = st
        .conn()
        .query_row(
            "SELECT s.peak, s.late FROM second s JOIN device d ON d.id = s.device WHERE d.name = ?1 AND s.t = ?2",
            params!["wireless-mics", t0],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((peak, late), (700, 3));
    let all = |sql: &str| -> i64 { st.conn().query_row(sql, [], |r| r.get(0)).unwrap() };
    assert_eq!(all("SELECT COUNT(*) FROM second"), 2);
    assert_eq!(
        all("SELECT COUNT(*) FROM second WHERE device NOT IN (SELECT id FROM device)"),
        0
    );
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM flow WHERE sources = ?1",
            r#"["wireless-mics"]"#
        ),
        1
    );
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM flow WHERE sources = ?1",
            r#"["player"]"#
        ),
        1
    );
    assert_eq!(
        count(&st, "SELECT COUNT(*) FROM known WHERE name = ?1", "mics"),
        0
    );
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM usage WHERE target LIKE '%' || ?1 || '%'",
            "wireless-mics"
        ),
        2
    );
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM usage WHERE target = ?1",
            "device/foh"
        ),
        1
    );
    assert_eq!(
        st.history_keys("mics").unwrap(),
        api::HistoryKeys::default()
    );
    // Nothing kept under the old name: a second move has nothing to do.
    let again = st.carry_name("mics", "wireless-mics").unwrap();
    assert_eq!(again, super::store::Moved::default());
}

#[test]
fn a_rename_seen_moves_the_place_and_the_history_and_leaves_the_scenes_and_the_last_record() {
    use crate::history::{FlowInfo, Sample};
    let st = Store::memory().unwrap();
    let t0 = 1_800_000_000;
    // mics heard as a receiver (its own history) and as foh's source,
    // placed on the Map, in a scene, remembered, opened on the Map.
    st.add(
        "mics",
        &[Sample {
            slot: 1,
            t: t0,
            peak_us: 500,
            late: 1,
        }],
    )
    .unwrap();
    let flow = FlowInfo {
        latency_us: 1000,
        rate: 48000,
        channels: vec!["Hand 1".into()],
        sources: vec!["mics".into()],
    };
    st.set_flow("foh", 1, &flow, t0).unwrap();
    st.set_place("mics", "STAGE", None).unwrap();
    st.add_scene(&scene(
        "mixed",
        vec![srow("foh", 1, src("Hand mic", "mics"))],
    ))
    .unwrap();
    st.remember(t0, &[dev("mics", vec![])]).unwrap();
    st.record_use(
        t0,
        "u",
        &api::UseEvent {
            view: "map".into(),
            target: "device/mics".into(),
            ..api::UseEvent::default()
        },
    )
    .unwrap();

    let m = st.follow_name("mics", "wireless-mics").unwrap();
    assert_eq!(m.place.as_deref(), Some("STAGE"));
    assert!(m.receiver);
    assert_eq!((m.flows, m.uses), (1, 1));
    // Routing stays: no scene moved; the last record stays for the alarm.
    assert!(m.scenes.is_empty());
    assert!(!m.known);
    let places = st.places().unwrap();
    assert_eq!(places.places.len(), 1);
    assert_eq!(places.places[0].device, "wireless-mics");
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM device WHERE name = ?1",
            "wireless-mics"
        ),
        1
    );
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM flow WHERE sources = ?1",
            r#"["wireless-mics"]"#
        ),
        1
    );
    assert_eq!(
        count(&st, "SELECT COUNT(*) FROM known WHERE name = ?1", "mics"),
        1
    );
    assert_eq!(
        st.scene("mixed").unwrap().unwrap().rows[0].source,
        src("Hand mic", "mics")
    );
    // Seen again on the next pass: nothing more to move.
    assert_eq!(
        st.follow_name("mics", "wireless-mics").unwrap(),
        super::store::Moved::default()
    );
    // The confirmed re-route moves the scenes, once.
    assert_eq!(
        st.move_scene_names("mics", "wireless-mics").unwrap(),
        ["mixed"]
    );
    assert_eq!(
        st.scene("mixed").unwrap().unwrap().rows[0].source,
        src("Hand mic", "wireless-mics")
    );
    assert!(
        st.move_scene_names("mics", "wireless-mics")
            .unwrap()
            .is_empty()
    );
}

/// What a run says when the device's name does not read back after a
/// failed step, as the page reads it (`web/src/rename.rs` builds its result
/// line from this same file).
const NAME_UNREAD: &str = include_str!("fixtures/device-name-unread.json");

#[test]
fn a_device_restore_whose_name_does_not_read_says_so_in_the_devices_words() {
    let mut net = Net::new();
    net.refuse_back = true;
    net.rename_reads = Some(None);
    net.name_unread = true;
    let p = net.plan();
    let r = run(&mut net, &p, up_to(3), || Err("disk full".into()));
    let said: api::RenameResult = serde_json::from_str(NAME_UNREAD).unwrap();
    assert_eq!(r, said);
}

#[test]
fn a_device_that_reads_back_as_another_name_is_said_in_the_devices_words() {
    let mut net = Net::new();
    net.refuse_back = true;
    net.refuse_subscribe = vec![("band".into(), 6)];
    let p = net.plan();
    net.rename_reads = Some(Some("other".into()));
    net.name_unread = true;
    let r = run(&mut net, &p, up_to(3), || Ok(String::new()));
    assert_eq!(
        r.steps.last().unwrap().message,
        "the device reads back as other: the subscriptions are left as they are"
    );
}

#[test]
fn the_receivers_a_device_rename_left_on_the_new_name_have_their_resend_links_moved() {
    let row = |d: &str| api::ApplyRow {
        rx_device: d.into(),
        ..api::ApplyRow::default()
    };
    let r = |ok, kept_new| api::RenameResult {
        ok,
        kept_new,
        rows: vec![row("obs"), row("OBS"), row("band")],
        ..api::RenameResult::default()
    };
    // Each once; also when the device kept the new name after a failure.
    assert_eq!(on_new_name(&r(true, false)), ["obs", "band"]);
    assert_eq!(on_new_name(&r(false, true)), ["obs", "band"]);
    // Put back: the old name's links are right.
    assert!(on_new_name(&r(false, false)).is_empty());
}
