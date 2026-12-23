//! The writes to a Dante device: subscriptions, renames and settings
//! (latency, sample rate, encoding). Each one is asked for by a user who
//! confirmed it on the page, runs one at a time, is read back from the
//! device and logged (who, when, what, the value before, asked for and
//! after) to the journal and to the changes log the page lists.

use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Write};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU16};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use dcontroller_api as api;
use dstack::arc::client::{REPLY_TIMEOUT, ReadError, Udp, read_directory};
use dstack::arc::control::{self, WriteError};
use dstack::ctl::Requests;
use dstack::device::{valid_channel_name, valid_device_name};
use dstack::discover::Device;
use dstack::info::client as info_client;
use tracing::{info, warn};

use crate::dante::{self, Shared};

mod multicast;
pub mod recase;
pub mod renew;

/// How many entries of each kind (status, and everything else)
/// `GET /api/changes` lists.
pub const LIST: usize = 200;

/// The changes log (JSON lines) and the lock that runs changes one at a time.
#[derive(Debug)]
pub struct Changes {
    path: PathBuf,
    lock: Mutex<()>,
}

/// The same subscription, names compared case aside (as Dante does).
pub fn same(a: &Option<api::Source>, b: &Option<api::Source>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.channel.eq_ignore_ascii_case(&b.channel) && a.device.eq_ignore_ascii_case(&b.device)
        }
        _ => false,
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Checks a change before anything is sent: channel from 1, names Dante accepts.
pub fn validate(req: &api::SubscriptionChange) -> Result<(), String> {
    if req.rx_channel == 0 {
        return Err("RX channel numbers start at 1".into());
    }
    if let Some(s) = &req.source {
        if !valid_channel_name(&s.channel) {
            return Err(format!("not a Dante channel name: {:?}", s.channel));
        }
        if !valid_device_name(&s.device) {
            return Err(format!("not a Dante device name: {:?}", s.device));
        }
    }
    Ok(())
}

impl Changes {
    pub fn new(path: PathBuf) -> Self {
        Changes {
            path,
            lock: Mutex::new(()),
        }
    }

    /// The log, newest first: the last [`LIST`] status entries (what devices
    /// did) and the last [`LIST`] of everything else (the changes people
    /// made), each kind with its own room, so a flapping connection cannot
    /// push the changes out (#123). A line that does not parse is skipped
    /// and logged.
    pub fn list(&self) -> Result<Vec<api::ChangeEntry>, String> {
        let f = match std::fs::File::open(&self.path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(format!("read {}: {e}", self.path.display())),
        };
        let mut out = Vec::new();
        for (n, line) in BufReader::new(f).lines().enumerate() {
            let line = line.map_err(|e| format!("read {}: {e}", self.path.display()))?;
            match serde_json::from_str::<api::ChangeEntry>(&line) {
                Ok(e) => out.push(e),
                Err(e) => {
                    warn!(path = %self.path.display(), line = n + 1, error = %e, "changes log: line skipped")
                }
            }
        }
        out.reverse();
        let (mut status, mut made) = (0usize, 0usize);
        out.retain(|e| {
            let n = if e.kind == dante::STATUS {
                &mut status
            } else {
                &mut made
            };
            *n += 1;
            *n <= LIST
        });
        Ok(out)
    }

    /// Logs changes seen on the network (made outside dcontroller).
    pub fn log_detected(&self, entries: &[api::ChangeEntry]) {
        for e in entries {
            info!(device = %e.rx_device, kind = %e.kind, what = %e.what, channel = e.rx_channel,
                before = ?e.name_before.as_ref().or(e.before.as_ref().map(|s| &s.channel)),
                after = ?e.name_after.as_ref().or(e.after.as_ref().map(|s| &s.channel)),
                "change: seen on the network");
            if let Err(err) = self.append(e) {
                warn!(error = %err, "changes log: entry not written (it is in the journal above)");
            }
        }
    }

    /// Logs a change made here that no device took part in (a device's
    /// place on the Map, #122).
    pub fn log_made(&self, e: &api::ChangeEntry) {
        info!(user = %e.user, device = %e.rx_device, kind = %e.kind, before = ?e.name_before,
            asked = ?e.name_asked, ok = e.ok, message = %e.message, "change: made");
        if let Err(err) = self.append(e) {
            warn!(error = %err, "changes log: entry not written (it is in the journal above)");
        }
    }

