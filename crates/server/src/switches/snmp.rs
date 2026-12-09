//! What the reader asks a switch over SNMP v2c (#215), read-only GETBULK
//! walks through `csnmp` (never a SET): the port counters every read, the
//! port names and the MAC table every third. The walks' answers are parsed
//! here into plain maps by `ifIndex`, so the parsing is tested without a
//! switch.

use std::collections::{BTreeMap, BTreeSet};

use csnmp::{ObjectIdentifier, ObjectValue, Snmp2cClient, SnmpClientError};

use super::rates::Counters;

/// IF-MIB `ifName`, `ifAlias` (ifXTable), `ifType`, `ifOperStatus`.
pub const IF_NAME: &str = "1.3.6.1.2.1.31.1.1.1.1";
pub const IF_ALIAS: &str = "1.3.6.1.2.1.31.1.1.1.18";
pub const IF_TYPE: &str = "1.3.6.1.2.1.2.2.1.3";
pub const IF_OPER: &str = "1.3.6.1.2.1.2.2.1.8";
/// `ifHighSpeed`, Mbit/s.
pub const IF_HIGH_SPEED: &str = "1.3.6.1.2.1.31.1.1.1.15";
/// `ifHCInOctets` / `ifHCOutOctets` (Counter64).
pub const IF_HC_IN: &str = "1.3.6.1.2.1.31.1.1.1.6";
pub const IF_HC_OUT: &str = "1.3.6.1.2.1.31.1.1.1.10";
/// `ifInErrors` / `ifOutDiscards` (Counter32).
pub const IF_IN_ERRORS: &str = "1.3.6.1.2.1.2.2.1.14";
pub const IF_OUT_DISCARDS: &str = "1.3.6.1.2.1.2.2.1.19";
/// MIKROTIK-MIB `mtxrInterfaceStatsRxFCSError` (Counter64): RouterOS
/// serves no EtherLike-MIB FCS column (read on SNV 8.12.2026).
pub const MT_FCS: &str = "1.3.6.1.4.1.14988.1.1.14.1.1.45";
/// BRIDGE-MIB `dot1dBasePortIfIndex`: a bridge port's `ifIndex`.
pub const BASE_PORT_IF: &str = "1.3.6.1.2.1.17.1.4.1.2";
/// Q-BRIDGE-MIB `dot1qTpFdbPort` / `dot1qTpFdbStatus`, indexed by
/// (VLAN, MAC). The BRIDGE-MIB table (`dot1dTpFdbPort`) on RouterOS
/// 7.23–7.25 comes back in VLAN blocks with MACs repeated and out of
/// order (#215, 9.12.2026), so it is never read.
pub const Q_FDB_PORT: &str = "1.3.6.1.2.1.17.7.1.2.2.1.2";
pub const Q_FDB_STATUS: &str = "1.3.6.1.2.1.17.7.1.2.2.1.3";
/// MIKROTIK-MIB neighbour table: each neighbour's MAC and identity (its
/// interface column names the VLAN interface, never the port).
pub const MT_NEIGHBOR_MAC: &str = "1.3.6.1.4.1.14988.1.1.11.1.1.3";
pub const MT_NEIGHBOR_IDENTITY: &str = "1.3.6.1.4.1.14988.1.1.11.1.1.6";

/// The `ifType`s of the ports shown: ethernet (`ethernetCsmacd`), a
/// bond (`ieee8023adLag`) and wireless (`ieee80211`): what a device can be
/// learned on. A bridge, VLAN or loopback is none.
pub const PORT_TYPES: [i32; 3] = [6, 161, 71];
/// `dot1qTpFdbStatus` of a MAC learned on a port (not the switch's own).
pub const LEARNED: i32 = 3;
/// Rows a GETBULK asks for: a switch's table of ~30 interfaces in one
/// answer, well inside the client's 9000-byte receive buffer.
pub const REPEAT: u32 = 32;

/// A walk's answer: every value under the column asked for.
pub type Walked = BTreeMap<ObjectIdentifier, ObjectValue>;

/// One interface's names and kind.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Iface {
    pub index: u32,
    pub name: String,
    pub alias: String,
    /// A port a device can be on ([`PORT_TYPES`]): not a bridge, VLAN or
    /// loopback.
    pub physical: bool,
}

/// One read of a switch's ports.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Read {
    pub counters: BTreeMap<u32, Counters>,
    pub up: BTreeMap<u32, bool>,
    pub speed_mbit: BTreeMap<u32, u32>,
}

/// A switch's port names, MAC table and neighbours.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tables {
    pub ifaces: Vec<Iface>,
    /// The MACs learned per `ifIndex` (every VLAN together).
    pub learned: BTreeMap<u32, BTreeSet<String>>,
    /// The MikroTiks it hears: MAC and identity.
    pub neighbours: Vec<(String, String)>,
}

