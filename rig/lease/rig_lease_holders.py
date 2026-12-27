#!/usr/bin/env python3
"""dcontroller#259 -- several holders in the one rig lockdir: the declared resources are HELD, not only shown.

WHY: rig/lib/rig-lease.sh took the lease with ONE atomic `mkdir` of the one lockdir. issue 1450 wrote the
holder's declared atoms into holder.json only for the view, so any holder excluded every other one: on
18.12.2026 songplayer's deploy to resolume-snv waited at queue position 1 behind restreamer's strih-snv +
stream-snv E2E, and a PP-only acquire (stream-pp) was refused the same way. Design: #259 comment
7841285965 (the implementation details: the lane's Anchors-confirmed comment 7841489113).

THE CONSTRAINT: two writers share the lockdir on dev1. This lib (the dev1 rig-lease-server, every HTTP
acquire) and camera-box's own copy of the old lib, which `mkdir`s `lock/` directly and must stay safe
unchanged. So `lock/` keeps meaning "someone holds part of the rig": camera-box's copy waits while any
holder exists, a whole-rig wait as before.

The format inside the lockdir:
  holder.json                   the TOP record, the one camera-box's copy reads: a live holder's record (it
                                stays while that holder lives, then the earliest live one takes its place),
                                `resources` = the union of every live holder's atoms (absent when
                                one of them holds the whole rig), `stale_secs` = the largest threshold this
                                side judges a live holder by (its own, else the caller's default)
  heartbeat                     bumped by EVERY holder's beat, so camera-box's copy sees a fresh holder and
                                never reclaims while any holder beats
  holders/<lease_id>.json       one holder's own record (the keys rig_lease_write_holder writes, `lease_id`
                                always: generated when the caller has none; `acquired_ns` orders two
                                holders that joined within one second)
  holders/<lease_id>.heartbeat  that holder's own beat (mtime)

A dir without `holders/` is the single-holder format of before: camera-box's copy, or a whole-rig holder of
this lib on a free rig. Every scoped holder of this lib uses the new format.

The join (one process under an exclusive flock on `<lockdir>-holders.lock`, rig_lease_sidecar.locked):
  1. No lockdir: `mkdir` it, write the holder's file and the top record.
  2. A lockdir without `holders/`: the old rules decide (the same-run reclaim of issue 1548, the stale
     reclaim of #830 on the top holder.json + top heartbeat); a live holder refuses the join.
  3. `holders/` present: a top record naming no holder (camera-box's copy stale-reclaimed a dead
     multi-holder dir: it rewrites only the top) is that old-protocol whole-rig holder, refused while live.
     Stale holders are dropped (own beat older than its `stale_secs`, or its run not in progress), so is
     this run's own earlier attempt; then the join is refused if a live holder's atoms overlap its own (a
     whole-rig holder overlaps everything), else added. A refused join writes nothing.
The release removes the holder's own files and rewrites the top from the rest; the last holder renames the
lockdir aside and deletes it (the #857 teardown). A top that names no holder is never removed, and under it
a holder has lost the lease: its beat and its extend are refused (scripts/rig_lease_refresh.py), only its
release still clears its own files. The beat itself is scripts/rig_lease_refresh.py's (its own heartbeat +
the top one, under the same flock), with the rules for the top it uses from here (lost, carry_to_top,
hand_on_dead_top, top_fresh). Every write orders the files so the top only ever names a written holder:
a join writes the holder's file before the top, a release writes the new top before it drops files.

Every file is written with an open create mode (0o666 / dir 0o777) through an O_EXCL temp + rename: in
dev1's shared /var/lib/rig-lease the create mode's group bits become the ACL mask (#259 step 2).

CLI (rig/lib/rig-lease.sh):
  rig_lease_holders.py join <lockdir> <repo> <run_id> <run_url> <job> <expected_release_at> <stale_secs> <atoms csv>
      the optional record fields come from the env rig_lease_write_holder reads (RIG_LEASE_HOLDER_LEASE_ID,
      _STALE_SECS, _MAX_HOLD_SECS, _DECLARED_HOLD_SECS, _REASON). Prints one line: RIG_LEASE_ACQUIRED /
      RIG_LEASE_RECLAIMED (rc 0) or RIG_LEASE_HELD_BY=<summary> (rc 1); rc 4 on a filesystem error.
  rig_lease_holders.py release <lockdir> <run_id> [<lease_id>]
      rc 0 done; rc 4 a filesystem error; rc 5 the lockdir has no `holders/` (the caller runs the
      single-holder release).
  rig_lease_holders.py holder <lockdir> <atoms csv> [<own_run_id>]
      read-only (dcontroller#293, rig_lease_atom_holder): the summary line of the earliest LIVE holder other
      than OWN_RUN_ID whose atoms overlap the given ones (rc 0), nothing (rc 3, never 1: an uncaught crash
      of Python exits 1). See holder_of.
  Every rc 4 also prints `RIG_LEASE_IO_ERROR=<what>` on stdout (dcontroller#293): a caller that reads only
  stdout never takes it for a held rig.
"""
from __future__ import annotations

