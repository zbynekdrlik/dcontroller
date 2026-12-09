//! A device seen under a new name keeps its Map place and its history at
//! once (#217, decided 9.12.2026: dcontroller's own records, no routing;
//! the scenes move only with the confirmed re-route, `reroute::scenes_after`).
//!
//! The move is made without a confirmation, so it is made only for a rename
//! seen as it happened ([`follows`]): the old name was listed in the last
//! two passes of this run and is gone, the new name came up (or back) no
//! earlier than one pass before it went, on the same box and ARC port ([`renamed_to`]),
//! and the new name has no records of its own (no place, no last record of
//! another box or port). A dstack app that takes a slot another one freed
//! (dsend closed, dlisten started on its port) is another device, and its
//! own place and history must never be merged into the gone one's; it
//! stays the rename alarm's, whose re-route someone confirms. Each move is
//! a `rename`/`follow` entry in Changes.

use std::collections::HashMap;

use dcontroller_api as api;
use tracing::{info, warn};

use super::{EVERY, port, renamed_to, same_box};
use crate::carry::store::Moved;
use crate::change::Changes;
use crate::history::Store;

/// The pass length, seconds.
fn every_s() -> i64 {
    i64::try_from(EVERY.as_secs()).unwrap_or(30)
}

/// When this run listed each name: since when it has been listed without
/// a gap (a name listed again after a gap starts anew) and last (unix
/// seconds), by its name in lower case.
#[derive(Debug, Default)]
pub struct Sightings(HashMap<String, (i64, i64)>);

impl Sightings {
    /// The names `listed` at `now`; a name not listed for an hour is
    /// forgotten (a rename that old is no longer seen as it happened).
    pub fn see(&mut self, listed: &[api::Device], now: i64) {
        let gap = every_s() * 3 / 2;
        for d in listed {
            self.0
                .entry(d.name.to_ascii_lowercase())
                .and_modify(|(since, last)| {
                    if now - *last > gap {
                        *since = now;
                    }
                    *last = now;
                })
                .or_insert((now, now));
        }
        self.0.retain(|_, (_, last)| now - *last < 3600);
    }

    fn of(&self, name: &str) -> Option<(i64, i64)> {
        self.0.get(&name.to_ascii_lowercase()).copied()
    }
}

/// Every remembered device that `listed` holds under a new name, seen as
/// it happened (the module's rules), as `(old, new)`: `seen` this run's
/// sightings (with `now`'s listing in), `placed` the names with a place on
/// the Map.
pub fn follows(
    known: &[(api::Device, i64)],
    listed: &[api::Device],
    seen: &Sightings,
    placed: &[String],
    now: i64,
) -> Vec<(String, String)> {
    let record = |name: &str| {
        known
            .iter()
            .find(|(k, _)| k.name.eq_ignore_ascii_case(name))
    };
    let mut out: Vec<(String, String)> = known
        .iter()
        .filter(|(d, _)| !listed.iter().any(|l| l.name.eq_ignore_ascii_case(&d.name)))
        .filter_map(|(d, _)| {
            let new = renamed_to(d, listed.iter())?;
            let (_, gone) = seen.of(&d.name)?;
            let (came, _) = seen.of(&new.name)?;
            // Gone just now, and the new name came up as it went.
            let in_place = gone >= now - 2 * every_s() && came >= gone - every_s();
            // The new name's own records: none, or this box's under it
            // before (a rename back).
            let own = record(&new.name)
                .is_some_and(|(k, _)| port(&k.address) != port(&d.address) || !same_box(k, d));
            let has_place = placed.iter().any(|p| p.eq_ignore_ascii_case(&new.name));
            (in_place && !own && !has_place).then(|| (d.name.clone(), new.name.clone()))
        })
        .collect();
    out.sort();
    out
}

/// The renames already followed while they hold: each is followed once,
/// again only after it stopped (renamed back) and came again.
#[derive(Debug, Default)]
pub struct Followed(Vec<(String, String)>);

impl Followed {
    /// The renames of this pass (`now`, from [`follows`]) not followed yet.
    pub fn due(&mut self, now: Vec<(String, String)>) -> Vec<(String, String)> {
        // A rename no longer seen (renamed back, forgotten) is due again
        // when it comes again.
        self.0.retain(|p| now.contains(p));
        now.into_iter().filter(|p| !self.0.contains(p)).collect()
    }

    /// `old` to `new` is followed: not due again while it holds.
    pub fn done(&mut self, old: &str, new: &str) {
        let p = (old.to_owned(), new.to_owned());
        if !self.0.contains(&p) {
            self.0.push(p);
        }
    }
}

/// The known-devices thread's follow state across its passes.
#[derive(Debug, Default)]
pub struct Follower {
    seen: Sightings,
    followed: Followed,
}

