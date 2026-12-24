//! Multicast flows on a device: a new one in the lowest free slot, and a
//! delete; each confirmed, read back and logged.

use std::sync::atomic::{AtomicBool, AtomicU16};

use dcontroller_api as api;
use dstack::arc::client::{REPLY_TIMEOUT, ReadError, Udp};
use dstack::arc::control::Call;
use dstack::arc::flows::{self, CreateError};
use dstack::ctl::Requests;
use tracing::{info, warn};

use super::{Changes, now};
use crate::dante::{self, Shared};

/// A multicast flow made: the device's TX flows before it, in words, and
/// the flow as the device lists it.
#[derive(Debug)]
struct Created {
    before: String,
    flow: flows::TxFlow,
}

/// Makes a multicast flow of `channels` on `device` in the lowest free slot
/// and reads it back: the device names its group only in the list.
fn create(c: &mut impl Call, device: &str, channels: &[u16]) -> Result<Created, String> {
    let listed = flows::list_tx_flows(c).map_err(|e| format!("list before: {e}"))?;
    let slot = crate::flows::free_slot(&listed);
    let before = listed
        .flows
        .iter()
        .map(crate::flows::text)
        .collect::<Vec<_>>()
        .join("; ");
    info!(%device, %slot, %before, "multicast: sending");
    let silent = match flows::create_multicast(c, slot, channels, flows::OPTIONS[0]) {
        Ok(_) => None,
        Err(CreateError::Read(e @ ReadError::Timeout { .. })) => Some(e),
        Err(e) => return Err(format!("device: {e}")),
    };
    let after = list_back(c, silent.as_ref())?;
    let ours = |f: &flows::TxFlow| f.local_id == slot && f.multicast() && f.channels == channels;
    let flow = after.flows.into_iter().find(ours);
    match (flow, silent) {
        (Some(flow), _) => Ok(Created { before, flow }),
        (None, None) => Err(format!(
            "created in slot {slot}, but the list does not show it"
        )),
        (None, Some(e)) => Err(format!(
            "no answer from the device, and it lists no such flow: {e}"
        )),
    }
}

/// The device's flows after a change it accepted, or did not answer
/// (`silent`, #348). A missing answer says nothing of the change: a device
/// answers once it has saved it, and a slow save outlasts the wait. It is
/// never sent again; the list is asked for up to [`LISTS`] times then, as a
/// device that still saves does not answer that either.
fn list_back(c: &mut impl Call, silent: Option<&ReadError>) -> Result<flows::Flows, String> {
    let mut listed = flows::list_tx_flows(c);
    if let Some(e) = silent {
        for _ in 1..LISTS {
            if !matches!(listed, Err(ReadError::Timeout { .. })) {
                break;
            }
            listed = flows::list_tx_flows(c);
        }
        return listed.map_err(|l| {
            format!("not confirmed: the device answers nothing, it may have done it: {e}; {l}")
        });
    }
    listed.map_err(|e| format!("the device accepted, but the list back failed: {e}"))
}

/// How often the list is asked for after a missing answer.
const LISTS: usize = 3;

/// Deletes the flow in `slot` and lists again: whether it is gone.
fn delete(c: &mut impl Call, slot: u16) -> Result<bool, String> {
    let silent = match flows::delete_multicast(c, slot) {
        Ok(()) => None,
        Err(e @ ReadError::Timeout { .. }) => Some(e),
        Err(e) => return Err(format!("device: {e}")),
    };
    let after = list_back(c, silent.as_ref())?;
    Ok(!after.flows.iter().any(|f| f.local_id == slot))
}