    fn append(&self, e: &api::ChangeEntry) -> Result<(), String> {
        let line = serde_json::to_string(e).map_err(|e| e.to_string())?;
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .map_err(|e| format!("open {}: {e}", self.path.display()))?;
        // One write: two services' saves log at the same time (#252).
        f.write_all(format!("{line}\n").as_bytes())
            .map_err(|e| format!("write {}: {e}", self.path.display()))
    }

    /// Runs one confirmed change by `user`: reads the channel, sends the
    /// subscription or its removal, reads it back, updates the shown state
    /// and logs it. Blocking (network); one change at a time.
    pub fn apply(
        &self,
        dante: &Shared,
        user: &str,
        req: &api::SubscriptionChange,
    ) -> api::ChangeResult {
        let target = dante::State::target(
            &dante.read().unwrap_or_else(|e| e.into_inner()),
            &req.rx_device,
        );
        self.apply_to(dante, user, req, target).result
    }

    /// As [`Changes::apply`], sent only while the channel's source read
    /// just before it is still `expect` (device and channel, case aside)
    /// and before `deadline`: a re-route of a renamed device's receivers
    /// (#217) never overwrites a re-patch made since its plan, nor sends
    /// after the far bridge stopped waiting (a setting write may hold this
    /// path's lock for seconds). Otherwise nothing is sent (logged).
    pub fn apply_expecting(
        &self,
        dante: &Shared,
        user: &str,
        req: &api::SubscriptionChange,
        expect: &api::Source,
        deadline: Option<Instant>,
    ) -> api::ChangeResult {
        let target = dante::State::target(
            &dante.read().unwrap_or_else(|e| e.into_inner()),
            &req.rx_device,
        );
        self.apply_checked(dante, user, req, target, Some((expect, deadline)))
            .result
    }

    /// As [`Changes::apply`], sent to the receiver's ARC at `target` (as
    /// listed when the caller looked it up; `None`: not listed). A carried
    /// rename (#164) keeps its targets while discovery may list a renamed
    /// device under either name.
    pub(crate) fn apply_to(
        &self,
        dante: &Shared,
        user: &str,
        req: &api::SubscriptionChange,
        target: Option<(Ipv4Addr, Device)>,
    ) -> Subscribed {
        self.apply_checked(dante, user, req, target, None)
    }

