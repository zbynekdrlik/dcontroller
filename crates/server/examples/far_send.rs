//! A far sender for tests (#190), until dsend's `--bridge` is released: a
//! 1 kHz tone at -12 dBFS on both channels to a bridge, in real time.
//!
//! Usage: `far_send <bind ip:port> <bridge ip:port> <seconds> [drop every n-th datagram]`
//! or `far_send <bind ip:port> <bridge ip:port> <seconds> stall <ms>`
//! or `far_send <bind ip:port> <bridge ip:port> <seconds> rename <name> [reroute [after <s>]]`
//!
//! With a drop, every n-th datagram is never sent and no NACK is answered
//! (no resend brings it): the bridge conceals it, so a test sees its
//! warning. It prints `dropped: <n>, asked: <n>` at the end: the datagrams
//! it never sent and the bridge's asks for those very datagrams (each of
//! them in each NACK, #243; a datagram lost on the way is not counted), so
//! a test sees how often the bridge asks a packet again.
//!
//! `stall <ms>` (#249) keeps its datagrams for that long from the
//! [`STALL_AT_S`]th second, then sends them all at once, as the choir Wi-Fi
//! does: the bridge's release reaches past everything received and waits
//! (a hold, dstack v0.6.286). Outside the stall it answers the bridge's
//! NACKs from what it sent, as dsend does (a burst can overflow the
//! bridge's socket). It prints `kept: <n>, resent: <n>` at the end.
//!
//! Without a drop it prints `dante name: <name>` at the end: the Dante name
//! the bridge sent it (empty when none came).
//!
//! `rename` (#217) asks what dtray's Rename… dialog asks (dstack v0.6.268):
//! after a second of tone the bridge's PLAN for `name`, printed as
//! `plan {json}` once answered, then the RENAME of that plan (with the
//! re-route when `reroute` is given, as "Rename and re-route"; else as
//! "Rename only"), printed as `renamed {json}`; each asked again as dsend
//! asks until its answer or 20 s. `after <s>` waits that long between the
//! plan's answer and the RENAME, as a user reading the dialog does (a test
//! changes the receivers meanwhile).

use std::collections::HashMap;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use std::net::UdpSocket;

use dstack_far::rename::{AskStep, Asking};
use dstack_far::send::{FRAMES, Packets, Sender, stream_id};
use dstack_far::wire::{self, Packet};

/// The second of the run a `stall` starts at (#249).
const STALL_AT_S: u64 = 4;

/// A rename asked of the bridge (`rename <name> [reroute]`).
struct Rename {
    id: u32,
    name: String,
    reroute: bool,
    /// The wait between the plan's answer and the RENAME, ns.
    after_ns: i64,
    step: Step,
}

enum Step {
    Wait,
    Plan(Asking),
    /// The plan answered; the RENAME goes at this time.
    Hold(i64),
    Rename(Asking),
    Done,
}

/// Nanoseconds since `start`.
fn ns(start: Instant) -> i64 {
    i64::try_from(start.elapsed().as_nanos()).unwrap_or(i64::MAX)
}

