//! Multicast flows on a device: a new one in the lowest free slot, and a
//! delete; each confirmed, read back and logged.

use std::sync::atomic::{AtomicBool, AtomicU16};

use dcontroller_api as api;
use dstack::arc::client::{REPLY_TIMEOUT, Udp};
use dstack::ctl::Requests;
use tracing::{info, warn};

use super::{Changes, now};
use crate::dante::{self, Shared};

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
        let run = || -> Result<(String, dstack::arc::flows::TxFlow), String> {
            use dstack::arc::flows;
            let mut udp = Udp::open(ip, device.arc, &seq, REPLY_TIMEOUT, &requests, &stop)
                .map_err(|e| format!("socket: {e}"))?;
            let before = flows::list_tx_flows(&mut udp).map_err(|e| format!("list before: {e}"))?;
            let slot = crate::flows::free_slot(&before);
            let listed = before
                .flows
                .iter()
                .map(crate::flows::text)
                .collect::<Vec<_>>()
                .join("; ");
            info!(device = %device.name, %slot, before = %listed, "multicast: sending");
            let made = flows::create_multicast(&mut udp, slot, &req.channels, flows::OPTIONS[0])
                .map_err(|e| format!("device: {e}"))?;
            // The group: the device names it only in the list.
            let after = flows::list_tx_flows(&mut udp).map_err(|e| format!("list back: {e}"))?;
            let flow = after
                .flows
                .into_iter()
                .find(|f| f.local_id == made.local_id && f.multicast())
                .ok_or_else(|| format!("created in slot {slot}, but the list does not show it"))?;
            Ok((listed, flow))
        };
        let result = match run() {
            Err(message) => api::ChangeResult {
                ok: false,
                message,
                channel: None,
            },
            Ok((before, flow)) => {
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
        use dstack::arc::flows;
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
        let result = match flows::delete_multicast(&mut udp, req.slot) {
            Err(e) => fail(format!("device: {e}")),
            Ok(()) => match flows::list_tx_flows(&mut udp) {
                Err(e) => fail(format!(
                    "the device accepted, but the list back failed: {e}"
                )),
                Ok(after) if after.flows.iter().any(|f| f.local_id == req.slot) => {
                    entry.name_after = Some(flow.clone());
                    fail(format!(
                        "the device accepted, but slot {} is still listed",
                        req.slot
                    ))
                }
                Ok(_) => {
                    entry.name_after = Some("gone".into());
                    api::ChangeResult {
                        ok: true,
                        message: format!("done, gone from the device's list: {flow}"),
                        channel: None,
                    }
                }
            },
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
