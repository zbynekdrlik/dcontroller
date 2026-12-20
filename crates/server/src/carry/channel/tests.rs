//! Unit tests of a carried TX channel rename (#164): the plan, its
//! refusals and `was`, the live re-plan check, the run and its restore over
//! a stand-in network, and the scene rows' move.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::time::Duration;

use super::super::run::{Dante, run};
use super::super::tests::{Repatch, says_all_is_well, up_to};
use super::*;
use crate::change::{Sent, Subscribed};
use crate::scenes::SETTLE_EVERY;

const DEV: &str = "stage-rack";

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

fn tx(labels: &[&str]) -> Vec<api::TxChannel> {
    (1..)
        .zip(labels)
        .map(|(channel, l)| api::TxChannel {
            channel,
            label: (*l).into(),
        })
        .collect()
}

fn dev(name: &str, tx: Vec<api::TxChannel>, rx: Vec<api::RxChannel>) -> api::Device {
    api::Device {
        name: name.into(),
        address: format!("10.0.0.{}:4440", name.len()),
        channels: Some(api::Channels { tx, rx }),
        ..api::Device::default()
    }
}

/// The stage rack sends `Vocal mic` (TX 1) and `Hand mic` (TX 2); three
/// receivers name TX 1 (one in other case), one TX 2, one another rack's
/// `Vocal mic`; a receiver off the network names TX 1 too.
fn site() -> api::Devices {
    let c = Some("connected");
    api::Devices {
        enabled: true,
        devices: vec![
            dev(
                DEV,
                tx(&["Vocal mic", "Hand mic"]),
                vec![rx(1, "Loop", src("Vocal mic", DEV), c)],
            ),
            dev(
                "band",
                vec![],
                vec![
                    rx(6, "Vocal", src("Vocal mic", DEV), c),
                    rx(7, "Hand", src("Hand mic", DEV), c),
                ],
            ),
            dev(
                "foh",
                vec![],
                vec![rx(1, "Lead", src("VOCAL MIC", "Stage-Rack"), c)],
            ),
            dev(
                "iem",
                vec![],
                vec![rx(3, "Vox", src("Vocal mic", "other-rack"), c)],
            ),
        ],
        absent: vec![api::Absent {
            device: dev(
                "spare",
                vec![],
                vec![rx(2, "Spare", src("vocal mic", DEV), None)],
            ),
            ..api::Absent::default()
        }],
        ..api::Devices::default()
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

fn scene(name: &str, rows: Vec<api::SceneRow>) -> api::Scene {
    api::Scene {
        name: name.into(),
        devices: rows.iter().map(|r| r.rx_device.clone()).collect(),
        rows,
        ..api::Scene::default()
    }
}

fn scenes() -> Vec<api::Scene> {
    vec![
        scene(
            "snv",
            vec![
                srow("band", 6, src("vocal MIC", DEV)),
                srow("band", 7, src("Hand mic", DEV)),
                srow("foh", 1, src("Vocal mic", DEV)),
            ],
        ),
        // Another rack's channel of that label, and the rack as a receiver.
        scene(
            "pp",
            vec![
                srow("iem", 3, src("Vocal mic", "other-rack")),
                srow(DEV, 1, None),
            ],
        ),
    ]
}

fn ask(n: u16, name: &str, was: Option<&str>) -> api::ChannelRename {
    api::ChannelRename {
        device: DEV.into(),
        channel: n,
        name: name.into(),
        was: was.map(Into::into),
        reset: false,
        elsewhere: false,
    }
}

/// TX 1 renamed from `was` to `name` on another network.
fn elsewhere(name: &str, was: &str) -> api::ChannelRename {
    api::ChannelRename {
        elsewhere: true,
        ..ask(1, name, Some(was))
    }
}

fn reset(n: u16) -> api::ChannelRename {
    api::ChannelRename {
        reset: true,
        ..ask(n, "", None)
    }
}

fn rows_of(p: &api::ChannelPlan) -> Vec<(&str, u16, &str)> {
    p.subscriptions
        .iter()
        .map(|r| (r.rx_device.as_str(), r.rx_channel, r.channel.as_str()))
        .collect()
}

#[test]
fn the_plan_lists_the_receivers_and_scene_rows_naming_the_label_case_aside() {
    let p = plan(&site(), &scenes(), &ask(1, "LEAD VOX", None)).unwrap();
    assert_eq!(
        (
            p.device.as_str(),
            p.channel,
            p.label.as_str(),
            p.name.as_str()
        ),
        (DEV, 1, "Vocal mic", "LEAD VOX")
    );
    assert!(!p.renamed);
    // Every receiver of TX 1 (case aside), none of TX 2 or another rack's.
    assert_eq!(
        rows_of(&p),
        vec![
            (DEV, 1, "Vocal mic"),
            ("band", 6, "Vocal mic"),
            ("foh", 1, "VOCAL MIC"),
        ]
    );
    assert_eq!(p.subscriptions[1].state.as_deref(), Some("connected"));
    assert_eq!(p.not_carried, vec!["spare 2 · Spare".to_string()]);
    assert_eq!(
        p.scenes,
        vec![api::SceneRefs {
            name: "snv".into(),
            refs: 2
        }]
    );
}

#[test]
fn a_reset_plan_lists_the_same_receivers_and_scene_rows_with_no_new_label() {
    // #164: the default is the device's, known after the reset.
    let p = plan(&site(), &scenes(), &reset(1)).unwrap();
    assert!(p.reset && !p.renamed);
    assert_eq!(
        (p.label.as_str(), p.reads.as_str(), p.name.as_str()),
        ("Vocal mic", "Vocal mic", "")
    );
    assert_eq!(
        rows_of(&p),
        vec![
            (DEV, 1, "Vocal mic"),
            ("band", 6, "Vocal mic"),
            ("foh", 1, "VOCAL MIC"),
        ]
    );
    assert_eq!(
        p.scenes,
        plan(&site(), &scenes(), &ask(1, "X", None)).unwrap().scenes
    );
    // Nothing can join a label not known yet.
    assert!(p.joining.is_empty() && p.joining_scenes.is_empty());
    // A reset names no label and no was.
    assert!(
        plan(
            &site(),
            &scenes(),
            &api::ChannelRename {
                name: "X".into(),
                ..reset(1)
            }
        )
        .is_err()
    );
    assert!(
        plan(
            &site(),
            &scenes(),
            &api::ChannelRename {
                was: Some("Old".into()),
                ..reset(1)
            }
        )
        .is_err()
    );
    // Asked again from the confirmed plan: a reset again, the same plan.
    assert_eq!(ask_again(&p), reset(1));
    assert_eq!(
        changed_since(&p, &plan(&site(), &scenes(), &reset(1)).unwrap()),
        None
    );
    // A reset confirmed is not a rename to an empty label, nor the reverse.
    let renamed = api::ChannelPlan {
        reset: false,
        ..p.clone()
    };
    assert!(changed_since(&renamed, &p).is_some());
}

#[test]
fn a_plan_is_refused_for_a_bad_or_taken_label_an_unknown_channel_or_an_unread_device() {
    let no = |d: &api::Devices, a: api::ChannelRename| plan(d, &scenes(), &a).unwrap_err();
    let s = site();
    let mut nobody = ask(1, "X", None);
    nobody.device = "nobody".into();
    assert_eq!(no(&s, nobody), not_here("nobody"));
    assert!(
        no(&s, ask(1, "Vocal.mic", None)).starts_with("not a Dante channel name: \"Vocal.mic\"")
    );
    assert!(no(&s, ask(1, "a@b", None)).contains("not a Dante channel name"));
    assert!(
        no(&s, ask(1, "LEAD", Some("x=y"))).starts_with("not a Dante channel name: was \"x=y\"")
    );
    assert_eq!(no(&s, ask(3, "X", None)), "stage-rack has no TX channel 3");
    // Another TX channel of the device has it, case aside.
    assert_eq!(
        no(&s, ask(1, "HAND MIC", None)),
        "\"HAND MIC\" is the label of stage-rack 2 · Hand mic already (Dante matches labels case aside)"
    );
    assert_eq!(
        no(&s, ask(1, "Vocal mic", None)),
        "\"Vocal mic\" is its label already"
    );
    let mut unread = site();
    unread.devices[2].channels = None;
    assert_eq!(
        no(&unread, ask(1, "LEAD", None)),
        "not read just now: foh; nothing changed, ask again"
    );
    let mut twins = site();
    twins.same_names.push(api::SameName {
        name: DEV.into(),
        devices: vec![
            api::SameNameDevice::default(),
            api::SameNameDevice::default(),
        ],
    });
    assert!(no(&twins, ask(1, "LEAD", None)).starts_with("2 devices answer as stage-rack"));
}

#[test]
fn a_plan_with_was_moves_what_names_the_old_label_when_the_channel_reads_the_new_one() {
    // TX 1 was reset to its default `01`; receivers and a scene still name
    // the old label.
    let mut s = site();
    s.devices[0].channels.as_mut().unwrap().tx = tx(&["01", "02"]);
    let p = plan(&s, &scenes(), &ask(1, "01", Some("Vocal mic"))).unwrap();
    assert!(p.renamed);
    assert_eq!((p.label.as_str(), p.name.as_str()), ("Vocal mic", "01"));
    assert_eq!(rows_of(&p).len(), 3);
    assert_eq!(p.scenes[0].refs, 2);
    // Without `was` there is nothing to rename.
    assert_eq!(
        plan(&s, &scenes(), &ask(1, "01", None)).unwrap_err(),
        "\"01\" is its label already"
    );
    // `was` is no other channel's label now: its receivers hear that one.
    assert_eq!(
        plan(&s, &scenes(), &ask(1, "01", Some("02"))).unwrap_err(),
        "\"02\" is the label of stage-rack 2 · 02 now: its receivers hear that channel"
    );
    // A channel that reads neither is refused.
    assert_eq!(
        plan(&s, &scenes(), &ask(1, "LEAD", Some("Vocal mic"))).unwrap_err(),
        "stage-rack 1 · 01 reads neither \"LEAD\" nor \"Vocal mic\""
    );
    assert!(
        plan(&s, &scenes(), &ask(1, "01", Some("01")))
            .unwrap_err()
            .starts_with("was and the new label are one")
    );
    // The new label read in another case: the case-only rename is sent
    // (only an exact read skips it), and `was`'s rows are carried as usual.
    let mut lower = site();
    lower.devices[0].channels.as_mut().unwrap().tx = tx(&["lead", "Hand mic"]);
    let p = plan(&lower, &scenes(), &ask(1, "LEAD", Some("Vocal mic"))).unwrap();
    assert!(!p.renamed);
    assert_eq!((p.label.as_str(), p.name.as_str()), ("Vocal mic", "LEAD"));
    assert_eq!(p.subscriptions.len(), 3);
    // `was` naming the label it still reads: an ordinary rename.
    let p = plan(&site(), &scenes(), &ask(1, "LEAD", Some("vocal mic"))).unwrap();
    assert!(!p.renamed);
    assert_eq!(p.label, "Vocal mic");
}

#[test]
fn a_confirmed_channel_plan_runs_only_when_the_live_one_is_the_same() {
    let p = plan(&site(), &scenes(), &ask(1, "LEAD", None)).unwrap();
    let mut live = p.clone();
    live.subscriptions[1].state = Some("pending".into());
    assert_eq!(changed_since(&p, &live), None);
    let mut moved = p.clone();
    moved.subscriptions.pop();
    assert_eq!(
        changed_since(&p, &moved).unwrap(),
        "the subscriptions to stage-rack 1 · Vocal mic changed since the plan (2 now, 3 planned)"
    );
    let mut relabelled = p.clone();
    relabelled.label = "Vox".into();
    assert_eq!(
        changed_since(&p, &relabelled).unwrap(),
        "stage-rack 1 · Vox reads another label since the plan"
    );
    let mut scened = p.clone();
    scened.scenes[0].refs = 3;
    assert!(changed_since(&p, &scened).unwrap().contains("scene rows"));
    let mut off = p.clone();
    off.not_carried.clear();
    assert!(changed_since(&p, &off).unwrap().contains("off the network"));
    for f in [
        |p: &mut api::ChannelPlan| p.name = "LEAD 2".into(),
        |p: &mut api::ChannelPlan| p.channel = 2,
    ] {
        let mut other = p.clone();
        f(&mut other);
        assert_eq!(
            changed_since(&p, &other).unwrap(),
            "another rename than the plan"
        );
    }
}

/// A stand-in Dante network: the stage rack's TX 1 (renamed) and TX 2,
/// and receivers. A subscription is connected when it names the rack and
/// one of its labels now (case aside), after `settle` reads.
struct Net {
    label: String,
    rx: BTreeMap<String, Vec<api::RxChannel>>,
    pending: BTreeMap<(String, u16), usize>,
    settle: usize,
    refuse_rename: bool,
    /// Refuses only the rename back to the first label.
    refuse_back: bool,
    /// Compares labels case aside, as the hardware cards do: keeps one that
    /// only changes its case and answers OK. A receiver whose label goes
    /// away stays off until it is subscribed again.
    keeps_case: bool,
    /// The renames refused, by their number (from 1).
    refuse_nth: Vec<usize>,
    /// The label a rename reads back instead of the real one.
    rename_reads: Option<Option<String>>,
    /// Its label does not read on its own either.
    name_unread: bool,
    /// The rack is not on this network: nothing of it connects or reads.
    gone: bool,
    refuse_subscribe: Vec<(String, u16)>,
    calls: Vec<String>,
    /// The time gone: the waits (it answers at once).
    clock: Duration,
    repatch: Option<Repatch>,
    /// A receiver that does not answer these of its requests (reads and
    /// subscriptions, from 1).
    silent: Option<(&'static str, std::ops::Range<usize>)>,
}

const FIRST: &str = "Vocal mic";
/// More reads than any run makes.
const OFF: usize = 10_000;

impl Net {
    fn new() -> Self {
        let rx = site()
            .devices
            .into_iter()
            .map(|d| (d.name, d.channels.unwrap().rx))
            .collect();
        Net {
            label: FIRST.into(),
            rx,
            pending: BTreeMap::new(),
            settle: 2,
            refuse_rename: false,
            refuse_back: false,
            keeps_case: false,
            refuse_nth: Vec::new(),
            rename_reads: None,
            name_unread: false,
            gone: false,
            refuse_subscribe: Vec::new(),
            calls: Vec::new(),
            clock: Duration::ZERO,
            repatch: None,
            silent: None,
        }
    }

    fn devices(&self) -> api::Devices {
        let devices = self
            .rx
            .keys()
            .filter(|n| !(self.gone && *n == DEV))
            .map(|n| {
                let t = if n == DEV {
                    tx(&[&self.label, "Hand mic"])
                } else {
                    vec![]
                };
                dev(n, t, self.read_now(n))
            })
            .collect();
        api::Devices {
            enabled: true,
            devices,
            ..api::Devices::default()
        }
    }

    fn plan(&self, name: &str, was: Option<&str>) -> api::ChannelPlan {
        let req = api::ChannelRename {
            elsewhere: self.gone,
            ..ask(1, name, was)
        };
        plan(&self.devices(), &scenes(), &req).unwrap()
    }

    fn read_now(&self, device: &str) -> Vec<api::RxChannel> {
        self.rx[device]
            .iter()
            .map(|c| {
                let mut c = c.clone();
                let Some(s) = &c.source else {
                    return c;
                };
                let up = !self.gone
                    && s.device.eq_ignore_ascii_case(DEV)
                    && [self.label.as_str(), "Hand mic"]
                        .iter()
                        .any(|l| l.eq_ignore_ascii_case(&s.channel))
                    && self
                        .pending
                        .get(&(device.to_owned(), c.channel))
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

    fn source(&self, device: &str, ch: u16) -> Option<(String, String)> {
        self.rx[device]
            .iter()
            .find(|c| c.channel == ch)
            .and_then(|c| c.source.clone())
            .map(|s| (s.channel, s.device))
    }

    /// Whether `device` does not answer the request just noted.
    fn no_answer(&self, device: &str) -> bool {
        let (read, sub) = (format!("read {device}"), format!("subscribe {device} "));
        let of = |c: &&String| **c == read || c.starts_with(&sub);
        let nth = self.calls.iter().filter(of).count();
        self.silent
            .as_ref()
            .is_some_and(|(d, n)| *d == device && n.contains(&nth))
    }

    /// The re-patch, when its moment is now.
    fn somebody(&mut self) {
        if let Some(r) = self.repatch.clone() {
            r.apply(&self.calls, &mut self.rx);
        }
    }

    fn renames(&self) -> Vec<&str> {
        self.calls
            .iter()
            .filter(|c| c.starts_with("rename"))
            .map(String::as_str)
            .collect()
    }

    fn sent(&self) -> Vec<&str> {
        self.calls
            .iter()
            .filter(|c| c.starts_with("subscribe") || c.starts_with("rename"))
            .map(String::as_str)
            .collect()
    }
}

impl Dante for Net {
    fn read_rx(&mut self, device: &str) -> Result<Vec<api::RxChannel>, String> {
        self.calls.push(format!("read {device}"));
        if self.no_answer(device) {
            return Err("read: 0x1000: no reply within the wait".into());
        }
        let out = self.read_now(device);
        for ((d, _), n) in &mut self.pending {
            if d == device {
                *n = n.saturating_sub(1);
            }
        }
        Ok(out)
    }

    fn rename(&mut self, from: &str, to: &str) -> Sent {
        self.calls.push(format!("rename {from} -> {to}"));
        let nth = self.renames().len();
        let ok = !self.refuse_rename
            && !(self.refuse_back && to == FIRST)
            && !self.refuse_nth.contains(&nth);
        let before = Some(self.label.clone());
        if ok && self.keeps_case {
            if self.label.eq_ignore_ascii_case(to) {
                self.somebody();
                return Sent {
                    result: api::ChangeResult {
                        ok: false,
                        message: format!("the device answered OK but reports {:?} now", self.label),
                        channel: None,
                    },
                    back: before.clone(),
                    before,
                    answered: true,
                };
            }
            for (d, rows) in &self.rx {
                for c in rows {
                    let on = |s: &api::Source| names(s, DEV, &self.label);
                    if c.source.as_ref().is_some_and(on) {
                        self.pending.insert((d.clone(), c.channel), OFF);
                    }
                }
            }
        }
        if ok {
            to.clone_into(&mut self.label);
        }
        self.somebody();
        let back = self
            .rename_reads
            .clone()
            .unwrap_or_else(|| Some(self.label.clone()));
        let message = if ok { "done" } else { "device refused: no" };
        Sent {
            result: api::ChangeResult {
                ok,
                message: message.into(),
                channel: None,
            },
            before,
            back,
            answered: ok,
        }
    }

    fn name(&mut self, _current: &str) -> Option<String> {
        self.calls.push("name".into());
        (!self.name_unread && !self.gone).then(|| self.label.clone())
    }

    fn labels(&mut self) -> Result<Vec<String>, String> {
        Ok(vec![self.label.clone(), "Hand mic".into()])
    }

    fn subscribe(&mut self, change: &api::SubscriptionChange) -> Subscribed {
        let s = change.source.as_ref().unwrap();
        let k = change.rx_device.clone();
        self.calls.push(format!(
            "subscribe {k} {} <- {}@{}",
            change.rx_channel, s.channel, s.device
        ));
        if self.no_answer(&k) {
            return Subscribed {
                result: api::ChangeResult {
                    ok: false,
                    message: "read before: 0x1000: no reply within the wait".into(),
                    channel: None,
                },
                answered: false,
            };
        }
        if self
            .refuse_subscribe
            .contains(&(k.clone(), change.rx_channel))
        {
            // Refused, and read back as it was.
            let rx = &self.rx[&k];
            let now = rx.iter().find(|c| c.channel == change.rx_channel).cloned();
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
                message: "done".into(),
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

fn stored(calls: &Cell<usize>) -> impl FnOnce() -> Result<String, String> + '_ {
    move || {
        calls.set(calls.get() + 1);
        Ok("scene rows snv 2".into())
    }
}

fn whats(r: &api::RenameResult) -> Vec<(&str, bool)> {
    r.steps.iter().map(|s| (s.what.as_str(), s.ok)).collect()
}

/// Every receiver of TX 1 names `label` at the rack (case aside).
fn at(net: &Net, label: &str) -> bool {
    [(DEV, 1), ("band", 6), ("foh", 1)].iter().all(|(d, c)| {
        net.source(d, *c)
            .is_some_and(|(l, x)| l.eq_ignore_ascii_case(label) && x.eq_ignore_ascii_case(DEV))
    })
}

#[test]
fn a_channel_run_renames_resubscribes_reads_back_and_moves_the_scene_rows() {
    let mut net = Net::new();
    let p = net.plan("LEAD", None);
    let n = Cell::new(0);
    let r = run(&mut net, &p, up_to(20), stored(&n));
    assert!(r.ok, "{r:?}");
    assert!(!r.restored && !r.kept_new);
    assert_eq!(r.name, "LEAD");
    assert_eq!(net.label, "LEAD");
    assert_eq!(n.get(), 1);
    assert!(at(&net, "LEAD"));
    // TX 2's receiver and another rack's are left alone.
    assert_eq!(net.source("band", 7), Some(("Hand mic".into(), DEV.into())));
    assert_eq!(
        net.source("iem", 3),
        Some(("Vocal mic".into(), "other-rack".into()))
    );
    assert_eq!(
        net.sent(),
        vec![
            "rename Vocal mic -> LEAD",
            "subscribe band 6 <- LEAD@stage-rack",
            "subscribe foh 1 <- LEAD@stage-rack",
            "subscribe stage-rack 1 <- LEAD@stage-rack",
        ]
    );
    assert!(r.rows.iter().all(|row| row.ok
        && row.state.as_deref() == Some("connected")
        && row.asked == src("LEAD", DEV)));
    assert_eq!(
        whats(&r),
        vec![
            ("rename", true),
            ("subscription", true),
            ("subscription", true),
            ("subscription", true),
            ("read back", true),
            ("store", true),
        ]
    );
    assert_eq!(
        r.steps[4].message,
        "3 subscription(s) at stage-rack 1 · LEAD"
    );
    assert_eq!(r.steps[1].message, "band 6 · Vocal: LEAD at stage-rack");
    // A fresh subscription read pending first: read again after a wait.
    assert!(net.calls.contains(&"wait".to_string()));
}

#[test]
fn a_label_the_device_keeps_in_its_case_goes_through_a_temporary_one() {
    let mut net = Net::new();
    net.keeps_case = true;
    let p = net.plan("VOCAL MIC", None);
    let n = Cell::new(0);
    let r = run(&mut net, &p, up_to(20), stored(&n));
    assert!(r.ok, "{r:?}");
    assert_eq!(
        (r.name.as_str(), net.label.as_str()),
        ("VOCAL MIC", "VOCAL MIC")
    );
    // Each receiver lost the label for a moment: sent once, after the last
    // rename, and read back connected.
    assert_eq!(
        net.sent(),
        vec![
            "rename Vocal mic -> VOCAL MIC",
            "rename Vocal mic -> VOCAL MIC X1",
            "rename VOCAL MIC X1 -> VOCAL MIC",
            "subscribe band 6 <- VOCAL MIC@stage-rack",
            "subscribe foh 1 <- VOCAL MIC@stage-rack",
            "subscribe stage-rack 1 <- VOCAL MIC@stage-rack",
        ]
    );
    assert!(
        r.rows
            .iter()
            .all(|x| x.state.as_deref() == Some("connected"))
    );
    assert_eq!(n.get(), 1);
    assert!(
        r.steps[0].ok && r.steps[0].message.contains("\"VOCAL MIC X1\""),
        "{}",
        r.steps[0].message
    );
    // A device that takes the new case at once: one rename, nothing else
    // sent (Dante matches labels case aside, no receiver lost it).
    let mut net = Net::new();
    let p = net.plan("VOCAL MIC", None);
    let r = run(&mut net, &p, up_to(20), stored(&n));
    assert!(r.ok, "{r:?}");
    assert_eq!(net.sent(), vec!["rename Vocal mic -> VOCAL MIC"]);
}

#[test]
fn an_input_patched_to_the_temporary_label_is_carried_too() {
    // Somebody patched it while the channel was called that.
    let mut net = Net::new();
    net.keeps_case = true;
    net.repatch = Some(Repatch {
        at: "rename",
        nth: 2,
        row: ("band", 6),
        to: src("VOCAL MIC X1", DEV),
    });
    let p = net.plan("VOCAL MIC", None);
    let r = run(&mut net, &p, up_to(20), || Ok(String::new()));
    assert!(r.ok, "{r:?}");
    assert_eq!(
        net.source("band", 6),
        Some(("VOCAL MIC".into(), DEV.into()))
    );
    assert!(!r.steps.iter().any(|s| s.what == "left"));
}

#[test]
fn an_input_patched_back_to_the_old_label_during_the_wait_is_carried_again() {
    let mut net = Net::new();
    net.repatch = Some(Repatch {
        at: "wait",
        nth: 1,
        row: ("foh", 1),
        to: src(FIRST, DEV),
    });
    let p = net.plan("LEAD", None);
    let r = run(&mut net, &p, up_to(20), || Ok(String::new()));
    assert!(r.ok, "{r:?}");
    assert!(at(&net, "LEAD"), "{:?}", net.source("foh", 1));
}

/// The planned inputs that hear a label the run took from the channel (or
/// gave it in between), which nothing of the rack has now.
fn on_a_dead_label(net: &Net, p: &api::ChannelPlan) -> Vec<String> {
    let between = net.keeps_case.then(|| format!("{} X1", p.name));
    let runs: Vec<&String> = [&p.label, &p.name].into_iter().chain(&between).collect();
    p.subscriptions
        .iter()
        .filter_map(|r| {
            let (label, device) = net.source(&r.rx_device, r.rx_channel)?;
            let dead = device == DEV
                && runs.iter().any(|n| n.eq_ignore_ascii_case(&label))
                && !label.eq_ignore_ascii_case(&net.label);
            dead.then(|| format!("{} {} on {label}", r.rx_device, r.rx_channel))
        })
        .collect()
}

/// A kind of run: its name, the new label, `was`, what the stand-in does,
/// and whether the scene rows move.
type Mode = (
    &'static str,
    &'static str,
    Option<&'static str>,
    fn(&mut Net),
    bool,
);

#[test]
fn no_channel_run_says_all_is_well_with_a_planned_input_on_a_label_it_made_dead() {
    // As the device's (`carry/tests.rs`): each planned input re-patched to
    // each kind of source at each moment of each kind of run.
    let modes: [Mode; 8] = [
        ("goes through", "LEAD", None, |_| {}, true),
        ("store fails", "LEAD", None, |_| {}, false),
        (
            "store fails, label kept",
            "LEAD",
            None,
            |n| n.refuse_back = true,
            false,
        ),
        (
            "an input refused",
            "LEAD",
            None,
            |n| n.refuse_subscribe = vec![("foh".into(), 1)],
            true,
        ),
        (
            "only the case",
            "VOCAL MIC",
            None,
            |n| n.keeps_case = true,
            true,
        ),
        (
            "only the case, store fails",
            "VOCAL MIC",
            None,
            |n| n.keeps_case = true,
            false,
        ),
        ("renamed earlier", "01", Some(FIRST), |_| {}, true),
        (
            "renamed earlier, store fails",
            "01",
            Some(FIRST),
            |_| {},
            false,
        ),
    ];
    for (mode, name, was, set, stores) in modes {
        let targets = [
            src(FIRST, DEV),
            src(name, DEV),
            src(&format!("{name} X1"), DEV),
            src("Hand mic", DEV),
            src("Click", "player"),
            None,
        ];
        for (at, nth) in ["rename", "subscribe", "wait"]
            .into_iter()
            .flat_map(|at| (1..=6).map(move |n| (at, n)))
        {
            for row in [("band", 6), ("foh", 1), (DEV, 1)] {
                for to in &targets {
                    let mut net = Net::new();
                    if was.is_some() {
                        net.label = name.into();
                    }
                    let p = net.plan(name, was);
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
                    let dead = on_a_dead_label(&net, &p);
                    assert!(dead.is_empty() || !says_all_is_well(&r), "{dead:?} {case}");
                    if !mode.contains("refused") {
                        assert!(dead.is_empty(), "{dead:?} {case}");
                    }
                    // Another source somebody chose is never written over.
                    let came = net.calls.iter().filter(|c| c.starts_with(at)).count() >= nth;
                    let other = to
                        .as_ref()
                        .is_some_and(|s| s.device == "player" || s.channel == "Hand mic");
                    if came && other {
                        let now = net.source(row.0, row.1);
                        let to = to.clone().map(|s| (s.channel, s.device));
                        assert_eq!(now, to, "{case}");
                    }
                }
            }
        }
    }
}

#[test]
fn a_new_case_refused_after_the_temporary_label_puts_the_old_label_back() {
    let mut net = Net::new();
    net.keeps_case = true;
    net.refuse_nth = vec![3];
    let p = net.plan("VOCAL MIC", None);
    let n = Cell::new(0);
    let r = run(&mut net, &p, up_to(20), stored(&n));
    assert!(!r.ok && r.restored && !r.kept_new, "{r:?}");
    assert_eq!((r.name.as_str(), net.label.as_str()), (FIRST, FIRST));
    assert_eq!(n.get(), 0, "no scene row moved");
    // Every receiver lost it meanwhile, though the run had sent none yet.
    assert_eq!(
        net.sent(),
        vec![
            "rename Vocal mic -> VOCAL MIC",
            "rename Vocal mic -> VOCAL MIC X1",
            "rename VOCAL MIC X1 -> VOCAL MIC",
            "rename VOCAL MIC X1 -> Vocal mic",
            "subscribe band 6 <- Vocal mic@stage-rack",
            "subscribe foh 1 <- Vocal mic@stage-rack",
            "subscribe stage-rack 1 <- Vocal mic@stage-rack",
        ]
    );
    let last = r.steps.last().unwrap();
    assert!(last.ok, "{last:?}");
    assert_eq!(
        last.message,
        "3 subscription(s) back at stage-rack 1 · Vocal mic"
    );
}

#[test]
fn a_temporary_label_refused_changes_nothing() {
    let mut net = Net::new();
    net.keeps_case = true;
    net.refuse_nth = vec![2];
    let p = net.plan("VOCAL MIC", None);
    let r = run(&mut net, &p, up_to(20), || Ok(String::new()));
    assert!(!r.ok && !r.restored, "{r:?}");
    assert_eq!((r.name.as_str(), net.label.as_str()), (FIRST, FIRST));
    assert_eq!(net.sent().len(), 2, "{:?}", net.sent());
    assert!(
        r.steps[0].message.contains("device refused: no"),
        "{}",
        r.steps[0].message
    );
}

#[test]
fn a_label_left_on_the_temporary_one_is_tried_back_once_more_and_said() {
    for (refused, name) in [(vec![3, 4], FIRST), (vec![3, 4, 5], "VOCAL MIC X1")] {
        let mut net = Net::new();
        net.keeps_case = true;
        net.refuse_nth = refused;
        let p = net.plan("VOCAL MIC", None);
        let n = Cell::new(0);
        let r = run(&mut net, &p, up_to(20), stored(&n));
        assert!(!r.ok && r.restored && !r.kept_new, "{r:?}");
        assert_eq!((r.name.as_str(), net.label.as_str()), (name, name));
        assert_eq!(n.get(), 0);
        let last = r.steps.last().unwrap();
        if name == FIRST {
            assert!(last.ok, "{last:?}");
        } else {
            // No receiver is sent to a label that is not there.
            assert!(!net.calls.iter().any(|c| c.starts_with("subscribe")));
            assert_eq!(
                last.message,
                "the label reads back as VOCAL MIC X1: the subscriptions are left as they are"
            );
        }
    }
}

#[test]
fn a_restore_of_the_old_case_goes_through_a_temporary_label_too() {
    let mut net = Net::new();
    net.keeps_case = true;
    net.refuse_subscribe = vec![("foh".into(), 1)];
    let p = net.plan("VOCAL MIC", None);
    let r = run(&mut net, &p, up_to(20), || Ok(String::new()));
    assert!(!r.ok && r.restored && !r.kept_new, "{r:?}");
    assert_eq!((r.name.as_str(), net.label.as_str()), (FIRST, FIRST));
    assert_eq!(
        net.renames()[3..],
        [
            "rename VOCAL MIC -> Vocal mic",
            "rename VOCAL MIC -> Vocal mic X1",
            "rename Vocal mic X1 -> Vocal mic",
        ]
    );
    // The rack's own receiver was never sent on the way; it lost the label
    // all the same and is sent with the others.
    for d in ["band", "stage-rack"] {
        let row = r.rows.iter().find(|x| x.rx_device == d).unwrap();
        assert!(
            row.ok && row.state.as_deref() == Some("connected"),
            "{row:?}"
        );
    }
    // foh 1, refused twice again, is said with the reason.
    let last = r.steps.last().unwrap();
    assert!(
        !last.ok && last.message.contains("foh 1 · Lead") && last.message.contains("busy"),
        "{last:?}"
    );
    let foh = |c: &&str| c.starts_with("subscribe foh 1 <- Vocal mic@");
    assert_eq!(net.sent().into_iter().filter(foh).count(), 2);
}

#[test]
fn a_send_lost_after_the_temporary_label_is_sent_once_more() {
    // Band 6 reads right case aside all the time, but hears nothing since
    // its label went away, and its first send back gets no reply (of band's
    // requests 3 are on the way there, 4 and 5 read it).
    let mut net = Net::new();
    net.keeps_case = true;
    net.settle = 0;
    let p = net.plan("VOCAL MIC", None);
    net.silent = Some(("band", 6..7));
    let r = run(&mut net, &p, up_to(6), || Err("disk full".into()));
    assert!(!r.ok && says_all_is_well(&r), "{:?}", r.steps);
    let band = |c: &&str| c.starts_with("subscribe band 6 <- Vocal mic@");
    assert_eq!(net.sent().into_iter().filter(band).count(), 2);
    assert!(
        r.rows
            .iter()
            .all(|x| x.state.as_deref() == Some("connected")),
        "{:?}",
        r.rows
    );
}

#[test]
fn an_input_refused_after_the_temporary_label_is_sent_twice_on_the_label_that_stays() {
    // foh 1 is refused on the way there, and the old label does not come
    // back: the receivers stay on the new one.
    let mut net = Net::new();
    net.keeps_case = true;
    net.refuse_back = true;
    net.refuse_subscribe = vec![("foh".into(), 1)];
    let p = net.plan("VOCAL MIC", None);
    let r = run(&mut net, &p, up_to(6), || Ok(String::new()));
    assert!(!r.ok && r.kept_new, "{r:?}");
    assert_eq!(net.label, "VOCAL MIC");
    let calls = net.sent();
    let last = calls.iter().rposition(|c| c.starts_with("rename")).unwrap();
    let foh = |c: &&&str| c.starts_with("subscribe foh 1 <- VOCAL MIC@");
    assert_eq!(calls[last..].iter().filter(foh).count(), 2, "{calls:?}");
    let said = r.steps.last().unwrap();
    assert!(
        !said.ok && said.message.contains("foh 1 · Lead") && said.message.contains("busy"),
        "{said:?}"
    );
}

#[test]
fn an_input_patched_to_the_label_the_channel_has_again_is_not_sent_to_was() {
    // TX 1 reads `lead`, the rows name `Vocal mic`: after the restore it
    // reads `lead` again, and foh 1, never sent and patched to `LEAD`
    // meanwhile, hears it. Also when the labels went through a temporary
    // one (the second rename back is the first that reads).
    for (keeps_case, nth) in [(false, 2), (true, 6)] {
        let mut net = Net::new();
        net.label = "lead".into();
        net.keeps_case = keeps_case;
        net.refuse_subscribe = vec![("band".into(), 6)];
        net.repatch = Some(Repatch {
            at: "rename",
            nth,
            row: ("foh", 1),
            to: src("LEAD", DEV),
        });
        let p = net.plan("LEAD", Some(FIRST));
        let r = run(&mut net, &p, up_to(6), || Ok(String::new()));
        assert!(!r.ok && r.restored && !r.kept_new, "{r:?}");
        assert_eq!(net.label, "lead");
        assert_eq!(net.source("foh", 1), Some(("LEAD".into(), DEV.into())));
    }
}

#[test]
fn a_receiver_that_lost_the_old_case_and_one_reply_is_sent_it_once_more() {
    // The old case is back, and Dante matches labels case aside: band 6
    // reads right all the time, but stays off until it is sent again.
    let mut net = Net::new();
    net.keeps_case = true;
    net.settle = 0;
    let p = net.plan("VOCAL MIC", None);
    // A read, a send and a read-back on the way; then one read is lost.
    net.silent = Some(("band", 4..5));
    let r = run(&mut net, &p, up_to(6), || Err("disk full".into()));
    assert!(!r.ok && says_all_is_well(&r), "{:?}", r.steps);
    assert!(
        r.rows
            .iter()
            .all(|x| x.state.as_deref() == Some("connected")),
        "{:?}",
        r.rows
    );
}

#[test]
fn a_new_case_that_stays_when_put_back_takes_every_receiver_with_it() {
    let mut net = Net::new();
    net.keeps_case = true;
    net.refuse_subscribe = vec![("foh".into(), 1)];
    // The way back: kept, the temporary label, the old case refused, the
    // new one put back.
    net.refuse_nth = vec![6];
    let p = net.plan("VOCAL MIC", None);
    let n = Cell::new(0);
    let r = run(&mut net, &p, up_to(20), stored(&n));
    assert!(!r.ok && r.restored && r.kept_new, "{r:?}");
    assert_eq!(
        (r.name.as_str(), net.label.as_str()),
        ("VOCAL MIC", "VOCAL MIC")
    );
    assert_eq!(n.get(), 1);
    for d in ["band", "stage-rack"] {
        let row = r.rows.iter().find(|x| x.rx_device == d).unwrap();
        assert!(
            row.ok && row.state.as_deref() == Some("connected"),
            "{row:?}"
        );
    }
}

#[test]
fn a_refused_label_rename_read_back_as_the_old_one_sends_nothing_else() {
    let mut net = Net::new();
    net.refuse_rename = true;
    let p = net.plan("LEAD", None);
    let n = Cell::new(0);
    let r = run(&mut net, &p, up_to(20), stored(&n));
    assert!(!r.ok && !r.restored);
    assert_eq!(r.name, FIRST);
    assert_eq!(n.get(), 0);
    assert_eq!(net.calls, vec!["rename Vocal mic -> LEAD"]);
    assert!(at(&net, FIRST));
}

#[test]
fn a_label_rename_not_read_back_is_put_back_and_nothing_is_subscribed() {
    let mut net = Net::new();
    net.refuse_rename = true;
    net.rename_reads = Some(None);
    let p = net.plan("LEAD", None);
    let n = Cell::new(0);
    let r = run(&mut net, &p, up_to(3), stored(&n));
    assert!(!r.ok && r.restored);
    assert_eq!(n.get(), 0);
    assert_eq!(
        net.sent(),
        vec!["rename Vocal mic -> LEAD", "rename LEAD -> Vocal mic"]
    );
    assert!(at(&net, FIRST));
}

#[test]
fn a_refused_subscription_puts_the_old_label_back_and_the_rows_sent_follow_it() {
    let mut net = Net::new();
    net.refuse_subscribe = vec![("foh".into(), 1)];
    let p = net.plan("LEAD", None);
    let n = Cell::new(0);
    let r = run(&mut net, &p, up_to(20), stored(&n));
    assert!(!r.ok && r.restored && !r.kept_new);
    assert_eq!(n.get(), 0, "no scene row moved");
    assert_eq!(r.name, FIRST);
    assert_eq!(net.label, FIRST);
    // band 6 went and goes back. foh 1 was refused and the rack's own row
    // never sent: both still name the old label, which is there again.
    let after: Vec<&str> = net
        .sent()
        .into_iter()
        .skip_while(|c| !c.starts_with("rename LEAD -> Vocal mic"))
        .collect();
    assert_eq!(
        after,
        vec![
            "rename LEAD -> Vocal mic",
            "subscribe band 6 <- Vocal mic@stage-rack",
        ]
    );
    assert!(
        !net.calls
            .iter()
            .any(|c| c.starts_with("subscribe stage-rack"))
    );
    assert!(at(&net, FIRST));
    let w = whats(&r);
    assert!(w.contains(&("subscription", false)));
    assert!(w.contains(&("restore name", true)));
    assert_eq!(w.last(), Some(&("restore read back", true)));
    assert_eq!(
        r.steps.last().unwrap().message,
        "3 subscription(s) back at stage-rack 1 · Vocal mic"
    );
}

#[test]
fn a_label_rename_back_that_fails_moves_every_receiver_and_the_scene_rows_on_to_the_new_label() {
    let mut net = Net::new();
    net.refuse_subscribe = vec![("foh".into(), 1)];
    net.refuse_back = true;
    let p = net.plan("LEAD", None);
    let n = Cell::new(0);
    let r = run(&mut net, &p, up_to(20), stored(&n));
    assert!(!r.ok && r.restored && r.kept_new);
    assert_eq!(r.name, "LEAD");
    assert_eq!(net.label, "LEAD");
    // The rows follow the label read back; the scene rows move once.
    assert_eq!(n.get(), 1);
    assert_eq!(net.source("band", 6), Some(("LEAD".into(), DEV.into())));
    let w = whats(&r);
    assert!(w.contains(&("restore name", false)));
    assert!(w.contains(&("restore store", true)));
    // foh 1 is refused again: said, left on the old label.
    let last = r.steps.last().unwrap();
    assert!(!last.ok && last.message.contains("foh 1"), "{last:?}");
}

#[test]
fn a_run_with_was_sends_no_rename_and_moves_the_receivers_and_scene_rows() {
    let mut net = Net::new();
    net.label = "01".into();
    let p = net.plan("01", Some(FIRST));
    assert!(p.renamed);
    let n = Cell::new(0);
    let r = run(&mut net, &p, up_to(20), stored(&n));
    assert!(r.ok, "{r:?}");
    assert_eq!(r.name, "01");
    assert_eq!(n.get(), 1);
    assert!(at(&net, "01"));
    assert!(!net.calls.iter().any(|c| c.starts_with("rename")));
    assert_eq!(whats(&r)[0], ("rename", true));
    assert_eq!(
        r.steps[0].message,
        "not sent: stage-rack 1 · 01 reads 01 already"
    );
}

#[test]
fn a_run_with_was_that_fails_puts_no_label_back_and_rolls_forward() {
    let mut net = Net::new();
    net.label = "01".into();
    net.refuse_subscribe = vec![("band".into(), 6)];
    let p = net.plan("01", Some(FIRST));
    let n = Cell::new(0);
    let r = run(&mut net, &p, up_to(20), stored(&n));
    assert!(!r.ok && r.restored && r.kept_new);
    assert_eq!(r.name, "01");
    assert!(!net.calls.iter().any(|c| c.starts_with("rename")));
    // The label read on its own is the new one: the rest follow it.
    assert!(net.calls.contains(&"name".to_string()));
    assert_eq!(n.get(), 1);
    assert_eq!(net.source("foh", 1), Some(("01".into(), DEV.into())));
    assert_eq!(
        net.source("band", 6),
        Some((FIRST.into(), DEV.into())),
        "refused twice: left on the old label"
    );
    assert!(!whats(&r).iter().any(|(w, _)| *w == "restore name"));
}

/// The refusal of a device that is not on this network when the request
/// does not say that its channel was renamed on another one.
fn not_here(device: &str) -> String {
    format!(
        "{device} is not on this network now: turn it on first; if its channel was renamed \
         on another network, ask with \"elsewhere\": true and \"was\""
    )
}

/// The site while the stage rack is not on this network (it is at another
/// one; its receivers and scene rows are here).
fn without_the_rack() -> api::Devices {
    let mut s = site();
    s.devices.remove(0);
    s
}

#[test]
fn a_was_plan_of_a_device_not_on_this_network_lists_what_names_the_old_label_here() {
    let p = plan(
        &without_the_rack(),
        &scenes(),
        &elsewhere("LEAD", "vocal mic"),
    )
    .unwrap();
    assert!(p.absent && p.renamed && p.elsewhere);
    assert_eq!(
        (
            p.device.as_str(),
            p.channel,
            p.label.as_str(),
            p.name.as_str()
        ),
        (DEV, 1, "vocal mic", "LEAD")
    );
    assert_eq!(
        rows_of(&p),
        vec![("band", 6, "Vocal mic"), ("foh", 1, "VOCAL MIC")]
    );
    assert_eq!(p.scenes[0].refs, 2);
    assert_eq!(p.not_carried, vec!["spare 2 · Spare".to_string()]);
    assert!(p.joining.is_empty() && p.joining_scenes.is_empty());
    // A remembered one is named as it was seen last.
    let mut off = without_the_rack();
    off.absent.push(api::Absent {
        device: dev("Stage-Rack", vec![], vec![]),
        ..api::Absent::default()
    });
    let p = plan(&off, &scenes(), &elsewhere("LEAD", "Vocal mic")).unwrap();
    assert_eq!(p.device, "Stage-Rack");
    // On the network it is read, whatever the request says.
    let p = plan(&site(), &scenes(), &elsewhere("LEAD", "Vocal mic")).unwrap();
    assert!(!p.absent && !p.renamed);
}

#[test]
fn a_plan_of_a_device_not_on_this_network_is_refused_when_nothing_could_be_meant() {
    let s = without_the_rack();
    let no = |d: &api::Devices, a: api::ChannelRename| plan(d, &scenes(), &a).unwrap_err();
    let was = |name: &str| elsewhere("LEAD", name);
    // It may only be switched off, with its old label: the request must say
    // that it was renamed elsewhere, whatever else it says.
    for req in [
        ask(1, "LEAD", Some("Vocal mic")),
        ask(1, "LEAD", None),
        reset(1),
    ] {
        assert_eq!(no(&s, req), not_here("stage-rack"));
    }
    // It says so, but not what the label was; or asks the device itself.
    let mut bare = was("Vocal mic");
    bare.was = None;
    assert_eq!(
        no(&s, bare),
        "stage-rack is not on this network now: \"was\" must say which label its channel had here"
    );
    let gone = api::ChannelRename {
        elsewhere: true,
        ..reset(1)
    };
    assert_eq!(
        no(&s, gone),
        "stage-rack is not on this network now: a reset is sent to the device"
    );
    // With discovery off no device is listed: that says nothing.
    let mut dark = s.clone();
    dark.enabled = false;
    assert_eq!(
        no(&dark, was("Vocal mic")),
        "stage-rack is not listed (discovery off or device gone)"
    );
    // Nothing here names it (a mistyped device or label).
    assert_eq!(
        no(&s, was("Vocal mik")),
        "nothing here names \"Vocal mik\" at stage-rack, which is not on the network"
    );
    assert!(
        no(&s, was("Vo@x")).starts_with("not a Dante channel name: was \"Vo@x\""),
        "{}",
        no(&s, was("Vo@x"))
    );
    let mut zero = was("Vocal mic");
    zero.channel = 0;
    assert_eq!(no(&s, zero), "channel numbers start at 1");
    let mut unread = s.clone();
    unread.devices[1].channels = None;
    assert!(no(&unread, was("Vocal mic")).starts_with("not read just now: foh"));
}

#[test]
fn a_device_that_came_or_went_since_the_plan_is_looked_at_again() {
    let req = elsewhere("LEAD", "Vocal mic");
    let away = plan(&without_the_rack(), &scenes(), &req).unwrap();
    let mut back = site();
    back.devices[0].channels.as_mut().unwrap().tx = tx(&["LEAD", "Hand mic"]);
    let here = plan(&back, &scenes(), &req).unwrap();
    assert_eq!(
        changed_since(&away, &here).unwrap(),
        "stage-rack is on the network now"
    );
    assert_eq!(
        changed_since(&here, &away).unwrap(),
        "stage-rack is not on the network now"
    );
}

#[test]
fn a_run_for_a_device_not_on_this_network_subscribes_and_asks_no_connection() {
    let mut net = Net::new();
    net.gone = true;
    let mut p = net.plan("LEAD", Some(FIRST));
    // A receiver may still say connected just after the rack went away.
    for r in &mut p.subscriptions {
        r.state = Some("connected".into());
    }
    let n = Cell::new(0);
    let r = run(&mut net, &p, up_to(20), stored(&n));
    assert!(r.ok, "{r:?}");
    assert_eq!(r.name, "LEAD");
    assert_eq!(n.get(), 1);
    assert_eq!(
        net.sent(),
        vec![
            "subscribe band 6 <- LEAD@stage-rack",
            "subscribe foh 1 <- LEAD@stage-rack",
        ]
    );
    // Read back once, as subscribed: there is nothing to wait for.
    assert!(!net.calls.contains(&"wait".to_string()));
    assert!(
        r.rows
            .iter()
            .all(|x| x.ok && x.state.as_deref() == Some("pending"))
    );
    assert_eq!(
        r.steps[0].message,
        "not sent: stage-rack is not on this network"
    );
}

#[test]
fn a_run_for_a_device_not_on_this_network_that_fails_still_moves_the_rest() {
    let mut net = Net::new();
    net.gone = true;
    net.refuse_subscribe = vec![("band".into(), 6)];
    let p = net.plan("LEAD", Some(FIRST));
    let n = Cell::new(0);
    let r = run(&mut net, &p, up_to(3), stored(&n));
    assert!(!r.ok && r.restored && r.kept_new, "{r:?}");
    assert_eq!(r.name, "LEAD");
    // Its label is what the request says: never asked of the device, and
    // the others follow it as for one renamed earlier.
    assert!(!net.calls.contains(&"name".to_string()));
    assert_eq!(net.source("foh", 1), Some(("LEAD".into(), DEV.into())));
    assert_eq!(n.get(), 1);
    let file = tempfile::NamedTempFile::new().unwrap().into_temp_path();
    let changes = Changes::new(file.to_path_buf());
    let what = super::super::Subject::Tx {
        device: DEV.into(),
        channel: 1,
    };
    super::super::log(&changes, "op", &what, &p, &r);
    let log = changes.list().unwrap();
    let e = log.iter().find(|e| e.what == "carry tx").unwrap();
    assert!(
        !e.ok
            && e.message.starts_with(
                "stage-rack was not on the network; rows named Vocal mic; stopped at subscription"
            ),
        "{e:?}"
    );
}

#[test]
fn the_scene_rows_move_only_for_that_device_and_label() {
    let st = Store::memory().unwrap();
    for s in scenes() {
        st.add_scene(&s).unwrap();
    }
    st.add_scene(&scene(
        "mixed",
        vec![srow("foh", 1, src("VOCAL MIC", "STAGE-RACK"))],
    ))
    .unwrap();
    let mut moved = st.carry_label(DEV, "Vocal mic", "LEAD").unwrap();
    moved.sort();
    assert_eq!(
        moved,
        vec![("mixed".to_string(), 1), ("snv".to_string(), 2)]
    );
    assert_eq!(moved_text(&moved), "scene rows mixed 1, snv 2");
    assert_eq!(moved_text(&[]), "scene rows none");
    let by_name: BTreeMap<String, api::Scene> = st
        .scenes()
        .unwrap()
        .into_iter()
        .map(|s| (s.name.clone(), s))
        .collect();
    let sources = |s: &str| -> Vec<Option<api::Source>> {
        by_name[s].rows.iter().map(|r| r.source.clone()).collect()
    };
    assert_eq!(
        sources("snv"),
        vec![src("LEAD", DEV), src("Hand mic", DEV), src("LEAD", DEV)]
    );
    // The device's spelling in the row stays; another rack's label stays.
    assert_eq!(sources("mixed"), vec![src("LEAD", "STAGE-RACK")]);
    assert_eq!(sources("pp"), vec![src("Vocal mic", "other-rack"), None]);
    // Nothing more names it: a second move moves nothing.
    assert_eq!(st.carry_label(DEV, "Vocal mic", "LEAD").unwrap(), vec![]);
}

/// The rack's TX 1 is renamed to `LEAD`; `zvukar` was left on
/// `lead@stage-rack` by an earlier rename away from it, and a scene keeps
/// that row.
fn with_joiner() -> (api::Devices, Vec<api::Scene>) {
    let mut s = site();
    s.devices.push(dev(
        "zvukar",
        vec![],
        vec![rx(1, "Solo", src("lead", DEV), Some("pending"))],
    ));
    let mut sc = scenes();
    sc.push(scene("pp2", vec![srow("zvukar", 1, src("LEAD", DEV))]));
    (s, sc)
}

#[test]
fn a_plan_lists_the_receivers_and_scene_rows_already_on_the_new_label() {
    let (s, sc) = with_joiner();
    let p = plan(&s, &sc, &ask(1, "LEAD", None)).unwrap();
    // They hear TX 1 once it is renamed: listed apart, never sent.
    assert_eq!(rows_of(&p).len(), 3);
    let v = serde_json::to_value(&p).unwrap();
    assert_eq!(
        v["joining"],
        serde_json::json!([{
            "rx_device": "zvukar",
            "rx_channel": 1,
            "rx_label": "Solo",
            "channel": "lead",
            "state": "pending"
        }])
    );
    assert_eq!(
        v["joining_scenes"],
        serde_json::json!([{ "name": "pp2", "refs": 1 }])
    );
    // A receiver or a scene row that came onto the new label since the
    // plan moves the plan.
    let confirmed = plan(&site(), &sc, &ask(1, "LEAD", None)).unwrap();
    assert!(
        changed_since(&confirmed, &p).is_some_and(|m| m.contains("already")),
        "{:?}",
        changed_since(&confirmed, &p)
    );
    let confirmed = plan(&s, &scenes(), &ask(1, "LEAD", None)).unwrap();
    assert!(
        changed_since(&confirmed, &p).is_some_and(|m| m.contains("already")),
        "{:?}",
        changed_since(&confirmed, &p)
    );
}

#[test]
fn a_receiver_already_on_the_new_label_is_never_sent_nor_put_back() {
    for refuse in [false, true] {
        let mut net = Net::new();
        net.rx
            .insert("zvukar".into(), vec![rx(1, "Solo", src("LEAD", DEV), None)]);
        if refuse {
            net.refuse_subscribe = vec![("foh".into(), 1)];
        }
        let p = net.plan("LEAD", None);
        let r = run(&mut net, &p, up_to(20), || Ok(String::new()));
        assert_eq!(r.ok, !refuse, "{r:?}");
        assert!(
            !net.calls.iter().any(|c| c.starts_with("subscribe zvukar")),
            "{:?}",
            net.calls
        );
        assert_eq!(net.source("zvukar", 1), Some(("LEAD".into(), DEV.into())));
    }
}

#[test]
fn a_was_plan_whose_channel_reads_the_new_label_in_another_case_sends_the_rename() {
    let mut net = Net::new();
    net.label = "lead".into();
    let p = net.plan("LEAD", Some(FIRST));
    let n = Cell::new(0);
    let r = run(&mut net, &p, up_to(20), stored(&n));
    assert!(r.ok, "{r:?}");
    assert_eq!(r.name, "LEAD");
    assert_eq!(net.label, "LEAD");
    assert_eq!(net.sent()[0], "rename lead -> LEAD");
    assert!(at(&net, "LEAD"));
    assert_eq!(n.get(), 1);
    // A failed step puts back the label the channel read, not `was`; the
    // rows sent go back to `was` as they were.
    let mut net = Net::new();
    net.label = "lead".into();
    net.refuse_subscribe = vec![("foh".into(), 1)];
    let p = net.plan("LEAD", Some(FIRST));
    let r = run(&mut net, &p, up_to(20), stored(&n));
    assert!(!r.ok && r.restored && !r.kept_new, "{r:?}");
    assert_eq!(r.name, "lead");
    assert_eq!(net.label, "lead");
    assert!(
        net.sent().contains(&"rename LEAD -> lead"),
        "{:?}",
        net.sent()
    );
    assert_eq!(net.source("band", 6), Some((FIRST.into(), DEV.into())));
    assert_eq!(n.get(), 1, "the scene rows did not move");
}

#[test]
fn a_label_restore_that_cannot_read_the_label_says_so_in_the_labels_words() {
    // The rename back is refused and reads back nothing, or another label.
    for (reads, said) in [
        (
            None,
            "name not read: the subscriptions are left as they are, the label was LEAD when last read",
        ),
        (
            Some("other"),
            "the label reads back as other: the subscriptions are left as they are",
        ),
    ] {
        let mut net = Net::new();
        net.refuse_back = true;
        net.refuse_subscribe = vec![("foh".into(), 1)];
        let p = net.plan("LEAD", None);
        net.rename_reads = Some(reads.map(Into::into));
        net.name_unread = true;
        let r = run(&mut net, &p, up_to(3), || Ok(String::new()));
        assert!(!r.ok && r.restored && !r.kept_new, "{r:?}");
        assert_eq!(r.steps.last().unwrap().message, said, "{reads:?}");
    }
}

#[test]
fn a_confirmed_plan_of_every_shape_plans_again_the_same() {
    // The run plans again live with `ask_again` of the confirmed plan and
    // refuses unless `changed_since` finds nothing: for an unchanged
    // network every shape of plan must come back the same.
    let reading = |labels: &[&str]| {
        let mut s = site();
        s.devices[0].channels.as_mut().unwrap().tx = tx(labels);
        s
    };
    let shapes: Vec<(&str, api::Devices, api::ChannelRename)> = vec![
        ("plain", site(), ask(1, "LEAD", None)),
        ("case only", site(), ask(1, "VOCAL MIC", None)),
        (
            "was naming the label it reads",
            site(),
            ask(1, "LEAD", Some("vocal mic")),
        ),
        (
            "was, read exactly",
            reading(&["LEAD", "Hand mic"]),
            ask(1, "LEAD", Some("Vocal mic")),
        ),
        (
            "was, read in another case",
            reading(&["lead", "Hand mic"]),
            ask(1, "LEAD", Some("Vocal mic")),
        ),
    ];
    let shapes = shapes.into_iter().chain([(
        "was, the device not on this network",
        without_the_rack(),
        elsewhere("LEAD", "vocal mic"),
    )]);
    for (shape, devices, req) in shapes {
        let confirmed = plan(&devices, &scenes(), &req).unwrap();
        let live = plan(&devices, &scenes(), &ask_again(&confirmed))
            .unwrap_or_else(|e| panic!("{shape}: {e}"));
        assert_eq!(live, confirmed, "{shape}");
        assert_eq!(changed_since(&confirmed, &live), None, "{shape}");
    }
}

#[test]
fn nothing_joins_a_label_the_channel_reads_already() {
    // The rack's TX 1 reads the new label (exactly, or in another case)
    // while `was`'s rows are carried: what names `LEAD` hears TX 1 already.
    for labels in [["LEAD", "Hand mic"], ["lead", "Hand mic"]] {
        let (mut s, sc) = with_joiner();
        s.devices[0].channels.as_mut().unwrap().tx = tx(&labels);
        let p = plan(&s, &sc, &ask(1, "LEAD", Some("Vocal mic"))).unwrap();
        assert_eq!(p.joining, vec![], "{labels:?}");
        assert_eq!(p.joining_scenes, vec![], "{labels:?}");
        assert_eq!(p.subscriptions.len(), 3, "{labels:?}");
    }
}

#[test]
fn a_case_only_was_run_says_the_label_it_renamed_from_and_put_back() {
    // TX 1 reads `lead`; `LEAD` is asked with `was` `Vocal mic`: the rename
    // goes lead -> LEAD and its restore LEAD -> lead, whatever the rows named.
    let mut net = Net::new();
    net.label = "lead".into();
    net.refuse_subscribe = vec![("foh".into(), 1)];
    let p = net.plan("LEAD", Some(FIRST));
    let r = run(&mut net, &p, up_to(20), || Ok(String::new()));
    assert!(!r.ok && r.restored && !r.kept_new, "{r:?}");
    assert_eq!(
        r.steps.last().unwrap().message,
        "3 subscription(s) back at stage-rack 1 · lead"
    );
    let file = tempfile::NamedTempFile::new().unwrap().into_temp_path();
    let changes = Changes::new(file.to_path_buf());
    let what = super::super::Subject::Tx {
        device: DEV.into(),
        channel: 1,
    };
    super::super::log(&changes, "op", &what, &p, &r);
    let log = changes.list().unwrap();
    let said = |w: &str| {
        let e = log.iter().find(|e| e.what == w).unwrap();
        (
            e.rx_label.clone(),
            e.name_before.clone(),
            e.name_asked.clone(),
        )
    };
    assert_eq!(
        said("carry tx"),
        ("lead".into(), Some("lead".into()), Some("LEAD".into()))
    );
    assert_eq!(
        said("restore tx"),
        ("LEAD".into(), Some("LEAD".into()), Some("lead".into()))
    );
}

#[test]
fn an_exact_was_runs_entry_names_the_label_the_rows_came_from() {
    // TX 1 reads `LEAD` already and the rows still name `Vocal mic`: the
    // run's own entry says so, not `LEAD -> LEAD` alone.
    let mut net = Net::new();
    net.label = "LEAD".into();
    let p = net.plan("LEAD", Some(FIRST));
    let r = run(&mut net, &p, up_to(20), || Ok(String::new()));
    assert!(r.ok, "{r:?}");
    let file = tempfile::NamedTempFile::new().unwrap().into_temp_path();
    let changes = Changes::new(file.to_path_buf());
    let what = super::super::Subject::Tx {
        device: DEV.into(),
        channel: 1,
    };
    super::super::log(&changes, "op", &what, &p, &r);
    let log = changes.list().unwrap();
    let e = log.iter().find(|e| e.what == "carry tx").unwrap();
    assert!(e.message.contains("Vocal mic"), "{e:?}");
}

/// A plan of resetting TX 1 of the rack, its rows as planned.
fn reset_plan() -> api::ChannelPlan {
    plan(&site(), &scenes(), &reset(1)).unwrap()
}

fn sent(ok: bool) -> api::ChangeResult {
    api::ChangeResult {
        ok,
        message: if ok {
            "done".into()
        } else {
            "no answer".into()
        },
        channel: None,
    }
}

#[test]
fn after_a_reset_its_rows_are_carried_to_the_default_with_their_states_from_before() {
    let p = reset_plan();
    let after = tx(&["01", "Hand mic"]);
    let Reset::Carry(step, c) = after_reset(&p, &sent(true), Some("01"), Ok(&after)) else {
        panic!("carried");
    };
    assert!(step.ok && step.what == "reset");
    assert_eq!(
        step.message,
        "stage-rack 1 · Vocal mic reset, reads stage-rack 1 · 01"
    );
    // The `was` plan: from the old label to the default, nothing renamed.
    assert_eq!(
        (c.label.as_str(), c.reads.as_str(), c.name.as_str()),
        ("Vocal mic", "01", "01")
    );
    assert!(c.renamed && !c.reset);
    // The rows and their states as planned (a connected one must read
    // connected again), the scene rows too.
    assert_eq!(c.subscriptions, p.subscriptions);
    assert_eq!(c.scenes, p.scenes);
    // An answer that failed while the label reads the default: applied.
    assert!(matches!(
        after_reset(&p, &sent(false), Some("01"), Ok(&after)),
        Reset::Carry(..)
    ));
}

#[test]
fn a_reset_that_failed_read_nothing_or_reads_its_default_already_carries_nothing() {
    let p = reset_plan();
    let after = tx(&["01", "Hand mic"]);
    let done = |r: Reset| match r {
        Reset::Done(r) => r,
        Reset::Carry(..) => panic!("nothing carried"),
    };
    let failed = done(after_reset(&p, &sent(false), Some("Vocal mic"), Ok(&after)));
    assert!(!failed.ok);
    assert_eq!(
        (failed.name.as_str(), failed.steps[0].message.as_str()),
        ("Vocal mic", "no answer")
    );
    let unread = done(after_reset(&p, &sent(true), None, Ok(&after)));
    assert!(!unread.ok && unread.steps[0].message.contains("not read back"));
    // Its default already, case aside: done, nothing more.
    let same = done(after_reset(&p, &sent(true), Some("VOCAL MIC"), Ok(&after)));
    assert!(same.ok);
    assert_eq!(same.steps.len(), 1);
}

#[test]
fn a_default_that_is_another_channels_label_or_unread_labels_leave_the_rows_and_say_so() {
    let p = reset_plan();
    let done = |r: Reset| match r {
        Reset::Done(r) => r,
        Reset::Carry(..) => panic!("nothing carried"),
    };
    // TX 2 reads "Hand mic": a default of that label is refused.
    let taken = done(after_reset(
        &p,
        &sent(true),
        Some("hand mic"),
        Ok(&tx(&["hand mic", "Hand mic"])),
    ));
    assert!(!taken.ok);
    assert_eq!(taken.name, "hand mic");
    assert_eq!(
        taken
            .steps
            .iter()
            .map(|s| (s.what.as_str(), s.ok))
            .collect::<Vec<_>>(),
        [("reset", true), ("carry", false)]
    );
    assert!(
        taken.steps[1]
            .message
            .contains("stay on \u{201c}Vocal mic\u{201d}"),
        "{}",
        taken.steps[1].message
    );
    assert!(
        taken.steps[1].message.contains("stage-rack 2 · Hand mic"),
        "{}",
        taken.steps[1].message
    );
    let unread = done(after_reset(
        &p,
        &sent(true),
        Some("01"),
        Err("no answer".into()),
    ));
    assert!(
        !unread.ok
            && unread.steps[1]
                .message
                .contains("TX labels not read after the reset")
    );
}
