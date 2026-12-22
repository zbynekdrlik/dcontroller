"""dcontroller#259 -- the declared resources are HELD, not only shown: two holders on disjoint resources
both get the lease.

18.12.2026: songplayer's deploy to resolume-snv waited at queue position 1 behind restreamer's E2E on
strih-snv + stream-snv, and a PP-only acquire (stream-pp) was refused the same way: one `mkdir` of the
one lockdir excluded every other holder. Design: #259 comment 7841285965 (several holders inside the one
lockdir, `holders/<lease_id>.json` with their own beat, the top holder.json for camera-box's old copy).

camera-box's own copy of the lib (`rig/tests/camera_box_copy/rig-lease.sh`, its blob byte for byte,
rig/lease/PROVENANCE.md) plays the old-protocol client: it only `mkdir`s lock/ and judges the top
holder.json + top heartbeat, unchanged. Every test runs in its own temp lease dir (conftest.py).
"""
from __future__ import annotations

import contextlib
import http.client
import importlib.util
import json
import os
import pathlib
import secrets
import struct
import subprocess
import sys
import threading
import time
from datetime import datetime, timezone

ROOT = pathlib.Path(__file__).resolve().parents[2]
SCRIPTS = ROOT / "rig" / "lease"
LIB = ROOT / "rig" / "lib" / "rig-lease.sh"
CAMERA_BOX_LIB = ROOT / "rig" / "tests" / "camera_box_copy" / "rig-lease.sh"
if str(SCRIPTS) not in sys.path:
    sys.path.insert(0, str(SCRIPTS))

import rig_lease_holders as rlho  # noqa: E402
import rig_lease_queue as rlq  # noqa: E402
import rig_lease_state as rls  # noqa: E402
import rig_lease_write as rlw  # noqa: E402

RS = "zbynekdrlik/restreamer"
SP = "zbynekdrlik/songplayer"
CB = "zbynekdrlik/camera-box"
TOKEN = secrets.token_urlsafe(24)


def _env(lease, extra=None):
    e = {k: v for k, v in os.environ.items() if not k.startswith(("RIG_LEASE_", "GITHUB_"))}
    e["RIG_LEASE_DIR"] = str(lease)
    e["RIG_LEASE_WINDOWS"] = "{}"
    e.update(extra or {})
    return e


def _bash(lease, script, *args, env=None, lib=LIB):
    return subprocess.run(["bash", "-c", 'set -uo pipefail; . "$0"; ' + script, str(lib), *args],
                          capture_output=True, text=True, env=_env(lease, env), timeout=60)


def _acquire(lease, repo, run_id, resources=None, stale=None, lib=LIB):
    env = {}
    if resources is not None:
        env["RIG_LEASE_RESOURCES"] = resources
    if stale is not None:
        env["RIG_LEASE_HOLDER_STALE_SECS"] = str(stale)
    return _bash(lease, 'rig_lease_acquire "$@"; echo "rc=$?"', repo, run_id, f"https://x/{run_id}", "job",
                 "2099-01-01T00:00:00Z", env=env, lib=lib)


def _ok(r):
    assert r.stdout.splitlines()[-2:] in (["RIG_LEASE_ACQUIRED", "rc=0"], ["RIG_LEASE_RECLAIMED", "rc=0"]), (
        r.stdout + r.stderr)


def _top(lease):
    return json.loads((lease / "holder.json").read_text())


def _members(lease):
    out = {}
    for p in sorted((lease / "holders").glob("*.json")):
        if not p.is_file():
            continue
        data = json.loads(p.read_text())
        out[data["run_id"]] = (p.stem, data)
    return out


def _age(path, seconds):
    t = time.time() - seconds
    os.utime(path, (t, t))


def _member_beat(lease, run_id):
    return lease / "holders" / (_members(lease)[run_id][0] + ".heartbeat")


def _two_disjoint(lease, stale=None):
    _ok(_acquire(lease, RS, "1", "strih-snv,stream-snv", stale=stale))
    _ok(_acquire(lease, SP, "2", "resolume-snv", stale=stale))


def _summary(repo, run_id):
    return f"{repo}#{run_id} run_url=https://x/{run_id} job=job expected_release_at=2099-01-01T00:00:00Z"


# --- the join -----------------------------------------------------------------------------------------


def test_two_holders_on_disjoint_resources_both_hold_the_lease(tmp_path):
    lease = tmp_path / "lock"
    r1 = _acquire(lease, RS, "1", "strih-snv,stream-snv")
    r2 = _acquire(lease, SP, "2", "resolume-snv")
    assert r1.stdout.splitlines() == ["RIG_LEASE_ACQUIRED", "rc=0"], r1.stdout + r1.stderr
    assert r2.stdout.splitlines() == ["RIG_LEASE_ACQUIRED", "rc=0"], r2.stdout + r2.stderr
    members = _members(lease)
    assert set(members) == {"1", "2"}
    for run_id, (lease_id, data) in members.items():
        assert rlho.valid_lease_id(lease_id) and data["lease_id"] == lease_id
        assert (lease / "holders" / (lease_id + ".heartbeat")).is_file()
    assert members["1"][1]["resources"] == ["strih-snv", "stream-snv"]
    assert members["2"][1]["resources"] == ["resolume-snv"]
    top = _top(lease)
    # the top: the first holder's record, the union of the atoms (canonical order)
    assert (top["repo"], top["run_id"]) == (RS, "1")
    assert top["resources"] == ["strih-snv", "stream-snv", "resolume-snv"]
    assert (lease / "heartbeat").is_file()


def test_an_acquirers_short_stale_limit_never_drops_a_beating_holder(tmp_path):
    """22.12.2026 11:48: an acquire of strih-pp with the stale limit 10 dropped camera-box's live hold of
    resolume-snv, which beats every 30 s."""
    for number, mine in enumerate(("strih-pp", "resolume-snv", None)):  # disjoint, the same one, the whole rig
        lease = tmp_path / f"lock{number}"
        _ok(_acquire(lease, CB, "1", "resolume-snv"))
        _age(_member_beat(lease, "1"), 45)
        _age(lease / "heartbeat", 45)
        r = _bash(lease, 'rig_lease_acquire "$@"; echo "rc=$?"', RS, "2", "https://x/2", "job", "2099-01-01T00:00:00Z",
                  "10", env={"RIG_LEASE_RESOURCES": mine} if mine else {})
        assert "1" in _members(lease), (mine, r.stdout + r.stderr)
        assert r.stdout.splitlines()[-1] == ("rc=0" if mine == "strih-pp" else "rc=1"), r.stdout + r.stderr
    # A whole-rig holder of the old form, with no holders/ beside it.
    lease = tmp_path / "old"
    _ok(_acquire(lease, CB, "1"))
    _age(lease / "heartbeat", 45)
    r = _bash(lease, 'rig_lease_acquire "$@"; echo "rc=$?"', RS, "2", "https://x/2", "job", "2099-01-01T00:00:00Z", "10")
    assert r.stdout.splitlines()[-1] == "rc=1", r.stdout + r.stderr


