//! A receiver's channel that stays on "Unexpected system failure" (#325).
//! A hardware receiver can keep a channel in that state after its source
//! went away and came back: it holds the right subscription and does not
//! try it again, and the same source sent again changes nothing. Only a
//! removal and a new subscription bring the sound back (`engineer-snv`
//! 22.12.2026, `ceiling-speakers-snv` 23.12.2026: silent for 3 hours). So
//! the follow of the last switch looks at the scene's rows for this one
//! status, on top of the arrivals. The channel receives nothing then, so
//! the removal takes no sound from anybody.

use std::collections::BTreeMap;

use dcontroller_api as api;

use dstack::subscribe::SubStatus;
use tracing::info;

use super::follow::{Target, still_target};
use super::{arrival_user, listed, live, log_scene};
use crate::change::{self, Changes};
use crate::dante::{self, Shared};
use crate::history::Store;

/// Passes in a row (of [`super::follow::EVERY`]) a channel must be stuck
/// before it is set again: 30 s, longer than a flow takes to come back.
pub const STUCK_PASSES: u32 = 6;
/// How many times a stuck channel is set again before it is left as it is,
/// counted until it is connected or its receiver goes off.
pub const STUCK_TRIES: u32 = 3;

/// One channel that was stuck and is not connected since.
#[derive(Debug, Default)]
struct Fault {
    /// Passes in a row it is stuck.
    passes: u32,
    tries: u32,
    /// It was said that it is left as it is.
    told: bool,
}

/// What is due for a stuck row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Due {
    /// Set it again; the try's number, from 1.
    Again(u32),
    /// Its tries are used up: say so, once.
    GivenUp,
}

/// The stuck channels of the scene followed.
#[derive(Debug, Default)]
pub struct Stuck {
    target: Option<Target>,
    faults: BTreeMap<(String, u16), Fault>,
}

/// How a scene's row stands in `devices`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stands {
    /// Nothing to repair, and nothing to remember: connected, another
    /// source than the scene's, or the receiver is off.
    Fine,
    /// Neither: on its way, another error, its source off, not read.
    Between,
    Stuck,
}

fn stands(row: &api::SceneRow, devices: &api::Devices) -> Stands {
    let (Some(want), Some(rx)) = (&row.source, listed(devices, &row.rx_device)) else {
        return Stands::Fine;
    };
    let Some(ch) = &rx.channels else {
        return Stands::Between;
    };
    let Some(now) = ch.rx.iter().find(|r| r.channel == row.rx_channel) else {
        return Stands::Fine;
    };
    if !change::same(&now.source, &row.source) || now.state.as_deref() == Some("connected") {
        return Stands::Fine;
    }
    let failed = SubStatus::SystemFail.label();
    if now.status.as_deref() == Some(failed) && listed(devices, &want.device).is_some() {
        Stands::Stuck
    } else {
        Stands::Between
    }
}

/// `row` is stuck in `devices`: its receiver and its source are listed, it
/// has the scene's source and reads "Unexpected system failure".
pub fn is_stuck(row: &api::SceneRow, devices: &api::Devices) -> bool {
    stands(row, devices) == Stands::Stuck
}

impl Stuck {
    /// One pass over the rows of `scene`, the one of `target`: the rows due.
    pub fn pass(
        &mut self,
        target: &Target,
        scene: &api::Scene,
        devices: &api::Devices,
    ) -> Vec<(api::SceneRow, Due)> {
        if self.target.as_ref() != Some(target) {
            self.target = Some(target.clone());
            self.faults.clear();
        }
        let mut before = std::mem::take(&mut self.faults);
        let mut due = Vec::new();
        for row in &scene.rows {
            let key = (row.rx_device.to_ascii_lowercase(), row.rx_channel);
            let stands = stands(row, devices);
            let mut fault = match (before.remove(&key), stands) {
                (_, Stands::Fine) | (None, Stands::Between) => continue,
                (fault, _) => fault.unwrap_or_default(),
            };
            if stands == Stands::Stuck {
                fault.passes += 1;
            } else {
                fault.passes = 0;
            }
            if fault.passes >= STUCK_PASSES {
                fault.passes = 0;
                if fault.tries < STUCK_TRIES {
                    fault.tries += 1;
                    due.push((row.clone(), Due::Again(fault.tries)));
                } else if !fault.told {
                    fault.told = true;
                    due.push((row.clone(), Due::GivenUp));
                }
            }
            self.faults.insert(key, fault);
        }
        due
    }
}