/// Each value of `column` in `w`, by the rest of its OID.
fn rows<'a>(w: &'a Walked, column: &str) -> Vec<(&'a [u32], &'a ObjectValue)> {
    let Ok(base) = column.parse::<ObjectIdentifier>() else {
        return Vec::new();
    };
    w.iter()
        .filter(|(k, _)| base.is_prefix_of(k))
        .map(|(k, v)| (&k.as_slice()[base.len()..], v))
        .collect()
}

/// Each value of `column` by its `ifIndex` (an OID one past the column).
fn by_index<T>(
    w: &Walked,
    column: &str,
    read: impl Fn(&ObjectValue) -> Option<T>,
) -> BTreeMap<u32, T> {
    rows(w, column)
        .into_iter()
        .filter_map(|(rest, v)| match rest {
            [i] => read(v).map(|x| (*i, x)),
            _ => None,
        })
        .collect()
}

fn unsigned(v: &ObjectValue) -> Option<u64> {
    match v {
        ObjectValue::Integer(i) => u64::try_from(*i).ok(),
        other => other.as_u64(),
    }
}

fn integer(v: &ObjectValue) -> Option<i32> {
    match v {
        ObjectValue::Integer(i) => Some(*i),
        ObjectValue::Unsigned32(u) | ObjectValue::Counter32(u) => i32::try_from(*u).ok(),
        _ => None,
    }
}

fn text(v: &ObjectValue) -> Option<String> {
    match v {
        ObjectValue::String(b) => Some(String::from_utf8_lossy(b).trim().to_owned()),
        _ => None,
    }
}

/// A MAC as an OCTET STRING value or as six OID parts.
fn mac_of(bytes: &[u8]) -> Option<String> {
    (bytes.len() == 6).then(|| super::mndp::mac_text(bytes))
}

/// The counters read in `w` (the counter columns walked together).
pub fn parse_read(w: &Walked) -> Read {
    let hc_in = by_index(w, IF_HC_IN, unsigned);
    let hc_out = by_index(w, IF_HC_OUT, unsigned);
    let errors = by_index(w, IF_IN_ERRORS, unsigned);
    let discards = by_index(w, IF_OUT_DISCARDS, unsigned);
    let fcs = by_index(w, MT_FCS, unsigned);
    let small = |m: &BTreeMap<u32, u64>, i: u32| {
        m.get(&i)
            .map_or(0, |v| u32::try_from(*v & u64::from(u32::MAX)).unwrap_or(0))
    };
    let counters = hc_in
        .iter()
        .filter_map(|(i, inn)| {
            hc_out.get(i).map(|out| {
                (
                    *i,
                    Counters {
                        in_octets: *inn,
                        out_octets: *out,
                        in_errors: small(&errors, *i),
                        out_discards: small(&discards, *i),
                        fcs: fcs.get(i).copied(),
                    },
                )
            })
        })
        .collect();
    Read {
        counters,
        // ifOperStatus 1 = up.
        up: by_index(w, IF_OPER, integer)
            .into_iter()
            .map(|(i, s)| (i, s == 1))
            .collect(),
        speed_mbit: by_index(w, IF_HIGH_SPEED, unsigned)
            .into_iter()
            .map(|(i, s)| (i, u32::try_from(s).unwrap_or(u32::MAX)))
            .collect(),
    }
}

/// The names, the MAC table and the neighbours read in `w`.
pub fn parse_tables(w: &Walked) -> Tables {
    let names = by_index(w, IF_NAME, text);
    let aliases = by_index(w, IF_ALIAS, text);
    let kinds = by_index(w, IF_TYPE, integer);
    let ifaces = names
        .iter()
        .map(|(i, name)| Iface {
            index: *i,
            name: name.clone(),
            alias: aliases.get(i).cloned().unwrap_or_default(),
            physical: kinds.get(i).is_some_and(|k| PORT_TYPES.contains(k)),
        })
        .collect();
    let base_if = by_index(w, BASE_PORT_IF, unsigned);
    // (VLAN, six MAC parts) → its bridge port, and whether it was learned.
    let key = |rest: &[u32]| -> Option<String> {
        let [_vlan, m @ ..] = rest else { return None };
        let b: Vec<u8> = m.iter().filter_map(|x| u8::try_from(*x).ok()).collect();
        (b.len() == m.len()).then(|| mac_of(&b)).flatten()
    };
    let status: BTreeMap<Vec<u32>, i32> = rows(w, Q_FDB_STATUS)
        .into_iter()
        .filter_map(|(rest, v)| integer(v).map(|s| (rest.to_vec(), s)))
        .collect();
    let mut learned: BTreeMap<u32, BTreeSet<String>> = BTreeMap::new();
    for (rest, v) in rows(w, Q_FDB_PORT) {
        if status.get(rest).copied() != Some(LEARNED) {
            continue;
        }
        let (Some(mac), Some(port)) = (key(rest), unsigned(v)) else {
            continue;
        };
        let Some(ifi) = base_if
            .get(&u32::try_from(port).unwrap_or(0))
            .and_then(|i| u32::try_from(*i).ok())
        else {
            continue;
        };
        learned.entry(ifi).or_default().insert(mac);
    }
    let ids = by_index(w, MT_NEIGHBOR_IDENTITY, text);
    let neighbours = by_index(w, MT_NEIGHBOR_MAC, |v| match v {
        ObjectValue::String(b) => mac_of(b),
        _ => None,
    })
    .into_iter()
    .filter_map(|(i, mac)| ids.get(&i).map(|id| (mac, id.clone())))
    .collect();
    Tables {
        ifaces,
        learned,
        neighbours,
    }
}

