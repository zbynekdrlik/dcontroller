//! A Dante device's addressing (dcontroller #224, dstack #580 / v0.6.276):
//! per interface, DHCP or a static address, and what its next reboot
//! takes. The server reads it with every network read (`NetPort`), sets
//! it on the user's confirm (`POST /api/addressing`) and reboots the
//! device to apply it (`POST /api/reboot`), each logged in Changes. Its
//! port mode (#268, dstack v0.6.294) comes with the same read
//! (`PortModes`) and is set the same way (`POST /api/ports`).

use std::net::Ipv4Addr;

use serde::{Deserialize, Serialize};

/// How an interface takes its address (dstack's `info::client::Addressing`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "lowercase")]
pub enum Addressing {
    /// From DHCP (Dante Controller's "Dynamic").
    Dhcp,
    /// Fixed; a gateway or DNS server `0.0.0.0` (or empty) is none.
    Static {
        ip: String,
        netmask: String,
        #[serde(default)]
        gateway: String,
        #[serde(default)]
        dns: String,
    },
}

/// A netmask's prefix length (`255.255.254.0` → 23), `None` when it is no
/// contiguous mask.
pub fn prefix(netmask: &str) -> Option<u32> {
    let m = u32::from(netmask.parse::<Ipv4Addr>().ok()?);
    (m.leading_ones() + m.trailing_zeros() == 32).then_some(m.leading_ones())
}

/// An address given: not empty and not `0.0.0.0`.
fn given(a: &str) -> Option<&str> {
    let a = a.trim();
    (!a.is_empty() && a != "0.0.0.0").then_some(a)
}

impl Addressing {
    /// In words: `DHCP`, or `static 10.77.7.10/24 · gw 10.77.7.1 · DNS
    /// 10.77.7.1` (a gateway or DNS server that is none left out).
    pub fn words(&self) -> String {
        match self {
            Addressing::Dhcp => "DHCP".to_owned(),
            Addressing::Static {
                ip,
                netmask,
                gateway,
                dns,
            } => {
                let mask =
                    prefix(netmask).map_or_else(|| format!(" mask {netmask}"), |p| format!("/{p}"));
                let mut out = format!("static {ip}{mask}");
                if let Some(g) = given(gateway) {
                    out.push_str(&format!(" · gw {g}"));
                }
                if let Some(d) = given(dns) {
                    out.push_str(&format!(" · DNS {d}"));
                }
                out
            }
        }
    }
}

/// `POST /api/addressing`: set one interface's addressing, confirmed by the
/// user. It takes effect at the device's next reboot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetAddressing {
    pub device: String,
    /// 0 the primary interface, 1 the secondary.
    pub port: u8,
    pub addressing: Addressing,
}

/// `POST /api/reboot`: reboot a device to apply its configured addressing,
/// confirmed by the user.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reboot {
    pub device: String,
}

/// The answer to a set or a reboot: the interfaces read back (`value`), or
/// the refusal's words (`ok: false`, a `200`, so the browser logs nothing);
/// `message` says what happened either way.
pub type NetReply = crate::SceneReply<Vec<crate::NetPort>>;

/// An interface's name: `primary`, `secondary`.
pub fn port_name(port: u8) -> &'static str {
    if port == 0 { "primary" } else { "secondary" }
}

/// A device's port mode (#268, dstack's `PortMode`, v0.6.294): Dante
/// Controller's Switch Configuration. Redundant: the secondary port is a
/// network of its own; switched: the secondary is one more port of the
/// primary's network.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PortMode {
    Switched,
    Redundant,
}

impl PortMode {
    /// `switched`, `redundant`.
    pub fn word(self) -> &'static str {
        match self {
            PortMode::Switched => "switched",
            PortMode::Redundant => "redundant",
        }
    }

    /// The mode the device does not take now: the one to offer.
    pub fn other(self) -> PortMode {
        match self {
            PortMode::Switched => PortMode::Redundant,
            PortMode::Redundant => PortMode::Switched,
        }
    }
}

/// The port mode a device runs and the one its next reboot takes, read
/// with its network info. The device carries none (`null`) when it does
/// not answer, its mode does not read, or it lists one interface (no
/// choice to offer).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortModes {
    pub current: PortMode,
    pub configured: PortMode,
    /// The configured mode differs from what runs: a reboot applies it.
    pub reboot_needed: bool,
}

