//! A scene follows its receivers as they come online (#252, owner
//! 13.12.2026: "povedal ktora scena a ty aby si to spravne nastavil a
//! odsledoval kedy sa ktore zariadenie zapne"). The last scene switched to
//! is the box's target. A receiver of it that is not listed at the switch,
//! or that goes off later, waits; once it is listed again in
//! [`SETTLE_PASSES`] passes in a row its rows that differ from the scene
//! are set through the one subscription path, read back and logged. A
//! receiver that stays on is not touched, but for a channel stuck on the
//! scene's own source (#325, `stuck.rs`): a change made by hand while it is
//! on stays until it goes off and on again, or the next switch. The
//! waiting receivers are stored with the last switch, so they still wait
//! after a restart; right after a start nothing is listed yet, so an
//! absence counts only once discovery has had [`START_GRACE`], or for a
//! receiver seen in this run.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use dcontroller_api as api;
use tracing::{info, warn};

use super::{
    arrival_user, listed, live, log_scene, part_of, plan, preview_with, renames, run_steps, totals,
};
use crate::change::Changes;
use crate::dante::{self, Shared};
use crate::history::{Store, unix_now};

/// How often the receivers of the target are looked at.
pub const EVERY: Duration = Duration::from_secs(5);
/// Passes in a row a receiver must be listed before its rows are set: a
/// device just listed may still be loading its own config.
pub const SETTLE_PASSES: u32 = 2;
/// The arrivals kept for the page, the newest last.
pub const ARRIVALS_MAX: usize = 32;
/// How many times an arrival whose send failed is tried (a pass apart)
/// before it is given up until the receiver goes off and on again.
pub const ARRIVAL_TRIES: u32 = 3;
/// Reads in a row without an answer before a service is read less often,
/// and how many passes apart then (a minute).
pub const UNREAD_FAST: u32 = 3;
pub const UNREAD_EVERY: u32 = 12;
/// How long after a start discovery lists the network: before it, a
/// receiver not listed yet is not taken as off.
pub const START_GRACE: Duration = Duration::from_secs(60);

/// An arrival to try again: a send failed. A row read back pending (its
/// source not on yet) is set and waits for its source, not for another send.
pub fn arrival_failed(t: &api::ApplyTotals) -> bool {
    t.failed > 0
}

/// The scene switched to and when (one switch, also after a restart).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub name: String,
    pub at: i64,
}

/// One waiting receiver: its name as the scene writes it, the passes in a
/// row it has been listed, its arrivals that failed, its reads in a row
/// that did not answer, and the passes it is left alone for that.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Wait {
    name: String,
    listed: u32,
    tries: u32,
    unread: u32,
    rest: u32,
}

/// The follow's state: the target, its waiting receivers (by lower-case
/// name), what was set on each arrival, and the receivers listed in this
/// run (lower-case).
#[derive(Debug, Default)]
pub struct Follow {
    target: Option<Target>,
    waiting: BTreeMap<String, Wait>,
    arrivals: Vec<api::SceneArrival>,
    seen: BTreeSet<String>,
}

impl Follow {
    /// A switch to `target` that could not set the receivers `missing`
    /// (not listed or not answering): they wait for their arrival.
    pub fn switched(&mut self, target: Target, missing: &[String]) {
        self.target = Some(target);
        self.arrivals.clear();
        self.waiting = missing
            .iter()
            .map(|n| {
                (
                    n.to_ascii_lowercase(),
                    Wait {
                        name: n.clone(),
                        ..Wait::default()
                    },
                )
            })
            .collect();
    }

