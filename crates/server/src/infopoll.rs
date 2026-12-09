//! One reader on the info port (UDP 8700) of every listed device, shared
//! by the clock reader (#124) and the resend reader (#219): a socket on
//! the Dante address (made again when that address changes), a schedule
//! per device ([`Peer`] at a [`Cadence`]: an answering device every few
//! seconds, a quiet one rarely), and what each ask came to ([`Heard`]),
//! handed to the reader, which keeps and logs what it read.

use std::collections::HashMap;
use std::net::{Ipv4Addr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use dstack::discover::Device;
use dstack::info::client::{self, InfoError};
use tracing::{info, warn};

use crate::dante;

/// How often a reader asks a device: every `every` while it answers; after
/// `misses` unanswered reads in a row (or one, when it never answered)
/// only every `retry_quiet`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cadence {
    pub every: Duration,
    pub retry_quiet: Duration,
    pub misses: u32,
}

/// What a reader knows of one listed device.
#[derive(Debug, Default)]
pub struct Peer {
    /// It answered last time it was asked.
    pub answers: bool,
    /// When it is asked next; `None`: now.
    pub next: Option<Instant>,
    /// Unanswered reads in a row while answering.
    pub misses: u32,
}

impl Peer {
    /// Takes a reply read at `now`.
    pub fn answered_at(&mut self, now: Instant, c: Cadence) {
        self.answers = true;
        self.misses = 0;
        self.next = Some(now + c.every);
    }

    /// Takes a read with no reply at `now`.
    pub fn quiet_at(&mut self, now: Instant, c: Cadence) {
        if self.answers {
            self.misses += 1;
            if self.misses < c.misses {
                self.next = Some(now + c.every);
                return;
            }
            self.answers = false;
            self.misses = 0;
        }
        self.next = Some(now + c.retry_quiet);
    }
}

/// Which due devices one round asks (#219). A device known not to answer
/// (asked, no reply) costs the whole wait, so one of them a round: a rig
/// of many other devices never holds up the reads of those that answer. A
/// device never asked is asked at once (the first round reads every
/// device, as a start always did); one the ask cannot reach (no device
/// id) takes no turn.
#[derive(Debug, Default)]
pub struct Turns {
    quiet_asked: bool,
}

impl Turns {
    fn known_quiet(peer: &Peer) -> bool {
        !peer.answers && peer.next.is_some()
    }

    /// Whether `peer` is asked now.
    pub fn take(&self, peer: &Peer, now: Instant) -> bool {
        peer.next.is_none_or(|n| n <= now) && !(Turns::known_quiet(peer) && self.quiet_asked)
    }

    /// `peer` was asked (as it stood before the reply).
    pub fn asked(&mut self, peer: &Peer) {
        if Turns::known_quiet(peer) {
            self.quiet_asked = true;
        }
    }
}

/// What one ask of one device came to.
#[derive(Debug)]
pub enum Heard<T> {
    /// A reply. `first`: the first since the device was quiet (or ever);
    /// `asked`: when the ask went out (a read made after it is newer).
    Reply {
        value: T,
        first: bool,
        asked: Instant,
    },
    /// It answered before and stopped, after `Cadence::misses` asks.
    Stopped,
    /// No reply from a device that has not answered (asked again only
    /// after `Cadence::retry_quiet`).
    Quiet,
    /// A reply that does not read, or a socket error.
    Failed(InfoError),
}

/// One reader's socket and schedule.
pub struct Poll {
    name: &'static str,
    cadence: Cadence,
    peers: HashMap<String, Peer>,
    sock: Option<(Ipv4Addr, UdpSocket)>,
}

impl Poll {
    /// A reader named `name` in the log.
    pub fn new(name: &'static str, cadence: Cadence) -> Poll {
        Poll {
            name,
            cadence,
            peers: HashMap::new(),
            sock: None,
        }
    }

