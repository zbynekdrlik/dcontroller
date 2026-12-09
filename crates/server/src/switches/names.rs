//! A device's name from its MAC (#215): the Dante devices that report it
//! (one PC can carry several), else the names the box knows for it (a
//! MikroTik's identity, this box, a video node or a rig service by its
//! address), its address from the box's ARP table, its maker from the
//! IEEE register (`/usr/share/ieee-data/oui.txt`, ieee-data), or the MAC.

use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::path::Path;

use dcontroller_api::switch::PortMac;

/// The IEEE register on Ubuntu (package ieee-data).
pub const OUI_FILE: &str = "/usr/share/ieee-data/oui.txt";

/// The makers by the first three bytes of a MAC.
pub type Oui = BTreeMap<[u8; 3], String>;

/// What the box knows to name MACs with, gathered once per MAC round.
#[derive(Debug, Clone, Default)]
pub struct Known {
    /// MAC → the Dante devices reporting it.
    pub dante: BTreeMap<String, Vec<String>>,
    /// MAC → a name of the box's own (a MikroTik's identity, this box).
    pub hosts: BTreeMap<String, String>,
    /// MAC → IPv4, from the box's ARP table.
    pub arp: BTreeMap<String, Ipv4Addr>,
    /// IPv4 → a name (a Dante device, a video node, a rig service).
    pub by_ip: BTreeMap<Ipv4Addr, String>,
    pub oui: Oui,
}

/// `aa:bb:…` as its first three bytes.
fn prefix(mac: &str) -> Option<[u8; 3]> {
    let mut b = mac.split([':', '-']).map(|x| u8::from_str_radix(x, 16));
    Some([b.next()?.ok()?, b.next()?.ok()?, b.next()?.ok()?])
}

/// A maker's name shortened: the register's legal forms and the words
/// after a comma left out ("Shenzhen China Dragon Technology Co.,Ltd." →
/// "Shenzhen China Dragon").
pub fn short_vendor(name: &str) -> String {
    const DROP: &[&str] = &[
        "co",
        "co.",
        "ltd",
        "ltd.",
        "inc",
        "inc.",
        "corp",
        "corp.",
        "corporation",
        "gmbh",
        "llc",
        "limited",
        "technology",
        "technologies",
        "electronic",
        "electronics",
        "ag",
        "kg",
        "pty",
        "pte",
        "s.a.",
        "b.v.",
        "s.r.o.",
        "a.s.",
        "&",
    ];
    let head = name.split(',').next().unwrap_or(name);
    let mut words: Vec<&str> = head.split_whitespace().collect();
    // The register cuts some names short ("Audinate Pty L"): a last
    // single letter goes too.
    while words.last().is_some_and(|w| {
        DROP.contains(&w.to_ascii_lowercase().as_str())
            || (words.len() > 1 && w.chars().count() == 1)
    }) {
        words.pop();
    }
    if words.is_empty() {
        name.trim().to_owned()
    } else {
        words.join(" ")
    }
}

/// The register's text: one `XX-XX-XX   (hex)\t\tMaker` line per prefix.
pub fn parse_oui(text: &str) -> Oui {
    text.lines()
        .filter_map(|l| {
            let (head, maker) = l.split_once("(hex)")?;
            let p = prefix(head.trim())?;
            let maker = maker.trim();
            (!maker.is_empty()).then(|| (p, short_vendor(maker)))
        })
        .collect()
}

