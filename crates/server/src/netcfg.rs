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
//! - **Port mode** (`POST /api/ports`, #268, dstack v0.6.294, v0.6.297 /
//!   dstack issue 607): redundant or switched, read with the network info
//!   ([`read_net`]: both parsed from its body), shown only where the
//!   board info says the device offers the choice ([`offered`]), and set
//!   by [`ports::set_with`]; it runs after the same reboot, which applies a
//!   pending port mode as it applies a pending addressing ([`Todo`]), and
//!   whose return waits for the mode to run. Logged `addressing`/`ports`.
//!
//! Never automatic: nothing is sent but on the dialog's button or the
//! reboot's confirm. The flow runs over [`NetDevice`], so its rules are
//! tested with a stand-in for the device (`netcfg/tests.rs`,
//! `netcfg/ports/tests.rs`).

use std::collections::HashSet;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use dcontroller_api as api;
use dcontroller_api::netcfg as napi;
use dstack::info::client::{
    self as info_client, Addressing, Ask, InfoError, NetInterface, NetPort, PortMode, PortModes,
};
use tracing::{info, warn};

use crate::change::Changes;
use crate::dante;
use crate::history::unix_now;

pub mod leader;
pub mod ports;
#[cfg(test)]
mod tests;

/// How long a set waits for the device to show its write.
pub const SET_WAIT: Duration = Duration::from_secs(5);
/// How long one read of the network info waits, the board info's ask
/// ([`read_net`]) included.
pub const READ_WAIT: Duration = Duration::from_millis(1500);
/// How long dstack's `reboot` may take: its check of the device, the
/// reboot, then reads until the device stops answering (dstack v0.6.280,
/// dstack issue 588). A Yamaha card goes down ~10 s after the request
/// (v0.6.284 sends Dante Controller's frame, which the cards take; its
/// CHANGELOG asks for 20 s or more): 25 s leaves room for a slower one.
pub const REBOOT_WAIT: Duration = Duration::from_secs(25);
/// How often, and how long, the device's return after a reboot is read.
pub const BACK_EVERY: Duration = Duration::from_secs(3);
pub const BACK_WAIT: Duration = Duration::from_secs(180);

/// One read of a device's network info: its interfaces and its port mode
/// from the reply body, whether the device offers it from its board info
/// ([`read_net`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Net {
    pub list: Vec<NetInterface>,
    /// The port mode of a device that offers the choice ([`offered`]);
    /// `None`: it offers none, its mode does not read, or `unread`.
    /// Never the interface count: a switched device lists one (#268).
    pub modes: Option<PortModes>,
    /// The board info of a device that reports a mode did not answer or
    /// read (its error): whether it offers the choice is not known, which
    /// is never "it offers none".
    pub unread: Option<String>,
}

impl Net {
    /// Interfaces with no port mode read.
    pub fn plain(list: Vec<NetInterface>) -> Net {
        Net {
            list,
            ..Net::default()
        }
    }
}

/// The network info of the device at `device` (with the device id `id`,
/// when given), asked from our interface at `iface`: one ask
/// (`Ask::Network`), whose body dstack parses twice, for the interfaces
/// (`parse_network`) and the port mode (`parse_port_mode`); then, only for
/// a body that reports a mode, the board info on the same socket for
/// whether the device offers the choice ([`offered`], dstack v0.6.297:
/// the TEAC ML-32D does, the Sennheiser EW-DX EM 2 reports a mode and does
/// not). One `wait` covers both asks, as dstack's own `port_mode`. The
/// errors are the network info's; a board info that does not answer or
/// read leaves the mode unknown (`Net::unread`, logged), never the
/// interfaces.
pub fn read_net(
    iface: Ipv4Addr,
    device: Ipv4Addr,
    id: Option<[u8; 8]>,
    wait: Duration,
) -> Result<Net, InfoError> {
    let deadline = Instant::now() + wait;
    let sock = info_client::group_socket(iface).map_err(|e| InfoError::Io {
        ask: Ask::Network,
        kind: e.kind(),
    })?;
    let at = SocketAddrV4::new(device, dstack::info::REQUEST_PORT);
    let body = info_client::ask(&sock, at, id, Ask::Network, wait)?;
    let list =
        info_client::parse_network(&body).ok_or(InfoError::Malformed { ask: Ask::Network })?;
    let reported = info_client::parse_port_mode(&body);
    let left = deadline.saturating_duration_since(Instant::now());
    let asked = if reported.is_some() && left.is_zero() {
        // dstack's ask would time out at once, unsent.
        Err("not asked: the network info's answer took the whole wait".to_owned())
    } else {
        offered(reported, || {
            info_client::ask(&sock, at, id, Ask::Board, left)
        })
        .map_err(|e| e.to_string())
    };
    let (modes, unread) = match asked {
        Ok(m) => (m, None),
        Err(e) => {
            warn!(%device, error = %e, "addressing: board info not read: port mode not known");
            (None, Some(e))
        }
    };
    Ok(Net {
        list,
        modes,
        unread,
    })
}

