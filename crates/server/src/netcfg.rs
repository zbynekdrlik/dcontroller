//! A Dante device's addressing, set from the Map panel (#224, dstack
//! v0.6.276 / dstack #580): per interface DHCP or a static address, the
//! write that sets it and the reboot that applies it, as Dante
//! Controller's Network Config does. All protocol work is dstack's
//! (`info::client::{network_info, set_addressing, reboot}`: its checks
//! run before anything is sent); this module is the confirmed, logged
//! action around it.
//!
//! - **Set** (`POST /api/addressing`): one at a time; the device's network
//!   info read fresh (the log's before, its primary MAC), then dstack's
//!   `set_addressing`, which refuses what cannot hold, a static address
//!   to a device that takes none (its board info, v0.6.282) or what would
//!   cut the device off (`InfoError::Invalid { why }`: nothing sent) and reads the
//!   interface back until it shows the write. Logged `addressing`/`set`.
//! - **Reboot** (`POST /api/reboot`): only while a configuration is pending
//!   (the fresh read says so); dstack's `reboot` sends it once and is done
//!   only once the device goes silent within [`REBOOT_WAIT`] (v0.6.280),
//!   else it says the device was not seen going silent, that nothing was
//!   sent, or that a socket error may have come after the send
//!   ([`reboot_words`]). Logged `addressing`/`reboot`. Once it is done,
//!   [`follow`] reads the device again at the address discovery lists,
//!   every [`BACK_EVERY`] for up to [`BACK_WAIT`],
//!   until its interfaces run what was configured, and logs
//!   `addressing`/`back` with what they run (or that it did not come back).
//!
//! Never automatic: nothing is sent but on the dialog's button or the
//! reboot's confirm. The flow runs over [`NetDevice`], so its rules are
//! tested with a stand-in for the device (`netcfg/tests.rs`).

use std::collections::HashSet;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use dcontroller_api as api;
use dcontroller_api::netcfg as napi;
use dstack::info::client::{self as info_client, Addressing, InfoError, NetInterface, NetPort};
use tracing::{info, warn};

use crate::change::Changes;
use crate::dante;
use crate::history::unix_now;

#[cfg(test)]
mod tests;

/// How long a set waits for the device to show its write.
pub const SET_WAIT: Duration = Duration::from_secs(5);
/// How long one read of the network info waits.
pub const READ_WAIT: Duration = Duration::from_millis(1500);
/// How long dstack's `reboot` may take: its check of the device, the
/// reboot, then reads until the device stops answering (dstack v0.6.280,
/// dstack issue 588; its CHANGELOG asks dcontroller for 5 s or more).
pub const REBOOT_WAIT: Duration = Duration::from_secs(8);
/// How often, and how long, the device's return after a reboot is read.
pub const BACK_EVERY: Duration = Duration::from_secs(3);
pub const BACK_WAIT: Duration = Duration::from_secs(180);

/// The device as a set and a reboot reach it.
pub trait NetDevice {
    /// Its network info now, at the address discovery lists for it.
    fn read(&mut self) -> Result<Vec<NetInterface>, String>;
    /// dstack's `set_addressing` to it: the interface read back, or what
    /// came back instead in words ([`info_words`]).
    fn set(&mut self, mac: [u8; 6], port: NetPort, a: Addressing) -> Result<NetInterface, String>;
    /// dstack's `reboot` of it: `Ok` once the device went silent; else
    /// what came of it in words ([`reboot_words`]).
    fn reboot(&mut self, mac: [u8; 6]) -> Result<(), String>;
}

/// What a set, a reboot or a return came to, for the answer and the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Done {
    pub ok: bool,
    pub message: String,
    /// The interfaces before and after, in words (`None`: not read).
    pub before: Option<String>,
    pub asked: Option<String>,
    pub after: Option<String>,
    /// The interfaces read last, to answer with.
    pub read: Option<Vec<NetInterface>>,
}

impl Done {
    fn refused(message: String, read: Option<Vec<NetInterface>>) -> Done {
        Done {
            ok: false,
            before: read.as_deref().map(words),
            message,
            asked: None,
            after: None,
            read,
        }
    }
}

