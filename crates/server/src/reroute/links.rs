//! A confirmed re-route also moves the re-routed receivers' resend links
//! (#217 with #219, decided 9.12.2026 issuecomment-7564379951). dstack
//! keeps a receiver's links by its source's name, and a rename moves
//! nothing: after a source is renamed, the link on the old name asks
//! nobody, so recovery stops on the re-routed line. Only inside the
//! confirmed re-route, never on its own: for each receiving device that
//! the run re-routed a channel of and whose fresh resend read has the link
//! from the old name on, the link is switched off for the old name, then
//! on for the new one, each through the one switch path
//! ([`crate::resend::Switcher`]: read, `d5 b9`, read back, logged in
//! Changes by the re-route's user).
//!
//! A receiver from dstack v0.6.313 (#164) links the new name by itself and
//! keeps only the links switched off: there the switched-off link moves.
//! Its read lists no link of a source it has no flow from now, so the old
//! name is switched on: it was off when that changed something (and the
//! receiver forgets a name that is gone), and only then the new one is
//! switched off. A link that was on is no change and in no log.

use dstack::info::resend_links::Ability;
use tracing::{info, warn};

use crate::resend::{Done, Read, Switcher, fresh, line_state};

/// One link switch, as a re-route asks it: the receiver, the source, on
/// or off, and why (the Changes line names the re-route). Whether it was
/// taken, and its words.
pub trait Switch {
    fn switch(&mut self, receiver: &str, source: &str, on: bool, because: &str) -> (bool, String);
    /// Switches an automatic receiver's link on: [`cleared`] of it.
    fn clear_off(&mut self, receiver: &str, source: &str, because: &str) -> Option<(bool, String)>;
}

/// What switching a link on that may have been off came to: `None` when it
/// was on already (also for a slot listed off for its counts alone), else whether it was taken, and its words.
pub fn cleared(done: &Done) -> Option<(bool, String)> {
    (!done.unchanged).then(|| (done.ok, done.message.clone()))
}

/// A re-routed receiver whose link may have to move.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Due {
    pub receiver: String,
    /// Its links are automatic: only one switched off moves.
    pub automatic: bool,
}

/// What the re-route did to one receiver's link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moved {
    pub receiver: String,
    /// The old name's switch, then the new one's: off, then on; of an
    /// automatic receiver on (forgotten), then off.
    pub old: (bool, String),
    pub new: (bool, String),
}

/// The receiving devices whose links a run's outcome asks to move: those
/// it re-routed a channel of; `None` for a refused run or one that moved
/// none (both re-route routes ask this).
pub fn due(r: &Result<super::Outcome, String>) -> Option<&[String]> {
    r.as_ref()
        .ok()
        .map(|o| o.moved.as_slice())
        .filter(|m| !m.is_empty())
}

/// Runs `work` with the receiving devices a run's outcome asks to move
/// ([`due`]) on a thread of its own (a far bridge's re-route answers its
/// sender first); whether it started. `what` names the re-route in the
/// log when no thread starts.
pub fn spawn_if_due(
    r: &Result<super::Outcome, String>,
    what: &str,
    work: impl FnOnce(Vec<String>) + Send + 'static,
) -> bool {
    let Some(moved) = due(r).map(<[String]>::to_vec) else {
        return false;
    };
    match std::thread::Builder::new()
        .name("reroute-links".into())
        .spawn(move || work(moved))
    {
        Ok(_) => true,
        Err(e) => {
            warn!(reroute = %what, error = %e, "reroute: the resend links cannot be moved");
            false
        }
    }
}

/// The receiving devices among `moved` (those the run re-routed a channel
/// of) whose read in `reads` has the link from `old` on, as `moved` names
/// them; every automatic one that asks (its read cannot say).
pub fn to_move(reads: &[Read], moved: &[String], old: &str) -> Vec<Due> {
    moved
        .iter()
        .filter_map(|rx| {
            let r = reads.iter().find(|r| r.device.eq_ignore_ascii_case(rx))?;
            let due = if r.automatic {
                r.state.ability == Ability::Asks
            } else {
                line_state(&r.state, old, false).0
            };
            due.then(|| Due {
                receiver: rx.clone(),
                automatic: r.automatic,
            })
        })
        .collect()
}