    /// [`Changes::apply_to`], refused before sending when `expect` is given
    /// ([`may_send`]: the source the channel must still have, and the time
    /// to send by).
    fn apply_checked(
        &self,
        dante: &Shared,
        user: &str,
        req: &api::SubscriptionChange,
        target: Option<(Ipv4Addr, Device)>,
        expect: Option<(&api::Source, Option<Instant>)>,
    ) -> Subscribed {
        let _one = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        info!(%user, rx_device = %req.rx_device, rx_channel = req.rx_channel,
            source = ?req.source, "change: asked");
        if let Err(message) = validate(req) {
            warn!(%user, %message, "change: refused before sending");
            return Subscribed::failed(message, true);
        }
        let Some((ip, device)) = target else {
            let message = format!(
                "{} is not listed (discovery off or device gone)",
                req.rx_device
            );
            warn!(%user, %message, "change: refused before sending");
            return Subscribed::failed(message, false);
        };
        // Our own change: a read begun before it must not log it back as foreign.
        dante
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .own_change(&device);
        let seq = AtomicU16::new(1);
        let requests = Requests::default();
        let stop = AtomicBool::new(false);
        let find =
            |rx: &[control::RxChannel]| rx.iter().find(|r| r.channel == req.rx_channel).cloned();
        let source_of = |r: &control::RxChannel| match (&r.tx_channel, &r.tx_device) {
            (Some(c), Some(d)) => Some(api::Source {
                channel: c.clone(),
                device: d.clone(),
            }),
            _ => None,
        };
        let run = || -> Result<ChannelRead, (String, bool)> {
            let mut udp = Udp::open(ip, device.arc, &seq, REPLY_TIMEOUT, &requests, &stop)
                .map_err(|e| (format!("socket: {e}"), false))?;
            let before =
                control::rx_channels(&mut udp).map_err(|e| (format!("read before: {e}"), false))?;
            let ch = find(&before).ok_or_else(|| {
                let why = format!("{} has no RX channel {}", device.name, req.rx_channel);
                (why, true)
            })?;
            if let Some((want, deadline)) = expect {
                may_send(
                    req.rx_channel,
                    source_of(&ch).as_ref(),
                    want,
                    deadline,
                    Instant::now(),
                )
                .map_err(|why| (why, true))?;
            }
            let sent = match &req.source {
                Some(s) => control::subscribe(&mut udp, req.rx_channel, &s.channel, &s.device),
                None => control::unsubscribe(&mut udp, req.rx_channel),
            };
            let after =
                control::rx_channels(&mut udp).map_err(|e| (format!("read back: {e}"), false))?;
            Ok((ch, after, sent.err()))
        };
        let (entry, sent) = match run() {
            Err((message, answered)) => {
                warn!(%user, device = %device.name, rx_channel = req.rx_channel, %message, "change: failed");
                let entry = api::ChangeEntry {
                    at: now(),
                    user: user.to_owned(),
                    kind: "subscription".into(),
                    rx_device: device.name.clone(),
                    rx_channel: req.rx_channel,
                    rx_label: String::new(),
                    before: None,
                    requested: req.source.clone(),
                    after: None,
                    ok: false,
                    message: message.clone(),
                    ..api::ChangeEntry::default()
                };
                (entry, Subscribed::failed(message, answered))
            }
            Ok((before, after, send_error)) => {
                let now_ch = find(&after);
                let after_src = now_ch.as_ref().and_then(source_of);
                let ok = send_error.is_none() && now_ch.is_some() && same(&after_src, &req.source);
                let message = match (&send_error, ok) {
                    (Some(e), _) => format!("device refused: {e}"),
                    (None, true) => "done, read back from the device".into(),
                    (None, false) => format!(
                        "the device answered OK but reports {} now",
                        after_src.as_ref().map_or("no subscription".into(), |s| {
                            // Numbered as on the page (#176).
                            let tx = dante
                                .read()
                                .unwrap_or_else(|e| e.into_inner())
                                .channels(&s.device)
                                .map(|c| c.tx);
                            api::chan::source_in(tx.as_deref(), s)
                        })
                    ),
                };
                let shown = dante::rx_view(&after);
                let channel = shown.iter().find(|r| r.channel == req.rx_channel).cloned();
                dante
                    .write()
                    .unwrap_or_else(|e| e.into_inner())
                    .set_rx(&device, shown);
                let entry = api::ChangeEntry {
                    at: now(),
                    user: user.to_owned(),
                    kind: "subscription".into(),
                    rx_device: device.name.clone(),
                    rx_channel: req.rx_channel,
                    rx_label: before.label.clone(),
                    before: source_of(&before),
                    requested: req.source.clone(),
                    after: after_src,
                    ok,
                    message: message.clone(),
                    ..api::ChangeEntry::default()
                };
                let result = api::ChangeResult {
                    ok,
                    message,
                    channel,
                };
                let answered = answered(send_error.as_ref());
                (entry, Subscribed { result, answered })
            }
        };
        info!(%user, rx_device = %entry.rx_device, rx_channel = entry.rx_channel, rx_label = %entry.rx_label,
            before = ?entry.before, requested = ?entry.requested, after = ?entry.after,
            ok = entry.ok, message = %entry.message, "change: done");
        if let Err(e) = self.append(&entry) {
            warn!(error = %e, "changes log: entry not written (it is in the journal above)");
        }
        sent
    }
}

/// A subscription change's reads: the channel before, every channel after,
/// and the change's error if any.
type ChannelRead = (
    control::RxChannel,
    Vec<control::RxChannel>,
    Option<ReadError>,
);

/// Whether the device answered a request that ended with `error`: a refusal
/// is an answer, silence is none.
fn answered(error: Option<&ReadError>) -> bool {
    !matches!(
        error,
        Some(ReadError::Timeout { .. } | ReadError::Io { .. } | ReadError::Stopped)
    )
}

/// One subscription change as it went.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Subscribed {
    pub result: api::ChangeResult,
    /// The receiver answered everything it was asked, also when it refused
    /// the change. `false`: a reply was lost, or it is off; the change may
    /// be there all the same.
    pub answered: bool,
}

impl Subscribed {
    /// Not done, and no channel read back.
    fn failed(message: String, answered: bool) -> Self {
        Subscribed {
            result: api::ChangeResult {
                ok: false,
                message,
                channel: None,
            },
            answered,
        }
    }
}

/// A rename's reads: the name before, after, and the device's refusal if any.
type NamesRead = (Option<String>, Option<String>, Option<String>);

/// One rename as it went.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sent {
    pub result: api::ChangeResult,
    /// The name or label read just before it (`None`: refused before
    /// sending, or not read).
    pub before: Option<String>,
    /// The one read back after it (`None`: as above).
    pub back: Option<String>,
    /// The device answered it OK (it may still report another name).
    pub answered: bool,
}

