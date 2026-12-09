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

    /// A stand-in switch: every switch asked, and its answer.
    struct Stand {
        asked: Vec<(String, String, bool, String)>,
        refuse_on: Option<&'static str>,
    }

    impl Switch for Stand {
        fn switch(
            &mut self,
            receiver: &str,
            source: &str,
            on: bool,
            because: &str,
        ) -> (bool, String) {
            self.asked
                .push((receiver.into(), source.into(), on, because.into()));
            match self.refuse_on {
                Some(rx) if on && rx == receiver => {
                    (false, "refused: too_many (8 links are on already)".into())
                }
                _ => (true, format!("switched {}", if on { "on" } else { "off" })),
            }
        }
    }

    #[test]
    fn each_link_is_switched_off_for_the_old_name_then_on_for_the_new_one_and_said() {
        let mut sw = Stand {
            asked: Vec::new(),
            refuse_on: Some("mics"),
        };
        let moves = move_with(
            &mut sw,
            &["obs".into(), "mics".into()],
            "nb-bridge",
            "nb-studio",
        );
        let why = "with the re-route of nb-bridge to nb-studio";
        let ask = |rx: &str, src: &str, on| (rx.to_owned(), src.to_owned(), on, why.to_owned());
        assert_eq!(
            sw.asked,
            [
                ask("obs", "nb-bridge", false),
                ask("obs", "nb-studio", true),
                ask("mics", "nb-bridge", false),
                ask("mics", "nb-studio", true),
            ]
        );
        assert_eq!(moves[0].off, (true, "switched off".to_owned()));
        assert_eq!(moves[0].on, (true, "switched on".to_owned()));
        assert!(!moves[1].on.0);
        assert_eq!(
            summary(&moves, "nb-studio").as_deref(),
            Some(
                "resend links moved to nb-studio: obs; resend links not moved: mics (refused: too_many (8 links are on already))"
            )
        );
        assert_eq!(summary(&[], "nb-studio"), None);
    }
}
