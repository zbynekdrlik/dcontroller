//! A confirmed carried rename's steps (#164): the new name (a device's,
//! or one TX channel's label), each receiver re-subscribed to its source
//! under it, a read-back until the connected ones are connected again,
//! then the stored names. The first step that fails stops it and puts back
//! the old name. The receivers follow the name the device or channel then
//! reads back: the old one, back to it; the new one (the rename back
//! failed), on to it, the stored names too; none, left as they are.
//!
//! A label whose device keeps it for a change of its case only goes
//! through a temporary one ([`recase`]); every receiver lost it for that
//! moment, so each is sent again, forward and in a restore. How long the
//! run waits for the receivers: [`Waits`].

use std::time::Duration;

use dcontroller_api as api;
use tracing::{info, warn};

use crate::change::Sent;
use crate::change::recase::{self, Recased};
use crate::scenes::SETTLE_EVERY;

/// What a run renames and the receiver channels it carries: a device
/// (each row keeps its TX label, at the device's new name) or one TX
/// channel of a device (each row keeps the device, at the new label).
pub trait Carrying {
    /// The name the rows name now (the device's, or the channel's label).
    fn old_name(&self) -> &str;
    /// The name the renamed thing has when the run begins: the rename
    /// starts from it and a restore puts it back. The rows' name, except a
    /// TX label whose rows name an earlier one (`was`).
    fn reads(&self) -> &str {
        self.old_name()
    }
    /// The name asked for.
    fn new_name(&self) -> &str;
    /// The device renamed, or whose channel is renamed: its own rows (it
    /// may move them itself) are read back in a restore too.
    fn device(&self) -> &str;
    /// The receiver channels carried.
    fn rows(&self) -> &[api::Carried];
    /// The source `row` has while the renamed thing is called `name`.
    fn source(&self, row: &api::Carried, name: &str) -> api::Source;
    /// The renamed thing called `name`, as the steps say it.
    fn said(&self, name: &str) -> String;
    /// What the stored move covers, as a failed roll forward says it.
    fn stored(&self) -> &'static str;
    /// What is renamed, as a restore says it: `the device`, `the label`.
    fn what(&self) -> &'static str;
    /// It is called the new name already (renamed earlier): no rename is
    /// sent, and none back.
    fn renamed(&self) -> bool {
        false
    }
    /// The device is not on this network: nothing is sent to it, its name is
    /// what the request says, and a receiver cannot be connected to it.
    fn absent(&self) -> bool {
        false
    }
    /// A channel's label: one the device keeps for a change of its case
    /// only goes through a temporary one. Never a device's name: under
    /// another one it would lose every flow it sends.
    fn is_label(&self) -> bool {
        false
    }
}

impl Carrying for api::RenamePlan {
    fn old_name(&self) -> &str {
        &self.device
    }
    fn new_name(&self) -> &str {
        &self.name
    }
    fn device(&self) -> &str {
        &self.device
    }
    fn rows(&self) -> &[api::Carried] {
        &self.subscriptions
    }
    fn source(&self, row: &api::Carried, name: &str) -> api::Source {
        api::Source {
            channel: row.channel.clone(),
            device: name.to_owned(),
        }
    }
    fn said(&self, name: &str) -> String {
        name.to_owned()
    }
    fn stored(&self) -> &'static str {
        "place, scenes and history"
    }
    fn what(&self) -> &'static str {
        "the device"
    }
}

impl Carrying for api::ChannelPlan {
    fn old_name(&self) -> &str {
        &self.label
    }
    fn new_name(&self) -> &str {
        &self.name
    }
    fn device(&self) -> &str {
        &self.device
    }
    fn rows(&self) -> &[api::Carried] {
        &self.subscriptions
    }
    fn source(&self, _row: &api::Carried, name: &str) -> api::Source {
        api::Source {
            channel: name.to_owned(),
            device: self.device.clone(),
        }
    }
    fn said(&self, name: &str) -> String {
        api::chan::on(&self.device, self.channel, name)
    }
    fn stored(&self) -> &'static str {
        "the scene rows"
    }
    fn what(&self) -> &'static str {
        "the label"
    }
    fn reads(&self) -> &str {
        &self.reads
    }
    fn renamed(&self) -> bool {
        self.renamed
    }
    fn absent(&self) -> bool {
        self.absent
    }
    fn is_label(&self) -> bool {
        true
    }
}

