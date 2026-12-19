"""dcontroller#293 -- rig/lib/rig-lease.sh is a drop-in for camera-box's own copy of the lease client.

camera-box's `scripts/lib/rig-lease.sh` is the client every camera-box script and the peers' CI source
today; `rig/tests/camera_box_copy/rig-lease.sh` is it byte for byte (camera-box dev). On #293 camera-box
turns it into a shim that sources this lib from the shared release root
(`/opt/rig-live/current/lib/rig-lease.sh`), so every caller moves to the per-venue lease at once. That
holds only while this lib is a drop-in:

- every function camera-box's lib defines is defined here (the names are read from the copy itself, so
  the test stays true when the copy is refreshed);
- on the single-holder paths (no `RIG_LEASE_RESOURCES`, no `holders/`) both libs print the same stdout
  lines and return the same codes; the holders' joins (PR #290) keep the same line shapes;
- this lib finds its Python helpers (`lease/*.py`) beside itself, resolved once when it is sourced
  (`realpath` + `pwd -P`), never through the caller's path, its working directory or a `current` link
  that a later install moves.

The differences camera-box's callers do see (rc 4, a scoped holder that is not the top record) are on
#293 and in rig/README.md. Every lease dir is a temp dir (conftest), never dev1's live lease.
"""
from __future__ import annotations

import hashlib
import os
import pathlib
import re
import shutil
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
LIB = ROOT / "rig" / "lib" / "rig-lease.sh"
CAMERA_BOX_LIB = ROOT / "rig" / "tests" / "camera_box_copy" / "rig-lease.sh"
# camera-box dev 3b11549 (19.12.2026), scripts/lib/rig-lease.sh: rig/lease/PROVENANCE.md names it.
CAMERA_BOX_BLOB = "7ccd2e736e59d6007c857a7834f7f6012ae28b1a"
# The functions camera-box asked about on #293 (comment 7858475047): the parse below must find them.
ASKED = ("rig_lease_acquire", "rig_lease_release", "rig_lease_keepalive_spawn", "rig_lease_holder_summary",
         "rig_lease_held_by", "rig_lease_is_stale", "rig_lease_refresh_if_mine", "rig_lease_resources_resolve",
         "rig_lease_parent_problem")
SOON = "2099-01-01T00:00:00Z"


def _env(lease_dir) -> dict:
    env = {k: v for k, v in os.environ.items() if not k.startswith(("RIG_LEASE_", "GITHUB_"))}
    env["RIG_LEASE_DIR"] = str(lease_dir)
    return env


def _bash(lib, script: str, env: dict, cwd=None) -> subprocess.CompletedProcess:
    return subprocess.run(["bash", "-c", 'set -uo pipefail; . "$0"; ' + script, str(lib)], env=env, cwd=cwd,
                          capture_output=True, text=True, timeout=60)


def _blob(path: pathlib.Path) -> str:
    data = path.read_bytes()
    return hashlib.sha1(b"blob %d\0" % len(data) + data).hexdigest()


def _functions(lib, tmp_path) -> list:
    """The functions LIB defines, as bash itself reads them (any definition syntax)."""
    r = _bash(lib, "declare -F | awk '{print $3}'", _env(tmp_path / "lock"))
    assert r.returncode == 0, r.stderr
    return r.stdout.split()


# --- the names -------------------------------------------------------------------------------------


def test_the_camera_box_copy_is_camera_box_devs_lib_byte_for_byte():
    assert _blob(CAMERA_BOX_LIB) == CAMERA_BOX_BLOB, "refresh the copy and PROVENANCE together"


def test_every_function_camera_boxs_lib_defines_is_defined_here(tmp_path):
    names = _functions(CAMERA_BOX_LIB, tmp_path)
    assert set(ASKED) <= set(names), sorted(set(ASKED) - set(names))
    missing = sorted(set(names) - set(_functions(LIB, tmp_path)))
    assert not missing, f"camera-box's callers would hit 'command not found': {missing}"


# --- the same lines and codes on the single-holder paths -------------------------------------------

