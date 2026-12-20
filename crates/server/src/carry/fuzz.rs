//! A seeded random test of the carried rename (#164): whatever happens to
//! the receivers while it runs, it never says that all is well with a
//! planned input on a name it made dead. Three reviews each found rarer
//! combinations of a re-patch, a failure and a lost reply; this one makes
//! them up.
//!
//! [`Rig`] is a network with one sender (`rack`) and its receivers. During
//! a run somebody re-patches planned inputs to every kind of source, replies
//! of reads and sends are lost (the send applied or not), sends are refused
//! or clear the input, receivers go off and come back, the store fails.
//! Every run is made from its seed alone. A failure gives the seeds; `DC_FUZZ_SEED=<seed>
//! cargo test -p dcontroller --lib fuzz` plays one again, call by call.

use std::collections::BTreeMap;
use std::time::Duration;

use dcontroller_api as api;

use super::run::{Dante, Waits, run};
use crate::change::{Sent, Subscribed};
use crate::scenes::SETTLE_EVERY;

/// How many runs the test makes (about 3 s in a debug build).
const RUNS: u64 = 60_000;
/// More reads than any run makes: an input that lost its label stays off
/// until it is sent again.
const OFF: usize = 10_000;

const OLD: &str = "Vocal mic";
const OTHER: &str = "Hand mic";

/// Small and good enough (splitmix64).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// 0 to `n` - 1.
    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % n as u64).unwrap()
    }
}

/// Something that happens now and then, a few times a run.
struct Chance {
    one_in: usize,
    left: usize,
}

impl Chance {
    /// In every other run, at most `most` times.
    fn new(rng: &mut Rng, most: usize) -> Self {
        Chance {
            one_in: 2 + rng.below(30),
            left: rng.below(2) * (1 + rng.below(most)),
        }
    }

    fn now(&mut self, rng: &mut Rng) -> bool {
        let now = self.left > 0 && rng.below(self.one_in) == 0;
        self.left -= usize::from(now);
        now
    }
}

#[derive(Debug)]
struct Input {
    receiver: &'static str,
    channel: u16,
    source: Option<api::Source>,
    /// The channel it was planned with, when it was connected then.
    planned: Option<String>,
    /// Reads until it is connected.
    pending: usize,
    /// The run sent to it, and how often in this direction.
    sent: bool,
    sends: usize,
    /// The last send was answered OK.
    taken: bool,
    /// Read in this look as off for a label that had gone away, with a send
    /// left; and how many looks in a row ended so, its receiver answering.
    owed: bool,
    idle: usize,
    /// Somebody re-patched it after its receiver last answered a read: the
    /// run cannot know.
    late: bool,
}

/// What a run is of.
enum Plan {
    Device(api::RenamePlan),
    Channel(api::ChannelPlan),
}

struct Rig {
    seed: u64,
    rng: Rng,
    /// A device's rename, else its TX 1's.
    device: bool,
    /// The sender's name, its TX 1's label (TX 2's is [`OTHER`]).
    name: String,
    label: String,
    /// Every name the renamed thing had or was given by the run.
    names: Vec<String>,
    /// The name a restore puts back.
    first: String,
    /// It compares labels case aside, and an input whose label goes away
    /// stays off until it is sent again.
    keeps_case: bool,
    refuses_back: bool,
    inputs: Vec<Input>,
    /// Receivers that are off, until when.
    off: BTreeMap<&'static str, Duration>,
    clock: Duration,
    calls: usize,
    back: bool,
    /// The timeouts of each receiver in this look.
    timeouts: BTreeMap<&'static str, usize>,
    repatch: Chance,
    read_lost: Chance,
    send_lost: Chance,
    refused: Chance,
    goes_off: Chance,
    /// What went wrong on the way.
    wrong: Vec<String>,
    /// Says each call and event.
    aloud: bool,
}

