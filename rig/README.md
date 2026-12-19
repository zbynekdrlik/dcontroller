# rig/

Everything dcontroller runs from dev1 against the whole rig: the rig test, TEST / EVENT, the fleet roll, the watchdogs, the lease. It comes over from camera-box step by step (#259, intake design v1).

| Directory | What lives here |
|---|---|
| `bin/` | entry points: the rig test, TEST / EVENT, the fleet roll |
| `lib/` | shell libraries the rig scripts source (the lease client `rig-lease.sh`, camera-box's event load `e2e-production-load.sh`) |
| `e2e-load/` | the event load's generators the load lib copies to the stream box (`phones.sh`, `shading.sh`) |
| `watch/` | rig-wide watchdogs and their pure `*_decision.py` |
| `lease/` | the rig lease and its HTTP server (:8890); the lockdir is `/var/lib/rig-lease/lock` |
| `units/` | the systemd user units |
| `facts/` | the relations between boxes, per venue (which camera feeds which strih, layouts, Dante names); `venues.toml`: the venues the rig test knows |
| `pins.toml` | the external, read-only inputs (mediabox's helper bundle, vstack's probe tools), each by its sha256 |
| `tests/` | the tests of everything above |

## Runs only from an installed release

Nothing runs from a checkout. `rig/install.sh <tag>` installs the `rig/` tree of a git tag on main (`git archive`, never the working tree) into `/opt/rig-live/<tag>`, verifies every file against the tag, sets its modes (directories and executables `0555`, files `0444`, whatever the umask), moves `/opt/rig-live/current` to it in one rename, copies `units/` into `~/.config/systemd/user/` and runs `systemctl --user daemon-reload`. It never enables, starts or restarts a unit: the step that moves a service does that. `--dry-run` prints the plan and changes nothing. A unit runs `/opt/rig-live/current/...`; the code resolves its own release directory once at start, so a running service never mixes in the next release.

The root is shared since #293: `/opt/rig-live` (airuleset made it on dev1, `dcontroller:dcontroller 0755`, #293 comment 7858521095), so camera-box's account and the peers' CI read the releases; nothing in `rig/` is secret. `RIG_LIVE_ROOT` or `--prefix` installs elsewhere (the tests use a temp root; the units name `/opt/rig-live`). The modes are set with 5-digit `chmod` (a setgid root never leaves its bit) and checked before the release goes live; a release with another mode fails its verification, and a root other accounts cannot read and enter (`o+rx`) is refused. `~/rig-live` is retired.

## The lease client for every account (#293)

Every lease user sources ONE client: `/opt/rig-live/current/lib/rig-lease.sh`, best as `. "$(realpath -e /opt/rig-live/current/lib/rig-lease.sh)"` (an install moving `current` between the read of the file and its own `realpath` would otherwise pair one release's functions with the next one's helpers). camera-box's `scripts/lib/rig-lease.sh` becomes a shim that sources it, so camera-box's scripts and every peer CI that sources camera-box's copy take the per-resource lease at once.

- It is a drop-in for camera-box's own lib (`tests/camera_box_copy/rig-lease.sh`, camera-box `dev` byte for byte): it defines every function camera-box's lib defines, with the same arguments, and `tests/test_rig_lease_dropin_293.py` runs both libs side by side on the single-holder paths (acquire, refusal, same-run and stale reclaim, release, the reads of the top record, issue 1603's parent check `RIG_LEASE_DIR_UNUSABLE=<parent>` rc 3): the same stdout lines and codes. Not compared there, because camera-box's copy has no helpers beside it: a declared resource, a beat of a live holder, the keep-alive with an identity (each has its own tests here).
- It runs its helpers (`lease/*.py`, with `python3 -B`) from the release it was sourced from, resolved once when sourced (`realpath -e`, then `pwd -P`): never through the caller's path or working directory, and an install that moves `current` never changes the helpers of a shell that already sourced it. So sourcing is no longer free of effects: it needs `realpath`, sets the global `_RIG_LEASE_RELEASE`, and a file that cannot name its release (an `eval` of its text, `realpath` failing, no `lease/` beside it) prints one line and returns 1 instead of guessing (every helper call then refuses).
- The release belongs to the dcontroller account (airuleset made `/opt/rig-live` `dcontroller:dcontroller`): every account that sources the client runs code that account can change. Who may change it is the trust boundary airuleset weighs on #293.
- What a caller sees differently, only when it declares `RIG_LEASE_RESOURCES` or the lockdir already has `holders/` (a scoped holder joins, see below): `rig_lease_acquire` may return rc 4 (a filesystem error, `RIG_LEASE_IO_ERROR=<what>`); `rig_lease_release` drops only this run's holder (`[rig-lease] released; N other holder(s) keep their part.`) and may return rc 4; a scoped holder need not be the top `holder.json`, so `rig_lease_held_by`, `rig_lease_read_holder_field run_id` and `rig_lease_holder_summary` (they read the top) may name another holder while this run holds its part, and the top's `resources` is the union of the live holders. The list for camera-box's callers is on #293.
- **`rig_lease_atom_holder <atom-or-group> [<own_run_id>]`** is the read for "may this run touch that box?": it asks what a scoped join of the name by another run would find (the join's own decision, `rig_lease_holders.judge`), never the top record. rc 0 + the summary line of a live holder other than `<own_run_id>` (matched by run id) that covers an atom of the name (`<repo>#<run_id> run_url=.. job=.. expected_release_at=..`, or `unknown (no holder.json present)` / `unknown (corrupt holder.json)`: both hold); rc 1 none (a free rig, other atoms only, only the caller's run, dead holders); rc 2 `RIG_LEASE_BAD_RESOURCES=<names>`; rc 3 `RIG_LEASE_DIR_UNUSABLE=<parent>`; rc 4 `RIG_LEASE_IO_ERROR=<what>` (it could not look: never answered as free). A whole-rig holder covers every atom, and so does camera-box's own copy while its run holds the lockdir (whatever it declares; the `:8890` view shows its declared atoms); under such a top dead or the caller's own, the holders are judged. A holder without its own `stale_secs` is judged by `RIG_LEASE_STALE_SECS`, else 5400. Nothing in the lockdir is written (it reads under the holders flock beside it).
- **rc 4** (a filesystem error or a failure of the holders' code: the acquire, the release, the read) always prints `RIG_LEASE_IO_ERROR=<what>` on stdout and its `[rig-lease] lease I/O error` line on stderr, so a caller that reads stdout never takes it for a held rig.

## Several holders at once (#259)

The lease is held per resource (the atoms of `lease/rig-lease-resources.txt`): two holders on disjoint resources both hold it. A scoped holder writes `lock/holders/<lease_id>.json` with its own beat `lock/holders/<lease_id>.heartbeat`; `lock/holder.json` stays the top record camera-box's own copy of the lib reads (a live holder's record, the union of the resources, the largest `stale_secs`) and every holder's beat bumps `lock/heartbeat`, so that copy, which takes only the whole `lock/`, waits while any holder beats. The join and the release of that format run in `lease/rig_lease_holders.py` under an flock on `lock-holders.lock` (its module doc holds the rules); the beat and the extend act on the holder's own record in `lease/rig_lease_refresh.py`. When camera-box's copy has taken a dead lockdir over (its top names none of the holders), a holder has lost the lease: its beat and extend are refused, its release only clears its own files. A whole-rig acquire on a free rig keeps the single-holder format.

## The lease's shared parent

The lease server runs as the dcontroller account; camera-box's scripts take the same lease locally as newlevel. Both write in dev1's `/var/lib/rig-lease`, which airuleset made with a per-uid ACL (airuleset#1485): `root:root 0770`, `user:newlevel:rwx`, `user:dcontroller:rwx`, the same as default entries, nothing for other accounts. The lockdir is `/var/lib/rig-lease/lock`, the queue and bookings sit beside it (`lock-queue.json`, `lock-bookings.json`), the marker file the server serves sits in `/run/rig-lease/serve` (tmpfs with the same per-uid ACL, made at boot by airuleset's `tmpfiles.d` entry: the mirror rewrites a few MB every 10 s), the write routes' token is `~/.secrets/rig-lease-token` (overridable: `RIG_LEASE_DIR`, `RIG_LEASE_SERVE_DIR`, `RIG_LEASE_TOKEN_FILE`).

- Under the default ACL the umask is not applied: a file's create mode sets the ACL mask that caps the other account. Lease files are created `0666` / `0660`, dirs `0777` / `0770`; a `0600` file would lock the other account out.
- A file the other account wrote is trusted by `lease/rig_lease_trust.py`: a regular, not world-writable file in a dir no outsider can write (no world bit, no plain group write, made by this account or root or inside a parent they share by a default ACL). A world-writable file or dir, a symlink in the serve dir and another account's file in sticky `/var/tmp` or `/home/<someone>` are refused.

## The rig test (#259 step 3)

On demand, one report: everything OK under the event's load, or each problem by name (owner 18.12.2026). The owner switches the venue on and starts the test in dcontroller's page; the page calls the rig server, which runs the runner on dev1.

`bin/rig-test --venue pp --minutes 10 [--readiness-url URL] [--out FILE] [--id ID]` (`bin/rig_test.py`; exit 0 pass, 1 fail, 2 error or refused). Its steps, each one entry of the report, the first failing one ending the run after the clean-up:

| Step | What |
|---|---|
| `prepare` | the pinned inputs (`pins.toml`), the venue's box facts from the bundle, the tools (`sshpass`, `ssh`, `scp`, `curl`, `timeout`, `setsid`, Python's `websocket` for `obs_phase2.py`, `airuleset.py`) |
| `lease` | the venue's group (`facts/venues.toml` `lease`, `pp` = pp-cams, strih-pp, stream-pp, resolume-pp) through `lib/rig-lease.sh` as a scoped holder: declared hold = the window + every later step's own limit (`HOLD_EXTRA_S`), beats every 30 s, `stale_secs` 180. Held by another holder = `error`, the holder named, no wait. A beat that finds the lease gone stops the step running at once (`lease lost`, `error`) |
| `readiness` | the venue dcontroller's `GET /api/readiness` (#294) every 10 s until two reads agree (a read not all ok only after 20 s: a video line reads idle ~10 s after a restart; at most 90 s): every item ok, else each one not ok by name with its reason. An empty event set fails |
| `load` | `bin/rig-test-load.sh start`: the event load of camera-box issue 1569 (cambox monitors on `<strih> (interkom)`, phones on the hub's MJPEG, the shading panel with active shading) for the window + 10 min (it outlasts the grade; the clean-up stops it); the venue's cameras, strih and stream box come from the bundle's `strih-boxes/*.env` |
| `grade` | the stream PC's OBS read first (below): either output on = `error`, the grade does not start and nothing is stopped. Then `bin/rig_links_check.py --venue V --minutes N --drive`: stream + record on for the window, off after it (it refuses while either runs), every link graded. A stop it could not do (its stderr line `rig-links-check: Stop<out> failed: ...`) is a `FAIL` line of the step |
| `clean-up` | always, each part even when another fails: the stream PC's OBS checked first, right after the grade (below); `rig-test-load.sh stop`; the lease released (also after an interrupted acquire: the release only takes this run's holder) |
| `load totals` | the load's own totals at its stop: every monitor a frame rate above 0, every phone bytes above 0, the shading panel previews above 0 |

Verdict: `pass`; `fail` = the rig (not ready, the load not running, a link or a version off, a clean-up problem); `error` = the test could not judge (an input or tool missing, the lease held by another or lost, the grade refused or without a result, a stop). A stop (`SIGTERM`, `SIGINT`) or a lost lease interrupts the step it is in (the grade gets `SIGINT`, so it stops the stream and the recording it started; `SIGKILL` 30 s later) and runs the clean-up; a stop during the clean-up is only a line. A refusal before any step (an unknown venue, minutes out of 1..30) of a run the rig server named (`--id`, `--out`) is written into its report as a `refused` step.

**OBS around the grade** (`bin/obs_outputs.py --venue V [--stop | --until-off]`, through `rig_links_check`'s own `venue()` and `Obs`: box facts and `obs_phase2.py` from the bundle, `RIG_MEDIABOX_SCRIPTS`; the websocket needs no login; JSON on stdout, its contract and `parse()` in the script; an 80 s deadline of its own, wherever it lands (a stop OBS never answers included) the check ends there and still prints what it did, under the runner's 100 s). The grade stops the stream and the recording in its own `finally`, but a stop that fails there is only a line on its stderr, and a grade killed past its grace (`SIGKILL`) stops nothing. And it refuses only after its first reads, so a grade stopped or dead before that was never refused. So:

- Before the grade the runner reads OBS (no flag). Either output on, or OBS not read, is an `error`: the grade does not start and nothing of OBS is stopped (an event may be live).
- In the clean-up, only after that read showed both off and the grade ran, OBS is checked first: right after the grade, before the load's stop (it can take up to 340 s with its kill, time enough for an operator to start the event's stream), while the lease is still held. How depends on how the grade ended:
  - It may have left an output on: interrupted by a stop, past its limit or killed (by the runner, or a signal: no `finally`), its stderr has a `rig-links-check: Stop<out> failed: ...` line, or it ended without a result (it may have died after OBS acted on a Start whose answer never came: the output on, not in its `started`; the check runs right after the grade, so an output on then is the run's own). Then `--stop` stops each output still on and reads both again for up to 60 s (a recording first closes its file): `the stream PC's OBS: the stream was still on: stopped (off after 0.4 s)`.
  - It ended by itself with a result and no such line: its `finally` stopped what it started, so an output on is somebody else's. `--until-off` only reads, for up to 60 s until both are off, and never stops anything: `... the recording was on after the grade: off after 2 s`; still on = `FAIL: the stream PC's OBS: the stream is on after the grade: not stopped by the rig test, check who started it`.
  - The step names what it found and did (`the stream PC's OBS: stream and record off`); an output still on, or OBS not read, is a `FAIL` line and the step is not ok.
- A grade that refused (exit 2: OBS came on since the read, or a usage error) started nothing: OBS is not touched, a line says so. With the lease lost (the grade was interrupted by it too) OBS is only read (`--until-off`): an output on may be the new holder's, so it is a `FAIL` line, never stopped.
- A runner killed itself (a reboot, the unit's `SIGKILL`) runs no clean-up: the rig server's `runner` step then says its clean-up did not run or did not finish: the load, OBS's stream and recording and the lease may still be on.

The logins reach only the load's start and stop, through `airuleset.py secret exec` (`CAM_PW`, `STREAM_PW`; the secret names are in `facts/venues.toml`).

**The report** (`bin/rig_test_store.py`), one JSON file `<report dir>/<id>.json`: `{id, venue, minutes, started, ended, verdict, steps: [{step, ok, lines: [str]}]}`, times UTC `YYYY-MM-DDTHH:MM:SSZ`; while the test runs `ended` and `verdict` are null and `steps` holds the steps done. The report dir is `$RIG_TEST_DIR`, else `/var/lib/rig-test`: a shared parent like the lease's (root-owned, per-uid ACL, made by airuleset), written the lease's way (an O_EXCL temp created 0660, then a rename) and read only when `rig_lease_trust` trusts it.

**The routes** on the rig server (`lease/rig_test_routes.py`, :8890), the contract dcontroller's page uses:

| Route | Answer |
|---|---|
| `POST /rig-test/start {venue, minutes}` + `Authorization: Bearer <token>` | `202 {id}`; `400 {error}` (no JSON object, a venue `facts/venues.toml` does not name, minutes not a whole 1..30); `401 {error}`; `409 {error}` while a test of that venue runs; `503 {error}` (the report dir unusable, the unit not started) |
| `GET /rig-test.json` | `{running: [{id, venue, minutes, started}], runs: [report, ...]}`: the last 20 reports newest first, a running one's partial report included; a report whose runner died is finished by the server once: `verdict: "error"`, `ended`, a `runner` step (after the lease, it also says the clean-up did not run) |

The token file is `--rig-test-token-file` (default `$RIG_TEST_TOKEN_FILE` or `~/.secrets/rig-test-token`, the unit names it): this account's own `0600` file, read per request, unusable = every start refused. A start writes the report's first version, then runs the runner of the server's OWN release (realpath) as the transient user unit `rig-test-<id>` (`systemd-run --user --collect`, `KillMode=mixed`, `TimeoutStopSec=720`: the running child's interruption and the clean-up with each part past its limit, `rig_test.STOP_S`), passing the server's lease dir and report dir on; a restart of the server never stops a test. A test runs while its report has no `ended` and its runner holds `<report>.lock` (an flock the runner takes before its report's first version and lets go after its last; a run by hand counts too) or its unit is active.

**The pinned inputs** (`pins.toml`, `bin/rig_artifacts.py`): mediabox's helper bundle (box facts, pins, `camera-set.sh`, `obs_phase2.py`; plus `scripts/capture-release.pin`, which the bundle does not carry yet) and vstack's probe tools (`ndi-recv-probe`). Each is fetched once into `$RIG_ARTIFACTS_DIR` (default `~/.cache/rig/artifacts`) as `<name>-<key of its hashes>/`, its sha256 checked before anything is unpacked (tarfile's `data` filter); `bin/rig_artifacts.py fetch` does it ahead of a run. The imported camera-box parts and their changes: `bin/PROVENANCE.md`.

## Boundaries

- The product crates (`crates/`) never read `rig/`, and `rig/` never builds them.
- A box's own facts (identity, hardware, addresses, services, pins) stay in mediabox; `facts/` holds only what is between boxes (design point 4). A box-side helper comes from mediabox's pinned helper bundle, never as a copy here (design point 5).
- No literal password, token or key anywhere in `rig/`: a login comes from `airuleset.py secret exec`, as an environment variable the script requires.
- Imported code records its source (repo, commit, original path) in a `PROVENANCE.md` beside it.

## CI

- `.github/workflows/rig.yml` on GitHub's runners, only for changes under `rig/**`: shellcheck, ruff (`rig/ruff.toml`) and pytest on `rig/tests`, each at a pinned version.
- The hardware lane goes into its own workflow, `.github/workflows/rig-hw.yml`, on the self-hosted `camera-lan` runner, for a PR that touches `rig/**` and on demand. It is added once that runner serves this repo (zbynekdrlik/airuleset#1485).
