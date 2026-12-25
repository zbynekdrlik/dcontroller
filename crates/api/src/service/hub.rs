//! A PC's mDNS hub (#307, dstack's `dmdns`): the one process that announces
//! the Dante devices of all the PC's applications. The Map's warning and
//! the venue's judge read these same rules.

use super::Service;
use crate::Device;

/// The app a hub's status says it is.
pub const HUB_APP: &str = "dmdns";
/// `Device::mdns_via` of a device whose application announces itself.
pub const OWN_PROCESS: &str = "process";

impl Service {
    /// It is a PC's mDNS hub, by its own word (kept while it is silent).
    pub fn mdns_hub(&self) -> bool {
        self.app.as_deref() == Some(HUB_APP)
    }

    /// The addresses of the PC it runs on: where it is asked, those its
    /// machine has, and those a hub serves devices on (only the linked
    /// ones: none while no application uses the hub).
    fn pc_addresses(&self) -> impl Iterator<Item = &str> {
        let served = self
            .status
            .get("addresses")
            .filter(|_| self.mdns_hub())
            .and_then(serde_json::Value::as_array);
        std::iter::once(self.host.as_str())
            .chain(
                self.machine
                    .iter()
                    .flat_map(|m| m.addresses.iter().map(String::as_str)),
            )
            .chain(
                served
                    .into_iter()
                    .flatten()
                    .filter_map(serde_json::Value::as_str),
            )
    }

    /// `address` (`ip` or `ip:port`) is one of its PC's.
    pub fn on_pc(&self, address: &str) -> bool {
        let ip = address.rsplit_once(':').map_or(address, |(ip, _)| ip);
        !ip.is_empty() && self.pc_addresses().any(|a| a.eq_ignore_ascii_case(ip))
    }

    /// `other` runs on its PC: an address of both, or one machine name.
    pub fn same_pc(&self, other: &Service) -> bool {
        let name = |s: &Service| s.machine.as_ref().map(|m| m.name.to_lowercase());
        (name(self).is_some() && name(self) == name(other))
            || other.pc_addresses().any(|a| self.on_pc(a))
    }
}

/// Whether `d` announces itself although its PC's hub runs: its application
/// is to be started again. A hub that is silent or bad is the trouble
/// itself, and a restart would not help; one not asked yet (known by its
/// last word, #345) may be either.
pub fn past_hub(d: &Device, services: &[Service]) -> bool {
    d.mdns_via.as_deref() == Some(OWN_PROCESS)
        && services.iter().any(|s| {
            s.mdns_hub() && s.error.is_none() && s.state().0 != "bad" && s.on_pc(&d.address)
        })
}

#[cfg(test)]
mod tests {
    use super::super::ServiceMachine;
    use super::*;
    use serde_json::json;

    /// resolume-snv's hub, its real answer of 22.12.2026.
    fn hub() -> Service {
        let status: serde_json::Value =
            serde_json::from_str(include_str!("../../../../e2e/fixtures/dmdns-status.json"))
                .unwrap();
        Service {
            id: "10.77.9.201:8712".into(),
            host: "10.77.9.201".into(),
            app: Some("dmdns".into()),
            health: Some("ok".into()),
            machine: serde_json::from_value(status["machine"].clone()).unwrap(),
            status,
            age_s: Some(1),
            ..Service::default()
        }
    }

    fn device(address: &str, via: Option<&str>) -> Device {
        Device {
            name: "songplayer-snv".into(),
            address: address.into(),
            mdns_via: via.map(Into::into),
            ..Device::default()
        }
    }

    #[test]
    fn a_device_past_its_pcs_running_hub_is_said() {
        let own = device("10.77.7.107:4440", Some("process"));
        assert!(past_hub(&own, &[hub()]));
        // Through the hub, or a device that says nothing of it.
        for via in [None, Some("service"), Some("service_down")] {
            assert!(!past_hub(&device("10.77.7.107:4440", via), &[hub()]));
        }
        // A hub known by its last word (#345), not asked yet.
        let mut last = hub();
        (last.error, last.age_s, last.health) = (Some(super::super::NOT_ASKED.into()), None, None);
        assert!(!past_hub(&own, &[last]));
        // A PC without a hub: no service, a hub of another PC, another
        // service on its PC.
        assert!(!past_hub(&own, &[]));
        assert!(!past_hub(
            &device("10.77.7.10:4440", Some("process")),
            &[hub()]
        ));
        let mut other = hub();
        other.app = Some("songplayer".into());
        assert!(!past_hub(&own, &[other]));
    }

    #[test]
    fn a_hub_no_application_uses_still_serves_its_pcs_addresses() {
        // Every application started before it: it lists no address.
        let own = device("10.77.7.107:4440", Some("process"));
        let mut h = hub();
        h.status["addresses"] = json!([]);
        assert!(past_hub(&own, &[h.clone()]));
        // A hub whose status names no machine has the addresses it serves
        // and the one it is asked at.
        h.machine = None;
        assert!(!past_hub(&own, &[h.clone()]));
        assert!(past_hub(
            &device("10.77.9.201:4440", Some("process")),
            &[h.clone()]
        ));
        h.status["addresses"] = json!(["10.77.7.107"]);
        assert!(past_hub(&own, &[h]));
    }

    #[test]
    fn a_silent_or_bad_hub_is_the_trouble_itself() {
        let own = device("10.77.7.107:4440", Some("process"));
        let mut h = hub();
        h.error = Some("timed out".into());
        assert!(!past_hub(&own, &[h]));
        let mut h = hub();
        h.health = Some("bad".into());
        assert!(!past_hub(&own, std::slice::from_ref(&h)));
        h.health = Some("warn".into());
        assert!(past_hub(&own, &[h]));
    }

    #[test]
    fn services_of_one_pc_share_an_address_or_a_machine_name() {
        let on = |host: &str, machine: Option<(&str, &str)>| Service {
            host: host.into(),
            machine: machine.map(|(name, a)| ServiceMachine {
                name: name.into(),
                addresses: vec![a.into()],
            }),
            ..Service::default()
        };
        let h = hub();
        assert!(h.same_pc(&on("10.77.9.201", None)));
        assert!(h.same_pc(&on("x", Some(("other", "10.77.7.107")))));
        assert!(h.same_pc(&on("x", Some(("Resolume-SNV", "10.0.0.1")))));
        assert!(!h.same_pc(&on("10.77.9.204", Some(("strih-snv", "10.77.9.204")))));
        assert!(!h.same_pc(&on("10.77.9.204", None)));
        assert!(!h.on_pc(""));
    }
}
