"""dcontroller#293 -- rc 4 (a filesystem error of the holders' code) always prints `RIG_LEASE_IO_ERROR=<what>`.

camera-box's callers read the acquire's stdout: rig-busy-gate.sh takes every rc other than 0/2/3 for a held rig
and parses the holder out of the line, and `if out="$(rig_lease_acquire ...)"` callers print the line as the
holder. An rc 4 with an empty stdout read as "held by nobody" (a wait to the end of the budget). So the acquire,
the release (as well as its stderr line) and `rig_lease_atom_holder` print one `RIG_LEASE_IO_ERROR=<what>` line
on stdout with rc 4: never a `RIG_LEASE_HELD_BY=` a caller could mistake it for. The error is made by a
directory where the holders' flock file `<lockdir>-holders.lock` belongs (temp dirs only, conftest).
"""
from __future__ import annotations

import os
import pathlib
import subprocess

ROOT = pathlib.Path(__file__).resolve().parents[2]
LIB = ROOT / "rig" / "lib" / "rig-lease.sh"
SOON = "2099-01-01T00:00:00Z"


def _bash(lease, script, *args, env=None):
    e = {k: v for k, v in os.environ.items() if not k.startswith(("RIG_LEASE_", "GITHUB_"))}
    e["RIG_LEASE_DIR"] = str(lease)
    e.update(env or {})
    return subprocess.run(["bash", "-c", 'set -uo pipefail; . "$0"; ' + script, str(LIB), *args],
                          capture_output=True, text=True, env=e, timeout=60)


def _acquire(lease, run_id, resources, env=None):
    return _bash(lease, 'rig_lease_acquire "$@"; echo "rc=$?"', "zbynekdrlik/camera-box", run_id,
                 f"https://x/{run_id}", "job", SOON, env=dict(env or {}, RIG_LEASE_RESOURCES=resources))


def _break_the_flock(lease):
    lock = lease.parent / (lease.name + "-holders.lock")
    if lock.exists():
        lock.unlink()
    lock.mkdir()


def _io_line(lines):
    assert len(lines) == 1 and lines[0].startswith("RIG_LEASE_IO_ERROR="), lines
    assert "\n" not in lines[0] and len(lines[0]) > len("RIG_LEASE_IO_ERROR="), lines
    return lines[0]


def test_an_acquire_that_hits_a_filesystem_error_says_so_on_stdout(tmp_path):
    lease = tmp_path / "lock"
    _break_the_flock(lease)
    r = _acquire(lease, "run-1", "pp")
    lines = r.stdout.splitlines()
    assert lines[-1] == "rc=4", r.stdout + r.stderr
    assert "lock-holders.lock" in _io_line(lines[:-1])
    assert "[rig-lease] lease I/O error" in r.stderr, r.stderr
    assert not lease.exists()


def test_a_release_that_hits_a_filesystem_error_says_so_on_stdout_and_stderr(tmp_path):
    lease = tmp_path / "lock"
    assert _acquire(lease, "run-1", "pp").stdout.splitlines() == ["RIG_LEASE_ACQUIRED", "rc=0"]
    _break_the_flock(lease)
    r = _bash(lease, 'rig_lease_release "$@"; echo "rc=$?"', "run-1")
    lines = r.stdout.splitlines()
    assert lines[-1] == "rc=4", r.stdout + r.stderr
    line = _io_line(lines[:-1])
    assert "[rig-lease] lease I/O error" in r.stderr and line.split("=", 1)[1] in r.stderr, r.stderr
    assert (lease / "holders").is_dir(), "the holder stays until a release can run"


def test_a_bad_lease_id_is_rc_4_with_its_line(tmp_path):
    lease = tmp_path / "lock"
    r = _acquire(lease, "run-1", "pp", env={"RIG_LEASE_HOLDER_LEASE_ID": "not-hex"})
    lines = r.stdout.splitlines()
    assert lines[-1] == "rc=4", r.stdout + r.stderr
    assert "RIG_LEASE_HOLDER_LEASE_ID" in _io_line(lines[:-1])
    assert not lease.exists()


def test_the_atom_holder_read_says_a_filesystem_error_too(tmp_path):
    lease = tmp_path / "lock"
    assert _acquire(lease, "run-1", "pp").stdout.splitlines()[-1] == "rc=0"
    _break_the_flock(lease)
    r = _bash(lease, 'rig_lease_atom_holder "$@"; echo "rc=$?"', "pp-cams", "run-x")
    lines = r.stdout.splitlines()
    assert lines[-1] == "rc=4", r.stdout + r.stderr
    _io_line(lines[:-1])


def test_no_rc_4_line_reads_as_a_holder_in_camera_boxs_gate_parse(tmp_path):
    """rig-busy-gate.sh's own parse of a refusal: `sed -n 's/^RIG_LEASE_HELD_BY=\\([^ ]*\\).*/\\1/p'`."""
    lease = tmp_path / "lock"
    _break_the_flock(lease)
    out = _acquire(lease, "run-1", "pp").stdout
    held = subprocess.run(["sed", "-n", r"s/^RIG_LEASE_HELD_BY=\([^ ]*\).*/\1/p"], input=out,
                          capture_output=True, text=True, check=True).stdout
    assert held == "" and "RIG_LEASE_IO_ERROR=" in out
