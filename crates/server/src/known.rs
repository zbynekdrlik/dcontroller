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

/// How often the listed devices are written down.
const EVERY: Duration = Duration::from_secs(30);

/// Writes down every listed device every [`EVERY`], until `stop`.
pub fn start(dante: dante::Shared, store: Arc<Store>, stop: Arc<AtomicBool>) {
    std::thread::Builder::new()
        .name("known-devices".into())
        .spawn(move || {
            info!(
                every_s = EVERY.as_secs(),
                "known devices: remembering what is listed"
            );
            while !stop.load(Ordering::Relaxed) {
                let listed = dante::snapshot(&dante).devices;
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

/// The port of an ARC address `ip:port`.
fn port(address: &str) -> Option<&str> {
    address
        .rsplit_once(':')
        .map(|(_, p)| p)
        .filter(|p| !p.is_empty())
}

/// `listed` is `gone` under another name: the same clock id on the same ARC
/// port. A rename keeps both, even with a new address (6.12: strih-obs on
/// .103 became strih-pp-obs on .202); another device on the same host has
/// another port, and another box that took the address another clock id.
fn renamed_to<'a>(
    gone: &api::Device,
    mut listed: impl Iterator<Item = &'a api::Device>,
) -> Option<&'a api::Device> {
    let id = clock_id(gone)?;
    let at = port(&gone.address)?;
    listed.find(|l| {
        !l.name.eq_ignore_ascii_case(&gone.name)
            && port(&l.address) == Some(at)
            && clock_id(l) == Some(id)
    })
}

/// The devices remembered that `listed` does not hold (case aside, and not
/// renamed), the most recently seen first.
pub fn absent(store: &Store, listed: &[api::Device], now: i64) -> Vec<api::Absent> {
    let known = match store.known() {
        Ok(k) => k,
        Err(e) => {
            warn!(error = %e, "known devices: not read");
            return Vec::new();
        }
    };
    // A box remembered under an older name too: the name it was last seen
    // with is the one (seen later under the other name = renamed).
    let renamed_later = |d: &api::Device, seen: i64| {
        renamed_to(
            d,
            known
                .iter()
                .filter(|(_, other)| *other > seen)
                .map(|(k, _)| k),
        )
    };
    let mut out: Vec<api::Absent> = known
        .iter()
        .filter(|(d, _)| !listed.iter().any(|l| l.name.eq_ignore_ascii_case(&d.name)))
        .filter(|(d, seen)| {
            match renamed_to(d, listed.iter()).or_else(|| renamed_later(d, *seen)) {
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