impl Follower {
    /// One pass at `now`: each rename seen as it happened and not followed
    /// yet moves the place and the history to the new name
    /// (`Store::follow_name`), logged; none while dcontroller's own carried
    /// rename runs (`carrying`: it moves the stored names itself).
    pub fn pass(
        &mut self,
        store: &Store,
        changes: &Changes,
        listed: &[api::Device],
        now: i64,
        carrying: bool,
    ) {
        self.seen.see(listed, now);
        let (known, places) = match (store.known(), store.places()) {
            (Ok(k), Ok(p)) => (k, p),
            (Err(e), _) | (_, Err(e)) => {
                warn!(error = %e, "known devices: not read, no rename followed");
                return;
            }
        };
        let placed: Vec<String> = places.places.into_iter().map(|p| p.device).collect();
        let due = self
            .followed
            .due(follows(&known, listed, &self.seen, &placed, now));
        if carrying {
            if !due.is_empty() {
                info!(renames = ?due, "known devices: a carried rename runs, renames followed on the next pass");
            }
            return;
        }
        for (old, new) in due {
            match store.follow_name(&old, &new) {
                Ok(m) => {
                    self.followed.done(&old, &new);
                    if m != Moved::default() {
                        info!(%old, %new, moved = %m.text(), "known devices: a rename seen, the place and the history follow the new name");
                        log(changes, &old, &new, now, &m);
                    }
                }
                Err(e) => {
                    warn!(%old, %new, error = %e, "known devices: the place and the history did not follow the rename (tried again on the next pass)")
                }
            }
        }
    }
}

