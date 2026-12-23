//! E2E helper (dcontroller #268): a Dante device that offers a port mode
//! (redundant / switched), as a TEAC ML-32D does, for `ports.spec.ts`.
//!
//! dstack's own device has one interface and takes no port-mode write, so
//! this runs a real dstack device (its mDNS, ARC and every other info
//! reply) as a MEMBER of its address's info port (dstack's `info::share`),
//! and holds that port (UDP 8700) itself as the address's manager: it
//! relays every request to the device and sends what the device hands
//! back, except
//!
//! - the device's network-info reply, which says it reports a port mode
//!   (bit 0 of the word at body 0x02, dstack v0.6.297) and carries the
//!   port-mode word after the descriptor (dstack issue 607: bit 0
//!   redundant now, bit 1 redundant after the next reboot), as the TEAC's
//!   reply does: running redundant it lists a second interface (no link),
//!   running switched the primary alone (the TEAC since 15.12.2026, #268);
//! - the device's board-info reply, whose capabilities get the switch
//!   redundancy bit (0x2000), so dstack sees a device that offers the
//!   choice (dstack v0.6.297; dstack's own device lacks it);
//! - the port-mode write (`07 3a 00 13 .. 64`, body `00 00 00 00 00 01 00
//!   0v`), which sets the configured mode and is not answered (no reply is
//!   known);
//! - the reboot (`07 3e 00 90`): the info port goes silent for
//!   [`SILENT`], then the configured mode runs.
//!
//! It also answers the clock status (dstack's own device gives none without
//! PTP) as a follower that has the preferred leader setting (#334, dstack
//! issue 668), and takes its write (`07 3a 00 21 .. 64`, on at once, not
//! answered). It starts with the setting off.
//!
//! It starts redundant. Usage: ports_device <config.toml> <ip> <control
//! socket>. Runs until SIGTERM; exits non-zero when the device does not
//! start or a socket fails.

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dstack::daemon::{Options, Place};
use dstack::host::{self, ClockSource, Signals};
use dstack::info::share::{Dest, Msg, is_own_request, share_port};
use dstack::info::{
    Follower, HEADER_LEN, HEARTBEAT_GROUP, HEARTBEAT_PORT, INFO_GROUP, INFO_PORT, REQUEST_PORT,
    clock_stats_body, op,
};

/// How long the info port stays silent after a reboot request: dstack's
/// reboot is done once two reads 250 ms apart go unanswered.
const SILENT: Duration = Duration::from_secs(6);
/// The port-mode write's opcode and body length (dstack issue 607).
const MODE_WRITE: [u8; 8] = [0x07, 0x3a, 0x00, 0x13, 0x00, 0x00, 0x00, 0x64];
const MODE_WRITE_LEN: usize = 8;
/// The clock request's code and the group bytes of a read and of a write;
/// the write's body length (dstack issue 668).
const CLOCK_CODE: [u8; 6] = [0x00, 0x21, 0x00, 0x00, 0x00, 0x64];
const CLOCK_WRITE_GROUP: u8 = 0x3a;
const CLOCK_WRITE_LEN: usize = 60;
/// The setting's byte in the clock status, and its capabilities' byte whose
/// bit 0 says "no such setting" (a one-port status).
const PREFERRED: usize = 0x06;
const CLOCK_CAPABILITIES: usize = 0x2c;
/// A network-info body with two interfaces as the TEAC's: two records of
/// 28 bytes from 0x04, the descriptor (size 24, pointer 0x4c) at 0x3c, the
/// mode word at 0x40, then the configured records (none).
const BODY_LEN: usize = 116;
const RECORD: usize = 0x04;
const RECORD_LEN: usize = 28;
const DESCRIPTOR: usize = 0x3c;
const MODE_WORD: usize = 0x40;
/// The word that says the body reports a port mode, and its bit.
const REPORTED_AT: usize = 0x02;
const REPORTED: [u8; 2] = [0x00, 0x01];
/// One interface (switched): dstack's own body, whose descriptor (size
/// 24, pointer 0x30) is at 0x20, the mode word at 0x24.
const ONE_MODE_WORD: usize = 0x24;
/// The board info's primary capabilities (`u32` at body 0x14) and the
/// switch redundancy bit.
const CAPABILITIES: usize = 0x14;
const SWITCH_REDUNDANCY: u32 = 0x2000;