fn src(label: &str, device: &str) -> Option<api::Source> {
    Some(api::Source {
        channel: label.into(),
        device: device.into(),
    })
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

impl Rig {
    /// A network and a plan on it, all from `seed`.
    fn new(seed: u64) -> (Rig, Plan) {
        let mut rng = Rng(seed);
        let device = rng.below(3) == 0;
        let keeps_case = !device && rng.below(2) == 0;
        // The new label: another one, or the same in another case; and for
        // some the rows name an earlier one (`was`).
        let new = match (device, rng.below(3)) {
            (true, _) => "stage",
            (false, 0) => "LEAD",
            (false, _) => "VOCAL MIC",
        };
        let was = !device && rng.below(4) == 0;
        let reads = match (device, was) {
            (true, _) => "rack",
            (false, false) => OLD,
            // Renamed earlier, exactly or in another case.
            (false, true) if rng.below(2) == 0 => new,
            (false, true) if new == "LEAD" => "lead",
            (false, true) => OLD,
        };
        let rows_name = if was { "01" } else { reads };
        let mut inputs = Vec::new();
        for (receiver, channel, label) in [
            ("band", 6, OLD),
            ("band", 7, OTHER),
            ("foh", 1, OTHER),
            ("rack", 1, OLD),
        ] {
            let source = if device {
                src(label, "rack")
            } else {
                src(rows_name, "rack")
            };
            inputs.push(Input {
                receiver,
                channel,
                source,
                planned: None,
                pending: if rng.below(8) == 0 { OFF } else { 0 },
                sent: false,
                sends: 0,
                taken: false,
                owed: false,
                idle: 0,
                late: false,
            });
        }
        let mut rig = Rig {
            seed,
            device,
            name: "rack".into(),
            label: if device { OLD } else { reads }.into(),
            names: vec![rows_name.into(), reads.into(), new.into()],
            first: reads.into(),
            keeps_case,
            refuses_back: rng.below(6) == 0,
            inputs,
            off: BTreeMap::new(),
            clock: Duration::ZERO,
            calls: 0,
            back: false,
            timeouts: BTreeMap::new(),
            repatch: Chance::new(&mut rng, 4),
            read_lost: Chance::new(&mut rng, 4),
            send_lost: Chance::new(&mut rng, 3),
            refused: Chance::new(&mut rng, 4),
            goes_off: Chance::new(&mut rng, 2),
            wrong: Vec::new(),
            aloud: false,
            rng,
        };
        for n in 0..rig.inputs.len() {
            let i = &rig.inputs[n];
            let heard = i.source.as_ref().map(|s| s.channel.clone());
            rig.inputs[n].planned = heard.filter(|_| rig.connected(i));
        }
        let rows = rig.inputs.iter().map(|i| api::Carried {
            rx_device: i.receiver.into(),
            rx_channel: i.channel,
            rx_label: format!("{} {}", i.receiver, i.channel),
            channel: i.source.as_ref().unwrap().channel.clone(),
            state: Some(
                if i.planned.is_some() {
                    "connected"
                } else {
                    "pending"
                }
                .into(),
            ),
        });
        let subscriptions = rows.collect();
        let plan = if device {
            Plan::Device(api::RenamePlan {
                device: "rack".into(),
                name: new.into(),
                subscriptions,
                ..api::RenamePlan::default()
            })
        } else {
            Plan::Channel(api::ChannelPlan {
                device: "rack".into(),
                channel: 1,
                label: rows_name.into(),
                reads: reads.into(),
                name: new.into(),
                renamed: reads == new,
                subscriptions,
                ..api::ChannelPlan::default()
            })
        };
        (rig, plan)
    }

    fn say(&self, what: impl FnOnce() -> String) {
        if self.aloud {
            println!("{:>4} {}", self.clock.as_secs(), what());
        }
    }

    /// Whether `s` is the renamed thing under one of its names; which.
    fn names(&self, s: &api::Source) -> Option<String> {
        let name = if self.device {
            &s.device
        } else if same(&s.device, "rack") {
            &s.channel
        } else {
            return None;
        };
        self.names
            .iter()
            .any(|n| same(n, name))
            .then(|| name.clone())
    }

    /// The name the renamed thing has now.
    fn live(&self) -> &str {
        if self.device { &self.name } else { &self.label }
    }

    fn is_dead(&self, s: &api::Source) -> bool {
        self.names(s).is_some_and(|n| !same(&n, self.live()))
    }

    /// The label went through a temporary one.
    fn went_away(&self) -> bool {
        self.names.iter().any(|n| n.ends_with(" X1"))
    }

    fn connected(&self, i: &Input) -> bool {
        i.pending == 0
            && i.source.as_ref().is_some_and(|s| {
                same(&s.device, &self.name)
                    && (same(&s.channel, &self.label) || same(&s.channel, OTHER))
            })
    }

    /// Whether `i` was connected when planned, to what it is on now (`s`)
    /// under the name that had then.
    fn was_heard(&self, i: &Input, s: &api::Source) -> bool {
        let heard = i.planned.as_ref();
        heard.is_some_and(|c| !self.device || *c == s.channel) && !self.is_dead(s)
    }

    /// Whatever else happens at this moment.
    fn meanwhile(&mut self) {
        self.calls += 1;
        assert!(self.calls < 5_000, "seed {}: it does not end", self.seed);
        if self.repatch.now(&mut self.rng) {
            let names = self.names.clone();
            let name = &names[self.rng.below(names.len())];
            let to = match (self.rng.below(5), self.device) {
                (0, _) => None,
                (1, _) => src("Click", "player"),
                (2, true) => src(OLD, name),
                (_, true) => src(OTHER, name),
                (2, false) => src(OTHER, "rack"),
                (_, false) => src(name, "rack"),
            };
            let n = self.rng.below(self.inputs.len());
            let pending = self.rng.below(3);
            let i = &mut self.inputs[n];
            (i.source, i.pending, i.late) = (to, pending, true);
            let i = &self.inputs[n];
            self.say(|| format!("  somebody: {} {} on {:?}", i.receiver, i.channel, i.source));
        }
        if self.goes_off.now(&mut self.rng) {
            let n = self.rng.below(self.inputs.len());
            let long = Duration::from_secs(1 + self.rng.next() % 20);
            let receiver = self.inputs[n].receiver;
            self.off.insert(receiver, self.clock + long);
            self.say(|| format!("  {receiver} goes off for {long:?}"));
        }
    }

    /// `receiver` does not answer: a second is gone.
    fn timeout(&mut self, receiver: &'static str) {
        self.clock += Duration::from_secs(1);
        let n = self.timeouts.entry(receiver).or_default();
        *n += 1;
        if *n > 1 {
            self.wrong
                .push(format!("two timeouts of {receiver} in one look"));
        }
    }

    fn is_off(&self, receiver: &str) -> bool {
        self.off.get(receiver).is_some_and(|t| *t > self.clock)
    }

    /// The receiver called `device` (the sender is one, under either name).
    fn receiver(&self, device: &str) -> &'static str {
        match device {
            "band" => "band",
            "foh" => "foh",
            _ => "rack",
        }
    }

    /// The run turned back: the sends are counted anew.
    fn turns_back(&mut self) {
        if !self.back {
            self.back = true;
            self.timeouts.clear();
            for i in &mut self.inputs {
                (i.sends, i.taken, i.owed, i.idle) = (0, false, false, 0);
            }
        }
    }

    /// What is wrong at the end with what the run says (`r`).
    fn check(&mut self, r: &api::RenameResult) {
        let failed: Vec<&api::RenameStep> = r
            .steps
            .iter()
            .filter(|s| !s.ok && (r.ok || s.what.starts_with("restore")))
            .collect();
        let well = r.ok || r.restored && failed.is_empty();
        if !r.ok && !r.restored {
            return;
        }
        // A restore puts rows that named an earlier label back on it.
        let home = |s: &api::Source| !self.device && s.channel == "01" && !r.ok && !r.kept_new;
        let mut wrong = Vec::new();
        for i in self.inputs.iter().filter(|i| !i.late) {
            let me = format!("{} {}", i.receiver, i.channel);
            let bad = match &i.source {
                Some(s) if self.is_dead(s) && !home(s) => "on a dead name",
                None if i.sent => "on nothing after a send",
                // Somebody's, as the steps say (or not read at the last look).
                Some(s) if self.names(s).is_none() => {
                    let left = r.steps.iter().filter(|s| s.what == "left");
                    if !left
                        .chain(failed.iter().copied())
                        .any(|s| s.message.contains(&me))
                    {
                        wrong.push(format!("{me}: somebody's input is not said"));
                    }
                    continue;
                }
                Some(s) if !self.connected(i) && self.was_heard(i, s) => "silent",
                _ => continue,
            };
            if well {
                wrong.push(format!("all is well with {me} {bad}"));
            } else if !failed.iter().any(|s| s.message.contains(&me)) {
                wrong.push(format!("{me} {bad} is in no failed step"));
            }
        }
        self.wrong.extend(wrong);
        if self.clock > Duration::from_secs(60) {
            self.wrong.push(format!("it took {:?}", self.clock));
        }
    }
}