/// Moves each receiver's link from `old` to `new` on `sw`: off for the
/// old name first (it frees one of the receiver's links), then on for the
/// new one, also when the first was not taken (the old name is gone, the
/// new line needs its link). An automatic receiver's only when the old
/// name's was switched off; one that gave no answer to that is said, and
/// nothing is switched off for the new name.
pub fn move_with(sw: &mut impl Switch, receivers: &[Due], old: &str, new: &str) -> Vec<Moved> {
    let because = format!("with the re-route of {old} to {new}");
    receivers
        .iter()
        .filter_map(|due| {
            let rx = due.receiver.as_str();
            let (old, new) = if due.automatic {
                match sw.clear_off(rx, old, &because)? {
                    (true, words) => ((true, words), sw.switch(rx, new, false, &because)),
                    failed => (failed.clone(), failed),
                }
            } else {
                (
                    sw.switch(rx, old, false, &because),
                    sw.switch(rx, new, true, &because),
                )
            };
            Some(Moved {
                receiver: rx.to_owned(),
                old,
                new,
            })
        })
        .collect()
}

/// The moves in words: `resend links moved to new: obs`, and the ones not
/// moved with why; `None` when there were none.
pub fn summary(moves: &[Moved], new: &str) -> Option<String> {
    if moves.is_empty() {
        return None;
    }
    let (done, not): (Vec<&Moved>, Vec<&Moved>) = moves.iter().partition(|m| m.new.0);
    let mut parts = Vec::new();
    if !done.is_empty() {
        let names: Vec<&str> = done.iter().map(|m| m.receiver.as_str()).collect();
        parts.push(format!("resend links moved to {new}: {}", names.join(", ")));
    }
    if !not.is_empty() {
        let why: Vec<String> = not
            .iter()
            .map(|m| format!("{} ({})", m.receiver, m.new.1))
            .collect();
        parts.push(format!("resend links not moved: {}", why.join(", ")));
    }
    Some(parts.join("; "))
}

/// The live switch: the one switch path, by `user`.
struct Live<'a> {
    s: &'a crate::Shared,
    switcher: &'a Switcher,
    user: &'a str,
}

impl Switch for Live<'_> {
    fn switch(&mut self, receiver: &str, source: &str, on: bool, because: &str) -> (bool, String) {
        let req = dcontroller_api::resend::ResendSwitch {
            receiver: receiver.to_owned(),
            source: source.to_owned(),
            on,
        };
        let r = self.switcher.switch_for(
            &self.s.dante,
            &self.s.resend,
            &self.s.changes,
            self.user,
            &req,
            because,
        );
        (r.ok, r.message)
    }

    fn clear_off(&mut self, receiver: &str, source: &str, because: &str) -> Option<(bool, String)> {
        cleared(&self.switcher.clear_off(
            &self.s.dante,
            &self.s.resend,
            &self.s.changes,
            self.user,
            (receiver, source),
            because,
        ))
    }
}

/// After the confirmed re-route of `old` to `new` by `user` that moved a
/// channel of each device in `moved`: the links moved, said in the log.
pub fn after(s: &crate::Shared, user: &str, old: &str, new: &str, moved: &[String]) -> Vec<Moved> {
    let reads = fresh(&s.resend, std::time::Instant::now());
    let receivers = to_move(&reads, moved, old);
    if receivers.is_empty() {
        return Vec::new();
    }
    info!(%user, %old, %new, ?receivers, "reroute: moving the receivers' resend links");
    let mut live = Live {
        s,
        switcher: &s.resend_switch,
        user,
    };
    let moves = move_with(&mut live, &receivers, old, new);
    match summary(&moves, new) {
        Some(words) if moves.iter().all(|m| m.new.0) => {
            info!(%user, %old, %new, %words, "reroute: resend links")
        }
        Some(words) => warn!(%user, %old, %new, %words, "reroute: resend links"),
        None => {}
    }
    moves
}

#[cfg(test)]
mod tests {
    use super::*;
    use dstack::info::resend_links::{Name, ResendState, SlotState};

    fn state(links: &[&str]) -> ResendState {
        ResendState {
            ability: dstack::info::resend_links::Ability::Asks,
            links: links.iter().map(|n| Name::new(n)).collect(),
            links_total: u16::try_from(links.len()).unwrap(),
            ..ResendState::default()
        }
    }