/// The port mode: redundant now, and after the next reboot.
#[derive(Debug, Clone, Copy)]
struct Modes {
    current: bool,
    configured: bool,
}

impl Modes {
    fn word(self) -> u16 {
        u16::from(self.current) | (u16::from(self.configured) << 1)
    }
}

fn name(redundant: bool) -> &'static str {
    if redundant { "redundant" } else { "switched" }
}

struct State {
    /// The device's share socket, once it registered.
    member: Option<SocketAddr>,
    modes: Modes,
    /// Rebooting: silent until then.
    silent_until: Option<Instant>,
    /// The device's last network-info reply: its header and MAC make the
    /// clock status.
    network: Option<Vec<u8>>,
    /// The preferred leader setting.
    preferred: bool,
}

impl State {
    /// Silent now; a reboot that is over runs the configured mode.
    fn silent(&mut self) -> bool {
        match self.silent_until {
            Some(t) if Instant::now() < t => true,
            Some(_) => {
                self.silent_until = None;
                self.modes.current = self.modes.configured;
                println!(
                    "ports_device: back after the reboot, ports {}",
                    name(self.modes.current)
                );
                false
            }
            None => false,
        }
    }
}

/// The clock status of a follower whose preferred leader setting is
/// `preferred`, framed as the device's own reply `network` is.
fn clock_status(network: &[u8], preferred: bool) -> Option<Vec<u8>> {
    let (head, body) = network.split_first_chunk::<HEADER_LEN>()?;
    let mut mac = [0u8; 6];
    mac.copy_from_slice(body.get(RECORD + 6..RECORD + 12)?);
    let leader = [0x02, 0, 0, 0, 0, 0x01];
    let follower = Follower {
        grandmaster: leader,
        master: leader,
        freq_ppb: 0,
    };
    let mut clock = clock_stats_body(mac, &follower);
    clock[PREFERRED] = u8::from(preferred);
    clock[CLOCK_CAPABILITIES] &= !0x01;
    let mut reply = head.to_vec();
    let len = u16::try_from(HEADER_LEN + clock.len()).ok()?;
    reply[2..4].copy_from_slice(&len.to_be_bytes());
    reply[24..32].copy_from_slice(&op::CLOCK_STATS);
    reply.extend_from_slice(&clock);
    Some(reply)
}

/// The device's reply as the fake shows it: its network info with the
/// port mode ([`with_modes`]), its board info offering the choice
/// ([`offering`]); `None` for any other packet (sent as it is).
fn rewritten(packet: &[u8], modes: Modes) -> Option<Vec<u8>> {
    with_modes(packet, modes).or_else(|| offering(packet))
}

/// The device's board-info reply with the switch redundancy bit set;
/// `None` when it is not one.
fn offering(packet: &[u8]) -> Option<Vec<u8>> {
    let (head, body) = packet.split_first_chunk::<HEADER_LEN>()?;
    if head[24..32] != op::BOARD_INFO {
        return None;
    }
    let at = HEADER_LEN + CAPABILITIES;
    let caps: [u8; 4] = body.get(CAPABILITIES..CAPABILITIES + 4)?.try_into().ok()?;
    let mut out = packet.to_vec();
    out[at..at + 4].copy_from_slice(&(u32::from_be_bytes(caps) | SWITCH_REDUNDANCY).to_be_bytes());
    Some(out)
}

