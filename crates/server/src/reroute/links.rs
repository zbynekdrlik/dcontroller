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

use dstack::info::resend_links::ResendState;
use tracing::{info, warn};

use crate::resend::{Switcher, fresh, line_state};

/// One link switch, as a re-route asks it: the receiver, the source, on
/// or off, and why (the Changes line names the re-route). Whether it was
/// taken, and its words.
pub trait Switch {
    fn switch(&mut self, receiver: &str, source: &str, on: bool, because: &str) -> (bool, String);
}

/// What the re-route did to one receiver's link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moved {
    pub receiver: String,
    /// The switch off for the old name, then on for the new one.
    pub off: (bool, String),
    pub on: (bool, String),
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
/// them.
pub fn to_move(reads: &[(String, ResendState)], moved: &[String], old: &str) -> Vec<String> {
    moved
        .iter()
        .filter(|rx| {
            reads
                .iter()
                .any(|(d, s)| d.eq_ignore_ascii_case(rx) && line_state(s, old).0)
        })
        .cloned()
        .collect()
}

/// Moves each receiver's link from `old` to `new` on `sw`: off for the
/// old name first (it frees one of the receiver's links), then on for the
/// new one, also when the first was not taken (the old name is gone, the
/// new line needs its link).
pub fn move_with(sw: &mut impl Switch, receivers: &[String], old: &str, new: &str) -> Vec<Moved> {
    let because = format!("with the re-route of {old} to {new}");
    receivers
        .iter()
        .map(|rx| Moved {
            receiver: rx.clone(),
            off: sw.switch(rx, old, false, &because),
            on: sw.switch(rx, new, true, &because),
        })
        .collect()
}

/// The moves in words: `resend links moved to new: obs`, and the ones not
/// moved with why; `None` when there were none.
pub fn summary(moves: &[Moved], new: &str) -> Option<String> {
    if moves.is_empty() {
        return None;
    }
    let (done, not): (Vec<&Moved>, Vec<&Moved>) = moves.iter().partition(|m| m.on.0);
    let mut parts = Vec::new();
    if !done.is_empty() {
        let names: Vec<&str> = done.iter().map(|m| m.receiver.as_str()).collect();
        parts.push(format!("resend links moved to {new}: {}", names.join(", ")));
    }
    if !not.is_empty() {
        let why: Vec<String> = not
            .iter()
            .map(|m| format!("{} ({})", m.receiver, m.on.1))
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
        Some(words) if moves.iter().all(|m| m.on.0) => {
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
    use dstack::info::resend_links::{Name, SlotState};

    fn state(links: &[&str]) -> ResendState {
        ResendState {
            links: links.iter().map(|n| Name::new(n)).collect(),
            links_total: u16::try_from(links.len()).unwrap(),
            ..ResendState::default()
        }
    }

    #[test]
    fn only_a_moved_receiver_with_its_link_on_from_the_old_name_moves() {
        let reads = vec![
            ("OBS".to_owned(), state(&["nb-bridge", "mbc"])),
            ("mics".to_owned(), state(&["mbc"])),
            ("unmoved".to_owned(), state(&["nb-bridge"])),
        ];
        // Case aside on both names; a receiver that was not re-routed, one
        // whose link from the old name is off and one that does not answer
        // are left alone.
        let moved = ["obs".to_owned(), "mics".to_owned(), "silent".to_owned()];
        assert_eq!(to_move(&reads, &moved, "NB-Bridge"), ["obs"]);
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
        assert!(to_move(&[("obs".into(), slotted)], &moved, "nb-bridge").is_empty());
    }

    use crate::resend::{Link, switch_with};
    use dstack::info::resend_links::{Outcome, Switched};

    /// A stand-in for the receiving devices on the network: each one's
    /// links on (by source name; at most 8, as dstack keeps them) and the
    /// devices that cannot save a change. A switch goes through the real
    /// read → switch → read flow (`resend::switch_with`, its words
    /// `resend::outcome`) over the device's state; every switch asked is
    /// kept.
    #[derive(Default)]
    struct Rig {
        links: std::collections::HashMap<String, Vec<String>>,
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
            let unsaved = self.unsaved.iter().any(|f| f == receiver);
            let mut rx = Rx {
                links: self.links.entry(receiver.to_owned()).or_default(),
                unsaved,
                source: source.to_ascii_lowercase(),
            };
            let done = switch_with(&mut rx, source, on);
            (done.ok, done.message)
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
            &["obs".into(), "mics".into()],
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
        assert_eq!(moves[0].off, (true, "switched off".to_owned()));
        assert_eq!(moves[0].on, (true, "switched on".to_owned()));
        assert_eq!(rig.links["obs"], ["nb-studio"]);
        // mics: its off refused (nothing saved), its on finds 8 links on;
        // both said with the device's words, its links as they were.
        assert!(!moves[1].off.0);
        assert!(
            moves[1].off.1.starts_with("refused: not_saved"),
            "{}",
            moves[1].off.1
        );
        assert!(!moves[1].on.0);
        assert_eq!(rig.links["mics"], eight);
        assert_eq!(
            summary(&moves, "nb-studio").as_deref(),
            Some(
                "resend links moved to nb-studio: obs; resend links not moved: mics (refused: too_many (8 links are on already))"
            )
        );
        assert_eq!(summary(&[], "nb-studio"), None);
    }
}
