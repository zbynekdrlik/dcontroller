//! The planned inputs of a carried rename (#164): whose each is ([`Ran::stand`],
//! the one rule), how one is sent ([`bring`]), and the looks at all of them
//! that a run ends with ([`settle`]).
//!
//! What a run says of its inputs comes from its last look alone: every one
//! was read then, and none is on a name the run made dead. What it did
//! before only says which source to send, and how often it was sent.

use std::time::Duration;

use dcontroller_api as api;
use tracing::{info, warn};

use super::run::{Carrying, Dante};
use crate::change::same;
use crate::scenes::SETTLE_EVERY;

/// How often an input is sent one way at most, also when no answer came: a
/// receiver that is busy may take it a moment later.
const SENDS: u8 = 2;

/// What the run did with one planned input.
#[derive(Debug, Clone, Default)]
struct Input {
    /// What it was last sent, this way or the other.
    sent: Option<api::Source>,
    /// How often this way.
    sends: u8,
    /// The last send this way was answered OK.
    taken: bool,
    /// Why the last send failed.
    why: Option<String>,
}

/// What a run did so far.
#[derive(Debug)]
pub struct Ran {
    pub steps: Vec<api::RenameStep>,
    /// The name last read.
    pub last: String,
    /// The temporary labels the channel had in between: every receiver lost
    /// its label then, so each input is sent once, also one that reads right.
    pub through: Vec<String>,
    /// As the plan's rows.
    inputs: Vec<Input>,
}

/// Where the inputs go.
#[derive(Debug, Clone, Copy)]
pub struct Way<'a> {
    /// The name they should hear.
    pub to: &'a str,
    /// The name the device or channel has: `to`, except after the restore
    /// of a run whose rows named an earlier label (`was`).
    pub is: &'a str,
    /// What the step of an input sent is called.
    pub step: &'static str,
}

/// Whose an input is, and where it should be.
pub enum Stand {
    /// Somebody's, on this source: left there.
    Theirs(Option<api::Source>),
    /// Where it should be.
    Right(api::Source),
    /// To be sent to this source.
    Due(api::Source),
}

impl Ran {
    pub fn new(plan: &impl Carrying) -> Self {
        Ran {
            steps: Vec::new(),
            last: String::new(),
            through: Vec::new(),
            inputs: vec![Input::default(); plan.rows().len()],
        }
    }

    /// A restore begins: the sends are counted anew.
    pub fn turn_back(&mut self) {
        for i in &mut self.inputs {
            (i.sends, i.taken, i.why) = (0, false, None);
        }
    }