impl PortModes {
    pub fn new(current: PortMode, configured: PortMode) -> PortModes {
        PortModes {
            current,
            configured,
            reboot_needed: current != configured,
        }
    }

    /// In words, for the log: `ports redundant`, `ports redundant (next
    /// reboot: switched)`.
    pub fn words(&self) -> String {
        let mut out = format!("ports {}", self.current.word());
        if self.reboot_needed {
            out.push_str(&format!(" (next reboot: {})", self.configured.word()));
        }
        out
    }
}

/// `POST /api/ports`: set a device's port mode, confirmed by the user. It
/// runs after the device's next reboot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetPortMode {
    pub device: String,
    pub mode: PortMode,
}

/// The answer to a port-mode set: the modes read back (`value`, `null` when
/// none reads), or the refusal's words (`ok: false`, a `200`).
pub type PortsReply = crate::SceneReply<PortModes>;

/// `POST /api/leader`: set a device's "preferred leader" on or off (#334),
/// confirmed by the user. It runs at once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetLeader {
    pub device: String,
    /// The clock id ([`crate::Clock::id`]) shown at the confirm: another
    /// device under the name now is refused.
    pub clock: String,
    pub on: bool,
}

/// The answer to a preferred-leader set: the setting read back (`value`,
/// `null` when it does not read), or the refusal's words (`ok: false`, a
/// `200`).
pub type LeaderReply = crate::SceneReply<bool>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_addressing_reads_as_the_panel_says_it_and_travels_as_json() {
        assert_eq!(Addressing::Dhcp.words(), "DHCP");
        let st = Addressing::Static {
            ip: "10.77.9.230".into(),
            netmask: "255.255.254.0".into(),
            gateway: "10.77.8.1".into(),
            dns: "0.0.0.0".into(),
        };
        assert_eq!(st.words(), "static 10.77.9.230/23 · gw 10.77.8.1");
        let odd = Addressing::Static {
            ip: "10.0.0.5".into(),
            netmask: "255.0.255.0".into(),
            gateway: String::new(),
            dns: "10.0.0.1".into(),
        };
        assert_eq!(
            odd.words(),
            "static 10.0.0.5 mask 255.0.255.0 · DNS 10.0.0.1"
        );
        assert_eq!(prefix("255.255.255.0"), Some(24));
        assert_eq!(prefix("nope"), None);
        let json = serde_json::to_value(&Addressing::Dhcp).unwrap();
        assert_eq!(json, serde_json::json!({"mode": "dhcp"}));
        let back: Addressing = serde_json::from_value(
            serde_json::json!({"mode": "static", "ip": "10.77.7.10", "netmask": "255.255.255.0"}),
        )
        .unwrap();
        assert_eq!(
            back,
            Addressing::Static {
                ip: "10.77.7.10".into(),
                netmask: "255.255.255.0".into(),
                gateway: String::new(),
                dns: String::new(),
            }
        );
        assert_eq!((port_name(0), port_name(1)), ("primary", "secondary"));
    }

    #[test]
    fn a_port_mode_reads_as_the_log_says_it_and_travels_as_json() {
        let now = PortModes::new(PortMode::Redundant, PortMode::Redundant);
        assert!(!now.reboot_needed);
        assert_eq!(now.words(), "ports redundant");
        let pending = PortModes::new(PortMode::Redundant, PortMode::Switched);
        assert!(pending.reboot_needed);
        assert_eq!(pending.words(), "ports redundant (next reboot: switched)");
        assert_eq!(PortMode::Redundant.other(), PortMode::Switched);
        assert_eq!(PortMode::Switched.other(), PortMode::Redundant);
        assert_eq!(
            serde_json::to_value(pending).unwrap(),
            serde_json::json!({"current": "redundant", "configured": "switched", "reboot_needed": true})
        );
        let asked: SetPortMode =
            serde_json::from_value(serde_json::json!({"device": "rack", "mode": "switched"}))
                .unwrap();
        assert_eq!(
            asked,
            SetPortMode {
                device: "rack".into(),
                mode: PortMode::Switched
            }
        );
        // A word the server does not know is no mode.
        assert!(
            serde_json::from_value::<SetPortMode>(
                serde_json::json!({"device": "rack", "mode": "split"})
            )
            .is_err()
        );
    }
}