/// Checks a rename before anything is sent: channel from 1, a name Dante accepts.
pub fn validate_rename(req: &api::Rename) -> Result<(), String> {
    match (req.target, &req.name) {
        (api::RenameTarget::Tx(0) | api::RenameTarget::Rx(0), _) => {
            Err("channel numbers start at 1".into())
        }
        (api::RenameTarget::Device, None) => Err("a device needs a name".into()),
        (api::RenameTarget::Device, Some(n)) if !valid_device_name(n) => Err(format!(
            "not a Dante device name: {n:?} (1 to 31 of A-Z a-z 0-9 and -, no - at either end)"
        )),
        (_, Some(n))
            if !matches!(req.target, api::RenameTarget::Device) && !valid_channel_name(n) =>
        {
            Err(format!(
                "not a Dante channel name: {n:?} (1 to 31 characters, none of = . @)"
            ))
        }
        _ => Ok(()),
    }
}

impl Changes {
    /// Runs one confirmed rename by `user`: reads the name, sends the new
    /// one, reads it back, logs it and makes the device due for a fresh read.
    pub fn rename(&self, dante: &Shared, user: &str, req: &api::Rename) -> api::ChangeResult {
        self.rename_read(dante, user, req).0
    }

    /// As [`Changes::rename`], with the name or label read back after it
    /// (`None`: refused before sending, or not read).
    pub fn rename_read(
        &self,
        dante: &Shared,
        user: &str,
        req: &api::Rename,
    ) -> (api::ChangeResult, Option<String>) {
        if matches!(req.target, api::RenameTarget::Device) {
            // A bare device rename leaves every receiver of it unresolved (#164).
            let message = format!(
                "a device is renamed with its subscriptions, scenes and place carried along: \
                 POST /api/rename/device/plan, then /api/rename/device ({})",
                req.device
            );
            warn!(%user, device = %req.device, %message, "rename: refused before sending");
            let r = api::ChangeResult {
                ok: false,
                message,
                channel: None,
            };
            return (r, None);
        }
        if let (api::RenameTarget::Tx(c), Some(name)) = (req.target, &req.name) {
            // A bare TX label rename leaves its receivers and scene rows on
            // the old label (#164); only a reset to the default (which only
            // the device knows) is sent bare.
            let message = format!(
                "a TX label is renamed with its subscriptions and scene rows carried along: \
                 POST /api/rename/channel/plan, then /api/rename/channel ({} TX {c} to {name:?})",
                req.device
            );
            warn!(%user, device = %req.device, channel = c, %message, "rename: refused before sending");
            let r = api::ChangeResult {
                ok: false,
                message,
                channel: None,
            };
            return (r, None);
        }
        let target = dante::State::target(
            &dante.read().unwrap_or_else(|e| e.into_inner()),
            &req.device,
        );
        let one = |name: Option<&str>| {
            let req = api::Rename {
                name: name.map(str::to_owned),
                ..req.clone()
            };
            self.rename_to(dante, user, &req, target.clone())
        };
        let sent = match req.name.as_deref() {
            // An RX label here (above: no device, no new TX label).
            Some(to) => {
                let labels = || match &target {
                    Some((ip, d)) => dante::read_labels_at(*ip, d).map(dante::all_labels),
                    None => Err("not listed".into()),
                };
                recase::rename(&mut (), to, |(), n| one(Some(n)), |()| labels()).sent
            }
            None => one(None),
        };
        (sent.result, sent.back)
    }