/// The Dante side of a run: live reads and the two writes, each of which
/// is read back and logged by the caller's change log.
pub trait Dante {
    /// The RX channels of `device` (a receiver; also under the new name of
    /// a renamed device), read now.
    fn read_rx(&mut self, device: &str) -> Result<Vec<api::RxChannel>, String>;
    /// Renames the device or TX channel now named `from` to `to`.
    fn rename(&mut self, from: &str, to: &str) -> Sent;
    /// The name the renamed device or channel (`current`: either of its
    /// names) has now, read on its own (`None`: not read).
    fn name(&mut self, current: &str) -> Option<String>;
    /// Every label the renamed channel's device has, read now: a temporary
    /// label must be none of them.
    fn labels(&mut self) -> Result<Vec<String>, String>;
    /// One subscription change.
    fn subscribe(&mut self, change: &api::SubscriptionChange) -> api::ChangeResult;
    /// The pause between two read-backs ([`SETTLE_EVERY`]).
    fn wait(&mut self);
    /// The time since the request came in.
    fn elapsed(&mut self) -> Duration;
}

/// The longest a run waits for its receivers to be connected again: it
/// reads them back until they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Waits {
    /// Once they are on the new name.
    pub forward: Duration,
    /// Once a restore sent them.
    pub back: Duration,
    /// The whole request, a restore included: what its steps take goes off
    /// the waits, down to the two below.
    pub request: Duration,
    /// The shortest of each, however long the steps took: a good rename is
    /// not put back for want of time (the answer may then come too late for
    /// the page; the Changes entry has it).
    pub forward_least: Duration,
    pub back_least: Duration,
}

impl Waits {
    /// How long to wait on the new name, `now` into the request, when the
    /// steps there took `steps`: what is left of the request once a restore
    /// is taken off, its steps as long again and its own wait, and never
    /// under its shortest.
    fn there(&self, now: Duration, steps: Duration) -> Duration {
        self.request
            .saturating_sub(now + steps + self.back)
            .max(self.forward_least)
            .min(self.forward)
    }

    /// How long to wait after a restore, `now` into the request.
    fn after_restore(&self, now: Duration) -> Duration {
        self.request
            .saturating_sub(now)
            .max(self.back_least)
            .min(self.back)
    }
}

/// What a run did so far.
#[derive(Debug, Default)]
struct Ran {
    steps: Vec<api::RenameStep>,
    /// Every row sent, also a failed one (its state is not known).
    sent: Vec<api::Carried>,
    /// The name last read.
    last: String,
    /// The temporary labels the channel had in between: every receiver lost
    /// its label then and is sent again, also one that names it case aside
    /// and one the run had not sent yet.
    through: Vec<String>,
    /// The rows somebody re-patched during the run: nothing more is sent to
    /// them.
    left: Vec<api::Carried>,
    /// The receivers that did not answer, one timeout each, on the way
    /// there or (asked afresh) in the restore: their other rows are not
    /// sent.
    silent: Vec<String>,
}

impl Ran {
    /// The label was away for a moment.
    fn away(&self) -> bool {
        !self.through.is_empty()
    }

    /// Whether `now`, what `row` reads, is a source the run may move: under
    /// the old name, the new one or a temporary label.
    fn ours(&self, plan: &impl Carrying, row: &api::Carried, now: &Option<api::Source>) -> bool {
        [plan.old_name(), plan.new_name()]
            .into_iter()
            .chain(self.through.iter().map(String::as_str))
            .any(|n| crate::change::same(now, &source(plan, row, n)))
    }

    /// `row` was re-patched meanwhile: it stays on `now`, said once.
    fn leave(&mut self, row: &api::Carried, now: &Option<api::Source>) {
        self.steps.push(step(
            "left",
            true,
            format!(
                "{}: re-patched meanwhile (now {}), left as it is",
                rx(row),
                said(now)
            ),
        ));
        self.left.push(row.clone());
    }
}

/// Renames from `from` to `to`; a label also through a temporary one
/// ([`recase::rename`]).
fn rename(d: &mut impl Dante, plan: &impl Carrying, from: &str, to: &str) -> Recased {
    if !plan.is_label() {
        return Recased {
            sent: d.rename(from, to),
            through: None,
        };
    }
    let mut from = from.to_owned();
    recase::rename(
        d,
        to,
        |d, to| {
            let sent = d.rename(&from, to);
            if let Some(now) = &sent.back {
                from.clone_from(now);
            }
            sent
        },
        |d| d.labels(),
    )
}