# One run of each script per lib, each on its own temp lease dir: the stdout (lines + the echoed codes) must
# be the same. camera-box's copy has no Python helpers beside it, so nothing here declares resources or
# beats: those paths are this lib's own (the holders tests, the refresh tests).
SCENARIOS = {
    "free, held, same run, release": f"""
        rig_lease_parent_problem; echo "parent=$?"
        rig_lease_acquire acme/a run-1 https://a/1 job-a {SOON}; echo "rc=$?"
        rig_lease_acquire acme/b run-2 https://b/2 job-b {SOON}; echo "rc=$?"
        rig_lease_holder_summary
        rig_lease_held_by acme/a run-1; echo "held_by_a=$?"
        rig_lease_held_by acme/b run-2; echo "held_by_b=$?"
        rig_lease_held_by "" run-1; echo "held_by_empty=$?"
        rig_lease_holder_covers snv-cams; echo "covers=$?"
        rig_lease_is_stale 5400; echo "stale=$?"
        rig_lease_read_holder_field job
        rig_lease_acquire acme/a run-1 https://a/1b job-a {SOON}; echo "rc=$?"
        rig_lease_release run-2; echo "rc=$?"
        rig_lease_release run-1; echo "rc=$?"
        rig_lease_release run-1; echo "rc=$?"
        rig_lease_held_by acme/a run-1; echo "held_by_a=$?"
        rig_lease_holder_summary
        rig_lease_heartbeat_age_seconds
        rig_lease_acquire acme/b run-2 https://b/2 job-b {SOON}; echo "rc=$?"
    """,
    "a dead holder is reclaimed": f"""
        rig_lease_acquire acme/a run-1 https://a/1 job-a {SOON}; echo "rc=$?"
        touch -d '3 hours ago' "$(rig_lease_heartbeat_path)"
        rig_lease_is_stale 5400; echo "stale=$?"
        rig_lease_acquire acme/b run-2 https://b/2 job-b {SOON} 5400; echo "rc=$?"
        rig_lease_holder_summary
    """,
    "the identity checks": """
        rig_lease_refresh_if_mine "" run-1; echo "rc=$?"
        rig_lease_keepalive_spawn "" ""; echo "rc=$?"
        rig_lease_is_fresh 5 10; echo "fresh=$?"
        rig_lease_is_fresh x 10; echo "fresh=$?"
    """,
}


def _same_on_both(tmp_path, script: str, lease_dir=None, prepare=None):
    out = {}
    for name, lib in (("camera-box", CAMERA_BOX_LIB), ("dcontroller", LIB)):
        base = tmp_path / name
        base.mkdir()
        d = lease_dir(base) if lease_dir else base / "lock"
        if prepare:
            prepare(base)
        r = _bash(lib, script, _env(d))
        out[name] = r.stdout.replace(str(base), "<base>")  # each lib runs in its own temp dir
        assert "command not found" not in r.stderr, (name, r.stderr)
    assert out["dcontroller"] == out["camera-box"], out
    return out["camera-box"]


def test_the_single_holder_paths_print_the_same_lines_and_codes_as_camera_boxs_lib(tmp_path):
    for i, (title, script) in enumerate(SCENARIOS.items()):
        (tmp_path / str(i)).mkdir()
        got = _same_on_both(tmp_path / str(i), script)
        assert "rc=" in got, (title, got)


def test_the_scenario_reads_what_camera_boxs_callers_parse(tmp_path):
    lines = _same_on_both(tmp_path, SCENARIOS["free, held, same run, release"]).splitlines()
    assert lines[:3] == ["parent=1", "RIG_LEASE_ACQUIRED", "rc=0"], lines
    assert lines[3] == f"RIG_LEASE_HELD_BY=acme/a#run-1 run_url=https://a/1 job=job-a expected_release_at={SOON}"
    assert lines[4] == "rc=1" and "RIG_LEASE_RECLAIMED" in lines, lines


def test_an_unusable_lease_parent_reads_the_same_on_both_libs(tmp_path):
    def unwritable(base):
        (base / "parent").mkdir()
        (base / "parent").chmod(0o555)

    script = f"""
        rig_lease_parent_problem >/dev/null; echo "parent=$?"
        rig_lease_acquire acme/a run-1 https://a/1 job-a {SOON}; echo "rc=$?"
    """
    try:
        for i, (lease_dir, prepare) in enumerate((
                (lambda b: b / "missing" / "lock", None),
                (lambda b: b / "parent" / "lock", unwritable),
                (lambda b: b / "a-file" / "lock", lambda b: (b / "a-file").write_text("")))):
            (tmp_path / str(i)).mkdir()
            got = _same_on_both(tmp_path / str(i), script, lease_dir, prepare).splitlines()
            assert got[0] == "parent=0" and got[1].startswith("RIG_LEASE_DIR_UNUSABLE=") and got[2] == "rc=3", got
    finally:
        for p in tmp_path.rglob("parent"):
            p.chmod(0o755)


