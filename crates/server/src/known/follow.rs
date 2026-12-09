//! A device seen under a new name keeps its Map place and its history at
//! once (#217, decided 9.12.2026: dcontroller's own records, no routing;
//! the scenes move only with the confirmed re-route, `reroute::scenes_after`).
//!
//! The move is made without a confirmation, so it is made only for a rename
//! seen as it happened ([`follows`]): the old name was listed in the last
//! two passes of this run and is gone, the new name came up (or back) no
//! earlier than one pass before it went, on the same box and ARC port
//! ([`renamed_to`]), and the new name has no records of its own: no place,
//! and no record from before it came up, unless it is this box's on this
//! port and the reverse of a rename this run followed (a rename back;
//! after a restart it is the alarm's); a row with no clock id or MAC yet (the name listed before its
//! first read) is no evidence either way. It then waits, past that pass
//! if it must, until the new name reads as the same app ([`same_app`]:
//! maker and model from the same source, the channels' labels) and no
//! carried rename runs; a new name that gets a place meanwhile keeps it.
//! Another app that takes a slot another one freed (dsend closed, dlisten
//! started on its port), or a device that ran there before, is never
//! followed: it stays the rename alarm's, whose re-route someone confirms.
//! What cannot be told apart is a fresh instance of the same app with the
//! same channel labels taking the slot within a pass (an instance id from
//! dstack would tell: a follow-up for dstack). Each move is a
//! `rename`/`follow` entry in Changes.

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
/// seconds), by its name in lower case; and the record the store held of
/// it when it came up (before this run wrote one: evidence of a device of
/// its own, which the store's next write overwrites).
#[derive(Debug, Default)]
pub struct Sightings(HashMap<String, Seen>);

#[derive(Debug, Clone)]
struct Seen {
    since: i64,
    last: i64,
    prior: Option<api::Device>,
}

impl Sightings {
    /// The names `listed` at `now`, with no records known (the tests').
    #[cfg(test)]
    pub fn see(&mut self, listed: &[api::Device], now: i64) {
        self.see_with(listed, now, &[]);
    }

    /// The names `listed` at `now`, with `known`, the store's records
    /// before this pass writes the listing (a name coming up keeps its
    /// own); a name not listed for an hour is forgotten (a rename that old
    /// is no longer seen as it happened).
    pub fn see_with(&mut self, listed: &[api::Device], now: i64, known: &[(api::Device, i64)]) {
        let gap = every_s() * 3 / 2;
        let prior = |name: &str| {
            known
                .iter()
                .find(|(k, _)| k.name.eq_ignore_ascii_case(name))
                .map(|(k, _)| k.clone())
        };
        for d in listed {
            let fresh = Seen {
                since: now,
                last: now,
                prior: prior(&d.name),
            };
            self.0
                .entry(d.name.to_ascii_lowercase())
                .and_modify(|s| {
                    if now - s.last > gap {
                        *s = fresh.clone();
                    }
                    s.last = now;
                })
                .or_insert(fresh);
        }
        self.0.retain(|_, s| now - s.last < 3600);
    }

    fn of(&self, name: &str) -> Option<(i64, i64)> {
        self.0
            .get(&name.to_ascii_lowercase())
            .map(|s| (s.since, s.last))
    }

    /// The store's record of `name` when it came up, if it had one.
    fn prior(&self, name: &str) -> Option<&api::Device> {
        self.0.get(&name.to_ascii_lowercase())?.prior.as_ref()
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
            // Gone just now, and the new name came up as it went (half a
            // pass of slack: a pass takes its work on top of its wait).
            let slack = every_s() / 2;
            let in_place = gone >= now - 2 * every_s() - slack && came >= gone - every_s() - slack;
            // The new name's own records: another box's or another port's,
            // now or when it came up. Only a same-box, same-port record from
            // when it came up can be "a rename back", and only as the
            // reverse of one followed (`Follower::pass`).
            // A row with no identity (listed before its first read) is no
            // evidence of another box.
            let identified = |k: &api::Device| {
                k.clock.as_ref().is_some_and(|c| !c.id.is_empty())
                    || k.network.as_ref().is_some_and(|n| !n.is_empty())
            };
            let other = |k: &api::Device| {
                identified(k) && (port(&k.address) != port(&d.address) || !same_box(k, d))
            };
            let own = record(&new.name).is_some_and(|(k, _)| other(k))
                || seen.prior(&new.name).is_some_and(other);
            let has_place = placed.iter().any(|p| p.eq_ignore_ascii_case(&new.name));
            (in_place && !own && !has_place).then(|| (d.name.clone(), new.name.clone()))
        })
        .collect();
    out.sort();
    out
}