/// A client error in a few words (the client's own text can carry a
/// whole answer).
pub fn brief(e: &SnmpClientError) -> String {
    match e {
        SnmpClientError::TimedOut => "no answer".to_owned(),
        SnmpClientError::DuplicateValue { oid, .. } => {
            format!("the switch gave {oid} twice in one answer")
        }
        SnmpClientError::NonIncreasingValue { next_oid, .. }
        | SnmpClientError::PrecedingValue {
            previous_oid: next_oid,
            ..
        } => format!("the switch's walk went back at {next_oid}"),
        other => {
            let t = other.to_string();
            t.chars().take(160).collect()
        }
    }
}

/// Walks every column of `columns` into one answer; the first failure
/// ends it (a switch that does not answer is not asked the rest).
pub async fn walk(c: &Snmp2cClient, columns: &[&str]) -> Result<Walked, String> {
    let mut out = Walked::new();
    for col in columns {
        let top: ObjectIdentifier = col.parse().map_err(|e| format!("bad OID {col}: {e:?}"))?;
        let got = c
            .walk_bulk(top, REPEAT)
            .await
            .map_err(|e| format!("{col}: {}", brief(&e)))?;
        out.extend(got);
    }
    Ok(out)
}

/// The columns of a counters read.
pub const COUNTERS: &[&str] = &[
    IF_HC_IN,
    IF_HC_OUT,
    IF_OPER,
    IF_HIGH_SPEED,
    IF_IN_ERRORS,
    IF_OUT_DISCARDS,
    MT_FCS,
];

/// The columns of a tables read.
pub const TABLES: &[&str] = &[
    IF_NAME,
    IF_ALIAS,
    IF_TYPE,
    BASE_PORT_IF,
    Q_FDB_PORT,
    Q_FDB_STATUS,
    MT_NEIGHBOR_MAC,
    MT_NEIGHBOR_IDENTITY,
];

#[cfg(test)]
mod tests {
    use super::*;

    fn put(w: &mut Walked, oid: &str, v: ObjectValue) {
        w.insert(oid.parse().unwrap(), v);
    }