impl Changes {
    /// Runs one confirmed multicast create by `user`: lists the device's TX
    /// flows, creates a multicast flow of the channels in the lowest free
    /// slot, lists again (the device names the group only there) and logs it.
    pub fn multicast(
        &self,
        dante: &Shared,
        user: &str,
        req: &api::MulticastCreate,
    ) -> api::ChangeResult {
        let _one = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        info!(%user, device = %req.device, channels = ?req.channels, "multicast: asked");
        let refuse = |message: String| {
            warn!(%user, device = %req.device, %message, "multicast: refused before sending");
            api::ChangeResult {
                ok: false,
                message,
                channel: None,
            }
        };
        let (target, tx) = {
            let st = dante.read().unwrap_or_else(|e| e.into_inner());
            let tx = st.tx_channels(&req.device);
            (dante::State::target(&st, &req.device), tx)
        };
        let Some((ip, device)) = target else {
            return refuse(format!(
                "{} is not listed (discovery off or device gone)",
                req.device
            ));
        };
        if let Err(m) = crate::flows::validate(req, &tx) {
            return refuse(m);
        }
        let seq = AtomicU16::new(1);
        let requests = Requests::default();
        let stop = AtomicBool::new(false);
        let asked = req
            .channels
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let mut entry = api::ChangeEntry {
            at: now(),
            user: user.to_owned(),
            kind: "multicast".into(),
            what: "tx".into(),
            rx_device: device.name.clone(),
            name_asked: Some(asked),
            ..api::ChangeEntry::default()
        };
        let run = || -> Result<Created, String> {
            let mut udp = Udp::open(ip, device.arc, &seq, REPLY_TIMEOUT, &requests, &stop)
                .map_err(|e| format!("socket: {e}"))?;
            create(&mut udp, &device.name, &req.channels)
        };
        let result = match run() {
            Err(message) => api::ChangeResult {
                ok: false,
                message,
                channel: None,
            },
            Ok(Created { before, flow }) => {
                entry.name_before = Some(before);
                let text = crate::flows::text(&flow);
                entry.name_after = Some(text.clone());
                api::ChangeResult {
                    ok: true,
                    message: format!("done, read back from the device: {text}"),
                    channel: None,
                }
            }
        };
        entry.ok = result.ok;
        entry.message = result.message.clone();
        info!(%user, device = %entry.rx_device, asked = ?entry.name_asked, before = ?entry.name_before,
            after = ?entry.name_after, ok = entry.ok, message = %entry.message, "multicast: done");
        if let Err(e) = self.append(&entry) {
            warn!(error = %e, "changes log: entry not written (it is in the journal above)");
        }
        result
    }
}

