---
paths:
  - "rig/**"
  - ".github/workflows/rig.yml"
---

# rig/: the whole-rig tooling taken over from camera-box (#259)

- It runs only from an installed release: `rig/install.sh <tag>` puts a tag's `rig/` into `~/rig-live/<tag>` (read-only, verified against the tag) and moves `~/rig-live/current`. A unit runs `%h/rig-live/current/...`, never a checkout path (`test_rig_install_259.py` checks every unit in `rig/units/`). install.sh never enables or starts a unit; the step that moves a service does that, with the readers told.
- No literal password, token or key in `rig/`: a login is read through `airuleset.py secret exec` or a required environment variable that fails loudly when missing. Check every imported file for one before its first commit (camera-box keeps its fleet password in plain text: camera-box#1568, #1601) and never print a secret's value.
- Imported code: its first commit is the byte-for-byte copy, the next ones only the changes `PROVENANCE.md` beside it lists (source repo, commit, original path, blob, what changed, which tests stayed behind and why). A test that needs a file staying in camera-box is not imported and is named there, never skipped.
- The facts boundary (design point 4): `rig/facts/` holds only what is between boxes (camera-to-strih mapping, layouts, Dante names, patch and resend sources, clock roles, the lease); what a box is (identity, hardware, addresses, services, pins) stays in mediabox and is read from it.
- A box-side helper (`obs-fleet.sh`, `rig-heartbeat.sh`, `obs_phase2.py` ...) is never copied here: it comes from mediabox's pinned helper bundle (design point 5). Until the bundle exists, code that sources one does not move (`rig-busy-gate.sh`, `rig/lease/PROVENANCE.md`).
- The lease tests set `RIG_LEASE_DIR` to a temp dir: dev1's live lease is `/var/tmp/rig-lease` (camera-box's server on :8890, account newlevel). A new test never reads or writes it.
- CI (`.github/workflows/rig.yml`, only on `rig/**`): shellcheck, ruff with `rig/ruff.toml` (`ruff check --config rig/ruff.toml rig`), pytest on `rig/tests`; versions pinned in the workflow's `env`. Locally the account has ruff and pytest at the same versions; shellcheck is the pinned release (sha256 in the workflow), unpacked in the scratchpad.