/// The device's network-info reply with the mode reported and its word:
/// running redundant a second interface, running switched the primary
/// alone; `None` when it is not one.
fn with_modes(packet: &[u8], modes: Modes) -> Option<Vec<u8>> {
    let (head, body) = packet.split_first_chunk::<HEADER_LEN>()?;
    if head[24..32] != op::NETWORK_INFO || body.len() < RECORD + RECORD_LEN {
        return None;
    }
    if !modes.current {
        // Switched: dstack's own one-interface body, the mode reported.
        let mut reply = packet.to_vec();
        let word = reply.get_mut(HEADER_LEN + ONE_MODE_WORD..HEADER_LEN + ONE_MODE_WORD + 2)?;
        word.copy_from_slice(&modes.word().to_be_bytes());
        reply[HEADER_LEN + REPORTED_AT..HEADER_LEN + REPORTED_AT + 2].copy_from_slice(&REPORTED);
        return Some(reply);
    }
    let primary = &body[RECORD..RECORD + RECORD_LEN];
    let mut out = vec![0u8; BODY_LEN];
    out[0..2].copy_from_slice(&2u16.to_be_bytes());
    out[REPORTED_AT..REPORTED_AT + 2].copy_from_slice(&REPORTED);
    out[RECORD..RECORD + RECORD_LEN].copy_from_slice(primary);
    // The secondary: no link, the primary's MAC + 1, a link-local address
    // in Dante's secondary range.
    let second = RECORD + RECORD_LEN;
    let mut mac = [0u8; 6];
    mac.copy_from_slice(&primary[6..12]);
    mac[5] = mac[5].wrapping_add(1);
    out[second + 6..second + 12].copy_from_slice(&mac);
    let ip = &primary[12..16];
    out[second + 12..second + 16].copy_from_slice(&[172, 31, ip[2], ip[3]]);
    out[second + 16..second + 20].copy_from_slice(&[255, 255, 0, 0]);
    out[DESCRIPTOR..DESCRIPTOR + 4].copy_from_slice(&[0x00, 0x18, 0x00, 0x4c]);
    out[MODE_WORD..MODE_WORD + 2].copy_from_slice(&modes.word().to_be_bytes());
    let mut reply = head.to_vec();
    let len = u16::try_from(HEADER_LEN + BODY_LEN).ok()?;
    reply[2..4].copy_from_slice(&len.to_be_bytes());
    reply.extend_from_slice(&out);
    Some(reply)
}

/// A socket error ends the process: the spec then fails on a device that
/// does not answer, never on a fake that half works.
fn fatal(what: &str, e: std::io::Error) -> ! {
    eprintln!("ports_device: {what}: {e}");
    std::process::exit(1);
}

/// Requests on 8700: the port-mode write and the reboot are taken here,
/// the rest relayed to the device.
fn serve_requests(info: UdpSocket, share: UdpSocket, state: Arc<Mutex<State>>) {
    let mut buf = vec![0u8; 2048];
    loop {
        let (n, from) = info
            .recv_from(&mut buf)
            .unwrap_or_else(|e| fatal("info port receive", e));
        let d = &buf[..n];
        let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
        if s.silent() {
            continue;
        }
        let Some(head) = d.first_chunk::<HEADER_LEN>() else {
            continue;
        };
        let mut opcode = [0u8; 8];
        opcode.copy_from_slice(&head[24..32]);
        if opcode == MODE_WRITE && n == HEADER_LEN + MODE_WRITE_LEN {
            let body = &d[HEADER_LEN..];
            if body[..7] == [0, 0, 0, 0, 0, 1, 0] && body[7] <= 1 {
                s.modes.configured = body[7] == 1;
                println!(
                    "ports_device: port-mode write from {from}: configured {}",
                    name(s.modes.configured)
                );
            } else {
                println!("ports_device: a port-mode write that does not read: {body:02x?}");
            }
            continue;
        }
        if opcode[0] == 0x07 && opcode[2..] == CLOCK_CODE {
            if opcode[1] == CLOCK_WRITE_GROUP {
                let body = &d[HEADER_LEN..];
                if body.len() == CLOCK_WRITE_LEN && body[..2] == [0x00, 0x02] && body[4] <= 1 {
                    s.preferred = body[4] == 1;
                    println!(
                        "ports_device: preferred-leader write from {from}: {}",
                        s.preferred
                    );
                } else {
                    println!("ports_device: a clock write that does not read: {body:02x?}");
                }
            } else if let Some(reply) = s
                .network
                .as_deref()
                .and_then(|n| clock_status(n, s.preferred))
                && let Err(e) = info.send_to(&reply, SocketAddrV4::new(INFO_GROUP, INFO_PORT))
            {
                fatal("send the clock status", e);
            }
            continue;
        }
        if opcode[..4] == [0x07, 0x3e, 0x00, 0x90] {
            s.silent_until = Some(Instant::now() + SILENT);
            println!("ports_device: reboot from {from}: silent for {SILENT:?}");
            continue;
        }
        let Some(member) = s.member else {
            continue;
        };
        let msg = match from {
            SocketAddr::V4(asker) if is_own_request(&opcode) => Msg::Ask(asker, d.to_vec()),
            _ => Msg::Request(d.to_vec()),
        };
        if let Err(e) = share.send_to(&msg.encode(), member) {
            fatal("relay to the device", e);
        }
    }
}