/// Whether the record `new` is the same app as the gone `old`: its maker
/// and model (from the same source: product info, else the mDNS record)
/// and its TX and RX channels' labels as `old`'s last record had them (a
/// rename keeps them; another dstack app that took the freed slot
/// differs); `None` while either is not read, or the two models come from
/// different sources.
pub fn same_app(old: &api::Device, new: &api::Device) -> Option<bool> {
    // The channels' labels, which are the app's own (a device rename
    // keeps them; another instance of the app may not).
    let labels = |d: &api::Device| {
        d.channels.as_ref().map(|c| {
            let low = |l: &str| l.to_ascii_lowercase();
            (
                c.tx.iter().map(|t| low(&t.label)).collect::<Vec<_>>(),
                c.rx.iter().map(|r| low(&r.label)).collect::<Vec<_>>(),
            )
        })
    };
    // Maker and model, each with where it came from: product info, else
    // the mDNS record (the view takes each field so). Two sources say
    // different things of one device: compared only field by field alike.
    let maker = |d: &api::Device| {
        let i = d.info.as_ref();
        Some((
            i.and_then(|i| i.manufacturer.as_ref()).is_some(),
            d.manufacturer.clone()?,
            i.and_then(|i| i.model.as_ref()).is_some(),
            d.model.clone()?,
        ))
    };
    let (a, b) = (labels(old)?, labels(new)?);
    let ((src_ma, ma, src_mo_a, mo_a), (src_mb, mb, src_mo_b, mo_b)) = (maker(old)?, maker(new)?);
    if src_ma != src_mb || src_mo_a != src_mo_b {
        return None;
    }
    Some(a == b && ma.eq_ignore_ascii_case(&mb) && mo_a.eq_ignore_ascii_case(&mo_b))
}

/// The followed renames kept for "a rename back".
const DONE_KEPT: usize = 256;

/// The most passes a rename waits for the new name's maker, model and
/// channels to be read (10 minutes) before it is left to the alarm.
const UNREAD_PASSES: u32 = 20;

/// The renames already followed while they hold: each is followed once,
/// again only after it stopped (renamed back) and came again.
#[derive(Debug, Default)]
pub struct Followed(Vec<(String, String)>);

