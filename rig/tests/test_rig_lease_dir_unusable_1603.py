"""issue 1603 -- an unusable lease parent refuses the acquire; it is never read as a stale lease.

The lockdir left sticky /var/tmp (which always exists) for /var/lib/rig-lease/lock, whose parent is
made by airuleset with the two lease accounts' ACL (airuleset#1485). Before this change a missing or
unwritable parent made `rig_lease_acquire` fail its `mkdir`, read the absent lockdir as a stale lease
(`rig_lease_is_stale`: no holder.json, the lockdir's mtime unreadable -> stale), "reclaim" it, fail
every write and still print RIG_LEASE_RECLAIMED with rc 0 -- the gate went on to the rig without any
lease. Now the acquire checks the parent first: missing, not a directory or not writable is one named
stderr line, `RIG_LEASE_DIR_UNUSABLE=<parent>`, rc 3, nothing written (never a mkdir of the parent,
which would make a dir without the shared ACL, and never a fallback to /var/tmp, which would split the
lease in two places). rig-busy-gate.sh stops at exit 46 (OUTCOME=RIG_LEASE_DIR_UNUSABLE), never a wait.

The real bash lib and gate run with RIG_LEASE_DIR in a temp dir; dev1's live lease is never touched.
"""
from __future__ import annotations

import os
import pathlib
import subprocess

ROOT = pathlib.Path(__file__).resolve().parents[2]
LIB = ROOT / "rig" / "lib" / "rig-lease.sh"


def _acquire(lease_dir):
    env = {k: v for k, v in os.environ.items() if not k.startswith(("RIG_LEASE_", "GITHUB_"))}
    env["RIG_LEASE_DIR"] = str(lease_dir)
    return subprocess.run(
        ["bash", "-c", 'set -uo pipefail; . "$0"; rig_lease_acquire "$@"; echo "rc=$?"', str(LIB),
         "zbynekdrlik/camera-box", "run-1603", "https://x", "full-path-e2e", "2099-01-01T00:00:00Z"],
        capture_output=True, text=True, env=env, timeout=60)


def test_a_missing_lease_parent_refuses_and_creates_nothing(tmp_path):
    parent = tmp_path / "var-lib-rig-lease"
    r = _acquire(parent / "lock")
    assert r.stdout.splitlines() == [f"RIG_LEASE_DIR_UNUSABLE={parent}", "rc=3"], r.stdout + r.stderr
    assert "refused" in r.stderr and str(parent) in r.stderr, r.stderr
    assert "RECLAIMED" not in r.stdout + r.stderr
    assert not parent.exists(), "the parent is airuleset's (with the shared ACL), never made here"


def test_an_unwritable_lease_parent_refuses_and_writes_nothing(tmp_path):
    parent = tmp_path / "var-lib-rig-lease"
    parent.mkdir()
    os.chmod(parent, 0o555)
    try:
        r = _acquire(parent / "lock")
    finally:
        os.chmod(parent, 0o755)
    assert r.stdout.splitlines() == [f"RIG_LEASE_DIR_UNUSABLE={parent}", "rc=3"], r.stdout + r.stderr
    assert "RECLAIMED" not in r.stdout + r.stderr
    assert list(parent.iterdir()) == []


def test_a_file_in_place_of_the_lease_parent_refuses(tmp_path):
    parent = tmp_path / "var-lib-rig-lease"
    parent.write_text("")
    r = _acquire(parent / "lock")
    assert r.stdout.splitlines() == [f"RIG_LEASE_DIR_UNUSABLE={parent}", "rc=3"], r.stdout + r.stderr


def test_a_usable_parent_still_acquires(tmp_path):
    r = _acquire(tmp_path / "lock")
    assert r.stdout.splitlines() == ["RIG_LEASE_ACQUIRED", "rc=0"], r.stdout + r.stderr
    assert (tmp_path / "lock" / "holder.json").is_file()

