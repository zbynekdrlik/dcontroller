//! A subscription removed and set again in one go (#325): the only thing
//! that brings back a channel a hardware receiver keeps on "Unexpected
//! system failure". Both writes go out under the one lock every change
//! takes and over one connection, so no other change lands between them.

use std::sync::atomic::{AtomicBool, AtomicU16};
use std::time::Duration;

use dcontroller_api as api;
use dstack::arc::client::{REPLY_TIMEOUT, ReadError, Udp};
use dstack::arc::control::{self, Call};
use dstack::ctl::Requests;
use dstack::subscribe::SubStatus;
use tracing::{info, warn};

use super::{Changes, now, same, validate};
use crate::dante::{self, Shared};

/// How many times the removal, and then the new subscription, is sent when
/// the channel does not report it: a request is one datagram.
pub const SENDS: u32 = 3;
/// Between the removal and the new subscription: what brought
/// `ceiling-speakers-snv` back on 23.12.2026; shorter is not tried.
const GAP: Duration = Duration::from_secs(3);

/// How a renewal ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Renewed {
    /// The channel reports its subscription, set anew.
    Set,
    /// The channel works, or somebody patched it: it is left so (why).
    Left(String),
    /// The receiver did not answer the first read, nothing was sent (why).
    Unread(String),
    /// The channel keeps its subscription through the removal (why).
    Kept(String),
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

/// What a renewal sends over: the channel read, and the two writes.
struct Channel<'a, C> {
    c: &'a mut C,
    rx: u16,
    /// The channels as read last.
    last: Option<Vec<control::RxChannel>>,
}

impl<C: Call> Channel<'_, C> {
    /// The channel now; `None`: the device has no such channel.
    fn read(&mut self) -> Result<Option<control::RxChannel>, String> {
        let all = control::rx_channels(self.c).map_err(|e| format!("not read: {e}"))?;
        let one = all.iter().find(|r| r.channel == self.rx).cloned();
        self.last = Some(all);
        Ok(one)
    }

    /// Sends `write` until the channel reads as `done` says, at most
    /// [`SENDS`] times; the source it has then, or why it cannot be told.
    /// It ends at once on a source that is not `want`: somebody's patch.
    fn until(
        &mut self,
        want: &api::Source,
        done: impl Fn(&Option<api::Source>) -> bool,
        mut write: impl FnMut(&mut C) -> Result<(), ReadError>,
    ) -> Result<(Option<api::Source>, String), String> {
        let mut end = Err(String::new());
        for _ in 0..SENDS {
            let why = match write(self.c) {
                Ok(()) => "answered OK and does not report it".to_owned(),
                Err(e) => format!("not answered OK: {e}"),
            };
            end = self.read().map(|r| (r.as_ref().and_then(source_of), why));
            if let Ok((now, _)) = &end {
                let patched = now.is_some() && !same(now, &Some(want.clone()));
                if done(now) || patched {
                    break;
                }
            }
            warn!(rx = self.rx, ?end, "renewal: not taken yet");
        }
        end
    }

    fn renew(&mut self, want: &api::Source, owed: bool) -> Renewed {
        let wanted = Some(want.clone());
        let before = match self.read() {
            Ok(Some(r)) => r,
            Ok(None) => return Renewed::Left("no such channel".into()),
            Err(e) => return Renewed::Unread(e),
        };
        let has = source_of(&before);
        let patched = |now: &Option<api::Source>| now.is_some() && !same(now, &wanted);
        if same(&has, &wanted) && before.sub_status() == Some(SubStatus::SystemFail) {
            let rx = self.rx;
            match self.until(want, Option::is_none, |c| control::unsubscribe(c, rx)) {
                Ok((None, _)) => {}
                Ok((now, _)) if patched(&now) => return Renewed::Left("patched meanwhile".into()),
                Ok((_, why)) => return Renewed::Kept(why),
                // The removal may have been taken: the subscription goes out.
                Err(_) => {}
            }
            std::thread::sleep(GAP);
            if let Ok(Some(r)) = self.read()
                && patched(&source_of(&r))
            {
                return Renewed::Left("patched meanwhile".into());
            }
        } else if !(owed && has.is_none()) {
            return Renewed::Left("no longer stuck on this source".into());
        }
        let rx = self.rx;
        match self.until(
            want,
            |now| same(now, &wanted),
            |c| control::subscribe(c, rx, &want.channel, &want.device),
        ) {
            Ok((now, _)) if same(&now, &wanted) => Renewed::Set,
            Ok((now, _)) if patched(&now) => Renewed::Left("patched meanwhile".into()),
            Ok((_, why)) | Err(why) => Renewed::Empty(why),
        }
    }
}

impl Changes {
    /// Renews the subscription of RX `rx` (`label`) of `device` to `want`:
    /// it is removed and set again while the channel reads `want` on
    /// "Unexpected system failure", or only set when an earlier renewal left
    /// it empty (`owed`) and it still is. Anything else is somebody's change
    /// or a channel that works, and nothing is sent. It is logged as one
    /// change with `why`; an `owed` one that is not taken again is in the
    /// journal only: the entry of its removal stands.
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
            return Renewed::Unread(format!("{device} is not listed"));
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
            Ok(mut udp) => {
                let mut c = Channel {
                    c: &mut udp,
                    rx,
                    last: None,
                };
                (c.renew(want, owed), c.last)
            }
            Err(e) => (Renewed::Unread(format!("socket: {e}")), None),
        };
        info!(%user, %device, rx, ?want, owed, ?end, "renewal: done");
        let (ok, message) = match &end {
            Renewed::Set => (true, format!("{why}: removed and set again")),
            Renewed::Kept(e) => (false, format!("{why}: the removal was not taken ({e})")),
            Renewed::Empty(e) => (
                false,
                format!("{why}: removed, not set again yet ({e}); it is sent again"),
            ),
            // Its read is not shown: the periodic read finds a change made
            // elsewhere by comparing with what is shown, and logs it.
            Renewed::Left(_) | Renewed::Unread(_) => return end,
        };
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
        if owed && !ok {
            return end;
        }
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