def test_a_scoped_acquire_on_an_unusable_parent_refuses_like_a_whole_rig_one(tmp_path):
    """The parent check runs before the holders' join too: rc 3 and the same line, never the join's rc 4 (an
    I/O error on `<lockdir>-holders.lock`), and nothing created."""
    parent = tmp_path / "missing"
    r = _bash(LIB, f'RIG_LEASE_RESOURCES=pp rig_lease_acquire acme/a run-1 https://a/1 job-a {SOON}; echo "rc=$?"',
              _env(parent / "lock"))
    assert r.stdout.splitlines() == [f"RIG_LEASE_DIR_UNUSABLE={parent}", "rc=3"], r.stdout + r.stderr
    assert "I/O error" not in r.stderr and not parent.exists(), r.stderr


# --- the holders' joins keep the line shapes camera-box's callers parse -----------------------------

_HELD_BY = re.compile(r"^RIG_LEASE_HELD_BY=([^ ]*) run_url=(\S*) job=(.*) expected_release_at=(\S*)$")


def test_a_scoped_refusal_names_the_holder_in_the_line_camera_boxs_gate_parses(tmp_path):
    env = _env(tmp_path / "lock")
    r = _bash(LIB, f"""
        RIG_LEASE_RESOURCES=pp rig_lease_acquire acme/a run-1 https://a/1 job-a {SOON}; echo "rc=$?"
        RIG_LEASE_RESOURCES=snv rig_lease_acquire acme/b run-2 https://b/2 job-b {SOON}; echo "rc=$?"
        RIG_LEASE_RESOURCES=pp-cams rig_lease_acquire acme/c run-3 https://c/3 job-c {SOON}; echo "rc=$?"
        rig_lease_acquire acme/d run-4 https://d/4 job-d {SOON}; echo "rc=$?"
        rig_lease_holder_summary
    """, env)
    lines = r.stdout.splitlines()
    assert lines[:4] == ["RIG_LEASE_ACQUIRED", "rc=0", "RIG_LEASE_ACQUIRED", "rc=0"], r.stdout + r.stderr
    held = _HELD_BY.match(lines[4])
    assert held and held.group(1) == "acme/a#run-1" and held.group(4) == SOON, lines
    assert lines[5] == "rc=1" and _HELD_BY.match(lines[6]) and lines[7] == "rc=1", lines
    assert lines[4] == "RIG_LEASE_HELD_BY=" + lines[8], "the scoped refusal reads like the top's summary"


# --- the lib finds its helpers beside itself ------------------------------------------------------------


def test_sourced_through_a_symlink_by_a_relative_path_the_lib_runs_its_own_helpers(tmp_path):
    """camera-box's shim (or a peer's CI) sources the lib from another account's checkout, through a link
    and by any path; the caller may `cd` anywhere after sourcing it."""
    (tmp_path / "other" / "lib").mkdir(parents=True)
    (tmp_path / "other" / "lib" / "rig-lease.sh").symlink_to(LIB)
    env = _env(tmp_path / "lock")
    r = subprocess.run(["bash", "-c", f"""set -uo pipefail
        . other/lib/rig-lease.sh
        cd /
        rig_lease_resources_resolve pp; echo "rc=$?"
        RIG_LEASE_RESOURCES=pp rig_lease_acquire acme/a run-1 https://a/1 job-a {SOON}; echo "rc=$?"
        RIG_LEASE_LOOKAHEAD_SECS=60 rig_lease_refresh_if_mine acme/a run-1; echo "rc=$?"
        rig_lease_release run-1; echo "rc=$?"
    """], env=env, cwd=tmp_path, capture_output=True, text=True, timeout=60)
    assert r.stdout.splitlines() == [
        "pp-cams,strih-pp,stream-pp,resolume-pp", "rc=0", "RIG_LEASE_ACQUIRED", "rc=0",
        f"RIG_LEASE_REFRESH=refreshed expected_release_at={SOON}", "rc=0", "[rig-lease] released.", "rc=0",
    ], r.stdout + r.stderr
    assert "can't open file" not in r.stderr, r.stderr