impl Dante for Rig {
    fn read_rx(&mut self, device: &str) -> Result<Vec<api::RxChannel>, String> {
        self.meanwhile();
        let receiver = self.receiver(device);
        if self.is_off(receiver) || self.read_lost.now(&mut self.rng) {
            self.say(|| format!("read {receiver}: no reply"));
            self.timeout(receiver);
            return Err("read: no reply".into());
        }
        let mut out = Vec::new();
        for n in 0..self.inputs.len() {
            let i = &self.inputs[n];
            if i.receiver != receiver {
                continue;
            }
            let state = if self.connected(i) {
                "connected"
            } else {
                "pending"
            };
            out.push(api::RxChannel {
                channel: i.channel,
                label: String::new(),
                source: i.source.clone(),
                state: i.source.as_ref().map(|_| state.into()),
                status: i.source.as_ref().map(|_| state.into()),
            });
            // The label is back, its receiver is not: the run has to send it.
            let owed = i.pending == OFF
                && i.sends < 2
                && self.went_away()
                && (i.sent || self.names[0] != "01")
                && i.source
                    .as_ref()
                    .is_some_and(|s| self.names(s).is_some() && !self.is_dead(s));
            let i = &mut self.inputs[n];
            i.late = false;
            i.owed = owed;
            if i.pending < OFF {
                i.pending = i.pending.saturating_sub(1);
            }
        }
        Ok(out)
    }