    fn read(device: &str, automatic: bool, state: ResendState) -> Read {
        Read {
            device: device.into(),
            state,
            automatic,
            at: std::time::Instant::now(),
        }
    }

    fn due_(receiver: &str, automatic: bool) -> Due {
        Due {
            receiver: receiver.into(),
            automatic,
        }
    }

    #[test]
    fn only_a_moved_receiver_with_its_link_on_from_the_old_name_moves() {
        let reads = vec![
            read("OBS", false, state(&["nb-bridge", "mbc"])),
            read("mics", false, state(&["mbc"])),
            read("unmoved", false, state(&["nb-bridge"])),
        ];
        // Case aside on both names; a receiver that was not re-routed, one
        // whose link from the old name is off and one that does not answer
        // are left alone.
        let moved = ["obs".to_owned(), "mics".to_owned(), "silent".to_owned()];
        assert_eq!(to_move(&reads, &moved, "NB-Bridge"), [due_("obs", false)]);
        assert!(to_move(&reads, &moved, "nobody").is_empty());
        // A slot alone (its link off) is no link to move.
        let mut slotted = state(&[]);
        slotted.slots.push(dstack::info::resend_links::SlotEntry {
            slot: 1,
            state: SlotState::Off,
            target: None,
            lease_left_ms: 0,
            source: Name::new("nb-bridge"),
            counts: Default::default(),
        });
        assert!(to_move(&[read("obs", false, slotted)], &moved, "nb-bridge").is_empty());
    }

    #[test]
    fn an_automatic_receiver_that_asks_is_asked_whether_its_link_was_off() {
        // dstack from v0.6.313 lists no link of a source it has no flow
        // from now, so its read cannot say: the move asks it.
        let low = ResendState {
            ability: dstack::info::resend_links::Ability::LowLatency,
            ..state(&[])
        };
        let reads = vec![read("obs", true, state(&[])), read("mics", true, low)];
        let moved = ["obs".to_owned(), "mics".to_owned()];
        assert_eq!(to_move(&reads, &moved, "nb-bridge"), [due_("obs", true)]);
    }

    use crate::resend::{Link, switch_with};
    use dstack::info::resend_links::{Outcome, SwitchAsk, Switched};
    use dstack::resend::links::{Decision, decide};

    /// A stand-in for the receiving devices on the network: each one's
    /// links on (by source name; at most 8, as dstack keeps them) and the
    /// devices that cannot save a change. A switch goes through the real
    /// read → switch → read flow (`resend::switch_with`, its words
    /// `resend::outcome`) over the device's state; every switch asked is
    /// kept.
    #[derive(Default)]
    struct Rig {
        links: std::collections::HashMap<String, Vec<String>>,
        /// The links an automatic receiver has switched off.
        offs: std::collections::HashMap<String, Vec<String>>,
        unsaved: Vec<String>,
        asked: Vec<(String, String, bool, String)>,
    }

