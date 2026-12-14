---
paths:
  - "rig/**"
  - ".github/workflows/rig.yml"
---

# rig/: the whole-rig tooling taken over from camera-box (#259)

- It runs only from an installed release: `rig/install.sh <tag>` puts the `rig/` of a tag on main (`--main-ref`, default `origin/main`; `git fetch origin --tags` first) into `~/rig-live/<tag>`, read-only and verified against the tag, and moves `~/rig-live/current`. A unit runs `%h/rig-live/current/...`, never a checkout path (`test_rig_install_259.py` checks every unit in `rig/units/`).
- install.sh never enables, starts, restarts or removes a unit. A running service keeps its old release until the step that moves it restarts it; a step that renames or drops a unit removes the old file from `~/.config/systemd/user/` itself.
- Code that runs through `current` resolves its own directory with `realpath` (Python) or `pwd -P` (bash) once at start, so a service still running never mixes in the next release's files (`test_a_running_release_resolves_its_own_files_never_through_current`).
- No literal password, token or key in `rig/`. A login comes from `airuleset.py secret exec`, which hands it to the script as an environment variable the script requires (missing = a loud failure). Check every imported file for a literal before its first commit (camera-box keeps its fleet password in plain text: camera-box#1568, #1601) and never print a secret's value.
- Imported code: its first commit is the byte-for-byte copy, the next ones only the changes `PROVENANCE.md` beside it lists (source repo, commit, original path, blob, what changed, which tests stayed behind and why). A test that needs a file staying in camera-box is not imported and is named there, never skipped (`importorskip` included).
- The facts boundary (design point 4): `rig/facts/` holds only what is between boxes (camera-to-strih mapping, layouts, Dante names, patch and resend sources, clock roles, the lease); what a box is (identity, hardware, addresses, services, pins) stays in mediabox and is read from it.
- A box-side helper (`obs-fleet.sh`, `rig-heartbeat.sh`, `obs_phase2.py` ...) is never copied here: it comes from mediabox's pinned helper bundle (design point 5). Until the bundle exists, code that sources one does not move (`rig-busy-gate.sh`, see `rig/lease/PROVENANCE.md`).
- The lease tests set `RIG_LEASE_DIR` to a temp dir: dev1's live lease is `/var/tmp/rig-lease` (camera-box's server on :8890, account newlevel). A new test never reads or writes it.
- CI (`.github/workflows/rig.yml`, only on `rig/**`): shellcheck, ruff with `rig/ruff.toml` (`ruff check --config rig/ruff.toml rig`), pytest on `rig/tests`; versions pinned in the workflow's `env`. The account's ruff and pytest are those versions; for shellcheck download the workflow's release into a temp dir and check its sha256 the same way (apt's is older).