import contextlib
import json
import os
import re
import secrets
import shutil
import stat
import subprocess
import sys
import time
import traceback
from dataclasses import dataclass, field
from datetime import datetime, timezone
from typing import Callable, Optional

import rig_lease_resources as rlr
import rig_lease_sidecar as rsc

HOLDERS = "holders"
TOP = "holder.json"
TOP_BEAT = "heartbeat"
LOCK_SUFFIX = "-holders"   # rsc.locked appends ".lock": <lockdir>-holders.lock
FILE_MODE = 0o666
DIR_MODE = 0o777
DEFAULT_STALE_SECS = 5400
# The bash lib's RIG_LEASE_NOHOLDER_GRACE_SECS default and rig_lease_heartbeat_age_seconds's sentinel
# (scripts/rig_lease_state.py serves these same values).
NO_HOLDER_GRACE_SECS = 10
HEARTBEAT_MISSING_SENTINEL = 999999999
TS_FORMAT = "%Y-%m-%dT%H:%M:%SZ"

RC_OK = 0
RC_HELD = 1
RC_NONE = 3        # holder: no other live holder covers the atoms (never 1: a Python crash exits 1)
RC_IO = 4
RC_NOT_MULTI = 5

_LEASE_ID = re.compile(r"[0-9a-f]{32}", re.ASCII)
_NOFOLLOW = getattr(os, "O_NOFOLLOW", 0)


class _Vanished(Exception):
    """The lockdir disappeared between the failed `mkdir` and its read (a release won meanwhile)."""


@dataclass
class Member:
    """One holder of the new format: its lease id (the file name), its record (None when unreadable)
    and the age of its own beat in whole seconds."""
    lease_id: str
    data: Optional[dict]
    age: int


# --- small pure helpers ----------------------------------------------------------------------------


def valid_lease_id(value) -> bool:
    return isinstance(value, str) and bool(_LEASE_ID.fullmatch(value))


def positive_int(value) -> Optional[int]:
    return value if isinstance(value, int) and not isinstance(value, bool) and value > 0 else None


def own_stale_secs(data, default: int) -> int:
    """A holder's own `stale_secs` (a positive JSON integer), else the caller's threshold: the rule of
    rig_lease_is_stale and rig_lease_state.holder_stale_secs."""
    return (positive_int(data.get("stale_secs")) if isinstance(data, dict) else None) or default


def is_fresh(age: int, stale_secs: int) -> bool:
    """rig_lease_is_fresh: non-negative and strictly under the threshold."""
    return 0 <= age < stale_secs


def atoms_of(data) -> Optional[list]:
    """The atoms a record declares, or None: no (or no usable) `resources` = the whole rig."""
    r = data.get("resources") if isinstance(data, dict) else None
    if isinstance(r, list) and r and all(isinstance(a, str) and a for a in r):
        return list(r)
    return None


def overlap(a: Optional[list], b: Optional[list]) -> bool:
    """Two declarations collide when either holds the whole rig (None) or they share an atom."""
    return a is None or b is None or bool(set(a) & set(b))


def owner(data) -> tuple:
    if not isinstance(data, dict):
        return "", ""
    return str(data.get("repo", "") or ""), str(data.get("run_id", "") or "")


def summary(data, exists: bool = True) -> str:
    """The rig_lease_holder_summary line of one record (EXISTS False: the file is absent)."""
    if not exists:
        return "unknown (no holder.json present)"
    repo, run_id = owner(data)
    if not (repo or run_id):
        return "unknown (corrupt holder.json)"
    return (f"{repo}#{run_id} run_url={data.get('run_url', '') or ''} job={data.get('job', '') or ''} "
            f"expected_release_at={data.get('expected_release_at', '') or ''}")


def run_status(repo: str, run_id: str) -> str:
    """rig_lease_holder_run_status: RIG_LEASE_RUN_STATUS_CMD's answer, else "in_progress" (an unknown or
    failing checker never makes a holder dead)."""
    cmd = os.environ.get("RIG_LEASE_RUN_STATUS_CMD", "")
    if not cmd:
        return "in_progress"
    try:
        r = subprocess.run([cmd, repo, run_id], capture_output=True, text=True, errors="replace", timeout=30)
    except (OSError, subprocess.TimeoutExpired):
        return "in_progress"
    return r.stdout.rstrip("\n") if r.returncode == 0 else "in_progress"


def grace_secs() -> int:
    raw = os.environ.get("RIG_LEASE_NOHOLDER_GRACE_SECS", "")
    return int(raw) if raw.isascii() and raw.isdigit() else NO_HOLDER_GRACE_SECS


def default_stale_secs() -> int:
    """RIG_LEASE_STALE_SECS (a positive integer) or 5400: the threshold of a holder without its own when
    the caller passes none (a release, a beat)."""
    raw = os.environ.get("RIG_LEASE_STALE_SECS", "")
    return int(raw) if raw.isascii() and raw.isdigit() and int(raw) > 0 else DEFAULT_STALE_SECS


