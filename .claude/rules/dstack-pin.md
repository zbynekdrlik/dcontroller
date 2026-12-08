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
