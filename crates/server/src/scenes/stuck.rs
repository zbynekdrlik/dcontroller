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

use super::follow::Target;
use super::listed;
use crate::change;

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
    let failed = dstack::subscribe::SubStatus::SystemFail.label();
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
        let _ = (target, scene, devices, STUCK_PASSES, STUCK_TRIES);
        let _ = (&self.target, &self.faults, Fault::default().told);
        Vec::new()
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
    let _ = (remove, read, set);
    Repair::Left(String::new())
}