def test_a_third_disjoint_holder_joins_too_and_a_pp_holder_beside_snv(tmp_path):
    lease = tmp_path / "lock"
    _two_disjoint(lease)
    _ok(_acquire(lease, "zbynekdrlik/obs", "3", "stream-pp"))
    assert set(_members(lease)) == {"1", "2", "3"}
    assert _top(lease)["resources"] == ["strih-snv", "stream-snv", "resolume-snv", "stream-pp"]


def test_an_overlapping_acquire_is_refused_naming_the_holder_in_its_way_and_writes_nothing(tmp_path):
    lease = tmp_path / "lock"
    _two_disjoint(lease)
    before = sorted(p.name for p in (lease / "holders").iterdir())
    top_before = (lease / "holder.json").read_text()
    r = _acquire(lease, "zbynekdrlik/obs", "3", "resolume-snv,imag")
    assert r.stdout.splitlines() == ["RIG_LEASE_HELD_BY=" + _summary(SP, "2"), "rc=1"], r.stdout + r.stderr
    assert sorted(p.name for p in (lease / "holders").iterdir()) == before
    assert (lease / "holder.json").read_text() == top_before


def test_a_whole_rig_acquire_against_scoped_holders_is_refused(tmp_path):
    lease = tmp_path / "lock"
    _ok(_acquire(lease, SP, "2", "resolume-snv"))
    r = _acquire(lease, CB, "9")
    assert r.stdout.splitlines() == ["RIG_LEASE_HELD_BY=" + _summary(SP, "2"), "rc=1"], r.stdout + r.stderr
    assert set(_members(lease)) == {"2"}


def test_a_whole_rig_holder_refuses_a_scoped_join(tmp_path):
    lease = tmp_path / "lock"
    _ok(_acquire(lease, CB, "9"))
    assert not (lease / "holders").exists(), "a whole-rig holder on a free rig keeps the single-holder format"
    r = _acquire(lease, SP, "2", "resolume-snv")
    assert r.stdout.splitlines() == ["RIG_LEASE_HELD_BY=" + _summary(CB, "9"), "rc=1"], r.stdout + r.stderr
    assert not (lease / "holders").exists() and _top(lease)["run_id"] == "9"


def test_an_old_protocol_lockdir_refuses_a_scoped_join_even_on_disjoint_resources(tmp_path):
    lease = tmp_path / "lock"
    # camera-box's own copy takes the lease (plain mkdir, holder.json, heartbeat, no holders/)
    r = _acquire(lease, CB, "47904353395", lib=CAMERA_BOX_LIB)
    assert r.stdout.splitlines() == ["RIG_LEASE_ACQUIRED", "rc=0"], r.stdout + r.stderr
    r = _acquire(lease, SP, "2", "resolume-snv")
    assert "rc=1" in r.stdout and f"RIG_LEASE_HELD_BY={CB}#47904353395 " in r.stdout, r.stdout + r.stderr
    # an old-protocol holder that DECLARED disjoint atoms still holds the whole lockdir
    (lease / "holder.json").write_text(json.dumps({**_top(lease), "resources": ["resolume-pp"]}))
    r = _acquire(lease, SP, "2", "resolume-snv")
    assert "rc=1" in r.stdout, r.stdout + r.stderr
    assert not (lease / "holders").exists()


def test_a_stale_holder_is_dropped_by_the_next_join(tmp_path):
    lease = tmp_path / "lock"
    _two_disjoint(lease, stale=180)
    _age(_member_beat(lease, "1"), 600)  # restreamer's run died: its own beat stopped
    gone = _members(lease)["1"][0]
    r = _acquire(lease, "zbynekdrlik/obs", "3", "strih-snv", stale=180)
    assert r.stdout.splitlines() == ["RIG_LEASE_RECLAIMED", "rc=0"], r.stdout + r.stderr
    assert "RIG LEASE STALE RECLAIM" in r.stderr and _summary(RS, "1") in r.stderr
    assert set(_members(lease)) == {"2", "3"}
    assert not list((lease / "holders").glob(gone + ".*"))
    top = _top(lease)
    assert (top["repo"], top["run_id"]) == (SP, "2"), "the dead top holder gives its place to a live one"
    assert top["resources"] == ["strih-snv", "resolume-snv"]


def test_a_holder_whose_run_is_not_in_progress_is_dropped(tmp_path):
    lease = tmp_path / "lock"
    _two_disjoint(lease)
    status = tmp_path / "status.sh"
    status.write_text('#!/usr/bin/env bash\n[ "$2" = "1" ] && echo not_in_progress || echo in_progress\n')
    status.chmod(0o755)
    r = _bash(lease, 'rig_lease_acquire "$@"; echo "rc=$?"', "zbynekdrlik/obs", "3", "https://x/3", "job",
              "2099-01-01T00:00:00Z", env={"RIG_LEASE_RESOURCES": "stream-snv", "RIG_LEASE_RUN_STATUS_CMD": str(status)})
    assert r.stdout.splitlines() == ["RIG_LEASE_RECLAIMED", "rc=0"], r.stdout + r.stderr
    assert set(_members(lease)) == {"2", "3"}


def test_the_same_run_takes_back_its_own_earlier_holder(tmp_path):
    """issue 1548 in the new format: a re-run keeps its run id, its earlier attempt died with it."""
    lease = tmp_path / "lock"
    _two_disjoint(lease)
    first = _members(lease)["2"][0]
    r = _acquire(lease, SP, "2", "resolume-snv")
    assert r.stdout.splitlines() == ["RIG_LEASE_RECLAIMED", "rc=0"], r.stdout + r.stderr
    assert "SAME RUN RECLAIM" in r.stderr
    assert set(_members(lease)) == {"1", "2"} and _members(lease)["2"][0] != first


# --- the release --------------------------------------------------------------------------------------


def test_one_release_keeps_the_other_holder_and_a_valid_top(tmp_path):
    lease = tmp_path / "lock"
    _two_disjoint(lease, stale=180)
    r = _bash(lease, 'rig_lease_release "$@"', "1")
    assert r.returncode == 0, r.stdout + r.stderr
    assert lease.is_dir() and set(_members(lease)) == {"2"}
    top = _top(lease)
    sp = _members(lease)["2"][1]
    assert top == sp, "the top is the live holder's own record (its atoms, its stale_secs)"
    assert top["resources"] == ["resolume-snv"] and top["stale_secs"] == 180


