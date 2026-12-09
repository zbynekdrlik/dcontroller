//! Where each device is plugged over time (#215, owner 8.12.2026: the rig
//! is cabled differently at every event). Every MAC round says which port
//! each device is on; a device keeps one stretch per port while it stays,
//! a gap of [`GAP_S`] starts a new one (the next event), and a device on
//! another port is a move once it is seen there on [`CONFIRM`] rounds in a
//! row (one round alone can be a MAC table catching up), or at once when
//! its last stretch is old. A move is logged with the changes.

use std::collections::BTreeMap;

use super::topo::PortKey;

/// A device unseen this long on its port starts a new stretch there.
pub const GAP_S: i64 = 15 * 60;
/// Rounds in a row a device must be seen on another port to have moved.
pub const CONFIRM: u32 = 2;

/// A device's stretch on one port, as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Open {
    pub at: PortKey,
    pub first: i64,
    pub last: i64,
}

/// Whether two ports are one: names case aside, as the store keeps them.
pub fn same(a: &PortKey, b: &PortKey) -> bool {
    a.0.eq_ignore_ascii_case(&b.0) && a.1.eq_ignore_ascii_case(&b.1)
}

/// What a round does to the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    /// The stretch starting at `first` goes on to `now`.
    Extend { mac: String, first: i64 },
    /// A new stretch at `at`.
    Start { mac: String, at: PortKey },
    /// A new stretch at `to`, the device having been on `from`.
    Move {
        mac: String,
        from: PortKey,
        to: PortKey,
    },
}

/// Every device's latest stretch, and the moves waiting for their
/// confirmation.
#[derive(Debug, Default)]
pub struct Plugs {
    pub open: BTreeMap<String, Open>,
    pending: BTreeMap<String, (PortKey, u32)>,
}

impl Plugs {
    /// The stretches read back from the store at start.
    pub fn with(open: BTreeMap<String, Open>) -> Self {
        Plugs {
            open,
            pending: BTreeMap::new(),
        }
    }

    /// A switch renamed from `old` to `new`: its devices' stretches and
    /// waiting moves follow it, so the rename is no move. With `restart`
    /// (the new name had ports, `Store::rename_switch`), only a device on
    /// it now (seen within [`GAP_S`]) follows, starting a stretch at that
    /// time; one gone longer keeps its last stretch under the old name, as
    /// the store does.
    pub fn rename_switch(&mut self, old: &str, new: &str, restart: Option<i64>) {
        let swap = |k: &mut PortKey| {
            if k.0.eq_ignore_ascii_case(old) {
                k.0 = new.to_owned();
            }
        };
        for o in self.open.values_mut() {
            if !o.at.0.eq_ignore_ascii_case(old) {
                continue;
            }
            match restart {
                None => swap(&mut o.at),
                Some(now) if now - o.last <= GAP_S => {
                    swap(&mut o.at);
                    o.first = now;
                    o.last = now;
                }
                Some(_) => {}
            }
        }
        for (k, _) in self.pending.values_mut() {
            swap(k);
        }
    }

    /// Takes one round's placement (device → port) at `now`.
    pub fn take(&mut self, now: i64, placed: &BTreeMap<String, PortKey>) -> Vec<Act> {
        self.pending.retain(|m, _| placed.contains_key(m));
        let mut acts = Vec::new();
        for (mac, at) in placed {
            let act = match self.open.get_mut(mac) {
                None => Some(Act::Start {
                    mac: mac.clone(),
                    at: at.clone(),
                }),
                Some(o) if same(&o.at, at) => {
                    self.pending.remove(mac);
                    if now - o.last <= GAP_S {
                        o.last = now;
                        Some(Act::Extend {
                            mac: mac.clone(),
                            first: o.first,
                        })
                    } else {
                        Some(Act::Start {
                            mac: mac.clone(),
                            at: at.clone(),
                        })
                    }
                }
                Some(o) => {
                    let seen = match self.pending.get_mut(mac) {
                        Some((p, n)) if same(p, at) => {
                            *n += 1;
                            *n
                        }
                        _ => {
                            self.pending.insert(mac.clone(), (at.clone(), 1));
                            1
                        }
                    };
                    (seen >= CONFIRM || now - o.last > GAP_S).then(|| Act::Move {
                        mac: mac.clone(),
                        from: o.at.clone(),
                        to: at.clone(),
                    })
                }
            };
            if let Some(Act::Start { at, .. } | Act::Move { to: at, .. }) = &act {
                self.pending.remove(mac);
                self.open.insert(
                    mac.clone(),
                    Open {
                        at: at.clone(),
                        first: now,
                        last: now,
                    },
                );
            }
            acts.extend(act);
        }
        acts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str, p: &str) -> PortKey {
        (s.to_owned(), p.to_owned())
    }

    fn round(pairs: &[(&str, PortKey)]) -> BTreeMap<String, PortKey> {
        pairs
            .iter()
            .map(|(m, k)| ((*m).to_owned(), k.clone()))
            .collect()
    }