impl Rename {
    /// The next step after a chunk was sent, at `now` since the start.
    fn tick(&mut self, sender: &mut Sender, now: i64) -> Result<(), String> {
        let stats = sender.stats();
        match &mut self.step {
            Step::Wait if now >= 1_000_000_000 => {
                stats.forget_rename();
                self.step = Step::Plan(Asking::new(self.id, now));
            }
            Step::Hold(at) if now >= *at => self.step = Step::Rename(Asking::new(self.id, now)),
            Step::Wait | Step::Hold(_) | Step::Done => {}
            Step::Plan(a) => match a.step(now, stats.plan_result().map(|p| p.id)) {
                AskStep::Send => sender.plan(self.id, &self.name),
                AskStep::Wait => {}
                AskStep::NoAnswer => return Err("no plan answer in 20 s".into()),
                AskStep::Answered => {
                    let p = stats.plan_result().ok_or("the plan's answer is gone")?;
                    println!(
                        "plan {}",
                        serde_json::json!({"ok": p.ok, "name": p.name, "receivers": p.receivers, "reason": p.reason})
                    );
                    if !p.ok {
                        self.step = Step::Done;
                        return Ok(());
                    }
                    self.step = Step::Hold(now + self.after_ns);
                }
            },
            Step::Rename(a) => match a.step(now, stats.rename_result().map(|r| r.id)) {
                AskStep::Send => sender.rename(self.id, &self.name, self.reroute),
                AskStep::Wait => {}
                AskStep::NoAnswer => return Err("no rename answer in 20 s".into()),
                AskStep::Answered => {
                    let r = stats.rename_result().ok_or("the rename's answer is gone")?;
                    println!(
                        "renamed {}",
                        serde_json::json!({"ok": r.ok, "name": r.name, "rerouted": r.rerouted, "reason": r.reason})
                    );
                    self.step = Step::Done;
                }
            },
        }
        Ok(())
    }
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 3 {
        return Err(
            "usage: far_send <bind ip:port> <bridge ip:port> <seconds> [drop every n | stall <ms> | rename <name> [reroute [after <s>]]]".into(),
        );
    }
    let bind: SocketAddr = args[0].parse().map_err(|e| format!("bind: {e}"))?;
    let bridge: SocketAddr = args[1].parse().map_err(|e| format!("bridge: {e}"))?;
    let seconds: u64 = args[2].parse().map_err(|e| format!("seconds: {e}"))?;
    let mut rename = match args.get(3).map(String::as_str) {
        Some("rename") => Some(Rename {
            // New for each run (the bridge answers a request it knows
            // again with its kept answer), as dtray's.
            id: u32::try_from(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_err(|e| e.to_string())?
                    .as_millis()
                    % u128::from(u32::MAX),
            )
            .map_err(|e| e.to_string())?,
            name: args.get(4).ok_or("rename needs a name")?.clone(),
            reroute: match args.get(5).map(String::as_str) {
                None => false,
                Some("reroute") => true,
                Some(other) => return Err(format!("rename: {other:?} is no `reroute`")),
            },
            after_ns: match (args.get(6).map(String::as_str), args.get(7), args.get(8)) {
                (None, _, _) => 0,
                (Some("after"), Some(s), None) => {
                    let s: u32 = s.parse().map_err(|e| format!("after: {e}"))?;
                    i64::from(s)
                        .checked_mul(1_000_000_000)
                        .ok_or("after: too long")?
                }
                (Some("after"), None, _) => return Err("after needs its seconds".into()),
                _ => return Err(format!("unknown arguments: {:?}", &args[6..])),
            },
            step: Step::Wait,
        }),
        _ => None,
    };
    let (drop_every, stall_ms): (Option<u64>, Option<u64>) =
        match (rename.is_some(), args.get(3).map(String::as_str)) {
            (true, _) => (None, None),
            (false, Some("stall")) => (
                None,
                Some(
                    args.get(4)
                        .ok_or("stall needs its ms")?
                        .parse()
                        .map_err(|e| format!("stall: {e}"))?,
                ),
            ),
            (false, a) => (
                a.map(|a| a.parse().map_err(|e| format!("drop every: {e}")))
                    .transpose()?,
                None,
            ),
        };
    let rate = 48_000u32;
    let frames = (rate / 100) as usize;
    let amp = 10f32.powf(-12.0 / 20.0);
    let mut phase = 0f64;
    let mut buf = vec![0f32; frames * 2];
    let mut tone = move |buf: &mut [f32]| {
        for f in 0..frames {
            let v = amp * (phase as f32).sin();
            phase += 2.0 * std::f64::consts::PI * 1000.0 / f64::from(rate);
            buf[2 * f] = v;
            buf[2 * f + 1] = v;
        }
    };
    let start = Instant::now();
    let mut chunk = 0u64;
    let pace = |chunk: u64| {
        let due = start + Duration::from_millis(10 * chunk);
        if let Some(wait) = due.checked_duration_since(Instant::now()) {
            std::thread::sleep(wait);
        }
    };
    let until = Duration::from_secs(seconds);
    if let Some(ms) = stall_ms {
        if STALL_AT_S * 1000 + ms >= seconds * 1000 {
            return Err(format!(
                "stall: {ms} ms from {STALL_AT_S} s does not end before {seconds} s"
            ));
        }
        let socket = UdpSocket::bind(bind).map_err(|e| format!("bind: {e}"))?;
        // A NACK is waited for at most 1 ms after each chunk.
        socket
            .set_read_timeout(Some(Duration::from_millis(1)))
            .map_err(|e| format!("read timeout: {e}"))?;
        println!(
            "sending from {}, keeping its datagrams for {ms} ms at {STALL_AT_S} s",
            socket.local_addr().map_err(|e| e.to_string())?
        );
        let from = Duration::from_secs(STALL_AT_S);
        let to = from + Duration::from_millis(ms);
        let mut packets = Packets::new(stream_id(), rate, FRAMES);
        // Every datagram by its sequence (`Packets` numbers from 0), for
        // the resends.
        let mut sent: HashMap<u32, Vec<u8>> = HashMap::new();
        let mut kept: Vec<Vec<u8>> = Vec::new();
        let (mut seq, mut held, mut resent, mut failed) = (0u32, 0usize, 0u64, 0usize);
        let mut got = vec![0u8; wire::MAX_DATAGRAM];
        while start.elapsed() < until {
            tone(&mut buf);
            let now = start.elapsed();
            let holding = now >= from && now < to;
            if !holding && !kept.is_empty() {
                held += kept.len();
                for b in kept.drain(..) {
                    if socket.send_to(&b, bridge).is_err() {
                        failed += 1;
                    }
                }
            }
            packets.push(&buf, |b| {
                sent.insert(seq, b.to_vec());
                seq = seq.wrapping_add(1);
                if holding {
                    kept.push(b.to_vec());
                } else if socket.send_to(b, bridge).is_err() {
                    failed += 1;
                }
            });
            if !holding {
                resent += answer(&socket, &mut got, &sent, bridge)?;
            }
            chunk += 1;
            pace(chunk);
        }
        if failed > 0 {
            return Err(format!("{failed} datagrams not sent"));
        }
        println!("kept: {held}, resent: {resent}");
        return Ok(());
    }
    match drop_every.filter(|n| *n > 0) {
        None => {
            let mut sender = Sender::new(bind, bridge, rate).map_err(|e| format!("sender: {e}"))?;
            println!(
                "sending from {}",
                sender.local_addr().map_err(|e| e.to_string())?
            );
            while start.elapsed() < until {
                tone(&mut buf);
                sender.send(&buf);
                if let Some(r) = rename.as_mut() {
                    r.tick(&mut sender, ns(start))?;
                }
                chunk += 1;
                pace(chunk);
            }
            if rename
                .as_ref()
                .is_some_and(|r| !matches!(r.step, Step::Done))
            {
                return Err("the rename was not answered before the end".into());
            }
            // The Dante name the bridge told this sender (dstack v0.6.266,
            // #217), as dsend's far status and dtray show it; none from an
            // older bridge.
            println!(
                "dante name: {}",
                sender.stats().dante_name().unwrap_or_default()
            );
        }
        Some(n) => {
            let socket = UdpSocket::bind(bind).map_err(|e| format!("bind: {e}"))?;
            println!(
                "sending from {}, dropping every {n}th datagram",
                socket.local_addr().map_err(|e| e.to_string())?
            );
            socket
                .set_nonblocking(true)
                .map_err(|e| format!("nonblocking: {e}"))?;
            let mut packets = Packets::new(stream_id(), rate, FRAMES);
            let (mut sent, mut asked) = (0u32, 0u64);
            // The sequences never sent (`Packets` numbers its datagrams
            // from 0): only the asks for these are counted.
            let mut dropped = std::collections::HashSet::new();
            let mut got = vec![0u8; wire::MAX_DATAGRAM];
            while start.elapsed() < until {
                tone(&mut buf);
                packets.push(&buf, |b| {
                    let seq = sent;
                    sent = sent.wrapping_add(1);
                    // One the socket did not take (its buffer full, as it
                    // does not block) is lost as well: the bridge asks it
                    // as a dropped one.
                    if u64::from(sent).is_multiple_of(n) || socket.send_to(b, bridge).is_err() {
                        dropped.insert(seq);
                    }
                });
                asked += nacked(&socket, &mut got, &dropped)?;
                chunk += 1;
                pace(chunk);
            }
            println!("dropped: {}, asked: {asked}", dropped.len());
        }
    }
    Ok(())
}

