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
import shutil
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


def _status_cmd(tmp_path, name, dead_repo):
    p = tmp_path / name
    p.write_text(f'#!/usr/bin/env bash\n[ "$1" = {dead_repo} ] && echo not_in_progress || echo in_progress\n')
    p.chmod(0o755)
    return {"RIG_LEASE_RUN_STATUS_CMD": str(p)}


def _camera_box_over_live_holders(tmp_path):
    """restreamer (the top) and songplayer hold; camera-box's copy reclaims because restreamer's run ended
    (its run checker), so songplayer is a live holder under camera-box's top."""
    lease = tmp_path / "lock"
    _acquire(lease, RS, "1", "strih-snv,stream-snv")
    _acquire(lease, SP, "2", "resolume-snv")
    r = _bash(lease, 'rig_lease_acquire "$@"; echo "rc=$?"', CB, "47904353395", "https://x/47904353395", "job",
              SOON, env=_status_cmd(tmp_path, "rs-ended.sh", RS), lib=CAMERA_BOX_LIB)
    assert r.stdout.splitlines() == ["RIG_LEASE_RECLAIMED", "rc=0"], r.stdout + r.stderr
    return lease


def test_under_a_dead_camera_box_top_the_live_holders_still_hold_as_a_join_judges(tmp_path):
    """A join over a top naming no holder that is dead judges the holders under it: a live one refuses an
    overlapping join. The read answers the same, never "free" because the top died."""
    lease = _camera_box_over_live_holders(tmp_path)
    cb_ended = _status_cmd(tmp_path, "cb-ended.sh", CB)
    assert _holder(lease, "resolume-snv", "run-x", env=cb_ended)[:2] == (0, [_summary(SP, "2")])
    assert _holder(lease, "strih-snv", "run-x", env=cb_ended)[:2] == (0, [_summary(RS, "1")])
    assert _holder(lease, "pp-cams", "run-x", env=cb_ended)[:2] == (1, [])
    # while camera-box's run lives, its top holds the whole lockdir; for its own run, the holders under it
    assert _holder(lease, "pp-cams", "run-x")[:2] == (0, [_summary(CB, "47904353395")])
    assert _holder(lease, "resolume-snv", "47904353395")[:2] == (0, [_summary(SP, "2")])


def _scenarios(tmp_path):
    """(name, lease dir, extra env) of lease states the read and a join must judge alike."""
    out = []

    def fresh(name):
        d = tmp_path / name
        d.mkdir()
        return d / "lock"

    out.append(("free", fresh("free"), {}))
    lease = fresh("whole")
    _acquire(lease, RS, "1")
    out.append(("whole-rig", lease, {}))
    lease = fresh("whole-dead")
    _acquire(lease, RS, "1")
    _age(lease / "heartbeat", 7200)
    out.append(("whole-rig dead", lease, {}))
    lease = fresh("scoped")
    _acquire(lease, RS, "1", "strih-snv,stream-snv")
    _acquire(lease, SP, "2", "resolume-pp", stale=180)
    out.append(("scoped", lease, {}))
    lease = fresh("scoped-stale")
    _acquire(lease, RS, "1", "strih-snv,stream-snv")
    _acquire(lease, SP, "2", "resolume-pp", stale=180)
    _age(_member_beat(lease, "2"), 600)
    out.append(("scoped, one stale", lease, {}))
    lease = fresh("copy")
    r = _bash(lease, 'rig_lease_resources_resolve() { printf "snv-cams\\n"; }; '
                     'RIG_LEASE_RESOURCES=snv-cams rig_lease_acquire "$@"', CB, "9", "https://x/9", "job", SOON,
              lib=CAMERA_BOX_LIB)
    assert r.returncode == 0, r.stderr
    out.append(("camera-box's copy", lease, {}))
    base = tmp_path / "over"
    base.mkdir()
    lease = _camera_box_over_live_holders(base)
    out.append(("camera-box over live holders", lease, {}))
    out.append(("camera-box over live holders, its run ended", lease, _status_cmd(base, "cb.sh", CB)))
    # the no-holder grace set long for both: the read and the join run seconds apart, never across it
    long_grace = {"RIG_LEASE_NOHOLDER_GRACE_SECS": "600"}
    lease = fresh("in-progress")
    lease.mkdir()
    out.append(("an acquire in progress", lease, long_grace))
    lease = fresh("in-progress-dead")
    lease.mkdir()
    _age(lease, 7200)
    out.append(("an acquire that died in progress", lease, {}))
    lease = fresh("no-beat-yet")
    _acquire(lease, CB, "9", lib=CAMERA_BOX_LIB)
    (lease / "heartbeat").unlink()  # camera-box's acquire between its holder.json and its first beat
    out.append(("a top with no heartbeat yet", lease, long_grace))
    lease = fresh("corrupt-member")
    _acquire(lease, RS, "1", "strih-snv")
    _acquire(lease, SP, "2", "resolume-pp")
    _member_beat(lease, "2").with_suffix(".json").write_text("{not json")
    out.append(("an unreadable holder record", lease, {}))
    lease = fresh("empty-holders")
    lease.mkdir()
    (lease / "holders").mkdir()
    out.append(("an empty holders/", lease, {}))
    return out


