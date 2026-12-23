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
use super::{arrival_user, listed, log_scene};
use crate::change::renew::Renewed;
use crate::change::{self, Changes};
use crate::dante::{self, Shared};
use crate::history::Store;

/// Passes (of [`super::follow::EVERY`]) a channel must be listed as stuck
/// before it is set again, and between two tries: 30 s, longer than a flow
/// takes to come back. The list is up to 30 s old, so the renewal reads the
/// channel once more itself.
pub const STUCK_PASSES: u32 = 6;
/// How many times a stuck channel is set again before it is left as it is,
/// counted until it is connected or its receiver goes off.
pub const STUCK_TRIES: u32 = 3;

/// One channel that was stuck and is not connected since.
#[derive(Debug, Default)]
struct Fault {
    /// Passes in a row it waits for its next try.
    passes: u32,
    /// Renewals sent.
    tries: u32,
    /// A renewal removed its subscription and could not set it: it is set
    /// for as long as the channel stays empty.
    owed: bool,
    /// It was said that it is left as it is.
    told: bool,
}

/// What is due for a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Due {
    /// Renew it; the try's number, from 1.
    Again(u32),
    /// Set what a renewal left empty.
    Owed,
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
    /// The receiver is off, or the scene asks for no source.
    Off,
    /// Connected, or on another source than the scene's.
    Fine,
    /// Neither: on its way, another error, its source off, not read.
    Between,
    Stuck,
}

fn stands(row: &api::SceneRow, devices: &api::Devices) -> Stands {
    let (Some(want), Some(rx)) = (&row.source, listed(devices, &row.rx_device)) else {
        return Stands::Off;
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

fn key(row: &api::SceneRow) -> (String, u16) {
    (row.rx_device.to_ascii_lowercase(), row.rx_channel)
}

impl Stuck {
    /// One pass over the rows of `scene`, the one of `target`: the rows due.
    /// At most one of them is a renewal, the one that waits longest: it
    /// takes seconds under the switch lock, and a source that restarts can
    /// leave many channels stuck just when somebody switches or patches.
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
        let mut next: Option<(u32, &api::SceneRow)> = None;
        for row in &scene.rows {
            let known = before.remove(&key(row));
            let mut fault = match (known, stands(row, devices)) {
                // Off for a moment, it may have no arrival: the next renewal
                // tells whether one set it.
                (Some(mut f), Stands::Off) if f.owed => {
                    f.passes = 0;
                    f
                }
                (_, Stands::Off) => continue,
                // Whatever the list says of an empty channel: the renewal
                // reads it itself.
                (Some(mut f), _) if f.owed => {
                    f.passes += 1;
                    f
                }
                (_, Stands::Fine) | (None, Stands::Between) => continue,
                (Some(mut f), Stands::Between) => {
                    f.passes = 0;
                    f
                }
                (f, Stands::Stuck) => {
                    let mut f = f.unwrap_or_default();
                    f.passes += 1;
                    f
                }
            };
            if fault.passes >= STUCK_PASSES && !fault.owed && fault.tries >= STUCK_TRIES {
                fault.passes = 0;
                if !fault.told {
                    fault.told = true;
                    due.push((row.clone(), Due::GivenUp));
                }
            }
            if fault.passes >= STUCK_PASSES && next.is_none_or(|(p, _)| fault.passes > p) {
                next = Some((fault.passes, row));
            }
            self.faults.insert(key(row), fault);
        }
        if let Some((_, row)) = next
            && let Some(f) = self.faults.get_mut(&key(row))
        {
            f.passes = 0;
            let what = if f.owed {
                Due::Owed
            } else {
                Due::Again(f.tries + 1)
            };
            due.push((row.clone(), what));
        }
        due
    }

    /// The renewal of `row` ended so: only one that sent something is a try.
    pub fn renewed(&mut self, row: &api::SceneRow, end: &Renewed) {
        let Some(f) = self.faults.get_mut(&key(row)) else {
            return;
        };
        match end {
            Renewed::Unread(_) => {}
            Renewed::Left(_) => f.owed = false,
            Renewed::Set | Renewed::Kept(_) | Renewed::Empty(_) => {
                if !f.owed {
                    f.tries += 1;
                }
                f.owed = matches!(end, Renewed::Empty(_));
            }
        }
    }
}

impl super::Scenes {
    /// The stuck channels of `target`'s scene due in this pass, each
    /// renewed with the switch lock held and the scene as stored then.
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
        let mut stuck = self.stuck.lock().unwrap_or_else(|e| e.into_inner());
        let user = arrival_user(&scene.name, by);
        for (row, due) in stuck.pass(target, &scene, &dante::snapshot(dante)) {
            let Some(want) = &row.source else { continue };
            let label = SubStatus::SystemFail.label();
            let (owed, why) = match due {
                Due::Again(n) => (
                    false,
                    format!("stuck on \"{label}\", try {n} of {STUCK_TRIES}"),
                ),
                Due::Owed => (true, format!("stuck on \"{label}\" before")),
                Due::GivenUp => {
                    let message = format!(
                        "{} RX {} ({}) stays on \"{label}\": left as it is after {STUCK_TRIES} tries, until it goes off and on",
                        row.rx_device, row.rx_channel, row.rx_label
                    );
                    info!(name = %scene.name, %message, "scene follow: stuck channel");
                    log_scene(changes, &user, "repair", &scene.name, false, message);
                    continue;
                }
            };
            let at = (
                row.rx_device.as_str(),
                row.rx_channel,
                row.rx_label.as_str(),
            );
            let end = changes.renew(dante, &user, at, want, owed, &why);
            stuck.renewed(&row, &end);
        }
        Ok(())
    }
}