    /// One pass over `receivers` (the target scene's, `None`: no target)
    /// with `listed` telling which are on the network now, `stored` the
    /// waiting receivers stored with the switch and `settled` whether
    /// discovery has had its [`START_GRACE`]. Gives the receivers whose
    /// rows are due now. A target not seen before (the server started, the
    /// scene was switched elsewhere) starts with the stored ones waiting,
    /// and once settled the ones not listed: the ones on are left as they
    /// are. Before that, only a receiver seen in this run that goes off
    /// waits.
    pub fn pass(
        &mut self,
        target: Option<Target>,
        receivers: &[String],
        listed: impl Fn(&str) -> bool,
        stored: &[String],
        settled: bool,
    ) -> Vec<String> {
        let Some(target) = target else {
            let seen = std::mem::take(&mut self.seen);
            *self = Follow {
                seen,
                ..Follow::default()
            };
            return Vec::new();
        };
        if self.target.as_ref() != Some(&target) {
            let mut wait: Vec<String> = stored.to_vec();
            if settled {
                for n in receivers.iter().filter(|n| !listed(n)) {
                    if !wait.iter().any(|w| w.eq_ignore_ascii_case(n)) {
                        wait.push(n.clone());
                    }
                }
            }
            info!(scene = %target.name, waiting = ?wait, settled, "scene follow: new target");
            self.switched(target, &wait);
        }
        let mut due = Vec::new();
        for n in receivers {
            let key = n.to_ascii_lowercase();
            if listed(n) {
                self.seen.insert(key.clone());
            }
            if !listed(n) {
                if !settled && !self.seen.contains(&key) {
                    continue;
                }
                let w = self.waiting.entry(key).or_insert_with(|| {
                    info!(device = %n, "scene follow: receiver off, waits for its arrival");
                    Wait {
                        name: n.clone(),
                        ..Wait::default()
                    }
                });
                // Off again: its next arrival is a new one, with every try.
                (w.listed, w.tries, w.unread, w.rest) = (0, 0, 0, 0);
            } else if let Some(w) = self.waiting.get_mut(&key) {
                if w.rest > 0 {
                    w.rest -= 1;
                    continue;
                }
                w.listed += 1;
                if w.listed >= SETTLE_PASSES {
                    due.push(w.name.clone());
                }
            }
        }
        due
    }

    /// The rows of `device` were set (or tried): it no longer waits.
    pub fn arrived(&mut self, arrival: api::SceneArrival) {
        self.waiting.remove(&arrival.device.to_ascii_lowercase());
        self.arrivals.push(arrival);
        if self.arrivals.len() > ARRIVALS_MAX {
            let cut = self.arrivals.len() - ARRIVALS_MAX;
            self.arrivals.drain(..cut);
        }
    }

    /// An arrival was run: with no failed send the receiver no longer
    /// waits; with one it is tried again on the next pass, up to
    /// [`ARRIVAL_TRIES`] in all. Whether it is tried again.
    pub fn arrival_done(&mut self, arrival: api::SceneArrival, failed: bool) -> bool {
        let key = arrival.device.to_ascii_lowercase();
        let again = failed
            && self.waiting.get_mut(&key).is_some_and(|w| {
                w.tries += 1;
                w.listed = SETTLE_PASSES.saturating_sub(1);
                w.tries < ARRIVAL_TRIES
            });
        if again {
            self.arrivals.push(arrival);
            if self.arrivals.len() > ARRIVALS_MAX {
                let cut = self.arrivals.len() - ARRIVALS_MAX;
                self.arrivals.drain(..cut);
            }
        } else {
            self.arrived(arrival);
        }
        again
    }

    /// `names` are no receivers of the target's scene now, or were renamed
    /// away (#251): they wait no more under these names.
    pub fn drop_waiting(&mut self, names: &[String]) {
        for n in names {
            if self.waiting.remove(&n.to_ascii_lowercase()).is_some() {
                info!(device = %n, "scene follow: renamed or no longer in the scene, waits no more under this name");
            }
        }
    }

    /// `device` waits for an arrival though it is listed (#325); `false`:
    /// it waits already.
    fn wait_for(&mut self, device: &str) -> bool {
        let key = device.to_ascii_lowercase();
        if self.waiting.contains_key(&key) {
            return false;
        }
        let name = device.to_owned();
        self.waiting.insert(
            key,
            Wait {
                name,
                ..Wait::default()
            },
        );
        true
    }

    fn waits_no_more(&mut self, device: &str) {
        self.waiting.remove(&device.to_ascii_lowercase());
    }

    /// `device` did not answer its live read: it is tried again on the
    /// next pass while it stays listed.
    pub fn not_read(&mut self, device: &str) {
        if let Some(w) = self.waiting.get_mut(&device.to_ascii_lowercase()) {
            w.listed = SETTLE_PASSES.saturating_sub(1);
        }
    }

