//! E2E helper (#175): changes an RX subscription of a device the way another
//! controller would (Dante Controller, a mixer), straight over ARC through
//! dstack from its own address, not through dcontroller.
//!
//! Usage: arc_subscribe <our ip> <device ARC ip:port> <rx channel> <tx channel> <tx device>
//! (`-` `-` removes the subscription). Prints the source read back
//! (`channel@device`, or `none`); exits 1 on any error.

use std::sync::atomic::{AtomicBool, AtomicU16};

use dstack::arc::client::{REPLY_TIMEOUT, Udp};
use dstack::arc::control;
use dstack::ctl::Requests;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [ip, arc, rx, tx_channel, tx_device] = args.as_slice() else {
        anyhow::bail!(
            "usage: arc_subscribe <our ip> <device ARC ip:port> <rx channel> <tx channel|-> <tx device|->"
        );
    };
    let rx: u16 = rx.parse()?;
    let (seq, requests, stop) = (
        AtomicU16::new(1),
        Requests::default(),
        AtomicBool::new(false),
    );
    let mut udp = Udp::open(
        ip.parse()?,
        arc.parse()?,
        &seq,
        REPLY_TIMEOUT,
        &requests,
        &stop,
    )?;
    if tx_channel == "-" {
        control::unsubscribe(&mut udp, rx)?;
    } else {
        control::subscribe(&mut udp, rx, tx_channel, tx_device)?;
    }
    let now = control::rx_channels(&mut udp)?;
    let read = now
        .iter()
        .find(|r| r.channel == rx)
        .ok_or_else(|| anyhow::anyhow!("no RX channel {rx}"))?;
    match (&read.tx_channel, &read.tx_device) {
        (Some(c), Some(d)) => println!("{c}@{d}"),
        _ => println!("none"),
    }
    Ok(())
}
