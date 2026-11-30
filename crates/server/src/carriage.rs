//! Whether a live TX flow carries each connected subscription (#163).
//!
//! A receiver's own status (`Subscribed (unicast)`) says nothing about the
//! slot its audio sits in: after a transmitter restart its flow to the
//! receiver can hold the subscribed channel in no slot (iemmixer#145:
//! `[-,3,12,14]`), and every view still says the patch is fine. The periodic
//! read (`dante.rs`) also reads the TX flows of every device some listed
//! receiver subscribes to; [`check`] compares each connected subscription
//! with them, and [`Tracker`] raises the flag only after the receiver and
//! the transmitter were both read again (a 30 s old flow list must not
//! raise a false alarm right after a patch change), and logs a `status`
//! entry (`what` = [`FLOW`]) when a subscription is flagged and when it
//! leaves that state.

use std::collections::{BTreeMap, BTreeSet};
use std::net::Ipv4Addr;
use std::time::Duration;

use dcontroller_api as api;
use dstack::arc::flows::{Flows, TxFlow};

/// How soon a receiver and its transmitter are read again once a
/// subscription first reads as not carried.
pub const RECHECK: Duration = Duration::from_secs(2);
/// How often the devices of a connection are read while it is watched.
pub const FAST: Duration = Duration::from_secs(3);
/// How long a connection is watched after an event: a transmitter's
/// records changed (a restart re-announces it), a subscription changed its
/// state or source, or a subscription first read as not carried.
pub const WATCH: Duration = Duration::from_secs(120);

/// The changes-log `what` of a flow check entry (kind `status`).
pub const FLOW: &str = "flow";
/// Who a flow check entry is logged as.
pub const FLOW_CHECK: &str = "flow check";

/// What the TX flows say of one connected subscription.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// A flow to the receiver (or a multicast flow) carries it: that flow.
    Carried(String),
    /// The flows to the receiver carry it in no slot and one of them has an
    /// empty slot: that flow.
    EmptySlot(String),
    /// The flows to the receiver carry it in no slot, none has an empty
    /// slot: the first of them.
    Missing(String),
    /// No flow goes to the receiver and no multicast flow carries it.
    NoFlow,
    /// Not checked, and never flagged: why.
    Unknown(&'static str),
}

impl Verdict {
    /// Whether it is a subscription no live flow carries.
    pub fn bad(&self) -> bool {
        matches!(
            self,
            Verdict::EmptySlot(_) | Verdict::Missing(_) | Verdict::NoFlow
        )
    }

    /// Its state word in the API.
    pub fn state(&self) -> &'static str {
        match self {
            Verdict::Carried(_) => "carried",
            Verdict::EmptySlot(_) => "empty-slot",
            Verdict::Missing(_) => "missing",
            Verdict::NoFlow => "no-flow",
            Verdict::Unknown(_) => "unknown",
        }
    }

    /// The flow it names.
    pub fn flow(&self) -> Option<String> {
        match self {
            Verdict::Carried(f) | Verdict::EmptySlot(f) | Verdict::Missing(f) => Some(f.clone()),
            Verdict::NoFlow | Verdict::Unknown(_) => None,
        }
    }
}

/// The transmitter's side as last read: its name, TX channels and flows
/// (`None`: not read at its last read, or the read failed).
#[derive(Debug, Clone, Copy)]
pub struct Tx<'a> {
    pub device: &'a str,
    pub channels: &'a [api::TxChannel],
    pub flows: Option<&'a Flows>,
}

