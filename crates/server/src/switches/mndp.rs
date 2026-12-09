//! MNDP, MikroTik's neighbour discovery (#215): every RouterOS device
//! announces itself on UDP 5678 to the LAN's broadcast, about once a
//! minute. An announcement is a 4-byte head (2 bytes, then a sequence
//! number) and type-length-value fields, both big-endian `u16`. Only
//! listened to: nothing is ever sent.

use std::net::Ipv4Addr;

/// The port MNDP announces on.
pub const PORT: u16 = 5678;

/// One device's announcement, as far as the reader needs it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Announce {
    /// The announcing interface's MAC, `aa:bb:cc:dd:ee:ff`.
    pub mac: String,
    pub identity: String,
    pub version: String,
    pub platform: String,
    pub board: String,
    /// Its IPv4 as it says; `None`: it named none.
    pub ipv4: Option<Ipv4Addr>,
    /// The interface it announced from (`bridge/ether3`, `vlan::89::basic`).
    pub interface: String,
}

const MAC: u16 = 1;
const IDENTITY: u16 = 5;
const VERSION: u16 = 7;
const PLATFORM: u16 = 8;
const BOARD: u16 = 12;
const INTERFACE: u16 = 16;
const IPV4: u16 = 17;

/// A MAC's six bytes as text, lower case with colons.
pub fn mac_text(b: &[u8]) -> String {
    b.iter()
        .map(|x| format!("{x:02x}"))
        .collect::<Vec<_>>()
        .join(":")
}

/// The announcement in `packet`; `None` for anything else (a too short
/// packet, a field running past its end, no identity: Winbox's discovery
/// request is four zero bytes).
pub fn parse(packet: &[u8]) -> Option<Announce> {
    let mut a = Announce::default();
    let mut i = 4;
    if packet.len() < i {
        return None;
    }
    while i + 4 <= packet.len() {
        let kind = u16::from_be_bytes([packet[i], packet[i + 1]]);
        let len = usize::from(u16::from_be_bytes([packet[i + 2], packet[i + 3]]));
        let start = i + 4;
        let value = packet.get(start..start + len)?;
        let text = || String::from_utf8_lossy(value).trim().to_owned();
        match kind {
            MAC if len == 6 => a.mac = mac_text(value),
            IDENTITY => a.identity = text(),
            VERSION => a.version = text(),
            PLATFORM => a.platform = text(),
            BOARD => a.board = text(),
            INTERFACE => a.interface = text(),
            IPV4 if len == 4 => {
                a.ipv4 = Some(Ipv4Addr::new(value[0], value[1], value[2], value[3]))
            }
            _ => {}
        }
        i = start + len;
    }
    (!a.identity.is_empty()).then_some(a)
}

/// Whether `from` lies in the IPv4 network of `addr`/`mask`: an
/// announcement heard from another network (the Dante leg) is not read.
pub fn on_network(from: Ipv4Addr, addr: Ipv4Addr, mask: Ipv4Addr) -> bool {
    let m = u32::from(mask);
    u32::from(from) & m == u32::from(addr) & m
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An announcement as `router_snv` sent it (8.12.2026, read on the box),
    /// fields in its own order.
    pub(crate) fn router() -> Vec<u8> {
        let mut p = vec![0x4f, 0x23, 0x00, 0x00];
        let mut f = |k: u16, v: &[u8]| {
            p.extend_from_slice(&k.to_be_bytes());
            p.extend_from_slice(&u16::try_from(v.len()).unwrap().to_be_bytes());
            p.extend_from_slice(v);
        };
        f(1, &[0x74, 0x4d, 0x28, 0x88, 0xe0, 0x4d]);
        f(5, b"router_snv");
        f(7, b"7.25.1 2026-11-02 12:39:53");
        f(8, b"MikroTik");
        f(10, &[0x2d, 0x22, 0x04, 0x00]);
        f(11, b"CUDK-NRB6");
        f(12, b"CRS320-8P-8B-4S+");
        f(14, &[0]);
        f(16, b"vlan::89::basic");
        f(18, &[0]);
        f(19, b"y");
        f(17, &[10, 77, 8, 1]);
        p
    }

    #[test]
    fn a_routeros_announcement_reads_as_its_identity_board_and_address() {
        let a = parse(&router()).unwrap();
        assert_eq!(a.identity, "router_snv");
        assert_eq!(a.mac, "74:4d:28:88:e0:4d");
        assert_eq!(a.board, "CRS320-8P-8B-4S+");
        assert_eq!(a.version, "7.25.1 2026-11-02 12:39:53");
        assert_eq!(a.platform, "MikroTik");
        assert_eq!(a.interface, "vlan::89::basic");
        assert_eq!(a.ipv4, Some(Ipv4Addr::new(10, 77, 8, 1)));
    }

    #[test]
    fn a_short_or_broken_packet_or_a_discovery_request_is_no_announcement() {
        assert_eq!(parse(&[]), None);
        assert_eq!(parse(&[0, 0, 0, 0]), None);
        // A field that runs past the end.
        let mut p = router();
        p.extend_from_slice(&[0, 5, 0, 40, b'x']);
        assert_eq!(parse(&p), None);
        // No identity.
        let mut p = vec![0, 0, 0, 1, 0, 1, 0, 6];
        p.extend_from_slice(&[1, 2, 3, 4, 5, 6]);
        assert_eq!(parse(&p), None);
        // A MAC of the wrong size is left out, the rest kept.
        let mut p = vec![0, 0, 0, 1, 0, 1, 0, 2, 1, 2, 0, 5, 0, 2];
        p.extend_from_slice(b"sw");
        let a = parse(&p).unwrap();
        assert_eq!(
            (a.identity.as_str(), a.mac.as_str(), a.ipv4),
            ("sw", "", None)
        );
    }

    #[test]
    fn only_an_announcement_from_the_lan_is_taken() {
        let lan = (
            Ipv4Addr::new(10, 77, 9, 205),
            Ipv4Addr::new(255, 255, 254, 0),
        );
        assert!(on_network(Ipv4Addr::new(10, 77, 8, 1), lan.0, lan.1));
        assert!(on_network(Ipv4Addr::new(10, 77, 9, 2), lan.0, lan.1));
        // The Dante leg's network.
        assert!(!on_network(Ipv4Addr::new(10, 77, 7, 1), lan.0, lan.1));
    }
}
