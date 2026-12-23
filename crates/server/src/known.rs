//! The devices this server has listed (#122): each one's last record, kept
//! after it leaves the network, so the Map keeps the box of a device that
//! was switched off, with its place and its last subscriptions.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use dcontroller_api as api;
use tracing::{info, warn};

use crate::dante;
use crate::history::{Store, unix_now};
use beside::Beside;

pub mod beside;
pub mod follow;

/// How often the listed devices are written down.
pub const EVERY: Duration = Duration::from_secs(30);

/// Writes down every listed device every [`EVERY`], until `stop`.
pub fn start(
    dante: dante::Shared,
    store: Arc<Store>,
    carry: Arc<crate::carry::Carry>,
    changes: Arc<crate::change::Changes>,
    stop: Arc<AtomicBool>,
) {
    std::thread::Builder::new()
        .name("known-devices".into())
        .spawn(move || {
            info!(
                every_s = EVERY.as_secs(),
                "known devices: remembering what is listed"
            );
            let mut follower = follow::Follower::default();
            while !stop.load(Ordering::Relaxed) {
                let listed = dante::snapshot(&dante).devices;
                // Before the new name's record is written: the old one
                // still names the box (#217).
                follower.pass(&store, &changes, &listed, unix_now(), carry.busy());
                if let Err(e) = store.remember(unix_now(), &listed) {
                    warn!(error = %e, devices = listed.len(), "known devices: not written");
                }
                let mut slept = Duration::ZERO;
                while slept < EVERY && !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(500));
                    slept += Duration::from_millis(500);
                }
            }
        })
        .expect("spawn the known-devices thread");
}

/// The clock id of a device, when it has one.
fn clock_id(d: &api::Device) -> Option<&str> {
    d.clock
        .as_ref()
        .map(|c| c.id.as_str())
        .filter(|id| !id.is_empty())
}

/// The MAC of a device's primary interface, when read.
fn mac(d: &api::Device) -> Option<&str> {
    d.network
        .as_ref()?
        .first()
        .map(|n| n.mac.as_str())
        .filter(|m| !m.is_empty())
}

/// Whether `a` and `b` are one box: their clock ids when both are read
/// (a Dante clock id is the device's MAC), else (#217: a device whose
/// clock does not answer, as dstack's own in a test) their primary MACs
/// at one ARC address: several addresses of one interface share its MAC.
pub(crate) fn same_box(a: &api::Device, b: &api::Device) -> bool {
    match (clock_id(a), clock_id(b)) {
        (Some(x), Some(y)) => x == y,
        _ => {
            a.address == b.address
                && matches!((mac(a), mac(b)), (Some(x), Some(y)) if x.eq_ignore_ascii_case(y))
        }
    }
}

/// The port of an ARC address `ip:port`.
pub(crate) fn port(address: &str) -> Option<&str> {
    address
        .rsplit_once(':')
        .map(|(_, p)| p)
        .filter(|p| !p.is_empty())
}

/// `listed` is `gone` under another name: the same box ([`same_box`]: its
/// clock id, else its MAC) on the same ARC port (one per process on a
/// host). A rename keeps both, even with a new address (6.12: strih-obs on
/// .103 became strih-pp-obs on .202); another device on the same host has
/// another port, and another box that took the address another clock id.
pub(crate) fn renamed_to<'a>(
    gone: &api::Device,
    mut listed: impl Iterator<Item = &'a api::Device>,
) -> Option<&'a api::Device> {
    listed.find(|l| renamed_as(gone, l))
}

/// `l` is `gone`'s box under another name: [`renamed_to`]'s test of one
/// device (#251 counts them: two such devices are no rename).
pub(crate) fn renamed_as(gone: &api::Device, l: &api::Device) -> bool {
    port(&gone.address).is_some_and(|at| {
        !l.name.eq_ignore_ascii_case(&gone.name)
            && port(&l.address) == Some(at)
            && same_box(gone, l)
    })
}

/// Each remembered device that `listed` holds under a new name (#217:
/// [`renamed_to`], the identity the absent list already keys on) while
/// listed receivers still subscribe to its old name: who lost their
/// source. A rename with no receiver left on the old name is none.
/// Two apps that were listed side by side are none either (#337).
pub fn renames(
    known: &[(api::Device, i64)],
    beside: &Beside,
    listed: &[api::Device],
) -> Vec<api::Renamed> {
    let mut out: Vec<api::Renamed> = known
        .iter()
        .filter(|(d, _)| !listed.iter().any(|l| l.name.eq_ignore_ascii_case(&d.name)))
        .filter_map(|(d, _)| {
            let new = renamed_to(d, others(beside, d, listed.iter()))?;
            let receivers = crate::reroute::subscribed_to(listed, &d.name);
            (!receivers.is_empty()).then(|| api::Renamed {
                old: d.name.clone(),
                new: new.name.clone(),
                receivers,
            })
        })
        .collect();
    out.sort_by(|a, b| a.old.cmp(&b.old));
    out
}