    /// Whose input `n` is when it reads `now`. The run's: one on a name the
    /// renamed thing has or had (a device: any channel of it, it keeps the
    /// one it hears), and one the run sent that hears nothing (a failed
    /// send may clear it: back to what it was sent). Every other is
    /// somebody's.
    fn stand(&self, plan: &impl Carrying, way: Way<'_>, n: usize, now: &api::RxChannel) -> Stand {
        let input = &self.inputs[n];
        let off = now.state.as_deref() != Some("connected");
        let now = &now.source;
        let mut names = [plan.old_name(), plan.new_name()]
            .into_iter()
            .chain(self.through.iter().map(String::as_str));
        let target = match (now, &input.sent) {
            (Some(s), _) if names.any(|n| plan.names(s, n)) => plan.renamed_to(s, way.to),
            (None, Some(s)) => plan.renamed_to(s, way.to),
            _ => return Stand::Theirs(now.clone()),
        };
        let there = same(now, &Some(target.clone()));
        let live = now.as_ref().filter(|s| plan.names(s, way.is));
        // Its label was away under a temporary one: it reads right and is
        // off until a send of it is taken.
        let lost =
            live.is_some() && !self.through.is_empty() && (input.sends == 0 || !input.taken && off);
        match live {
            // Never sent, on the label the channel has again.
            Some(s) if !there && input.sent.is_none() => Stand::Right(s.clone()),
            _ if there && !lost => Stand::Right(target),
            _ => Stand::Due(target),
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

/// What a channel hears, as the steps say it: `Mic at mics`.
pub fn said(s: &Option<api::Source>) -> String {
    s.as_ref().map_or("no subscription".into(), |s| {
        format!("{} at {}", s.channel, s.device)
    })
}

/// The inputs that are not as they should be, and why, as a step says them.
pub fn not_ok(rows: &[api::ApplyRow]) -> String {
    let each = rows.iter().filter(|r| !r.ok).map(|r| {
        let why = match &r.status {
            Some(status) if r.message.is_empty() => status,
            _ => &r.message,
        };
        format!("{} {} · {} ({why})", r.rx_device, r.rx_channel, r.rx_label)
    });
    each.collect::<Vec<_>>().join(", ")
}

/// Why an input was not brought to its source.
pub struct Failed {
    pub why: String,
    /// The receiver answered (it refused, or has no such channel).
    answered: bool,
}

/// Input `n`, read just now and sent when it is due: where it stands
/// ([`Stand::Due`]: sent there).
pub fn bring(
    d: &mut impl Dante,
    plan: &impl Carrying,
    way: Way<'_>,
    n: usize,
    ran: &mut Ran,
) -> Result<Stand, Failed> {
    let row = &plan.rows()[n];
    let (why, answered) = match d.read_rx(&row.rx_device) {
        Err(e) => (format!("not read before sending: {e}"), false),
        Ok(rx) => match rx.iter().find(|c| c.channel == row.rx_channel) {
            None => ("the channel is not there".into(), true),
            Some(c) => {
                let stand = ran.stand(plan, way, n, c);
                let Stand::Due(to) = &stand else {
                    return Ok(stand);
                };
                let input = &mut ran.inputs[n];
                input.sent = Some(to.clone());
                input.sends += 1;
                let r = d.subscribe(&api::SubscriptionChange {
                    rx_device: row.rx_device.clone(),
                    rx_channel: row.rx_channel,
                    source: Some(to.clone()),
                });
                input.taken = r.result.ok;
                if r.result.ok {
                    input.why = None;
                    return Ok(stand);
                }
                (r.result.message, r.answered)
            }
        },
    };
    ran.inputs[n].why = Some(why.clone());
    Err(Failed {
        why: format!("{}: {why}", rx(row)),
        answered,
    })
}

/// One look at every planned input.
#[derive(Default)]
struct Look {
    /// The run's, as read before anything was sent.
    rows: Vec<api::ApplyRow>,
    /// Somebody's, as the steps say them.
    left: Vec<String>,
    /// An input was sent, or tried: look again.
    sent: bool,
}

/// Reads every planned receiver once, and with `send` sends the inputs that
/// are due, those not tried yet first. A receiver that does not answer costs
/// one timeout: nothing more is asked of it in this look.
fn look(d: &mut impl Dante, plan: &impl Carrying, way: Way<'_>, send: bool, ran: &mut Ran) -> Look {
    let mut read: Vec<(&str, Result<Vec<api::RxChannel>, String>)> = Vec::new();
    for row in plan.rows() {
        let device = row.rx_device.as_str();
        if !read.iter().any(|(n, _)| n.eq_ignore_ascii_case(device)) {
            read.push((device, d.read_rx(device)));
        }
    }
    let mut seen = Look::default();
    let mut due = Vec::new();
    for (n, row) in plan.rows().iter().enumerate() {
        let got = read
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(&row.rx_device))
            .map(|(_, r)| r);
        let now = got
            .and_then(|r| r.as_ref().ok())
            .and_then(|rx| rx.iter().find(|c| c.channel == row.rx_channel));
        let (asked, why) = match now.map(|now| ran.stand(plan, way, n, now)) {
            Some(Stand::Theirs(now)) => {
                let now = said(&now);
                let left = format!(
                    "{}: re-patched meanwhile (now {now}), left as it is",
                    rx(row)
                );
                seen.left.push(left);
                continue;
            }
            Some(Stand::Right(s)) => (s, None),
            Some(Stand::Due(s)) => {
                due.push(n);
                let still = || format!("still {}", said(&now.and_then(|c| c.source.clone())));
                (s, Some(ran.inputs[n].why.clone().unwrap_or_else(still)))
            }
            None => (plan.source(row, way.to), None),
        };
        seen.rows.push(row_now(plan, row, way, asked, why, got));
    }
    due.retain(|n| send && ran.inputs[*n].sends < SENDS);
    due.sort_by_key(|n| ran.inputs[*n].sends);
    seen.sent = !due.is_empty();
    let mut silent: Vec<&str> = Vec::new();
    for n in due {
        let row = &plan.rows()[n];
        if silent
            .iter()
            .any(|d| d.eq_ignore_ascii_case(&row.rx_device))
        {
            continue;
        }
        match bring(d, plan, way, n, ran) {
            Ok(Stand::Due(s)) => {
                let sent = format!("{}: {}", rx(row), said(&Some(s)));
                ran.steps.push(step(way.step, true, sent));
            }
            Ok(_) => {}
            Err(failed) if failed.answered => {}
            Err(_) => silent.push(&row.rx_device),
        }
    }
    seen
}

/// An input as it was read, against the source it should have (`asked`):
/// done when it hears it and, when it was connected before, is connected
/// again. That is never asked while the device is not on the network, nor
/// of a channel of it somebody chose meanwhile. `why` it is not there, when
/// it is still due.
fn row_now(
    plan: &impl Carrying,
    row: &api::Carried,
    way: Way<'_>,
    asked: api::Source,
    why: Option<String>,
    read: Option<&Result<Vec<api::RxChannel>, String>>,
) -> api::ApplyRow {
    let asked = Some(asked);
    let connected = !plan.absent()
        && row.state.as_deref() == Some("connected")
        && same(&asked, &Some(plan.source(row, way.to)));
    let asked = api::SceneRow {
        rx_device: row.rx_device.clone(),
        rx_channel: row.rx_channel,
        rx_label: row.rx_label.clone(),
        source: asked,
    };
    let message = why.as_deref().unwrap_or_default();
    crate::scenes::read_row(&asked, "changed", message, read, connected)
}

/// Looks at the planned inputs until every one was read and is right, or
/// somebody's, and sends those that are not; after the first look for the
/// time `limit` gives at most. The last look sends nothing: what it read is
/// what the run says. Gives the run's inputs as they are then; somebody's
/// are in the steps.
pub fn settle(
    d: &mut impl Dante,
    plan: &impl Carrying,
    way: Way<'_>,
    limit: impl Fn(Duration) -> Duration,
    ran: &mut Ran,
) -> Vec<api::ApplyRow> {
    let (mut until, mut send) = (None, true);
    loop {
        let began = d.elapsed();
        let seen = look(d, plan, way, send, ran);
        let now = d.elapsed();
        let until = *until.get_or_insert_with(|| now + limit(now));
        // A look that would end after the limit is not begun.
        let took = if seen.sent {
            Duration::ZERO
        } else {
            now - began
        };
        let over = now + SETTLE_EVERY + took >= until;
        let right = seen.rows.iter().all(|r| r.ok);
        if !seen.sent && (right || over) {
            info!(name = %plan.said(way.to), rows = seen.rows.len(), left = seen.left.len(), right,
                "carry: every input read back");
            // What was somebody's on the way there was looked at again.
            ran.steps.retain(|s| s.what != "left");
            ran.steps
                .extend(seen.left.into_iter().map(|l| step("left", true, l)));
            return seen.rows;
        }
        send = !over;
        d.wait();
    }
}
