//! A far sender for tests (#190), until dsend's `--bridge` is released: a
//! 1 kHz tone at -12 dBFS on both channels to a bridge, in real time.
//!
//! Usage: `far_send <bind ip:port> <bridge ip:port> <seconds> [drop every n-th datagram]`
//!
//! With a drop, every n-th datagram is never sent and no NACK is answered
//! (no resend brings it): the bridge conceals it, so a test sees its
//! warning.
//!
//! Without a drop it prints `dante name: <name>` at the end: the Dante name
//! the bridge sent it (empty when none came).

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use std::net::UdpSocket;

use dstack_far::send::{FRAMES, Packets, Sender, stream_id};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 3 {
        return Err(
            "usage: far_send <bind ip:port> <bridge ip:port> <seconds> [drop every n]".into(),
        );
    }
    let bind: SocketAddr = args[0].parse().map_err(|e| format!("bind: {e}"))?;
    let bridge: SocketAddr = args[1].parse().map_err(|e| format!("bridge: {e}"))?;
    let seconds: u64 = args[2].parse().map_err(|e| format!("seconds: {e}"))?;
    let drop_every: Option<u64> = args
        .get(3)
        .map(|a| a.parse().map_err(|e| format!("drop every: {e}")))
        .transpose()?;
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
                chunk += 1;
                pace(chunk);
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
            let mut packets = Packets::new(stream_id(), rate, FRAMES);
            let mut sent = 0u64;
            while start.elapsed() < until {
                tone(&mut buf);
                packets.push(&buf, |b| {
                    sent += 1;
                    if !sent.is_multiple_of(n) {
                        let _ = socket.send_to(b, bridge);
                    }
                });
                chunk += 1;
                pace(chunk);
            }
        }
    }
    Ok(())
}