    /// One round over the listed devices: each one [`Turns`] gives a turn
    /// is asked with `ask` (`None`: not asked now, e.g. no device id yet)
    /// and what it came to goes to `on`. Gives the listed devices' keys
    /// (their names in lower case), for the reader to drop what it keeps
    /// of the others.
    pub fn round<T>(
        &mut self,
        dante: &dante::Shared,
        stop: &AtomicBool,
        mut ask: impl FnMut(&UdpSocket, &Device) -> Option<Result<T, InfoError>>,
        mut on: impl FnMut(&Device, Heard<T>),
    ) -> Vec<String> {
        let (ip, devices) = {
            let st = dante.read().unwrap_or_else(|e| e.into_inner());
            (st.our_ip(), st.with_latency())
        };
        let keys: Vec<String> = devices
            .iter()
            .map(|(d, _)| d.name.to_ascii_lowercase())
            .collect();
        self.peers.retain(|k, _| keys.contains(k));
        if self.sock.as_ref().map(|(a, _)| Some(*a)) != Some(ip) {
            let name = self.name;
            self.sock = ip.and_then(|ip| match client::unicast_socket(ip) {
                Ok(s) => {
                    info!(%ip, reader = name, "info port: asking from the Dante address");
                    Some((ip, s))
                }
                Err(e) => {
                    warn!(%ip, reader = name, error = %e, "info port: no socket");
                    None
                }
            });
        }
        let Some((_, sock)) = &self.sock else {
            return keys;
        };
        let mut turns = Turns::default();
        for (d, _) in &devices {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let peer = self.peers.entry(d.name.to_ascii_lowercase()).or_default();
            if !turns.take(peer, Instant::now()) {
                continue;
            }
            let asked = Instant::now();
            let Some(r) = ask(sock, d) else {
                continue;
            };
            turns.asked(peer);
            let heard = match r {
                Ok(value) => {
                    let first = !peer.answers;
                    peer.answered_at(Instant::now(), self.cadence);
                    Heard::Reply {
                        value,
                        first,
                        asked,
                    }
                }
                Err(InfoError::Timeout { .. }) => {
                    let was = peer.answers;
                    peer.quiet_at(Instant::now(), self.cadence);
                    match (was, peer.answers) {
                        (true, false) => Heard::Stopped,
                        (false, _) => Heard::Quiet,
                        // A miss it is still given time for.
                        (true, true) => continue,
                    }
                }
                Err(e) => {
                    peer.quiet_at(Instant::now(), self.cadence);
                    Heard::Failed(e)
                }
            };
            on(d, heard);
        }
        keys
    }
}

/// Waits a second, or less when `stop` is set.
pub fn pause(stop: &AtomicBool) {
    let until = Instant::now() + Duration::from_secs(1);
    while Instant::now() < until && !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const C: Cadence = Cadence {
        every: Duration::from_secs(5),
        retry_quiet: Duration::from_secs(300),
        misses: 2,
    };

    /// One round over `peers` (each with whether the ask reaches it and
    /// whether it answers): the ones asked, the peers moved on as a round
    /// moves them.
    fn round(peers: &mut [(Peer, bool, bool)], now: Instant) -> Vec<usize> {
        let mut turns = Turns::default();
        let mut out = Vec::new();
        for (i, (p, reach, answers)) in peers.iter_mut().enumerate() {
            if !turns.take(p, now) || !*reach {
                continue;
            }
            turns.asked(p);
            out.push(i);
            if *answers {
                p.answered_at(now, C);
            } else {
                p.quiet_at(now, C);
            }
        }
        out
    }

    #[test]
    fn one_device_known_quiet_is_asked_a_round_and_none_is_left_out() {
        let t = Instant::now();
        // A device with no id first, two that never answer, one that does.
        let mut peers = vec![
            (Peer::default(), false, false),
            (Peer::default(), true, false),
            (Peer::default(), true, false),
            (Peer::default(), true, true),
        ];
        // Never asked: every device it reaches is asked in the first round.
        assert_eq!(round(&mut peers, t), [1, 2, 3]);
        // Known quiet, due again after the long wait: one of them a round,
        // the one that answers every round; the one with no id never
        // takes a turn.
        let later = t + C.retry_quiet;
        assert_eq!(round(&mut peers, later), [1, 3]);
        assert_eq!(round(&mut peers, later + C.every), [2, 3]);
        assert_eq!(round(&mut peers, later + 2 * C.every), [3]);
        // One that answered and then stops is asked every round until its
        // misses run out, then it is known quiet.
        peers[3].2 = false;
        let then = later + 3 * C.every;
        assert_eq!(round(&mut peers, then), [3]);
        assert!(peers[3].0.answers);
        assert_eq!(round(&mut peers, then + C.every), [3]);
        assert!(!peers[3].0.answers);
        assert_eq!(peers[3].0.next, Some(then + C.every + C.retry_quiet));
    }

    #[test]
    fn a_device_that_stops_answering_is_asked_rarely_after_a_few_misses() {
        let c = Cadence {
            every: Duration::from_secs(2),
            retry_quiet: Duration::from_secs(300),
            misses: 3,
        };
        let t = Instant::now();
        let mut p = Peer::default();
        // Never answered: asked again only after the long wait.
        p.quiet_at(t, c);
        assert_eq!(p.next, Some(t + c.retry_quiet));
        p.answered_at(t, c);
        assert_eq!((p.answers, p.next), (true, Some(t + c.every)));
        for _ in 1..c.misses {
            p.quiet_at(t, c);
            assert!(p.answers);
            assert_eq!(p.next, Some(t + c.every));
        }
        p.quiet_at(t, c);
        assert!(!p.answers);
        assert_eq!(p.next, Some(t + c.retry_quiet));
    }
}
