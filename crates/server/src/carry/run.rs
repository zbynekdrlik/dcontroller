//! A confirmed carried rename's steps (#164): the device's new name, each
//! receiver re-subscribed to the same channel at it, a read-back until the
//! connected ones are connected again, then the stored names. The first
//! step that fails stops it and puts back the old name. The receivers
//! follow the name the device then reads back: the old one, back to it;
//! the new one (the rename back failed), on to it, the stored names too;
//! none, left as they are.

use dcontroller_api as api;
use tracing::{info, warn};

/// The Dante side of a run: live reads and the two writes, each of which
/// is read back and logged by the caller's change log.
pub trait Dante {
    /// The RX channels of `device` (a receiver; also under the new name of
    /// the renamed one), read now.
    fn read_rx(&mut self, device: &str) -> Result<Vec<api::RxChannel>, String>;
    /// Renames the device now named `from` to `to`: the result, and the
    /// name read back after it (`None`: not read).
    fn rename(&mut self, from: &str, to: &str) -> (api::ChangeResult, Option<String>);
    /// The name the renamed device (`device`: either of its names) has
    /// now, read on its own (`None`: not read).
    fn name(&mut self, device: &str) -> Option<String>;
    /// One subscription change.
    fn subscribe(&mut self, change: &api::SubscriptionChange) -> api::ChangeResult;
    /// The pause between two read-backs.
    fn wait(&mut self);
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

fn source(channel: &str, device: &str) -> Option<api::Source> {
    Some(api::Source {
        channel: channel.to_owned(),
        device: device.to_owned(),
    })
}

/// The row as it reads now against the source it should have: done when
/// it has `device`'s channel and, when it was connected before, is again.
fn row_now(
    row: &api::Carried,
    device: &str,
    read: Option<&Result<Vec<api::RxChannel>, String>>,
) -> api::ApplyRow {
    let asked = api::SceneRow {
        rx_device: row.rx_device.clone(),
        rx_channel: row.rx_channel,
        rx_label: row.rx_label.clone(),
        source: source(&row.channel, device),
    };
    let was = row.state.as_deref() == Some("connected");
    crate::scenes::read_row(&asked, "changed", "", read, was)
}

/// Reads the rows' receivers until every row has `device`'s channel (and a
/// row connected before is connected again), at most `reads` times.
fn settle(
    d: &mut impl Dante,
    rows: &[api::Carried],
    device: &str,
    reads: usize,
) -> Vec<api::ApplyRow> {
    let mut receivers: Vec<&str> = Vec::new();
    for r in rows {
        if !receivers
            .iter()
            .any(|x| x.eq_ignore_ascii_case(&r.rx_device))
        {
            receivers.push(&r.rx_device);
        }
    }
    let mut out = Vec::new();
    for attempt in 1..=reads.max(1) {
        let read: Vec<(&str, Result<Vec<api::RxChannel>, String>)> =
            receivers.iter().map(|r| (*r, d.read_rx(r))).collect();
        out = rows
            .iter()
            .map(|row| {
                let got = read
                    .iter()
                    .find(|(n, _)| n.eq_ignore_ascii_case(&row.rx_device))
                    .map(|(_, r)| r);
                row_now(row, device, got)
            })
            .collect();
        if out.iter().all(|r| r.ok) {
            info!(%device, attempt, rows = rows.len(), "carry: read back settled");
            break;
        }
        if attempt < reads {
            d.wait();
        }
    }
    out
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
/// checked). Every row sent is in `sent`, also a failed one (its state is
/// not known). The first failure stops it.
fn carry_rows(
    d: &mut impl Dante,
    plan: &api::RenamePlan,
    steps: &mut Vec<api::RenameStep>,
    sent: &mut Vec<api::Carried>,
) -> Result<(), String> {
    for row in &plan.subscriptions {
        let at = format!("{} {} · {}", row.rx_device, row.rx_channel, row.rx_label);
        if let Err(m) = carry_row(d, plan, row, &at, sent) {
            steps.push(step("subscription", false, m.clone()));
            return Err(m);
        }
        steps.push(step(
            "subscription",
            true,
            format!("{at}: {} at {}", row.channel, plan.name),
        ));
    }
    Ok(())
}

/// One row: read it, leave it when it names the new name already (the
/// renamed device moves its own), refuse it when it names neither, else
/// send it (recorded in `sent` first: a refused send's state is unknown).
fn carry_row(
    d: &mut impl Dante,
    plan: &api::RenamePlan,
    row: &api::Carried,
    at: &str,
    sent: &mut Vec<api::Carried>,
) -> Result<(), String> {
    let rx = d
        .read_rx(&row.rx_device)
        .map_err(|e| format!("{at}: not read before sending: {e}"))?;
    let now = rx
        .iter()
        .find(|c| c.channel == row.rx_channel)
        .ok_or_else(|| format!("{at}: the channel is not there"))?;
    if crate::change::same(&now.source, &source(&row.channel, &plan.name)) {
        info!(%at, "carry: already at the new name (the device moved it)");
        return Ok(());
    }
    if !crate::change::same(&now.source, &source(&row.channel, &plan.device)) {
        return Err(format!(
            "{at}: changed since the plan (now {}), not sent",
            now.source
                .as_ref()
                .map_or("no subscription".into(), |s| format!(
                    "{} at {}",
                    s.channel, s.device
                ))
        ));
    }
    sent.push(row.clone());
    let r = d.subscribe(&api::SubscriptionChange {
        rx_device: row.rx_device.clone(),
        rx_channel: row.rx_channel,
        source: source(&row.channel, &plan.name),
    });
    if r.ok {
        Ok(())
    } else {
        Err(format!("{at}: {}", r.message))
    }
}

/// Whether `n` is the name `want`: case aside, unless the rename changes
/// only the case (then exactly).
fn is_name(plan: &api::RenamePlan, n: &str, want: &str) -> bool {
    if plan.device.eq_ignore_ascii_case(&plan.name) {
        n == want
    } else {
        n.eq_ignore_ascii_case(want)
    }
}

/// The old name is back: every row sent goes back to it.
fn put_back(
    d: &mut impl Dante,
    plan: &api::RenamePlan,
    sent: &[api::Carried],
    steps: &mut Vec<api::RenameStep>,
) {
    for row in sent {
        let r = d.subscribe(&api::SubscriptionChange {
            rx_device: row.rx_device.clone(),
            rx_channel: row.rx_channel,
            source: source(&row.channel, &plan.device),
        });
        steps.push(step(
            "restore subscription",
            r.ok,
            format!(
                "{} {} · {}: {}",
                row.rx_device, row.rx_channel, row.rx_label, r.message
            ),
        ));
    }
}

/// The device keeps the new name (the rename back failed): every receiver
/// still at the old name is moved on to it, so no input names a device
/// that is not there, and the stored names follow when they have not been
/// tried yet (`store`; `None`: their move was the step that failed).
fn roll_forward(
    d: &mut impl Dante,
    plan: &api::RenamePlan,
    sent: &mut Vec<api::Carried>,
    store: Option<impl FnOnce() -> Result<String, String>>,
    steps: &mut Vec<api::RenameStep>,
) {
    warn!(device = %plan.device, name = %plan.name, "carry: the old name did not come back, the receivers follow the new one");
    for row in &plan.subscriptions {
        let at = format!("{} {} · {}", row.rx_device, row.rx_channel, row.rx_label);
        if let Err(m) = carry_row(d, plan, row, &at, sent) {
            steps.push(step("restore subscription", false, m));
        }
    }
    let stays = |why: &str| {
        format!(
            "place, scenes and history stay under {}: {why}",
            plan.device
        )
    };
    steps.push(match store.map(|f| f()) {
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

/// Puts back what changed. The old name first; then the receivers follow
/// the name the device reads back (or reads on its own): the old one,
/// [`put_back`]; the new one, [`roll_forward`]; none or another, nothing
/// more is sent. Only the rows it sent and the device's own ones are read
/// back.
fn restore(
    d: &mut impl Dante,
    plan: &api::RenamePlan,
    sent: &mut Vec<api::Carried>,
    store: Option<impl FnOnce() -> Result<String, String>>,
    last: &str,
    reads: usize,
    steps: &mut Vec<api::RenameStep>,
) -> Restored {
    let unchanged = |name: String| Restored {
        name,
        kept_new: false,
        rows: Vec::new(),
    };
    let (r, back) = d.rename(&plan.name, &plan.device);
    steps.push(step("restore name", r.ok, r.message));
    let Some(name) = back.or_else(|| d.name(&plan.name)) else {
        steps.push(step(
            "restore read back",
            false,
            format!(
                "name not read: the subscriptions are left as they are, the device was {last} when last read"
            ),
        ));
        return unchanged(last.to_owned());
    };
    let back_home = is_name(plan, &name, &plan.device);
    if back_home {
        put_back(d, plan, sent, steps);
    } else if is_name(plan, &name, &plan.name) {
        roll_forward(d, plan, sent, store, steps);
    } else {
        steps.push(step(
            "restore read back",
            false,
            format!("the device reads back as {name}: the subscriptions are left as they are"),
        ));
        return unchanged(name);
    }
    let to = if back_home { &plan.device } else { &plan.name };
    let touched: Vec<api::Carried> = plan
        .subscriptions
        .iter()
        .filter(|r| {
            r.rx_device.eq_ignore_ascii_case(&plan.device)
                || sent.iter().any(|s| {
                    s.rx_device.eq_ignore_ascii_case(&r.rx_device) && s.rx_channel == r.rx_channel
                })
        })
        .cloned()
        .collect();
    let rows = settle(d, &touched, to, reads);
    let ok = rows.iter().all(|r| r.ok);
    steps.push(step(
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

/// Runs a confirmed plan: rename, re-subscribe, read back (at most `reads`
/// reads), then `store` (the stored names, all or nothing; run once: by
/// the run, or by the restore when the device keeps the new name). Any
/// failure stops it and restores what changed.
pub fn run(
    d: &mut impl Dante,
    plan: &api::RenamePlan,
    reads: usize,
    store: impl FnOnce() -> Result<String, String>,
) -> api::RenameResult {
    let mut steps = Vec::new();
    let mut sent = Vec::new();
    let (r, back) = d.rename(&plan.device, &plan.name);
    steps.push(step("rename", r.ok, r.message.clone()));
    // The name last read: the new one once the rename is done; the old one
    // while nothing says it changed.
    let last = match (&back, r.ok) {
        (Some(n), _) => n.clone(),
        (None, true) => plan.name.clone(),
        (None, false) => plan.device.clone(),
    };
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
        && back
            .as_deref()
            .is_some_and(|n| is_name(plan, n, &plan.device))
    {
        // Refused, and the name read back is the old one: nothing changed.
        return result(plan.device.clone(), false, false, false, steps, Vec::new());
    }
    let forward = if r.ok {
        carry_and_read(d, plan, reads, &mut steps, &mut sent)
    } else {
        Err(r.message.clone())
    };
    // The stored names move once: here after the Dante side, or in the
    // restore when the device keeps the new name.
    let (failed, store) = match forward {
        Ok(rows) => (
            match store() {
                Ok(m) => {
                    steps.push(step("store", true, m));
                    Ok(rows)
                }
                Err(e) => {
                    let m = format!("the stored names did not move: {e}");
                    steps.push(step("store", false, m.clone()));
                    Err(m)
                }
            },
            None,
        ),
        Err(e) => (Err(e), Some(store)),
    };
    match failed {
        Ok(rows) => result(plan.name.clone(), true, false, false, steps, rows),
        Err(why) => {
            warn!(device = %plan.device, name = %plan.name, %why, sent = sent.len(), "carry: failed, restoring");
            let r = restore(d, plan, &mut sent, store, &last, reads, &mut steps);
            result(r.name, false, true, r.kept_new, steps, r.rows)
        }
    }
}

/// The forward pass after the rename: every row carried, then read back
/// until the connected ones are connected again.
fn carry_and_read(
    d: &mut impl Dante,
    plan: &api::RenamePlan,
    reads: usize,
    steps: &mut Vec<api::RenameStep>,
    sent: &mut Vec<api::Carried>,
) -> Result<Vec<api::ApplyRow>, String> {
    carry_rows(d, plan, steps, sent)?;
    let rows = settle(d, &plan.subscriptions, &plan.name, reads);
    if rows.iter().all(|r| r.ok) {
        steps.push(step(
            "read back",
            true,
            format!("{} subscription(s) at {}", rows.len(), plan.name),
        ));
        Ok(rows)
    } else {
        let m = format!(
            "not connected at {} after the read-back: {}",
            plan.name,
            not_ok(&rows)
        );
        steps.push(step("read back", false, m.clone()));
        Err(m)
    }
}