/// dstack's addressing as the API carries it.
pub fn view(a: Addressing) -> napi::Addressing {
    match a {
        Addressing::Dhcp => napi::Addressing::Dhcp,
        Addressing::Static {
            ip,
            netmask,
            gateway,
            dns,
        } => napi::Addressing::Static {
            ip: ip.to_string(),
            netmask: netmask.to_string(),
            gateway: gateway.to_string(),
            dns: dns.to_string(),
        },
    }
}

/// The API's addressing as dstack takes it: every address IPv4, a gateway
/// or DNS server left empty is none (`0.0.0.0`). A static address whose
/// gateway and DNS server differ is refused: dstack's write puts them in
/// netaudio's order (DNS, then gateway), which no device has proven yet
/// (dstack v0.6.276's known limit, dstack#580: every site device runs one
/// address for both), so two different ones could come back swapped.
pub fn parse(a: &napi::Addressing) -> Result<Addressing, String> {
    let Some((ip, netmask, gateway, dns)) = (match a {
        napi::Addressing::Dhcp => None,
        napi::Addressing::Static {
            ip,
            netmask,
            gateway,
            dns,
        } => Some((ip, netmask, gateway, dns)),
    }) else {
        return Ok(Addressing::Dhcp);
    };
    let addr = |what: &str, s: &str, empty_ok: bool| -> Result<Ipv4Addr, String> {
        let s = s.trim();
        if s.is_empty() && empty_ok {
            return Ok(Ipv4Addr::UNSPECIFIED);
        }
        s.parse()
            .map_err(|_| format!("the {what} is not an IPv4 address: {s:?}"))
    };
    let (gateway, dns) = (
        addr("gateway", gateway, true)?,
        addr("DNS server", dns, true)?,
    );
    if gateway != dns {
        return Err(format!(
            "the gateway ({gateway}) and the DNS server ({dns}) differ: dstack has not proven their order in the write on a device yet, so set both to one address"
        ));
    }
    Ok(Addressing::Static {
        ip: addr("address", ip, false)?,
        netmask: addr("netmask", netmask, false)?,
        gateway,
        dns,
    })
}

/// A failed set's words for a dstack device: its address is its PC's. A
/// dstack device takes no addressing write, and since dstack v0.6.282
/// (dstack issue 588) a static one is refused before it is sent (its board
/// info lacks the static addressing bit).
pub fn dstack_note(message: String, dstack: bool, ok: bool) -> String {
    if dstack && !ok {
        format!("{message}; a dstack device's address is its PC's")
    } else {
        message
    }
}

/// One interface in words: `primary DHCP 10.77.7.104/24`, `secondary
/// static 10.77.9.230/23 · gw 10.77.8.1`, and its pending configuration
/// (`next reboot: static …`).
pub fn port_words(i: usize, p: &NetInterface) -> String {
    let name = napi::port_name(u8::try_from(i).unwrap_or(1));
    let running = if p.is_static() {
        view(p.running()).words()
    } else {
        let mask =
            napi::prefix(&p.netmask.to_string()).map_or_else(String::new, |n| format!("/{n}"));
        format!("DHCP {}{mask}", p.ip)
    };
    let mut out = format!("{name} {running}");
    if p.reboot_needed()
        && let Some(c) = p.configured
    {
        out.push_str(&format!(" (next reboot: {})", view(c).words()));
    }
    out
}

/// Every interface in words, `; ` between them.
pub fn words(list: &[NetInterface]) -> String {
    list.iter()
        .enumerate()
        .map(|(i, p)| port_words(i, p))
        .collect::<Vec<_>>()
        .join("; ")
}

/// Why a write came back as it did: dstack's refusal, or its checks
/// before the send unanswered or unread (nothing sent: since v0.6.282 a
/// static write first reads the device's board info, then the device
/// itself), a write the device did not show, or the socket's words.
pub fn info_words(e: &InfoError) -> String {
    match e {
        InfoError::Invalid { why, .. } => format!("refused: {why}: nothing sent"),
        InfoError::NotConfirmed { .. } => {
            "sent, but the device does not show it (not confirmed)".to_owned()
        }
        InfoError::Timeout { .. } => {
            "refused: the device did not answer in time: nothing sent".to_owned()
        }
        InfoError::Malformed { .. } => {
            "refused: the device's answer does not read: nothing sent".to_owned()
        }
        other => other.to_string(),
    }
}