impl Followed {
    /// The renames that hold this pass (`now`: those [`follows`] found,
    /// those waiting and those followed) not followed yet; a followed one
    /// that no longer holds is forgotten.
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

/// The known-devices thread's follow state across its passes: the renames
/// seen as they happened and still to follow (with the passes they waited
/// for the new name to be read), and those that are another app's.
#[derive(Debug, Default)]
pub struct Follower {
    seen: Sightings,
    followed: Followed,
    pending: Vec<((String, String), u32)>,
    others: Vec<(String, String)>,
    /// Every rename this run followed and when (unix seconds), the newest
    /// [`DONE_KEPT`]: only the reverse of one is "a rename back".
    done: Vec<((String, String), i64)>,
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
        let (known, places) = match (store.known(), store.places()) {
            (Ok(k), Ok(p)) => (k, p),
            (Err(e), _) | (_, Err(e)) => {
                warn!(error = %e, "known devices: not read, no rename followed");
                return;
            }
        };
        // The store's records before this pass writes the listing down.
        self.seen.see_with(listed, now, &known);
        let placed: Vec<String> = places.places.into_iter().map(|p| p.device).collect();
        let record = |name: &str| {
            known
                .iter()
                .map(|(k, _)| k)
                .find(|k| k.name.eq_ignore_ascii_case(name))
        };
        let listed_as = |name: &str| listed.iter().find(|l| l.name.eq_ignore_ascii_case(name));
        // Still `old` gone and seen under `new` (the same box and port).
        let holds = |(old, new): &(String, String)| {
            listed_as(old).is_none()
                && record(old)
                    .and_then(|r| renamed_to(r, listed.iter()))
                    .is_some_and(|l| l.name.eq_ignore_ascii_case(new))
        };
        // The renames followed this run, the newest few hundred: a rename
        // back finds its own however late (after a restart it is the
        // alarm's).
        if self.done.len() > DONE_KEPT {
            let drop = self.done.len() - DONE_KEPT;
            self.done.drain(..drop);
        }
        let done = &self.done;
        // The new name's own records: a place, or a last record that is not
        // the reverse of a rename this run followed (another device that
        // ran on the slot, perhaps another instance of the same app).
        // A record of the new name the store held when it came up (kept
        // with its sighting: the store's own row is rewritten every pass).
        let seen = &self.seen;
        let earlier = |name: &str| seen.prior(name).is_some();
        let own = |(old, new): &(String, String)| {
            placed.iter().any(|p| p.eq_ignore_ascii_case(new))
                || (earlier(new)
                    && !done.iter().any(|((a, b), _)| {
                        a.eq_ignore_ascii_case(new) && b.eq_ignore_ascii_case(old)
                    }))
        };
        let mut holding: Vec<(String, String)> = follows(&known, listed, &self.seen, &placed, now)
            .into_iter()
            .chain(self.pending.iter().map(|(p, _)| p.clone()))
            .chain(self.followed.0.iter().cloned())
            .filter(|p| holds(p))
            .collect();
        holding.sort();
        holding.dedup();
        self.others.retain(|p| holds(p));
        let waited: HashMap<(String, String), u32> = self.pending.drain(..).collect();
        // A rename waiting, whose new name got records of its own meanwhile
        // (a place the operator gave it): its own device, never moved over.
        let mut owned = Vec::new();
        for p in holding.iter().filter(|p| own(p)) {
            if waited.contains_key(p) {
                info!(old = %p.0, new = %p.1, "known devices: the new name has records of its own now, its place and history are kept");
            }
            owned.push(p.clone());
        }
        holding.retain(|p| !owned.contains(p) || self.followed.0.contains(p));
        // Not followed yet (the followed ones that no longer hold are
        // forgotten: a rename back and forth follows again).
        self.pending = self
            .followed
            .due(holding)
            .into_iter()
            .filter(|p| !self.others.contains(p))
            .map(|p| {
                let n = waited.get(&p).copied().unwrap_or(0);
                (p, n)
            })
            .collect();
        if carrying {
            if !self.pending.is_empty() {
                info!(renames = ?self.pending, "known devices: a carried rename runs, renames followed on a later pass");
            }
            return;
        }
        let mut still = Vec::new();
        for ((old, new), waits) in std::mem::take(&mut self.pending) {
            let same = match (record(&old), listed_as(&new)) {
                (Some(r), Some(l)) => same_app(r, l),
                _ => None,
            };
            match same {
                Some(false) => {
                    info!(%old, %new, "known devices: another device took the slot of the gone one, its place and history are not moved");
                    self.others.push((old, new));
                }
                None if waits + 1 >= UNREAD_PASSES => {
                    info!(%old, %new, passes = UNREAD_PASSES, "known devices: the new name could not be told as the same app, the rename is left to the alarm");
                    self.others.push((old, new));
                }
                None => still.push(((old, new), waits + 1)),
                Some(true) => match store.follow_name(&old, &new) {
                    Ok(m) => {
                        self.followed.done(&old, &new);
                        self.done.push(((old.clone(), new.clone()), now));
                        if m != Moved::default() {
                            info!(%old, %new, moved = %m.text(), "known devices: a rename seen, the place and the history follow the new name");
                            log(changes, &old, &new, now, &m);
                        }
                    }
                    Err(e) => {
                        warn!(%old, %new, error = %e, "known devices: the place and the history did not follow the rename (tried again on the next pass)");
                        still.push(((old, new), waits));
                    }
                },
            }
        }
        self.pending = still;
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
        app(name, address, "dsend")
    }