# --- files through a directory fd ------------------------------------------------------------------


def _age_at(dfd: int, name: str, now: float, strict: bool = True) -> int:
    """The age of NAME's mtime; a missing file is the sentinel (never fresh). Any other error raises
    (dcontroller#293: a beat that cannot be read is never a dead holder) unless STRICT is False (top_fresh,
    where an unreadable top beat only means "not known fresh")."""
    try:
        return int(now - os.stat(name, dir_fd=dfd, follow_symlinks=False).st_mtime)
    except FileNotFoundError:
        return HEARTBEAT_MISSING_SENTINEL
    except OSError:
        if strict:
            raise
        return HEARTBEAT_MISSING_SENTINEL


def read_json_at(dfd: int, name: str):
    """-> (exists, the parsed object or None). A file that vanishes after the open is absent; anything
    but a regular file (a directory, a FIFO: opened O_NONBLOCK, so it never blocks) is unreadable and its
    fd is closed before any fdopen."""
    try:
        fd = os.open(name, os.O_RDONLY | _NOFOLLOW | os.O_CLOEXEC | os.O_NONBLOCK, dir_fd=dfd)
    except FileNotFoundError:
        return False, None
    except OSError:
        return True, None
    try:
        regular = stat.S_ISREG(os.fstat(fd).st_mode)
    except OSError:
        regular = False
    if not regular:
        os.close(fd)
        return True, None
    with os.fdopen(fd, encoding="utf-8") as f:
        try:
            data = json.load(f)
        except (OSError, ValueError):
            return True, None
    return True, data if isinstance(data, dict) else None


def write_json_at(dfd: int, name: str, data: dict) -> None:
    """Replace `name` atomically: an O_EXCL temp (open create mode) in the same dir + rename."""
    tmp = ".%s.%s" % (name, secrets.token_hex(8))
    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_EXCL | _NOFOLLOW | os.O_CLOEXEC, FILE_MODE, dir_fd=dfd)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            json.dump(data, f)
        os.replace(tmp, name, src_dir_fd=dfd, dst_dir_fd=dfd)
    except BaseException:
        with contextlib.suppress(FileNotFoundError):
            os.unlink(tmp, dir_fd=dfd)
        raise


def touch_at(dfd: int, name: str) -> None:
    fd = os.open(name, os.O_WRONLY | os.O_CREAT | _NOFOLLOW | os.O_CLOEXEC, FILE_MODE, dir_fd=dfd)
    try:
        os.utime(fd)
    finally:
        os.close(fd)


def _unlink_at(dfd: int, name: str) -> None:
    """Remove NAME; an absent one is fine, a (planted) directory is removed when empty. One that cannot
    be removed is left and named on stderr: a planted entry never wedges a join or a release."""
    try:
        os.unlink(name, dir_fd=dfd)
    except FileNotFoundError:
        pass
    except IsADirectoryError:
        try:
            os.rmdir(name, dir_fd=dfd)
        except OSError as exc:
            print(f"[rig-lease] {HOLDERS}/{name} is a directory that cannot be removed ({exc}) -- left as is",
                  file=sys.stderr)


def open_holders(dfd: int) -> Optional[int]:
    """The fd of `holders/` inside the lockdir, or None when the dir is the single-holder format."""
    try:
        return os.open(HOLDERS, os.O_RDONLY | os.O_DIRECTORY | _NOFOLLOW | os.O_CLOEXEC, dir_fd=dfd)
    except (FileNotFoundError, NotADirectoryError):
        return None


def read_members(hfd: int, now: float) -> list:
    """Every holder of the new format, earliest first (acquired_at, then lease id)."""
    out = []
    for name in os.listdir(hfd):
        stem, dot, ext = name.partition(".")
        if ext != "json" or not dot or not valid_lease_id(stem):
            continue
        exists, data = read_json_at(hfd, name)
        if not exists:
            continue  # released between the listing and the read
        out.append(Member(stem, data, _age_at(hfd, stem + ".heartbeat", now)))
    return _earliest(out)


def members_of(lease_dir: str, now: Optional[float] = None) -> Optional[list]:
    """The holders of LEASE_DIR's new format, or None when it has no `holders/` (or no lockdir)."""
    try:
        dfd = os.open(lease_dir, os.O_RDONLY | os.O_DIRECTORY | os.O_CLOEXEC)
    except (FileNotFoundError, NotADirectoryError):
        return None
    try:
        hfd = open_holders(dfd)
        if hfd is None:
            return None
        try:
            return read_members(hfd, time.time() if now is None else now)
        finally:
            os.close(hfd)
    finally:
        os.close(dfd)