    /// As [`Changes::rename`], sent to the device's ARC at `target` (as
    /// listed when the caller looked it up; `None`: not listed); also a
    /// device rename, which only the carried rename asks for (#164).
    pub(crate) fn rename_to(
        &self,
        dante: &Shared,
        user: &str,
        req: &api::Rename,
        target: Option<(Ipv4Addr, Device)>,
    ) -> Sent {
        let _one = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        info!(%user, device = %req.device, target = ?req.target, name = ?req.name, "rename: asked");
        let refuse = |message: String| {
            warn!(%user, %message, "rename: refused before sending");
            Sent {
                result: api::ChangeResult {
                    ok: false,
                    message,
                    channel: None,
                },
                ..Sent::default()
            }
        };
        if let Err(m) = validate_rename(req) {
            return refuse(m);
        }
        let Some((ip, device)) = target else {
            return refuse(format!(
                "{} is not listed (discovery off or device gone)",
                req.device
            ));
        };
        // Our own change: a read begun before it must not log it back as foreign.
        dante
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .own_change(&device);
        let seq = AtomicU16::new(1);
        let requests = Requests::default();
        let stop = AtomicBool::new(false);
        let (what, channel) = match req.target {
            api::RenameTarget::Tx(c) => ("tx", c),
            api::RenameTarget::Rx(c) => ("rx", c),
            api::RenameTarget::Device => ("device", 0),
        };
        let read = |udp: &mut Udp<'_>| -> Result<Option<String>, String> {
            match req.target {
                api::RenameTarget::Device => control::device_name(udp)
                    .map(Some)
                    .map_err(|e| e.to_string()),
                api::RenameTarget::Tx(c) => control::labels(udp)
                    .map(|l| l.get(control::Dir::Tx, c).map(str::to_owned))
                    .map_err(|e| e.to_string()),
                api::RenameTarget::Rx(c) => control::labels(udp)
                    .map(|l| l.get(control::Dir::Rx, c).map(str::to_owned))
                    .map_err(|e| e.to_string()),
            }
        };
        let run = || -> Result<NamesRead, String> {
            let mut udp = Udp::open(ip, device.arc, &seq, REPLY_TIMEOUT, &requests, &stop)
                .map_err(|e| format!("socket: {e}"))?;
            let before = read(&mut udp).map_err(|e| format!("read before: {e}"))?;
            if before.is_none() {
                return Err(format!("{} has no {what} channel {channel}", device.name));
            }
            let sent = match req.target {
                api::RenameTarget::Device => {
                    control::rename_device(&mut udp, req.name.as_deref().unwrap_or_default())
                }
                api::RenameTarget::Tx(c) => {
                    control::rename_channel(&mut udp, control::Dir::Tx, c, req.name.as_deref())
                }
                api::RenameTarget::Rx(c) => {
                    control::rename_channel(&mut udp, control::Dir::Rx, c, req.name.as_deref())
                }
            };
            let send_error = sent.err().map(|e| format!("device refused: {e}"));
            let after = read(&mut udp).map_err(|e| format!("read back: {e}"))?;
            Ok((before, after, send_error))
        };
        let mut entry = api::ChangeEntry {
            at: now(),
            user: user.to_owned(),
            kind: "rename".into(),
            what: what.into(),
            rx_device: device.name.clone(),
            rx_channel: channel,
            name_asked: req.name.clone(),
            ..api::ChangeEntry::default()
        };
        let mut sent = Sent::default();
        sent.result = match run() {
            Err(message) => api::ChangeResult {
                ok: false,
                message,
                channel: None,
            },
            Ok((before, after, send_error)) => {
                sent.before.clone_from(&before);
                sent.back.clone_from(&after);
                sent.answered = send_error.is_none();
                entry.rx_label = before.clone().unwrap_or_default();
                entry.name_before = before;
                entry.name_after = after.clone();
                // A reset asks for the default, which only the device knows: done when it took it.
                let ok = send_error.is_none()
                    && match &req.name {
                        Some(n) => after.as_deref() == Some(n.as_str()),
                        None => after.is_some(),
                    };
                if let (true, api::RenameTarget::Device, Some(new)) = (ok, &req.target, &after) {
                    // The name it had (a carried rename's way back starts from the new one).
                    let old = entry.name_before.as_deref().unwrap_or(&device.name);
                    dante
                        .write()
                        .unwrap_or_else(|e| e.into_inner())
                        .own_rename(old, new);
                }
                let message = match (&send_error, ok) {
                    (Some(e), _) => e.clone(),
                    (None, true) => format!(
                        "done, read back from the device: {}",
                        after.as_deref().unwrap_or_default()
                    ),
                    (None, false) => format!(
                        "the device answered OK but reports {:?} now",
                        after.as_deref().unwrap_or_default()
                    ),
                };
                api::ChangeResult {
                    ok,
                    message,
                    channel: None,
                }
            }
        };
        entry.ok = sent.result.ok;
        entry.message = sent.result.message.clone();
        // Show the new names at once: a fresh read of the device's channels.
        let fresh = Udp::open(ip, device.arc, &seq, REPLY_TIMEOUT, &requests, &stop)
            .map_err(|e| format!("socket: {e}"))
            .and_then(|mut udp| {
                dante::read_device(&mut udp, &device.name).map_err(|e| e.to_string())
            });
        {
            let mut st = dante.write().unwrap_or_else(|e| e.into_inner());
            match fresh {
                Ok(ch) => st.record(&device, Ok(ch), std::time::Instant::now(), now()),
                Err(e) => {
                    warn!(device = %device.name, error = %e, "rename: fresh read failed, read again soon");
                    st.mark_due(&device);
                }
            }
        }
        info!(%user, device = %entry.rx_device, what = %entry.what, channel = entry.rx_channel,
            before = ?entry.name_before, asked = ?entry.name_asked, after = ?entry.name_after,
            ok = entry.ok, message = %entry.message, "rename: done");
        if let Err(e) = self.append(&entry) {
            warn!(error = %e, "changes log: entry not written (it is in the journal above)");
        }
        sent
    }
}

