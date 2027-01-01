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
//!
//! A flow that stands on both sides is not yet sound: on 1.1.2027 the FOH
//! card got no packet of SongPlayer's for 16 minutes while the flow was
//! listed (#473). So one the receiver's own heartbeats say nothing arrives
//! on (`latency::Quiet`) is [`Verdict::Silent`], and goes the same way. So is
//! one whose transmitter says its sound does not reach this receiver
//! (`dstack_unheard`, #476), also when the receiver only looks for it.

use std::collections::{BTreeMap, BTreeSet};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::time::Duration;

use dstack::arc::flows::{Flows, TxFlow};
use mcontrol_api as api;

use crate::flows::slots_text;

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
    /// A flow carries it, and not one packet of it arrives (#473): that flow.
    Silent(String),
    /// Not checked, and never flagged: why.
    Unknown(&'static str),
}

impl Verdict {
    /// Whether it is a subscription no live flow carries.
    pub fn bad(&self) -> bool {
        matches!(
            self,
            Verdict::EmptySlot(_) | Verdict::Missing(_) | Verdict::NoFlow | Verdict::Silent(_)
        )
    }

    /// Its state word in the API.
    pub fn state(&self) -> &'static str {
        match self {
            Verdict::Carried(_) => "carried",
            Verdict::EmptySlot(_) => "empty-slot",
            Verdict::Missing(_) => "missing",
            Verdict::NoFlow => "no-flow",
            Verdict::Silent(_) => "silent",
            Verdict::Unknown(_) => "unknown",
        }
    }

    /// The flow it names.
    pub fn flow(&self) -> Option<String> {
        match self {
            Verdict::Carried(f)
            | Verdict::EmptySlot(f)
            | Verdict::Missing(f)
            | Verdict::Silent(f) => Some(f.clone()),
            Verdict::NoFlow | Verdict::Unknown(_) => None,
        }
    }
}

/// The transmitter's side as last read: its name, TX channels and flows
/// (`None`: not read at its last read, or the read failed), the receiver it
/// says its sound does not reach (`dstack_unheard`, #476), and whether its
/// last read failed (what is kept of it may be old).
#[derive(Debug, Clone, Copy)]
pub struct Tx<'a> {
    pub device: &'a str,
    pub channels: &'a [api::TxChannel],
    pub flows: Option<&'a Flows>,
    pub unheard: Option<SocketAddrV4>,
    pub read_failed: bool,
}

/// How the receiver says it takes the subscription (its status word).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `Subscribed (unicast)`: only a unicast flow to the receiver counts.
    Unicast,
    /// `Subscribed (multicast)`: only a multicast flow counts.
    Multicast,
    /// `Subscribed (self)`: routed inside the device, no flow to check.
    SelfRouted,
    /// Another connected word: any flow to it, or a multicast one.
    Other,
}

impl Kind {
    pub fn of(status: Option<&str>) -> Kind {
        let s = status.unwrap_or_default().to_ascii_lowercase();
        if s.contains("(unicast)") {
            Kind::Unicast
        } else if s.contains("(multicast)") {
            Kind::Multicast
        } else if s.contains("(self)") {
            Kind::SelfRouted
        } else {
            Kind::Other
        }
    }
}

/// A receiver's addresses: its ARC address and every address of its
/// network ports as last read (a redundant secondary takes its own flows).
pub fn addresses(arc: Ipv4Addr, ports: Option<&[api::NetPort]>) -> Vec<Ipv4Addr> {
    let mut out = vec![arc];
    for p in ports.unwrap_or_default() {
        if let Ok(ip) = p.ip.parse::<Ipv4Addr>()
            && !out.contains(&ip)
        {
            out.push(ip);
        }
    }
    out
}

