//! A confirmed carried rename's steps (#164): the device's new name, each
//! receiver re-subscribed to the same channel at it, a read-back until the
//! connected ones are connected again, then the stored names. The first
//! step that fails stops it, and what had changed is put back: the old
//! name, then the old subscriptions, read back again.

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

/// Puts back what changed. The old name first: when the device reads back
/// with it, every row sent goes back to the old name. When it keeps the
/// new name (the rename back failed), the receivers follow the new name
/// instead: each one still at the old name is moved on, so no input names
/// a device that is not there. When its name is not known (not read back,
/// not read on its own) nothing more is sent. Only the rows it sent and
/// the device's own ones are read back. Gives the device's name (the last
/// one read when it does not read now) and the rows.
fn restore(
    d: &mut impl Dante,
    plan: &api::RenamePlan,
    sent: &mut Vec<api::Carried>,
    last: &str,
    reads: usize,
    steps: &mut Vec<api::RenameStep>,
) -> (String, Vec<api::ApplyRow>) {
    let (r, back) = d.rename(&plan.name, &plan.device);
    steps.push(step("restore name", r.ok, r.message));
    let read = back.or_else(|| d.name(&plan.name));
    let Some(name) = read else {
        steps.push(step(
            "restore read back",
            false,
            format!(
                "name not read: the subscriptions are left as they are, the device was {last} when last read"
            ),
        ));
        return (last.to_owned(), Vec::new());
    };
    let to = if name.eq_ignore_ascii_case(&plan.device) {
        for row in sent.iter() {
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
        &plan.device
    } else if name.eq_ignore_ascii_case(&plan.name) {
        warn!(device = %plan.device, name = %plan.name, "carry: the old name did not come back, the receivers follow the new one");
        for row in &plan.subscriptions {
            let at = format!("{} {} · {}", row.rx_device, row.rx_channel, row.rx_label);
            match carry_row(d, plan, row, &at, sent) {
                Ok(()) => {}
                Err(m) => steps.push(step("restore subscription", false, m)),
            }
        }
        &plan.name
    } else {
        steps.push(step(
            "restore read back",
            false,
            format!("the device reads back as {name}: the subscriptions are left as they are"),
        ));
        return (name, Vec::new());
    };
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
    let how = if to == &plan.device {
        "as before"
    } else {
        "the name was not put back"
    };
    steps.push(step(
        "restore read back",
        ok,
        if ok {
            format!("{} subscription(s) at {to}, {how}", rows.len())
        } else {
            format!("not at {to} ({how}): {}", not_ok(&rows))
        },
    ));
    (name, rows)
}

/// Runs a confirmed plan: rename, re-subscribe, read back (at most `reads`
/// reads), then `store` (the stored names, all or nothing). Any failure
/// stops it and restores what changed.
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
    if !r.ok
        && back
            .as_deref()
            .is_some_and(|n| n.eq_ignore_ascii_case(&plan.device))
    {
        // Refused, and the name read back is the old one: nothing changed.
        return api::RenameResult {
            name: plan.device.clone(),
            ok: false,
            restored: false,
            steps,
            rows: Vec::new(),
        };
    }
    let failed = if r.ok {
        carry_rows(d, plan, &mut steps, &mut sent)
            .and_then(|()| {
                let rows = settle(d, &plan.subscriptions, &plan.name, reads);
                let ok = rows.iter().all(|r| r.ok);
                if ok {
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
            })
            .and_then(|rows| match store() {
                Ok(m) => {
                    steps.push(step("store", true, m));
                    Ok(rows)
                }
                Err(e) => {
                    let m = format!("the stored names did not move: {e}");
                    steps.push(step("store", false, m.clone()));
                    Err(m)
                }
            })
    } else {
        Err(r.message.clone())
    };
    match failed {
        Ok(rows) => api::RenameResult {
            name: plan.name.clone(),
            ok: true,
            restored: false,
            steps,
            rows,
        },
        Err(why) => {
            warn!(device = %plan.device, name = %plan.name, %why, sent = sent.len(), "carry: failed, restoring");
            let (name, rows) = restore(d, plan, &mut sent, &last, reads, &mut steps);
            api::RenameResult {
                name,
                ok: false,
                restored: true,
                steps,
                rows,
            }
        }
    }
}