def record_by_lease_id(lease_dir: str, lease_id: str, *, under_foreign_top: bool = False) -> Optional[dict]:
    """The record of the holder with LEASE_ID: its own file in the new format, else a top holder.json
    of the single-holder format that carries it. None when no holder has it, and (unless
    UNDER_FOREIGN_TOP, for its own release) when a top naming no holder has taken the lockdir over."""
    if not valid_lease_id(lease_id):
        return None
    try:
        dfd = os.open(lease_dir, os.O_RDONLY | os.O_DIRECTORY | os.O_CLOEXEC)
    except (FileNotFoundError, NotADirectoryError):
        return None
    try:
        hfd = open_holders(dfd)
        if hfd is not None:
            try:
                _, data = read_json_at(hfd, lease_id + ".json")
                if data is None or data.get("lease_id") != lease_id:
                    return None
                if not under_foreign_top:
                    with rsc.locked(rsc.beside(lease_dir, LOCK_SUFFIX)):
                        if lost(dfd, read_members(hfd, time.time())):
                            return None
                return data
            finally:
                os.close(hfd)
        _, top = read_json_at(dfd, TOP)
        return top if top is not None and top.get("lease_id") == lease_id else None
    finally:
        os.close(dfd)


# --- the top record --------------------------------------------------------------------------------


def _canonical(atoms: set) -> list:
    try:
        order = rlr.load_table().atoms
    except rlr.TableError:
        order = ()
    known = [a for a in order if a in atoms]
    return known + sorted(atoms - set(known))


def _earliest(members: list) -> list:
    """Earliest join first: acquired_at, then acquired_ns (two joins within one second), then lease id."""
    def key(m):
        data = m.data or {}
        return (str(data.get("acquired_at", "") or ""), positive_int(data.get("acquired_ns")) or 0, m.lease_id)
    return sorted(members, key=key)


def top_record(live: list, keep: Optional[str] = None, default_stale: int = DEFAULT_STALE_SECS) -> dict:
    """The top holder.json for LIVE (non-empty, earliest first): the record of the holder KEEP (the
    current top's lease id) while it lives, else the earliest one's; the union of every holder's atoms
    and the largest threshold this side judges a holder by (its own `stale_secs`, else DEFAULT_STALE), so
    camera-box's copy never judges the top heartbeat by a shorter one. An unreadable holder record counts
    as the whole rig."""
    base = next((m.data for m in live if m.data is not None and m.lease_id == keep), None)
    if base is None:
        base = next((m.data for m in live if m.data is not None), None)
    top = dict(base) if base is not None else {"lease_id": live[0].lease_id}
    declared = [atoms_of(m.data) for m in live]
    if any(a is None for a in declared):
        top.pop("resources", None)
    else:
        top["resources"] = _canonical({a for atoms in declared for a in atoms})
    top["stale_secs"] = max(own_stale_secs(m.data, default_stale) for m in live)
    return top


def write_top(dfd: int, live: list, keep: Optional[str] = None, default_stale: int = DEFAULT_STALE_SECS) -> None:
    write_json_at(dfd, TOP, top_record(live, keep, default_stale))


def lost(dfd: int, members: list) -> str:
    """"" while the top names one of MEMBERS (or there is no top), else the `not-mine holder=<its owner>`
    status: camera-box's copy took the lockdir over and every holder of it has lost the lease. Read under
    the holders flock: our own join and release never leave a top naming no written holder."""
    top_exists, top = read_json_at(dfd, TOP)
    if top_is_member(top_exists, top, {m.lease_id for m in members}):
        return ""
    return "not-mine holder=%s#%s" % owner(top)


def top_is_member(top_exists: bool, top, ids) -> bool:
    """True when there is no top, or the top names one of the holders (by its lease id). A top that
    names none is an old-protocol holder (camera-box's copy) over the dir."""
    if not top_exists:
        return True
    return isinstance(top, dict) and top.get("lease_id") in ids


def carry_to_top(dfd: int, lease_id: str, data: dict) -> None:
    """After holder LEASE_ID's record became DATA: when the top is its record, the top becomes DATA too,
    keeping the top's own union `resources` and largest `stale_secs` (no write when nothing changed). Under
    the holders flock, and only while the top heartbeat was fresh (top_fresh): never over a top camera-box's
    copy may be reclaiming."""
    _, top = read_json_at(dfd, TOP)
    if top is None or top.get("lease_id") != lease_id:
        return
    new_top = dict(data)
    for key in ("resources", "stale_secs"):
        if key in top:
            new_top[key] = top[key]
        else:
            new_top.pop(key, None)
    if new_top != top:
        write_json_at(dfd, TOP, new_top)


def _alive(_repo: str, _run_id: str) -> str:
    return "in_progress"  # a beat never shells out: a holder's own beat age decides


def hand_on_dead_top(dfd: int, hfd: int, default_stale: int) -> None:
    """When the top is kept for a holder that is dead (its own beat older than its threshold), make it the
    live holders' (top_record), under the holders flock the caller holds. The caller calls it only when the
    top heartbeat was fresh BEFORE its own beat (else camera-box's copy may be reclaiming the dir right
    now), and the top is re-read just before the rename: one camera-box's copy rewrote meanwhile (it takes
    no flock) is never renamed over."""
    _, top = read_json_at(dfd, TOP)
    if top is None:
        return
    members = read_members(hfd, time.time())
    kept = next((m for m in members if m.lease_id == top.get("lease_id")), None)
    if kept is None or not member_dead(kept, default_stale, _alive):
        return
    live = [m for m in members if not member_dead(m, default_stale, _alive)]
    if not live:
        return
    new_top = top_record(live, None, default_stale)
    if read_json_at(dfd, TOP)[1] != top:
        return
    write_json_at(dfd, TOP, new_top)


