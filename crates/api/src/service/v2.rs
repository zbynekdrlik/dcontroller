//! Rig-service contract v2 (#260, `docs/rig-service-contract.md` §2-§4):
//! the machine a service says it runs on, its state and its switch, and the
//! machine service's app. The status fields themselves are read into
//! [`Service`] (`machine`, `state`, `switchable`, `contract`, `listed_by`).

use serde::{Deserialize, Serialize};

use super::Service;

/// The machine a service says it runs on (contract v2 §2, #260): its rig
/// name (the one the rig uses everywhere, not the OS hostname when the two
/// differ) and every IPv4 address it has on the rig's networks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServiceMachine {
    pub name: String,
    pub addresses: Vec<String>,
}

/// `POST /api/services/{id}/state` (#260 step 3): the state asked, `on` or
/// `off`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StateSet {
    pub state: String,
}

/// Its answer: `ok` once the service reads back the state asked; `ok:
/// false` with the service's own words for a refusal (400, 409), or with
/// what was read, never an HTTP error the browser would log.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StateReply {
    pub ok: bool,
    /// The `PUT /api/state` went out and the service took it: a 2xx, or no
    /// answer and the state asked for read after it.
    pub sent: bool,
    pub message: String,
    /// The state as read back after the change (or as read before, when
    /// nothing was sent); `None` when none was read.
    pub state: Option<String>,
}

/// A machine service's app (contract v2 §4).
pub const MACHINE_APP: &str = "machine";

impl Service {
    /// It is switched off (its status says `state: off`, contract v2 §3).
    pub fn off(&self) -> bool {
        self.state.as_deref() == Some("off")
    }

    /// mcontrol may switch it (contract v2 §3, §7): its status says its
    /// state, `on` or `off`, and not `switchable: false`.
    pub fn switchable(&self) -> bool {
        matches!(self.state.as_deref(), Some("on" | "off")) && self.switchable != Some(false)
    }

    /// It was asked and does not answer (its config entry or its machine
    /// service names it): shown as unreachable, never dropped (§7).
    pub fn unreachable(&self) -> bool {
        self.error.is_some() && self.state().0 == "bad"
    }

    /// Its PC is off or not on the network (#345, [`no_host`]), for longer
    /// than what passes by itself ([`crate::HELD_MS`]).
    pub fn gone(&self) -> bool {
        self.unreachable()
            && self.error.as_deref().is_some_and(no_host)
            && self.lasting().0 == "bad"
    }
}

/// Whether a failed ask's `error` says that nothing is at the address
/// (`EHOSTUNREACH`, as `std::io::Error` words it, #345): the PC is off or
/// not on the network. The one rule for a rig service, a dsync node and a
/// video node. A refused or timed-out ask is not this (the PC may be there
/// and the service down), nor is `ENETUNREACH`: that is this box's own
/// network.
pub fn no_host(error: &str) -> bool {
    error.contains("(os error 113)")
}

/// Whether a failed ask's `error` says that the machine is there and nothing
/// listens on the port (`ECONNREFUSED`, #259): it runs, the program does not.
pub fn refused(error: &str) -> bool {
    error.contains("(os error 111)")
}

/// The host a service is asked at names the machine `name`: `stream-snv.lan`
/// is `stream-snv`'s (the case aside). An address names none. It tells whose
/// a service is that never answered, so never said its machine.
pub fn host_names(host: &str, name: &str) -> bool {
    host.parse::<std::net::IpAddr>().is_err()
        && host
            .split('.')
            .next()
            .is_some_and(|h| !h.is_empty() && h.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests {
    use super::super::{NOT_ASKED, Shown};
    use super::*;
    use serde_json::json;

    #[test]
    fn a_v2_service_is_switched_only_with_a_state_and_never_when_it_says_not() {
        let s = |state: Option<&str>, switchable: Option<bool>| Service {
            state: state.map(Into::into),
            switchable,
            age_s: Some(1),
            health: Some("ok".into()),
            ..Service::default()
        };
        assert!(s(Some("on"), None).switchable());
        assert!(s(Some("off"), Some(true)).switchable());
        assert!(s(Some("off"), None).off());
        // An older service (no state): on, never switched (§7); one that
        // says it takes no switch; a state that is no word of the contract.
        assert!(!s(None, None).switchable());
        assert!(!s(None, None).off());
        assert!(!s(Some("on"), Some(false)).switchable());
        assert!(!s(Some("standby"), None).switchable());
        // Unreachable: asked and no answer; never before the first ask.
        let mut down = s(Some("on"), None);
        down.error = Some("connection refused".into());
        assert!(down.unreachable());
        let fresh = Service {
            error: Some(NOT_ASKED.into()),
            ..Service::default()
        };
        assert!(!fresh.unreachable());
        assert!(!s(Some("on"), None).unreachable());
        // Its PC off, or the PC there and the service down (#345), as the
        // reader words the error under it.
        let gone = |code: i32| {
            let e = std::io::Error::from_raw_os_error(code);
            Service {
                error: Some(format!("Connection Failed: Connect error: {e}")),
                ..s(Some("on"), None)
            }
            .gone()
        };
        assert!(gone(113));
        // Not said before it lasts (#345): until then nothing is.
        let since = |ms: u64| Service {
            error: Some(std::io::Error::from_raw_os_error(113).to_string()),
            unwell_ms: Some(ms),
            ..s(Some("on"), None)
        };
        assert!(!since(59_000).gone() && since(60_000).gone());
        // 101 is this box's own network that is down: the PC may be on.
        assert!(!gone(101) && !gone(111) && !gone(110));
        assert!(!down.gone() && !fresh.gone() && !s(Some("on"), None).gone());
        // Its v2 fields are the contract's, not shown as its own.
        let v2 = Service {
            status: json!({"app": "capture", "health": "ok", "contract": 2,
                "machine": {"name": "cam7", "addresses": ["10.77.9.67"]},
                "state": "off", "switchable": true, "fps": 0}),
            ..Service::default()
        };
        assert_eq!(
            v2.own_fields(),
            vec![("fps".to_owned(), Shown::Value("0".to_owned()))]
        );
        // The API's answer: an older server's has none of them.
        let old: Service = serde_json::from_str(r#"{"id":"a:1","host":"a"}"#).unwrap();
        assert_eq!((old.machine, old.state, old.listed_by), (None, None, None));
    }
}