def test_the_last_release_removes_the_lockdir(tmp_path):
    lease = tmp_path / "lock"
    _two_disjoint(lease)
    assert _bash(lease, 'rig_lease_release "$@"', "2").returncode == 0
    r = _bash(lease, 'rig_lease_release "$@"', "1")
    assert r.returncode == 0 and "released." in r.stdout, r.stdout + r.stderr
    assert not lease.exists()
    assert not list(tmp_path.glob("lock.releasing.*"))


def test_a_release_of_a_run_that_holds_nothing_changes_nothing(tmp_path):
    lease = tmp_path / "lock"
    _two_disjoint(lease)
    top = (lease / "holder.json").read_text()
    r = _bash(lease, 'rig_lease_release "$@"', "77")
    assert r.returncode == 0 and "NOT releasing" in r.stderr, r.stdout + r.stderr
    assert set(_members(lease)) == {"1", "2"} and (lease / "holder.json").read_text() == top


def test_the_release_with_a_lease_id_takes_only_that_holder(tmp_path):
    lease = tmp_path / "lock"
    _two_disjoint(lease)
    r = _bash(lease, 'rig_lease_release "$@"', "2", "0" * 32)
    assert r.returncode == 0 and set(_members(lease)) == {"1", "2"}, r.stdout + r.stderr
    r = _bash(lease, 'rig_lease_release "$@"', "2", _members(lease)["2"][0])
    assert r.returncode == 0 and set(_members(lease)) == {"1"}, r.stdout + r.stderr


def test_the_last_live_release_also_drops_a_dead_holder_and_frees_the_rig(tmp_path):
    lease = tmp_path / "lock"
    _two_disjoint(lease, stale=180)
    _age(_member_beat(lease, "1"), 600)
    assert _bash(lease, 'rig_lease_release "$@"', "2").returncode == 0
    assert not lease.exists(), "only a dead holder was left: camera-box's copy must not wait for it"


# --- the beat ------------------------------------------------------------------------------------------


def test_a_holders_beat_bumps_its_own_and_the_top_heartbeat_only_for_it(tmp_path):
    lease = tmp_path / "lock"
    _two_disjoint(lease)
    for p in (lease / "heartbeat", _member_beat(lease, "1"), _member_beat(lease, "2")):
        _age(p, 300)
    r = _bash(lease, 'rig_lease_refresh_if_mine "$@"', SP, "2", "900")
    assert r.returncode == 0 and "refreshed" in r.stdout, r.stdout + r.stderr
    assert time.time() - os.stat(lease / "heartbeat").st_mtime < 60
    assert time.time() - os.stat(_member_beat(lease, "2")).st_mtime < 60
    assert time.time() - os.stat(_member_beat(lease, "1")).st_mtime > 250, "another holder's beat is its own"
    assert _bash(lease, 'rig_lease_refresh_if_mine "$@"', SP, "77", "900").returncode == 1


def test_a_rolling_beat_moves_the_holders_release_and_the_top_that_carries_it(tmp_path):
    lease = tmp_path / "lock"
    _bash(lease, 'rig_lease_acquire "$@"', "camera-box-av-soak", "s1", "", "av-soak", "2026-01-01T00:00:00Z",
          env={"RIG_LEASE_RESOURCES": "snv-video"})
    _ok(_acquire(lease, SP, "2", "resolume-snv"))
    r = _bash(lease, 'rig_lease_refresh_if_mine "$@"', "camera-box-av-soak", "s1")
    assert r.returncode == 0, r.stdout + r.stderr
    member, top = _members(lease)["s1"][1], _top(lease)
    assert member["expected_release_at"] != "2026-01-01T00:00:00Z"
    assert top["expected_release_at"] == member["expected_release_at"]
    assert top["resources"] == ["snv-cams", "strih-snv", "stream-snv", "imag", "resolume-snv"], "the union stays"


# --- camera-box's old copy, unchanged ------------------------------------------------------------------


def test_camera_box_s_copy_waits_while_any_holder_beats_and_never_reclaims(tmp_path):
    lease = tmp_path / "lock"
    _ok(_acquire(lease, RS, "1", "strih-snv,stream-snv", stale=180))
    _ok(_acquire(lease, SP, "2", "resolume-snv", stale=600))
    assert _top(lease)["stale_secs"] == 600, "the top threshold is the largest live holder's"
    # restreamer (the top record) died 20 min ago; songplayer beat 5 min ago (its beat bumped the top's)
    _age(_member_beat(lease, "1"), 1200)
    _age(_member_beat(lease, "2"), 300)
    _age(lease / "heartbeat", 300)
    top = (lease / "holder.json").read_text()
    assert _bash(lease, 'rig_lease_is_stale 5400', lib=CAMERA_BOX_LIB).returncode == 1
    r = _acquire(lease, CB, "47904353395", lib=CAMERA_BOX_LIB)
    assert r.stdout.splitlines() == ["RIG_LEASE_HELD_BY=" + _summary(RS, "1"), "rc=1"], r.stdout + r.stderr
    assert (lease / "holder.json").read_text() == top and set(_members(lease)) == {"1", "2"}
    # its own release of its own run never touches the holders
    _bash(lease, 'rig_lease_release "$@"', "47904353395", lib=CAMERA_BOX_LIB)
    assert lease.is_dir() and set(_members(lease)) == {"1", "2"}


def test_camera_box_s_copy_takes_the_rig_once_the_last_holder_released(tmp_path):
    lease = tmp_path / "lock"
    _two_disjoint(lease)
    assert "rc=1" in _acquire(lease, CB, "47904353395", lib=CAMERA_BOX_LIB).stdout
    _bash(lease, 'rig_lease_release "$@"', "1")
    assert "rc=1" in _acquire(lease, CB, "47904353395", lib=CAMERA_BOX_LIB).stdout
    _bash(lease, 'rig_lease_release "$@"', "2")
    r = _acquire(lease, CB, "47904353395", lib=CAMERA_BOX_LIB)
    assert r.stdout.splitlines() == ["RIG_LEASE_ACQUIRED", "rc=0"], r.stdout + r.stderr