/// The transmitters of the subscriptions that changed their state or
/// source between two reads; nothing for a first read. Their connections
/// are read fast for a while: a flow (re)starts now.
pub fn moved(before: Option<&api::Channels>, after: &api::Channels) -> Vec<String> {
    let Some(old) = before else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for new in &after.rx {
        let was = old.rx.iter().find(|r| r.channel == new.channel);
        if was.is_some_and(|w| w.source == new.source && w.state == new.state) {
            continue;
        }
        for s in [was.and_then(|w| w.source.as_ref()), new.source.as_ref()]
            .into_iter()
            .flatten()
        {
            if !out.iter().any(|o| o.eq_ignore_ascii_case(&s.device)) {
                out.push(s.device.clone());
            }
        }
    }
    out
}

/// The number of the TX channel named `name` (case aside).
pub fn tx_number(channels: &[api::TxChannel], name: &str) -> Option<u16> {
    channels
        .iter()
        .find(|t| t.label.eq_ignore_ascii_case(name))
        .map(|t| t.channel)
}

/// Checks the connected subscription of `rx_device` (at `receiver`, its
/// addresses) to `source`, taken as `kind`, against the transmitter's
/// flows: the TX channel's number, when it resolves, and the verdict. A
/// device that takes its own channel with no flow to itself is not
/// checked: Audinate routes that inside the device (dstack's own devices
/// make a flow).
pub fn check(
    rx_device: &str,
    receiver: &[Ipv4Addr],
    source: &api::Source,
    kind: Kind,
    tx: Option<Tx>,
) -> (Option<u16>, Verdict) {
    let Some(tx) = tx else {
        return (None, Verdict::Unknown("the transmitter is not listed"));
    };
    let number = tx_number(tx.channels, &source.channel);
    if kind == Kind::SelfRouted {
        return (
            number,
            Verdict::Unknown("its own channel, routed inside the device"),
        );
    }
    if tx.read_failed {
        return (
            number,
            Verdict::Unknown("the transmitter's last read failed"),
        );
    }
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
    // A unicast subscription counts only the flows to the receiver, a
    // multicast one only the multicast flows (a channel multicast to others
    // does not fill an empty slot of the unicast flow to this receiver).
    let to_rx: Vec<&TxFlow> = if kind == Kind::Multicast {
        Vec::new()
    } else {
        flows
            .flows
            .iter()
            .filter(|f| !f.multicast() && f.destinations.iter().any(|d| receiver.contains(d.ip())))
            .collect()
    };
    let multicast = || {
        flows
            .flows
            .iter()
            .find(|f| f.multicast() && f.channels.contains(&n))
    };
    let carrier = to_rx
        .iter()
        .copied()
        .find(|f| f.channels.contains(&n))
        .or_else(|| (kind != Kind::Unicast).then(multicast).flatten());
    // The transmitter's word names an address, not channels, and a port the
    // receiver may have changed since: with several flows to this receiver
    // only the one at that port is meant.
    let unheard = |f: &TxFlow| {
        tx.unheard.is_some_and(|a| {
            !f.multicast()
                && receiver.contains(a.ip())
                && (to_rx.len() == 1 || f.destinations.contains(&a))
        })
    };
    let verdict = if let Some(f) = carrier {
        if unheard(f) {
            Verdict::Silent(slots_text(f))
        } else {
            Verdict::Carried(slots_text(f))
        }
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

/// A subscription the receiver (at `receiver`) only looks for, with no flow
/// to check: that nothing arrives, when its transmitter says so
/// (dstack's own receivers let go of a flow that brings nothing and look
/// for it again, #476). `None` when it does not, or has no such channel.
pub fn unresolved(
    receiver: &[Ipv4Addr],
    source: &api::Source,
    tx: Option<Tx>,
) -> Option<(Option<u16>, Verdict)> {
    let tx = tx?;
    let to = tx.unheard.filter(|a| receiver.contains(a.ip()))?;
    let n = tx_number(tx.channels, &source.channel)?;
    Some((Some(n), Verdict::Silent(format!("unicast -> {to}"))))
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
            note: match self.verdict {
                Verdict::Unknown(why) => Some(why.to_owned()),
                _ => None,
            },
        }
    }

    fn same_source(&self, other: &api::Source) -> bool {
        self.source.device.eq_ignore_ascii_case(&other.device)
            && self.source.channel.eq_ignore_ascii_case(&other.channel)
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

/// A subscription first read as not carried, not yet confirmed.
#[derive(Debug, Clone)]
struct Seen {
    /// The good-read counts of its receiver and transmitter then.
    rx_reads: u64,
    tx_reads: u64,
    /// When (unix seconds): rechecked fast for [`WATCH`] at most.
    at: u64,
    source: api::Source,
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
    /// Flagged once both its devices were read again and it still reads so.
    seen: BTreeMap<Key, Seen>,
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
            // Patched to another source since: what was seen or flagged
            // was of the old subscription.
            if self
                .seen
                .get(&key)
                .is_some_and(|s| !c.same_source(&s.source))
            {
                self.seen.remove(&key);
            }
            if let Some(f) = self.flagged.get(&key)
                && !c.same_source(&f.shown.source)
            {
                let f = self.flagged.remove(&key).expect("present");
                out.entries.push(gone(
                    &f,
                    "no longer checked: subscribed to another source now",
                    unix,
                ));
            }
            let shown = out.shown.entry(key.0.clone()).or_default();
            if c.verdict.bad() {
                if let Some(f) = self.flagged.get_mut(&key) {
                    f.shown = c.view(true);
                    shown.push(f.shown.clone());
                    continue;
                }
                let rx_reads = reads(&c.rx_device);
                let tx_reads = reads(&c.source.device);
                match self.seen.get(&key) {
                    Some(s) if rx_reads > s.rx_reads && tx_reads > s.tx_reads => {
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
                    Some(s) => {
                        // A device that does not read again (its reads
                        // fail) is rechecked fast only for WATCH; then at
                        // its regular reads.
                        if unix.saturating_sub(s.at) < WATCH.as_secs() {
                            out.recheck.insert(c.rx_device.clone());
                            out.recheck.insert(c.source.device.clone());
                        }
                        shown.push(c.view(false));
                    }
                    None => {
                        self.seen.insert(
                            key,
                            Seen {
                                rx_reads,
                                tx_reads,
                                at: unix,
                                source: c.source.clone(),
                            },
                        );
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
                    match self.flagged.get(&key) {
                        Some(f) => shown.push(f.shown.clone()),
                        None => shown.push(c.view(false)),
                    }
                }
                _ => {
                    if let Some(f) = self.flagged.remove(&key) {
                        let again = if f.shown.silent() {
                            "arrives"
                        } else {
                            "carried"
                        };
                        let msg =
                            format!("{again} again: {}", c.verdict.flow().unwrap_or_default());
                        out.entries.push(entry(c, &c.view(false), true, msg, unix));
                    }
                    shown.push(c.view(false));
                }
            }
        }
        self.seen.retain(|k, _| present.contains(k));
        let left: Vec<Key> = self
            .flagged
            .keys()
            .filter(|k| !present.contains(*k))
            .cloned()
            .collect();
        for k in left {
            let f = self.flagged.remove(&k).expect("listed above");
            out.entries.push(gone(
                &f,
                "no longer checked: the subscription is not connected, or its receiver is gone",
                unix,
            ));
        }
        out.shown.retain(|_, v| !v.is_empty());
        out
    }
}

/// The entry of a flagged subscription that is no longer checked.
fn gone(f: &Flag, message: &str, unix: u64) -> api::ChangeEntry {
    let c = Checked {
        rx_device: f.rx_device.clone(),
        rx_channel: f.shown.rx_channel,
        rx_label: f.shown.rx_label.clone(),
        source: f.shown.source.clone(),
        tx_channel: f.shown.tx_channel,
        verdict: Verdict::Unknown(""),
    };
    entry(&c, &f.shown, true, message.to_owned(), unix)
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