/// `devices` without those known to be another app than `d` (#337).
fn others<'a>(
    beside: &Beside,
    d: &api::Device,
    devices: impl Iterator<Item = &'a api::Device>,
) -> impl Iterator<Item = &'a api::Device> {
    devices.filter(|l| !beside.two_apps(&d.name, &l.name))
}

/// The remembered devices and which of them are two apps.
fn read(store: &Store) -> Result<(Vec<(api::Device, i64)>, Beside), String> {
    Ok((store.known()?, store.beside()?))
}

/// [`renames`] of the remembered devices in `store`.
pub fn renamed(store: &Store, listed: &[api::Device]) -> Vec<api::Renamed> {
    match read(store) {
        Ok((k, b)) => renames(&k, &b, listed),
        Err(e) => {
            warn!(error = %e, "known devices: not read");
            Vec::new()
        }
    }
}

/// The devices remembered that `listed` does not hold (case aside, and not
/// renamed), the most recently seen first.
pub fn absent(store: &Store, listed: &[api::Device], now: i64) -> Vec<api::Absent> {
    match read(store) {
        Ok((k, b)) => absent_in(&k, &b, listed, now),
        Err(e) => {
            warn!(error = %e, "known devices: not read");
            Vec::new()
        }
    }
}

/// The absent and the renamed devices (#217) from one read of the
/// remembered ones (`/api/devices`, polled by every page).
pub fn absent_and_renamed(
    store: &Store,
    listed: &[api::Device],
    now: i64,
) -> (Vec<api::Absent>, Vec<api::Renamed>) {
    match read(store) {
        Ok((k, b)) => (absent_in(&k, &b, listed, now), renames(&k, &b, listed)),
        Err(e) => {
            warn!(error = %e, "known devices: not read");
            (Vec::new(), Vec::new())
        }
    }
}

