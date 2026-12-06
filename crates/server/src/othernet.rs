//! Dante devices heard on another network the box can hear (#188): the
//! untagged LAN beside the Dante leg. 6.12.2026: the choir's AVIO played,
//! announcing on the LAN instead of the Dante VLAN, and the Map said "not on
//! the network". Here a second dstack Discovery runs on each configured
//! interface. It sends only mDNS queries there (dstack #542: never ARC or
//! CMC), and nothing is ever controlled from it: the Dante leg stays the
//! only control path. A device counts as heard there only when its record's
//! address is in that interface's subnet (dstack's listener can hear the
//! leg's mDNS too).

use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use dcontroller_api as api;
use dstack::discover::{Device, Discovery};
use tracing::{info, warn};

use crate::dante::{interface_ipv4, interface_netmask};

/// How often the heard devices are taken from the discovery.
const EVERY: Duration = Duration::from_secs(10);
/// How long a start that failed waits before the next.
const RETRY: Duration = Duration::from_secs(30);

/// Devices heard on the other networks, by name in lower case.
pub type Heard = Arc<RwLock<HashMap<String, api::Elsewhere>>>;

/// `ip` is in the subnet of `net`/`mask`.
pub fn in_subnet(ip: Ipv4Addr, net: Ipv4Addr, mask: Ipv4Addr) -> bool {
    u32::from(ip) & u32::from(mask) == u32::from(net) & u32::from(mask)
}

/// Of `devices`, those whose record's address is in `net`/`mask`, as heard
/// on `iface`, by name in lower case.
pub fn heard_on(
    devices: &[Device],
    iface: &str,
    net: Ipv4Addr,
    mask: Ipv4Addr,
) -> HashMap<String, api::Elsewhere> {
    devices
        .iter()
        .filter(|d| in_subnet(*d.arc.ip(), net, mask))
        .map(|d| {
            (
                d.name.to_lowercase(),
                api::Elsewhere {
                    address: d.arc.ip().to_string(),
                    interface: iface.to_owned(),
                },
            )
        })
        .collect()
}

/// Fills in where each absent device is heard instead, if anywhere.
pub fn mark(absent: &mut [api::Absent], heard: &HashMap<String, api::Elsewhere>) {
    for a in absent {
        a.elsewhere = heard.get(&a.device.name.to_lowercase()).cloned();
    }
}

/// Listens on each of `ifaces` until `stop`.
pub fn start(ifaces: Vec<String>, heard: Heard, stop: Arc<AtomicBool>) {
    for iface in ifaces {
        let heard = Arc::clone(&heard);
        let stop = Arc::clone(&stop);
        std::thread::Builder::new()
            .name(format!("othernet-{iface}"))
            .spawn(move || run(&iface, &heard, &stop))
            .expect("spawn the other-network thread");
    }
}

fn run(iface: &str, heard: &Heard, stop: &AtomicBool) {
    while !stop.load(Ordering::Relaxed) {
        let ip = match interface_ipv4(iface) {
            Ok(ip) => ip,
            Err(e) => {
                warn!(interface = %iface, error = %e, "other network: no address, retrying");
                wait(RETRY, stop);
                continue;
            }
        };
        let mask = interface_netmask(iface, ip).unwrap_or(Ipv4Addr::new(255, 255, 255, 0));
        let (discovery, _changes) = match Discovery::start(ip) {
            Ok(d) => d,
            Err(e) => {
                warn!(interface = %iface, %ip, error = %e, "other network: discovery did not start, retrying");
                wait(RETRY, stop);
                continue;
            }
        };
        info!(interface = %iface, %ip, %mask, "other network: listening for Dante devices (mDNS queries only, no control)");
        let mut last: Vec<String> = Vec::new();
        while !stop.load(Ordering::Relaxed) {
            let now = heard_on(&discovery.devices(), iface, ip, mask);
            let mut names: Vec<String> = now.keys().cloned().collect();
            names.sort();
            if names != last {
                info!(interface = %iface, devices = ?names, "other network: Dante devices heard");
                last = names;
            }
            {
                let mut h = heard.write().unwrap_or_else(|e| e.into_inner());
                h.retain(|_, e| e.interface != iface);
                h.extend(now);
            }
            wait(EVERY, stop);
            if interface_ipv4(iface).ok() != Some(ip) {
                warn!(interface = %iface, %ip, "other network: address changed, restarting");
                break;
            }
        }
        if let Err(e) = discovery.stop() {
            warn!(interface = %iface, error = %e, "other network: discovery did not stop cleanly");
        }
    }
}

fn wait(d: Duration, stop: &AtomicBool) {
    let until = Instant::now() + d;
    while !stop.load(Ordering::Relaxed) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_is_heard_elsewhere_only_with_an_address_in_that_subnet() {
        let lan = Ipv4Addr::new(10, 77, 9, 205);
        let mask = Ipv4Addr::new(255, 255, 254, 0);
        assert!(in_subnet(Ipv4Addr::new(10, 77, 8, 1), lan, mask));
        assert!(!in_subnet(Ipv4Addr::new(10, 77, 7, 200), lan, mask));
        let mut absent = vec![
            api::Absent {
                device: api::Device {
                    name: "Repraciky-Zbor".into(),
                    ..api::Device::default()
                },
                ..api::Absent::default()
            },
            api::Absent {
                device: api::Device {
                    name: "gone".into(),
                    ..api::Device::default()
                },
                ..api::Absent::default()
            },
        ];
        let heard: HashMap<String, api::Elsewhere> = [(
            "repraciky-zbor".to_owned(),
            api::Elsewhere {
                address: "10.77.9.167".into(),
                interface: "enp2s0".into(),
            },
        )]
        .into_iter()
        .collect();
        mark(&mut absent, &heard);
        assert_eq!(
            absent[0].elsewhere.as_ref().map(|e| e.address.as_str()),
            Some("10.77.9.167")
        );
        assert_eq!(absent[1].elsewhere, None);
    }
}