# --- liveness --------------------------------------------------------------------------------------


def top_fresh(dfd: int, default_stale: int, now: Optional[float] = None) -> bool:
    """True while the top heartbeat is younger than the top's own threshold (camera-box's copy then
    never reclaims)."""
    _, top = read_json_at(dfd, TOP)
    return is_fresh(_age_at(dfd, TOP_BEAT, time.time() if now is None else now, strict=False),
                    own_stale_secs(top, default_stale))


def old_top_dead(dfd: int, top_exists: bool, top, default_stale: int, now: float,
                 status: Callable[[str, str], str]) -> bool:
    """rig_lease_is_stale on the top holder.json + top heartbeat, the rule camera-box's copy applies (with
    the no-holder grace for a holder.json whose acquire has not beaten yet)."""
    if not top_exists:
        try:
            dmtime = os.fstat(dfd).st_mtime
        except OSError:
            return True
        return int(now - dmtime) >= grace_secs()
    try:
        os.stat(TOP_BEAT, dir_fd=dfd, follow_symlinks=False)
    except FileNotFoundError:
        # camera-box's acquire writes holder.json, THEN touches the heartbeat: a holder.json with no beat
        # yet is that acquire in progress, dead only once holder.json is past the no-holder grace (the
        # review of 18.12.2026: a join in between took camera-box's fresh lockdir)
        try:
            tmtime = os.stat(TOP, dir_fd=dfd, follow_symlinks=False).st_mtime
        except OSError:
            return True
        return int(now - tmtime) >= grace_secs()
    if not is_fresh(_age_at(dfd, TOP_BEAT, now), own_stale_secs(top, default_stale)):
        return True
    return status(*owner(top)) == "not_in_progress"


def member_dead(m: Member, default_stale: int, status: Callable[[str, str], str]) -> bool:
    """A holder is dead when its own beat is older than its own `stale_secs`, or its run is confirmed
    not in progress."""
    if not is_fresh(m.age, own_stale_secs(m.data, default_stale)):
        return True
    return m.data is not None and status(*owner(m.data)) == "not_in_progress"


def _warn_dead(what: str, data) -> None:
    what = f" {what}" if what else ""
    print(f"::warning title=RIG LEASE STALE RECLAIM (#830)::previous holder ({summary(data)}){what} looks dead "
          "-- heartbeat stale and/or its run is no longer in progress. Reclaiming the rig lease now rather than "
          "deadlocking (mirrors the #657 self-heal principle: never a permanent deadlock).", file=sys.stderr)


def _warn_same_run(repo: str, run_id: str) -> None:
    print(f"::warning title=RIG LEASE SAME RUN RECLAIM (issue 1548)::the lease is held by this same run "
          f"({repo}#{run_id}), an earlier attempt that never released it -- reclaiming it for this attempt.",
          file=sys.stderr)


# --- join ------------------------------------------------------------------------------------------


def new_record(repo: str, run_id: str, run_url: str, job: str, expected_release_at: str, *, lease_id: str = "",
               stale_secs: str = "", max_hold_s: str = "", declared_hold_s: str = "", reason: str = "",
               no_copies: str = "", atoms: Optional[list] = None, now: Optional[datetime] = None) -> dict:
    """A holder's record, the keys rig_lease_write_holder writes (+ its lease id, always)."""
    ns = time.time_ns() if now is None else int(now.timestamp() * 1_000_000_000)
    now = now or datetime.fromtimestamp(ns / 1_000_000_000, timezone.utc)
    data = {"repo": repo, "run_id": run_id, "run_url": run_url, "job": job,
            "acquired_at": now.astimezone(timezone.utc).strftime(TS_FORMAT),
            "expected_release_at": expected_release_at,
            "lease_id": lease_id or secrets.token_hex(16), "acquired_ns": ns}
    for key, raw in (("stale_secs", stale_secs), ("max_hold_s", max_hold_s), ("declared_hold_s", declared_hold_s)):
        if raw.isascii() and raw.isdigit() and int(raw) > 0:
            data[key] = int(raw)
    if atoms:
        data["resources"] = list(atoms)
    reason = " ".join("".join(c if c.isprintable() else " " for c in reason).split())[:200]
    if reason:
        data["reason"] = reason
    if no_copies == "1":
        data["no_copies"] = True
    return data