/// [`absent`] of the remembered devices `known`.
pub fn absent_in(
    known: &[(api::Device, i64)],
    beside: &Beside,
    listed: &[api::Device],
    now: i64,
) -> Vec<api::Absent> {
    // A box remembered under an older name too: the name it was last seen
    // with is the one (seen later under the other name = renamed).
    let renamed_later = |d: &api::Device, seen: i64| {
        renamed_to(
            d,
            others(
                beside,
                d,
                known
                    .iter()
                    .filter(|(_, other)| *other > seen)
                    .map(|(k, _)| k),
            ),
        )
    };
    let mut out: Vec<api::Absent> = known
        .iter()
        .filter(|(d, _)| !listed.iter().any(|l| l.name.eq_ignore_ascii_case(&d.name)))
        .filter(|(d, seen)| {
            match renamed_to(d, others(beside, d, listed.iter()))
                .or_else(|| renamed_later(d, *seen))
            {
                Some(l) => {
                    tracing::debug!(
                        old = %d.name,
                        new = %l.name,
                        address = %d.address,
                        "known devices: renamed, not absent"
                    );
                    false
                }
                None => true,
            }
        })
        .cloned()
        .map(|(device, last_seen)| api::Absent {
            device,
            last_seen: u64::try_from(last_seen).unwrap_or(0),
            ago_s: u64::try_from(now - last_seen).unwrap_or(0),
            elsewhere: None,
        })
        .collect();
    out.sort_by(|a, b| {
        b.last_seen
            .cmp(&a.last_seen)
            .then(a.device.name.cmp(&b.device.name))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A device at `address` with clock id `id` and RX channels subscribed
    /// to `sources` (`device`, `channel`).
    fn dev(name: &str, address: &str, id: &str, sources: &[(&str, &str)]) -> api::Device {
        api::Device {
            name: name.into(),
            address: address.into(),
            clock: Some(api::Clock {
                id: id.into(),
                ..api::Clock::default()
            }),
            channels: Some(api::Channels {
                tx: Vec::new(),
                rx: sources
                    .iter()
                    .enumerate()
                    .map(|(i, (d, c))| api::RxChannel {
                        channel: u16::try_from(i + 1).unwrap(),
                        label: format!("RX {}", i + 1),
                        source: Some(api::Source {
                            channel: (*c).into(),
                            device: (*d).into(),
                        }),
                        ..api::RxChannel::default()
                    })
                    .collect(),
            }),
            ..api::Device::default()
        }
    }

    const MAC: &str = "02:00:00:00:00:01";

    #[test]
    fn a_rename_outside_shows_with_the_receivers_left_on_the_old_name() {
        // Remembered: both bridges of one box (one clock id, a port each).
        let known = vec![
            (dev("nb-bridge", "192.0.2.13:4442", MAC, &[]), 100),
            (dev("pc-bridge", "192.0.2.13:4441", MAC, &[]), 100),
        ];
        let listed = [
            // nb-bridge renamed (same clock id, same port).
            dev("nb-studio", "192.0.2.13:4442", MAC, &[]),
            dev("pc-bridge", "192.0.2.13:4441", MAC, &[]),
            dev(
                "stage-rx",
                "192.0.2.20:4440",
                "02:00:00:00:00:02",
                &[("nb-bridge", "L"), ("nb-bridge", "R"), ("pc-bridge", "L")],
            ),
        ];
        let r = renames(&known, &Beside::default(), &listed);
        assert_eq!(r.len(), 1);
        assert_eq!(
            (r[0].old.as_str(), r[0].new.as_str()),
            ("nb-bridge", "nb-studio")
        );
        let rx: Vec<String> = r[0]
            .receivers
            .iter()
            .map(crate::reroute::receiver)
            .collect();
        assert_eq!(rx, ["stage-rx 1 · RX 1", "stage-rx 2 · RX 2"]);
    }

    #[test]
    fn a_box_whose_clock_does_not_answer_is_known_by_its_mac() {
        let nic = |mut d: api::Device| {
            d.clock = None;
            d.network = Some(vec![api::NetPort {
                mac: "42:ED:e4:fe:db:77".into(),
                ..api::NetPort::default()
            }]);
            d
        };
        let known = vec![(nic(dev("e2e-nb-bridge", "10.199.0.1:4441", "", &[])), 100)];
        let listed = [
            nic(dev("e2e-nb-outside", "10.199.0.1:4441", "", &[])),
            // Another process on the box (its own port): not it.
            nic(dev(
                "dc-e2e-device",
                "10.199.0.1:4440",
                "",
                &[("e2e-nb-bridge", "L")],
            )),
        ];
        let r = renames(&known, &Beside::default(), &listed);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].new, "e2e-nb-outside");
        // Another address of the same interface (its MAC), the same port:
        // another device (the suite's devices on 10.199.0.3 and .4).
        let elsewhere = [
            nic(dev("e2e-nb-outside", "10.199.0.3:4441", "", &[])),
            nic(dev(
                "dc-e2e-device",
                "10.199.0.1:4440",
                "",
                &[("e2e-nb-bridge", "L")],
            )),
        ];
        assert!(renames(&known, &Beside::default(), &elsewhere).is_empty());
        // No clock id and no MAC read: nothing to know it by.
        let bare = |mut d: api::Device| {
            d.clock = None;
            d
        };
        let known = vec![(bare(dev("e2e-nb-bridge", "10.199.0.1:4441", "", &[])), 100)];
        let listed = [
            bare(dev("e2e-nb-outside", "10.199.0.1:4441", "", &[])),
            bare(dev(
                "dc-e2e-device",
                "10.199.0.1:4440",
                "",
                &[("e2e-nb-bridge", "L")],
            )),
        ];
        assert!(renames(&known, &Beside::default(), &listed).is_empty());
    }

    #[test]
    fn a_rename_with_no_receiver_left_or_another_device_is_none() {
        let known = vec![(dev("nb-bridge", "192.0.2.13:4442", MAC, &[]), 100)];
        // Re-routed already: nobody on the old name.
        let rerouted = [
            dev("nb-studio", "192.0.2.13:4442", MAC, &[]),
            dev("mixer", "192.0.2.11:4440", "e0", &[("nb-studio", "L")]),
        ];
        assert!(renames(&known, &Beside::default(), &rerouted).is_empty());
        // Gone, and another device (another port of the box) holds
        // receivers of nobody: no rename, the old name is just gone.
        let gone = [
            dev("listen", "192.0.2.13:4440", MAC, &[]),
            dev("mixer", "192.0.2.11:4440", "e0", &[("nb-bridge", "L")]),
        ];
        assert!(renames(&known, &Beside::default(), &gone).is_empty());
        // Another box (another clock id) that took the port, whatever its MAC.
        let mut other = dev("nb-studio", "192.0.2.13:4442", "aa:bb:cc:dd:ee:ff", &[]);
        other.network = Some(vec![api::NetPort {
            mac: MAC.into(),
            ..api::NetPort::default()
        }]);
        let iem = dev("mixer", "192.0.2.11:4440", "e0", &[("nb-bridge", "L")]);
        assert!(renames(&known, &Beside::default(), &[other, iem]).is_empty());
        // Still listed under its name: no rename.
        let same = [
            dev("nb-bridge", "192.0.2.13:4442", MAC, &[]),
            dev("mixer", "192.0.2.11:4440", "e0", &[("nb-bridge", "L")]),
        ];
        assert!(renames(&known, &Beside::default(), &same).is_empty());
    }
}