fn step(what: &str, ok: bool, message: impl Into<String>) -> api::RenameStep {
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

/// The source `row` has while the renamed thing is called `name`.
fn source(plan: &impl Carrying, row: &api::Carried, name: &str) -> Option<api::Source> {
    Some(plan.source(row, name))
}

/// A source as the steps say it: `Mic at mics`.
fn at(s: &api::Source) -> String {
    format!("{} at {}", s.channel, s.device)
}

/// What a channel hears, as the steps say it.
fn said(s: &Option<api::Source>) -> String {
    s.as_ref().map_or("no subscription".into(), at)
}

/// The row as it reads now against the source it should have under `name`:
/// done when it has it and, when it was connected before, is connected
/// again (never asked while the device is not on the network).
fn row_now(
    plan: &impl Carrying,
    row: &api::Carried,
    name: &str,
    read: Option<&Result<Vec<api::RxChannel>, String>>,
) -> api::ApplyRow {
    let asked = api::SceneRow {
        rx_device: row.rx_device.clone(),
        rx_channel: row.rx_channel,
        rx_label: row.rx_label.clone(),
        source: source(plan, row, name),
    };
    let was = !plan.absent() && row.state.as_deref() == Some("connected");
    crate::scenes::read_row(&asked, "changed", "", read, was)
}

/// Reads the rows' receivers until every row has its source under `name`
/// (and a row connected before is connected again), once at least and for
/// `limit` at most: a read that would end after it is not begun. A row
/// somebody re-patched meanwhile is not waited for: it is left
/// ([`Ran::leave`]) and not among the rows given back.
fn settle(
    d: &mut impl Dante,
    plan: &impl Carrying,
    rows: &[api::Carried],
    name: &str,
    limit: Duration,
    ran: &mut Ran,
) -> Vec<api::ApplyRow> {
    let until = d.elapsed() + limit;
    let mut receivers: Vec<&str> = Vec::new();
    for r in rows {
        if !receivers
            .iter()
            .any(|x| x.eq_ignore_ascii_case(&r.rx_device))
        {
            receivers.push(&r.rx_device);
        }
    }
    let mut attempt = 0;
    loop {
        attempt += 1;
        let began = d.elapsed();
        let read: Vec<(&str, Result<Vec<api::RxChannel>, String>)> =
            receivers.iter().map(|r| (*r, d.read_rx(r))).collect();
        let mut out = Vec::new();
        let mut left = Vec::new();
        for row in rows {
            let got = read
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(&row.rx_device))
                .map(|(_, r)| r);
            let channel = got
                .and_then(|r| r.as_ref().ok())
                .and_then(|rx| rx.iter().find(|c| c.channel == row.rx_channel));
            match channel {
                Some(c) if !ran.ours(plan, row, &c.source) => left.push((row, c.source.clone())),
                _ => out.push(row_now(plan, row, name, got)),
            }
        }
        let settled = out.iter().all(|r| r.ok);
        let now = d.elapsed();
        if settled || now + SETTLE_EVERY + (now - began) >= until {
            info!(name = %plan.said(name), attempt, rows = out.len(), left = left.len(), settled,
                waited_at_most = ?limit, "carry: read back");
            for (row, now) in left {
                ran.leave(row, &now);
            }
            return out;
        }
        d.wait();
    }
}

