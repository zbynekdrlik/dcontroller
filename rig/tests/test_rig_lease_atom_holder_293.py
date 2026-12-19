"""dcontroller#293 -- `rig_lease_atom_holder <atom-or-group> [<own_run_id>]`: who ELSE holds a part of the rig.

camera-box's checks "may I touch this box?" read the TOP holder.json (`rig_lease_held_by`, `rig_held_reason`'s
`rig_lease_read_holder_field run_id`, `rig_lease_holder_covers` on the top's union). With several holders the top
is one live holder's record, so a scoped camera-box run that is not the top refused its own work
(`cambox_live_guard_take`, `bkshading-deploy-relay.sh`). This read answers the real question from the holders
themselves (`rig_lease_holders.py holder`, the same liveness as a join), never from the top's union:

- rc 0 + the holder's summary line: a LIVE holder other than `<own_run_id>` covers an atom of the name;
- rc 1, no line: none (a free rig, disjoint holders, only the caller's own run, dead holders);
- rc 2 + `RIG_LEASE_BAD_RESOURCES=`: the name does not resolve;
- a whole-rig holder (no resources; camera-box's own copy of the lib over the lockdir, whatever it declares,
  because it holds the whole lockdir) covers every atom.

Every lease dir is a temp dir (conftest), never dev1's live lease.
"""
from __future__ import annotations

import os
import pathlib
import subprocess
import time

ROOT = pathlib.Path(__file__).resolve().parents[2]
LIB = ROOT / "rig" / "lib" / "rig-lease.sh"
CAMERA_BOX_LIB = ROOT / "rig" / "tests" / "camera_box_copy" / "rig-lease.sh"
RS = "zbynekdrlik/restreamer"
SP = "zbynekdrlik/songplayer"
CB = "zbynekdrlik/camera-box"
SOON = "2099-01-01T00:00:00Z"


def _env(lease, extra=None):
    e = {k: v for k, v in os.environ.items() if not k.startswith(("RIG_LEASE_", "GITHUB_"))}
    e["RIG_LEASE_DIR"] = str(lease)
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
    r = _bash(lease, 'rig_lease_acquire "$@"; echo "rc=$?"', repo, run_id, f"https://x/{run_id}", "job", SOON,
              env=env, lib=lib)
    assert r.stdout.splitlines()[-1] == "rc=0", r.stdout + r.stderr
    return r


def _holder(lease, name, own=None, env=None):
    args = [name] if own is None else [name, own]
    r = _bash(lease, 'rig_lease_atom_holder "$@"; echo "rc=$?"', *args, env=env)
    lines = r.stdout.splitlines()
    return int(lines[-1].removeprefix("rc=")), lines[:-1], r.stderr


def _summary(repo, run_id):
    return f"{repo}#{run_id} run_url=https://x/{run_id} job=job expected_release_at={SOON}"


def _age(path, seconds):
    t = time.time() - seconds
    os.utime(path, (t, t))


def _member_beat(lease, run_id):
    for p in (lease / "holders").glob("*.json"):
        if f'"run_id": "{run_id}"' in p.read_text():
            return p.with_suffix(".heartbeat")
    raise AssertionError(f"no holder {run_id}")


def _tree(lease):
    """Every entry of the lockdir with its content and mtime: a read changes none of them."""
    return {p.relative_to(lease).as_posix(): (p.read_bytes() if p.is_file() else b"", p.stat().st_mtime_ns)
            for p in sorted(lease.rglob("*"))}


def test_a_free_rig_has_no_holder_and_the_read_creates_nothing(tmp_path):
    lease = tmp_path / "lock"
    assert _holder(lease, "pp-cams")[:2] == (1, [])
    assert list(tmp_path.iterdir()) == []


def test_the_callers_own_scoped_run_is_never_its_holder(tmp_path):
    lease = tmp_path / "lock"
    _acquire(lease, CB, "run-1", "pp")
    assert _holder(lease, "pp-cams", "run-1")[:2] == (1, [])
    assert _holder(lease, "pp-cams")[:2] == (0, [_summary(CB, "run-1")]), "without own_run_id it is a holder"


