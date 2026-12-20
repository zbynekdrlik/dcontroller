//! The receiver channels of a carried rename (#164): each is read before
//! it is sent, sent to the source it hears under the name the renamed thing
//! has then, and looked at until it is there ([`settle`]).
//!
//! An input somebody re-patches during the run is theirs: it is left, said
//! and not waited for. But one that hears a name the run made dead (the one
//! the device or the channel has no more, or a label it had in between) is
//! the run's, also when somebody patched it there meanwhile or the run never
//! reached it: it is sent on. So no run ends well with a planned input on a
//! name nobody has.

use std::time::Duration;

use dcontroller_api as api;
use tracing::{info, warn};

use super::run::{Carrying, Dante};
use crate::scenes::SETTLE_EVERY;

/// How often a row a receiver refuses is sent one way: one that is busy may
/// take it a moment later.
const REFUSALS: u8 = 2;

/// A row whose last send failed.
#[derive(Debug)]
struct Owed {
    row: api::Carried,
    why: String,
    /// How often the receiver refused it (a send without an answer is none).
    refused: u8,
}

/// A row the run's own failed send left on none of its names.
#[derive(Debug)]
struct Broken {
    row: api::Carried,
    /// What it was read back on (`None`: no subscription).
    on: Option<api::Source>,
    /// What it was sent to.
    sent_to: api::Source,
}

/// What a run did so far.
#[derive(Debug, Default)]
pub struct Ran {
    pub steps: Vec<api::RenameStep>,
    /// Every row sent, also a failed one (its state is not known).
    pub sent: Vec<api::Carried>,
    /// The name last read.
    pub last: String,
    /// The temporary labels the channel had in between: every receiver lost
    /// its label then and is sent again, also one that names it case aside
    /// and one the run had not sent yet.
    pub through: Vec<String>,
    /// The rows still to be sent.
    owed: Vec<Owed>,
    /// The rows a failed send left on something else.
    broken: Vec<Broken>,
    /// The receivers that did not answer since they were last all looked
    /// at: their other rows are not tried, each would cost a timeout.
    silent: Vec<String>,
}

impl Ran {
    /// The label was away for a moment.
    pub fn away(&self) -> bool {
        !self.through.is_empty()
    }

    /// A restore begins: every receiver is asked afresh (one lost reply on
    /// the way must not leave it on the new name), and what failed on the
    /// way there is not its failure.
    pub fn turn_back(&mut self) {
        self.silent.clear();
        self.owed.clear();
    }

    fn is_silent(&self, device: &str) -> bool {
        self.silent.iter().any(|d| d.eq_ignore_ascii_case(device))
    }

    fn owes(&self, row: &api::Carried) -> Option<&Owed> {
        self.owed.iter().find(|o| o.row == *row)
    }

    fn paid(&mut self, row: &api::Carried) {
        self.owed.retain(|o| o.row != *row);
    }

    fn owe(&mut self, row: &api::Carried, failed: &Failed) {
        let refused = self.owes(row).map_or(0, |o| o.refused) + u8::from(failed.refused);
        self.paid(row);
        self.owed.push(Owed {
            row: row.clone(),
            why: failed.why.clone(),
            refused,
        });
    }

    /// The source the run moves `row` from when it hears `now` (`None`: it
    /// is not the run's to move): `now` itself under the old name, the new
    /// one or a temporary label, or what a failed send that left it exactly
    /// there had sent.
    fn ours(
        &self,
        plan: &impl Carrying,
        row: &api::Carried,
        now: &Option<api::Source>,
    ) -> Option<api::Source> {
        let names = |s: &&api::Source| {
            [plan.old_name(), plan.new_name()]
                .into_iter()
                .chain(self.through.iter().map(String::as_str))
                .any(|n| plan.names(s, n))
        };
        let broken = || {
            self.broken
                .iter()
                .find(|b| b.row == *row && crate::change::same(&b.on, now))
                .map(|b| &b.sent_to)
        };
        now.as_ref().filter(names).or_else(broken).cloned()
    }

    /// `row` is on `on` after a send to `sent_to`: remembered when that
    /// failed and left it on none of the run's names.
    fn read_back(
        &mut self,
        plan: &impl Carrying,
        row: &api::Carried,
        on: &Option<api::Source>,
        sent_to: &api::Source,
    ) {
        self.broken.retain(|b| b.row != *row);
        if self.ours(plan, row, on).is_none() {
            self.broken.push(Broken {
                row: row.clone(),
                on: on.clone(),
                sent_to: sent_to.clone(),
            });
        }
    }
}

pub fn step(what: &str, ok: bool, message: impl Into<String>) -> api::RenameStep {
    let message = message.into();
    if ok {
        info!(%what, %message, "carry: step");
    } else {
        warn!(%what, %message, "carry: step failed");
    }
    api::RenameStep {
        what: what.to_owned(),
        ok,
        message,
    }
}

/// A row's receiver channel as the steps say it: `band 6 · Vocal`.
pub fn rx(row: &api::Carried) -> String {
    format!("{} {} · {}", row.rx_device, row.rx_channel, row.rx_label)
}