    /// [`Follow::not_read`] for one that may stay so for long (a service
    /// whose status answers and whose settings do not): after
    /// [`UNREAD_FAST`] reads in a row it is read once in [`UNREAD_EVERY`]
    /// passes, until it goes off or is read.
    pub fn unread(&mut self, device: &str) {
        self.not_read(device);
        if let Some(w) = self.waiting.get_mut(&device.to_ascii_lowercase()) {
            w.unread += 1;
            if w.unread >= UNREAD_FAST {
                w.rest = UNREAD_EVERY - 1;
            }
        }
    }

    /// `device` answered its read: its unread ones count anew.
    pub fn read(&mut self, device: &str) {
        if let Some(w) = self.waiting.get_mut(&device.to_ascii_lowercase()) {
            w.unread = 0;
        }
    }

    /// `target` is the one followed now.
    pub fn is_target(&self, target: &Target) -> bool {
        self.target.as_ref() == Some(target)
    }

    /// The waiting receivers, as the scene writes them (to store).
    pub fn waiting_names(&self) -> Vec<String> {
        self.waiting.values().map(|w| w.name.clone()).collect()
    }

    /// The receivers waiting and the arrivals of `target`, when it is the
    /// one followed.
    pub fn state_of(&self, target: &Target) -> (Vec<String>, Vec<api::SceneArrival>) {
        if self.target.as_ref() != Some(target) {
            return (Vec::new(), Vec::new());
        }
        (
            self.waiting.values().map(|w| w.name.clone()).collect(),
            self.arrivals.clone(),
        )
    }
}

/// Follows the last scene switched to every [`EVERY`], until `stop`: its
/// receivers on one thread, its services on another, so reading a service
/// that answers slowly holds up no receiver's arrival (setting one takes
/// the switch lock, as a receiver's does).
pub fn start(
    scenes: Arc<super::Scenes>,
    store: Arc<Store>,
    changes: Arc<Changes>,
    dante: Shared,
    stop: Arc<AtomicBool>,
) {
    let services = (
        Arc::clone(&scenes),
        Arc::clone(&store),
        Arc::clone(&changes),
    );
    let started = Instant::now();
    passes("scene-follow", Arc::clone(&stop), move || {
        let settled = started.elapsed() >= START_GRACE;
        scenes.follow_pass(&store, &changes, &dante, settled)
    });
    let (scenes, store, changes) = services;
    passes("scene-services", stop, move || {
        scenes.follow_settings(&store, &changes)
    });
}

/// Runs `pass` every [`EVERY`] on a thread of its own, until `stop`.
fn passes(
    name: &'static str,
    stop: Arc<AtomicBool>,
    pass: impl Fn() -> Result<(), String> + Send + 'static,
) {
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            info!(
                name,
                every_s = EVERY.as_secs(),
                grace_s = START_GRACE.as_secs(),
                "scene follow: watching the last switch"
            );
            while !stop.load(Ordering::Relaxed) {
                if let Err(e) = pass() {
                    warn!(name, error = %e, "scene follow: pass failed");
                }
                let mut slept = Duration::ZERO;
                while slept < EVERY && !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(500));
                    slept += Duration::from_millis(500);
                }
            }
        })
        .expect("spawn a scene-follow thread");
}

/// The last switch is still `target`'s (not switched since, not deleted).
pub fn still_target(store: &Store, target: &Target) -> Result<bool, String> {
    Ok(store
        .last_switch()?
        .is_some_and(|(n, at, _)| n == target.name && at == target.at))
}

/// What one follow pass found: the target's scene, the target, who
/// switched to it and the receivers due now.
#[derive(Debug, Default)]
pub struct FollowStep {
    pub scene: Option<api::Scene>,
    pub target: Option<Target>,
    pub by: String,
    pub due: Vec<String>,
}

/// The receivers of `scene` surely renamed away (#251, `Fate::Renamed`):
/// not waited for under the old name. An unsure one still waits. Read only
/// while a receiver is not listed; a store that does not read leaves none.
fn renamed_away(store: &Store, scene: &api::Scene, devices: &api::Devices) -> Vec<String> {
    if scene.devices.iter().all(|n| listed(devices, n).is_some()) {
        return Vec::new();
    }
    match renames::read(store, scene, devices) {
        Ok((_, fates)) => scene
            .devices
            .iter()
            .filter(|n| fates.renamed(n))
            .cloned()
            .collect(),
        Err(e) => {
            warn!(name = %scene.name, error = %e, "scene follow: remembered devices not read, renames not known");
            Vec::new()
        }
    }
}