def test_a_dead_multi_holder_dir_is_reclaimed_by_camera_box_and_then_never_run_over(tmp_path):
    lease = tmp_path / "lock"
    _two_disjoint(lease, stale=180)
    for p in (lease / "heartbeat", _member_beat(lease, "1"), _member_beat(lease, "2")):
        _age(p, 600)
    # every holder is dead: camera-box's copy reclaims (never a permanent deadlock); it rewrites the top only
    r = _acquire(lease, CB, "47904353395", lib=CAMERA_BOX_LIB)
    assert r.stdout.splitlines() == ["RIG_LEASE_RECLAIMED", "rc=0"], r.stdout + r.stderr
    assert _top(lease)["run_id"] == "47904353395"
    # while it beats, a scoped join is refused: the top names no holder, it is camera-box's whole-rig hold
    r = _acquire(lease, SP, "5", "resolume-pp")
    assert r.stdout.splitlines()[-1] == "rc=1" and f"RIG_LEASE_HELD_BY={CB}#47904353395 " in r.stdout, r.stdout
    assert _top(lease)["run_id"] == "47904353395"
    view = rls.lease_view(str(lease), datetime.now(timezone.utc), 5400, scope="resolume-pp")
    assert view["held"] is True and view["holder"]["repo"] == CB
    # its release takes the whole lockdir, the dead holders with it
    _bash(lease, 'rig_lease_release "$@"', "47904353395", lib=CAMERA_BOX_LIB)
    assert not lease.exists()


def test_a_join_over_a_dead_camera_box_top_takes_the_dir_back(tmp_path):
    lease = tmp_path / "lock"
    _two_disjoint(lease, stale=180)
    for p in (lease / "heartbeat", _member_beat(lease, "1"), _member_beat(lease, "2")):
        _age(p, 600)
    _ok(_acquire(lease, CB, "47904353395", lib=CAMERA_BOX_LIB))
    _age(lease / "heartbeat", 7200)  # camera-box died too
    r = _acquire(lease, SP, "5", "resolume-pp")
    assert r.stdout.splitlines() == ["RIG_LEASE_RECLAIMED", "rc=0"], r.stdout + r.stderr
    assert set(_members(lease)) == {"5"} and _top(lease)["run_id"] == "5"


# --- the view ------------------------------------------------------------------------------------------


def test_the_view_holds_each_atom_by_its_own_holder_and_lists_the_holders(tmp_path):
    lease = tmp_path / "lock"
    _two_disjoint(lease, stale=180)
    now = datetime.now(timezone.utc)
    v = rls.lease_view(str(lease), now, 5400)
    assert v["held"] is True and v["holder"]["run_id"] == "1" and v["stale"] is False
    held = {a: (e["held"], (e["holder"] or {}).get("run_id")) for a, e in v["resources"].items()}
    assert held["strih-snv"] == held["stream-snv"] == (True, "1")
    assert held["resolume-snv"] == (True, "2")
    assert held["snv-cams"] == held["imag"] == held["stream-pp"] == (False, None)
    assert v["resources"]["resolume-snv"]["declared"] == ["resolume-snv"]
    assert [(h["repo"], h["run_id"], h["resources"], h["via"], h["stale"]) for h in v["holders"]] == [
        (RS, "1", ["strih-snv", "stream-snv"], "scoped", False), (SP, "2", ["resolume-snv"], "scoped", False)]
    assert not any("lease_id" in h for h in v["holders"]), "the write capability is never served"
    assert "lease_id" not in json.dumps(v)
    # restreamer's scoped read and songplayer's: each sees its own holder; a free atom reads free
    mine = rls.lease_view(str(lease), now, 5400, scope="resolume-snv")
    assert mine["held"] is True and mine["holder"]["repo"] == SP and mine["scope"] == ["resolume-snv"]
    assert rls.lease_view(str(lease), now, 5400, scope="strih-snv,stream-snv")["holder"]["repo"] == RS
    free = rls.lease_view(str(lease), now, 5400, scope="snv-cams")
    assert free["held"] is False and free["holder"] is None


def test_a_dead_holder_shows_stale_and_a_live_one_answers_a_scope_both_cover(tmp_path):
    lease = tmp_path / "lock"
    _two_disjoint(lease, stale=180)
    _age(_member_beat(lease, "1"), 600)
    now = datetime.now(timezone.utc)
    v = rls.lease_view(str(lease), now, 5400)
    assert v["stale"] is False, "the top heartbeat is fresh while songplayer beats"
    assert v["resources"]["strih-snv"]["stale"] is True and v["resources"]["resolume-snv"]["stale"] is False
    both = rls.lease_view(str(lease), now, 5400, scope="strih-snv,resolume-snv")
    assert both["holder"]["repo"] == SP and both["stale"] is False, "a live holder answers first (fail-closed)"


def test_the_whole_rig_view_of_a_single_holder_is_unchanged(tmp_path):
    lease = tmp_path / "lock"
    _ok(_acquire(lease, CB, "9"))
    v = rls.lease_view(str(lease), datetime.now(timezone.utc), 5400)
    assert [(h["run_id"], h["resources"], h["via"]) for h in v["holders"]] == [("9", None, "legacy")]
    assert all(e["held"] and e["holder"]["run_id"] == "9" for e in v["resources"].values())


# --- the HTTP routes and the line ---------------------------------------------------------------------


def _body(repo, run_id, resources, hold=900):
    return {"repo": repo, "run_id": run_id, "run_url": f"https://github.com/{repo}/actions/runs/{run_id}",
            "job": "e2e", "max_hold_s": hold, "reason": f"e2e of {repo}", "resources": resources}


def test_the_line_lets_a_waiter_through_only_when_it_overlaps_no_earlier_waiter(tmp_path):
    lease = str(tmp_path / "lock")
    assert rlw.acquire(lease, _body(RS, "1", "strih-snv,stream-snv"), 5400).status == 200
    # obs waits for strih-snv: the holder in its way is restreamer
    obs = rlw.acquire(lease, _body("zbynekdrlik/obs", "3", "snv-cams,strih-snv"), 5400)
    assert obs.status == 409 and obs.payload["holder"]["repo"] == RS and obs.payload["queue_position"] == 1
    # songplayer overlaps neither restreamer nor obs: it takes the lease at once, past obs
    sp = rlw.acquire(lease, _body(SP, "2", "resolume-snv"), 5400)
    assert sp.status == 200, sp.payload
    assert sp.payload["resources"] == ["resolume-snv"] and sp.payload["holder"]["repo"] == SP
    # tally's snv-cams is free of holders, but obs waits for it first: FIFO among overlapping ones
    tally = rlw.acquire(lease, _body("zbynekdrlik/tally", "4", "snv-cams"), 5400)
    assert tally.status == 409 and tally.payload["queued"]["repo"] == "zbynekdrlik/obs", tally.payload
    assert tally.payload["holder"] is None, "no holder is in tally's way, only the earlier waiter"
    assert [q["repo"] for q in rlq.queue(lease)] == ["zbynekdrlik/obs", "zbynekdrlik/tally"]
    assert rlq.queue(lease)[0]["resources"] == ["snv-cams", "strih-snv"]