/// A source as the steps say it: `Mic at mics`.
pub fn at(s: &api::Source) -> String {
    format!("{} at {}", s.channel, s.device)
}

/// What a channel hears, as the steps say it.
pub fn said(s: &Option<api::Source>) -> String {
    s.as_ref().map_or("no subscription".into(), at)
}

/// The rows that are not as they should be, as a step says them.
pub fn not_ok(rows: &[api::ApplyRow]) -> String {
    rows.iter()
        .filter(|r| !r.ok)
        .map(|r| {
            format!(
                "{} {} · {} ({})",
                r.rx_device,
                r.rx_channel,
                r.rx_label,
                r.status.clone().unwrap_or_else(|| if r.message.is_empty() {
                    "no subscription".into()
                } else {
                    r.message.clone()
                })
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Where [`carry_row`] left a row.
pub enum There {
    /// At this source, sent.
    Sent(api::Source),
    /// At this source already: nothing sent.
    Already(api::Source),
    /// At another one, none of the run's (`None`: no subscription): not
    /// touched.
    No(Option<api::Source>),
}

/// Why a row was not sent, or not taken.
struct Failed {
    why: String,
    /// The receiver answered and did not take it.
    refused: bool,
}

/// One row to its source under `to` (the new name, or the old one in a
/// restore): read it, leave it alone when it hears none of the run's names,
/// or when it is there already (a renamed device moves its own) and need
/// not be sent `again`, else send it. A failed one stays owed.
pub fn carry_row(
    d: &mut impl Dante,
    plan: &impl Carrying,
    row: &api::Carried,
    to: &str,
    again: bool,
    ran: &mut Ran,
) -> Result<There, String> {
    match try_row(d, plan, row, to, again, ran) {
        Ok(there) => {
            ran.paid(row);
            Ok(there)
        }
        Err(failed) => {
            ran.owe(row, &failed);
            Err(failed.why)
        }
    }
}

fn try_row(
    d: &mut impl Dante,
    plan: &impl Carrying,
    row: &api::Carried,
    to: &str,
    again: bool,
    ran: &mut Ran,
) -> Result<There, Failed> {
    let at = rx(row);
    let unsent = |why: String| Failed {
        why: format!("{at}: {why}"),
        refused: false,
    };
    if ran.is_silent(&row.rx_device) {
        let why = format!("not sent, {} does not answer", row.rx_device);
        return Err(unsent(why));
    }
    let read = match d.read_rx(&row.rx_device) {
        Ok(read) => read,
        Err(e) => {
            ran.silent.push(row.rx_device.clone());
            return Err(unsent(format!("not read before sending: {e}")));
        }
    };
    let Some(now) = read.iter().find(|c| c.channel == row.rx_channel) else {
        return Err(unsent("the channel is not there".into()));
    };
    let now = &now.source;
    let Some(from) = ran.ours(plan, row, now) else {
        return Ok(There::No(now.clone()));
    };
    let target = plan.renamed_to(&from, to);
    if !again && crate::change::same(now, &Some(target.clone())) {
        info!(%at, %to, "carry: there already (the device moved it)");
        return Ok(There::Already(target));
    }
    if !ran.sent.contains(row) {
        ran.sent.push(row.clone());
    }
    let r = d
        .subscribe(&api::SubscriptionChange {
            rx_device: row.rx_device.clone(),
            rx_channel: row.rx_channel,
            source: Some(target.clone()),
        })
        .result;
    if r.ok {
        ran.broken.retain(|b| b.row != *row);
        return Ok(There::Sent(target));
    }
    // A refused send is read back (the channel); without that the receiver
    // did not answer.
    match &r.channel {
        Some(on) => ran.read_back(plan, row, &on.source, &target),
        None => ran.silent.push(row.rx_device.clone()),
    }
    Err(Failed {
        why: format!("{at}: {}", r.message),
        refused: r.channel.is_some(),
    })
}

/// Where the rows go.
#[derive(Debug, Clone, Copy)]
pub struct Way<'a> {
    /// The name they should have.
    pub to: &'a str,
    /// The name the device or channel has: `to`, except after the restore
    /// of a run whose rows named an earlier label (`was`).
    pub is: &'a str,
    /// What the step of a row sent is called.
    pub step: &'static str,
    /// Every row counts (on the way there). In a restore only those it
    /// sent or owes, and the device's own: the others were never moved,
    /// and are only kept off a dead name.
    pub every: bool,
}

impl Way<'_> {
    fn counts(&self, plan: &impl Carrying, row: &api::Carried, ran: &Ran) -> bool {
        self.every
            || row.rx_device.eq_ignore_ascii_case(plan.device())
            || ran.sent.contains(row)
            || ran.owes(row).is_some()
    }
}

/// The row as it reads now against the source it should have (`asked`):
/// done when it has it and, when it was connected before, is connected
/// again. That is never asked while the device is not on the network, nor
/// of a channel of it somebody chose meanwhile.
fn row_now(
    plan: &impl Carrying,
    row: &api::Carried,
    to: &str,
    asked: api::Source,
    read: Option<&Result<Vec<api::RxChannel>, String>>,
) -> api::ApplyRow {
    let asked = Some(asked);
    let connected = !plan.absent()
        && row.state.as_deref() == Some("connected")
        && crate::change::same(&asked, &Some(plan.source(row, to)));
    let asked = api::SceneRow {
        rx_device: row.rx_device.clone(),
        rx_channel: row.rx_channel,
        rx_label: row.rx_label.clone(),
        source: asked,
    };
    crate::scenes::read_row(&asked, "changed", "", read, connected)
}

/// One look at every planned row.
struct Look {
    /// Those that count, as read before anything was sent.
    rows: Vec<api::ApplyRow>,
    /// Those somebody re-patched to a source that is none of the run's.
    left: Vec<(api::Carried, Option<api::Source>)>,
    /// Something was sent, or changed under the look: look again.
    sent: bool,
}

/// Reads every planned receiver once (one that does not answer costs one
/// timeout), and with `send` sends each row that hears a name the run made
/// dead or is still owed.
fn look(d: &mut impl Dante, plan: &impl Carrying, way: Way<'_>, send: bool, ran: &mut Ran) -> Look {
    ran.silent.clear();
    let mut read: Vec<(&str, Result<Vec<api::RxChannel>, String>)> = Vec::new();
    for row in plan.rows() {
        let device = row.rx_device.as_str();
        if read.iter().any(|(n, _)| n.eq_ignore_ascii_case(device)) {
            continue;
        }
        let got = d.read_rx(device);
        if got.is_err() {
            ran.silent.push(device.to_owned());
        }
        read.push((device, got));
    }
    let mut seen = Look {
        rows: Vec::new(),
        left: Vec::new(),
        sent: false,
    };
    for row in plan.rows() {
        let got = read
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(&row.rx_device))
            .map(|(_, r)| r);
        let channel = got
            .and_then(|r| r.as_ref().ok())
            .and_then(|rx| rx.iter().find(|c| c.channel == row.rx_channel));
        let Some(now) = channel.map(|c| &c.source) else {
            if way.counts(plan, row, ran) {
                let asked = plan.source(row, way.to);
                seen.rows.push(row_now(plan, row, way.to, asked, got));
            }
            continue;
        };
        let names = |n: &str| now.as_ref().is_some_and(|s| plan.names(s, n));
        let ours = ran.ours(plan, row, now);
        let from = ours.filter(|_| names(way.to) || !names(way.is));
        let Some(from) = from else {
            ran.paid(row);
            seen.left.push((row.clone(), now.clone()));
            continue;
        };
        let dead = !names(way.to);
        let asked = plan.renamed_to(&from, way.to);
        let out = row_now(plan, row, way.to, asked, got);
        if out.ok {
            ran.paid(row);
        }
        let owed = ran.owes(row).map(|o| o.refused);
        let due = (dead || owed.is_some()) && owed.is_none_or(|n| n < REFUSALS);
        if send && due {
            match carry_row(d, plan, row, way.to, true, ran) {
                Ok(There::Sent(s)) => {
                    let said = format!("{}: {}", rx(row), at(&s));
                    ran.steps.push(step(way.step, true, said));
                    seen.sent = true;
                }
                Ok(_) => seen.sent = true,
                Err(why) => info!(%why, "carry: not sent on, owed"),
            }
        }
        if dead || way.counts(plan, row, ran) {
            seen.rows.push(out);
        }
    }
    seen
}

/// Looks at the planned rows until each that counts has its source (and one
/// connected before is connected again) and none hears a dead name, for
/// `limit` at most: a look that would end after it is not begun, but what
/// the last one sent is looked at once more. Gives the rows that count; the
/// ones left and the ones that could not be sent are in the steps.
pub fn settle(
    d: &mut impl Dante,
    plan: &impl Carrying,
    way: Way<'_>,
    limit: Duration,
    ran: &mut Ran,
) -> Vec<api::ApplyRow> {
    let until = d.elapsed() + limit;
    let mut send = true;
    let mut attempt = 0;
    loop {
        attempt += 1;
        let began = d.elapsed();
        let seen = look(d, plan, way, send, ran);
        let now = d.elapsed();
        let settled = !seen.sent && seen.rows.iter().all(|r| r.ok);
        let over = now + SETTLE_EVERY + (now - began) >= until;
        if settled || (over && !seen.sent) {
            info!(name = %plan.said(way.to), attempt, rows = seen.rows.len(), left = seen.left.len(),
                settled, waited_at_most = ?limit, "carry: read back");
            // What was left on the way there was looked at again.
            ran.steps.retain(|s| s.what != "left");
            for (row, now) in &seen.left {
                ran.steps.push(step(
                    "left",
                    true,
                    format!(
                        "{}: re-patched meanwhile (now {}), left as it is",
                        rx(row),
                        said(now)
                    ),
                ));
            }
            for o in std::mem::take(&mut ran.owed) {
                ran.steps.push(step(way.step, false, o.why));
            }
            return seen.rows;
        }
        send = !over;
        d.wait();
    }
}