def test_another_holder_on_disjoint_atoms_is_not_a_holder_of_mine(tmp_path):
    lease = tmp_path / "lock"
    _acquire(lease, RS, "1", "snv")
    _acquire(lease, CB, "run-2", "pp-video")
    assert _holder(lease, "pp-cams", "run-2")[:2] == (1, [])
    assert _holder(lease, "pp", "run-2")[:2] == (1, []), "a group: none of its atoms is held by another"


def test_another_holder_on_an_overlapping_atom_is_named(tmp_path):
    lease = tmp_path / "lock"
    _acquire(lease, CB, "run-1", "pp-video")
    _acquire(lease, SP, "2", "resolume-pp")
    assert _holder(lease, "pp", "run-1")[:2] == (0, [_summary(SP, "2")]), "the group pp covers resolume-pp"
    assert _holder(lease, "resolume-pp", "run-1")[:2] == (0, [_summary(SP, "2")])
    assert _holder(lease, "pp", "2")[:2] == (0, [_summary(CB, "run-1")])
    assert _holder(lease, "pp-cams", "2")[:2] == (0, [_summary(CB, "run-1")])
    assert _holder(lease, "pp-cams", "run-1")[:2] == (1, [])


def test_the_top_record_is_never_the_answer(tmp_path):
    """The top holder.json carries the earliest holder and the UNION of the atoms: the read goes by the
    holders, so the later holder of resolume-snv is named for its atom and the top's owner is not."""
    lease = tmp_path / "lock"
    _acquire(lease, RS, "1", "strih-snv,stream-snv")
    _acquire(lease, SP, "2", "resolume-snv")
    assert '"resolume-snv"' in (lease / "holder.json").read_text() and '"1"' in (lease / "holder.json").read_text()
    assert _holder(lease, "resolume-snv", "run-x")[:2] == (0, [_summary(SP, "2")])
    assert _holder(lease, "resolume-snv", "2")[:2] == (1, [])


def test_a_whole_rig_holder_covers_every_atom(tmp_path):
    lease = tmp_path / "lock"
    _acquire(lease, RS, "1")
    assert not (lease / "holders").exists(), "a whole-rig acquire on a free rig keeps the single-holder format"
    for name in ("pp-cams", "resolume-snv", "snv"):
        assert _holder(lease, name, "run-x")[:2] == (0, [_summary(RS, "1")]), name
    assert _holder(lease, "pp-cams", "1")[:2] == (1, [])


def test_a_whole_rig_holder_that_joined_the_holders_covers_every_atom(tmp_path):
    lease = tmp_path / "lock"
    _acquire(lease, SP, "1", "resolume-snv", stale=180)
    _age(_member_beat(lease, "1"), 600)
    _age(lease / "heartbeat", 600)
    _acquire(lease, RS, "2")  # joins the holders' format with no resources, the dead one dropped
    assert (lease / "holders").is_dir()
    assert _holder(lease, "pp-cams", "run-x")[:2] == (0, [_summary(RS, "2")])
    assert _holder(lease, "pp-cams", "2")[:2] == (1, [])


def test_camera_boxs_own_copy_holding_covers_every_atom_whatever_it_declares(tmp_path):
    """camera-box's copy `mkdir`s the whole lockdir: nobody joins while it holds, so it holds every atom even
    when its holder.json declares one venue's (its resolve is stood in for: its helper is not copied here)."""
    lease = tmp_path / "lock"
    r = _bash(lease, 'rig_lease_resources_resolve() { printf "snv-cams\\n"; }; '
                     'RIG_LEASE_RESOURCES=snv-cams rig_lease_acquire "$@"; echo "rc=$?"',
              CB, "47904353395", "https://x/47904353395", "job", SOON, lib=CAMERA_BOX_LIB)
    assert r.stdout.splitlines() == ["RIG_LEASE_ACQUIRED", "rc=0"], r.stdout + r.stderr
    assert '"resources": ["snv-cams"]' in (lease / "holder.json").read_text()
    assert _holder(lease, "pp-cams", "run-x")[:2] == (0, [_summary(CB, "47904353395")])
    assert _holder(lease, "pp-cams", "47904353395")[:2] == (1, [])