/// What the device hands back: sent from 8700, its network and board info
/// rewritten ([`rewritten`]), to the group or to the asker; nothing while
/// it reboots.
fn serve_member(share: UdpSocket, info: UdpSocket, state: Arc<Mutex<State>>) {
    let mut buf = vec![0u8; 4096];
    let info_group = SocketAddrV4::new(INFO_GROUP, INFO_PORT);
    let heartbeat_group = SocketAddrV4::new(HEARTBEAT_GROUP, HEARTBEAT_PORT);
    loop {
        let (n, from) = share
            .recv_from(&mut buf)
            .unwrap_or_else(|e| fatal("share port receive", e));
        let Some(msg) = Msg::decode(&buf[..n]) else {
            continue;
        };
        let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
        if let Msg::Send(Dest::Info, p) | Msg::SendTo(_, p) = &msg
            && p.get(24..32) == Some(&op::NETWORK_INFO[..])
        {
            s.network = Some(p.clone());
        }
        let (to, packet) = match msg {
            Msg::Register(_) => {
                if s.member != Some(from) {
                    println!("ports_device: the device registered from {from}");
                }
                s.member = Some(from);
                continue;
            }
            Msg::Send(Dest::Info, p) => (info_group, rewritten(&p, s.modes).unwrap_or(p)),
            Msg::Send(Dest::Heartbeat, p) => (heartbeat_group, p),
            Msg::SendTo(to, p) => (to, rewritten(&p, s.modes).unwrap_or(p)),
            Msg::Request(_) | Msg::Ask(..) => continue,
        };
        if s.silent() {
            continue;
        }
        if let Err(e) = info.send_to(&packet, to) {
            fatal("send from the info port", e);
        }
    }
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [config, ip, control] = args.as_slice() else {
        anyhow::bail!("usage: ports_device <config.toml> <ip> <control socket>");
    };
    let ip: Ipv4Addr = ip.parse()?;
    // Held before the device starts, so it joins as a member.
    let info = UdpSocket::bind((ip, REQUEST_PORT))
        .map_err(|e| anyhow::anyhow!("info port {ip}:{REQUEST_PORT}: {e}"))?;
    let share = UdpSocket::bind((Ipv4Addr::LOCALHOST, share_port(ip)))
        .map_err(|e| anyhow::anyhow!("share port {}: {e}", share_port(ip)))?;
    let state = Arc::new(Mutex::new(State {
        member: None,
        modes: Modes {
            current: true,
            configured: true,
        },
        silent_until: None,
        network: None,
        preferred: false,
    }));
    {
        let (info, share, state) = (info.try_clone()?, share.try_clone()?, Arc::clone(&state));
        std::thread::spawn(move || serve_requests(info, share, state));
    }
    {
        let (share, info, state) = (share.try_clone()?, info.try_clone()?, Arc::clone(&state));
        std::thread::spawn(move || serve_member(share, info, state));
    }
    let opts = Options {
        config: PathBuf::from(config),
        place: Place::Ip(ip),
        control: PathBuf::from(control),
    };
    let prepared = host::prepare_with(&opts, &[], ClockSource::System)
        .map_err(|e| anyhow::anyhow!("device not set up: {e}"))?;
    let running = prepared
        .start(Signals::Stop)
        .map_err(|e| anyhow::anyhow!("device not started: {e}"))?;
    println!("ports_device: serving on {ip}, ports redundant");
    running
        .wait()
        .map_err(|e| anyhow::anyhow!("device failed: {e}"))
}