    /// A small switch as RouterOS serves it (values from foh1_audio_switch,
    /// 9.12.2026): ether1 and sfp-sfpplus1 up, the bridge and a VLAN.
    pub(crate) fn switch() -> Walked {
        let mut w = Walked::new();
        for (i, name, kind, alias) in [
            (2, "ether1", 6, "dante"),
            (10, "sfp-sfpplus1", 6, "uplink router"),
            (12, "bridge", 209, "defconf"),
            (14, "vlan::89::basic", 135, ""),
        ] {
            put(
                &mut w,
                &format!("{IF_NAME}.{i}"),
                ObjectValue::String(name.into()),
            );
            put(
                &mut w,
                &format!("{IF_TYPE}.{i}"),
                ObjectValue::Integer(kind),
            );
            put(
                &mut w,
                &format!("{IF_ALIAS}.{i}"),
                ObjectValue::String(alias.into()),
            );
        }
        for (i, inn, out, oper, speed, fcs) in [
            (2u32, 3_079_885_104_861u64, 42u64, 1, 1000u32, 0u64),
            (10, 900, 800, 1, 10_000, 1),
            (12, 5, 5, 1, 0, 0),
        ] {
            put(
                &mut w,
                &format!("{IF_HC_IN}.{i}"),
                ObjectValue::Counter64(inn),
            );
            put(
                &mut w,
                &format!("{IF_HC_OUT}.{i}"),
                ObjectValue::Counter64(out),
            );
            put(
                &mut w,
                &format!("{IF_OPER}.{i}"),
                ObjectValue::Integer(oper),
            );
            put(
                &mut w,
                &format!("{IF_HIGH_SPEED}.{i}"),
                ObjectValue::Unsigned32(speed),
            );
            put(
                &mut w,
                &format!("{IF_IN_ERRORS}.{i}"),
                ObjectValue::Counter32(7),
            );
            put(
                &mut w,
                &format!("{IF_OUT_DISCARDS}.{i}"),
                ObjectValue::Counter32(2),
            );
            put(
                &mut w,
                &format!("{MT_FCS}.{i}"),
                ObjectValue::Counter64(fcs),
            );
        }
        // Bridge port 1 = ether1 (ifIndex 2), 9 = sfp-sfpplus1 (10).
        put(
            &mut w,
            &format!("{BASE_PORT_IF}.1"),
            ObjectValue::Integer(2),
        );
        put(
            &mut w,
            &format!("{BASE_PORT_IF}.9"),
            ObjectValue::Integer(10),
        );
        // MACs: the switch's own (status 4), one on ether1 in two VLANs,
        // the router's on the uplink.
        for (vlan, mac, port, status) in [
            (0, [56, 50, 122, 89, 66, 0], 0, 4),
            (70, [0, 29, 193, 8, 2, 20], 1, 3),
            (89, [0, 29, 193, 8, 2, 20], 1, 3),
            (89, [116, 77, 40, 136, 224, 77], 9, 3),
        ] {
            let idx = format!("{vlan}.{}", mac.map(|b| b.to_string()).join("."));
            put(
                &mut w,
                &format!("{Q_FDB_PORT}.{idx}"),
                ObjectValue::Integer(port),
            );
            put(
                &mut w,
                &format!("{Q_FDB_STATUS}.{idx}"),
                ObjectValue::Integer(status),
            );
        }
        put(
            &mut w,
            &format!("{MT_NEIGHBOR_MAC}.2"),
            ObjectValue::String(vec![0x74, 0x4d, 0x28, 0x88, 0xe0, 0x4d]),
        );
        put(
            &mut w,
            &format!("{MT_NEIGHBOR_IDENTITY}.2"),
            ObjectValue::String(b"router_snv".to_vec()),
        );
        w
    }

    #[test]
    fn a_read_gives_each_ports_counters_state_and_speed_by_index() {
        let r = parse_read(&switch());
        let e1 = r.counters[&2];
        assert_eq!(e1.in_octets, 3_079_885_104_861);
        assert_eq!(
            (e1.out_octets, e1.in_errors, e1.out_discards, e1.fcs),
            (42, 7, 2, Some(0))
        );
        assert_eq!(r.counters[&10].fcs, Some(1));
        assert!(r.up[&2]);
        assert_eq!(r.speed_mbit[&10], 10_000);
        // A column the switch does not serve leaves the field empty.
        let mut w = switch();
        w.retain(|k, _| !k.to_string().starts_with(MT_FCS));
        assert_eq!(parse_read(&w).counters[&2].fcs, None);
    }

    #[test]
    fn the_tables_give_the_ethernet_ports_and_each_ports_learned_macs() {
        let t = parse_tables(&switch());
        let names: Vec<(&str, bool)> = t
            .ifaces
            .iter()
            .map(|i| (i.name.as_str(), i.physical))
            .collect();
        assert_eq!(
            names,
            [
                ("ether1", true),
                ("sfp-sfpplus1", true),
                ("bridge", false),
                ("vlan::89::basic", false)
            ]
        );
        assert_eq!(t.ifaces[1].alias, "uplink router");
        // ether1's MAC once though in two VLANs; the switch's own not at all.
        assert_eq!(
            t.learned[&2].iter().collect::<Vec<_>>(),
            ["00:1d:c1:08:02:14"]
        );
        assert_eq!(
            t.learned[&10].iter().collect::<Vec<_>>(),
            ["74:4d:28:88:e0:4d"]
        );
        assert_eq!(t.learned.len(), 2);
        assert_eq!(
            t.neighbours,
            [("74:4d:28:88:e0:4d".to_owned(), "router_snv".to_owned())]
        );
    }

    #[test]
    fn a_long_client_error_reads_in_a_few_words() {
        assert_eq!(brief(&SnmpClientError::TimedOut), "no answer");
        let e = SnmpClientError::DuplicateValue {
            oid: "1.3.6.1.2.1.17.4.3.1.2.56".parse().unwrap(),
            obtained: Vec::new(),
        };
        assert_eq!(
            brief(&e),
            "the switch gave 1.3.6.1.2.1.17.4.3.1.2.56 twice in one answer"
        );
    }
}
