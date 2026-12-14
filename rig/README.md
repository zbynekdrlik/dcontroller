# rig/

Everything dcontroller runs from dev1 against the whole rig: the rig test, TEST / EVENT, the fleet roll, the watchdogs, the lease. It comes over from camera-box step by step (#259, intake design v1).

| Directory | What lives here |
|---|---|
| `bin/` | entry points: the rig test, TEST / EVENT, the fleet roll |
| `lib/` | shell libraries the rig scripts source (today the lease client `rig-lease.sh`) |
| `watch/` | rig-wide watchdogs and their pure `*_decision.py` |
| `lease/` | the rig lease and its HTTP server (:8890) |
| `units/` | the systemd user units |
| `facts/` | the relations between boxes, per venue (which camera feeds which strih, layouts, Dante names) |
| `tests/` | the tests of everything above |

## Runs only from an installed release

Nothing runs from a checkout. `rig/install.sh <tag>` installs the `rig/` tree of a git tag on main (`git archive`, never the working tree) into `~/rig-live/<tag>`, verifies every file against the tag, makes it read-only, moves `~/rig-live/current` to it in one rename, copies `units/` into `~/.config/systemd/user/` and runs `systemctl --user daemon-reload`. It never enables, starts or restarts a unit: the step that moves a service does that. `--dry-run` prints the plan and changes nothing. A unit runs `%h/rig-live/current/...`; the code resolves its own release directory once at start, so a running service never mixes in the next release.

## Boundaries

- The product crates (`crates/`) never read `rig/`, and `rig/` never builds them.
- A box's own facts (identity, hardware, addresses, services, pins) stay in mediabox; `facts/` holds only what is between boxes (design point 4). A box-side helper comes from mediabox's pinned helper bundle, never as a copy here (design point 5).
- No literal password, token or key anywhere in `rig/`: a login comes from `airuleset.py secret exec`, as an environment variable the script requires.
- Imported code records its source (repo, commit, original path) in a `PROVENANCE.md` beside it.

## CI

- `.github/workflows/rig.yml` on GitHub's runners, only for changes under `rig/**`: shellcheck, ruff (`rig/ruff.toml`) and pytest on `rig/tests`, each at a pinned version.
- The hardware lane goes into its own workflow, `.github/workflows/rig-hw.yml`, on the self-hosted `camera-lan` runner, for a PR that touches `rig/**` and on demand. It is added once that runner serves this repo (zbynekdrlik/airuleset#1485).