/// A flow with every slot, an empty one as `-`:
/// `slot 2 unicast -,3,12,14 -> 10.0.0.5:4321`.
pub fn slots_text(f: &TxFlow) -> String {
    let ch = f
        .channels
        .iter()
        .map(|&n| {
            if n == 0 {
                "-".to_owned()
            } else {
                n.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(",");
    let kind = if f.multicast() {
        "multicast"
    } else {
        "unicast"
    };
    let to = f
        .destinations
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" ");
    if to.is_empty() {
        format!("slot {} {kind} {ch}", f.local_id)
    } else {
        format!("slot {} {kind} {ch} -> {to}", f.local_id)
    }
}

/// The number of the TX channel named `name` (case aside).
pub fn tx_number(channels: &[api::TxChannel], name: &str) -> Option<u16> {
    channels
        .iter()
        .find(|t| t.label.eq_ignore_ascii_case(name))
        .map(|t| t.channel)
}

/// Checks the connected subscription of `rx_device` (at `receiver`, its
/// addresses) to `source` against the transmitter's flows: the TX
/// channel's number, when it resolves, and the verdict. A device that takes
/// its own channel with no flow to itself is not checked: Audinate routes
/// that inside the device (dstack's own devices make a flow).
pub fn check(
    rx_device: &str,
    receiver: &[Ipv4Addr],
    source: &api::Source,
    tx: Option<Tx>,
) -> (Option<u16>, Verdict) {
    let Some(tx) = tx else {
        return (None, Verdict::Unknown("the transmitter is not listed"));
    };
    let number = tx_number(tx.channels, &source.channel);
    let Some(flows) = tx.flows else {
        return (
            number,
            Verdict::Unknown("the transmitter's flows are not read"),
        );
    };
    if flows.unread > 0 {
        return (
            number,
            Verdict::Unknown("the transmitter's flows did not read whole"),
        );
    }
    let Some(n) = number else {
        return (None, Verdict::Unknown("the TX channel's name is not found"));
    };
    let to_rx: Vec<&TxFlow> = flows
        .flows
        .iter()
        .filter(|f| !f.multicast() && f.destinations.iter().any(|d| receiver.contains(d.ip())))
        .collect();
    let carrier = to_rx
        .iter()
        .copied()
        .find(|f| f.channels.contains(&n))
        .or_else(|| {
            flows
                .flows
                .iter()
                .find(|f| f.multicast() && f.channels.contains(&n))
        });
    let verdict = if let Some(f) = carrier {
        Verdict::Carried(slots_text(f))
    } else if to_rx.is_empty() {
        if rx_device.eq_ignore_ascii_case(tx.device) {
            Verdict::Unknown("its own channel, routed inside the device")
        } else {
            Verdict::NoFlow
        }
    } else if let Some(f) = to_rx.iter().find(|f| f.channels.contains(&0)) {
        Verdict::EmptySlot(slots_text(f))
    } else {
        Verdict::Missing(slots_text(to_rx[0]))
    };
    (Some(n), verdict)
}

/// One checked subscription.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    pub rx_device: String,
    pub rx_channel: u16,
    pub rx_label: String,
    pub source: api::Source,
    pub tx_channel: Option<u16>,
    pub verdict: Verdict,
}

impl Checked {
    fn view(&self, flagged: bool) -> api::Carriage {
        api::Carriage {
            rx_channel: self.rx_channel,
            rx_label: self.rx_label.clone(),
            source: self.source.clone(),
            tx_channel: self.tx_channel,
            flow: self.verdict.flow(),
            state: self.verdict.state().to_owned(),
            flagged,
        }
    }
}

type Key = (String, u16);

/// A flagged subscription.
#[derive(Debug, Clone)]
struct Flag {
    rx_device: String,
    /// Its last checked state, shown while it stays flagged.
    shown: api::Carriage,
}

/// What one round of checks did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Update {
    /// The log entries: flagged, and no longer flagged.
    pub entries: Vec<api::ChangeEntry>,
    /// Devices to read again soon (a subscription first read as not
    /// carried: its receiver and transmitter).
    pub recheck: BTreeSet<String>,
    /// Per receiver (lower case): its checked subscriptions, as the API
    /// shows them.
    pub shown: BTreeMap<String, Vec<api::Carriage>>,
}

/// The confirm-before-alarm state across rounds.
#[derive(Debug, Default)]
pub struct Tracker {
    /// A subscription first read as not carried: the read counts of its
    /// receiver and transmitter then. It is flagged once both were read
    /// again and it still reads so.
    seen: BTreeMap<Key, (u64, u64)>,
    flagged: BTreeMap<Key, Flag>,
}