def test_a_shell_that_sourced_a_release_keeps_its_helpers_when_current_moves(tmp_path):
    """The shared root's `current` moves with every install. A shell that sourced current/lib/rig-lease.sh
    keeps the helpers of the release it sourced, never the next one's (resolved once, at source time)."""
    live = tmp_path / "rig-live"
    for tag in ("v1", "v2"):
        for part in ("lib", "lease"):
            shutil.copytree(ROOT / "rig" / part, live / tag / part, ignore=shutil.ignore_patterns("__pycache__"))
    (live / "v2" / "lease" / "rig_lease_resources.py").write_text("print('v2 helper')\n")
    (live / "current").symlink_to("v1")
    env = _env(tmp_path / "lock")
    r = subprocess.run(["bash", "-c", f"""set -uo pipefail
        . {live}/current/lib/rig-lease.sh
        ln -sfn v2 {live}/current.new && mv -T {live}/current.new {live}/current
        rig_lease_resources_resolve pp; echo "rc=$?"
    """], env=env, capture_output=True, text=True, timeout=60)
    assert os.readlink(live / "current") == "v2"
    assert r.stdout.splitlines() == ["pp-cams,strih-pp,stream-pp,resolume-pp", "rc=0"], r.stdout + r.stderr


def test_a_lib_that_cannot_find_its_release_runs_no_helper_from_the_callers_directory(tmp_path):
    """Loaded without a path of its own (an `eval` of its text) or with `realpath` failing, the lib never
    guesses its release from the working directory, where anyone may plant a lease/*.py: the source
    returns 1 with one stderr line, and a helper call runs nothing and fails."""
    planted = tmp_path / "lease"
    planted.mkdir()
    marker = tmp_path / "planted-ran"
    for name in ("rig_lease_resources.py", "rig_lease_holders.py", "rig_lease_refresh.py"):
        (planted / name).write_text(f"open({str(marker)!r}, 'a').write('{name}\\n')\n")
    (tmp_path / "cwd").mkdir()
    env = _env(tmp_path / "lock")
    evald = subprocess.run(["bash", "-c", f"""eval "$(cat {LIB})"
        rig_lease_resources_resolve pp; echo "resolve=$?"
        RIG_LEASE_RESOURCES=pp rig_lease_acquire acme/a run-1 https://a/1 job-a {SOON}; echo "acquire=$?"
    """], env=env, cwd=tmp_path / "cwd", capture_output=True, text=True, timeout=60)
    no_realpath = subprocess.run(["bash", "-c", f"""realpath() {{ return 1; }}
        . {LIB}; echo "source=$?"
        rig_lease_refresh_if_mine acme/a run-1; echo "refresh=$?"
        rig_lease_resources_resolve pp; echo "resolve=$?"
    """], env=env, cwd=tmp_path / "cwd", capture_output=True, text=True, timeout=60)
    assert not marker.exists(), marker.read_text()
    assert "resolve=3" in evald.stdout and "acquire=2" in evald.stdout, evald.stdout + evald.stderr
    assert "not beside this lib" in evald.stderr, evald.stderr
    assert no_realpath.stdout.splitlines()[0] == "source=1", no_realpath.stdout + no_realpath.stderr
    assert "cannot find the release" in no_realpath.stderr, no_realpath.stderr


def test_the_helpers_never_write_bytecode_into_the_release(tmp_path):
    """A release is read-only for its owner, but root (or a writable copy) would get lease/__pycache__,
    and an install of the same tag then refuses the changed release: the helpers run with python3 -B."""
    rel = tmp_path / "rel"
    for part in ("lib", "lease"):
        shutil.copytree(ROOT / "rig" / part, rel / part, ignore=shutil.ignore_patterns("__pycache__"))
    env = {k: v for k, v in _env(tmp_path / "lock").items() if k != "PYTHONDONTWRITEBYTECODE"}
    r = _bash(rel / "lib" / "rig-lease.sh", f"""
        RIG_LEASE_RESOURCES=pp rig_lease_acquire acme/a run-1 https://a/1 job-a {SOON}; echo "rc=$?"
        rig_lease_refresh_if_mine acme/a run-1 >/dev/null; echo "rc=$?"
        rig_lease_release run-1; echo "rc=$?"
    """, env)
    assert r.stdout.splitlines() == ["RIG_LEASE_ACQUIRED", "rc=0", "rc=0", "[rig-lease] released.", "rc=0"], (
        r.stdout + r.stderr)
    assert not list(rel.rglob("__pycache__")), sys.version