    /// A device of the app `model`, 2 TX and 2 RX channels read.
    fn app(name: &str, address: &str, model: &str) -> api::Device {
        let ch = |n: u16| api::RxChannel {
            channel: n,
            label: format!("{n}"),
            ..api::RxChannel::default()
        };
        api::Device {
            name: name.into(),
            address: address.into(),
            manufacturer: Some("dstack".into()),
            model: Some(model.into()),
            clock: Some(api::Clock {
                id: MAC.into(),
                ..api::Clock::default()
            }),
            channels: Some(api::Channels {
                tx: (1..=2)
                    .map(|n| api::TxChannel {
                        channel: n,
                        label: format!("{n}"),
                    })
                    .collect(),
                rx: vec![ch(1), ch(2)],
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
        // A name with a place of its own is not the gone one's either (a
        // candidate with none still has to be the same app, `same_app`).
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
        step(&st, &changes, &mut f, &old, T - 30, false);
        let new = [dev("nb-studio", "192.0.2.13:4442")];
        // While a carried rename runs: nothing moves.
        step(&st, &changes, &mut f, &new, T, true);
        assert_eq!(st.places().unwrap().places[0].device, "nb-bridge");
        step(&st, &changes, &mut f, &new, T, false);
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
        step(&st, &changes, &mut f, &new, T + 30, false);
        assert_eq!(changes.list().unwrap().len(), entries.len());
    }

    #[test]
    fn the_same_app_keeps_its_maker_model_and_channels() {
        let a = app("pc-dsend", "192.0.2.13:4440", "dsend");
        assert_eq!(
            same_app(&a, &app("pc-studio", "192.0.2.13:4440", "dsend")),
            Some(true)
        );
        // Another app in the slot: its model.
        assert_eq!(
            same_app(&a, &app("pc-dlisten", "192.0.2.13:4440", "dlisten")),
            Some(false)
        );
        // The same model with other channels: another device.
        let mut more = app("pc-studio", "192.0.2.13:4440", "dsend");
        more.channels.as_mut().unwrap().rx.pop();
        assert_eq!(same_app(&a, &more), Some(false));
        // Not read yet: cannot tell.
        let mut unread = app("pc-studio", "192.0.2.13:4440", "dsend");
        unread.channels = None;
        assert_eq!(same_app(&a, &unread), None);
        unread.model = None;
        assert_eq!(same_app(&unread, &a), None);
    }

    /// A store, a log and the gone device `old` listed (and remembered)
    /// twice, at T - 60 and T - 30, its place STAGE.
    fn listed_once(old: &api::Device) -> (Store, Changes, tempfile::NamedTempFile, Follower) {
        let st = Store::memory().unwrap();
        let log = tempfile::NamedTempFile::new().unwrap();
        let changes = Changes::new(log.path().to_path_buf());
        st.set_place(&old.name, "STAGE", None).unwrap();
        let mut f = Follower::default();
        for t in [T - 60, T - 30] {
            step(&st, &changes, &mut f, std::slice::from_ref(old), t, false);
        }
        (st, changes, log, f)
    }

    /// One pass as the known-devices thread runs it: the follow, then the
    /// listing written down (`known.rs`).
    fn step(
        st: &Store,
        changes: &Changes,
        f: &mut Follower,
        listed: &[api::Device],
        t: i64,
        carrying: bool,
    ) {
        f.pass(st, changes, listed, t, carrying);
        st.remember(t, listed).unwrap();
    }

    fn place_of(st: &Store) -> String {
        st.places().unwrap().places[0].device.clone()
    }

    #[test]
    fn another_app_that_takes_the_freed_port_is_never_followed() {
        // dsend gone from :4440, dlisten up on :4440 (its last record was
        // that port too: the two swap the slot), or a fresh app there.
        for (new, model) in [("pc-dlisten", "dlisten"), ("pc-fresh", "intercom")] {
            let old = app("pc-dsend", "192.0.2.13:4440", "dsend");
            let (st, changes, _log, mut f) = listed_once(&old);
            if new == "pc-dlisten" {
                st.remember(T - 3000, &[app(new, "192.0.2.13:4440", model)])
                    .unwrap();
            }
            for t in [T, T + 31, T + 62] {
                step(
                    &st,
                    &changes,
                    &mut f,
                    &[app(new, "192.0.2.13:4440", model)],
                    t,
                    false,
                );
            }
            assert_eq!(place_of(&st), "pc-dsend", "{new}");
            assert!(
                changes.list().unwrap().iter().all(|e| e.what != "follow"),
                "{new}"
            );
        }
    }

    #[test]
    fn a_rename_waits_for_the_new_names_channels_then_follows() {
        let old = app("nb-bridge", "192.0.2.13:4442", "dstack-far");
        let (st, changes, _log, mut f) = listed_once(&old);
        let mut new = app("nb-studio", "192.0.2.13:4442", "dstack-far");
        new.channels = None;
        step(&st, &changes, &mut f, std::slice::from_ref(&new), T, false);
        assert_eq!(place_of(&st), "nb-bridge");
        // Read a pass later (past the first sighting's window): followed.
        let new = app("nb-studio", "192.0.2.13:4442", "dstack-far");
        step(&st, &changes, &mut f, &[new], T + 31, false);
        assert_eq!(place_of(&st), "nb-studio");
    }

    #[test]
    fn a_rename_left_while_a_carried_rename_runs_is_followed_after_it() {
        let old = app("nb-bridge", "192.0.2.13:4442", "dstack-far");
        let (st, changes, _log, mut f) = listed_once(&old);
        let new = [app("nb-studio", "192.0.2.13:4442", "dstack-far")];
        // A carry runs two passes; the rename stays due, and passes take a
        // second more than 30 s.
        step(&st, &changes, &mut f, &new, T, true);
        step(&st, &changes, &mut f, &new, T + 31, true);
        assert_eq!(place_of(&st), "nb-bridge");
        step(&st, &changes, &mut f, &new, T + 62, false);
        assert_eq!(place_of(&st), "nb-studio");
    }

    #[test]
    fn two_instances_of_one_app_that_swap_a_slot_are_never_merged() {
        // pc-vox and pc-gtr (both dsend) have each run on slot :4440; pc-vox
        // closes and pc-gtr takes the slot right after: no rename this run
        // led from pc-gtr to pc-vox, so it is not "a rename back".
        let old = app("pc-vox", "192.0.2.13:4440", "dsend");
        let (st, changes, _log, mut f) = listed_once(&old);
        st.remember(T - 3000, &[app("pc-gtr", "192.0.2.13:4440", "dsend")])
            .unwrap();
        for t in [T, T + 31, T + 62] {
            step(
                &st,
                &changes,
                &mut f,
                &[app("pc-gtr", "192.0.2.13:4440", "dsend")],
                t,
                false,
            );
        }
        assert_eq!(place_of(&st), "pc-vox");
        assert!(changes.list().unwrap().iter().all(|e| e.what != "follow"));
    }

    #[test]
    fn a_place_given_to_the_new_name_while_it_waits_is_kept() {
        let old = app("nb-bridge", "192.0.2.13:4442", "dstack-far");
        let (st, changes, _log, mut f) = listed_once(&old);
        let mut unread = app("nb-studio", "192.0.2.13:4442", "dstack-far");
        unread.channels = None;
        step(
            &st,
            &changes,
            &mut f,
            std::slice::from_ref(&unread),
            T,
            false,
        );
        // The operator places the new name meanwhile: it is its own now.
        st.set_place("nb-studio", "FOH", None).unwrap();
        step(
            &st,
            &changes,
            &mut f,
            &[app("nb-studio", "192.0.2.13:4442", "dstack-far")],
            T + 31,
            false,
        );
        let places = st.places().unwrap();
        let of = |d: &str| {
            places
                .places
                .iter()
                .find(|p| p.device == d)
                .map(|p| p.place.clone())
        };
        assert_eq!(of("nb-studio").as_deref(), Some("FOH"));
        assert_eq!(of("nb-bridge").as_deref(), Some("STAGE"));
    }

    #[test]
    fn the_same_app_is_told_by_like_sources_only() {
        // The old record's model from product info, the new name's from its
        // mDNS record only (its product info not read): cannot tell.
        let mut old = app("desk", "192.0.2.20:4440", "DSP-1");
        old.info = Some(api::Info {
            manufacturer: Some("dstack".into()),
            model: Some("DSP-1".into()),
            ..api::Info::default()
        });
        let txt_only = app("desk-2", "192.0.2.20:4440", "board-x");
        assert_eq!(same_app(&old, &txt_only), None);
        // Both from product info: compared.
        let mut both = txt_only.clone();
        both.info = old.info.clone();
        both.model = Some("DSP-1".into());
        assert_eq!(same_app(&old, &both), Some(true));
        // Labels are the app's own: another instance's differ.
        let mut relabelled = both.clone();
        relabelled.channels.as_mut().unwrap().tx[0].label = "Mix L".into();
        assert_eq!(same_app(&old, &relabelled), Some(false));
    }

    #[test]
    fn a_new_name_never_read_is_left_to_the_alarm_once() {
        let old = app("nb-bridge", "192.0.2.13:4442", "dstack-far");
        let (st, changes, _log, mut f) = listed_once(&old);
        let mut unread = app("nb-studio", "192.0.2.13:4442", "dstack-far");
        unread.channels = None;
        for k in 0..25 {
            step(
                &st,
                &changes,
                &mut f,
                std::slice::from_ref(&unread),
                T + 31 * k,
                false,
            );
        }
        // Read only after the last wait: no longer followed.
        step(
            &st,
            &changes,
            &mut f,
            &[app("nb-studio", "192.0.2.13:4442", "dstack-far")],
            T + 31 * 25,
            false,
        );
        assert_eq!(place_of(&st), "nb-bridge");
    }

    #[test]
    fn a_rename_read_late_is_still_followed_and_the_window_has_its_slack() {
        let old = app("nb-bridge", "192.0.2.13:4442", "dstack-far");
        let (st, changes, _log, mut f) = listed_once(&old);
        let mut unread = app("nb-studio", "192.0.2.13:4442", "dstack-far");
        unread.channels = None;
        // Seen at the window's edge (gone 75 s ago), read 2 passes later.
        step(
            &st,
            &changes,
            &mut f,
            std::slice::from_ref(&unread),
            T + 45,
            false,
        );
        step(
            &st,
            &changes,
            &mut f,
            std::slice::from_ref(&unread),
            T + 76,
            false,
        );
        assert_eq!(place_of(&st), "nb-bridge");
        step(
            &st,
            &changes,
            &mut f,
            &[app("nb-studio", "192.0.2.13:4442", "dstack-far")],
            T + 107,
            false,
        );
        assert_eq!(place_of(&st), "nb-studio");
    }

    #[test]
    fn a_waiting_rename_follows_though_the_new_names_record_was_written_meanwhile() {
        // As the thread runs: each pass, then the listing written down.
        let old = app("nb-bridge", "192.0.2.13:4442", "dstack-far");
        let (st, changes, _log, mut f) = listed_once(&old);
        let mut unread = app("nb-studio", "192.0.2.13:4442", "dstack-far");
        unread.channels = None;
        step(
            &st,
            &changes,
            &mut f,
            std::slice::from_ref(&unread),
            T,
            false,
        );
        st.remember(T, std::slice::from_ref(&unread)).unwrap();
        let read = app("nb-studio", "192.0.2.13:4442", "dstack-far");
        step(
            &st,
            &changes,
            &mut f,
            std::slice::from_ref(&read),
            T + 31,
            false,
        );
        st.remember(T + 31, &[read]).unwrap();
        assert_eq!(place_of(&st), "nb-studio");
    }

    #[test]
    fn an_instance_that_came_back_on_the_freed_port_is_never_merged() {
        // pc-vox on :4440 and pc-gtr (the same app) on :4441 side by side;
        // pc-vox closes, pc-gtr restarts (a gap) and takes :4440. Its record
        // from before it came up (on :4441) is its own, also once this
        // run's write has moved it to :4440.
        let st = Store::memory().unwrap();
        let log = tempfile::NamedTempFile::new().unwrap();
        let changes = Changes::new(log.path().to_path_buf());
        st.set_place("pc-vox", "STAGE", None).unwrap();
        let mut f = Follower::default();
        let both = [
            app("pc-vox", "192.0.2.13:4440", "dsend"),
            app("pc-gtr", "192.0.2.13:4441", "dsend"),
        ];
        // Side by side, then pc-vox alone (pc-gtr restarting: a gap), then
        // pc-gtr up on :4440 while pc-vox's going is still in the window.
        for t in [T - 90, T - 60] {
            step(&st, &changes, &mut f, &both, t, false);
        }
        step(&st, &changes, &mut f, &both[..1], T - 30, false);
        for t in [T, T + 31, T + 62] {
            step(
                &st,
                &changes,
                &mut f,
                &[app("pc-gtr", "192.0.2.13:4440", "dsend")],
                t,
                false,
            );
        }
        assert_eq!(place_of(&st), "pc-vox");
        assert!(changes.list().unwrap().iter().all(|e| e.what != "follow"));
    }

    #[test]
    fn a_product_info_that_answered_in_part_is_told_by_the_mdns_record() {
        // Only the encoding came of the product info (UDP 8700 silent):
        // the view's maker and model are the mDNS record's, on both sides.
        let mut old = app("desk", "192.0.2.20:4440", "board-x");
        old.info = Some(api::Info {
            encoding_bits: Some(24),
            ..api::Info::default()
        });
        let new = app("desk-2", "192.0.2.20:4440", "board-x");
        assert_eq!(same_app(&old, &new), Some(true));
    }

    #[test]
    fn a_new_name_listed_before_its_first_read_is_still_followed() {
        // Discovery lists the new name before its first read: no clock id,
        // no MAC, no channels (and that bare row is written down); read a
        // pass later.
        let old = app("nb-bridge", "192.0.2.13:4442", "dstack-far");
        let (st, changes, _log, mut f) = listed_once(&old);
        let bare = api::Device {
            name: "nb-studio".into(),
            address: "192.0.2.13:4442".into(),
            ..api::Device::default()
        };
        step(&st, &changes, &mut f, std::slice::from_ref(&bare), T, false);
        for t in [T + 31, T + 62] {
            step(
                &st,
                &changes,
                &mut f,
                &[app("nb-studio", "192.0.2.13:4442", "dstack-far")],
                t,
                false,
            );
        }
        assert_eq!(place_of(&st), "nb-studio");
    }

    #[test]
    fn makers_and_models_are_compared_field_by_field_from_like_sources() {
        // The old record's maker from product info, its model from mDNS (a
        // product info that answered in part); the new one's both from
        // mDNS: the makers come from different sources, cannot tell.
        let mut old = app("desk", "192.0.2.20:4440", "board-x");
        old.manufacturer = Some("Acme".into());
        old.info = Some(api::Info {
            manufacturer: Some("Acme".into()),
            ..api::Info::default()
        });
        let mut new = app("desk-2", "192.0.2.20:4440", "board-x");
        new.manufacturer = Some("Audinate".into());
        assert_eq!(same_app(&old, &new), None);
    }

    #[test]
    fn a_rename_back_after_an_hour_is_followed_back() {
        let old = app("nb-bridge", "192.0.2.13:4442", "dstack-far");
        let (st, changes, _log, mut f) = listed_once(&old);
        let studio = [app("nb-studio", "192.0.2.13:4442", "dstack-far")];
        step(&st, &changes, &mut f, &studio, T, false);
        assert_eq!(place_of(&st), "nb-studio");
        // Listed as nb-studio for over an hour, then renamed back.
        let mut t = T;
        while t < T + 4000 {
            t += 31;
            step(&st, &changes, &mut f, &studio, t, false);
        }
        for k in 1..=3 {
            step(
                &st,
                &changes,
                &mut f,
                std::slice::from_ref(&old),
                t + 31 * k,
                false,
            );
        }
        assert_eq!(place_of(&st), "nb-bridge");
    }

    #[test]
    fn a_rename_back_onto_a_name_another_box_used_meanwhile_is_never_merged() {
        // Box X (nb-bridge) renamed to nb-studio and followed; box Y (another
        // clock id) then runs as nb-bridge a while and goes; X renamed back.
        let x = app("nb-bridge", "192.0.2.13:4442", "dstack-far");
        let (st, changes, _log, mut f) = listed_once(&x);
        let studio = [app("nb-studio", "192.0.2.13:4442", "dstack-far")];
        step(&st, &changes, &mut f, &studio, T, false);
        assert_eq!(place_of(&st), "nb-studio");
        let mut y = app("nb-bridge", "192.0.2.13:4442", "dstack-far");
        y.clock = Some(api::Clock {
            id: "02:00:00:00:00:99".into(),
            ..api::Clock::default()
        });
        for t in [T + 31, T + 62] {
            step(
                &st,
                &changes,
                &mut f,
                &[studio[0].clone(), y.clone()],
                t,
                false,
            );
        }
        step(&st, &changes, &mut f, &studio, T + 93, false);
        step(&st, &changes, &mut f, &studio, T + 124, false);
        // X back as nb-bridge: nb-bridge's records are Y's now.
        for k in 1..=3 {
            step(
                &st,
                &changes,
                &mut f,
                std::slice::from_ref(&x),
                T + 124 + 31 * k,
                false,
            );
        }
        assert_eq!(place_of(&st), "nb-studio");
        let follows = changes
            .list()
            .unwrap()
            .iter()
            .filter(|e| e.what == "follow")
            .count();
        assert_eq!(follows, 1);
    }
}