def test_a_waiting_camera_box_gate_blocks_every_acquire_behind_it(tmp_path):
    lease = str(tmp_path / "lock")
    assert rlw.acquire(lease, _body(RS, "1", "strih-snv"), 5400).status == 200
    # camera-box's gate (its own copy of the queue CLI) waits for the whole rig: a ticket without resources
    rlq.beat(lease, CB, "47904353395", "https://x", "full-path")
    pp = rlw.acquire(lease, _body(SP, "2", "resolume-pp"), 5400)
    assert pp.status == 409 and pp.payload["queued"]["repo"] == CB, pp.payload


class _Server:
    def __init__(self, lease_dir, token_file):
        spec = importlib.util.spec_from_file_location("rig_lease_server_259", SCRIPTS / "rig-lease-server.py")
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
        self.server = mod.make_server("127.0.0.1", 0, str(lease_dir), 5400, token_file=str(token_file))
        self.host, self.port = self.server.server_address
        self._t = threading.Thread(target=self.server.serve_forever, daemon=True)

    def __enter__(self):
        self._t.start()
        return self

    def __exit__(self, *exc):
        self.server.shutdown()
        self.server.server_close()
        self._t.join(timeout=5)

    def call(self, method, path, body=None):
        conn = http.client.HTTPConnection(self.host, self.port, timeout=30)
        try:
            headers = {"Authorization": f"Bearer {TOKEN}", "Content-Type": "application/json"}
            conn.request(method, path, body=None if body is None else json.dumps(body).encode(), headers=headers)
            resp = conn.getresponse()
            return resp.status, json.loads(resp.read() or b"null")
        finally:
            conn.close()


def test_two_http_acquires_on_disjoint_repos_resources_both_get_200(tmp_path):
    lease = tmp_path / "lock"
    token = tmp_path / "token"
    token.write_text(TOKEN + "\n")
    token.chmod(0o600)
    with _Server(lease, token) as s:
        st1, rs = s.call("POST", "/rig-lease/acquire", _body(RS, "50284857408", "strih-snv,stream-snv", 4200))
        st2, sp = s.call("POST", "/rig-lease/acquire", _body(SP, "50290000001", "resolume-snv", 1800))
        assert (st1, st2) == (200, 200), (rs, sp)
        assert rs["lease_id"] != sp["lease_id"] and sp["holder"]["repo"] == SP
        st, overlap = s.call("POST", "/rig-lease/acquire", _body("zbynekdrlik/obs", "7", "stream-snv"))
        assert st == 409 and overlap["holder"]["repo"] == RS, overlap
        _, view = s.call("GET", "/rig-lease.json")
        assert [h["repo"] for h in view["holders"]] == [RS, SP]
        assert view["resources"]["resolume-snv"]["holder"]["repo"] == SP
        # each holder beats, extends and releases its own part
        st, beat = s.call("POST", "/rig-lease/heartbeat", {"lease_id": sp["lease_id"]})
        assert st == 200 and beat["refreshed"] is True, beat
        st, ext = s.call("POST", "/rig-lease/extend", {"lease_id": rs["lease_id"], "max_hold_s": 4400,
                                                      "reason": "a longer E2E"})
        assert st == 200 and ext["extended"] is True, ext
        assert _top(lease)["declared_hold_s"] == 4400, "the top carries its holder's extended hold"
        st, rel = s.call("POST", "/rig-lease/release", {"lease_id": sp["lease_id"]})
        assert st == 200 and rel["released"] is True
        _, view = s.call("GET", "/rig-lease.json")
        assert view["held"] is True and [h["repo"] for h in view["holders"]] == [RS]
        assert view["resources"]["resolume-snv"]["held"] is False
        st, rel = s.call("POST", "/rig-lease/release", {"lease_id": rs["lease_id"]})
        assert st == 200 and rel["released"] is True
    assert not lease.exists()


# --- the shared parent (dev1's /var/lib/rig-lease ACL) --------------------------------------------------

_ACCESS, _DEFAULT = "system.posix_acl_access", "system.posix_acl_default"


def _acl_blob(other_uid):
    entries = [(0x01, 7, 0xFFFFFFFF), (0x02, 7, other_uid), (0x04, 7, 0xFFFFFFFF), (0x10, 7, 0xFFFFFFFF),
               (0x20, 0, 0xFFFFFFFF)]
    return struct.pack("<I", 2) + b"".join(struct.pack("<HHI", *e) for e in entries)