/// What dstack's `reboot` came to when the device did not go silent: sent
/// once but not seen going silent within the wait (not confirmed: it may
/// still restart later), not sent at all (its check found no answer in
/// time or none that reads, or dstack refused), or a socket error, which
/// may come after the send.
pub fn reboot_words(e: &InfoError) -> String {
    match e {
        InfoError::Invalid { why, .. } => format!("refused: {why}: no reboot sent"),
        InfoError::NotConfirmed { .. } => format!(
            "sent, but the device was not seen going silent within the {} s wait: not confirmed (not sent again)",
            REBOOT_WAIT.as_secs()
        ),
        InfoError::Timeout { .. } => {
            "refused: the device did not answer in time: no reboot sent".to_owned()
        }
        InfoError::Malformed { .. } => {
            "refused: the device's answer does not read: no reboot sent".to_owned()
        }
        InfoError::Io { kind, .. } => {
            format!("socket error ({kind}): the reboot may have been sent, not confirmed")
        }
    }
}

/// Sets `a` on interface `port` of the device behind `dev`: read, set,
/// and the interfaces read back.
pub fn set_with(dev: &mut impl NetDevice, port: u8, a: Addressing) -> Done {
    let before = match dev.read() {
        Ok(l) => l,
        Err(e) => {
            return Done::refused(
                format!("refused: the device does not answer its network info ({e}): nothing sent"),
                None,
            );
        }
    };
    let Some(primary) = before.first() else {
        return Done::refused(
            "refused: the device lists no interface: nothing sent".to_owned(),
            Some(before),
        );
    };
    let mac = primary.mac;
    let which = if port == 0 {
        NetPort::Primary
    } else {
        NetPort::Secondary
    };
    let asked = format!("{} {}", napi::port_name(port), view(a).words());
    let sent = dev.set(mac, which, a);
    // Read again whatever the set answered: a write not confirmed may
    // still show later, and the log's after is what the device says now.
    let read = dev.read().ok();
    let (ok, message) = match &sent {
        Ok(p) if p.reboot_needed() => (
            true,
            format!("set: {asked}; it takes effect at the device's reboot"),
        ),
        Ok(_) => (true, format!("set: {asked}; the device runs it already")),
        Err(e) => (false, e.clone()),
    };
    Done {
        ok,
        message,
        before: Some(words(&before)),
        asked: Some(asked),
        after: read.as_deref().map(words),
        read,
    }
}

/// What a reboot of `list` applies: each interface's pending configuration.
pub fn pending(list: &[NetInterface]) -> Vec<(usize, Addressing)> {
    list.iter()
        .enumerate()
        .filter(|(_, p)| p.reboot_needed())
        .filter_map(|(i, p)| p.configured.map(|c| (i, c)))
        .collect()
}