/// How long a sample-rate or encoding write waits to read its value back.
const WRITE_WAIT: Duration = Duration::from_secs(5);
/// How often an encoding write reads the device's channels again.
const ENCODING_POLL: Duration = Duration::from_millis(500);
/// The encodings Dante devices offer.
pub const ENCODINGS: [u32; 3] = [16, 24, 32];

/// A setting's value as the log and the page write it.
pub fn setting_text(s: api::Setting) -> String {
    match s {
        api::Setting::LatencyUs(us) => format!("{:.2} ms", f64::from(us) / 1000.0),
        api::Setting::SampleRateHz(hz) => format!("{hz} Hz"),
        api::Setting::EncodingBits(b) => format!("{b} bit"),
    }
}

/// Checks a setting before anything is sent, against what the device last
/// reported: a latency within its range, a rate it lists, a Dante encoding.
pub fn validate_setting(
    s: api::Setting,
    settings: Option<&api::Settings>,
    info: Option<&api::Info>,
) -> Result<(), String> {
    match s {
        api::Setting::LatencyUs(us) => {
            let range = settings.and_then(|s| s.latency_min_us.zip(s.latency_max_us));
            match range {
                Some((lo, hi)) if (lo..=hi).contains(&us) => Ok(()),
                Some((lo, hi)) => Err(format!(
                    "{} is outside the device's latency range {} to {}",
                    setting_text(s),
                    setting_text(api::Setting::LatencyUs(lo)),
                    setting_text(api::Setting::LatencyUs(hi))
                )),
                None => Err("the device reports no latency range".into()),
            }
        }
        api::Setting::SampleRateHz(hz) => {
            let rates = info.map(|i| i.sample_rates.as_slice()).unwrap_or_default();
            if rates.contains(&hz) {
                Ok(())
            } else if rates.is_empty() {
                Err("the device lists no sample rates".into())
            } else {
                Err(format!(
                    "{hz} Hz is not one of the device's rates {rates:?}"
                ))
            }
        }
        api::Setting::EncodingBits(b) if ENCODINGS.contains(&b) => Ok(()),
        api::Setting::EncodingBits(b) => Err(format!("{b} bit is not a Dante encoding")),
    }
}

