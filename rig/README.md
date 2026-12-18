# rig/

Everything dcontroller runs from dev1 against the whole rig: the rig test, TEST / EVENT, the fleet roll, the watchdogs, the lease. It comes over from camera-box step by step (#259, intake design v1).

| Directory | What lives here |
|---|---|
| `bin/` | entry points: the rig test, TEST / EVENT, the fleet roll |
| `lib/` | shell libraries the rig scripts source (today the lease client `rig-lease.sh`) |
| `watch/` | rig-wide watchdogs and their pure `*_decision.py` |
| `lease/` | the rig lease and its HTTP server (:8890); the lockdir is `/var/lib/rig-lease/lock` |
| `units/` | the systemd user units |
| `facts/` | the relations between boxes, per venue (which camera feeds which strih, layouts, Dante names) |
| `tests/` | the tests of everything above |

## Runs only from an installed release

Nothing runs from a checkout. `rig/install.sh <tag>` installs the `rig/` tree of a git tag on main (`git archive`, never the working tree) into `~/rig-live/<tag>`, verifies every file against the tag, makes it read-only, moves `~/rig-live/current` to it in one rename, copies `units/` into `~/.config/systemd/user/` and runs `systemctl --user daemon-reload`. It never enables, starts or restarts a unit: the step that moves a service does that. `--dry-run` prints the plan and changes nothing. A unit runs `%h/rig-live/current/...`; the code resolves its own release directory once at start, so a running service never mixes in the next release.

## Several holders at once (#259)

The lease is held per resource (the atoms of `lease/rig-lease-resources.txt`): two holders on disjoint resources both hold it. A scoped holder writes `lock/holders/<lease_id>.json` with its own beat `lock/holders/<lease_id>.heartbeat`; `lock/holder.json` stays the top record camera-box's own copy of the lib reads (a live holder's record, the union of the resources, the largest `stale_secs`) and every holder's beat bumps `lock/heartbeat`, so that copy, which takes only the whole `lock/`, waits while any holder beats. The join and the release of that format run in `lease/rig_lease_holders.py` under an flock on `lock-holders.lock` (its module doc holds the rules); the beat and the extend act on the holder's own record in `lease/rig_lease_refresh.py`. When camera-box's copy has taken a dead lockdir over (its top names none of the holders), a holder has lost the lease: its beat and extend are refused, its release only clears its own files. A whole-rig acquire on a free rig keeps the single-holder format.

## The lease's shared parent

The lease server runs as the dcontroller account; camera-box's scripts take the same lease locally as newlevel. Both write in dev1's `/var/lib/rig-lease`, which airuleset made with a per-uid ACL (airuleset#1485): `root:root 0770`, `user:newlevel:rwx`, `user:dcontroller:rwx`, the same as default entries, nothing for other accounts. The lockdir is `/var/lib/rig-lease/lock`, the queue and bookings sit beside it (`lock-queue.json`, `lock-bookings.json`), the marker file the server serves sits in `/run/rig-lease/serve` (tmpfs with the same per-uid ACL, made at boot by airuleset's `tmpfiles.d` entry: the mirror rewrites a few MB every 10 s), the write routes' token is `~/.secrets/rig-lease-token` (overridable: `RIG_LEASE_DIR`, `RIG_LEASE_SERVE_DIR`, `RIG_LEASE_TOKEN_FILE`).

- Under the default ACL the umask is not applied: a file's create mode sets the ACL mask that caps the other account. Lease files are created `0666` / `0660`, dirs `0777` / `0770`; a `0600` file would lock the other account out.
- A file the other account wrote is trusted by `lease/rig_lease_trust.py`: a regular, not world-writable file in a dir no outsider can write (no world bit, no plain group write, made by this account or root or inside a parent they share by a default ACL). A world-writable file or dir, a symlink in the serve dir and another account's file in sticky `/var/tmp` or `/home/<someone>` are refused.

## Boundaries

- The product crates (`crates/`) never read `rig/`, and `rig/` never builds them.
- A box's own facts (identity, hardware, addresses, services, pins) stay in mediabox; `facts/` holds only what is between boxes (design point 4). A box-side helper comes from mediabox's pinned helper bundle, never as a copy here (design point 5).
- No literal password, token or key anywhere in `rig/`: a login comes from `airuleset.py secret exec`, as an environment variable the script requires.
- Imported code records its source (repo, commit, original path) in a `PROVENANCE.md` beside it.

## CI

- `.github/workflows/rig.yml` on GitHub's runners, only for changes under `rig/**`: shellcheck, ruff (`rig/ruff.toml`) and pytest on `rig/tests`, each at a pinned version.
- The hardware lane goes into its own workflow, `.github/workflows/rig-hw.yml`, on the self-hosted `camera-lan` runner, for a PR that touches `rig/**` and on demand. It is added once that runner serves this repo (zbynekdrlik/airuleset#1485).