def test_the_read_answers_what_a_join_would(tmp_path):
    """One place of truth: for every state, `rig_lease_atom_holder NAME` names a holder exactly when a scoped
    join of NAME by another run is refused, and names the holder that join names (the join runs on a copy)."""
    n = 0
    for title, lease, env in _scenarios(tmp_path):
        for name in ("pp-cams", "resolume-pp", "snv", "strih-snv", "resolume-snv"):
            rc, out, err = _holder(lease, name, "probe-run", env=env)
            n += 1
            probe = tmp_path / "probe" / str(n) / "lock"
            probe.parent.mkdir(parents=True)
            if lease.exists():
                shutil.copytree(lease, probe, symlinks=True)
            env_join = dict(env, RIG_LEASE_RESOURCES=name)
            j = _bash(probe, 'rig_lease_acquire "$@"; echo "rc=$?"', "acme/probe", "probe-run", "u", "job", SOON,
                      env=env_join)
            jl = j.stdout.splitlines()
            refused = jl[-1] == "rc=1"
            assert jl[-1] in ("rc=0", "rc=1"), (title, name, j.stdout, j.stderr)
            assert rc in (0, 1) and (rc == 0 or out == []), (title, name, rc, out, err)
            assert (rc == 0) == refused, (title, name, rc, out, jl, err)
            if refused:
                assert ["RIG_LEASE_HELD_BY=" + out[0]] == jl[:-1], (title, name, out, jl)


def _release_copy(tmp_path):
    rel = tmp_path / "rel"
    for part in ("lib", "lease"):
        shutil.copytree(ROOT / "rig" / part, rel / part, ignore=shutil.ignore_patterns("__pycache__"))
    return rel


def _holder_of_lib(lib, lease, script, env=None):
    r = subprocess.run(["bash", "-c", 'set -uo pipefail; . "$0"; ' + script + '; echo "rc=$?"', str(lib)],
                       capture_output=True, text=True, env=_env(lease, env), timeout=60)
    lines = r.stdout.splitlines()
    return int(lines[-1].removeprefix("rc=")), lines[:-1], r.stderr


def test_a_crash_of_the_read_is_an_io_error_never_free(tmp_path):
    """A helper that dies (a broken module, any exception) exits like rc 1 = "none" in Python: the read
    must never turn that into "nobody holds it"."""
    rel = _release_copy(tmp_path)
    lease = tmp_path / "lock"
    _acquire(lease, RS, "1", "pp-video")
    rc, out, err = _holder_of_lib(rel / "lib" / "rig-lease.sh", lease,
                                  f"printf 'raise RuntimeError(\"broken\")\\n' > {rel}/lease/rig_lease_sidecar.py; "
                                  "rig_lease_atom_holder pp-cams run-x")
    assert (rc, out) == (4, ["RIG_LEASE_IO_ERROR=lease/rig_lease_holders.py holder exited 1"]), (rc, out, err)
    assert "RuntimeError: broken" in err, "the traceback stays on stderr"


def test_an_undecodable_run_status_reads_as_in_progress(tmp_path):
    lease = tmp_path / "lock"
    _acquire(lease, RS, "1", "pp-video")
    checker = tmp_path / "status.sh"
    checker.write_text("#!/usr/bin/env bash\nprintf '\\xff\\xfe\\n'\n")
    checker.chmod(0o755)
    assert _holder(lease, "pp-cams", "run-x", env={"RIG_LEASE_RUN_STATUS_CMD": str(checker)})[:2] == (
        0, [_summary(RS, "1")]), "an unreadable answer is no proof the run ended"