/// One pass of `follow` against the store's last switch and `devices` (the
/// list now): the stored waiting set goes in, and the set after the pass is
/// stored again when it changed. A receiver surely renamed waits no more.
pub fn follow_step(
    store: &Store,
    follow: &mut Follow,
    devices: &api::Devices,
    settled: bool,
) -> Result<FollowStep, String> {
    let last = store.last_switch_waiting()?;
    let scene = match &last {
        Some((name, ..)) => store.scene(name)?,
        None => None,
    };
    let (target, by, stored) = match (last, &scene) {
        (Some((name, at, user, waiting)), Some(_)) => (Some(Target { name, at }), user, waiting),
        _ => (None, String::new(), Vec::new()),
    };
    let away = scene
        .as_ref()
        .map(|s| renamed_away(store, s, devices))
        .unwrap_or_default();
    let here = |n: &&String| !away.iter().any(|a| a.eq_ignore_ascii_case(n));
    let receivers: Vec<String> = scene
        .as_ref()
        .map(|s| s.devices.iter().filter(here).cloned().collect())
        .unwrap_or_default();
    // Only a receiver of the scene waits: a name it took a new name for
    // (#251) waits no more, stored or held here.
    let ours = |n: &&String| receivers.iter().any(|r| r.eq_ignore_ascii_case(n));
    let waits: Vec<String> = stored.iter().filter(ours).cloned().collect();
    let gone: Vec<String> = follow
        .waiting_names()
        .into_iter()
        .filter(|n| !ours(&n))
        .collect();
    follow.drop_waiting(&gone);
    let due = follow.pass(
        target.clone(),
        &receivers,
        |n| listed(devices, n).is_some(),
        &waits,
        settled,
    );
    let after = follow.waiting_names();
    if let Some(t) = &target
        && after != stored
    {
        info!(name = %t.name, waiting = ?after, "scene follow: waiting receivers stored");
        store.set_last_waiting(&t.name, t.at, &after)?;
    }
    Ok(FollowStep {
        scene,
        target,
        by,
        due,
    })
}

impl super::Scenes {
    /// One pass of the follow (#252): the receivers of the last switch that
    /// came online get their rows that differ from the scene, read live,
    /// sent through the one subscription path and read back, each arrival
    /// one `scene`/`arrival` entry in Changes. `settled`: discovery has had
    /// its start grace. Each arrival holds the switch lock (a switch waits
    /// for it, and one made since stops the rest).
    pub fn follow_pass(
        &self,
        store: &Store,
        changes: &Changes,
        dante: &Shared,
        settled: bool,
    ) -> Result<(), String> {
        let FollowStep {
            scene,
            target,
            by,
            due,
        } = {
            let _one = self.lock.lock().unwrap_or_else(|e| e.into_inner());
            let now = dante::snapshot(dante);
            let mut f = self.follow.lock().unwrap_or_else(|e| e.into_inner());
            follow_step(store, &mut f, &now, settled)?
        };
        let (Some(_), Some(target)) = (scene, target) else {
            return Ok(());
        };
        self.arrivals(store, &target, &due, |scene, device| {
            self.arrival(store, changes, dante, scene, &target, device, &by);
        })?;
        self.stuck_pass(store, changes, dante, &target, &by)
    }

    /// `device`, listed and about to lose a subscription for a moment
    /// (#325), waits for an arrival, stored. `false`: it waits already, or
    /// `target` is not the one followed.
    pub fn wait_for(&self, store: &Store, target: &Target, device: &str) -> Result<bool, String> {
        let mut f = self.follow.lock().unwrap_or_else(|e| e.into_inner());
        if !f.is_target(target) || !f.wait_for(device) {
            return Ok(false);
        }
        match store.set_last_waiting(&target.name, target.at, &f.waiting_names()) {
            Ok(true) => Ok(true),
            r => {
                f.waits_no_more(device);
                r
            }
        }
    }

    /// The subscription of `device` is set again: it waits no more, stored.
    pub fn waits_no_more(
        &self,
        store: &Store,
        target: &Target,
        device: &str,
    ) -> Result<bool, String> {
        let mut f = self.follow.lock().unwrap_or_else(|e| e.into_inner());
        f.waits_no_more(device);
        store.set_last_waiting(&target.name, target.at, &f.waiting_names())
    }

