---
paths:
  - "crates/server/src/switches.rs"
  - "crates/server/src/switches/**"
  - "crates/web/src/switches.rs"
  - "crates/web/src/swpage.rs"
  - "e2e/fake-switch.ts"
  - "e2e/tests/switches.spec.ts"
---

# Switch ports (#215)

- The reader finds MikroTiks by MNDP (UDP 5678, bound on 0.0.0.0, only announcements whose source lies in the LAN interface's network) and reads them with csnmp (read-only GETBULK walks, never a SET). `[switches] community` turns it on; `exclude` leaves identities out, `interface` names the LAN (default: the default route's, never the Dante leg: refused at config load and at start).
- RouterOS 7.23–7.25: the BRIDGE-MIB MAC table (`dot1dTpFdbPort`) comes back in VLAN blocks with MACs repeated and out of order; csnmp's walk stops on the duplicate. Read Q-BRIDGE `dot1qTpFdbPort` + `dot1qTpFdbStatus` (learned = 3), merged over VLANs, `dot1dBasePortIfIndex` for the ifIndex.
- The MIKROTIK-MIB neighbour table's interface column is the VLAN interface (`vlan::89::basic`), never the port: uplinks come from the MAC table (a port that learned a MikroTik's MAC; the direct one is the switch whose port back learned none of the others behind). Its MAC and identity columns name MikroTiks MNDP does not hear.
- A device is placed only on a port that learned no MikroTik that is (or may be) read: a switch not asked yet, or silent for under `SILENT_LONG`, keeps its devices unplaced instead of moving them onto the port leading to it (the first live run logged ~80 false moves before this). Unread (`switches::unread_of`, unit-tested) = left out, never answered after `MISSES` asks and `NEVER_AFTER` (2 min) since MNDP found it, silent 10 min, or only a neighbour table names it after 10 min of running. A device shown on a port that leads to the switch it was on is no move either (`switches::placing`, tested): held while its last sighting is within a stretch's gap (15 min), then a stretch on that port with no change entry, and back on its own switch's port later with none either. The Devices list and the port chart read through the store's read-only second connection (`Store::read_conn`, WAL), never waiting for the recorder's writes.
- Switches are kept by identity (`key_of`, the name their ports' history is kept under). A rename is found by the MNDP MAC: the entry, its reads, its devices' stretches (`Plugs::rename_switch`) and its ports' rows (`Store::rename_switch`, unless the new name has ports) follow it, so it logs no moves. A second switch announcing an identity already read (another MAC at another address, `twin`) is not read, said once in the log: give it its own identity. One MNDP has not heard for 10 min and that does not answer is forgotten (`Seen::gone`, logged). The announced IPv4 is used only when it lies on the LAN. A step faster than its port can carry (1.5× the speed, 100G with none read), or with more FCS errors, drops or errors than the 64-byte frames the port passes at that rate, is a new base, never a sample (`rates::step`).
- The Devices list is read with the store taken per query (the latency recorder writes every second); a closed stretch's figures are kept in `State.stints` (`store::StintCache`) once read: at SNV size (150 devices, 11 stretches each) a list took 0.6–0.7 s under one lock before.
- "Many MACs" counts makers' (universal) MACs only: a PC with containers (locally administered MACs) is no switch.
- A router's interface name can carry spaces (`sfp-sfpplus1 FOH1 audio` on router_snv): it is the name, keep it whole; `ifAlias` is the comment.
- The IEEE register is `/usr/share/ieee-data/oui.txt` (ieee-data); some names are cut short there ("Audinate Pty L"): `short_vendor` drops legal forms and a last single letter.
- A switch tried from the box before code: `scratchpad/i215/swprobe` (a throwaway crate on `crates/server` as a path dependency that starts the reader and prints `/api/switches` and the devices after N s); share it with `airuleset.py share --private` and fetch it on the box from dev1's tailscale address.
- SNV: four CRS310 + the CRS320 router answer `public`; `poe-switch` (RB960PGS) has SNMP off (shown "no answer", no trouble). PP's four MikroTiks did not answer `public` on 9.12.2026: no `[switches]` there until they do.
- E2E: `e2e/fake-switch.ts` binds UDP 161 on 10.198.0.11/.12 (e2e1, the namespace's mapped root may) and announces MNDP to 10.198.0.1; its counters are computed per request from the elapsed time, so a rate the page shows is 100 Mbit/s give or take the reads' timing (assert 99–101 for one read; a peak, the busiest of all reads, 99–110). A move needs two MAC rounds (30 s apart): poll `/api/changes` up to 150 s.
- A first sighting of a device is no change entry (phones' random MACs behind the router's Wi-Fi would fill the log); it is an info line in the journal ("switches: a device plugged in"). Only a device seen on another port than its last is a `port` change (DECIDED on #215).