def _add(dfd: int, hfd: int, record: dict, others: list, keep: Optional[str] = None,
         default_stale: int = DEFAULT_STALE_SECS) -> None:
    """Write RECORD's own beat and file, then the top record from OTHERS + RECORD (KEEP: the current top's
    lease id), the top beat first. So the top only ever names a written holder (another holder's beat never
    reads it as camera-box's takeover) and a reader sees the joiner's atoms held as soon as the top can name
    them; a holder file never exists without its beat (it would read dead). A crash before the top leaves
    a holder the next join judges by its own beat."""
    touch_at(hfd, record["lease_id"] + ".heartbeat")
    write_json_at(hfd, record["lease_id"] + ".json", record)
    touch_at(dfd, TOP_BEAT)  # before the top: camera-box's copy never reads a new top with a stale beat
    write_top(dfd, _earliest(others + [Member(record["lease_id"], record, 0)]), keep, default_stale)


def _make_holders(dfd: int) -> int:
    with contextlib.suppress(FileExistsError):
        os.mkdir(HOLDERS, DIR_MODE, dir_fd=dfd)
    hfd = open_holders(dfd)
    if hfd is None:
        raise OSError(f"{HOLDERS}/ is not a directory")
    return hfd


def _drop(hfd: int, m: Member) -> None:
    _unlink_at(hfd, m.lease_id + ".json")
    _unlink_at(hfd, m.lease_id + ".heartbeat")


@dataclass
class Verdict:
    """What a join of some atoms finds in the lockdir: the summary line of the holder in its way (None:
    nothing in the way); how a top of the single-holder format or naming no holder gave way ("" when there
    is none, "same-run", "dead"); the holders that live and the ones that give way ((Member, "same-run" |
    "stale"))."""
    in_the_way: Optional[str]
    top_gave_way: str = ""
    live: list = field(default_factory=list)
    dead: list = field(default_factory=list)


def _same_run(repo: str, run_id: str) -> Callable[[tuple], bool]:
    """A join's own earlier attempt (issue 1548): the same repo AND run id, both given."""
    return lambda who: bool(repo and run_id) and who == (repo, run_id)


def judge(dfd: int, top_exists: bool, top, members: Optional[list], atoms: Optional[list],
          mine: Callable[[tuple], bool], default_stale: int, now: float, status) -> Verdict:
    """THE decision of a join, and of holder_of (which asks what a join would answer; dcontroller#293):
    MEMBERS None = the single-holder format. A top of that format, or one naming no holder (camera-box's copy
    over the dir), holds the whole lockdir unless it is MINE (an earlier attempt) or dead (old_top_dead);
    then each holder: MINE and dead ones give way (member_dead), a live one whose atoms overlap ATOMS is in
    the way (the earliest first). Reads only."""
    gave = ""
    if members is None or not top_is_member(top_exists, top, {m.lease_id for m in members}):
        if mine(owner(top)):
            gave = "same-run"
        elif old_top_dead(dfd, top_exists, top, default_stale, now, status):
            gave = "dead"
        else:
            return Verdict(summary(top, top_exists))
    live, dead = [], []
    for m in members or []:
        if mine(owner(m.data)):
            dead.append((m, "same-run"))
        elif member_dead(m, default_stale, status):
            dead.append((m, "stale"))
        else:
            live.append(m)
    for m in live:
        if overlap(atoms_of(m.data), atoms):
            return Verdict(summary(m.data), gave, live, dead)
    return Verdict(None, gave, live, dead)


def _join_old_format(dfd: int, top_exists: bool, top, record: dict, default_stale: int, now: float,
                     status) -> tuple:
    """A lockdir without `holders/` (camera-box's copy, or a whole-rig holder of this lib): the old rules.
    Its holder is this run's earlier attempt (issue 1548) or dead (#830) -> the dir becomes the new
    format with this holder; else refused."""
    repo, run_id = owner(record)
    verdict = judge(dfd, top_exists, top, None, atoms_of(record), _same_run(repo, run_id), default_stale, now,
                    status)
    if verdict.in_the_way is not None:
        return "RIG_LEASE_HELD_BY=" + verdict.in_the_way, RC_HELD
    if verdict.top_gave_way == "same-run":
        _warn_same_run(repo, run_id)
    else:
        _warn_dead("", top)
    hfd = _make_holders(dfd)
    try:
        _add(dfd, hfd, record, [], default_stale=default_stale)
    finally:
        os.close(hfd)
    return "RIG_LEASE_RECLAIMED", RC_OK