    /// Runs `arrive` for each receiver of `due` in turn, each with the
    /// switch lock held and the scene as stored once it holds it (#164: a
    /// carried rename between two arrivals moved its rows); stops once the
    /// last switch is no longer `target`'s. A receiver the scene no longer
    /// names (carried to a new name) has no arrival under the old one.
    pub fn arrivals(
        &self,
        store: &Store,
        target: &Target,
        due: &[String],
        mut arrive: impl FnMut(&api::Scene, &str),
    ) -> Result<(), String> {
        for device in due {
            let _one = self.lock.lock().unwrap_or_else(|e| e.into_inner());
            if !still_target(store, target)? {
                info!(name = %target.name, %device, "scene follow: switched since, the arrival is left to the new target");
                return Ok(());
            }
            let Some(scene) = store.scene(&target.name)? else {
                info!(name = %target.name, %device, "scene follow: the scene is gone, no arrival");
                return Ok(());
            };
            if !scene.devices.iter().any(|d| d.eq_ignore_ascii_case(device)) {
                info!(name = %target.name, %device, "scene follow: no longer a receiver of the scene (renamed since), no arrival under this name");
                continue;
            }
            arrive(&scene, device);
        }
        Ok(())
    }

    /// Sets the rows of `device`, which came online, as `scene` asks.
    #[allow(clippy::too_many_arguments)]
    fn arrival(
        &self,
        store: &Store,
        changes: &Changes,
        dante: &Shared,
        scene: &api::Scene,
        target: &Target,
        device: &str,
        by: &str,
    ) {
        let part = part_of(scene, device);
        let (now, unread) = live(dante, &part.devices);
        if !unread.is_empty() {
            warn!(name = %scene.name, %device, "scene follow: came online but did not answer the read, tried again");
            self.follow
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .not_read(device);
            return;
        }
        let user = arrival_user(&scene.name, by);
        // Its rows from a source renamed, unsure or never listed are held (#251).
        let (absent, fates) = match renames::read(store, &part, &now) {
            Ok(x) => x,
            Err(e) => {
                warn!(name = %scene.name, %device, error = %e, "scene follow: remembered devices not read, tried again");
                self.follow
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .not_read(device);
                return;
            }
        };
        let p = preview_with(&part, &now, &absent, &fates);
        let steps = plan(&part, &p);
        info!(name = %scene.name, %device, rows = part.rows.len(), changes = p.changes, "scene follow: receiver came online");
        let done = run_steps(&part, &steps, |c| changes.apply(dante, &user, c));
        let rows = self.read_back(dante, &part, &done);
        let t = totals(&rows);
        let message = format!(
            "{device} came online: {} rows: {}; read back {} as the scene, {} not",
            t.rows,
            t.counts(),
            t.ok,
            t.not_ok
        );
        // Sent first, stored after: a crash or a failed write in between
        // sets it again on the next start (at least once, never lost).
        let ok = t.failed == 0 && t.not_ok == 0;
        let failed = arrival_failed(&t);
        let (again, waiting) = {
            let mut f = self.follow.lock().unwrap_or_else(|e| e.into_inner());
            // The switch lock is held, so no switch lands during the send;
            // checked again so an arrival never touches another target.
            if !f.is_target(target) {
                warn!(name = %scene.name, %device, "scene follow: the target moved during the arrival, its result is not kept");
                log_scene(changes, &user, "arrival", &scene.name, ok, message);
                return;
            }
            let again = f.arrival_done(
                api::SceneArrival {
                    device: device.to_owned(),
                    at: u64::try_from(unix_now()).unwrap_or(0),
                    totals: t,
                    message: message.clone(),
                },
                failed,
            );
            (again, f.waiting_names())
        };
        let mut message = message;
        if failed {
            message.push_str(if again {
                "; tried again on the next pass"
            } else {
                "; given up until it goes off and on"
            });
        }
        match store.set_last_waiting(&target.name, target.at, &waiting) {
            Ok(true) => {}
            Ok(false) => {
                warn!(name = %scene.name, %device, "scene follow: waiting receivers not stored, the last switch moved");
                message.push_str("; the waiting receivers were not stored: the last switch moved");
            }
            Err(e) => {
                warn!(name = %scene.name, %device, error = %e, "scene follow: waiting receivers not stored");
                message.push_str(&format!("; the waiting receivers were not stored: {e}"));
            }
        }
        info!(name = %scene.name, %device, %message, again, "scene follow: arrival done");
        log_scene(changes, &user, "arrival", &scene.name, ok, message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(name: &str, at: i64) -> Target {
        Target {
            name: name.into(),
            at,
        }
    }

    fn arrival(device: &str) -> api::SceneArrival {
        api::SceneArrival {
            device: device.into(),
            at: 1,
            ..api::SceneArrival::default()
        }
    }

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn a_receiver_missing_at_the_switch_is_due_after_two_passes_listed() {
        let mut f = Follow::default();
        let rx = names(&["strih", "Yamaha"]);
        f.switched(t("snv", 10), &names(&["Yamaha"]));
        // Still off: nothing due.
        assert!(
            f.pass(Some(t("snv", 10)), &rx, |n| n == "strih", &[], true)
                .is_empty()
        );
        // Listed once: it may still load its own config.
        assert!(
            f.pass(Some(t("snv", 10)), &rx, |_| true, &[], true)
                .is_empty()
        );
        assert_eq!(
            f.pass(Some(t("snv", 10)), &rx, |_| true, &[], true),
            ["Yamaha"]
        );
        f.arrived(arrival("Yamaha"));
        // Set: never again while it stays on.
        assert!(
            f.pass(Some(t("snv", 10)), &rx, |_| true, &[], true)
                .is_empty()
        );
        assert_eq!(f.state_of(&t("snv", 10)), (vec![], vec![arrival("Yamaha")]));
    }

    #[test]
    fn a_receiver_that_blinks_off_starts_its_count_again() {
        let mut f = Follow::default();
        let rx = names(&["a"]);
        f.switched(t("s", 1), &names(&["a"]));
        assert!(f.pass(Some(t("s", 1)), &rx, |_| true, &[], true).is_empty());
        assert!(
            f.pass(Some(t("s", 1)), &rx, |_| false, &[], true)
                .is_empty()
        );
        assert!(f.pass(Some(t("s", 1)), &rx, |_| true, &[], true).is_empty());
        assert_eq!(f.pass(Some(t("s", 1)), &rx, |_| true, &[], true), ["a"]);
    }

    #[test]
    fn a_receiver_on_at_the_switch_waits_only_once_it_goes_off() {
        let mut f = Follow::default();
        let rx = names(&["a", "b"]);
        f.switched(t("s", 1), &[]);
        // A change by hand while it is on is never undone by the follow.
        for _ in 0..5 {
            assert!(f.pass(Some(t("s", 1)), &rx, |_| true, &[], true).is_empty());
        }
        assert!(
            f.pass(Some(t("s", 1)), &rx, |n| n != "b", &[], true)
                .is_empty()
        );
        assert_eq!(f.state_of(&t("s", 1)).0, ["b"]);
        assert!(f.pass(Some(t("s", 1)), &rx, |_| true, &[], true).is_empty());
        assert_eq!(f.pass(Some(t("s", 1)), &rx, |_| true, &[], true), ["b"]);
    }

    #[test]
    fn a_server_start_takes_no_absence_as_off_until_discovery_settled() {
        // Right after a start nothing is listed yet: no receiver waits for
        // that, and the ones that turn up are left as they are.
        let mut f = Follow::default();
        let rx = names(&["a", "b"]);
        assert!(
            f.pass(Some(t("s", 1)), &rx, |_| false, &[], false)
                .is_empty()
        );
        assert!(f.state_of(&t("s", 1)).0.is_empty());
        assert!(
            f.pass(Some(t("s", 1)), &rx, |_| true, &[], false)
                .is_empty()
        );
        for _ in 0..3 {
            assert!(f.pass(Some(t("s", 1)), &rx, |_| true, &[], true).is_empty());
        }
        assert!(f.state_of(&t("s", 1)).0.is_empty());
        // One seen in this run that goes off waits, settled or not.
        let mut g = Follow::default();
        g.pass(Some(t("s", 1)), &rx, |_| true, &[], false);
        g.pass(Some(t("s", 1)), &rx, |n| n != "b", &[], false);
        assert_eq!(g.state_of(&t("s", 1)).0, ["b"]);
    }

    #[test]
    fn a_receiver_waiting_before_a_restart_still_waits_after_it() {
        // It came online while the server was down: it is set once seen.
        let mut f = Follow::default();
        let rx = names(&["Yamaha", "strih"]);
        let stored = names(&["Yamaha"]);
        assert!(
            f.pass(Some(t("s", 1)), &rx, |_| true, &stored, true)
                .is_empty()
        );
        assert_eq!(f.state_of(&t("s", 1)).0, ["Yamaha"]);
        assert_eq!(
            f.pass(Some(t("s", 1)), &rx, |_| true, &stored, true),
            ["Yamaha"]
        );
        assert_eq!(f.waiting_names(), ["Yamaha"]);
        f.arrived(arrival("Yamaha"));
        assert!(f.waiting_names().is_empty());
    }

    #[test]
    fn a_target_first_seen_waits_only_for_the_receivers_off_now() {
        // The server starts with the rig half on: the ones on keep their state.
        let mut f = Follow::default();
        let rx = names(&["on", "off"]);
        assert!(
            f.pass(Some(t("s", 1)), &rx, |n| n == "on", &[], true)
                .is_empty()
        );
        assert_eq!(f.state_of(&t("s", 1)).0, ["off"]);
        assert!(f.pass(Some(t("s", 1)), &rx, |_| true, &[], true).is_empty());
        assert_eq!(f.pass(Some(t("s", 1)), &rx, |_| true, &[], true), ["off"]);
    }

    #[test]
    fn a_new_switch_replaces_the_target_and_its_arrivals() {
        let mut f = Follow::default();
        let rx = names(&["a"]);
        f.switched(t("s", 1), &names(&["a"]));
        f.arrived(arrival("a"));
        // Another switch (also one stored elsewhere, a later `at`).
        assert!(
            f.pass(Some(t("s", 2)), &rx, |_| false, &[], true)
                .is_empty()
        );
        assert_eq!(f.state_of(&t("s", 2)), (names(&["a"]), vec![]));
        // The old target shows nothing.
        assert_eq!(f.state_of(&t("s", 1)), (vec![], vec![]));
        // No target (the scene deleted): nothing waits.
        assert!(f.pass(None, &rx, |_| true, &[], true).is_empty());
        assert_eq!(f.state_of(&t("s", 2)), (vec![], vec![]));
    }

    #[test]
    fn a_receiver_that_did_not_answer_is_tried_on_the_next_pass() {
        let mut f = Follow::default();
        let rx = names(&["a"]);
        f.switched(t("s", 1), &names(&["a"]));
        f.pass(Some(t("s", 1)), &rx, |_| true, &[], true);
        assert_eq!(f.pass(Some(t("s", 1)), &rx, |_| true, &[], true), ["a"]);
        f.not_read("A");
        assert_eq!(f.pass(Some(t("s", 1)), &rx, |_| true, &[], true), ["a"]);
    }

    #[test]
    fn names_are_matched_case_aside_and_the_scene_spelling_is_kept() {
        let mut f = Follow::default();
        f.switched(t("s", 1), &names(&["Yamaha"]));
        let rx = names(&["Yamaha"]);
        f.pass(
            Some(t("s", 1)),
            &rx,
            |n| n.eq_ignore_ascii_case("yamaha"),
            &[],
            true,
        );
        assert_eq!(
            f.pass(Some(t("s", 1)), &rx, |_| true, &[], true),
            ["Yamaha"]
        );
        f.arrived(arrival("YAMAHA"));
        assert!(f.state_of(&t("s", 1)).0.is_empty());
    }

    #[test]
    fn a_failed_arrival_is_tried_again_a_bounded_number_of_times() {
        let mut f = Follow::default();
        let rx = names(&["a", "b"]);
        f.switched(t("s", 1), &names(&["a", "b"]));
        f.pass(Some(t("s", 1)), &rx, |_| true, &[], true);
        assert_eq!(
            f.pass(Some(t("s", 1)), &rx, |_| true, &[], true),
            ["a", "b"]
        );
        // b's rows are set: it no longer waits.
        assert!(!f.arrival_done(arrival("b"), false));
        // a's send failed: it is tried again on the next pass.
        for _ in 1..ARRIVAL_TRIES {
            assert!(f.arrival_done(arrival("a"), true));
            assert_eq!(f.waiting_names(), ["a"]);
            assert_eq!(f.pass(Some(t("s", 1)), &rx, |_| true, &[], true), ["a"]);
        }
        // The last try failed too: given up (each try shown), until it
        // goes off and on again.
        assert!(!f.arrival_done(arrival("a"), true));
        assert!(f.waiting_names().is_empty());
        assert_eq!(f.state_of(&t("s", 1)).1.len(), 1 + ARRIVAL_TRIES as usize);
        assert!(f.pass(Some(t("s", 1)), &rx, |_| true, &[], true).is_empty());
        f.pass(Some(t("s", 1)), &rx, |n| n != "a", &[], true);
        f.pass(Some(t("s", 1)), &rx, |_| true, &[], true);
        assert_eq!(f.pass(Some(t("s", 1)), &rx, |_| true, &[], true), ["a"]);
        assert!(f.arrival_done(arrival("a"), true));
    }

    #[test]
    fn a_receiver_that_goes_off_mid_retry_gets_a_fresh_budget() {
        let mut f = Follow::default();
        let rx = names(&["a"]);
        f.switched(t("s", 1), &names(&["a"]));
        f.pass(Some(t("s", 1)), &rx, |_| true, &[], true);
        f.pass(Some(t("s", 1)), &rx, |_| true, &[], true);
        assert!(f.arrival_done(arrival("a"), true));
        // Off and on again: a new arrival with every try.
        f.pass(Some(t("s", 1)), &rx, |_| false, &[], true);
        f.pass(Some(t("s", 1)), &rx, |_| true, &[], true);
        assert_eq!(f.pass(Some(t("s", 1)), &rx, |_| true, &[], true), ["a"]);
        for _ in 1..ARRIVAL_TRIES {
            assert!(f.arrival_done(arrival("a"), true));
        }
        assert!(!f.arrival_done(arrival("a"), true));
    }

    #[test]
    fn only_a_failed_send_is_tried_again_not_a_source_still_off() {
        let totals = |failed, not_ok| api::ApplyTotals {
            rows: 2,
            failed,
            not_ok,
            ..api::ApplyTotals::default()
        };
        assert!(arrival_failed(&totals(1, 1)));
        // Set, but its source is not on yet: pending, nothing to send again.
        assert!(!arrival_failed(&totals(0, 2)));
        assert!(!arrival_failed(&totals(0, 0)));
    }

    #[test]
    fn the_target_followed_is_the_last_one_seen() {
        let mut f = Follow::default();
        assert!(!f.is_target(&t("s", 1)));
        f.switched(t("s", 1), &[]);
        assert!(f.is_target(&t("s", 1)));
        f.pass(Some(t("s", 2)), &names(&["a"]), |_| true, &[], true);
        assert!(!f.is_target(&t("s", 1)) && f.is_target(&t("s", 2)));
    }

    #[test]
    fn only_the_newest_arrivals_are_kept() {
        let mut f = Follow::default();
        f.switched(t("s", 1), &[]);
        for i in 0..ARRIVALS_MAX + 3 {
            f.arrived(arrival(&format!("d{i}")));
        }
        let (_, a) = f.state_of(&t("s", 1));
        assert_eq!(a.len(), ARRIVALS_MAX);
        assert_eq!(a[0].device, "d3");
        assert_eq!(a.last().unwrap().device, format!("d{}", ARRIVALS_MAX + 2));
    }

    /// Unread reads count in a row: an answered one starts them anew.
    #[test]
    fn an_answered_read_ends_the_rest_an_unread_service_was_given() {
        let t = Target {
            name: "s".into(),
            at: 1,
        };
        let all = ["a".to_owned()];
        let mut f = Follow::default();
        f.switched(t.clone(), &all);
        let due = |f: &mut Follow| {
            !f.pass(Some(t.clone()), &all, |_| true, &[], false)
                .is_empty()
        };
        assert!(!due(&mut f) && due(&mut f));
        for _ in 1..UNREAD_FAST {
            f.unread("a");
            assert!(due(&mut f));
        }
        f.read("a");
        f.unread("a");
        assert!(due(&mut f), "one unread read is no row of them");
        f.unread("a");
        assert!(due(&mut f));
        f.unread("a");
        for _ in 1..UNREAD_EVERY {
            assert!(!due(&mut f));
        }
        assert!(due(&mut f));
    }
}