def test_a_lease_the_read_cannot_look_into_is_never_free(tmp_path):
    lease = tmp_path / "parent" / "lock"
    lease.parent.mkdir()
    _acquire(lease, RS, "1", "pp-video")
    lease.parent.chmod(0o600)  # no search: the holder inside cannot be read (tests run as non-root)
    try:
        assert _holder(lease, "pp-cams", "run-x")[:2] == (3, [f"RIG_LEASE_DIR_UNUSABLE={lease.parent}"])
    finally:
        lease.parent.chmod(0o755)
    missing = tmp_path / "missing" / "lock"
    assert _holder(missing, "pp-cams", "run-x")[:2] == (3, [f"RIG_LEASE_DIR_UNUSABLE={missing.parent}"])
    a_file = tmp_path / "file-parent" / "lock"
    a_file.parent.mkdir()
    a_file.write_text("")
    rc, out, _ = _holder(a_file, "pp-cams", "run-x")
    assert rc == 4 and len(out) == 1 and out[0].startswith("RIG_LEASE_IO_ERROR="), (rc, out)


def test_a_release_that_lost_its_helpers_says_io_error_never_a_bad_name(tmp_path):
    lease = tmp_path / "lock"
    _acquire(lease, RS, "1", "pp-video")
    for gone in ("rig_lease_resources.py", "rig_lease_holders.py"):
        rel = _release_copy(tmp_path / gone)
        rc, out, err = _holder_of_lib(rel / "lib" / "rig-lease.sh", lease,
                                      f"rm -- {rel}/lease/{gone}; rig_lease_atom_holder pp-cams run-x")
        assert rc == 4 and out == [f"RIG_LEASE_IO_ERROR=lease/{gone} is not beside this lib"], (gone, rc, out, err)
    rel = _release_copy(tmp_path / "join")
    lib = rel / "lib" / "rig-lease.sh"
    rc, out, _ = _holder_of_lib(lib, tmp_path / "other" / "lock", f"mkdir -p {tmp_path}/other; "
                                f"rm -- {rel}/lease/rig_lease_holders.py; "
                                f"RIG_LEASE_RESOURCES=pp rig_lease_acquire acme/a run-9 u job {SOON}")
    assert (rc, out) == (4, ["RIG_LEASE_IO_ERROR=lease/rig_lease_holders.py is not beside this lib"])
    rel = _release_copy(tmp_path / "release")  # the earlier copy lost its helper: a new shell cannot source it
    rc, out, _ = _holder_of_lib(rel / "lib" / "rig-lease.sh", lease,
                                f"rm -- {rel}/lease/rig_lease_holders.py; rig_lease_release 1")
    assert (rc, out) == (4, ["RIG_LEASE_IO_ERROR=lease/rig_lease_holders.py is not beside this lib"])


def test_an_exception_inside_the_helper_is_rc_4_with_its_line_and_its_traceback(tmp_path):
    """Any exception of the helper's CLI (here: a holder record that cannot be printed under a strict UTF-8
    stdout) is rc 4 with RIG_LEASE_IO_ERROR, for the read and for the join; never rc 1 ("none" / "held")."""
    lease = tmp_path / "lock"
    _acquire(lease, RS, "1", "pp-video")
    record = _member_beat(lease, "1").with_suffix(".json")
    record.write_text(record.read_text().replace('"repo": "zbynekdrlik/restreamer"', '"repo": "\\udc80"'))
    strict = {"PYTHONIOENCODING": "utf-8:strict"}
    rc, out, err = _holder(lease, "pp-cams", "run-x", env=strict)
    assert rc == 4 and len(out) == 1 and out[0].startswith("RIG_LEASE_IO_ERROR=UnicodeEncodeError"), (rc, out, err)
    assert "Traceback" in err, err
    r = _bash(lease, 'rig_lease_acquire "$@"; echo "rc=$?"', SP, "2", "https://x/2", "job", SOON,
              env=dict(strict, RIG_LEASE_RESOURCES="pp-cams"))
    lines = r.stdout.splitlines()
    assert lines[-1] == "rc=4" and lines[0].startswith("RIG_LEASE_IO_ERROR=UnicodeEncodeError"), r.stdout + r.stderr


def test_a_heartbeat_the_read_cannot_stat_is_never_a_dead_holder(tmp_path):
    lease = tmp_path / "lock"
    _acquire(lease, RS, "1", "pp-video")
    (lease / "holders").chmod(0o644)  # listable, not searchable: a holder's beat cannot be read
    try:
        rc, out, err = _holder(lease, "pp-cams", "run-x")
    finally:
        (lease / "holders").chmod(0o777)
    assert rc == 4 and len(out) == 1 and out[0].startswith("RIG_LEASE_IO_ERROR="), (rc, out, err)


def test_a_dangling_link_in_place_of_the_lockdir_is_never_free(tmp_path):
    lease = tmp_path / "lock"
    lease.symlink_to(tmp_path / "nowhere")
    rc, out, err = _holder(lease, "pp-cams", "run-x")
    assert rc == 4 and len(out) == 1 and out[0].startswith("RIG_LEASE_IO_ERROR="), (rc, out, err)