fn not_ok(rows: &[api::ApplyRow]) -> String {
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

/// Re-subscribes each row (the device's own ones it moved itself are only
/// checked). The first failure stops it.
fn carry_rows(d: &mut impl Dante, plan: &impl Carrying, ran: &mut Ran) -> Result<(), String> {
    for row in plan.rows() {
        let sent = match carry_row(d, plan, row, plan.new_name(), ran.away(), ran) {
            Ok(There::Yes) => Ok(()),
            Ok(There::No(now)) => Err(format!(
                "{}: changed since the plan (now {}), not sent",
                rx(row),
                said(&now)
            )),
            Err(m) => Err(m),
        };
        if let Err(m) = sent {
            ran.steps.push(step("subscription", false, m.clone()));
            return Err(m);
        }
        ran.steps.push(step(
            "subscription",
            true,
            format!("{}: {}", rx(row), at(&plan.source(row, plan.new_name()))),
        ));
    }
    Ok(())
}

/// A row's receiver channel as the steps say it: `band 6 · Vocal`.
fn rx(row: &api::Carried) -> String {
    format!("{} {} · {}", row.rx_device, row.rx_channel, row.rx_label)
}

/// Where [`carry_row`] left a row.
enum There {
    /// At the source it should have.
    Yes,
    /// At another one, none of the run's (`None`: no subscription): not
    /// touched.
    No(Option<api::Source>),
}

/// One row to its source under `to` (the new name, or the old one in a
/// restore): read it, leave it alone when it names none of the run's names,
/// or when it names `to` already (a renamed device moves its own) and need
/// not be sent `again`, else send it (recorded as sent first: a refused
/// send's state is unknown). Not tried at a receiver that did not answer
/// before ([`Ran::silent`]).
fn carry_row(
    d: &mut impl Dante,
    plan: &impl Carrying,
    row: &api::Carried,
    to: &str,
    again: bool,
    ran: &mut Ran,
) -> Result<There, String> {
    let at = rx(row);
    let is = |d: &String| d.eq_ignore_ascii_case(&row.rx_device);
    if ran.silent.iter().any(is) {
        return Err(format!("{at}: not sent, {} does not answer", row.rx_device));
    }
    let read = match d.read_rx(&row.rx_device) {
        Ok(read) => read,
        Err(e) => {
            ran.silent.push(row.rx_device.clone());
            return Err(format!("{at}: not read before sending: {e}"));
        }
    };
    let now = read
        .iter()
        .find(|c| c.channel == row.rx_channel)
        .ok_or_else(|| format!("{at}: the channel is not there"))?;
    if !ran.ours(plan, row, &now.source) {
        return Ok(There::No(now.source.clone()));
    }
    if !again && crate::change::same(&now.source, &source(plan, row, to)) {
        info!(%at, %to, "carry: there already (the device moved it)");
        return Ok(There::Yes);
    }
    if !ran.sent.contains(row) {
        ran.sent.push(row.clone());
    }
    let r = d.subscribe(&api::SubscriptionChange {
        rx_device: row.rx_device.clone(),
        rx_channel: row.rx_channel,
        source: source(plan, row, to),
    });
    if r.ok {
        return Ok(There::Yes);
    }
    // Refused, the receiver is read back with it (the channel); else it
    // did not answer.
    if r.channel.is_none() {
        ran.silent.push(row.rx_device.clone());
    }
    Err(format!("{at}: {}", r.message))
}

/// Whether `n` is the name `want`: case aside, unless the rename changes
/// only the case (then exactly).
fn is_name(plan: &impl Carrying, n: &str, want: &str) -> bool {
    if plan.reads().eq_ignore_ascii_case(plan.new_name()) {
        n == want
    } else {
        n.eq_ignore_ascii_case(want)
    }
}

/// The old name is back: every row sent goes back to it, and when the label
/// was away meanwhile, the rows not sent yet are sent to it too. Each is
/// read first: one somebody re-patched meanwhile is left.
fn put_back(d: &mut impl Dante, plan: &impl Carrying, ran: &mut Ran) {
    let mut rows = ran.sent.clone();
    if ran.away() {
        let unsent = plan.rows().iter().filter(|r| !ran.sent.contains(r));
        rows.extend(unsent.cloned());
    }
    rows.retain(|r| !ran.left.contains(r));
    for row in rows {
        let step = match carry_row(d, plan, &row, plan.old_name(), true, ran) {
            Ok(There::Yes) => step(
                "restore subscription",
                true,
                format!("{}: {}", rx(&row), at(&plan.source(&row, plan.old_name()))),
            ),
            Ok(There::No(now)) => {
                ran.leave(&row, &now);
                continue;
            }
            Err(m) => step("restore subscription", false, m),
        };
        ran.steps.push(step);
    }
}

/// The device or channel keeps the new name (the rename back failed, or
/// none was sent): every receiver still at the old name is moved on to it,
/// so no input names a source that is not there, and the stored names
/// follow when they have not been tried yet (`store`; `None`: their move
/// was the step that failed).
fn roll_forward(
    d: &mut impl Dante,
    plan: &impl Carrying,
    store: Option<impl FnOnce() -> Result<String, String>>,
    ran: &mut Ran,
) {
    warn!(device = %plan.device(), old = %plan.said(plan.old_name()), new = %plan.said(plan.new_name()),
        "carry: the old name did not come back, the receivers follow the new one");
    for row in plan.rows() {
        if ran.left.contains(row) {
            continue;
        }
        match carry_row(d, plan, row, plan.new_name(), ran.away(), ran) {
            Ok(There::Yes) => {}
            Ok(There::No(now)) => ran.leave(row, &now),
            Err(m) => ran.steps.push(step("restore subscription", false, m)),
        }
    }
    let stays = |why: &str| {
        format!(
            "{} stay under {}: {why}",
            plan.stored(),
            plan.said(plan.old_name())
        )
    };
    ran.steps.push(match store.map(|f| f()) {
        Some(Ok(m)) => step("restore store", true, m),
        Some(Err(e)) => step("restore store", false, stays(&e)),
        None => step("restore store", false, stays("their move failed")),
    });
}

/// What a restore ended with: the device's name (the last one read when
/// it does not read now), whether it kept the new name, and the rows.
struct Restored {
    name: String,
    kept_new: bool,
    rows: Vec<api::ApplyRow>,
}

/// Puts back what changed. The old name first (none when the run sent no
/// rename, or the label went back to it from a temporary one already);
/// then the receivers follow the name the device or channel reads back (or
/// reads on its own): the old one, [`put_back`]; the new one,
/// [`roll_forward`]; none or another, nothing more is sent. Only the rows
/// it sent and the device's own ones are read back.
fn restore(
    d: &mut impl Dante,
    plan: &impl Carrying,
    store: Option<impl FnOnce() -> Result<String, String>>,
    waits: Waits,
    ran: &mut Ran,
) -> Restored {
    // One lost reply on the way must not leave a receiver on the new name.
    ran.silent.clear();
    let unchanged = |name: String| Restored {
        name,
        kept_new: false,
        rows: Vec::new(),
    };
    let back = if plan.renamed() {
        None
    } else if ran.away() && ran.last == plan.reads() {
        Some(ran.last.clone())
    } else {
        let Recased { sent, through } = rename(d, plan, plan.new_name(), plan.reads());
        ran.through.extend(through);
        ran.steps
            .push(step("restore name", sent.result.ok, sent.result.message));
        sent.back
    };
    let name = match back {
        None if plan.absent() => Some(plan.new_name().to_owned()),
        None => d.name(plan.new_name()),
        read => read,
    };
    let Some(name) = name else {
        ran.steps.push(step(
            "restore read back",
            false,
            format!(
                "name not read: the subscriptions are left as they are, {} was {} when last read",
                plan.what(),
                ran.last
            ),
        ));
        return unchanged(ran.last.clone());
    };
    // Renamed earlier, the name it read is the new one: never "back".
    let back_home = !plan.renamed() && is_name(plan, &name, plan.reads());
    if back_home {
        put_back(d, plan, ran);
    } else if is_name(plan, &name, plan.new_name()) {
        roll_forward(d, plan, store, ran);
    } else {
        ran.steps.push(step(
            "restore read back",
            false,
            format!(
                "{} reads back as {name}: the subscriptions are left as they are",
                plan.what()
            ),
        ));
        return unchanged(name);
    }
    let to = if back_home {
        plan.old_name()
    } else {
        plan.new_name()
    };
    let touched: Vec<api::Carried> = plan
        .rows()
        .iter()
        .filter(|r| {
            (r.rx_device.eq_ignore_ascii_case(plan.device()) || ran.sent.contains(r))
                && !ran.left.contains(r)
        })
        .cloned()
        .collect();
    let limit = waits.after_restore(d.elapsed());
    let rows = settle(d, plan, &touched, to, limit, ran);
    let ok = rows.iter().all(|r| r.ok);
    // Said by the name it has again: the one it read when the run began
    // (the rows were checked against the name they named).
    let to = plan.said(if back_home { plan.reads() } else { to });
    ran.steps.push(step(
        "restore read back",
        ok,
        match (ok, back_home) {
            (true, true) => format!("{} subscription(s) back at {to}", rows.len()),
            (false, true) => format!("not back at {to}: {}", not_ok(&rows)),
            (true, false) => format!(
                "{} subscription(s) at {to}, the name was not put back",
                rows.len()
            ),
            (false, false) => format!("not at {to}, the name was not put back: {}", not_ok(&rows)),
        },
    ));
    Restored {
        name,
        kept_new: !back_home,
        rows,
    }
}

/// Runs a confirmed plan: rename (none when it is renamed already),
/// re-subscribe, read back (for as long as `waits` says), then `store` (the
/// stored names, all or nothing; run once: by the run, or by the restore
/// when the device or channel keeps the new name). Any failure stops it
/// and restores what changed.
pub fn run(
    d: &mut impl Dante,
    plan: &impl Carrying,
    waits: Waits,
    store: impl FnOnce() -> Result<String, String>,
) -> api::RenameResult {
    let mut ran = Ran::default();
    let began = d.elapsed();
    info!(device = %plan.device(), old = %plan.said(plan.old_name()), reads = %plan.reads(),
        new = %plan.said(plan.new_name()), rows = plan.rows().len(), renamed = plan.renamed(),
        "carry: run");
    let Recased {
        sent: Sent {
            result: r, back, ..
        },
        through,
    } = if plan.renamed() {
        // Renamed earlier: only what still names the old one moves.
        let r = api::ChangeResult {
            ok: true,
            message: if plan.absent() {
                format!("not sent: {} is not on this network", plan.device())
            } else {
                format!(
                    "not sent: {} reads {} already",
                    plan.said(plan.new_name()),
                    plan.new_name()
                )
            },
            channel: None,
        };
        Recased {
            sent: Sent {
                result: r,
                back: Some(plan.new_name().to_owned()),
                ..Sent::default()
            },
            through: None,
        }
    } else {
        rename(d, plan, plan.reads(), plan.new_name())
    };
    ran.steps.push(step("rename", r.ok, r.message.clone()));
    // The name last read: the new one once the rename is done; the
    // temporary one when the label was left on it; the old one while
    // nothing says it changed.
    ran.last = match (&back, &through, r.ok) {
        (Some(n), ..) => n.clone(),
        (None, _, true) => plan.new_name().to_owned(),
        (None, Some(t), false) => t.clone(),
        (None, None, false) => plan.reads().to_owned(),
    };
    ran.through.extend(through);
    let result =
        |name: String, ok: bool, restored: bool, kept_new: bool, steps, rows| api::RenameResult {
            name,
            ok,
            restored,
            kept_new,
            steps,
            rows,
        };
    if !r.ok
        && !ran.away()
        && back
            .as_deref()
            .is_some_and(|n| is_name(plan, n, plan.reads()))
    {
        // Refused, and the name read back is the old one: nothing changed.
        return result(
            plan.reads().to_owned(),
            false,
            false,
            false,
            ran.steps,
            Vec::new(),
        );
    }
    let forward = if r.ok {
        carry_and_read(d, plan, waits, began, &mut ran)
    } else {
        Err(r.message.clone())
    };
    // The stored names move once: here after the Dante side, or in the
    // restore when the device keeps the new name.
    let (failed, store) = match forward {
        Ok(rows) => (
            match store() {
                Ok(m) => {
                    ran.steps.push(step("store", true, m));
                    Ok(rows)
                }
                Err(e) => {
                    let m = format!("the stored names did not move: {e}");
                    ran.steps.push(step("store", false, m.clone()));
                    Err(m)
                }
            },
            None,
        ),
        Err(e) => (Err(e), Some(store)),
    };
    match failed {
        Ok(rows) => result(
            plan.new_name().to_owned(),
            true,
            false,
            false,
            ran.steps,
            rows,
        ),
        Err(why) => {
            warn!(device = %plan.device(), old = %plan.said(plan.old_name()), new = %plan.said(plan.new_name()),
                %why, sent = ran.sent.len(), "carry: failed, restoring");
            let r = restore(d, plan, store, waits, &mut ran);
            result(r.name, false, true, r.kept_new, ran.steps, r.rows)
        }
    }
}

/// The forward pass after the rename: every row carried, then read back
/// until the connected ones are connected again. `began`: when the run did.
fn carry_and_read(
    d: &mut impl Dante,
    plan: &impl Carrying,
    waits: Waits,
    began: Duration,
    ran: &mut Ran,
) -> Result<Vec<api::ApplyRow>, String> {
    carry_rows(d, plan, ran)?;
    let now = d.elapsed();
    let limit = waits.there(now, now - began);
    let rows = settle(d, plan, plan.rows(), plan.new_name(), limit, ran);
    if rows.iter().all(|r| r.ok) {
        ran.steps.push(step(
            "read back",
            true,
            format!(
                "{} subscription(s) at {}",
                rows.len(),
                plan.said(plan.new_name())
            ),
        ));
        Ok(rows)
    } else {
        let m = format!(
            "not connected at {} after the read-back: {}",
            plan.said(plan.new_name()),
            not_ok(&rows)
        );
        ran.steps.push(step("read back", false, m.clone()));
        Err(m)
    }
}
