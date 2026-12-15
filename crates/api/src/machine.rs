//! Machines on the Map (#260, owner 14.12.2026: a box is the machine, its
//! services inside). The Map builds a machine from exact facts (Dante
//! devices at one address; a video node and the services at its host) and
//! from the operator's joins: a part (a box's name: a Dante device, a video
//! node, a rig service's id) joined to a machine's name. `GET /api/places`
//! carries the joins ([`crate::Places::machines`]); `POST /api/machine`
//! sets or clears them.

use serde::{Deserialize, Serialize};

use crate::Places;

/// The longest name a machine takes: a place's length.
pub const MACHINE_LEN: usize = crate::PLACE_LEN;
/// The most parts one request joins.
pub const MACHINE_PARTS: usize = 64;

/// A part's join: every part joined to one machine name is one machine on
/// the Map, with everything at their addresses.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineJoin {
    /// The box's name: a Dante device's, a video node's, a rig service's id.
    pub part: String,
    pub machine: String,
}

/// `POST /api/machine`: joins every part to `machine`; an empty `machine`
/// takes them out of the machine they were joined to. Both are required: a
/// request with no `machine` is refused, never taken as "out". Naming a
/// machine is this request with all its parts (in its rows' order) and the
/// name it had (`was`): its place on the Map is kept under its name, so it
/// moves with it; every part still joined to `was` takes the new name too.
/// Its name taken off (`machine` empty, with `was`): every part still
/// joined to `was` is taken out, and its place stays with the part that
/// carries the name, else goes to its first part. A join that gives a
/// machine its first name, and the last join of a machine taken out, are
/// such requests too (the page builds them).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineSet {
    pub parts: Vec<String>,
    pub machine: String,
    /// The machine's name before, when this names a machine anew or takes
    /// its name off (its address while it had no name): its place follows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub was: Option<String>,
}

/// `POST /api/machine`'s answer: the places with the joins as they are
/// after it. A refusal (#260: a part held by its named machine takes no
/// other name, `machines::refused`) is `ok: false` with the reason in
/// words and nothing stored, never an HTTP error the browser would log.
/// The places' fields stand beside `ok`, so a reader of the places alone
/// reads it as before.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MachineReply {
    pub ok: bool,
    pub message: String,
    #[serde(flatten)]
    pub places: Places,
}

impl Places {
    /// The machine `part` is joined to (case aside), if any.
    pub fn machine_of(&self, part: &str) -> Option<&str> {
        self.machines
            .iter()
            .find(|j| j.part.eq_ignore_ascii_case(part))
            .map(|j| j.machine.as_str())
    }

    /// The machines the joins name, each once (case aside), by name: what
    /// the page offers to join a part to.
    pub fn machine_names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = Vec::new();
        for j in &self.machines {
            if !names.iter().any(|n| n.eq_ignore_ascii_case(&j.machine)) {
                names.push(&j.machine);
            }
        }
        names.sort_by_key(|n| n.to_lowercase());
        names
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn join(part: &str, machine: &str) -> MachineJoin {
        MachineJoin {
            part: part.into(),
            machine: machine.into(),
        }
    }

    #[test]
    fn the_joins_read_as_the_server_sends_them_and_an_older_server_has_none() {
        // An older server's places carry no joins: no machine by a join.
        let p: Places = serde_json::from_str(r#"{"places":[],"names":[]}"#).unwrap();
        assert!(p.machines.is_empty());
        assert_eq!(p.machine_of("strih-snv-obs"), None);
        let p: Places = serde_json::from_str(
            r#"{"machines":[{"part":"strih-snv-obs","machine":"strih-snv"},
                {"part":"10.77.9.202:8790","machine":"strih-snv"},
                {"part":"band-asio-dante","machine":"fohabl"},
                {"part":"ABLETON-FOH-dsend","machine":"FOHABL"}]}"#,
        )
        .unwrap();
        // Case aside, as Dante compares names.
        assert_eq!(p.machine_of("STRIH-SNV-OBS"), Some("strih-snv"));
        assert_eq!(p.machine_of("10.77.9.202:8790"), Some("strih-snv"));
        assert_eq!(p.machine_of("mbc-snv"), None);
        // Each machine once, by name, its first spelling.
        assert_eq!(p.machine_names(), ["fohabl", "strih-snv"]);
        assert!(
            serde_json::to_string(&p)
                .unwrap()
                .contains(r#"{"part":"band-asio-dante","machine":"fohabl"}"#)
        );
    }

    #[test]
    fn a_request_names_its_parts_and_its_machine() {
        let s: MachineSet = serde_json::from_str(
            r#"{"parts":["strih-snv-obs","strih-snv"],"machine":"strih-snv"}"#,
        )
        .unwrap();
        assert_eq!(s.parts, ["strih-snv-obs", "strih-snv"]);
        assert_eq!(s.machine, "strih-snv");
        // A join names no machine before; a new name says the one it had.
        assert_eq!(s.was, None);
        assert!(!serde_json::to_string(&s).unwrap().contains("was"));
        let named: MachineSet =
            serde_json::from_str(r#"{"parts":["a","b"],"machine":"fohabl","was":"10.77.7.30"}"#)
                .unwrap();
        assert_eq!(named.was.as_deref(), Some("10.77.7.30"));
        // Out of its machine: an empty name, said so.
        let out: MachineSet =
            serde_json::from_str(r#"{"parts":["strih-snv-obs"],"machine":""}"#).unwrap();
        assert!(out.machine.is_empty());
        // Neither field is guessed.
        assert!(serde_json::from_str::<MachineSet>(r#"{"parts":["a"]}"#).is_err());
        assert!(serde_json::from_str::<MachineSet>(r#"{"machine":"x"}"#).is_err());
        assert_eq!(join("a", "x").machine, "x");
        assert_eq!(MACHINE_LEN, 40);
    }
}