def test_camera_boxs_copy_over_a_dead_multi_holder_dir_is_the_holder_never_the_dead_ones(tmp_path):
    lease = tmp_path / "lock"
    _acquire(lease, RS, "1", "strih-snv,stream-snv", stale=180)
    _acquire(lease, SP, "2", "resolume-snv", stale=180)
    for p in (lease / "heartbeat", _member_beat(lease, "1"), _member_beat(lease, "2")):
        _age(p, 600)
    _acquire(lease, CB, "47904353395", lib=CAMERA_BOX_LIB)  # reclaims: it rewrites only the top
    assert (lease / "holders").is_dir()
    assert _holder(lease, "resolume-pp", "run-x")[:2] == (0, [_summary(CB, "47904353395")])
    assert _holder(lease, "resolume-snv", "47904353395")[:2] == (1, []), "the dead holders lost the lease"


def test_a_stale_holder_is_no_holder(tmp_path):
    lease = tmp_path / "lock"
    _acquire(lease, RS, "1", "pp-video", stale=180)
    _age(_member_beat(lease, "1"), 600)
    assert _holder(lease, "pp-cams", "run-x")[:2] == (1, [])
    single = tmp_path / "single" / "lock"
    single.parent.mkdir()
    _acquire(single, RS, "1")
    _age(single / "heartbeat", 7200)
    assert _holder(single, "pp-cams", "run-x")[:2] == (1, [])


def test_a_holder_whose_run_ended_is_no_holder(tmp_path):
    lease = tmp_path / "lock"
    _acquire(lease, RS, "1", "pp-video")
    checker = tmp_path / "status.sh"
    checker.write_text('#!/usr/bin/env bash\necho not_in_progress\n')
    checker.chmod(0o755)
    assert _holder(lease, "pp-cams", "run-x", env={"RIG_LEASE_RUN_STATUS_CMD": str(checker)})[:2] == (1, [])
    assert _holder(lease, "pp-cams", "run-x")[:2] == (0, [_summary(RS, "1")])


def test_an_acquire_in_progress_holds_the_whole_rig_until_the_no_holder_grace(tmp_path):
    lease = tmp_path / "lock"
    lease.mkdir()  # an acquirer's mkdir, holder.json not written yet
    assert _holder(lease, "pp-cams", "run-x")[:2] == (0, ["unknown (no holder.json present)"])
    _age(lease, 60)
    assert _holder(lease, "pp-cams", "run-x")[:2] == (1, [])


def test_an_unknown_or_empty_name_is_rc_2(tmp_path):
    lease = tmp_path / "lock"
    _acquire(lease, RS, "1", "pp")
    rc, out, err = _holder(lease, "pp-camz", "run-x")
    assert (rc, out) == (2, ["RIG_LEASE_BAD_RESOURCES=pp-camz"]) and "does not resolve" in err, err
    assert _holder(lease, "", "run-x")[:2] == (2, ["RIG_LEASE_BAD_RESOURCES=unresolvable"])


def test_the_read_changes_nothing_in_the_lease(tmp_path):
    lease = tmp_path / "lock"
    _acquire(lease, RS, "1", "strih-snv", stale=180)
    _acquire(lease, SP, "2", "resolume-snv", stale=180)
    _age(_member_beat(lease, "1"), 600)  # a dead holder is read past, never dropped or beaten
    before = _tree(lease)
    for name, own in (("snv", "run-x"), ("strih-snv", "2"), ("resolume-snv", "1")):
        _holder(lease, name, own)
    assert _tree(lease) == before