/// The port mode `reported` in a network-info body, kept where the
/// device's board info (asked through `board`, only when a mode is
/// reported) carries dstack's switch redundancy capability: Dante
/// Controller's "Dante Redundancy" choice (dstack v0.6.297, dstack issue
/// 607). `Ok(None)`: no mode reported, or the device does not offer it;
/// an error: the board info did not answer or does not read. The board
/// info is asked only where a mode is reported (the TEAC and the EW-DX EM
/// 2 of the five devices dstack checked against Dante Controller), so a
/// device that offered the choice and reported no mode (none known) would
/// show none here, where dstack's `port_mode` says `Malformed`; its
/// `set_port_mode` refuses such a device unsent either way.
pub fn offered(
    reported: Option<PortModes>,
    board: impl FnOnce() -> Result<Vec<u8>, InfoError>,
) -> Result<Option<PortModes>, InfoError> {
    let Some(modes) = reported else {
        return Ok(None);
    };
    let caps = info_client::parse_capabilities(&board()?)
        .ok_or(InfoError::Malformed { ask: Ask::Board })?;
    Ok(caps.switch_redundancy().then_some(modes))
}

/// The device as a set and a reboot reach it.
pub trait NetDevice {
    /// Its network info now, at the address discovery lists for it.
    fn read(&mut self) -> Result<Net, String>;
    /// dstack's `set_addressing` to it: the interface read back, or what
    /// came back instead in words ([`info_words`]).
    fn set(&mut self, mac: [u8; 6], port: NetPort, a: Addressing) -> Result<NetInterface, String>;
    /// dstack's `set_port_mode` to it: the modes read back, or what came
    /// back instead in words ([`info_words`]).
    fn set_mode(&mut self, mac: [u8; 6], mode: PortMode) -> Result<PortModes, String>;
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
    /// The network info read last, to answer with.
    pub read: Option<Net>,
}