    fn rename(&mut self, from: &str, to: &str) -> Sent {
        self.meanwhile();
        if to == self.first && from != to {
            self.turns_back();
        }
        self.names.push(to.into());
        let before = self.live().to_owned();
        let refused = self.refuses_back && to == self.first;
        let kept = self.keeps_case && same(&before, to);
        if !refused && !kept {
            if self.device {
                self.name = to.into();
            } else {
                self.label = to.into();
            }
            for n in 0..self.inputs.len() {
                let i = &self.inputs[n];
                let Some(s) = i.source.clone() else { continue };
                if self.device && i.receiver == "rack" && same(&s.device, &before) {
                    // A device moves its own subscriptions.
                    self.inputs[n].source = src(&s.channel, to);
                } else if self.keeps_case && self.names(&s).is_some_and(|l| same(&l, &before)) {
                    self.inputs[n].pending = OFF;
                }
            }
        }
        let back = self.live().to_owned();
        self.say(|| format!("rename {from} to {to}: reads {back}"));
        Sent {
            result: api::ChangeResult {
                ok: back == to,
                message: "rename".into(),
                channel: None,
            },
            before: Some(before),
            back: Some(back),
            answered: !refused,
        }
    }

    fn name(&mut self, _current: &str) -> Option<String> {
        self.meanwhile();
        self.turns_back();
        Some(self.live().to_owned())
    }

    fn labels(&mut self) -> Result<Vec<String>, String> {
        Ok(vec![self.label.clone(), OTHER.into()])
    }

    fn subscribe(&mut self, change: &api::SubscriptionChange) -> Subscribed {
        let receiver = self.receiver(&change.rx_device);
        let to = change.source.clone();
        let n = (0..self.inputs.len())
            .find(|n| {
                self.inputs[*n].receiver == receiver && self.inputs[*n].channel == change.rx_channel
            })
            .unwrap();
        let me = format!("{receiver} {}", change.rx_channel);
        let i = &self.inputs[n];
        match &i.source {
            Some(s) if self.names(s).is_none() => {
                self.wrong
                    .push(format!("{me}: wrote over somebody's source"));
            }
            None if !i.sent => {
                self.wrong
                    .push(format!("{me}: sent, though somebody took it off"));
            }
            Some(s)
                if !i.sent && !self.is_dead(s) && to.as_ref().is_some_and(|t| self.is_dead(t)) =>
            {
                self.wrong
                    .push(format!("{me}: sent off the live name, where it was right"));
            }
            // After a label that went away it reads right and may be off.
            now if i.sends > 0 && *now == to && (i.taken || !self.went_away()) => {
                self.wrong
                    .push(format!("{me}: sent again, though it was there"));
            }
            _ => {}
        }
        let i = &mut self.inputs[n];
        i.sent = true;
        i.sends += 1;
        (i.owed, i.idle) = (false, 0);
        if i.sends == 3 {
            self.wrong.push(format!("{me}: sent three times one way"));
        }
        let off = self.is_off(receiver);
        let lost = off || self.send_lost.now(&mut self.rng);
        let refused = !lost && self.refused.now(&mut self.rng);
        // A lost one may be there all the same, a refused one may clear the
        // input; either may be read back or not.
        let applied = if lost {
            !off && self.rng.below(2) == 0
        } else {
            !refused
        };
        let pending = self.rng.below(3);
        let clears = refused && self.rng.below(3) == 0;
        let i = &mut self.inputs[n];
        i.taken = !lost && !refused;
        if applied {
            (i.source, i.pending) = (to, pending);
        } else if clears {
            i.source = None;
        }
        let read_back = !off && (!lost || self.rng.below(2) == 0);
        let channel = read_back.then(|| api::RxChannel {
            channel: change.rx_channel,
            source: self.inputs[n].source.clone(),
            ..api::RxChannel::default()
        });
        self.say(|| {
            let now = &self.inputs[n].source;
            format!(
                "send {me} to {:?}: lost {lost}, refused {refused}, now {now:?}",
                change.source
            )
        });
        if lost {
            self.timeout(receiver);
        }
        self.meanwhile();
        Subscribed {
            result: api::ChangeResult {
                ok: !lost && !refused,
                message: if lost { "no reply" } else { "refused" }.into(),
                channel,
            },
            answered: !lost,
        }
    }