/// The register from `path`; empty (no makers named) when it cannot be
/// read, which the caller logs once.
pub fn load_oui(path: &Path) -> Result<Oui, String> {
    std::fs::read_to_string(path)
        .map(|t| parse_oui(&t))
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// The box's ARP table (`/proc/net/arp`): each complete entry's MAC and
/// IPv4, the address on `lan` first when a MAC has several (a PC with a
/// Dante leg answers on both).
pub fn parse_arp(text: &str, lan: &str) -> BTreeMap<String, Ipv4Addr> {
    let mut out: BTreeMap<String, (bool, Ipv4Addr)> = BTreeMap::new();
    for l in text.lines().skip(1) {
        let f: Vec<&str> = l.split_whitespace().collect();
        let [ip, _hw, flags, mac, _mask, dev, ..] = f.as_slice() else {
            continue;
        };
        // Flag 0x2: complete.
        let complete =
            u32::from_str_radix(flags.trim_start_matches("0x"), 16).is_ok_and(|x| x & 0x2 != 0);
        let mac = mac.to_ascii_lowercase();
        let Ok(ip) = ip.parse::<Ipv4Addr>() else {
            continue;
        };
        if !complete || mac == "00:00:00:00:00:00" {
            continue;
        }
        let on_lan = *dev == lan;
        if out.get(&mac).is_none_or(|(was_lan, _)| on_lan && !was_lan) {
            out.insert(mac, (on_lan, ip));
        }
    }
    out.into_iter().map(|(m, (_, ip))| (m, ip)).collect()
}

/// A MAC written as the reader keeps it: lower case with colons.
pub fn norm(mac: &str) -> String {
    mac.trim().to_ascii_lowercase().replace('-', ":")
}

impl Known {
    /// What is known of `mac`: its Dante devices, its address, its maker,
    /// and the name shown.
    pub fn name(&self, mac: &str) -> PortMac {
        let mut dante = self.dante.get(mac).cloned().unwrap_or_default();
        dante.sort_by_key(|d| d.to_lowercase());
        dante.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        let ip = self.arp.get(mac).copied();
        let host = self
            .hosts
            .get(mac)
            .cloned()
            .or_else(|| ip.and_then(|ip| self.by_ip.get(&ip).cloned()))
            // The one Dante device of the MAC is already its name.
            .filter(|h| !dante.iter().any(|d| d.eq_ignore_ascii_case(h)) || dante.len() > 1);
        let vendor = prefix(mac).and_then(|p| self.oui.get(&p).cloned());
        let ip_text = ip.map(|i| i.to_string());
        let name = match (&host, dante.is_empty(), &ip_text, &vendor) {
            (Some(h), false, _, _) => format!("{h} · {}", dante.join(", ")),
            (None, false, _, _) => dante.join(", "),
            (Some(h), true, Some(ip), _) => format!("{h} · {ip}"),
            (Some(h), true, None, _) => h.clone(),
            (None, true, Some(ip), Some(v)) => format!("{ip} · {v}"),
            (None, true, Some(ip), None) => ip.clone(),
            (None, true, None, Some(v)) => v.clone(),
            (None, true, None, None) => mac.to_owned(),
        };
        PortMac {
            mac: mac.to_owned(),
            name,
            dante,
            ip: ip_text,
            vendor,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known() -> Known {
        let mut k = Known::default();
        // The FOH PC: one NIC, three Dante devices.
        k.dante.insert(
            "74:56:3c:30:69:7e".into(),
            vec![
                "band-asio-dante".into(),
                "ABLETON-FOH-dsend".into(),
                "ABLETON-FOH-dlisten".into(),
            ],
        );
        k.dante
            .insert("00:1d:c1:08:02:14".into(), vec!["dsg".into()]);
        k.hosts
            .insert("08:55:31:cd:3e:85".into(), "poe-switch".into());
        k.hosts
            .insert("6a:1d:ef:57:b0:2f".into(), "companion-snv".into());
        k.dante.insert(
            "6a:1d:ef:57:b0:2f".into(),
            vec!["zbynek-nb-bridge".into(), "marek-nb-bridge".into()],
        );
        k.arp
            .insert("08:55:31:cd:3e:85".into(), Ipv4Addr::new(10, 77, 9, 127));
        k.arp
            .insert("e0:4c:68:01:02:03".into(), Ipv4Addr::new(10, 77, 9, 62));
        k.arp
            .insert("28:94:01:7c:4f:43".into(), Ipv4Addr::new(10, 77, 9, 212));
        k.arp
            .insert("00:24:27:15:e4:da".into(), Ipv4Addr::new(10, 77, 9, 33));
        k.by_ip.insert(Ipv4Addr::new(10, 77, 9, 62), "cam2".into());
        k.oui = parse_oui(
            "OUI/MA-L                                                    Organization\n\
             company_id                                                  Organization\n\
             \n\
             00-24-27   (hex)\t\tSSI COMPUTER Corp\n\
             002427     (base 16)\t\tSSI COMPUTER Corp\n\
             E0-4C-68   (hex)\t\tShenzhen China Dragon Technology Co.,Ltd.\n",
        );
        k
    }

    #[test]
    fn one_mac_carries_all_its_dante_devices_under_its_pc_name() {
        let k = known();
        let pc = k.name("74:56:3c:30:69:7e");
        assert_eq!(
            pc.dante,
            [
                "ABLETON-FOH-dlisten",
                "ABLETON-FOH-dsend",
                "band-asio-dante"
            ]
        );
        assert_eq!(
            pc.name,
            "ABLETON-FOH-dlisten, ABLETON-FOH-dsend, band-asio-dante"
        );
        // This box: its host name first, then the Dante devices it holds.
        assert_eq!(
            k.name("6a:1d:ef:57:b0:2f").name,
            "companion-snv · marek-nb-bridge, zbynek-nb-bridge"
        );
        assert_eq!(k.name("00:1d:c1:08:02:14").name, "dsg");
    }

    #[test]
    fn a_mac_without_dante_is_named_by_host_then_address_then_maker() {
        let k = known();
        assert_eq!(k.name("08:55:31:cd:3e:85").name, "poe-switch · 10.77.9.127");
        // A video node by its address.
        assert_eq!(k.name("e0:4c:68:01:02:03").name, "cam2 · 10.77.9.62");
        assert_eq!(
            k.name("e0:4c:68:01:02:03").vendor.as_deref(),
            Some("Shenzhen China Dragon")
        );
        assert_eq!(
            k.name("00:24:27:15:e4:da").name,
            "10.77.9.33 · SSI COMPUTER"
        );
        assert_eq!(k.name("28:94:01:7c:4f:43").name, "10.77.9.212");
        assert_eq!(k.name("e0:4c:68:aa:bb:cc").name, "Shenzhen China Dragon");
        assert_eq!(k.name("02:00:00:00:00:01").name, "02:00:00:00:00:01");
    }

    #[test]
    fn the_register_and_the_arp_table_read_as_the_box_writes_them() {
        let oui = known().oui;
        assert_eq!(oui.len(), 2, "{oui:?}");
        assert_eq!(oui[&[0xe0, 0x4c, 0x68]], "Shenzhen China Dragon");
        let arp = parse_arp(
            "IP address       HW type     Flags       HW address            Mask     Device\n\
             10.77.8.1        0x1         0x2         74:4D:28:88:E0:4D     *        enp2s0\n\
             10.77.9.99       0x1         0x0         00:00:00:00:00:00     *        enp2s0\n\
             10.77.7.20       0x1         0x2         00:1d:c1:08:02:14     *        enp2s0.70\n\
             10.77.7.9        0x1         0x2         74:56:3c:30:69:7e     *        enp2s0.70\n\
             10.77.9.9        0x1         0x2         74:56:3c:30:69:7e     *        enp2s0\n\
             10.77.7.10       0x1         0x2         74:56:3c:30:69:7e     *        enp2s0.70\n",
            "enp2s0",
        );
        assert_eq!(arp.len(), 3);
        assert_eq!(arp["74:4d:28:88:e0:4d"], Ipv4Addr::new(10, 77, 8, 1));
        // A PC on the LAN and the Dante leg: its LAN address.
        assert_eq!(arp["74:56:3c:30:69:7e"], Ipv4Addr::new(10, 77, 9, 9));
        // Only on the Dante leg: that address.
        assert_eq!(arp["00:1d:c1:08:02:14"], Ipv4Addr::new(10, 77, 7, 20));
        assert_eq!(norm("00-1D-C1-08-02-14"), "00:1d:c1:08:02:14");
        assert_eq!(short_vendor("Routerboard.com"), "Routerboard.com");
        assert_eq!(
            short_vendor("Sennheiser electronic GmbH & Co. KG"),
            "Sennheiser"
        );
        assert_eq!(short_vendor("Audinate Pty Ltd"), "Audinate");
        assert_eq!(short_vendor("Audinate Pty L"), "Audinate");
        // Nothing left: the whole name.
        assert_eq!(short_vendor("Co., Ltd."), "Co., Ltd.");
    }

    #[test]
    fn a_missing_register_says_why() {
        let e = load_oui(Path::new("/nonexistent/oui.txt")).unwrap_err();
        assert!(e.starts_with("/nonexistent/oui.txt: "), "{e}");
    }
}
