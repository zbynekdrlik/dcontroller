# Provenance of the rig lease

Imported on 14.12.2026 for dcontroller#259 step 1 (the `rig/` skeleton, proven with the lease's own tests). The lease moves to production only in step 2 (same port and URL); until then camera-box's copy is the one that runs.

- Source: `zbynekdrlik/camera-box` (public), commit `50571bddc2292a9adf342e7a5919b0ec80685e88` (main, v1.8.32).
- Read with `gh api repos/zbynekdrlik/camera-box/contents/<path>?ref=50571bddc2`; every file's git blob hash was checked against that commit's tree before the import.
- The first commit of the import (`60d30af`) holds the files byte for byte; the commits after it change only what this file lists under "Changed".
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

Texts that still name camera-box (docstrings, log and error messages such as "the names are the atoms and groups of scripts/rig-lease-resources.txt", the default token file `~/.config/camera-box/rig-lease-token`, the unit's `Description`) are unchanged: one test asserts on such a message, and the paths a running server uses are step 2's change, made together with the move.

## Ported from Rust

camera-box tested the shell client from three Rust files that run only bash against it; their crate leaves for vstack (vstack#72), so they are ported to pytest in `rig/tests/test_rig_lease_harness_830.py`, one test per Rust test with the same assertions (11 tests):

| camera-box path | Blob at 50571bddc2 | What it covers |
|---|---|---|
| `tests/harness_rig_lease.rs` | `8e52a5f10292` | acquire/release round trip, refusal naming a live foreign holder, stale reclaim by heartbeat or by a dead run, release never destroying another holder (#830) |
| `tests/harness_rig_lease_release_atomicity_857.rs` | `f3230c4b848c` | the release renames the lockdir aside before deleting it, with an `rm` shim (#857) |
| `tests/harness_rig_lease_holder_summary_atomicity_980.rs` | `e2b6d18b3b05` | the holder summary reads holder.json once, with a `python3` shim (#970/#980) |

## Not imported

**`scripts/rig-busy-gate.sh`** (blob `0e581a40dcaa`) and the tests that run or read it. The gate is the rig test's entry (the OBS busy check, the YouTube leg) and sources box-side code that stays in mediabox: `scripts/lib/obs-fleet.sh` (the box addresses, one of the shared helpers of design point 5), `scripts/obs_phase2.py` (the OBS WebSocket client that ships to the boxes) and `scripts/youtube_leg_e2e.py`. Design point 5 allows them only from mediabox's pinned helper bundle, which does not exist yet (step 0), so here the gate cannot run and its tests fail on the missing `obs-fleet.sh`. Asked on #259 as a design question; until it is answered the gate moves with the rig test (step 3).

Tests that test camera-box files staying there. Each keeps running in camera-box at its own path only while that file is there: they come back with their code (the gate's with the rig test, step 3; the heartbeat's and the soak's with the step that moves them), and step 2 must not remove camera-box's lease copy before then without carrying them (a `- [ ]` line under steps 2 and 3 on #259):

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