    struct Rx<'a> {
        links: &'a mut Vec<String>,
        unsaved: bool,
        source: String,
    }

    impl Link for Rx<'_> {
        fn read(&mut self) -> Result<ResendState, String> {
            let mut names: Vec<&str> = self.links.iter().map(String::as_str).collect();
            names.sort_unstable();
            Ok(state(&names))
        }
        fn switch(&mut self, on: bool) -> Result<Switched, String> {
            let has = self.links.contains(&self.source);
            let outcome = match (on, has) {
                // dstack checks the room before it saves.
                (false, true) if self.unsaved => Outcome::NotSaved,
                (true, false) if self.links.len() >= 8 => Outcome::TooMany,
                (true, false) if self.unsaved => Outcome::NotSaved,
                (true, false) => {
                    self.links.push(self.source.clone());
                    Outcome::Done
                }
                (false, true) => {
                    self.links.retain(|l| *l != self.source);
                    Outcome::Done
                }
                _ => Outcome::Unchanged,
            };
            Ok(Switched {
                outcome,
                on: u8::from(on),
                sequence: 1,
                tag: 1,
                linked: self.links.contains(&self.source),
                links_total: u16::try_from(self.links.len()).unwrap(),
                source: Name::new(&self.source),
            })
        }
    }

    /// An automatic receiver with no flow from the source, by dstack's own
    /// rule of a switch ([`decide`]) over the links it has switched off.
    struct Auto<'a>(&'a mut Vec<String>, &'a str);

    impl Link for Auto<'_> {
        fn read(&mut self) -> Result<ResendState, String> {
            Ok(state(&[]))
        }
        fn switch(&mut self, on: bool) -> Result<Switched, String> {
            let ask = SwitchAsk {
                tag: 1,
                on: u8::from(on),
                receiver: Name::new("rx"),
                source: Some(Name::new(self.1)),
            };
            let outcome = match decide(Ability::Asks, self.0, &ask) {
                Decision::Keep(o) => o,
                Decision::Change(off) => {
                    *self.0 = off;
                    Outcome::Done
                }
            };
            Ok(Switched {
                outcome,
                on: u8::from(on),
                sequence: 1,
                tag: 1,
                linked: !self.0.iter().any(|n| n == self.1),
                links_total: 0,
                source: Name::new(self.1),
            })
        }
    }

    impl Switch for Rig {
        fn switch(
            &mut self,
            receiver: &str,
            source: &str,
            on: bool,
            because: &str,
        ) -> (bool, String) {
            self.asked
                .push((receiver.into(), source.into(), on, because.into()));
            if let Some(off) = self.offs.get_mut(receiver) {
                let done = switch_with(&mut Auto(off, source), source, on, true);
                return (done.ok, done.message);
            }
            let unsaved = self.unsaved.iter().any(|f| f == receiver);
            let mut rx = Rx {
                links: self.links.entry(receiver.to_owned()).or_default(),
                unsaved,
                source: source.to_ascii_lowercase(),
            };
            let done = switch_with(&mut rx, source, on, false);
            (done.ok, done.message)
        }

        fn clear_off(
            &mut self,
            receiver: &str,
            source: &str,
            because: &str,
        ) -> Option<(bool, String)> {
            let mut rx = Auto(self.offs.entry(receiver.to_owned()).or_default(), source);
            let r = cleared(&switch_with(&mut rx, source, true, true));
            if r.is_some() {
                self.asked
                    .push((receiver.into(), source.into(), true, because.into()));
            }
            r
        }
    }

    #[test]
    fn a_run_asks_its_links_moved_only_when_it_re_routed_a_channel() {
        let ran = Ok(super::super::Outcome {
            moved: vec!["obs".into()],
            ..Default::default()
        });
        assert_eq!(due(&ran), Some(&["obs".to_owned()][..]));
        assert_eq!(due(&Ok(super::super::Outcome::default())), None);
        assert_eq!(due(&Err("the receivers changed".into())), None);
        // The far bridge's path: the move on a thread of its own, only then.
        let (tx, rx) = std::sync::mpsc::channel();
        let send =
            |tx: std::sync::mpsc::Sender<Vec<String>>| move |m: Vec<String>| tx.send(m).unwrap();
        assert!(spawn_if_due(&ran, "a to b", send(tx.clone())));
        assert_eq!(
            rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap(),
            ["obs"]
        );
        assert!(!spawn_if_due(
            &Err("refused".into()),
            "a to b",
            send(tx.clone())
        ));
        assert!(!spawn_if_due(
            &Ok(super::super::Outcome::default()),
            "a to b",
            send(tx)
        ));
        assert!(
            rx.recv_timeout(std::time::Duration::from_millis(200))
                .is_err()
        );
    }

    #[test]
    fn each_link_is_switched_off_for_the_old_name_then_on_for_the_new_one_and_said() {
        let mut rig = Rig::default();
        rig.links.insert("obs".into(), vec!["nb-bridge".into()]);
        // mics holds 8 links, the old name's among them, and cannot save a
        // change: its off is refused, so the new name finds no room.
        let mut eight: Vec<String> = (1..8).map(|k| format!("s{k}")).collect();
        eight.push("nb-bridge".into());
        rig.links.insert("mics".into(), eight.clone());
        rig.unsaved.push("mics".into());
        let moves = move_with(
            &mut rig,
            &[due_("obs", false), due_("mics", false)],
            "nb-bridge",
            "nb-studio",
        );
        let why = "with the re-route of nb-bridge to nb-studio";
        let ask = |rx: &str, src: &str, on| (rx.to_owned(), src.to_owned(), on, why.to_owned());
        assert_eq!(
            rig.asked,
            [
                ask("obs", "nb-bridge", false),
                ask("obs", "nb-studio", true),
                ask("mics", "nb-bridge", false),
                ask("mics", "nb-studio", true),
            ]
        );
        // obs: off for the old name, on for the new one, read back.
        assert_eq!(moves[0].old, (true, "switched off".to_owned()));
        assert_eq!(moves[0].new, (true, "switched on".to_owned()));
        assert_eq!(rig.links["obs"], ["nb-studio"]);
        // mics: its off refused (nothing saved), its on finds 8 links on;
        // both said with the device's words, its links as they were.
        assert!(!moves[1].old.0);
        assert!(
            moves[1].old.1.starts_with("refused: not_saved"),
            "{}",
            moves[1].old.1
        );
        assert!(!moves[1].new.0);
        assert_eq!(rig.links["mics"], eight);
        assert_eq!(
            summary(&moves, "nb-studio").as_deref(),
            Some(
                "resend links moved to nb-studio: obs; resend links not moved: mics (refused: too_many (8 links are on already))"
            )
        );
        assert_eq!(summary(&[], "nb-studio"), None);
    }

    #[test]
    fn an_automatic_receiver_keeps_off_what_was_switched_off_and_nothing_else_is_said() {
        let mut rig = Rig::default();
        rig.offs.insert("obs".into(), vec!["nb-bridge".into()]);
        rig.offs.insert("mics".into(), Vec::new());
        let moves = move_with(
            &mut rig,
            &[due_("obs", true), due_("mics", true)],
            "nb-bridge",
            "nb-studio",
        );
        // obs: the old name forgotten, the new one switched off. mics: on
        // by itself for the new name, nothing switched, nothing said.
        assert_eq!(rig.offs["obs"], ["nb-studio"]);
        assert!(rig.offs["mics"].is_empty());
        let why = "with the re-route of nb-bridge to nb-studio";
        assert_eq!(
            rig.asked,
            [
                ("obs".into(), "nb-bridge".into(), true, why.to_owned()),
                ("obs".into(), "nb-studio".into(), false, why.to_owned()),
            ]
        );
        assert_eq!(
            moves,
            [Moved {
                receiver: "obs".into(),
                old: (true, "switched on".into()),
                new: (true, "switched off".into()),
            }]
        );
        assert_eq!(
            summary(&moves, "nb-studio").as_deref(),
            Some("resend links moved to nb-studio: obs")
        );
    }

    #[test]
    fn an_automatic_receiver_that_does_not_answer_is_said_and_not_switched() {
        struct Mute(u32);
        impl Switch for Mute {
            fn switch(&mut self, _: &str, _: &str, _: bool, _: &str) -> (bool, String) {
                self.0 += 1;
                (true, String::new())
            }
            fn clear_off(&mut self, _: &str, _: &str, _: &str) -> Option<(bool, String)> {
                Some((false, "no answer to the switch (timed out)".into()))
            }
        }
        let mut sw = Mute(0);
        let moves = move_with(&mut sw, &[due_("obs", true)], "a", "b");
        assert_eq!(sw.0, 0);
        assert_eq!(
            summary(&moves, "b").as_deref(),
            Some("resend links not moved: obs (no answer to the switch (timed out))")
        );
    }

    #[test]
    fn a_renamed_hardware_source_in_a_slot_with_counts_left_is_no_link_to_move() {
        // The receiver lists the slot off for its counts of a flow before
        // (dstack `state_of`), and says the link was on: nobody switched it
        // off, so nothing moves and nothing is said.
        struct Hardware;
        impl Link for Hardware {
            fn read(&mut self) -> Result<ResendState, String> {
                let mut s = state(&[]);
                s.slots.push(dstack::info::resend_links::SlotEntry {
                    slot: 1,
                    state: SlotState::Off,
                    target: None,
                    lease_left_ms: 0,
                    source: Name::new("console"),
                    counts: Default::default(),
                });
                Ok(s)
            }
            fn switch(&mut self, on: bool) -> Result<Switched, String> {
                Auto(&mut Vec::new(), "console").switch(on)
            }
        }
        let done = switch_with(&mut Hardware, "console", true, true);
        assert!(!done.ok, "a user's own switch is refused");
        assert_eq!(cleared(&done), None);
    }
}