/// The asks of the bridge's NACKs waiting on `socket` for the `dropped`
/// sequences, each one in each NACK (none answered).
fn nacked(
    socket: &UdpSocket,
    got: &mut [u8],
    dropped: &std::collections::HashSet<u32>,
) -> Result<u64, String> {
    let mut asked = 0u64;
    loop {
        match socket.recv_from(got) {
            Ok((len, _)) => {
                if let Ok(Packet::Nack { ranges, .. }) = wire::parse(&got[..len]) {
                    asked += wire::ranges(ranges)
                        .flat_map(|r| (0..u32::from(r.count)).map(move |k| r.first.wrapping_add(k)))
                        .filter(|seq| dropped.contains(seq))
                        .count() as u64;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Ok(asked),
            Err(e) => return Err(format!("receive: {e}")),
        }
    }
}

/// Answers the bridge's NACKs waiting on `socket` from `sent`, each asked
/// datagram sent again marked as a resend; how many went.
fn answer(
    socket: &UdpSocket,
    got: &mut [u8],
    sent: &HashMap<u32, Vec<u8>>,
    bridge: SocketAddr,
) -> Result<u64, String> {
    let mut resent = 0u64;
    loop {
        match socket.recv_from(got) {
            Ok((len, _)) => {
                if let Ok(Packet::Nack { ranges, .. }) = wire::parse(&got[..len]) {
                    let asked: Vec<u32> = wire::ranges(ranges)
                        .flat_map(|r| (0..u32::from(r.count)).map(move |k| r.first.wrapping_add(k)))
                        .collect();
                    for s in asked {
                        if let Some(d) = sent.get(&s) {
                            let mut d = d.clone();
                            wire::mark_resend(&mut d, true);
                            socket
                                .send_to(&d, bridge)
                                .map_err(|e| format!("resend: {e}"))?;
                            resent += 1;
                        }
                    }
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                return Ok(resent);
            }
            Err(e) => return Err(format!("receive: {e}")),
        }
    }
}