def _join_holders(dfd: int, hfd: int, top_exists: bool, top, record: dict, default_stale: int, now: float,
                  status) -> tuple:
    """A lockdir with `holders/`: a top naming no holder is an old-protocol holder (refused while live);
    this run's earlier holder and dead holders give way; refused on a live overlap, else added. The dead
    are dropped AFTER the add, so the top always names a written holder. A refusal writes nothing."""
    repo, run_id = owner(record)
    verdict = judge(dfd, top_exists, top, read_members(hfd, now), atoms_of(record), _same_run(repo, run_id),
                    default_stale, now, status)
    if verdict.in_the_way is not None:
        return "RIG_LEASE_HELD_BY=" + verdict.in_the_way, RC_HELD
    reclaimed = bool(verdict.top_gave_way)
    if verdict.top_gave_way == "same-run":
        _warn_same_run(repo, run_id)
    elif verdict.top_gave_way == "dead":
        _warn_dead("over the holders", top)
    _add(dfd, hfd, record, verdict.live, top.get("lease_id") if isinstance(top, dict) else None, default_stale)
    for m, why in verdict.dead:
        if why == "same-run":
            _warn_same_run(repo, run_id)
        else:
            _warn_dead("of %s" % (",".join(atoms_of(m.data) or ["the whole rig"])), m.data)
        reclaimed = True
        try:
            _drop(hfd, m)
        except OSError as exc:  # the hold is taken: a leftover dead file is dropped by the next join
            print(f"[rig-lease] the dead holder {m.lease_id} was not removed ({exc}) -- the next join drops it",
                  file=sys.stderr)
    return ("RIG_LEASE_RECLAIMED" if reclaimed else "RIG_LEASE_ACQUIRED"), RC_OK


def _join_once(lease_dir: str, record: dict, default_stale: int, status) -> tuple:
    try:
        os.mkdir(lease_dir, DIR_MODE)
        created = True
    except FileExistsError:
        created = False
    try:
        dfd = os.open(lease_dir, os.O_RDONLY | os.O_DIRECTORY | os.O_CLOEXEC)
    except FileNotFoundError:
        raise _Vanished()
    try:
        now = time.time()
        if created:
            hfd = _make_holders(dfd)
            try:
                _add(dfd, hfd, record, [], default_stale=default_stale)
            finally:
                os.close(hfd)
            return "RIG_LEASE_ACQUIRED", RC_OK
        top_exists, top = read_json_at(dfd, TOP)
        hfd = open_holders(dfd)
        if hfd is None:
            return _join_old_format(dfd, top_exists, top, record, default_stale, now, status)
        try:
            return _join_holders(dfd, hfd, top_exists, top, record, default_stale, now, status)
        finally:
            os.close(hfd)
    finally:
        os.close(dfd)


def join(lease_dir: str, record: dict, default_stale: int = DEFAULT_STALE_SECS,
         status: Callable[[str, str], str] = run_status) -> tuple:
    """Take the lease for RECORD (its `resources` = its atoms, absent = the whole rig) -> (line, rc)."""
    with rsc.locked(rsc.beside(lease_dir, LOCK_SUFFIX)):
        for _ in range(3):
            try:
                return _join_once(lease_dir, record, default_stale, status)
            except _Vanished:
                continue
    raise OSError(f"the lockdir {lease_dir} kept vanishing during the join")


# --- release ---------------------------------------------------------------------------------------


def _teardown(lease_dir: str) -> str:
    """The #857 teardown: rename the lockdir aside in one syscall, then delete the renamed copy."""
    releasing = "%s.releasing.%d" % (lease_dir, os.getpid())
    try:
        os.rename(lease_dir, releasing)
    except FileNotFoundError:
        return "[rig-lease] released (lease already gone)."
    shutil.rmtree(releasing, ignore_errors=True)
    return "[rig-lease] released."


def release(lease_dir: str, run_id: str, lease_id: str = "", default_stale: Optional[int] = None,
            status: Callable[[str, str], str] = run_status) -> tuple:
    """Release RUN_ID's holder (with LEASE_ID, only that one) -> (message, rc). See the module doc."""
    default_stale = default_stale or default_stale_secs()
    with rsc.locked(rsc.beside(lease_dir, LOCK_SUFFIX)):
        try:
            dfd = os.open(lease_dir, os.O_RDONLY | os.O_DIRECTORY | os.O_CLOEXEC)
        except (FileNotFoundError, NotADirectoryError):
            return "", RC_OK
        try:
            hfd = open_holders(dfd)
            if hfd is None:
                return "", RC_NOT_MULTI
            try:
                now = time.time()
                members = read_members(hfd, now)
                mine = [m for m in members if m.data is not None and owner(m.data)[1] == run_id
                        and (not lease_id or m.data.get("lease_id") == lease_id)]
                if not mine:
                    return (f"[rig-lease] NOT releasing -- no holder run_id={run_id} in the lease; it was dropped "
                            "or reclaimed already.", RC_OK)
                top_exists, top = read_json_at(dfd, TOP)
                if not top_is_member(top_exists, top, {m.lease_id for m in members}):
                    for m in mine:
                        _drop(hfd, m)
                    return "[rig-lease] released (an old-protocol holder still holds the lockdir).", RC_OK
                others = [m for m in members if m not in mine]
                live = [m for m in others if not member_dead(m, default_stale, status)]
                if live:
                    # the new top first: it always names a written holder (another holder's beat would
                    # read a top naming a dropped one as camera-box's takeover)
                    write_top(dfd, live, top.get("lease_id") if isinstance(top, dict) else None, default_stale)
                    for m in mine + [m for m in others if m not in live]:
                        _drop(hfd, m)
                    return f"[rig-lease] released; {len(live)} other holder(s) keep their part.", RC_OK
            finally:
                os.close(hfd)
        finally:
            os.close(dfd)
        return _teardown(lease_dir), RC_OK