    fn wait(&mut self) {
        self.clock += SETTLE_EVERY;
        for i in &mut self.inputs {
            let owed = i.owed && !self.timeouts.contains_key(i.receiver);
            i.idle = if owed { i.idle + 1 } else { 0 };
            if i.idle == 2 {
                self.wrong.push(format!(
                    "{} {}: off, and not sent again though it answers",
                    i.receiver, i.channel
                ));
            }
        }
        self.timeouts.clear();
        self.meanwhile();
    }

    fn elapsed(&mut self) -> Duration {
        self.clock
    }
}

/// The run of `seed`: what it says, and what is wrong with that.
fn one(seed: u64, aloud: bool) -> (api::RenameResult, Vec<String>) {
    let (mut rig, plan) = Rig::new(seed);
    rig.aloud = aloud;
    let stores = rig.rng.below(3) > 0;
    let store = || {
        if stores {
            Ok(String::new())
        } else {
            Err("disk full".into())
        }
    };
    let s = Duration::from_secs;
    let waits = Waits {
        forward: s(8),
        back: s(6),
        ..super::WAITS
    };
    let r = match &plan {
        Plan::Device(p) => run(&mut rig, p, waits, store),
        Plan::Channel(p) => run(&mut rig, p, waits, store),
    };
    rig.check(&r);
    (r, rig.wrong)
}

#[test]
fn a_run_never_says_all_is_well_with_an_input_on_a_dead_name_whatever_happens() {
    if let Ok(seed) = std::env::var("DC_FUZZ_SEED") {
        let (r, wrong) = one(seed.parse().unwrap(), true);
        panic!("seed {seed}: {wrong:?}\n{r:#?}");
    }
    // What is wrong, without the input it is wrong with: the seeds.
    let mut wrong: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    let (mut ok, mut back, mut in_part) = (0u64, 0u64, 0u64);
    for seed in 0..RUNS {
        let (r, found) = one(seed, false);
        if r.ok {
            ok += 1;
        } else if r
            .steps
            .iter()
            .all(|s| s.ok || !s.what.starts_with("restore"))
        {
            back += 1;
        } else {
            in_part += 1;
        }
        for w in found {
            let kind = ["band 6", "band 7", "foh 1", "rack 1"]
                .iter()
                .fold(w, |w, i| w.replace(i, "an input"));
            let seeds = wrong.entry(kind).or_default();
            if seeds.last() != Some(&seed) {
                seeds.push(seed);
            }
        }
    }
    let said: Vec<String> = wrong
        .iter()
        .map(|(kind, seeds)| {
            let first = &seeds[..seeds.len().min(5)];
            format!("{kind}: {} run(s), seeds {first:?}", seeds.len())
        })
        .collect();
    assert!(wrong.is_empty(), "\n{}", said.join("\n"));
    // It ran into all of it: runs that end well, put all back, or say what
    // they could not.
    for (n, what) in [(ok, "ok"), (back, "put back"), (in_part, "in part")] {
        assert!(n > RUNS / 20, "{what}: {n} of {RUNS}");
    }
}
