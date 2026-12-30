"""dcontroller#259 step 2 -- the lease leaves /var/tmp for the shared parent /var/lib/rig-lease.

The lease server moves to the dcontroller account while camera-box's scripts keep taking the lease
locally as newlevel, so either account must be able to reclaim, release and queue in the other's
files. dev1's parent (airuleset#1485) is `root:root 0770` with a per-uid ACL: `user:newlevel:rwx`,
`user:dcontroller:rwx`, the same as default entries, `other::---`.

Under a default ACL the process umask is not applied: the group bits of a file's create mode become
the ACL mask, and the mask caps the other account's entry. So these tests build a temp parent with the
same ACL shape (a second uid named in it) and read back, for everything the writers create, what that
second account may do.

What only the live dev1 proves (no second uid without root here): the other account actually
removing a lockdir this account made, with its files inside. airuleset showed only the empty case on
dev1 (newlevel's empty `probe.lock` removed by dcontroller, airuleset#1485), which needs nothing but
write on the parent; removing holder.json and heartbeat inside the other account's lockdir also needs
the inherited mask, which is what is asserted here: the other uid's ACL entry, capped by the mask,
grants rwx on every dir and rw on every file. The step-2 cutover's read-back proves the rest live.

Every test points RIG_LEASE_DIR at its own temp dir (rig/tests/conftest.py also points the three
lease variables at a temp dir for every test); dev1's live lease is never touched.
"""
from __future__ import annotations

import configparser
import importlib
import importlib.util
import os
import pathlib
import struct
import subprocess
import sys
import time
from datetime import datetime, timezone

ROOT = pathlib.Path(__file__).resolve().parents[2]
LEASE_PY = ROOT / "rig" / "lease"
LIB = ROOT / "rig" / "lib" / "rig-lease.sh"
UNIT = ROOT / "rig" / "units" / "rig-lease-server.service"
if str(LEASE_PY) not in sys.path:
    sys.path.insert(0, str(LEASE_PY))

import rig_lease_booking as rlb  # noqa: E402
import rig_lease_queue as rlq  # noqa: E402
import rig_lease_write as rlw  # noqa: E402
import rig_serve_files as rsf  # noqa: E402

DEFAULT_LOCK = "/var/lib/rig-lease/lock"
DEFAULT_SERVE = "/run/rig-lease/serve"
NOW = datetime(2026, 12, 15, 9, 0, 0, tzinfo=timezone.utc)

# --- POSIX ACL xattr (linux/posix_acl_xattr.h), written and read without the acl tools -------------
_VERSION = 2
_USER_OBJ, _USER, _GROUP_OBJ, _GROUP, _MASK, _OTHER = 0x01, 0x02, 0x04, 0x08, 0x10, 0x20
_UNDEFINED_ID = 0xFFFFFFFF
_ACCESS, _DEFAULT = "system.posix_acl_access", "system.posix_acl_default"


def _acl_blob(other_uid: int) -> bytes:
    """dev1's /var/lib/rig-lease ACL, with OTHER_UID in the place of the second lease account."""
    entries = [(_USER_OBJ, 7, _UNDEFINED_ID), (_USER, 7, other_uid), (_GROUP_OBJ, 7, _UNDEFINED_ID),
               (_MASK, 7, _UNDEFINED_ID), (_OTHER, 0, _UNDEFINED_ID)]
    return struct.pack("<I", _VERSION) + b"".join(struct.pack("<HHI", *e) for e in entries)