# --- the read for camera-box's checks (dcontroller#293) -------------------------------------------


def holder_of(lease_dir: str, atoms: list, own_run_id: str = "", default_stale: Optional[int] = None,
              status: Callable[[str, str], str] = run_status) -> Optional[str]:
    """The summary line of the earliest LIVE holder other than OWN_RUN_ID that holds any of ATOMS, or None.

    "Do I hold it?" questions read the top holder.json, which with several holders is one holder's record
    with the union of the atoms: a scoped holder that is not the top was taken for someone else. This read
    answers what a scoped join of ATOMS by another run would answer, through the join's own `judge` (OWN_RUN_ID
    in the place of the join's same run, matched by run id), with the threshold of a join that passes none
    (RIG_LEASE_STALE_SECS, else 5400). Only a missing lockdir is "nobody": a lockdir or parent it cannot open
    raises (rc 4), never reads as free. Nothing in the lockdir is written: it reads under the holders flock
    (made beside the lockdir when absent, as by a join) for a view consistent with a join or a release."""
    default_stale = default_stale or default_stale_secs()
    flags = os.O_RDONLY | os.O_DIRECTORY | os.O_CLOEXEC
    try:
        os.close(os.open(lease_dir, flags))
    except FileNotFoundError:
        if os.path.lexists(lease_dir):
            raise  # a dangling link in its place: never "nobody"
        os.stat(os.path.dirname(lease_dir.rstrip("/")) or ".")  # a missing or unsearchable parent raises
        return None
    with rsc.locked(rsc.beside(lease_dir, LOCK_SUFFIX)):
        try:
            dfd = os.open(lease_dir, flags)
        except FileNotFoundError:
            return None  # released meanwhile
        try:
            now = time.time()
            top_exists, top = read_json_at(dfd, TOP)
            hfd = open_holders(dfd)
            members = None
            if hfd is not None:
                try:
                    members = read_members(hfd, now)
                finally:
                    os.close(hfd)
            mine = (lambda who: who[1] == own_run_id) if own_run_id else (lambda _who: False)
            return judge(dfd, top_exists, top, members, atoms, mine, default_stale, now, status).in_the_way
        finally:
            os.close(dfd)


# --- CLI -------------------------------------------------------------------------------------------


def _io_error(what: str) -> int:
    """rc 4 with its one stdout line (and the stderr line it always had)."""
    what = " ".join(str(what).split())
    print(f"[rig-lease] lease I/O error: {what}", file=sys.stderr)
    print(f"RIG_LEASE_IO_ERROR={what}")
    return RC_IO


def main(argv) -> int:
    try:
        if len(argv) == 10 and argv[1] == "join":
            _, _, lease_dir, repo, run_id, run_url, job, expected, stale, csv = argv
            lease_id = os.environ.get("RIG_LEASE_HOLDER_LEASE_ID", "")
            if lease_id and not valid_lease_id(lease_id):
                return _io_error("RIG_LEASE_HOLDER_LEASE_ID is not 32 hex characters, refused")
            record = new_record(
                repo, run_id, run_url, job, expected, lease_id=lease_id,
                stale_secs=os.environ.get("RIG_LEASE_HOLDER_STALE_SECS", ""),
                max_hold_s=os.environ.get("RIG_LEASE_HOLDER_MAX_HOLD_SECS", ""),
                declared_hold_s=os.environ.get("RIG_LEASE_HOLDER_DECLARED_HOLD_SECS", ""),
                reason=os.environ.get("RIG_LEASE_HOLDER_REASON", ""),
                no_copies=os.environ.get("RIG_LEASE_HOLDER_NO_COPIES", ""),
                atoms=[a for a in csv.split(",") if a])
            default = int(stale) if stale.isascii() and stale.isdigit() and int(stale) > 0 else DEFAULT_STALE_SECS
            line, rc = join(lease_dir, record, default)
            print(line)
            return rc
        if len(argv) in (4, 5) and argv[1] == "release":
            msg, rc = release(argv[2], argv[3], argv[4] if len(argv) == 5 else "")
            if msg:
                print(msg, file=sys.stderr if msg.startswith("[rig-lease] NOT") else sys.stdout)
            return rc
        if len(argv) in (4, 5) and argv[1] == "holder":
            atoms = [a for a in argv[3].split(",") if a]
            if not atoms:
                print("[rig-lease] holder: no atoms given", file=sys.stderr)
                return 2
            line = holder_of(argv[2], atoms, argv[4] if len(argv) == 5 else "")
            if line is None:
                return RC_NONE
            print(line)
            return RC_OK
    except OSError as exc:
        return _io_error(str(exc))
    except Exception as exc:  # any other failure: rc 4 with its line (never "free" or "held") and its traceback
        traceback.print_exc(file=sys.stderr)
        return _io_error(f"{type(exc).__name__}: {exc}")
    print(__doc__.split("CLI (rig/lib/rig-lease.sh):", 1)[1].rstrip(), file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
