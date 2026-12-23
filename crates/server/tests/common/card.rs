//! Dante devices on 127.0.0.1 for the carried rename's HTTP tests (#164):
//! each answers over ARC (dstack reads and writes it as any device) the
//! channel counts and labels, the subscriptions, a label's rename and a
//! subscription. A subscription is connected as soon as it names a label
//! some card of the site has (case aside), else unresolved. A card may
//! compare labels case aside, as the hardware cards do: it answers OK to a
//! label it has in another case and keeps the old one.

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::UNIX_EPOCH;

use dcontroller::dante::State;
use dstack::arc::op;
use dstack::discover::{Change, Device};
use dstack::wire::{Body, HEADER_LEN, Header, STATUS_ERROR, STATUS_OK, read_u16, reply, string_at};

/// One card: its labels, its subscriptions (`<label>`, `<device>`) and what
/// it was sent, in order.
#[derive(Debug, Default)]
pub struct Card {
    pub name: &'static str,
    pub tx: Vec<String>,
    pub rx: Vec<(String, Option<(String, String)>)>,
    /// It keeps a label that only changes its case.
    pub case_blind: bool,
    /// RX channels (from 1) on "Unexpected system failure" (#325): sent the
    /// same source again they stay so, a removal ends it.
    pub stuck: Vec<usize>,
    /// A removal does not end it either.
    pub incurable: bool,
    /// It answers OK to this many subscriptions and does not take them.
    pub drops: usize,
    /// The same for this many removals.
    pub keeps: usize,
    /// Somebody else subscribes RX2 to this when the next subscription is
    /// dropped.
    pub patch: Option<(String, String)>,
    pub sent: Vec<String>,
}

/// The site's cards.
#[derive(Debug, Clone, Default)]
pub struct Site(Arc<Mutex<Vec<Card>>>);

impl Site {
    /// The cards, for a look or a change in between.
    pub fn cards(&self) -> MutexGuard<'_, Vec<Card>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// What card `n` was sent.
    pub fn sent(&self, n: usize) -> Vec<String> {
        self.cards()[n].sent.clone()
    }

    /// Starts `cards`, each on its own port of 127.0.0.1, and a discovery
    /// that runs for `on_s` seconds and lists them.
    pub fn start(cards: Vec<Card>, on_s: u64) -> (Site, State) {
        let now = UNIX_EPOCH.elapsed().unwrap().as_secs();
        let mut state = State::on_at("lo".into(), Ipv4Addr::LOCALHOST, now - on_s);
        let site = Site::default();
        for (n, card) in cards.into_iter().enumerate() {
            let sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let SocketAddr::V4(arc) = sock.local_addr().unwrap() else {
                unreachable!("bound to an IPv4 address")
            };
            state.apply(Change::Added(device(card.name, arc)));
            site.cards().push(card);
            let site = site.clone();
            // It answers until the test's process ends.
            std::thread::spawn(move || {
                let mut buf = [0u8; 2048];
                loop {
                    let (len, from) = sock.recv_from(&mut buf).unwrap();
                    let (head, body) = Header::parse(&buf[..len]).unwrap();
                    let (status, answer) = site.answer(n, head.op1, body);
                    sock.send_to(&reply(&head, status, &answer), from).unwrap();
                }
            });
        }
        (site, state)
    }