def _acl(path) -> list:
    raw = os.getxattr(path, _ACCESS, follow_symlinks=False)
    assert struct.unpack_from("<I", raw)[0] == _VERSION
    return [struct.unpack_from("<HHI", raw, 4 + 8 * k) for k in range((len(raw) - 4) // 8)]


def _granted(path, uid: int) -> int:
    """What the named user UID may do on PATH: its ACL entry capped by the mask (0 when not named)."""
    entries = _acl(path)
    named = [perm for tag, perm, eid in entries if tag == _USER and eid == uid]
    mask = [perm for tag, perm, _ in entries if tag == _MASK]
    return (named[0] & mask[0]) if named and mask else 0


def _shared_parent(tmp_path):
    """A temp parent shaped like dev1's /var/lib/rig-lease: owner + a second uid rwx, other ---."""
    parent = tmp_path / "var-lib-rig-lease"
    parent.mkdir()
    os.chmod(parent, 0o770)
    other = os.geteuid() + 1
    os.setxattr(parent, _ACCESS, _acl_blob(other))
    os.setxattr(parent, _DEFAULT, _acl_blob(other))
    return parent, other


def _open_fds() -> int:
    return len(os.listdir("/proc/self/fd"))


def _env(lease_dir, **extra):
    env = {k: v for k, v in os.environ.items() if not k.startswith(("RIG_LEASE_", "GITHUB_"))}
    env["RIG_LEASE_DIR"] = str(lease_dir)
    env.update(extra)
    return env


def _bash(lease_dir, body, **extra):
    return subprocess.run(["bash", "-c", f'set -uo pipefail\n. "$SCRIPT"\n{body}'],
                          env=_env(lease_dir, SCRIPT=str(LIB), **extra), capture_output=True, text=True,
                          timeout=60)


def _stat(mode, uid, gid=0):
    """A stat_result of a given mode and owner (st_mode, st_ino, st_dev, st_nlink, st_uid, st_gid, ...)."""
    return os.stat_result((mode, 1, 1, 1, uid, gid, 0, 0, 0, 0))


def _trust():
    return importlib.import_module("rig_lease_trust")


# --- the defaults --------------------------------------------------------------------------------


def test_the_shell_client_defaults_to_the_shared_lockdir():
    env = {k: v for k, v in os.environ.items() if not k.startswith("RIG_LEASE_")}
    for extra in ({}, {"RIG_LEASE_DIR": ""}):
        r = subprocess.run(["bash", "-c", '. "$SCRIPT"; rig_lease_dir'], env={**env, "SCRIPT": str(LIB), **extra},
                           capture_output=True, text=True, timeout=30)
        assert r.returncode == 0, r.stderr
        assert r.stdout == DEFAULT_LOCK + "\n", (extra, r.stdout)
    r = subprocess.run(["bash", "-c", '. "$SCRIPT"; rig_lease_dir'],
                       env={**env, "SCRIPT": str(LIB), "RIG_LEASE_DIR": "/elsewhere/lock"},
                       capture_output=True, text=True, timeout=30)
    assert r.stdout == "/elsewhere/lock\n", "RIG_LEASE_DIR still overrides it"


def test_every_python_default_names_the_same_lockdir(monkeypatch):
    monkeypatch.delenv("RIG_LEASE_DIR", raising=False)
    srv = _load_server()
    assert rsf.DEFAULT_LEASE_DIR == DEFAULT_LOCK
    assert rsf.default_lease_dir() == DEFAULT_LOCK
    assert rlb._default_lease_dir() == DEFAULT_LOCK
    assert srv._default_lease_dir() == DEFAULT_LOCK
    assert srv.RigLeaseHandler.lease_dir == DEFAULT_LOCK
    monkeypatch.setenv("RIG_LEASE_DIR", "/elsewhere/lock")
    assert rsf.default_lease_dir() == rlb._default_lease_dir() == srv._default_lease_dir() == "/elsewhere/lock"


def test_the_side_files_sit_beside_the_lockdir_in_the_shared_parent():
    assert rlq.queue_path(DEFAULT_LOCK) == "/var/lib/rig-lease/lock-queue.json"
    assert rlb.bookings_path(DEFAULT_LOCK) == "/var/lib/rig-lease/lock-bookings.json"


def test_the_serve_dir_defaults_beside_the_lockdir_never_inside_it(monkeypatch):
    monkeypatch.delenv(rsf.SERVE_DIR_ENV, raising=False)
    assert rsf.default_serve_dir() == DEFAULT_SERVE
    assert rsf.serve_dir_inside_lease(DEFAULT_SERVE, DEFAULT_LOCK) is None
    monkeypatch.setenv(rsf.SERVE_DIR_ENV, "/elsewhere/serve")
    assert rsf.default_serve_dir() == "/elsewhere/serve"


def test_the_token_file_defaults_to_the_account_secrets(monkeypatch):
    monkeypatch.delenv("RIG_LEASE_TOKEN_FILE", raising=False)
    assert rlw.default_token_file() == os.path.join(os.path.expanduser("~"), ".secrets", "rig-lease-token")


def _load_server():
    spec = importlib.util.spec_from_file_location("rig_lease_server_259", LEASE_PY / "rig-lease-server.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


# --- the unit ------------------------------------------------------------------------------------


def test_the_unit_runs_the_server_on_the_shared_dirs_with_the_account_token():
    unit = configparser.ConfigParser(strict=False, interpolation=None, delimiters=("=",))
    unit.optionxform = str
    text = UNIT.read_text(encoding="utf-8")
    unit.read_string(text)
    env_lines = [ln.strip() for ln in text.splitlines() if ln.strip().startswith("Environment=")]
    assert "Environment=RIG_LEASE_DIR=/var/lib/rig-lease/lock" in env_lines
    assert "Environment=RIG_LEASE_SERVE_DIR=/run/rig-lease/serve" in env_lines
    assert "Environment=RIG_LEASE_TOKEN_FILE=%h/.secrets/rig-lease-token" in env_lines
    assert "dcontroller" in unit["Unit"]["Description"]
    assert "camera-box" not in unit["Unit"]["Description"]
    assert unit["Unit"]["Documentation"] == "https://github.com/zbynekdrlik/dcontroller"


def test_no_rig_unit_puts_its_service_in_a_user_namespace():
    """dcontroller#259 cutover, 15.12.2026: `ProtectHome=` (and the other settings a user manager can
    only honour inside a user namespace) made the live lease server see newlevel's files as uid 65534,
    so rig_lease_trust refused the marker CSV (404) and would have read the other account's queue and
    bookings as empty. A rig unit shares files with another account: it never asks for one."""
    userns = ("ProtectHome", "PrivateUsers", "ProtectSystem", "PrivateDevices", "ProtectKernelTunables",
              "ProtectControlGroups", "ProtectKernelModules", "ProtectKernelLogs", "ProtectClock",
              "ProtectHostname", "ProtectProc", "ProcSubset", "PrivateMounts", "ReadOnlyPaths",
              "ReadWritePaths", "InaccessiblePaths", "BindPaths", "BindReadOnlyPaths", "TemporaryFileSystem")
    units = sorted(UNIT.parent.glob("*.service"))
    assert units, "no unit found beside the lease server's"
    for unit in units:
        for line in unit.read_text(encoding="utf-8").splitlines():
            key = line.strip().split("=", 1)[0].strip()
            if line.strip().startswith("#") or "=" not in line:
                continue
            assert key not in userns or line.strip().split("=", 1)[1].strip() in ("no", "false", ""), (
                f"{unit.name}: {line.strip()} puts the service in a user namespace")


# --- what the writers create in the shared parent ------------------------------------------------


def test_everything_the_writers_create_in_the_shared_parent_is_usable_by_the_other_lease_account(tmp_path):
    parent, other = _shared_parent(tmp_path)
    lease = parent / "lock"

    # the shell client: acquire (mkdir + holder.json + heartbeat), then a stale reclaim by another run
    r = _bash(lease, 'rig_lease_acquire "zbynekdrlik/camera-box" "run-1" "https://x/1" "full-path" '
                     '"2026-12-15T10:00:00Z"')
    assert "RIG_LEASE_ACQUIRED" in r.stdout, r.stdout + r.stderr
    old = time.time() - 600
    os.utime(lease / "heartbeat", (old, old))
    r = _bash(lease, 'rig_lease_acquire "zbynekdrlik/restreamer" "run-2" "https://x/2" "e2e" '
                     '"2026-12-15T10:00:00Z" 60')
    assert "RIG_LEASE_RECLAIMED" in r.stdout, r.stdout + r.stderr
    # the keep-alive replaces holder.json through a temp file (rig_lease_refresh.py)
    r = _bash(lease, 'rig_lease_refresh_if_mine "zbynekdrlik/restreamer" "run-2" 86400')
    assert r.returncode == 0 and "refreshed" in r.stdout, r.stdout + r.stderr
    # the side files: the line and camera-box's bookings, each with its .lock
    rlq.beat(str(lease), "zbynekdrlik/camera-box", "run-3", "https://x/3", "full-path", now=NOW)
    rlb.grant(str(lease), repo="zbynekdrlik/restreamer", max_hold_s=6000, atoms=["stream-snv"], reason="PR 451",
              valid_for_s=3600, now=NOW)
    # the marker mirror's serve dir
    rsf.ensure_serve_dir(str(parent / "serve"), str(lease))

    made = sorted(p for p in parent.rglob("*"))
    names = {str(p.relative_to(parent)) for p in made}
    assert {"lock", "lock/holder.json", "lock/heartbeat", "lock-queue.json", "lock-queue.json.lock",
            "lock-bookings.json", "lock-bookings.json.lock", "serve"} <= names, names
    for p in made:
        want = 0o7 if p.is_dir() else 0o6
        assert _granted(p, other) & want == want, (
            f"{p.relative_to(parent)}: the other lease account gets {_granted(p, other):o}, needs {want:o} "
            f"(mode {p.stat().st_mode & 0o7777:o})")
        assert p.stat().st_mode & 0o007 == 0, f"{p.relative_to(parent)}: no account outside the lease"

    r = _bash(lease, 'rig_lease_release "run-2"')
    assert r.returncode == 0 and not lease.exists(), r.stdout + r.stderr
    assert not list(parent.glob("lock.releasing.*"))


def test_the_side_files_never_give_their_lock_or_content_to_the_world(tmp_path):
    """Outside an ACL dir the side files keep their old floor: nothing for other accounts."""
    lease = tmp_path / "rig-lease"
    rlq.beat(str(lease), "zbynekdrlik/camera-box", "run-3", "https://x/3", "full-path", now=NOW)
    for p in (rlq.queue_path(str(lease)), rlq.queue_path(str(lease)) + ".lock"):
        assert os.stat(p).st_mode & 0o007 == 0, p


def test_outside_an_acl_dir_the_side_files_follow_the_writers_umask(tmp_path):
    """0660 is the create mode, not a forced mode: outside a default ACL the umask still narrows it
    (a 0077 writer keeps its queue and bookings to itself); inside one the ACL mask decides."""
    lease = tmp_path / "rig-lease"
    old = os.umask(0o077)
    try:
        rlq.beat(str(lease), "zbynekdrlik/camera-box", "run-3", "https://x/3", "full-path", now=NOW)
        rlb.grant(str(lease), repo="zbynekdrlik/restreamer", max_hold_s=6000, atoms=["stream-snv"], reason="PR 451",
                  valid_for_s=3600, now=NOW)
    finally:
        os.umask(old)
    for p in (rlq.queue_path(str(lease)), rlq.queue_path(str(lease)) + ".lock",
              rlb.bookings_path(str(lease)), rlb.bookings_path(str(lease)) + ".lock"):
        assert os.stat(p).st_mode & 0o077 == 0, f"{p}: mode {os.stat(p).st_mode & 0o777:o}"


# --- trust: what another account wrote -----------------------------------------------------------


def test_a_dir_shared_by_acl_is_trusted_whoever_of_the_lease_made_it():
    rlt = _trust()
    me, other, stranger = 1008, 1000, 1234
    parent = _stat(0o40770, 0)  # root:root 0770 + a default ACL, as on dev1

    def problem(st, parent_st, *, acl, parent_default_acl=True):
        return rlt.dir_problem(st, parent_st, me, acl=acl, parent_default_acl=parent_default_acl)

    # dev1: the group bits are the ACL mask
    assert problem(_stat(0o40770, me), parent, acl=True) is None
    assert problem(_stat(0o42770, other), parent, acl=True) is None, "the creator may be the other account"
    assert problem(_stat(0o40770, 0), None, acl=True) is None, "the parent itself"
    # no ACL: only the owner writes unless the group bits say otherwise
    assert problem(_stat(0o40755, 0), None, acl=False) is None
    assert problem(_stat(0o40700, me), parent, acl=False) is None
    # refused
    assert problem(_stat(0o40777, me), parent, acl=True), "world-writable is refused, even this account's"
    assert problem(_stat(0o40777, other), parent, acl=True)
    assert problem(_stat(0o40770, me), parent, acl=False), "a plain group: any member may write"
    assert problem(_stat(0o42775, 0), None, acl=False), "/var/local root:staff 2775: any staff member"
    assert problem(_stat(0o40755, other), parent, acl=False), "another account's own dir, not shared by ACL"
    assert problem(_stat(0o40770, other), _stat(0o40755, 0), acl=True, parent_default_acl=False), \
        "/home/<someone>: root owns /home but shares nothing by ACL"
    assert problem(_stat(0o40770, other), _stat(0o41777, 0), acl=True), "inside sticky /var/tmp: anyone made it"
    assert problem(_stat(0o40770, other), _stat(0o40770, stranger), acl=True), \
        "a parent this account does not control"
    assert problem(_stat(0o100660, me), parent, acl=True), "not a directory"


def test_a_file_of_another_account_is_trusted_only_where_no_outsider_can_write():
    rlt = _trust()
    me, other = 1008, 1000
    assert rlt.file_problem(_stat(0o100600, me), "anything", me) is None, "this account's own file"
    assert rlt.file_problem(_stat(0o100660, other), None, me) is None, "the other account's, in a trusted dir"
    assert rlt.file_problem(_stat(0o100644, 0), "anything", me) is None, "root's"
    assert rlt.file_problem(_stat(0o100660, other), "is writable by every account", me)
    assert rlt.file_problem(_stat(0o100666, me), None, me), "a world-writable file is never trusted"
    assert rlt.file_problem(_stat(0o010660, me), None, me), "a FIFO is not a regular file"


def test_a_serve_dir_with_an_acl_mask_is_accepted_a_plain_group_or_world_writable_one_refused(tmp_path):
    lease = tmp_path / "rig-lease"
    d = tmp_path / "serve"
    d.mkdir()
    os.chmod(d, 0o770)
    assert "group" in rsf.serve_dir_problem(str(d), str(lease)), "no ACL: the group bits are a real group"
    os.setxattr(d, _ACCESS, _acl_blob(os.geteuid() + 1))
    assert rsf.serve_dir_problem(str(d), str(lease)) is None, "with an ACL the group bits are its mask"
    os.chmod(d, 0o2770)
    assert rsf.serve_dir_problem(str(d), str(lease)) is None
    os.chmod(d, 0o777)
    assert "every account" in rsf.serve_dir_problem(str(d), str(lease))
    os.chmod(d, 0o1777)
    assert rsf.serve_dir_problem(str(d), str(lease)), "sticky does not make a world-writable dir trusted"


def test_a_serve_dir_made_outside_the_shared_parent_stays_private(tmp_path):
    """Without a default ACL above it nobody else needs the serve dir: it is made 0700, whatever the
    writer's umask (0770 under umask 002 would be a plain group the check refuses)."""
    d = tmp_path / "a" / "serve"
    old = os.umask(0o002)
    try:
        rsf.ensure_serve_dir(str(d), str(tmp_path / "rig-lease"))
    finally:
        os.umask(old)
    assert d.stat().st_mode & 0o077 == 0, f"mode {d.stat().st_mode & 0o777:o}"
    assert rsf.serve_dir_problem(str(d), str(tmp_path / "rig-lease")) is None


def test_the_serve_dir_made_in_the_shared_parent_passes_the_writers_check(tmp_path):
    parent, other = _shared_parent(tmp_path)
    serve = parent / "serve"
    rsf.ensure_serve_dir(str(serve), str(parent / "lock"))
    assert rsf.serve_dir_problem(str(serve), str(parent / "lock")) is None
    assert _granted(serve, other) == 0o7


def test_a_world_writable_markers_file_is_never_served(tmp_path):
    serve = tmp_path / "serve"
    serve.mkdir(mode=0o700)
    f = serve / rsf.MARKERS_NAME
    f.write_bytes(b"index,frame_id,emit_ts_ns\n")
    assert rsf.read_mirror(str(f), time.time()) is not None
    os.chmod(f, 0o666)
    assert rsf.read_mirror(str(f), time.time()) is None


def test_a_directory_in_place_of_the_markers_file_never_leaks_an_fd(tmp_path):
    """The unattended server answers every such GET with a 404; a leaked fd per request would end
    with no fd left for /rig-lease.json and the write routes."""
    serve = tmp_path / "serve"
    serve.mkdir(mode=0o700)
    (serve / rsf.MARKERS_NAME).mkdir()
    before = _open_fds()
    for _ in range(30):
        try:
            rsf.read_mirror(str(serve / rsf.MARKERS_NAME), time.time())
        except OSError:
            pass  # the server's 404 path
    assert _open_fds() == before


def test_another_accounts_file_in_a_dir_not_shared_by_acl_is_never_trusted(tmp_path, monkeypatch):
    """The refusal through the real code paths: seen from another uid, this account's files in a
    plain temp dir (no ACL, a parent nobody shared) are another account's, and neither the served
    marker file nor a side file is trusted."""
    serve = tmp_path / "serve"
    serve.mkdir(mode=0o700)
    f = serve / rsf.MARKERS_NAME
    f.write_bytes(b"index,frame_id,emit_ts_ns\n")
    lease = tmp_path / "rig-lease"
    rlq.beat(str(lease), "zbynekdrlik/camera-box", "run-3", "https://x/3", "full-path", now=NOW)
    assert rsf.read_mirror(str(f), time.time()) is not None
    assert [q["run_id"] for q in rlq.queue(str(lease), NOW)] == ["run-3"]
    real = os.geteuid()
    monkeypatch.setattr(os, "geteuid", lambda: real + 1)
    assert rsf.read_mirror(str(f), time.time()) is None
    assert rlq.queue(str(lease), NOW) == []


def test_a_planted_symlink_never_serves_its_target(tmp_path):
    """In a serve dir another account can write, `rig-qpsk-markers.csv -> ~/.secrets/rig-lease-token`
    would hand this account's own file to the LAN: the served name is opened without following it."""
    serve = tmp_path / "serve"
    serve.mkdir(mode=0o770)
    secret = tmp_path / "rig-lease-token"
    secret.write_text("not-a-real-token\n")
    os.chmod(secret, 0o600)
    os.symlink(secret, serve / rsf.MARKERS_NAME)
    try:
        got = rsf.read_mirror(str(serve / rsf.MARKERS_NAME), time.time())
    except OSError:
        got = None  # the server answers 404 on an OSError
    assert got is None