    #[test]
    fn a_device_keeps_its_stretch_while_it_stays_and_a_gap_starts_another() {
        let mut p = Plugs::default();
        let mics = round(&[("m", at("stage", "ether8"))]);
        assert_eq!(
            p.take(0, &mics),
            [Act::Start {
                mac: "m".into(),
                at: at("stage", "ether8")
            }]
        );
        assert_eq!(
            p.take(30, &mics),
            [Act::Extend {
                mac: "m".into(),
                first: 0
            }]
        );
        assert_eq!(p.open["m"].last, 30);
        // Unseen for a while (the rig off), then on the same port again:
        // the next event's stretch, no move.
        assert_eq!(
            p.take(30 + GAP_S + 1, &mics),
            [Act::Start {
                mac: "m".into(),
                at: at("stage", "ether8")
            }]
        );
        assert_eq!(p.open["m"].first, 30 + GAP_S + 1);
    }

    #[test]
    fn a_device_on_another_port_moves_once_seen_there_twice() {
        let mut p = Plugs::default();
        p.take(0, &round(&[("m", at("stage", "ether8"))]));
        let moved = round(&[("m", at("foh1", "ether5"))]);
        // One round alone is no move yet.
        assert!(p.take(30, &moved).is_empty());
        assert_eq!(p.open["m"].at, at("stage", "ether8"));
        assert_eq!(
            p.take(60, &moved),
            [Act::Move {
                mac: "m".into(),
                from: at("stage", "ether8"),
                to: at("foh1", "ether5")
            }]
        );
        assert_eq!(
            p.open["m"],
            Open {
                at: at("foh1", "ether5"),
                first: 60,
                last: 60
            }
        );
        assert_eq!(
            p.take(90, &moved),
            [Act::Extend {
                mac: "m".into(),
                first: 60
            }]
        );
    }

    #[test]
    fn a_flicker_to_another_port_and_back_is_no_move() {
        let mut p = Plugs::default();
        let home = round(&[("m", at("a", "ether1"))]);
        p.take(0, &home);
        assert!(p.take(30, &round(&[("m", at("b", "ether2"))])).is_empty());
        assert_eq!(
            p.take(60, &home),
            [Act::Extend {
                mac: "m".into(),
                first: 0
            }]
        );
        // The flicker is forgotten: one more round there is again no move.
        assert!(p.take(90, &round(&[("m", at("b", "ether2"))])).is_empty());
    }

    #[test]
    fn a_switch_name_in_another_case_is_the_same_port() {
        // The store keeps a port's first spelling; the switch now says
        // "STAGE": no move.
        let mut p = Plugs::with(
            [(
                "m".to_owned(),
                Open {
                    at: at("stage", "ether8"),
                    first: 0,
                    last: 30,
                },
            )]
            .into(),
        );
        assert_eq!(
            p.take(60, &round(&[("m", at("STAGE", "ether8"))])),
            [Act::Extend {
                mac: "m".into(),
                first: 0
            }]
        );
        assert_eq!(
            p.take(90, &round(&[("m", at("STAGE", "ether8"))])),
            [Act::Extend {
                mac: "m".into(),
                first: 0
            }]
        );
    }

    #[test]
    fn a_rename_onto_a_used_name_starts_its_devices_anew_there() {
        let open = |sw: &str, last: i64| Open {
            at: at(sw, "ether1"),
            first: 0,
            last,
        };
        let mut p = Plugs::with(
            [
                ("now".to_owned(), open("spare", 1000)),
                ("gone".to_owned(), open("spare", 10)),
                ("elsewhere".to_owned(), open("foh1", 1000)),
            ]
            .into(),
        );
        p.rename_switch("spare", "stage", Some(1030));
        assert_eq!(
            p.open["now"],
            Open {
                at: at("stage", "ether1"),
                first: 1030,
                last: 1030
            }
        );
        // Gone longer than the gap: its last stretch stays under the old
        // name, as the store keeps it.
        assert_eq!(p.open["gone"], open("spare", 10));
        // On another switch: untouched.
        assert_eq!(p.open["elsewhere"], open("foh1", 1000));
    }

    #[test]
    fn a_renamed_switchs_devices_have_not_moved() {
        let mut p = Plugs::default();
        p.take(0, &round(&[("m", at("old", "ether8"))]));
        p.take(30, &round(&[("m", at("new", "ether8"))]));
        p.rename_switch("OLD", "new", None);
        assert_eq!(p.open["m"].at, at("new", "ether8"));
        assert_eq!(
            p.take(60, &round(&[("m", at("new", "ether8"))])),
            [Act::Extend {
                mac: "m".into(),
                first: 0
            }]
        );
    }

    #[test]
    fn a_device_back_at_the_next_event_on_another_port_moves_at_once() {
        let mut p = Plugs::with(
            [(
                "m".to_owned(),
                Open {
                    at: at("stage", "ether8"),
                    first: 0,
                    last: 100,
                },
            )]
            .into(),
        );
        let next = 100 + 2 * 24 * 3600;
        assert_eq!(
            p.take(next, &round(&[("m", at("PP-SW-Stage", "ether3"))])),
            [Act::Move {
                mac: "m".into(),
                from: at("stage", "ether8"),
                to: at("PP-SW-Stage", "ether3")
            }]
        );
    }
}