    /// Card `n`'s answer to one request.
    fn answer(&self, n: usize, op1: u16, body: &[u8]) -> (u16, Vec<u8>) {
        let mut cards = self.cards();
        let up = |label: &str, device: &str| {
            cards.iter().any(|c| {
                c.name.eq_ignore_ascii_case(device)
                    && c.tx.iter().any(|l| l.eq_ignore_ascii_case(label))
            })
        };
        let states: Vec<bool> = cards[n]
            .rx
            .iter()
            .map(|(_, s)| s.as_ref().is_some_and(|(l, d)| up(l, d)))
            .collect();
        let card = &mut cards[n];
        // A channel's label, in the request's body from byte `at`.
        let asked = |at: usize| string_at(body, offset(at)).unwrap_or_default().to_owned();
        let channel = |at: usize| usize::from(read_u16(body, at).unwrap()) - 1;
        match op1 {
            op::COUNTS => {
                let mut b = Body::new();
                b.u16(0);
                b.u16(card.tx.len().try_into().unwrap());
                b.u16(card.rx.len().try_into().unwrap());
                (STATUS_OK, b.into_vec())
            }
            op::TX_CHANNELS => (STATUS_OK, tx_channels(card.tx.len())),
            op::TX_NAMES => (STATUS_OK, tx_names(&card.tx)),
            op::RX_CHANNELS => (STATUS_OK, rx_channels(card, &states)),
            op::TX_RENAME => {
                let (n, to) = (channel(4), asked(14));
                card.sent.push(format!("tx {} {to}", n + 1));
                relabel(&mut card.tx[n], to, card.case_blind);
                (STATUS_OK, Vec::new())
            }
            op::RX_RENAME => {
                let (n, to) = (channel(2), asked(10));
                card.sent.push(format!("rx {} {to}", n + 1));
                relabel(&mut card.rx[n].0, to, card.case_blind);
                (STATUS_OK, Vec::new())
            }
            op::RX_UNSUBSCRIBE => {
                let n = channel(4);
                card.sent.push(format!("rx {} removed", n + 1));
                if card.keeps > 0 {
                    card.keeps -= 1;
                } else {
                    card.rx[n].1 = None;
                    if !card.incurable {
                        card.stuck.retain(|s| *s != n + 1);
                    }
                }
                (STATUS_OK, Vec::new())
            }
            op::RX_SUBSCRIBE => {
                let name = |at: usize| string_at(body, read_u16(body, at).unwrap()).unwrap();
                let (n, label, device) = (channel(2), name(4), name(6));
                card.sent.push(format!("rx {} <- {label}@{device}", n + 1));
                if card.drops > 0 {
                    card.drops -= 1;
                    if let Some(by) = card.patch.take() {
                        card.rx[1].1 = Some(by);
                    }
                } else {
                    card.rx[n].1 = Some((label.to_owned(), device.to_owned()));
                }
                (STATUS_OK, Vec::new())
            }
            // Its settings and the like: it has none.
            _ => (STATUS_ERROR, Vec::new()),
        }
    }
}

/// `label` takes `to`, unless the card compares labels case aside and has
/// it already.
fn relabel(label: &mut String, to: String, case_blind: bool) {
    if !(case_blind && label.eq_ignore_ascii_case(&to)) {
        *label = to;
    }
}

/// The packet offset of body byte `at`.
fn offset(at: usize) -> u16 {
    u16::try_from(HEADER_LEN + at).unwrap()
}

/// A page's head: all of its `n` items on it.
fn page(n: usize) -> Body {
    let n = u8::try_from(n).unwrap();
    let mut b = Body::new();
    b.u8(n);
    b.u8(n);
    b
}

/// Channel numbers from 1 for `n` items.
fn numbers(n: usize) -> std::ops::RangeInclusive<u16> {
    1..=u16::try_from(n).unwrap()
}

fn tx_channels(n: usize) -> Vec<u8> {
    let mut b = page(n);
    let items = b.offset();
    b.zeros(8 * n);
    let format = b.offset();
    b.u32(48_000);
    b.u16(0);
    b.u16(24);
    b.zeros(8);
    for id in numbers(n) {
        let default = b.cstr(&format!("{id:02}"));
        let at = items + 8 * (id - 1);
        b.set_u16(at, id);
        b.set_u16(at + 4, format);
        b.set_u16(at + 6, default);
    }
    b.into_vec()
}

fn tx_names(labels: &[String]) -> Vec<u8> {
    let mut b = page(labels.len());
    let items = b.offset();
    b.zeros(6 * labels.len());
    for (id, label) in numbers(labels.len()).zip(labels) {
        let name = b.cstr(label);
        let at = items + 6 * (id - 1);
        b.set_u16(at, id);
        b.set_u16(at + 2, id);
        b.set_u16(at + 4, name);
    }
    b.into_vec()
}

fn rx_channels(card: &Card, up: &[bool]) -> Vec<u8> {
    let rx = &card.rx;
    let mut b = page(rx.len());
    let items = b.offset();
    b.zeros(20 * rx.len());
    for ((id, (label, source)), up) in numbers(rx.len()).zip(rx).zip(up) {
        let at = items + 20 * (id - 1);
        b.set_u16(at, id);
        let label = b.cstr(label);
        b.set_u16(at + 10, label);
        if let Some((tx, device)) = source {
            let tx = b.cstr(tx);
            b.set_u16(at + 6, tx);
            let device = b.cstr(device);
            b.set_u16(at + 8, device);
            // Unexpected system failure; subscribed (unicast), connected;
            // or Unresolved.
            let status: u32 = match up {
                _ if card.stuck.contains(&usize::from(id)) => 255,
                true => 0x0101_0009,
                false => 1,
            };
            b.set_bytes(at + 12, &status.to_be_bytes());
        }
    }
    b.into_vec()
}

fn device(name: &str, arc: SocketAddrV4) -> Device {
    Device {
        name: name.into(),
        arc,
        dbc: None,
        cmc: None,
        device_id: None,
        txt: std::collections::BTreeMap::new(),
    }
}