/// Reboots the device behind `dev` to apply its pending configuration:
/// refused when nothing is pending (a reboot stops its audio for nothing).
/// The pending configuration goes back for [`back_with`].
pub fn reboot_with(dev: &mut impl NetDevice) -> (Done, Vec<(usize, Addressing)>) {
    let list = match dev.read() {
        Ok(l) => l,
        Err(e) => {
            let why = format!(
                "refused: the device does not answer its network info ({e}): no reboot sent"
            );
            return (Done::refused(why, None), Vec::new());
        }
    };
    let todo = pending(&list);
    let Some(mac) = list.first().map(|p| p.mac) else {
        return (
            Done::refused(
                "refused: the device lists no interface: no reboot sent".to_owned(),
                Some(list),
            ),
            todo,
        );
    };
    if todo.is_empty() {
        let why = "refused: nothing is configured for the next reboot: no reboot needed".to_owned();
        return (Done::refused(why, Some(list)), todo);
    }
    let asked = todo
        .iter()
        .map(|(i, a)| {
            format!(
                "{} {}",
                napi::port_name(u8::try_from(*i).unwrap_or(1)),
                view(*a).words()
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    let (ok, message) = match dev.reboot(mac) {
        Ok(()) => (
            true,
            "done, the device went silent: it restarts, its audio stops until it is back"
                .to_owned(),
        ),
        Err(e) => (false, e),
    };
    let done = Done {
        ok,
        message,
        before: Some(words(&list)),
        asked: Some(asked),
        after: None,
        read: Some(list.clone()),
    };
    (done, if ok { todo } else { Vec::new() })
}

/// The device is back from its reboot with `todo` applied: the same
/// primary MAC, each interface running what was configured, nothing
/// pending any more.
pub fn is_back(list: &[NetInterface], mac: [u8; 6], todo: &[(usize, Addressing)]) -> bool {
    list.first().is_some_and(|p| p.mac == mac)
        && todo.iter().all(|(i, a)| {
            list.get(*i)
                .is_some_and(|p| p.runs(*a) && !p.reboot_needed())
        })
}

/// Two reads of one device run the same: each interface's address, its
/// mode and whether something waits for the reboot.
fn runs_as(a: &[NetInterface], b: &[NetInterface]) -> bool {
    let sig = |l: &[NetInterface]| -> Vec<(Ipv4Addr, bool, bool)> {
        l.iter()
            .map(|p| (p.ip, p.is_static(), p.reboot_needed()))
            .collect()
    };
    sig(a) == sig(b)
}

/// Reads the device behind `dev` until it is back with `todo` applied
/// ([`is_back`]); `again` waits before each next read and says whether
/// there is time for one (the follower's deadline). Not back in time, it
/// says what its last read showed, against `before` (its read just before
/// the reboot was sent): no answer, the same as before (the configuration
/// still waits), or something else than configured. Whether it rebooted
/// is never guessed from the reads.
pub fn back_with(
    dev: &mut impl NetDevice,
    mac: [u8; 6],
    before: &[NetInterface],
    todo: &[(usize, Addressing)],
    mut again: impl FnMut() -> bool,
) -> Done {
    let last = loop {
        let last = dev.read();
        if let Ok(list) = &last
            && is_back(list, mac, todo)
        {
            return Done {
                ok: true,
                message: "back after the reboot, running what was configured".to_owned(),
                before: None,
                asked: None,
                after: Some(words(list)),
                read: Some(list.clone()),
            };
        }
        if !again() {
            break last;
        }
    };
    let (message, read) = match last {
        Err(_) => (
            "not back after the reboot: the device does not answer".to_owned(),
            None,
        ),
        Ok(l) if runs_as(before, &l) => (
            "not back as configured: it runs what it ran before the reboot, the configuration still waits".to_owned(),
            Some(l),
        ),
        Ok(l) => (
            "back after the reboot, but not running what was configured".to_owned(),
            Some(l),
        ),
    };
    Done {
        ok: false,
        message,
        before: None,
        asked: None,
        after: read.as_deref().map(words),
        read,
    }
}

/// The live device: the one discovery lists under `name`, asked from the
/// Dante leg's address.
struct Live<'a> {
    dante: &'a dante::Shared,
    name: &'a str,
}

impl Live<'_> {
    fn target(&self) -> Result<(Ipv4Addr, dstack::discover::Device), String> {
        dante::State::target(
            &self.dante.read().unwrap_or_else(|e| e.into_inner()),
            self.name,
        )
        .ok_or_else(|| format!("{} is not listed (or discovery does not run)", self.name))
    }
}

impl NetDevice for Live<'_> {
    fn read(&mut self) -> Result<Vec<NetInterface>, String> {
        let (our, d) = self.target()?;
        info_client::network_info(our, *d.arc.ip(), d.device_id, READ_WAIT)
            .map_err(|e| e.to_string())
    }

    fn set(&mut self, mac: [u8; 6], port: NetPort, a: Addressing) -> Result<NetInterface, String> {
        let (our, d) = self
            .target()
            .map_err(|e| format!("refused: {e}: nothing sent"))?;
        info_client::set_addressing(our, *d.arc.ip(), mac, port, a, SET_WAIT)
            .map_err(|e| info_words(&e))
    }

    fn reboot(&mut self, mac: [u8; 6]) -> Result<(), String> {
        let (our, d) = self
            .target()
            .map_err(|e| format!("refused: {e}: no reboot sent"))?;
        info_client::reboot(our, *d.arc.ip(), mac, REBOOT_WAIT).map_err(|e| reboot_words(&e))
    }
}