impl Tracker {
    /// One round over every connected subscription `checked`; `reads`
    /// gives a device's count of good reads.
    pub fn update(
        &mut self,
        checked: &[Checked],
        reads: impl Fn(&str) -> u64,
        unix: u64,
    ) -> Update {
        let mut out = Update::default();
        let mut present = BTreeSet::new();
        for c in checked {
            let key = (c.rx_device.to_ascii_lowercase(), c.rx_channel);
            present.insert(key.clone());
            let shown = out.shown.entry(key.0.clone()).or_default();
            if c.verdict.bad() {
                if let Some(f) = self.flagged.get_mut(&key) {
                    f.shown = c.view(true);
                    shown.push(f.shown.clone());
                    continue;
                }
                let now = (reads(&c.rx_device), reads(&c.source.device));
                match self.seen.get(&key) {
                    Some(&(rx, tx)) if now.0 > rx && now.1 > tx => {
                        self.seen.remove(&key);
                        let view = c.view(true);
                        out.entries.push(entry(c, &view, false, view.text(), unix));
                        shown.push(view.clone());
                        self.flagged.insert(
                            key,
                            Flag {
                                rx_device: c.rx_device.clone(),
                                shown: view,
                            },
                        );
                    }
                    Some(_) => {
                        out.recheck.insert(c.rx_device.clone());
                        out.recheck.insert(c.source.device.clone());
                        shown.push(c.view(false));
                    }
                    None => {
                        self.seen.insert(key, now);
                        out.recheck.insert(c.rx_device.clone());
                        out.recheck.insert(c.source.device.clone());
                        shown.push(c.view(false));
                    }
                }
                continue;
            }
            self.seen.remove(&key);
            match &c.verdict {
                Verdict::Unknown(_) => {
                    // A flow read that failed once says nothing new: a
                    // flagged subscription stays flagged as last read.
                    if let Some(f) = self.flagged.get(&key) {
                        shown.push(f.shown.clone());
                    }
                }
                _ => {
                    if self.flagged.remove(&key).is_some() {
                        let msg =
                            format!("carried again: {}", c.verdict.flow().unwrap_or_default());
                        out.entries.push(entry(c, &c.view(false), true, msg, unix));
                    }
                    shown.push(c.view(false));
                }
            }
        }
        self.seen.retain(|k, _| present.contains(k));
        let gone: Vec<Key> = self
            .flagged
            .keys()
            .filter(|k| !present.contains(*k))
            .cloned()
            .collect();
        for k in gone {
            let f = self.flagged.remove(&k).expect("listed above");
            let c = Checked {
                rx_device: f.rx_device.clone(),
                rx_channel: f.shown.rx_channel,
                rx_label: f.shown.rx_label.clone(),
                source: f.shown.source.clone(),
                tx_channel: f.shown.tx_channel,
                verdict: Verdict::Unknown(""),
            };
            out.entries.push(entry(
                &c,
                &f.shown,
                true,
                "no longer checked: the subscription is not connected".to_owned(),
                unix,
            ));
        }
        out.shown.retain(|_, v| !v.is_empty());
        out
    }
}

/// The log entry of a subscription flagged (`ok` false) or no longer
/// flagged: the subscription in `after`, the flow in `name_after`.
fn entry(
    c: &Checked,
    shown: &api::Carriage,
    ok: bool,
    message: String,
    unix: u64,
) -> api::ChangeEntry {
    api::ChangeEntry {
        at: unix,
        user: FLOW_CHECK.into(),
        kind: crate::dante::STATUS.into(),
        what: FLOW.into(),
        rx_device: c.rx_device.clone(),
        rx_channel: c.rx_channel,
        rx_label: c.rx_label.clone(),
        after: Some(c.source.clone()),
        name_after: shown.flow.clone(),
        ok,
        message,
        ..api::ChangeEntry::default()
    }
}

#[cfg(test)]
mod tests;