/// How a repair ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Repair {
    /// Removed and set again.
    Set,
    /// Nothing was changed (why).
    Left(String),
    /// The channel may have no subscription now (why): its receiver waits
    /// for an arrival, which sets it.
    Unset(String),
}

/// Removes a stuck channel's subscription and sets it again. `read` gives
/// the channel's source now; it is asked only when the removal did not end
/// well, to tell a refusal from a lost answer.
pub fn repair(
    remove: impl FnOnce() -> api::ChangeResult,
    read: impl FnOnce() -> Result<Option<api::Source>, String>,
    set: impl FnOnce() -> api::ChangeResult,
) -> Repair {
    let removed = remove();
    if !removed.ok {
        match read() {
            Ok(None) => {}
            Ok(Some(_)) => return Repair::Left(removed.message),
            Err(e) => return Repair::Unset(format!("{}; {e}", removed.message)),
        }
    }
    let done = set();
    if done.ok {
        Repair::Set
    } else {
        Repair::Unset(done.message)
    }
}

impl super::Scenes {
    /// The stuck channels of `target`'s scene due in this pass, each set
    /// again with the switch lock held and the scene as stored then.
    pub(super) fn stuck_pass(
        &self,
        store: &Store,
        changes: &Changes,
        dante: &Shared,
        target: &Target,
        by: &str,
    ) -> Result<(), String> {
        let _one = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        if !still_target(store, target)? {
            return Ok(());
        }
        let Some(scene) = store.scene(&target.name)? else {
            return Ok(());
        };
        let due = self.stuck.lock().unwrap_or_else(|e| e.into_inner()).pass(
            target,
            &scene,
            &dante::snapshot(dante),
        );
        let user = arrival_user(&scene.name, by);
        for (row, due) in due {
            let what = format!(
                "{} {} ({}) stays on \"{}\"",
                row.rx_device,
                row.rx_channel,
                row.rx_label,
                SubStatus::SystemFail.label()
            );
            let (ok, end) = match due {
                Due::Again(n) => {
                    match self.set_again(store, changes, dante, target, &user, &row)? {
                        Some(Repair::Set) => (
                            true,
                            format!("removed and set again, try {n} of {STUCK_TRIES}"),
                        ),
                        Some(Repair::Left(why)) => (false, format!("not changed: {why}")),
                        Some(Repair::Unset(why)) => (
                            false,
                            format!(
                                "not set again: {why}; its receiver waits to be set as the scene"
                            ),
                        ),
                        None => continue,
                    }
                }
                Due::GivenUp => (
                    false,
                    format!("left as it is after {STUCK_TRIES} tries, until it goes off and on"),
                ),
            };
            let message = format!("{what}: {end}");
            info!(name = %scene.name, %message, ok, "scene follow: stuck channel");
            log_scene(changes, &user, "repair", &scene.name, ok, message);
        }
        Ok(())
    }

    /// Sets `row` again when its receiver, read live, still has it stuck;
    /// `None`: it has not, or an arrival is on its way for the receiver.
    /// The receiver is stored as waiting before the removal and no more
    /// after the set, so a crash or a failed set in between ends in an
    /// arrival, which sets the row.
    fn set_again(
        &self,
        store: &Store,
        changes: &Changes,
        dante: &Shared,
        target: &Target,
        user: &str,
        row: &api::SceneRow,
    ) -> Result<Option<Repair>, String> {
        let (now, unread) = live(dante, std::slice::from_ref(&row.rx_device));
        let Some(source) = &row.source else {
            return Ok(None);
        };
        if !unread.is_empty() || !is_stuck(row, &now) {
            info!(rx_device = %row.rx_device, rx_channel = row.rx_channel, ?unread,
                "scene follow: no longer stuck, or not read; left");
            return Ok(None);
        }
        if !self.wait_for(store, target, &row.rx_device)? {
            return Ok(None);
        }
        let ask = |source| api::SubscriptionChange {
            rx_device: row.rx_device.clone(),
            rx_channel: row.rx_channel,
            source,
        };
        let end = repair(
            || changes.apply_expecting(dante, user, &ask(None), source, None),
            || {
                let rx = dante::read_rx_now(dante, &row.rx_device)?;
                Ok(rx
                    .into_iter()
                    .find(|r| r.channel == row.rx_channel)
                    .and_then(|r| r.source))
            },
            || changes.apply(dante, user, &ask(Some(source.clone()))),
        );
        if !matches!(end, Repair::Unset(_)) {
            self.waits_no_more(store, target, &row.rx_device)?;
        }
        Ok(Some(end))
    }
}