/// Sets and reboots, one at a time; the devices whose return after a
/// reboot is being followed get neither (a second reboot before the first
/// took it down would find the configuration still pending).
#[derive(Debug, Default)]
pub struct NetCfg {
    lock: Mutex<()>,
    following: Mutex<HashSet<String>>,
}

/// A device's return being followed: in [`NetCfg`]'s set while this
/// lives, out of it when it goes (the follower ends, panics, or never
/// started).
pub struct Following {
    cfg: Arc<NetCfg>,
    key: String,
}

impl Following {
    pub fn new(cfg: Arc<NetCfg>, device: &str) -> Following {
        let key = device.to_ascii_lowercase();
        cfg.following
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.clone());
        Following { cfg, key }
    }
}

impl Drop for Following {
    fn drop(&mut self) {
        self.cfg
            .following
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.key);
    }
}

/// The device as discovery names it, or `name`.
fn listed_name(dante: &dante::Shared, name: &str) -> String {
    dante::State::target(&dante.read().unwrap_or_else(|e| e.into_inner()), name)
        .map_or_else(|| name.to_owned(), |(_, d)| d.name)
}

fn log(changes: &Changes, user: &str, what: &str, device: &str, port: &str, d: &Done) {
    changes.log_made(&api::ChangeEntry {
        at: u64::try_from(unix_now()).unwrap_or(0),
        user: user.to_owned(),
        kind: "addressing".to_owned(),
        what: what.to_owned(),
        rx_device: device.to_owned(),
        rx_label: port.to_owned(),
        name_before: d.before.clone(),
        name_asked: d.asked.clone(),
        name_after: d.after.clone(),
        ok: d.ok,
        message: d.message.clone(),
        ..api::ChangeEntry::default()
    });
}

fn reply(d: Done) -> napi::NetReply {
    api::SceneReply {
        ok: d.ok,
        message: d.message,
        value: d.read.map(|l| dante::network_view(&l)),
    }
}

/// Whether the ARC record of the device discovery lists as `name` names
/// a dstack.
fn is_dstack(dante: &dante::Shared, name: &str) -> bool {
    dante::State::target(&dante.read().unwrap_or_else(|e| e.into_inner()), name)
        .is_some_and(|(_, d)| d.txt.contains_key(dstack::announce::VERSION_KEY))
}

