# Provenance of the rig lease

Imported on 14.12.2026 for dcontroller#259 step 1 (the `rig/` skeleton, proven with the lease's own tests). The lease moves to production only in step 2 (same port and URL); until then camera-box's copy is the one that runs. Step 2's code (15.12.2026) moves the lease to the shared parent `/var/lib/rig-lease`: see "Step 2" below.

- Source: `zbynekdrlik/camera-box` (public), commit `50571bddc2292a9adf342e7a5919b0ec80685e88` (main, v1.8.32).
- Read with `gh api repos/zbynekdrlik/camera-box/contents/<path>?ref=50571bddc2`; every file's git blob hash was checked against that commit's tree before the import.
- The first commit of the import (`60d30af`) holds the files byte for byte; the commits after it change only what this file lists under "Changed" and under "Step 2".
- Two commit messages of the import say more than happened (history is never rewritten, so the correction is here): `60d30af` says this file "comes with it", but it arrived in the next commit, `1535a62`; `1535a62` says it drops "43 imported test functions", but 31 were imported and dropped there, and the other 12 (the two whole test files of the gate) were never imported.

## Files

| Here | camera-box path | Blob at 50571bddc2 | Changed |
|---|---|---|---|
| `rig/lease/rig-lease-server.py` | `scripts/rig-lease-server.py` | `18cd9de003a0` | its own directory goes on `sys.path` through `realpath`, not `abspath` (the unit runs it through the `current` link; a running server must keep its own release when an install moves the link) |
| `rig/lease/rig_lease_state.py` | `scripts/rig_lease_state.py` | `6b62597d1081` | no |
| `rig/lease/rig_lease_write.py` | `scripts/rig_lease_write.py` | `2f716cc63de6` | `LIB`: `lib/rig-lease.sh` beside it is now `../lib/rig-lease.sh`, from its `realpath` (same reason as the server) |
| `rig/lease/rig_lease_booking.py` | `scripts/rig_lease_booking.py` | `6cece2d11b5e` | no |
| `rig/lease/rig_lease_queue.py` | `scripts/rig_lease_queue.py` | `ed3656a4cbc1` | no |
| `rig/lease/rig_lease_refresh.py` | `scripts/rig_lease_refresh.py` | `304a45dc3147` | no |
| `rig/lease/rig_lease_resources.py` | `scripts/rig_lease_resources.py` | `8a2204b18fb0` | `DEFAULT_TABLE` from its `realpath` (same reason as the server) |
| `rig/lease/rig_lease_sidecar.py` | `scripts/rig_lease_sidecar.py` | `e64412d55934` | no |
| `rig/lease/rig_serve_files.py` | `scripts/rig_serve_files.py` | `3362ce031a83` | no (not on the step's list: `rig-lease-server.py` imports it, the server does not start without it) |
| `rig/lease/rig-lease-resources.txt` | `scripts/rig-lease-resources.txt` | `2f5e84863032` | no |
| `rig/lib/rig-lease.sh` | `scripts/lib/rig-lease.sh` | `0189742aa2e5` | the two helpers it runs: `../rig_lease_{refresh,resources}.py` is now `../lease/...` |
| `rig/units/rig-lease-server.service` | `systemd/rig-lease-server.service` | `f9ddffd013fc` | `ExecStart` runs `%h/rig-live/current/lease/rig-lease-server.py` (was `%h/devel/camera-box/scripts/...`), its comment says so; not enabled anywhere |
| `rig/tests/test_rig_lease_booking_1580.py` | `tests/python/test_rig_lease_booking_1580.py` | `6b7aaf89562d` | path constants |
| `rig/tests/test_rig_lease_declared_hold_1580.py` | `tests/python/test_rig_lease_declared_hold_1580.py` | `ccf4947b2203` | path constants; 2 tests not imported (below) |
| `rig/tests/test_rig_lease_fifo_1580.py` | `tests/python/test_rig_lease_fifo_1580.py` | `402a8ea18c03` | path constants; 1 test not imported |
| `rig/tests/test_rig_lease_queue_1580.py` | `tests/python/test_rig_lease_queue_1580.py` | `5d3cc2e97b15` | path constant; 1 test not imported |
| `rig/tests/test_rig_lease_refresh_1383.py` | `tests/python/test_rig_lease_refresh_1383.py` | `25a1c8a72dd5` | path constants; 15 tests not imported, with their helper `_start_refresher` |
| `rig/tests/test_rig_lease_refresh_races_1383.py` | `tests/python/test_rig_lease_refresh_races_1383.py` | `17ea45ff892d` | path constant |
| `rig/tests/test_rig_lease_resources_1450.py` | `tests/python/test_rig_lease_resources_1450.py` | `be9ea08da361` | path constants; `test_no_script_takes_the_lease_without_a_declaration` scans all of `rig/` (camera-box: all of `scripts/`); 11 tests not imported, with their helpers `_gate`, `_FAKE_OBS`, `_yml_step`, `_ro_units_declared` |
| `rig/tests/test_rig_lease_same_run_reclaim_1548.py` | `tests/python/test_rig_lease_same_run_reclaim_1548.py` | `290395a7e8ef` | path constant |
| `rig/tests/test_rig_lease_server_1277.py` | `tests/python/test_rig_lease_server_1277.py` | `d3992c7998ae` | path constant |
| `rig/tests/test_rig_lease_state_1277.py` | `tests/python/test_rig_lease_state_1277.py` | `a531cf6093fc` | path constant; 1 test not imported; ruff F841: an unused `holder =` dropped (the call stays) |
| `rig/tests/test_rig_lease_view_1450.py` | `tests/python/test_rig_lease_view_1450.py` | `f76738862ac8` | path constants; `pytest.importorskip("rig_lease_resources")` is a plain import (a skip in disguise; the module is always there) |
| `rig/tests/test_rig_lease_write_1432.py` | `tests/python/test_rig_lease_write_1432.py` | `d8bf790bc476` | path constants |
| `rig/tests/test_rig_serve_routes_1404.py` | `tests/python/test_rig_serve_routes_1404.py` | `e136a65b0786` | path constant |

No file holds a literal password, token or key (checked for password/token/secret/key assignments, bearer values, private-key blocks and long opaque strings). The write routes' bearer token is read from a 0600 file at run time; the tests make a fresh random one.

Texts that still name camera-box paths (docstrings, log and error messages such as "the names are the atoms and groups of scripts/rig-lease-resources.txt") are unchanged: one test asserts on such a message. The paths a running server uses (lockdir, serve dir, token file) and the unit's `Description` changed in step 2, below.

## Step 2: the shared lease parent (15.12.2026)

The lease server moves to the dcontroller account while camera-box's scripts keep taking the lease as newlevel, so both accounts write the same files (design: #259 comment 7718676348, camera-box's answer after it, the lane's comment 7718964677). airuleset#1485 made dev1's parent `/var/lib/rig-lease` `root:root 0770` with a **per-uid ACL**: `user:newlevel:rwx`, `user:dcontroller:rwx`, the same as default entries, `other::---`; no group, no setgid, no sticky bit. What one account creates there inherits the ACL, so the other may rename the lockdir aside, delete its files and rewrite them.

Under a default ACL the kernel does not apply the umask: the group bits of a file's create mode become the ACL mask, and the mask caps the other account's entry. A `0600` file gets mask `---` (the other account can do nothing), `0666` gets `rw-`, `mkdir` gets `rwx` (measured in a temp dir with the same ACL, #259 comment 7718864609). So the changes set create modes, not a umask; the first design's `umask 002` / `UMask=0002` is not used, it would change nothing in the ACL dir.

| File | Changed in step 2 |
|---|---|
| `rig/lib/rig-lease.sh` | default lockdir `${RIG_LEASE_DIR:-/var/lib/rig-lease/lock}` (was `/var/tmp/rig-lease`); the header explains the shared parent and why every lease file keeps an open create mode |
| `rig/lease/rig_serve_files.py` | `DEFAULT_LEASE_DIR` `/var/lib/rig-lease/lock`; the serve dir defaults to `$RIG_LEASE_SERVE_DIR` or `/run/rig-lease/serve` (tmpfs, airuleset#1485; first `/var/lib/rig-lease/serve`, was `$XDG_RUNTIME_DIR/rig-lease-serve`: the account's runtime dir is `0700`, camera-box's mirror could not write there), so `runtime_serve_dir` and `SERVE_DIR_NAME` are gone; `serve_dir_problem` uses `rig_lease_trust` (an ACL mask in the group bits and the other lease account as owner are fine; a plain group-writable or world-writable dir is refused, as before); `ensure_serve_dir` creates `0o770` under a parent with a default ACL, else `0o700` as before; `read_mirror` opens `O_NOFOLLOW` / `O_NONBLOCK`, checks the raw fd (an `os.fdopen` of a directory leaked the fd), serves only a regular file, and trusts by `rig_lease_trust` (was: this uid only) |
| `rig/lease/rig_lease_sidecar.py` | the `.lock` is created `0o660` (was `0o600`) and `write_json` creates its temp `O_EXCL` with `0o660` (was `mkstemp`, a fixed `0600`); outside a default ACL the writer's umask still narrows both; `_trusted` uses `rig_lease_trust` (was: this uid only), so the server reads camera-box's queue ticket and bookings |
| `rig/lease/rig_lease_trust.py` | new (dcontroller's own): the trust rule. Another account's file is trusted when it is regular, not world-writable, and in a dir no outsider can write: no world bit, no plain group write (it reads the access ACL with `os.getxattr`: with an ACL the group bits are its mask, without one a real group), and owned by this account or root, or owned by another account with an ACL inside a parent this account or root owns, with a default ACL and no world bit. Refused: another account's file in sticky `/var/tmp`, in `/home/<someone>`, in a plain group dir |
| `rig/lease/rig_lease_booking.py` | `_default_lease_dir` `/var/lib/rig-lease/lock` |
| `rig/lease/rig_lease_write.py` | `default_token_file` `~/.secrets/rig-lease-token` (was `~/.config/camera-box/rig-lease-token`) |
| `rig/lease/rig-lease-server.py` | the handler's default `lease_dir` is `rig_serve_files.DEFAULT_LEASE_DIR`; help texts and the module doc name the new paths |
| `rig/lease/rig_lease_refresh.py`, `rig/lease/rig_lease_state.py` | docstrings only: `<lockdir>/holder.json` instead of the old path |
| `rig/units/rig-lease-server.service` | `Environment=RIG_LEASE_DIR=/var/lib/rig-lease/lock`, `RIG_LEASE_SERVE_DIR=/run/rig-lease/serve`, `RIG_LEASE_TOKEN_FILE=%h/.secrets/rig-lease-token`; Description and Documentation name dcontroller; no `UMask=` (a comment says why); the hardening comment rewritten (PrivateTmp no longer touches the lease) |
| `rig/tests/test_rig_serve_routes_1404.py` | 4 tests follow the new rule: `test_a_markers_file_another_account_could_plant_is_never_served` (was `..._owned_by_another_user_...`, which patched `owned_by_me`; now a world-writable file is refused), `test_default_serve_dir_is_in_the_shared_lease_parent` (was `..._on_the_user_runtime_tmpfs`), `test_one_lease_dir_default_for_the_server_and_the_writers` (the new path), `test_ensure_serve_dir_creates_a_dir_no_outsider_can_write` (was `..._a_private_dir`: no world bits instead of no group bits); and a comment only in `test_an_unreadable_markers_file_is_a_404_never_a_dropped_connection` ("read_mirror raises OSError", was "open() raises") |
| `rig/tests/test_rig_lease_refresh_1383.py`, `rig/tests/test_rig_lease_resources_1450.py` | docstrings only: which live lease dir a test never touches |
| `rig/tests/test_rig_lease_shared_dir_259.py` | new: the defaults, the unit's lines, and in a temp parent with dev1's ACL shape (written with `os.setxattr`, a second uid named) every file and dir the writers create (acquire, stale reclaim, refresh, queue, booking, serve dir) grants that uid rw / rwx and nothing to other accounts; outside an ACL the side files follow the umask and the serve dir stays `0700`; the trust rule on synthetic stats and through the real code paths (`os.geteuid` seen as another uid); a world-writable markers file, a planted symlink and a directory in its place (no fd leak) |
| `rig/tests/conftest.py` | new: every test runs with `RIG_LEASE_DIR`, `RIG_LEASE_SERVE_DIR` and `RIG_LEASE_TOKEN_FILE` on a temp dir. The old live lease was not writable by this account, the new one is |

What only the live dev1 proves: the other account really removing what this one made. A test here has no second uid (no root in CI); it asserts the ACL entry and mask the kernel checks. airuleset showed only the empty case live (newlevel's empty `probe.lock` removed by dcontroller, airuleset#1485), which needs nothing but write on the parent. Removing a held lockdir across accounts (holder.json and heartbeat inside) also needs the inherited mask: the step-2 cutover proves it live, with one acquire by one account and the release or stale reclaim by the other.

The marker file is on disk now (the runtime dir was tmpfs): the mirror's rewrites land on dev1's SSD.

## The restreamer window (15.12.2026)

ROZHODNUTÉ by the owner on camera-box#1580 (15.12.2026): restreamer holds the rig only 00:00-07:00 local time; camera-box's diff for its own copy is on #259 (comment 7743644244, camera-box `72cc1343c3`, not yet pushed when this was written). The same rule here, with one change of shape: the window table can be replaced by `RIG_LEASE_WINDOWS` (JSON), because this repo's tests start the server and the writers as processes a monkeypatch does not reach.

| File | Changed |
|---|---|
| `rig/lease/rig_lease_booking.py` | `WINDOWS = {"zbynekdrlik/restreamer": (0, 7)}`, `WINDOW_TZ = "Europe/Bratislava"`; `windows()` (`RIG_LEASE_WINDOWS` when set; an unreadable value keeps the table and says so on stderr), `window_text`, `in_window` (the window's end on the day the hold started, so no hold spans two nights; the end is `opens + (to - from) h`, never `replace(hour=24)`); `admit` takes `start` (an extend passes its acquire) and admits without a booking only inside the ceiling AND the window; an ask records its `window` |
| `rig/lease/rig_lease_write.py` | the 403 `booking_required` and `extend_not_granted` replies carry `window`; `_extend` passes the holder's `acquired_at` to `admit`; the route docs name the field |
| `rig/tests/conftest.py` | every test runs with `RIG_LEASE_WINDOWS={}` (every hour open), so the tests that hold the rig as restreamer do not pass or fail by the clock |
| `rig/tests/test_rig_lease_window_1580.py` | new (dcontroller's own): the table, holds inside and outside or past the window, other repos, a camera-box booking, an extend measured from its acquire, the 403s with the window through the write routes, an unreadable override, the tests' override |

## Ported from Rust

camera-box tested the shell client from three Rust files that run only bash against it; their crate leaves for vstack (vstack#72), so they are ported to pytest in `rig/tests/test_rig_lease_harness_830.py`, one test per Rust test with the same assertions (11 tests):

| camera-box path | Blob at 50571bddc2 | What it covers |
|---|---|---|
| `tests/harness_rig_lease.rs` | `8e52a5f10292` | acquire/release round trip, refusal naming a live foreign holder, stale reclaim by heartbeat or by a dead run, release never destroying another holder (#830) |
| `tests/harness_rig_lease_release_atomicity_857.rs` | `f3230c4b848c` | the release renames the lockdir aside before deleting it, with an `rm` shim (#857) |
| `tests/harness_rig_lease_holder_summary_atomicity_980.rs` | `e2b6d18b3b05` | the holder summary reads holder.json once, with a `python3` shim (#970/#980) |

## Not imported

**`scripts/rig-busy-gate.sh`** (blob `0e581a40dcaa`) and the tests that run or read it. The gate is the rig test's entry (the OBS busy check, the YouTube leg) and sources box-side code that stays in mediabox: `scripts/lib/obs-fleet.sh` (the box addresses, one of the shared helpers of design point 5), `scripts/obs_phase2.py` (the OBS WebSocket client that ships to the boxes) and `scripts/youtube_leg_e2e.py`. Design point 5 allows them only from mediabox's pinned helper bundle, which does not exist yet (step 0), so here the gate cannot run and its tests fail on the missing `obs-fleet.sh`. Asked on #259 as a design question; until it is answered the gate moves with the rig test (step 3).

Tests that test camera-box files staying there. Each keeps running in camera-box at its own path only while that file is there: those scripts stay in camera-box with its E2E (#259, decided 22.12.2026), so these tests stay there too. Its next release (after v1.8.41) has no lease library of its own: `scripts/lib/rig-lease.sh` there loads this one from `/opt/rig-live/<tag>/`, the tag and its files' sha256 pinned in `scripts/rig-live.pin` (#293), so an installed release on dev1 is never deleted without looking at that pin:

| Test (camera-box `tests/python/`) | What it needs |
|---|---|
| `test_rig_busy_gate_idle_hold_1404.py` (whole file, 7 tests) | runs `rig-busy-gate.sh` |
| `test_rig_lease_gate_line_1580.py` (whole file, 5 tests) | runs `rig-busy-gate.sh` |
| `test_rig_lease_declared_hold_1580.py::test_the_gate_declares_its_hold_and_reason_at_every_acquire_attempt` | reads `rig-busy-gate.sh` |
| `test_rig_lease_declared_hold_1580.py::test_the_full_path_gate_step_declares_an_honest_hold_and_a_reason` | reads `.github/workflows/full-path-e2e.yml` |
| `test_rig_lease_fifo_1580.py::test_the_gate_clears_its_own_ticket_on_every_exit` | reads `rig-busy-gate.sh` |
| `test_rig_lease_queue_1580.py::test_the_gate_beats_the_ticket_while_it_waits_and_clears_it_once_it_holds` | reads `rig-busy-gate.sh` |
| `test_rig_lease_refresh_1383.py`: `test_the_refresher_start_beat_refreshes_the_e2e_own_lease`, `test_every_refresher_beat_keeps_the_lease_fresh`, `test_the_soak_passes_its_own_lease_identity_explicitly`, `test_the_refresher_never_touches_a_foreign_holder`, `test_no_identity_means_the_refresher_leaves_the_lease_alone`, `test_rig_lease_run_id_takes_precedence_like_the_gate`, `test_a_dead_owner_s_lease_is_never_kept_alive`, `test_the_start_beat_reports_the_lease_identity_once_on_stderr`, `test_no_identity_means_no_lease_line_either` | run `scripts/lib/rig-heartbeat.sh` (a shared helper, design point 5) |
| `test_rig_lease_refresh_1383.py`: `test_the_av_soak_keeps_its_lease_through_the_one_helper`, `test_the_soak_s_error_warning_carries_the_reason`, `test_the_av_soak_declares_its_hold_ceiling_and_tells_the_abort_reasons_apart` | read `scripts/av-soak.sh` |
| `test_rig_lease_refresh_1383.py::test_the_default_hold_ceiling_matches_the_full_path_job_timeout` | reads `.github/workflows/full-path-e2e.yml` |
| `test_rig_lease_refresh_1383.py`: `test_the_gate_exits_promptly_and_leaves_the_lease_beaten`, `test_the_gate_keeps_its_lease_through_the_one_helper` | run / read `rig-busy-gate.sh` |
| `test_rig_lease_resources_1450.py`: `test_the_gate_refuses_an_unknown_declaration_before_any_lease_or_obs_read`, `test_the_gate_refuses_an_unreadable_table_and_a_raw_newline_never_reaches_the_log`, `test_the_gate_stops_at_45_when_the_table_breaks_after_its_check`, `test_the_gate_takes_the_declared_resources` | run `rig-busy-gate.sh` |
| `test_rig_lease_resources_1450.py`: `test_the_full_path_e2e_gate_declares_snv_video_and_resolume_on_every_recording_run`, `test_every_workflow_step_running_the_gate_declares_its_resources` | read camera-box's `.github/workflows/*.yml` |
| `test_rig_lease_resources_1450.py::test_the_fleet_deploy_declares_the_snv_cams` | reads camera-box's `.github/workflows/ci.yml` |
| `test_rig_lease_resources_1450.py::test_each_holder_script_declares_its_resources_on_its_acquire` (2 cases) | reads `scripts/av-soak.sh`, `scripts/av-restart-matrix.sh` |
| `test_rig_lease_resources_1450.py`: `test_the_ro_units_apply_holds_the_cams_of_the_venue_it_touches`, `test_the_ro_units_apply_claims_all_when_a_venue_has_no_atom`, `test_the_ro_units_apply_declares_by_the_fact_files_never_a_constant` | run `scripts/cambox-ro-units-apply.sh` and read `scripts/strih-boxes/*.env` |
| `test_rig_lease_state_1277.py::test_default_stale_secs_matches_rig_busy_gate_sh` | reads `rig-busy-gate.sh` |

Also left in camera-box: `scripts/rig-lease-release.sh` (the workflow's release wrapper of the gate) and `systemd/rig-lease-server.README.md`.

## Several holders (#259, 18.12.2026)

The lease line handed over by camera-box on 18.12.2026: the declared resources are held, not only shown (design: #259 comment 7841285965; the implementation details: the lane's Anchors-confirmed comment 7841489113). One `mkdir` of the one lockdir excluded every holder; now a scoped holder joins the lockdir and two holders on disjoint resources both hold it. camera-box's own copy of the lib, which only `mkdir`s `lock/` and judges the top `holder.json` + `heartbeat`, stays safe unchanged: it waits while any holder beats.

| File | Changed |
|---|---|
| `rig/lease/rig_lease_holders.py` | new (dcontroller's own): the format (`lock/holders/<lease_id>.json` + `.heartbeat`, the top record = a live holder's record with the union of the atoms and the largest `stale_secs`, every beat bumps the top heartbeat), the join under an flock on `<lockdir>-holders.lock` (old-format dir: the old same-run and stale rules; a top naming no holder = camera-box's copy over the dir, refused while live; stale and same-run holders dropped; refused on overlap, a refused join writes nothing), the release (the last one tears the lockdir down the #857 way, never under a foreign top), the lookup by lease id (none under a foreign top, except for the holder's own release); a holder file is read only when it is a regular file (O_NONBLOCK: a FIFO never blocks, a directory never leaks an fd), and a planted directory that cannot be removed is left and named, never wedging a join or a release; the top's `stale_secs` is the largest threshold this side judges a live holder by (its own, else the caller's default); every write keeps the top naming a written holder (a join writes the holder's file first and beats the top before writing it, a release the new top first); the old-format rules read a holder.json with no heartbeat yet as an acquire in progress (the no-holder grace on its age); accepted cost of beating the top before writing it: a kill between the two, in a join over a dead single-holder top, leaves that dead top beaten once, so the lockdir is refused until the top's threshold passes (at most its `stale_secs`, camera-box's default 5400 s) instead of at once; a failed drop after a successful join is one stderr line, never an error; the top rules the beat uses live here too (`lost`, `carry_to_top`, `hand_on_dead_top`, `top_fresh`) |
| `rig/lib/rig-lease.sh` | `rig_lease_acquire`: a declared holder, or any acquire of a lockdir with `holders/`, runs `rig_lease_holders.py join` (rc 4 = a filesystem error); `rig_lease_release`: a lockdir with `holders/` releases only the run's holder (`rig_lease_holders.py release`, rc 5 = no `holders/`: the single-holder release); the header and the function docs say so; `rig_lease_is_stale`: a holder.json with no heartbeat yet is an acquire in progress (camera-box's acquire writes it before the heartbeat), reclaimable only past the no-holder grace on holder.json's age (the third review: two acquirers both held; the `:8890` view keeps reading a missing heartbeat as stale); `rig_lease_write_holder` touches the heartbeat BEFORE it writes holder.json (and after), because camera-box's unchanged copy reads a holder.json with no heartbeat as a dead holder (the fourth review); accepted cost: a kill between that touch and the write, in a stale reclaim, leaves the dead holder beaten once, so it is refused until its threshold passes again (its own `stale_secs`, else 5400 s) instead of at once. A whole-rig acquire on a free rig is otherwise unchanged |
| `rig/lease/rig_lease_refresh.py` | in a lockdir with `holders/` the beat and `set_hold` act on the run's own record: the beat bumps its own heartbeat and the top one, a rewrite runs under the holders flock and carries over to the top when the top is that holder's record (keeping the top's union and largest `stale_secs`); under a top naming no holder (camera-box's copy took the dir over) both refuse without touching anything; a beat hands the top on from a dead kept holder to the live ones and carries its own record over to a top that is its record (neither when the top heartbeat was stale before the beat, never over a top rewritten meanwhile; an extend under a stale top writes only the holder's record); the whole beat and extend of that format run under the holders flock; `_owner` is `rig_lease_holders.owner`; the beat by repo + run id finds the run's NEWEST holder (an earlier record whose same-run drop failed never revives) |
| `rig/lease/rig_lease_write.py` | the acquire passes its atoms to its queue ticket and goes at once when no earlier waiter overlaps it (`queued` = the first overlapping waiter ahead); success, heartbeat, extend and release find the holder by its lease id (`rig_lease_holders.record_by_lease_id`; heartbeat and extend 404 for a holder camera-box's copy took the dir from, its release still clears its files); a 409's `holder` is the holder in the way (the view scoped to the acquirer's atoms; for a refusal by a holder the whole-rig answer when none covers them, so it always names one; a refusal by an earlier waiter keeps the scoped answer, null when no holder is in the way); `_resources` returns the resolved atoms too; `_read_holder` is gone |
| `rig/lease/rig_lease_queue.py` | a ticket carries `resources` (the acquirer's atoms; absent = the whole rig, as every camera-box ticket, read by `rig_lease_holders.atoms_of`); `queue()` entries carry it |
| `rig/lease/rig_lease_state.py` | the per-resource view reads every holder (the top for the single-holder format; each `holders/` record with its own beat and staleness; a top naming no holder is read like a single-holder top: its declared atoms, every atom when it declares none); a scoped answer's v1 keys are the covering holder's (a live one first, then the earliest); `holders` appended after `groups`; `_dir_state` also returns whether holder.json exists; the sentinel, the no-holder grace, `holder_stale_secs` and `_is_fresh` are `rig_lease_holders`' (one definition) |
| `rig/lease/rig-lease-server.py` | docs only: the route doc and the write lock's comment |
| `rig/tests/test_rig_lease_resources_1450.py` | `test_a_refused_scoped_acquire_keeps_the_one_held_by_line` pinned the refusal of a DISJOINT acquire (`resolume-snv` against `snv-video`), the behaviour this change removes: it now refuses an overlapping one (`snv-cams`), the same HELD_BY line contract |
| `rig/tests/test_rig_lease_view_1450.py`, `rig/tests/test_rig_serve_routes_1404.py` | the served keys and the golden free body gain `holders` (appended on purpose, as issues 1450 and 1580 did; the v1 prefix is unchanged) |
| `rig/tests/test_rig_lease_holders_259.py` | new: two disjoint holders, overlap, whole-rig against scoped, an old-protocol lockdir, stale / dead-run / same-run holders dropped, the release keeping the other and the last one tearing down, the beat, camera-box's copy waiting / reclaiming a dead dir / never run over, the view, the line's skip-ahead, the HTTP routes, the shared-ACL modes of the new files |
| `rig/tests/camera_box_copy/rig-lease.sh` | camera-box's `scripts/lib/rig-lease.sh` at camera-box main `47172f8781` (blob `7ccd2e736e59`), byte for byte (commit `685100d`): the old-protocol client of the tests above. Not run anywhere else; its helpers (`../rig_lease_refresh.py`, `../rig_lease_resources.py`) are not imported, the tests use only its whole-rig acquire, `rig_lease_is_stale` and release |

## The drop-in for camera-box's shim (#293, 19.12.2026)

camera-box's `scripts/lib/rig-lease.sh` becomes a shim that sources this lib from the shared release root (camera-box's plan on #293, comment 7858475047), so this lib must be a drop-in for camera-box's current lib: the same function names, arguments, stdout lines and return codes, plus the holders of #259. Every camera-box change to its lib since the import was diffed: camera-box `50571bddc2` (blob `0189742aa2e5`) against camera-box `dev` `3b11549` (blob `7ccd2e736e59`, byte for byte `rig/tests/camera_box_copy/rig-lease.sh`). Two commits touched it: `c747b8ba45` (issue 1603: the default lockdir `/var/lib/rig-lease/lock` and the shared-parent header; here since step 2) and `34a827144a` (issue 1603: the parent check), ported below.

| File | Changed |
|---|---|
| `rig/lib/rig-lease.sh` | camera-box `34a827144a`: `rig_lease_parent_problem` (byte for byte) and its check in `rig_lease_acquire` right after the resources check and before the sweep (byte for byte), so a scoped join refuses the same way (rc 3, never the join's rc 4); the acquire's doc names `RIG_LEASE_DIR_UNUSABLE=<parent>` and rc 3; from `c747b8ba45` the header's two lines on the old sticky `/var/tmp` lockdir |
| `rig/lib/rig-lease.sh` | dcontroller's own: the helpers (`lease/rig_lease_{refresh,resources,holders}.py`) are run with `python3 -B` from `$_RIG_LEASE_RELEASE/lease/` (through `_rig_lease_helper`), resolved once when the file is sourced (`realpath -e` of the file, then `pwd -P`, a `lease/` beside it, `declare -g`; a file that cannot name its release prints one stderr line and the source returns 1, and a helper call then refuses: resolve rc 3, join and release rc 4, refresh `RIG_LEASE_REFRESH=error ...` rc 2), never `$(dirname "${BASH_SOURCE[0]}")/..` at call time nor a guess from the working directory: camera-box's shim and the peers' CI source it from another account, possibly through a link or a relative path, and a shell that sourced one release must not run the next one's helpers after an install moves `current` |
| `rig/lib/rig-lease.sh` | dcontroller's own (the main session's ask on #293): `rig_lease_atom_holder <atom-or-group> [<own_run_id>]`, the read camera-box's "may I touch it?" checks need instead of the top record (rc 0 + the holder's summary, 1 none, 2 unknown name, 4 I/O); every rc 4 of the acquire and the release prints `RIG_LEASE_IO_ERROR=<what>` on stdout (`_rig_lease_io_error` for the ones the lib makes itself: the same stderr line as the helper's) |
| `rig/lease/rig_lease_holders.py` | dcontroller's own: `judge` (and `Verdict`, `_same_run`), the ONE decision of a join, now called by `_join_old_format` and `_join_holders` (unchanged rules; the reclaim warnings print only when the join goes ahead) and by `holder_of`, the read-only CLI `holder <lockdir> <atoms csv> [<own_run_id>]` (what a scoped join by another run would answer; rc 0 named, 3 none, never 1: a Python crash exits 1); only a missing lockdir under an existing parent is "nobody", anything it cannot open raises (a dangling link in place of the lockdir too), and a holder beat it cannot stat raises (`_age_at` is strict: only a missing beat is the never-fresh sentinel, everywhere but `top_fresh`), so the read and the join never count an unreadable holder as dead; under the holders flock, nothing in the lockdir written; `run_status` decodes the checker's answer with `errors="replace"` (an undecodable answer is "in progress", never a crash); `_io_error`: every rc 4, and every exception of the CLI (its traceback kept on stderr), prints its stderr line and `RIG_LEASE_IO_ERROR=<what>` on stdout (a bad `RIG_LEASE_HOLDER_LEASE_ID` too) |
| `rig/tests/test_rig_lease_atom_holder_293.py`, `rig/tests/test_rig_lease_io_error_293.py` | new (dcontroller's own): the read's contract (own scoped run, disjoint and overlapping holders, the top never the answer, whole-rig holders, camera-box's copy holding, over a dead multi-holder dir and dead over live holders, stale holders, an ended run, an acquire in progress, unknown names, read-only, and the read agreeing with a join over nine lease states) and the rc 4 line of the acquire, the release, a bad lease id and the read, which camera-box's gate parse never reads as a holder |
| `rig/units/rig-lease-server.service` | dcontroller's own: `ExecStart` runs `/opt/rig-live/current/lease/rig-lease-server.py` (was `%h/rig-live/current/...`) and its comment says so: the releases moved to the shared root `/opt/rig-live` (airuleset, #293 comment 7858521095), world-readable so newlevel and the peers' CI source the client from it |
| `rig/tests/test_rig_lease_dir_unusable_1603.py` | camera-box `tests/python/test_rig_lease_dir_unusable_1603.py` at `3b11549` (blob `7c5c0fc8788a`, from `ec9e694d0f`), byte for byte in `e088b7d`; then path constants, and `test_the_gate_stops_at_46_on_an_unusable_lease_parent_never_reaching_obs` with its `_FAKE_OBS` not imported (it runs `rig-busy-gate.sh`, which stays in camera-box; the docstring still names the gate) |
| `rig/tests/test_rig_lease_dropin_293.py` | new (dcontroller's own): every function camera-box's lib defines (read from the copy) is defined here; the copy is camera-box dev's blob; both libs print the same lines and codes on the single-holder paths and on an unusable parent; a scoped refusal's `RIG_LEASE_HELD_BY=` line reads like the top's summary; a scoped acquire refuses an unusable parent with rc 3; the lib runs its own helpers when sourced through a symlinked file by a relative path (then a `cd /`) and after the `current` link it was sourced through moved to another release; loaded by `eval` or with `realpath` failing it runs no helper planted in the working directory; the helpers write no bytecode into the release |

## The legacy acquire removed (#259, 19.12.2026)

camera-box let an acquire without `max_hold_s` and `reason` in (`expected_secs` alone, clamped to the repo's ceiling) until restreamer and songplayer declared their holds. Both do on `main`, and 0 of the server's 112 acquires from 15.12. to 19.12.2026 were of that kind.

| File | Changed |
|---|---|
| `rig/lease/rig_lease_write.py` | `_expected_secs`, `_declared` and the reply's `legacy` are gone: an acquire without a valid `max_hold_s` or `reason` is a 400 naming the field. A holder written before keeps beating, extending and releasing |
| `rig/lease/rig_lease_booking.py` | `LEGACY_REASON` is gone |
| `rig/lease/rig_lease_refresh.py` | a comment |
| `rig/tests/test_rig_lease_booking_1580.py` | the legacy acquire's tests are one that it is refused; the two on a heartbeat ceiling longer than the declared hold write such a holder by hand |
| `rig/tests/test_rig_lease_write_1432.py`, `test_rig_lease_queue_1580.py`, `test_rig_lease_view_1450.py` | their acquires declare `max_hold_s` and `reason` |

## A lease nobody can look at is a 503 (#259, 20.12.2026)

The view answered `held: false` whenever `os.path.isdir(<lockdir>)` was false, also for a lockdir whose parent was missing or closed to the server's account: every reader took a rig somebody held.

| File | Changed |
|---|---|
| `rig/lease/rig_lease_state.py` | `LeaseUnread` and `_lockdir_there` in the place of `os.path.isdir` in `_dir_state`: absent only under a parent this account can look into, else raised; `lease_view` looks at the lockdir before it loads the resource table, so the table's fallback never answers for an unread one |
| `rig/lease/rig-lease-server.py` | `GET /rig-lease.json` (scoped too) is 503 `{"error"}` on `LeaseUnread`; the marker route 503 when its dir is missing or its dir or file is closed (404 stays for an absent or untrusted file, a link, a directory in its place); both logged once per change |
| `rig/lease/rig_serve_files.py` | `ReadLog`, the once-per-change log; `read_mirror` raises when the file's dir is missing |
| `rig/tests/test_rig_lease_unread_259.py` | new |

## Allotted by dcontroller (dcontroller#445, owner 30.12.2026)

| File | Change |
|---|---|
| `rig/lease/rig_lease_booking.py` | a booking says `from` and `resources` and admits a hold only from then on and for these parts; `grant` refuses one that overlaps another repo's on the same part; `plan` lists a venue's next ones; `grant` / `revoke` run only for the account that owns `/opt/rig-live` (`RIG_LIVE_ROOT` in the tests). One without the two fields is no consent |
| `rig/lease/rig_lease_write.py` | the parts asked for (an extend: the parts held) go to the booking and into the ask; both 403s carry `ask` (whose session gives a booking), `resources` and `from` (when a booking of its own begins: then it is no ask) |
| `rig/lease/rig_lease_queue.py` | no `priority`: the line goes by who asked first, mediabox's gates too |
| `rig/lease/rig_test_routes.py` | each venue's `next` beside its `holders` |
| `rig/watch/rig_lease_watch_decision.py` | an ask goes to dcontroller alone |