impl Changes {
    /// Runs one confirmed delete of a multicast flow by `user`: lists the
    /// device's TX flows, refuses a missing or unicast slot, deletes, lists
    /// again to confirm the slot is gone, logs it.
    pub fn multicast_delete(
        &self,
        dante: &Shared,
        user: &str,
        req: &api::MulticastDelete,
    ) -> api::ChangeResult {
        let _one = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        info!(%user, device = %req.device, slot = req.slot, "multicast delete: asked");
        let fail = |message: String| api::ChangeResult {
            ok: false,
            message,
            channel: None,
        };
        let target = dante::State::target(
            &dante.read().unwrap_or_else(|e| e.into_inner()),
            &req.device,
        );
        let Some((ip, device)) = target else {
            let m = format!(
                "{} is not listed (discovery off or device gone)",
                req.device
            );
            warn!(%user, device = %req.device, message = %m, "multicast delete: refused before sending");
            return fail(m);
        };
        let seq = AtomicU16::new(1);
        let requests = Requests::default();
        let stop = AtomicBool::new(false);
        let mut udp = match Udp::open(ip, device.arc, &seq, REPLY_TIMEOUT, &requests, &stop) {
            Ok(u) => u,
            Err(e) => return fail(format!("socket: {e}")),
        };
        let before = match flows::list_tx_flows(&mut udp) {
            Ok(f) => f,
            Err(e) => return fail(format!("list before: {e}")),
        };
        let flow = match crate::flows::check_delete(&before, req.slot) {
            Ok(f) => crate::flows::text(f),
            Err(m) => {
                warn!(%user, device = %device.name, slot = req.slot, message = %m, "multicast delete: refused before sending");
                return fail(m);
            }
        };
        let mut entry = api::ChangeEntry {
            at: now(),
            user: user.to_owned(),
            kind: "multicast".into(),
            what: "delete".into(),
            rx_device: device.name.clone(),
            rx_channel: req.slot,
            name_before: Some(flow.clone()),
            ..api::ChangeEntry::default()
        };
        info!(device = %device.name, %flow, "multicast delete: sending");
        let result = match delete(&mut udp, req.slot) {
            Err(e) => fail(e),
            Ok(true) => {
                entry.name_after = Some("gone".into());
                api::ChangeResult {
                    ok: true,
                    message: format!("done, gone from the device's list: {flow}"),
                    channel: None,
                }
            }
            Ok(false) => {
                entry.name_after = Some(flow.clone());
                fail(format!(
                    "the device was asked, but slot {} is still listed",
                    req.slot
                ))
            }
        };
        entry.ok = result.ok;
        entry.message = result.message.clone();
        info!(%user, device = %entry.rx_device, slot = req.slot, before = ?entry.name_before,
            after = ?entry.name_after, ok = entry.ok, message = %entry.message, "multicast delete: done");
        if let Err(e) = self.append(&entry) {
            warn!(error = %e, "changes log: entry not written (it is in the journal above)");
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dstack::arc::flows::TxFlow;

    /// A device with TX flows that does what it is asked and answers a
    /// create or a delete only when `answers`, then no list for `busy` asks
    /// (it still saves).
    #[derive(Default)]
    struct Card {
        flows: Vec<TxFlow>,
        answers: bool,
        /// It does what it is asked.
        does: bool,
        busy: usize,
        asked: Vec<u16>,
    }

    fn multicast(slot: u16) -> TxFlow {
        TxFlow {
            id: slot,
            local_id: slot,
            flags: flows::MULTICAST,
            channels: vec![1, 2],
            fpp: 32,
            bits: 24,
            destinations: vec!["239.255.1.2:4321".parse().unwrap()],
        }
    }

    impl Call for Card {
        fn call(&mut self, op: u16, _: &[u8]) -> Result<(u16, Vec<u8>), ReadError> {
            self.asked.push(op);
            let ok = |flows: &[TxFlow]| Ok((1, flows::list_reply_body(flows)));
            match op {
                flows::LIST if self.asked.len() > 1 && self.busy > 0 => {
                    self.busy -= 1;
                    Err(ReadError::Timeout { op })
                }
                flows::LIST => ok(&self.flows),
                _ => {
                    if self.does && op == flows::CREATE {
                        self.flows.push(multicast(1));
                    } else if self.does {
                        self.flows.clear();
                    }
                    if self.answers {
                        ok(&self.flows)
                    } else {
                        Err(ReadError::Timeout { op })
                    }
                }
            }
        }
    }

    fn sent(card: &Card, op: u16) -> usize {
        card.asked.iter().filter(|a| **a == op).count()
    }

    #[test]
    fn a_flow_made_is_read_back_also_when_its_answer_never_came() {
        for (answers, busy) in [(true, 0), (false, 0), (false, 2)] {
            let mut card = Card {
                answers,
                busy,
                does: true,
                ..Card::default()
            };
            let made = create(&mut card, "card", &[1, 2]).unwrap();
            assert_eq!(made.flow, multicast(1), "{answers} {busy}");
            assert_eq!(sent(&card, flows::CREATE), 1);
        }
    }

    #[test]
    fn a_flow_that_is_not_there_after_a_missing_answer_is_said_so() {
        let mut card = Card::default();
        let why = create(&mut card, "card", &[1, 2]).unwrap_err();
        assert_eq!(
            why,
            "no answer from the device, and it lists no such flow: 0x2601: no reply within the wait"
        );
        // It answers nothing at all: whether it made the flow is open.
        let mut card = Card {
            busy: 9,
            ..Card::default()
        };
        let why = create(&mut card, "card", &[1, 2]).unwrap_err();
        assert!(why.starts_with("not confirmed"), "{why}");
        assert_eq!(sent(&card, flows::CREATE), 1);
        assert_eq!(sent(&card, flows::LIST), 1 + 3);
    }

    #[test]
    fn a_flow_deleted_is_gone_also_when_its_answer_never_came() {
        for (answers, does, busy) in [(true, true, 0), (false, true, 2), (false, false, 0)] {
            let mut card = Card {
                flows: vec![multicast(1)],
                answers,
                does,
                busy,
                asked: vec![flows::LIST],
            };
            let gone = delete(&mut card, 1);
            assert_eq!(gone, Ok(does), "{answers} {does} {busy}");
            assert_eq!(sent(&card, flows::DELETE), 1);
        }
        let mut card = Card {
            flows: vec![multicast(1)],
            busy: 9,
            asked: vec![flows::LIST],
            ..Card::default()
        };
        assert!(
            delete(&mut card, 1)
                .unwrap_err()
                .starts_with("not confirmed")
        );
    }
}
