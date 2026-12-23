//! A subscription removed and set again in one go (#325): the only thing
//! that brings back a channel a hardware receiver keeps on "Unexpected
//! system failure". Both writes go out under the one lock every change
//! takes and over one connection, so no other change lands between them.

use std::sync::atomic::{AtomicBool, AtomicU16};

use dcontroller_api as api;
use dstack::arc::client::{REPLY_TIMEOUT, Udp};
use dstack::arc::control::{self, Call};
use dstack::ctl::Requests;
use dstack::subscribe::SubStatus;
use tracing::{info, warn};

use super::{Changes, now, same, validate};
use crate::dante::{self, Shared};

/// How many times the new subscription is sent when the channel does not
/// report it.
pub const SETS: u32 = 3;

/// How a renewal ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Renewed {
    /// The channel reports its subscription, set anew.
    Set,
    /// Nothing was sent (why).
    Left(String),
    /// The channel does not report its subscription (why): it may be left
    /// without one.
    Empty(String),
}

fn source_of(r: &control::RxChannel) -> Option<api::Source> {
    Some(api::Source {
        channel: r.tx_channel.clone()?,
        device: r.tx_device.clone()?,
    })
}

/// Renews channel `rx`'s subscription to `want` over `c`: it is removed and
/// set again while it reads `want` on "Unexpected system failure", or only
/// set when an earlier renewal left it empty (`owed`) and it still is.
/// Anything else is somebody's change or a channel that works: nothing is
/// sent. The channels as read last come with it.
pub fn renew(
    c: &mut impl Call,
    rx: u16,
    want: &api::Source,
    owed: bool,
) -> (Renewed, Option<Vec<control::RxChannel>>) {
    let find = |all: &[control::RxChannel]| all.iter().find(|r| r.channel == rx).cloned();
    let before = match control::rx_channels(c) {
        Ok(b) => b,
        // One that is owed stays so: nothing says its channel is not empty.
        Err(e) if owed => return (Renewed::Empty(format!("read before: {e}")), None),
        Err(e) => return (Renewed::Left(format!("read before: {e}")), None),
    };
    let Some(ch) = find(&before) else {
        return (Renewed::Left("no such channel".into()), Some(before));
    };
    let has = source_of(&ch);
    if owed && has.is_none() {
        // Removed by an earlier renewal; only the second half is left.
    } else if same(&has, &Some(want.clone())) && ch.sub_status() == Some(SubStatus::SystemFail) {
        // A lost or refused answer does not matter: the subscription goes
        // out next either way, and it is the one the channel had.
        if let Err(e) = control::unsubscribe(c, rx) {
            warn!(rx, error = %e, "renewal: the removal was not answered OK");
        }
    } else {
        return (
            Renewed::Left("no longer stuck on this source".into()),
            Some(before),
        );
    }
    let mut why = String::new();
    let mut last = None;
    for _ in 0..SETS {
        let sent = control::subscribe(c, rx, &want.channel, &want.device);
        match control::rx_channels(c) {
            Ok(after) => {
                let ok = find(&after).is_some_and(|r| same(&source_of(&r), &Some(want.clone())));
                last = Some(after);
                if ok {
                    return (Renewed::Set, last);
                }
                why = match sent {
                    Err(e) => format!("device refused: {e}"),
                    Ok(()) => "the device answered OK but reports no subscription".into(),
                };
            }
            Err(e) => why = format!("read back: {e}"),
        }
        warn!(rx, %why, "renewal: not set yet");
    }
    (Renewed::Empty(why), last)
}

impl Changes {
    /// Renews the subscription of RX `rx` (`label`) of `device` to `want`,
    /// see [`renew`], and logs it as one change with `why`. An `owed` one
    /// that is not taken again is in the journal only: the entry of its
    /// removal stands.
    #[allow(clippy::too_many_arguments)]
    pub fn renew(
        &self,
        dante: &Shared,
        user: &str,
        (device, rx, label): (&str, u16, &str),
        want: &api::Source,
        owed: bool,
        why: &str,
    ) -> Renewed {
        let _one = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let req = api::SubscriptionChange {
            rx_device: device.to_owned(),
            rx_channel: rx,
            source: Some(want.clone()),
        };
        if let Err(e) = validate(&req) {
            return Renewed::Left(e);
        }
        let target = dante::State::target(&dante.read().unwrap_or_else(|e| e.into_inner()), device);
        let Some((ip, listed)) = target else {
            return Renewed::Left(format!("{device} is not listed"));
        };
        // Our own change: a read begun before it must not log it back as foreign.
        dante
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .own_change(&listed);
        let seq = AtomicU16::new(1);
        let requests = Requests::default();
        let stop = AtomicBool::new(false);
        let (end, read) = match Udp::open(ip, listed.arc, &seq, REPLY_TIMEOUT, &requests, &stop) {
            Ok(mut udp) => renew(&mut udp, rx, want, owed),
            Err(e) if owed => (Renewed::Empty(format!("socket: {e}")), None),
            Err(e) => (Renewed::Left(format!("socket: {e}")), None),
        };
        info!(%user, %device, rx, ?want, owed, ?end, "renewal: done");
        let after = read.as_deref().and_then(|all| {
            let r = all.iter().find(|r| r.channel == rx)?;
            source_of(r)
        });
        if let Some(all) = read {
            dante
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .set_rx(&listed, dante::rx_view(&all));
        }
        let (ok, message) = match &end {
            Renewed::Set => (true, format!("{why}: removed and set again")),
            Renewed::Empty(e) if !owed => (
                false,
                format!("{why}: removed, not set again yet ({e}); it is sent again"),
            ),
            _ => return end,
        };
        let entry = api::ChangeEntry {
            at: now(),
            user: user.to_owned(),
            kind: "subscription".into(),
            rx_device: listed.name.clone(),
            rx_channel: rx,
            rx_label: label.to_owned(),
            before: (!owed).then(|| want.clone()),
            requested: Some(want.clone()),
            after,
            ok,
            message,
            ..api::ChangeEntry::default()
        };
        self.log_made(&entry);
        end
    }
}
