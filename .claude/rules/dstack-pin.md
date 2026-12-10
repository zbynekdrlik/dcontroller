---
paths:
  - "crates/server/Cargo.toml"
  - "Cargo.lock"
---

# Moving the dstack pin

- `dstack`, `dstack-far` and `dlink` share one tag: move all three, then `cargo update -p dstack -p dstack-far -p dlink`.
- A release body only says "CHANGELOG.md has the changes": read `CHANGELOG.md` at the new tag (`gh api 'repos/zbynekdrlik/dstack/contents/CHANGELOG.md?ref=<tag>'`) for every version since the old pin; its "Consumers:" lines name what dcontroller must do.
- CI's "Dante NIC guard" job diffs `deploy/dante-leg.nft` against the tag's `tools/linux/dante-leg.nft`: `curl -fsSL https://raw.githubusercontent.com/zbynekdrlik/dstack/<tag>/tools/linux/dante-leg.nft | diff - deploy/dante-leg.nft` before the push.
- A far bridge with no `dante_rate` takes dstack's default (96 kHz since v0.6.257, #190): read every box's `[[far_bridges]]` before a pin move reaches it; a bridge feeding a 48 kHz receiver sets `dante_rate = 48000`.
- A protocol need or bug found while moving it is a ticket in `zbynekdrlik/dstack`, never a fix here.
- A pin move reaches a running far bridge only after its restart: `install.sh` leaves a running bridge as it is. After the install, `POST /api/far {"sender":"<s>","action":"restart"}` per bridge on the box's loopback API (logged in Changes), then its journal's `Dante device starting ... version="<tag>"`.
- The far bridge's buffer and idle are dstack-far's defaults (`far/run.rs` uses `Options::new` and sets neither): 1.5 s and 3 s since v0.6.281 (#237, the owner's choice; a variable buffer is dstack's next step). `far::judge` warns at half of the bridge's own `buffer_ms`. `e2e/tests/far.spec.ts` names the default (`/ 1500 ms`): a pin that moves it fails there first.
- The bridge's NAME to its sender (v0.6.266) has no log line: read it on the wire, `sudo timeout 6 tcpdump -ni tailscale0 -c 3 -X 'udp and src port <stream port> and udp[8:4]=0x44534652 and udp[13]=3'` (magic `DSFR`, kind 3, then the name).
- A commit message (or a heredoc in the commit command) citing a dstack ticket as `#N` is read by the design gate as a dcontroller ref and refused: write "dstack issue N".
- `far/host.rs` is dstack-far's only `rename::Host` (v0.6.275, dstack issue 577): `HostError::Down` only for a server not reached, `Refused` for one that answered; re-check its mapping when `Host` changes.
- `far::kept_name` (#217) mirrors dstack's `DeviceState::follow_config_name` (which name a bridge starts with: the state's under the same config name, else the config's): on every pin move, check that rule in the tag's `crates/dstack/src/device.rs` and the `far::tests` that build the state with dstack's own `DeviceState::save`.
- `netcfg::parse` (#224) refuses a static address whose gateway and DNS differ: dstack v0.6.276's write order of the two (netaudio's: DNS, then gateway) is not proven on hardware. On every pin move, read the CHANGELOG for that proof; lift the check (and the dialog's DNS-follows-gateway) only then.
- Since v0.6.280 (dstack issue 588) dstack's `reboot` names the asking interface's MAC and returns `Ok` only once the device stops answering within its wait (`NotConfirmed`: sent once, not seen going silent within the wait (its clock starts before the check, its last short read is skipped), which is not proof it ignored the reboot; `Timeout`/`Invalid`/`Malformed`: nothing sent; `Io`: may come after the send): `netcfg::REBOOT_WAIT` (8 s, its CHANGELOG asks ≥ 5 s) and `reboot_words` say only that; only `Ok` follows the return. The first reboot of the AIC128-D with it is dstack's live proof: report its outcome on dstack issue 588.
- The Yamaha AIC128-D (`foh-abl-yamaha-accelerator`) does not take 0.6.280's `reboot` either (10.12.2026 08:45 CET, dstack issue 588 open): `/api/reboot` answers "not confirmed", the card keeps answering and keeps `reboot_needed`. A configured IP on it applies only at its next power cycle.
- Devices that drop right after a live action are not proof the action hit them: read the journal's `channel read failed … no reply` lines first. Discovery removes a silent device about 70 s after its last answer, several at once. On 10.12.2026, mbc-snv and the strih/stream PCs went silent at 08:44:08 and were removed at 08:45:17, one second after the AIC128-D reboot request.
- Since v0.6.282 (dstack issue 588) `set_addressing` reads the board info before a static write and refuses it unsent (`Invalid`) when the static IPv4 bit (0x4000) is clear: the Sennheiser EW-DX EM 2 and dstack's own devices lack it, the AIC128-D and the Yamaha cards have it. A DHCP write is not checked. A set's `Timeout`/`Malformed` come only from dstack's checks before the send (`netcfg::info_words`: "nothing sent").
- Since v0.6.278 `ResendState::default()` is a version-2 state (it carries `given_up`): a test of the v1 two-reads estimate builds `version: 1` itself (`resend::tests::read`), a v2 one `read2`.