impl Done {
    fn refused(message: String, read: Option<Net>) -> Done {
        Done {
            ok: false,
            before: read.as_ref().map(net_words),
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

/// dstack's answer to a failed set of a dstack device, in words: its
/// address is its PC's. A dstack device takes no addressing write, and
/// since dstack v0.6.282 (dstack issue 588) a static one is refused before
/// it is sent (its board info lacks the static addressing bit). The
/// server's own refusals (before dstack is asked) get no such words.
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

/// dstack's port mode as the API carries it.
pub fn mode_view(m: PortMode) -> napi::PortMode {
    match m {
        PortMode::Switched => napi::PortMode::Switched,
        PortMode::Redundant => napi::PortMode::Redundant,
    }
}

/// The API's port mode as dstack takes it.
pub fn mode_of(m: napi::PortMode) -> PortMode {
    match m {
        napi::PortMode::Switched => PortMode::Switched,
        napi::PortMode::Redundant => PortMode::Redundant,
    }
}

/// dstack's port modes as the API carries them.
pub fn modes_view(m: PortModes) -> napi::PortModes {
    napi::PortModes::new(mode_view(m.current), mode_view(m.configured))
}

/// A read in words: its interfaces, then the port mode it offers
/// (`ports redundant (next reboot: switched)`), or that it is not known
/// (`ports not known (board info: …)`, [`Net::unread`]).
pub fn net_words(net: &Net) -> String {
    let list = words(&net.list);
    match (net.modes, &net.unread) {
        (Some(m), _) => format!("{list}; {}", modes_view(m).words()),
        (None, Some(e)) => format!("{list}; ports not known (board info: {e})"),
        (None, None) => list,
    }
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
    let Some(primary) = before.list.first() else {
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
        before: Some(net_words(&before)),
        asked: Some(asked),
        after: read.as_ref().map(net_words),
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

/// What a reboot applies: each interface's pending addressing and the
/// pending port mode of a device that offers one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Todo {
    pub ports: Vec<(usize, Addressing)>,
    pub mode: Option<PortMode>,
}

impl Todo {
    /// What a reboot of the device read as `net` applies.
    pub fn of(net: &Net) -> Todo {
        Todo {
            ports: pending(&net.list),
            mode: net
                .modes
                .filter(PortModes::reboot_needed)
                .map(|m| m.configured),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.ports.is_empty() && self.mode.is_none()
    }

    /// In words: `primary static …; ports switched`.
    pub fn words(&self) -> String {
        self.ports
            .iter()
            .map(|(i, a)| {
                format!(
                    "{} {}",
                    napi::port_name(u8::try_from(*i).unwrap_or(1)),
                    view(*a).words()
                )
            })
            .chain(self.mode.map(|m| format!("ports {}", mode_view(m).word())))
            .collect::<Vec<_>>()
            .join("; ")
    }
}

/// Reboots the device behind `dev` to apply its pending configuration (an
/// addressing, a port mode): refused when nothing is pending (a reboot
/// stops its audio for nothing). What it applies goes back for
/// [`back_with`].
pub fn reboot_with(dev: &mut impl NetDevice) -> (Done, Todo) {
    let net = match dev.read() {
        Ok(n) => n,
        Err(e) => {
            let why = format!(
                "refused: the device does not answer its network info ({e}): no reboot sent"
            );
            return (Done::refused(why, None), Todo::default());
        }
    };
    let todo = Todo::of(&net);
    let Some(mac) = net.list.first().map(|p| p.mac) else {
        return (
            Done::refused(
                "refused: the device lists no interface: no reboot sent".to_owned(),
                Some(net),
            ),
            todo,
        );
    };
    if todo.is_empty() {
        let why = match &net.unread {
            Some(e) => format!(
                "refused: the device's board info does not read ({e}), so whether a port mode waits is not known: no reboot sent"
            ),
            None => {
                "refused: nothing is configured for the next reboot: no reboot needed".to_owned()
            }
        };
        return (Done::refused(why, Some(net)), todo);
    }
    // A board info not read: a pending port mode, if any, is not known
    // (the reboot applies it all the same).
    let asked = match &net.unread {
        Some(_) => format!("{}; ports not known", todo.words()),
        None => todo.words(),
    };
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
        before: Some(net_words(&net)),
        asked: Some(asked),
        after: None,
        read: Some(net),
    };
    (done, if ok { todo } else { Todo::default() })
}

/// The device is back from its reboot with `todo` applied: the same
/// primary MAC, each interface running what was configured, nothing
/// pending any more, and the port mode asked running.
pub fn is_back(net: &Net, mac: [u8; 6], todo: &Todo) -> bool {
    runs_ports(net, mac, todo)
        && todo.mode.is_none_or(|m| {
            net.modes
                .is_some_and(|x| x.current == m && !x.reboot_needed())
        })
}

/// The device read as `net` is the one with the primary MAC `mac` and each
/// of its interfaces runs what `todo` configured for it, nothing pending.
fn runs_ports(net: &Net, mac: [u8; 6], todo: &Todo) -> bool {
    let list = &net.list;
    list.first().is_some_and(|p| p.mac == mac)
        && todo.ports.iter().all(|(i, a)| {
            list.get(*i)
                .is_some_and(|p| p.runs(*a) && !p.reboot_needed())
        })
}

/// Two reads of one device run the same: each interface's address, its
/// mode and whether something waits for the reboot, and the port mode.
fn runs_as(a: &Net, b: &Net) -> bool {
    let sig = |n: &Net| -> (Vec<(Ipv4Addr, bool, bool)>, Option<PortModes>) {
        let list = n
            .list
            .iter()
            .map(|p| (p.ip, p.is_static(), p.reboot_needed()))
            .collect();
        (list, n.modes)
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
    before: &Net,
    todo: &Todo,
    mut again: impl FnMut() -> bool,
) -> Done {
    let last = loop {
        let last = dev.read();
        if let Ok(net) = &last
            && is_back(net, mac, todo)
        {
            return Done {
                ok: true,
                message: "back after the reboot, running what was configured".to_owned(),
                before: None,
                asked: None,
                after: Some(net_words(net)),
                read: Some(net.clone()),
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
        Ok(l) if todo.mode.is_some() && l.unread.is_some() && runs_ports(&l, mac, todo) => (
            "back after the reboot, but its port mode is not known (its board info does not read)"
                .to_owned(),
            Some(l),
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
        after: read.as_ref().map(net_words),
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
    fn read(&mut self) -> Result<Net, String> {
        let (our, d) = self.target()?;
        read_net(our, *d.arc.ip(), d.device_id, READ_WAIT).map_err(|e| e.to_string())
    }

    fn set(&mut self, mac: [u8; 6], port: NetPort, a: Addressing) -> Result<NetInterface, String> {
        let (our, d) = self
            .target()
            .map_err(|e| format!("refused: {e}: nothing sent"))?;
        let dstack = d.txt.contains_key(dstack::announce::VERSION_KEY);
        info_client::set_addressing(our, *d.arc.ip(), mac, port, a, SET_WAIT)
            .map_err(|e| dstack_note(info_words(&e), dstack, false))
    }

    fn set_mode(&mut self, mac: [u8; 6], mode: PortMode) -> Result<PortModes, String> {
        let (our, d) = self
            .target()
            .map_err(|e| format!("refused: {e}: nothing sent"))?;
        info_client::set_port_mode(our, *d.arc.ip(), mac, mode, SET_WAIT)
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
        value: d.read.map(|n| dante::network_view(&n.list)),
    }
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
            (Done::refused(why, None), Todo::default())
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
        let mac = done
            .read
            .as_ref()
            .and_then(|n| n.list.first())
            .map(|p| p.mac);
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
    before: &Net,
    todo: &Todo,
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