/// The move's entry in the changes log (made by no user: the device's
/// rename, seen).
fn log(changes: &Changes, old: &str, new: &str, now: i64, m: &Moved) {
    changes.log_made(&api::ChangeEntry {
        at: u64::try_from(now).unwrap_or(0),
        user: crate::dante::DEVICE_STATUS.to_owned(),
        kind: "rename".to_owned(),
        what: "follow".to_owned(),
        rx_device: new.to_owned(),
        name_before: Some(old.to_owned()),
        name_after: Some(new.to_owned()),
        ok: true,
        message: m.text(),
        ..api::ChangeEntry::default()
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAC: &str = "02:00:00:00:00:01";

    fn dev(name: &str, address: &str) -> api::Device {
        api::Device {
            name: name.into(),
            address: address.into(),
            clock: Some(api::Clock {
                id: MAC.into(),
                ..api::Clock::default()
            }),
            ..api::Device::default()
        }
    }

    /// `names` listed at each of `times`, in turn.
    fn sightings(passes: &[(i64, &[&str])]) -> Sightings {
        let mut s = Sightings::default();
        for (t, names) in passes {
            let listed: Vec<api::Device> = names.iter().map(|n| dev(n, "x")).collect();
            s.see(&listed, *t);
        }
        s
    }

    const T: i64 = 1_800_000_000;

    #[test]
    fn a_rename_seen_as_it_happened_is_followed() {
        let known = vec![(dev("nb-bridge", "192.0.2.13:4442"), T - 30)];
        let listed = [dev("nb-studio", "192.0.2.13:4442")];
        // Listed for a while, gone this pass; the new name came up now.
        let seen = sightings(&[
            (T - 600, &["nb-bridge"]),
            (T - 30, &["nb-bridge"]),
            (T, &["nb-studio"]),
        ]);
        assert_eq!(
            follows(&known, &listed, &seen, &[], T),
            [("nb-bridge".to_owned(), "nb-studio".to_owned())]
        );
        // The new name came up a pass before the old went (discovery
        // listed both for a moment): still the rename.
        let both = sightings(&[
            (T - 60, &["nb-bridge"]),
            (T - 30, &["nb-bridge", "nb-studio"]),
            (T, &["nb-studio"]),
        ]);
        assert_eq!(follows(&known, &listed, &both, &[], T).len(), 1);
    }

    #[test]
    fn a_rename_not_seen_as_it_happened_is_left_to_the_confirmed_re_route() {
        let known = vec![(dev("nb-bridge", "192.0.2.13:4442"), T - 3000)];
        let listed = [dev("nb-studio", "192.0.2.13:4442")];
        // Gone long ago (or before this run: no sighting at all).
        let long = sightings(&[(T - 3000, &["nb-bridge"]), (T, &["nb-studio"])]);
        assert!(follows(&known, &listed, &long, &[], T).is_empty());
        assert!(follows(&known, &listed, &sightings(&[(T, &["nb-studio"])]), &[], T).is_empty());
    }

    #[test]
    fn an_app_that_takes_a_freed_slot_is_another_device() {
        // dsend on :4440 closed; dlisten, listed on :4441 all along, takes
        // :4440 at its restart (same PC: same clock id, same port now).
        let known = vec![
            (dev("pc-dsend", "192.0.2.13:4440"), T - 30),
            (dev("pc-dlisten", "192.0.2.13:4441"), T - 30),
        ];
        let listed = [dev("pc-dlisten", "192.0.2.13:4440")];
        let seen = sightings(&[
            (T - 600, &["pc-dsend", "pc-dlisten"]),
            (T - 30, &["pc-dsend", "pc-dlisten"]),
            (T, &["pc-dlisten"]),
        ]);
        assert!(follows(&known, &listed, &seen, &[], T).is_empty());
        // Not seen in this run, but its last record is another port's.
        let fresh = sightings(&[(T - 30, &["pc-dsend"]), (T, &["pc-dlisten"])]);
        assert!(follows(&known, &listed, &fresh, &[], T).is_empty());
        // A name with a place of its own is not the gone one's either.
        let new_app = [dev("pc-intercom", "192.0.2.13:4440")];
        let seen = sightings(&[(T - 30, &["pc-dsend"]), (T, &["pc-intercom"])]);
        let known = vec![(dev("pc-dsend", "192.0.2.13:4440"), T - 30)];
        assert!(follows(&known, &new_app, &seen, &["PC-intercom".to_owned()], T).is_empty());
        assert_eq!(follows(&known, &new_app, &seen, &[], T).len(), 1);
    }

    #[test]
    fn a_rename_back_is_followed_back() {
        // nb-bridge renamed to nb-studio and followed (its place moved);
        // now back: nb-bridge's last record is this box's on this port.
        let known = vec![
            (dev("nb-bridge", "192.0.2.13:4442"), T - 600),
            (dev("nb-studio", "192.0.2.13:4442"), T - 30),
        ];
        let listed = [dev("nb-bridge", "192.0.2.13:4442")];
        let seen = sightings(&[
            (T - 600, &["nb-bridge"]),
            (T - 570, &["nb-studio"]),
            (T - 30, &["nb-studio"]),
            (T, &["nb-bridge"]),
        ]);
        assert_eq!(
            follows(&known, &listed, &seen, &[], T),
            [("nb-studio".to_owned(), "nb-bridge".to_owned())]
        );
    }

    #[test]
    fn a_rename_is_followed_once_while_it_holds_and_again_after_a_rename_back() {
        let pair = |a: &str, b: &str| vec![(a.to_owned(), b.to_owned())];
        let mut f = Followed::default();
        assert_eq!(f.due(pair("a", "b")), pair("a", "b"));
        // Not done (the store failed): due again on the next pass.
        assert_eq!(f.due(pair("a", "b")), pair("a", "b"));
        f.done("a", "b");
        assert!(f.due(pair("a", "b")).is_empty());
        // Renamed back: b to a is due, and a to b again once it comes again.
        assert_eq!(f.due(pair("b", "a")), pair("b", "a"));
        f.done("b", "a");
        assert_eq!(f.due(pair("a", "b")), pair("a", "b"));
        assert!(f.due(Vec::new()).is_empty());
    }

    #[test]
    fn a_pass_moves_the_place_logs_it_and_follows_once() {
        let st = Store::memory().unwrap();
        let log = tempfile::NamedTempFile::new().unwrap();
        let changes = Changes::new(log.path().to_path_buf());
        st.set_place("nb-bridge", "STAGE", None).unwrap();
        let mut f = Follower::default();
        let old = [dev("nb-bridge", "192.0.2.13:4442")];
        st.remember(T - 30, &old).unwrap();
        f.pass(&st, &changes, &old, T - 30, false);
        let new = [dev("nb-studio", "192.0.2.13:4442")];
        // While a carried rename runs: nothing moves.
        f.pass(&st, &changes, &new, T, true);
        assert_eq!(st.places().unwrap().places[0].device, "nb-bridge");
        f.pass(&st, &changes, &new, T, false);
        assert_eq!(st.places().unwrap().places[0].device, "nb-studio");
        let entries = changes.list().unwrap();
        let e = entries
            .iter()
            .find(|e| e.kind == "rename" && e.what == "follow")
            .expect("the follow is logged");
        assert_eq!(
            (
                e.name_before.as_deref(),
                e.rx_device.as_str(),
                e.user.as_str()
            ),
            (Some("nb-bridge"), "nb-studio", crate::dante::DEVICE_STATUS)
        );
        // The next pass moves nothing more and logs nothing more.
        f.pass(&st, &changes, &new, T + 30, false);
        assert_eq!(changes.list().unwrap().len(), entries.len());
    }
}