/// The message for a latency write's outcome: ok and text.
pub fn latency_outcome(asked_us: u32, r: &Result<control::Settings, WriteError>) -> (bool, String) {
    let ms = |ns: u32| setting_text(api::Setting::LatencyUs(ns / 1000));
    match r {
        Ok(after) => (
            true,
            format!(
                "done, read back from the device: latency {}",
                after.latency_configured_ns.map_or("?".into(), ms)
            ),
        ),
        Err(WriteError::OthersChanged(keys)) => (
            false,
            format!(
                "WARNING: other settings changed with the latency, check the device: {}",
                keys.iter()
                    .map(|(k, b, a)| format!("key 0x{k:04x} {b:?} -> {a:?}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        ),
        Err(WriteError::NotConfirmed { read, .. }) => (
            false,
            format!(
                "the device answered but reports latency {} (asked {})",
                read.map_or("none".into(), ms),
                setting_text(api::Setting::LatencyUs(asked_us))
            ),
        ),
        Err(WriteError::Read(e)) => (false, format!("not confirmed: {e}")),
    }
}

/// After a latency write the device reads back: what its receive flows
/// (latency of each, µs) say when some still run at another latency.
pub fn flows_note(asked_us: u32, flows_us: &[u32]) -> Option<String> {
    let mut other: Vec<u32> = flows_us
        .iter()
        .copied()
        .filter(|l| *l != asked_us)
        .collect();
    if other.is_empty() {
        return None;
    }
    let n = other.len();
    other.sort_unstable();
    other.dedup();
    Some(format!(
        "but {n} of its {} receive flows still run at {}",
        flows_us.len(),
        other
            .iter()
            .map(|l| setting_text(api::Setting::LatencyUs(*l)))
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

/// The message for a sample-rate write's outcome: ok and text.
pub fn rate_outcome(
    asked: u32,
    r: &Result<info_client::SampleRate, info_client::InfoError>,
) -> (bool, String) {
    match r {
        Ok(s) if s.current == asked => (true, format!("done, the device runs at {asked} Hz")),
        Ok(s) if s.pending == Some(asked) => (
            true,
            format!(
                "set to {asked} Hz, applies at the device's next start (runs at {} Hz now)",
                s.current
            ),
        ),
        Ok(s) => (false, format!("the device reports {} Hz", s.current)),
        Err(e) => (false, format!("not confirmed: {e}")),
    }
}

impl Changes {
    /// Runs one confirmed setting by `user`: checks it against the device's
    /// last read, reads the value before, writes it, reads it back, logs it
    /// and makes the device due for a fresh read (its info included).
    pub fn setting(
        &self,
        dante: &Shared,
        user: &str,
        req: &api::SettingChange,
    ) -> api::ChangeResult {
        let _one = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        info!(%user, device = %req.device, setting = ?req.setting, "setting: asked");
        let refuse = |message: String| {
            warn!(%user, %message, "setting: refused before sending");
            api::ChangeResult {
                ok: false,
                message,
                channel: None,
            }
        };
        let (target, (settings, info)) = {
            let st = dante.read().unwrap_or_else(|e| e.into_inner());
            (st.target(&req.device), st.known(&req.device))
        };
        let Some((ip, device)) = target else {
            return refuse(format!(
                "{} is not listed (discovery off or device gone)",
                req.device
            ));
        };
        // Our own change: a read begun before it must not log it back as foreign.
        dante
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .own_change(&device);
        if let Err(m) = validate_setting(req.setting, settings.as_ref(), info.as_ref()) {
            return refuse(m);
        }
        let seq = AtomicU16::new(1);
        let requests = Requests::default();
        let stop = AtomicBool::new(false);
        let dev_ip = *device.arc.ip();
        let open = || {
            Udp::open(ip, device.arc, &seq, REPLY_TIMEOUT, &requests, &stop)
                .map_err(|e| format!("socket: {e}"))
        };
        // (before, after, ok, message); before/after as text.
        let run = || -> Result<(Option<String>, Option<String>, bool, String), String> {
            match req.setting {
                api::Setting::LatencyUs(us) => {
                    let mut udp = open()?;
                    let ms = |s: &control::Settings| {
                        s.latency_configured_ns
                            .map(|ns| setting_text(api::Setting::LatencyUs(ns / 1000)))
                    };
                    let before =
                        control::settings(&mut udp).map_err(|e| format!("read before: {e}"))?;
                    let r = control::set_latency(&mut udp, us.saturating_mul(1000));
                    let after = match &r {
                        Ok(a) => ms(a),
                        Err(_) => control::settings(&mut udp).ok().as_ref().and_then(ms),
                    };
                    let (mut ok, mut message) = latency_outcome(us, &r);
                    if ok {
                        // The device setting is not the latency its running
                        // flows use: wait for them, and say when they keep
                        // another one.
                        let flows_us = |udp: &mut Udp<'_>| {
                            control::rx_flows(udp).map(|f| {
                                f.iter()
                                    .filter(|f| !f.channels.is_empty())
                                    .map(|f| f.latency_ns / 1000)
                                    .collect::<Vec<u32>>()
                            })
                        };
                        let end = Instant::now() + WRITE_WAIT;
                        let mut note = None;
                        loop {
                            match flows_us(&mut udp) {
                                Ok(f) => note = flows_note(us, &f),
                                Err(e) => {
                                    warn!(device = %device.name, error = %e, "setting: RX flows not read after the latency write");
                                }
                            }
                            if note.is_none() || Instant::now() >= end {
                                break;
                            }
                            std::thread::sleep(ENCODING_POLL);
                        }
                        if let Some(n) = note {
                            ok = false;
                            message = format!("{message}, {n}");
                        }
                    }
                    Ok((ms(&before), after, ok, message))
                }
                api::Setting::SampleRateHz(hz) => {
                    let text = |s: &info_client::SampleRate| match s.pending {
                        Some(p) => format!("{} Hz (pending {p} Hz)", s.current),
                        None => format!("{} Hz", s.current),
                    };
                    let before = info_client::sample_rate(ip, dev_ip, device.device_id, WRITE_WAIT)
                        .map_err(|e| format!("read before: {e}"))?;
                    let r =
                        info_client::set_sample_rate(ip, dev_ip, device.device_id, hz, WRITE_WAIT);
                    let after = match &r {
                        Ok(a) => Some(text(a)),
                        Err(_) => {
                            info_client::sample_rate(ip, dev_ip, device.device_id, WRITE_WAIT)
                                .ok()
                                .as_ref()
                                .map(text)
                        }
                    };
                    let (ok, message) = rate_outcome(hz, &r);
                    Ok((Some(text(&before)), after, ok, message))
                }
                api::Setting::EncodingBits(bits) => {
                    let mut udp = open()?;
                    let enc = |udp: &mut Udp<'_>| {
                        read_directory(udp)
                            .map(|d| d.encoding())
                            .map_err(|e| e.to_string())
                    };
                    let text =
                        |b: Option<u32>| b.map(|b| setting_text(api::Setting::EncodingBits(b)));
                    let before = enc(&mut udp).map_err(|e| format!("read before: {e}"))?;
                    info_client::set_encoding(ip, dev_ip, bits)
                        .map_err(|e| format!("not sent: {e}"))?;
                    let end = Instant::now() + WRITE_WAIT;
                    let mut now_bits = before;
                    while Instant::now() < end {
                        std::thread::sleep(ENCODING_POLL);
                        if let Ok(b) = enc(&mut udp) {
                            now_bits = b;
                            if b == Some(bits) {
                                break;
                            }
                        }
                    }
                    let ok = now_bits == Some(bits);
                    let message = if ok {
                        format!("done, read back from the device: {bits} bit")
                    } else {
                        format!(
                            "not confirmed: the device's channels read {} after {} s",
                            text(now_bits).unwrap_or_else(|| "no encoding".into()),
                            WRITE_WAIT.as_secs()
                        )
                    };
                    Ok((text(before), text(now_bits), ok, message))
                }
            }
        };
        let mut entry = api::ChangeEntry {
            at: now(),
            user: user.to_owned(),
            kind: "setting".into(),
            what: req.setting.what().into(),
            rx_device: device.name.clone(),
            name_asked: Some(setting_text(req.setting)),
            ..api::ChangeEntry::default()
        };
        let result = match run() {
            Err(message) => api::ChangeResult {
                ok: false,
                message,
                channel: None,
            },
            Ok((before, after, ok, message)) => {
                entry.name_before = before;
                entry.name_after = after;
                api::ChangeResult {
                    ok,
                    message,
                    channel: None,
                }
            }
        };
        entry.ok = result.ok;
        entry.message = result.message.clone();
        // Show the device as it is now: its settings and its info read again.
        let fresh = open().and_then(|mut udp| {
            let mut r = dante::read_device(&mut udp, &device.name).map_err(|e| e.to_string())?;
            r.info = dante::read_info(ip, &device, &mut udp);
            Ok(r)
        });
        {
            let mut st = dante.write().unwrap_or_else(|e| e.into_inner());
            match fresh {
                Ok(r) => st.record(&device, Ok(r), Instant::now(), now()),
                Err(e) => {
                    warn!(device = %device.name, error = %e, "setting: fresh read failed, read again soon");
                    st.mark_due(&device);
                }
            }
        }
        info!(%user, device = %entry.rx_device, what = %entry.what,
            before = ?entry.name_before, asked = ?entry.name_asked, after = ?entry.name_after,
            ok = entry.ok, message = %entry.message, "setting: done");
        if let Err(e) = self.append(&entry) {
            warn!(error = %e, "changes log: entry not written (it is in the journal above)");
        }
        result
    }
}

/// Whether a checked change of RX `rx` may be sent (#217): the channel's
/// source read just before (`now`) is still `want` (device and channel,
/// case aside), and `at` is before `deadline`.
pub fn may_send(
    rx: u16,
    now: Option<&api::Source>,
    want: &api::Source,
    deadline: Option<Instant>,
    at: Instant,
) -> Result<(), String> {
    let still = now.is_some_and(|s| {
        s.device.eq_ignore_ascii_case(&want.device) && s.channel.eq_ignore_ascii_case(&want.channel)
    });
    if !still {
        return Err(format!(
            "not sent: RX {rx} is on {} now, not {}@{}",
            now.map_or_else(
                || "nothing".to_owned(),
                |s| format!("{}@{}", s.channel, s.device)
            ),
            want.channel,
            want.device
        ));
    }
    if deadline.is_some_and(|d| at >= d) {
        return Err(NOT_IN_TIME.to_owned());
    }
    Ok(())
}

/// A checked change refused because the far bridge stopped waiting.
pub const NOT_IN_TIME: &str = "not sent: the bridge's wait ran out";

#[cfg(test)]
mod tests;