impl NetCfg {
    /// Whether `device`'s return after a reboot is being followed.
    fn rebooting(&self, device: &str) -> bool {
        self.following
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&device.to_ascii_lowercase())
    }

    /// Why `device` takes no reboot now: its last one's return is still
    /// followed.
    pub fn reboot_refusal(&self, device: &str) -> Option<String> {
        self.rebooting(device).then(|| {
            format!("refused: {device} is rebooting (its return is followed): no reboot sent")
        })
    }

    /// One confirmed set by `user`, logged; the device is read again soon
    /// so `/api/devices` shows it.
    pub fn set(
        &self,
        dante: &dante::Shared,
        changes: &Changes,
        user: &str,
        req: &napi::SetAddressing,
    ) -> napi::NetReply {
        let _one = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let device = listed_name(dante, req.device.trim());
        let port = napi::port_name(req.port);
        info!(%user, %device, port, asked = %req.addressing.words(), "addressing: set asked");
        let mut done = match parse(&req.addressing) {
            Err(why) => Done::refused(format!("refused: {why}: nothing sent"), None),
            Ok(_) if req.port > 1 => {
                Done::refused("refused: no such interface: nothing sent".to_owned(), None)
            }
            Ok(_) if self.rebooting(&device) => Done::refused(
                format!("refused: {device} is rebooting (its return is followed): nothing sent"),
                None,
            ),
            Ok(a) => set_with(
                &mut Live {
                    dante,
                    name: &device,
                },
                req.port,
                a,
            ),
        };
        // What was asked, also when it was refused before the device was
        // read (the log's asked is never empty).
        done.asked
            .get_or_insert_with(|| format!("{port} {}", req.addressing.words()));
        done.message = dstack_note(done.message, is_dstack(dante, &device), done.ok);
        if done.ok {
            info!(%user, %device, port, message = %done.message, after = ?done.after, "addressing: set");
        } else {
            warn!(%user, %device, port, message = %done.message, after = ?done.after, "addressing: not set");
        }
        log(changes, user, "set", &device, port, &done);
        dante::mark_all_due(dante, std::slice::from_ref(&device));
        reply(done)
    }

    /// One confirmed reboot by `user`, logged; when it was sent, the
    /// device's return is followed on a thread of its own ([`follow`]).
    pub fn reboot(&self, s: &crate::Shared, user: &str, req: &napi::Reboot) -> napi::NetReply {
        let _one = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let device = listed_name(&s.dante, req.device.trim());
        info!(%user, %device, "addressing: reboot asked");
        let (done, todo) = if let Some(why) = self.reboot_refusal(&device) {
            (Done::refused(why, None), Vec::new())
        } else {
            reboot_with(&mut Live {
                dante: &s.dante,
                name: &device,
            })
        };
        if done.ok {
            info!(%user, %device, asked = ?done.asked, "addressing: reboot done, the device went silent");
        } else {
            warn!(%user, %device, message = %done.message, "addressing: reboot not done");
        }
        log(&s.changes, user, "reboot", &device, "", &done);
        let mac = done.read.as_ref().and_then(|l| l.first()).map(|p| p.mac);
        if let (true, Some(mac)) = (done.ok, mac) {
            // Held by the follower; dropped with it (or with the closure
            // when no thread starts).
            let held = Following::new(s.netcfg.clone(), &device);
            // Its read just before the reboot, to tell its return from it.
            let before = done.read.clone().unwrap_or_default();
            let (s, user, name) = (s.clone(), user.to_owned(), device.clone());
            let spawned = std::thread::Builder::new()
                .name("addressing-back".into())
                .spawn(move || {
                    let _held = held;
                    follow(&s, &user, &name, mac, &before, &todo);
                });
            if let Err(e) = spawned {
                warn!(%device, error = %e, "addressing: the return cannot be followed");
            }
        }
        reply(done)
    }
}

/// Follows a rebooted device's return: discovery lists it again, its
/// network info read at that address runs the configuration; logged
/// `addressing`/`back` either way.
pub fn follow(
    s: &crate::Shared,
    user: &str,
    device: &str,
    mac: [u8; 6],
    before: &[NetInterface],
    todo: &[(usize, Addressing)],
) {
    let deadline = Instant::now() + BACK_WAIT;
    let done = back_with(
        &mut Live {
            dante: &s.dante,
            name: device,
        },
        mac,
        before,
        todo,
        || {
            if Instant::now() + BACK_EVERY >= deadline {
                return false;
            }
            std::thread::sleep(BACK_EVERY);
            true
        },
    );
    if done.ok {
        info!(%user, %device, after = ?done.after, "addressing: back after the reboot");
    } else {
        warn!(%user, %device, message = %done.message, after = ?done.after, "addressing: not back as configured");
    }
    log(&s.changes, user, "back", device, "", &done);
    dante::mark_all_due(&s.dante, &[device.to_owned()]);
}

/// `POST /api/addressing`: one confirmed set (#224).
pub async fn set_route(
    State(s): State<crate::Shared>,
    headers: HeaderMap,
    axum::Json(req): axum::Json<napi::SetAddressing>,
) -> Result<axum::Json<napi::NetReply>, StatusCode> {
    let who = crate::user(&headers);
    tokio::task::spawn_blocking(move || s.netcfg.set(&s.dante, &s.changes, &who, &req))
        .await
        .map(axum::Json)
        .map_err(|e| {
            tracing::error!(error = %e, "addressing: task failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

/// `POST /api/reboot`: one confirmed reboot (#224).
pub async fn reboot_route(
    State(s): State<crate::Shared>,
    headers: HeaderMap,
    axum::Json(req): axum::Json<napi::Reboot>,
) -> Result<axum::Json<napi::NetReply>, StatusCode> {
    let who = crate::user(&headers);
    tokio::task::spawn_blocking(move || s.netcfg.reboot(&s, &who, &req))
        .await
        .map(axum::Json)
        .map_err(|e| {
            tracing::error!(error = %e, "reboot: task failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}