def _granted(path, uid):
    raw = os.getxattr(path, _ACCESS, follow_symlinks=False)
    entries = [struct.unpack_from("<HHI", raw, 4 + 8 * k) for k in range((len(raw) - 4) // 8)]
    named = [perm for tag, perm, eid in entries if tag == 0x02 and eid == uid]
    mask = [perm for tag, perm, _ in entries if tag == 0x10]
    return (named[0] & mask[0]) if named and mask else 0


def test_the_new_files_in_the_shared_parent_are_usable_by_the_other_lease_account(tmp_path):
    parent = tmp_path / "var-lib-rig-lease"
    parent.mkdir()
    os.chmod(parent, 0o770)
    other = os.geteuid() + 1
    os.setxattr(parent, _ACCESS, _acl_blob(other))
    os.setxattr(parent, _DEFAULT, _acl_blob(other))
    lease = parent / "lock"
    _two_disjoint(lease)
    assert _bash(lease, 'rig_lease_refresh_if_mine "$@"', SP, "2").returncode == 0
    names = {str(p.relative_to(parent)) for p in parent.rglob("*")}
    assert {"lock", "lock/holders", "lock/holder.json", "lock/heartbeat", "lock-holders.lock"} <= names, names
    for p in parent.rglob("*"):
        want = 0o7 if p.is_dir() else 0o6
        assert _granted(p, other) & want == want, f"{p.relative_to(parent)}: {_granted(p, other):o}"
        assert p.stat().st_mode & 0o007 == 0, f"{p.relative_to(parent)}: no account outside the lease"


# --- the review of 18.12.2026 ---------------------------------------------------------------------------


def _camera_box_over_dead_holders(lease):
    """Two holders (stale_secs 180) stop beating; camera-box's copy reclaims the dir (it rewrites the top
    only, holders/ stays). -> the lease ids of the two holders."""
    _two_disjoint(lease, stale=180)
    ids = {run: lid for run, (lid, _) in _members(lease).items()}
    for p in (lease / "heartbeat", _member_beat(lease, "1"), _member_beat(lease, "2")):
        _age(p, 600)
    _ok(_acquire(lease, CB, "47904353395", lib=CAMERA_BOX_LIB))
    return ids


def test_a_holder_never_beats_or_extends_under_camera_box_s_reclaim(tmp_path):
    import rig_lease_refresh as rlh
    lease = tmp_path / "lock"
    ids = _camera_box_over_dead_holders(lease)
    _age(lease / "heartbeat", 100)
    beat_before = os.stat(lease / "heartbeat").st_mtime
    r = _bash(lease, 'rig_lease_refresh_if_mine "$@"', SP, "2", "900")
    assert r.returncode == 1 and "not-mine" in r.stdout, r.stdout + r.stderr
    assert os.stat(lease / "heartbeat").st_mtime == beat_before, "a lost holder must not keep camera-box fresh"
    assert time.time() - os.stat(_member_beat(lease, "2")).st_mtime > 500
    assert rlh.set_hold(str(lease), SP, "2", 1000, lease_id=ids["2"])[0] == rlh.RC_NOT_OURS
    token = tmp_path / "token"
    token.write_text(TOKEN + "\n")
    token.chmod(0o600)
    with _Server(lease, token) as s:
        assert s.call("POST", "/rig-lease/heartbeat", {"lease_id": ids["2"]})[0] == 404
        st, _ = s.call("POST", "/rig-lease/extend", {"lease_id": ids["2"], "max_hold_s": 1000, "reason": "more"})
        assert st == 404
        # its release still clears its own files, never camera-box's lockdir
        st, rel = s.call("POST", "/rig-lease/release", {"lease_id": ids["2"]})
        assert st == 200 and rel["released"] is True, rel
    assert lease.is_dir() and _top(lease)["run_id"] == "47904353395"
    assert "2" not in _members(lease)
    assert os.stat(lease / "heartbeat").st_mtime == beat_before


def _open_fds():
    return len(os.listdir("/proc/self/fd"))


def test_a_directory_or_fifo_in_place_of_a_holder_file_neither_leaks_nor_blocks(tmp_path):
    lease = tmp_path / "lock"
    _two_disjoint(lease)
    (lease / "holders" / ("a" * 32 + ".json")).mkdir()
    os.mkfifo(lease / "holders" / ("b" * 32 + ".json"))
    before = _open_fds()
    done = []
    t = threading.Thread(target=lambda: done.append(
        [rls.lease_view(str(lease), datetime.now(timezone.utc), 5400) for _ in range(5)]), daemon=True)
    t.start()
    t.join(timeout=20)
    assert done, "a FIFO named like a holder file blocked the view"
    assert _open_fds() == before, "a directory named like a holder file leaked an fd"
    assert len(done[0][-1]["holders"]) == 4
    # both read as unreadable holders with no beat: dead, so the next join drops them and goes on
    r = _acquire(lease, "zbynekdrlik/obs", "3", "stream-pp")
    assert r.stdout.splitlines() == ["RIG_LEASE_RECLAIMED", "rc=0"], r.stdout + r.stderr
    assert not (lease / "holders" / ("a" * 32 + ".json")).exists()
    assert not (lease / "holders" / ("b" * 32 + ".json")).exists()
    assert set(_members(lease)) == {"1", "2", "3"}


def test_the_top_threshold_counts_a_holder_without_its_own_as_the_joiners_default(tmp_path):
    lease = tmp_path / "lock"
    _ok(_acquire(lease, RS, "1", "strih-snv", stale=180))
    _ok(_acquire(lease, SP, "2", "resolume-snv"))  # no stale_secs of its own: judged by the default 5400
    assert _top(lease)["stale_secs"] == 5400, "camera-box's copy must never judge it by a shorter threshold"


def test_a_beat_gives_the_top_to_a_live_holder_once_the_kept_one_is_dead(tmp_path):
    lease = tmp_path / "lock"
    _two_disjoint(lease, stale=180)
    assert _top(lease)["run_id"] == "1"
    _age(_member_beat(lease, "1"), 600)
    r = _bash(lease, 'rig_lease_refresh_if_mine "$@"', SP, "2", "900")
    assert r.returncode == 0, r.stdout + r.stderr
    top = _top(lease)
    assert top["run_id"] == "2" and top["resources"] == ["resolume-snv"], top
    assert set(_members(lease)) == {"1", "2"}, "a beat drops nothing: the next join or release does"


# --- the second review of 18.12.2026 --------------------------------------------------------------------


def _top_names_a_written_holder(lease):
    top = json.loads((lease / "holder.json").read_text())
    return (lease / "holders" / (top["lease_id"] + ".json")).is_file()


def test_the_top_names_a_written_holder_at_every_step_of_a_release_and_a_join(tmp_path, monkeypatch):
    """A beat of another holder reads a top naming no written holder as camera-box's takeover (lost):
    a release or a join must never leave that window, even for a microsecond."""
    lease = tmp_path / "lock"
    _ok(_acquire(lease, RS, "1", "strih-snv", stale=180))
    _ok(_acquire(lease, SP, "2", "resolume-snv", stale=180))
    seen = []
    real = rlho._drop

    def spy(hfd, m):
        real(hfd, m)
        seen.append(_top_names_a_written_holder(lease))

    monkeypatch.setattr(rlho, "_drop", spy)
    assert rlho.release(str(lease), "1")[1] == 0  # restreamer, the top
    assert seen == [True], seen
    _ok(_acquire(lease, RS, "1", "strih-snv", stale=180))
    _age(_member_beat(lease, "2"), 600)  # songplayer, now the top, dies
    seen.clear()
    record = rlho.new_record("zbynekdrlik/obs", "3", "https://x/3", "job", "2099-01-01T00:00:00Z",
                             stale_secs="180", atoms=["stream-pp"])
    assert rlho.join(str(lease), record, 5400, status=lambda *_: "in_progress")[1] == 0
    assert seen == [True], seen


def test_a_joiner_s_file_exists_before_the_top_names_its_atoms(tmp_path, monkeypatch):
    lease = tmp_path / "lock"
    _ok(_acquire(lease, RS, "1", "strih-snv", stale=180))
    seen = []
    real = rlho.write_json_at

    def spy(dfd, name, data):
        if name == rlho.TOP:
            seen.append(all((lease / "holders" / (lid + ".json")).is_file()
                            for lid in [data["lease_id"], record["lease_id"]]))
        real(dfd, name, data)

    monkeypatch.setattr(rlho, "write_json_at", spy)
    record = rlho.new_record(SP, "2", "https://x/2", "job", "2099-01-01T00:00:00Z", atoms=["resolume-snv"])
    assert rlho.join(str(lease), record, 5400, status=lambda *_: "in_progress")[1] == 0
    assert seen == [True], "the view would read the joiner's atoms free between the top and its file"


def test_a_beat_never_rewrites_a_top_that_was_stale_before_it(tmp_path):
    """Every holder silent past the top threshold: camera-box's copy may be reclaiming right now, so the
    first beat after it only touches; the next beat (the top fresh again) hands the top on."""
    lease = tmp_path / "lock"
    _two_disjoint(lease, stale=180)
    for p in (lease / "heartbeat", _member_beat(lease, "1"), _member_beat(lease, "2")):
        _age(p, 600)
    assert _bash(lease, 'rig_lease_refresh_if_mine "$@"', SP, "2", "900").returncode == 0
    assert _top(lease)["run_id"] == "1"
    assert _bash(lease, 'rig_lease_refresh_if_mine "$@"', SP, "2", "900").returncode == 0
    assert _top(lease)["run_id"] == "2"


def test_a_refusal_by_an_old_protocol_top_on_other_atoms_still_names_it(tmp_path):
    lease = tmp_path / "lock"
    lease.mkdir()
    (lease / "holder.json").write_text(json.dumps({
        "repo": CB, "run_id": "47904353395", "run_url": "https://x", "job": "full-path",
        "acquired_at": "2026-12-18T12:00:00Z", "expected_release_at": "2099-01-01T00:00:00Z",
        "resources": ["strih-snv"]}))
    (lease / "heartbeat").touch()
    reply = rlw.acquire(str(lease), _body(SP, "2", "resolume-snv"), 5400)
    assert reply.status == 409, reply.payload
    assert reply.payload["holder"]["repo"] == CB and reply.payload["heartbeat_age_s"] is not None, reply.payload


def test_a_planted_non_empty_directory_never_wedges_a_join_or_a_release(tmp_path):
    lease = tmp_path / "lock"
    _two_disjoint(lease)
    planted = lease / "holders" / ("c" * 32 + ".json")
    planted.mkdir()
    (planted / "x").write_text("x")
    r = _acquire(lease, "zbynekdrlik/obs", "3", "stream-pp")
    assert r.stdout.splitlines()[-1] == "rc=0", r.stdout + r.stderr
    assert _bash(lease, 'rig_lease_release "$@"', "3").returncode == 0
    assert set(_members(lease)) == {"1", "2"}


# --- the third review of 18.12.2026 ---------------------------------------------------------------------


def test_a_join_never_takes_a_lockdir_camera_box_is_writing_right_now(tmp_path):
    """camera-box's acquire: mkdir, holder.json, THEN the heartbeat. A holder.json with no heartbeat
    yet is that acquire in progress, never a dead holder (the no-holder grace on holder.json's age)."""
    lease = tmp_path / "lock"
    lease.mkdir()
    (lease / "holder.json").write_text(json.dumps({
        "repo": CB, "run_id": "47904353395", "run_url": "https://x", "job": "full-path",
        "acquired_at": "2026-12-18T12:00:00Z", "expected_release_at": "2099-01-01T00:00:00Z"}))
    r = _acquire(lease, SP, "2", "resolume-snv")
    assert r.stdout.splitlines()[-1] == "rc=1" and f"RIG_LEASE_HELD_BY={CB}#47904353395 " in r.stdout, r.stdout
    r = _acquire(lease, RS, "1")  # a whole-rig acquire of this lib: the same rule
    assert r.stdout.splitlines()[-1] == "rc=1", r.stdout + r.stderr
    _age(lease / "holder.json", 60)  # past the grace with still no beat: a crashed acquire, reclaimable
    _ok(_acquire(lease, SP, "2", "resolume-snv"))


def test_a_join_beats_the_top_before_it_writes_it(tmp_path, monkeypatch):
    lease = tmp_path / "lock"
    _ok(_acquire(lease, RS, "1", "strih-snv", stale=180))
    _age(lease / "heartbeat", 170)
    seen = []
    real = rlho.write_json_at

    def spy(dfd, name, data):
        if name == rlho.TOP:
            seen.append(time.time() - os.stat(lease / "heartbeat").st_mtime < 60)
        real(dfd, name, data)

    monkeypatch.setattr(rlho, "write_json_at", spy)
    record = rlho.new_record(SP, "2", "https://x/2", "job", "2099-01-01T00:00:00Z", atoms=["resolume-snv"])
    assert rlho.join(str(lease), record, 5400, status=lambda *_: "in_progress")[1] == 0
    assert seen == [True], "camera-box's copy could read the new top with a stale beat"


def test_the_beat_extend_and_lookup_judge_the_top_under_the_holders_flock(tmp_path, monkeypatch):
    import rig_lease_refresh as rlh
    import rig_lease_sidecar as rsc
    lease = tmp_path / "lock"
    for repo, run, atoms in ((RS, "1", ["strih-snv"]), (SP, "2", ["resolume-snv"])):
        rec = rlho.new_record(repo, run, "https://x", "job", "2026-01-01T00:00:00Z", stale_secs="180", atoms=atoms)
        assert rlho.join(str(lease), rec, 5400, status=lambda *_: "in_progress")[1] == 0
    _age(_member_beat(lease, "1"), 600)  # a dead kept top: the beat hands it on
    inside, calls = [], []
    real_locked = rsc.locked

    @contextlib.contextmanager
    def spy(path):
        with real_locked(path):
            inside.append(path)
            try:
                yield
            finally:
                inside.pop()

    def checked(name, fn):
        def wrapper(*a, **k):
            calls.append((name, bool(inside)))
            return fn(*a, **k)
        return wrapper

    monkeypatch.setattr(rsc, "locked", spy)
    monkeypatch.setattr(rlho, "lost", checked("lost", rlho.lost))
    monkeypatch.setattr(rlho, "hand_on_dead_top", checked("hand_on", rlho.hand_on_dead_top))
    monkeypatch.setattr(rlh, "_replace_member", checked("replace", rlh._replace_member))
    assert rlh.refresh(str(lease), SP, "2", 900, 6900)[0] == rlh.RC_REFRESHED
    lease_id = _members(lease)["2"][0]
    assert rlh.set_hold(str(lease), SP, "2", 1000, lease_id=lease_id)[0] == rlh.RC_REFRESHED
    assert rlho.record_by_lease_id(str(lease), lease_id) is not None
    assert {n for n, _ in calls} == {"lost", "hand_on", "replace"}, calls
    assert all(ok for _, ok in calls), calls


def test_the_hand_on_never_renames_over_a_top_camera_box_rewrote_meanwhile(tmp_path, monkeypatch):
    lease = tmp_path / "lock"
    _two_disjoint(lease, stale=180)
    _age(_member_beat(lease, "1"), 600)
    cb_top = {"repo": CB, "run_id": "47904353395", "run_url": "https://x", "job": "full-path",
              "acquired_at": "2026-12-18T12:00:00Z", "expected_release_at": "2099-01-01T00:00:00Z"}
    real = rlho.top_record

    def racing(*a, **k):
        out = real(*a, **k)
        (lease / "holder.json").write_text(json.dumps(cb_top))  # camera-box's reclaim lands here
        return out

    monkeypatch.setattr(rlho, "top_record", racing)
    import rig_lease_refresh as rlh
    rlh.refresh(str(lease), SP, "2", 900, 6900)
    assert _top(lease) == cb_top


def test_a_failed_drop_after_the_join_never_turns_the_hold_into_an_error(tmp_path, monkeypatch):
    lease = tmp_path / "lock"
    _two_disjoint(lease, stale=180)
    _age(_member_beat(lease, "1"), 600)

    def refuse(hfd, m):
        raise PermissionError("EACCES")

    monkeypatch.setattr(rlho, "_drop", refuse)
    record = rlho.new_record("zbynekdrlik/obs", "3", "https://x/3", "job", "2099-01-01T00:00:00Z",
                             stale_secs="180", atoms=["strih-snv"])
    assert rlho.join(str(lease), record, 5400, status=lambda *_: "in_progress") == ("RIG_LEASE_RECLAIMED", 0)
    assert "3" in _members(lease)


def test_an_extend_under_a_stale_top_writes_only_the_holder_and_a_later_beat_carries_it(tmp_path):
    import rig_lease_refresh as rlh
    lease = tmp_path / "lock"
    _ok(_acquire(lease, SP, "2", "resolume-snv", stale=180))
    lease_id = _members(lease)["2"][0]
    for p in (lease / "heartbeat", _member_beat(lease, "2")):
        _age(p, 600)  # silent past the top threshold: camera-box's copy may be reclaiming
    top = (lease / "holder.json").read_text()
    assert rlh.set_hold(str(lease), SP, "2", 1000, lease_id=lease_id)[0] == rlh.RC_REFRESHED
    assert (lease / "holder.json").read_text() == top, "never a write over a top that may be changing hands"
    assert _members(lease)["2"][1]["declared_hold_s"] == 1000
    rlh.refresh(str(lease), SP, "2", 900, 6900)  # the top was stale before this beat: touch only
    assert (lease / "holder.json").read_text() == top
    rlh.refresh(str(lease), SP, "2", 900, 6900)  # fresh now: the top catches up with its holder
    assert _top(lease)["declared_hold_s"] == 1000


# --- the fourth review of 18.12.2026 --------------------------------------------------------------------


def test_this_lib_s_single_holder_write_beats_before_holder_json_appears(tmp_path):
    """camera-box's copy reads a holder.json with no heartbeat as dead (age 999999999) and reclaims: our
    whole-rig acquire (fresh, same-run, stale reclaim) must never show it one."""
    import shutil
    lease = tmp_path / "lock"
    probe = tmp_path / "probe"
    shim = tmp_path / "shim"
    shim.mkdir()
    real_py = shutil.which("python3")
    (shim / "python3").write_text(f"""#!/usr/bin/env bash
if [[ "${{2:-}}" == *"json.dump(data, f)"* ]] && [ ! -f "$RIG_LEASE_DIR/heartbeat" ]; then echo NOBEAT >> {probe}; fi
exec {real_py} "$@"
""")
    (shim / "python3").chmod(0o755)
    path = {"PATH": f"{shim}:{os.environ['PATH']}"}
    r = _bash(lease, 'rig_lease_acquire "$@"; echo "rc=$?"', CB, "9", "https://x/9", "job", "2099-01-01T00:00:00Z",
              env=path)
    assert r.stdout.splitlines()[-2:] == ["RIG_LEASE_ACQUIRED", "rc=0"], r.stdout + r.stderr
    (lease / "heartbeat").unlink()  # a dead holder whose beat is gone: the stale reclaim path
    _age(lease / "holder.json", 60)
    r = _bash(lease, 'rig_lease_acquire "$@"; echo "rc=$?"', RS, "1", "https://x/1", "job", "2099-01-01T00:00:00Z",
              env=path)
    assert r.stdout.splitlines()[-2:] == ["RIG_LEASE_RECLAIMED", "rc=0"], r.stdout + r.stderr
    assert not probe.exists(), "holder.json was written while the lockdir had no heartbeat"


def test_a_steady_beat_never_rewrites_the_top(tmp_path):
    import rig_lease_refresh as rlh
    lease = tmp_path / "lock"
    _two_disjoint(lease, stale=180)
    before = os.stat(lease / "holder.json")
    assert rlh.refresh(str(lease), RS, "1", 900, 6900)[0] == rlh.RC_REFRESHED
    after = os.stat(lease / "holder.json")
    assert (after.st_ino, after.st_mtime_ns) == (before.st_ino, before.st_mtime_ns)


def test_the_beat_of_a_run_beats_its_newest_holder(tmp_path, monkeypatch):
    """A same-run drop that failed leaves the run's earlier record beside its new one: the beat (by repo
    and run id) must keep the NEW one alive, never revive the dead attempt."""
    import rig_lease_refresh as rlh
    lease = tmp_path / "lock"
    first = rlho.new_record(SP, "2", "https://x/2", "job", "2099-01-01T00:00:00Z", stale_secs="180",
                            atoms=["resolume-snv"])
    assert rlho.join(str(lease), first, 5400, status=lambda *_: "in_progress")[1] == 0
    _age(lease / "holders" / (first["lease_id"] + ".heartbeat"), 600)

    def refuse(hfd, m):
        raise PermissionError("EACCES")

    monkeypatch.setattr(rlho, "_drop", refuse)
    again = rlho.new_record(SP, "2", "https://x/2", "job", "2099-01-01T00:00:00Z", stale_secs="180",
                            atoms=["resolume-snv"])
    assert rlho.join(str(lease), again, 5400, status=lambda *_: "in_progress")[1] == 0
    _age(lease / "holders" / (again["lease_id"] + ".heartbeat"), 100)
    assert rlh.refresh(str(lease), SP, "2", 900, 6900)[0] == rlh.RC_REFRESHED
    assert time.time() - os.stat(lease / "holders" / (again["lease_id"] + ".heartbeat")).st_mtime < 60
    assert time.time() - os.stat(lease / "holders" / (first["lease_id"] + ".heartbeat")).st_mtime > 500
