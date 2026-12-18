#!/usr/bin/env python3
"""issue 1383 -- the rig-lease HOLDER's own keep-alive: one check-and-update of the #830 lockdir.

WHY: the dev1 rig lease (`<lockdir>/holder.json` + `heartbeat`, scripts/lib/rig-lease.sh)
was touched only at acquire and declared `expected_release_at` = acquire + 45 min, so a live
~60-70 min release E2E read as "hung" on the :8890 JSON (27.9.2026 22:15 UTC). The holder now
beats its own lease while alive: scripts/lib/rig-lease.sh `rig_lease_refresh_if_mine` (a thin
wrapper over this CLI) is called by the E2E/soak heartbeat refresher and by the gate's
lease-only keep-alive.

One refresh, ONLY when holder.json names exactly (repo, run_id):
  - past acquired_at + max_hold_s (the hold CEILING, default = the full-path job timeout) nothing
    is written: a stuck-but-alive holder must still age into the heartbeat-stale reclaim;
  - bump the heartbeat mtime;
  - roll expected_release_at to max(current, now + lookahead_s) -- never backward -- UNLESS the
    holder declared its hold (`declared_hold_s`, issue 1580, owner 7.12.2026): then the release is
    acquired_at + that hold and a beat never moves it (a holder that needs longer asks first:
    set_hold() below, behind the dev1 server's POST /rig-lease/extend).

Safety (every file operation goes through a directory FD of the lease dir):
  - a missing lease dir, a missing/corrupt holder.json, a foreign holder or an empty identity is a
    no-op that creates nothing;
  - holder.json is replaced by an O_EXCL temp + rename, never rewritten in place, so a concurrent
    reader sees the old or the new complete file;
  - just before the rename holder.json is re-read (a concurrent reclaim rewrote it -> it wins) and
    the lease PATH is checked to still be the directory we opened (a concurrent release renamed it
    aside, maybe a peer already mkdir'ed a new one -> nothing is renamed); what remains is the
    microsecond window between those checks and the rename, unreachable while the holder beats
    (a reclaim needs a heartbeat stale for RIG_LEASE_STALE_SECS);
  - the heartbeat and the temp are opened O_NOFOLLOW.

Exit codes / status line (`RIG_LEASE_REFRESH=<status>`, exactly one line on stdout):
  0 refreshed expected_release_at=<ts>
  1 not-mine holder=<repo>#<run_id> | no-lease | no-holder | corrupt | no-identity
    | released-during-refresh
  2 error <what>          (an unexpected filesystem error -- the lease may still be ours)
  3 over-hold ...         (ours, but past the hold ceiling or with no parseable acquired_at)

set_hold(lease_dir, repo, run_id, hold_s[, lease_id]) is the one other write: it sets a declared
holder's release to acquired_at + hold_s (and its max_hold_s / declared_hold_s to hold_s) through the
same dir-FD, O_EXCL temp + rename, re-read and same-directory checks; it never lowers max_hold_s.

dcontroller#259: in a lockdir with `holders/` (several holders, scripts/rig_lease_holders.py) both act on
the run's OWN record `holders/<lease_id>.json`: a beat bumps its own `<lease_id>.heartbeat` AND the top
heartbeat (camera-box's copy judges only the top), and a rewrite of its record runs under the holders
flock and carries over to the top holder.json when the top is this holder's record (the top keeps its
union `resources` and largest `stale_secs`). When the top names none of the holders, camera-box's copy
has taken the lockdir over: the holder has lost the lease, so neither touches nor writes anything (rc 1
`not-mine holder=<the top's owner>`). A beat that finds the top kept for a dead holder gives the top to
the live holders (rig_lease_holders.hand_on_dead_top), unless the top heartbeat was already stale before
the beat (camera-box's copy may be reclaiming); dropping the dead holder is the next join's or release's.
The whole beat of that format runs under the holders flock.

CLI: rig_lease_refresh.py <lease_dir> <repo> <run_id> <lookahead_s> <max_hold_s>
"""
from __future__ import annotations

import json
import os
import sys
from datetime import datetime, timedelta, timezone
from typing import Callable, Optional

import rig_lease_holders as rlho
import rig_lease_sidecar as rsc

ISO = "%Y-%m-%dT%H:%M:%SZ"
DEFAULT_LOOKAHEAD_S = 900
DEFAULT_MAX_HOLD_S = 6900  # = full-path-e2e.yml timeout-minutes 115 (issue 1404 + the issue-1551 pre-roll)

RC_REFRESHED = 0
RC_NOT_OURS = 1
RC_ERROR = 2
RC_OVER_HOLD = 3

_NOFOLLOW = getattr(os, "O_NOFOLLOW", 0)


def parse_iso(ts) -> Optional[datetime]:
    try:
        return datetime.strptime(str(ts), ISO).replace(tzinfo=timezone.utc)
    except ValueError:
        return None


def _read_holder(dfd: int):
    """-> (dict, "") or (None, "no-holder" | "corrupt")."""
    try:
        fd = os.open("holder.json", os.O_RDONLY, dir_fd=dfd)
    except FileNotFoundError:
        return None, "no-holder"
    with os.fdopen(fd) as f:
        try:
            data = json.load(f)
        except ValueError:
            return None, "corrupt"
    if not isinstance(data, dict):
        return None, "corrupt"
    return data, ""


_owner = rlho.owner  # (repo, run_id) of a record: one definition for both formats


def _same_dir(lease_dir: str, dfd: int) -> bool:
    """-> True while the lease PATH still names the directory the FD was opened on."""
    try:
        st = os.stat(lease_dir)
    except FileNotFoundError:
        return False
    here = os.fstat(dfd)
    return (st.st_dev, st.st_ino) == (here.st_dev, here.st_ino)


def _unlink_if_present(name: str, dfd: int) -> bool:
    """-> True when a file was removed; an absent file is the normal case (False)."""
    try:
        os.unlink(name, dir_fd=dfd)
    except FileNotFoundError:
        return False
    return True


def _declared(data: dict) -> bool:
    """issue 1580: the holder declared its hold (a positive JSON integer `declared_hold_s`)."""
    v = data.get("declared_hold_s")
    return isinstance(v, int) and not isinstance(v, bool) and v > 0


def _replace_holder(dfd: int, lease_dir: str, repo: str, run_id: str, data: dict,
                    before_rename: Optional[Callable[[], None]]):
    """Replace holder.json with `data` unless a concurrent reclaim or release won meanwhile."""
    tmp = "holder.json.refresh.%d" % os.getpid()
    _unlink_if_present(tmp, dfd)  # a leftover of a refresh killed mid-write under a recycled pid
    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_EXCL | _NOFOLLOW, 0o666, dir_fd=dfd)
    with os.fdopen(fd, "w") as f:
        json.dump(data, f)
    if before_rename is not None:
        before_rename()  # test seam: where a concurrent release/reclaim lands
    again, _ = _read_holder(dfd)
    if again is None or _owner(again) != (repo, run_id):
        _unlink_if_present(tmp, dfd)
        return RC_NOT_OURS, "not-mine holder=changed-before-the-rename"
    if not _same_dir(lease_dir, dfd):
        _unlink_if_present(tmp, dfd)
        return RC_NOT_OURS, "released-during-refresh"
    os.replace(tmp, "holder.json", src_dir_fd=dfd, dst_dir_fd=dfd)
    return RC_REFRESHED, ""


def _find_member(hfd: int, repo: str, run_id: str, lease_id: str = ""):
    """dcontroller#259: -> (this run's NEWEST holder in `holders/` (with LEASE_ID, only that one) or None,
    every holder). A run's earlier record whose same-run drop failed may still sit beside its new one: the
    beat keeps the new one alive, never the dead attempt."""
    members = rlho.read_members(hfd, datetime.now(timezone.utc).timestamp())
    for m in reversed(members):
        if m.data is not None and _owner(m.data) == (repo, run_id) \
                and (not lease_id or str(m.data.get("lease_id", "")) == lease_id):
            return m, members
    return None, members


def _replace_member(dfd: int, hfd: int, lease_dir: str, member, repo: str, run_id: str, data: dict,
                    before_rename: Optional[Callable[[], None]], carry: bool):
    """dcontroller#259: replace this holder's own record (and, when CARRY -- the top heartbeat was fresh --
    the top, when the top is its record), unless a release or a reclaim won meanwhile. The caller holds
    the holders flock."""
    name = member.lease_id + ".json"
    if before_rename is not None:
        before_rename()  # test seam: where a concurrent reclaim of camera-box's copy (no flock) lands
    _, again = rlho.read_json_at(hfd, name)
    if again is None or _owner(again) != (repo, run_id):
        return RC_NOT_OURS, "not-mine holder=changed-before-the-rename"
    if not _same_dir(lease_dir, dfd):
        return RC_NOT_OURS, "released-during-refresh"
    lost = rlho.lost(dfd, rlho.read_members(hfd, datetime.now(timezone.utc).timestamp()))
    if lost:
        return RC_NOT_OURS, lost
    rlho.write_json_at(hfd, name, data)
    if carry:
        rlho.carry_to_top(dfd, member.lease_id, data)
    return RC_REFRESHED, ""


def _hand_on(dfd: int, hfd: int, default: int) -> None:
    """rig_lease_holders.hand_on_dead_top, best effort: the beat itself already happened, so an error is
    one stderr line."""
    try:
        rlho.hand_on_dead_top(dfd, hfd, default)
    except OSError as e:
        print("[rig-lease] the top was not handed on from a dead holder: %s" % e, file=sys.stderr)


def _refresh_member(dfd: int, hfd: int, lease_dir: str, repo: str, run_id: str, lookahead_s: int,
                    max_hold_s: int, now: datetime, before_rename: Optional[Callable[[], None]]):
    """dcontroller#259: one beat of a holder of the several-holder format, under the holders flock (our
    own join and release never interleave with it)."""
    with rsc.locked(rsc.beside(lease_dir, rlho.LOCK_SUFFIX)):
        member, members = _find_member(hfd, repo, run_id)
        if member is None:
            return RC_NOT_OURS, "not-mine holder=none-of-the-holders"
        lost = rlho.lost(dfd, members)
        if lost:
            return RC_NOT_OURS, lost  # never a touch: it would keep camera-box's takeover fresh
        data = member.data
        acquired = parse_iso(data.get("acquired_at", ""))
        if acquired is None:
            return RC_OVER_HOLD, "over-hold acquired_at=unparseable"
        if now > acquired + timedelta(seconds=max_hold_s):
            return RC_OVER_HOLD, "over-hold acquired_at=%s max_hold_s=%d" % (data.get("acquired_at"), max_hold_s)
        default = rlho.default_stale_secs()
        top_was_fresh = rlho.top_fresh(dfd, default)
        rlho.touch_at(hfd, member.lease_id + ".heartbeat")
        rlho.touch_at(dfd, "heartbeat")
        if top_was_fresh:  # else camera-box's copy may be reclaiming right now: the next beat does this
            _hand_on(dfd, hfd, default)
            rlho.carry_to_top(dfd, member.lease_id, data)  # an extend made under a stale top catches up
        if _declared(data):
            return RC_REFRESHED, "refreshed expected_release_at=%s" % data.get("expected_release_at")
        target = now + timedelta(seconds=lookahead_s)
        current = parse_iso(data.get("expected_release_at", ""))
        if current is not None and current >= target:
            return RC_REFRESHED, "refreshed expected_release_at=%s" % data["expected_release_at"]
        data["expected_release_at"] = target.strftime(ISO)
        rc, why = _replace_member(dfd, hfd, lease_dir, member, repo, run_id, data, before_rename, top_was_fresh)
    if rc != RC_REFRESHED:
        return rc, why
    return RC_REFRESHED, "refreshed expected_release_at=%s" % data["expected_release_at"]


def _refresh_in(dfd: int, lease_dir: str, repo: str, run_id: str, lookahead_s: int,
                max_hold_s: int, now: datetime,
                before_rename: Optional[Callable[[], None]]):
    hfd = rlho.open_holders(dfd)
    if hfd is not None:
        try:
            return _refresh_member(dfd, hfd, lease_dir, repo, run_id, lookahead_s, max_hold_s, now, before_rename)
        finally:
            os.close(hfd)
    data, why = _read_holder(dfd)
    if data is None:
        return RC_NOT_OURS, why
    if _owner(data) != (repo, run_id):
        return RC_NOT_OURS, "not-mine holder=%s#%s" % _owner(data)

    acquired = parse_iso(data.get("acquired_at", ""))
    if acquired is None:
        return RC_OVER_HOLD, "over-hold acquired_at=unparseable"
    if now > acquired + timedelta(seconds=max_hold_s):
        return RC_OVER_HOLD, "over-hold acquired_at=%s max_hold_s=%d" % (
            data.get("acquired_at"), max_hold_s)

    hb = os.open("heartbeat", os.O_WRONLY | os.O_CREAT | _NOFOLLOW, 0o666, dir_fd=dfd)
    try:
        os.utime(hb)
    finally:
        os.close(hb)

    if _declared(data):
        # issue 1580: a declared release is the holder's word; a beat never slides it
        return RC_REFRESHED, "refreshed expected_release_at=%s" % data.get("expected_release_at")

    target = now + timedelta(seconds=lookahead_s)
    current = parse_iso(data.get("expected_release_at", ""))
    if current is not None and current >= target:
        return RC_REFRESHED, "refreshed expected_release_at=%s" % data["expected_release_at"]

    data["expected_release_at"] = target.strftime(ISO)
    rc, why = _replace_holder(dfd, lease_dir, repo, run_id, data, before_rename)
    if rc != RC_REFRESHED:
        return rc, why
    return RC_REFRESHED, "refreshed expected_release_at=%s" % data["expected_release_at"]


def refresh(lease_dir: str, repo: str, run_id: str, lookahead_s: int = DEFAULT_LOOKAHEAD_S,
            max_hold_s: int = DEFAULT_MAX_HOLD_S, *, now: Optional[datetime] = None,
            before_rename: Optional[Callable[[], None]] = None):
    """One keep-alive beat -> (exit code, status). See the module doc."""
    if not repo or not run_id:
        return RC_NOT_OURS, "no-identity"
    if now is None:
        now = datetime.now(timezone.utc).replace(microsecond=0)
    try:
        dfd = os.open(lease_dir, os.O_RDONLY | os.O_DIRECTORY)
    except (FileNotFoundError, NotADirectoryError):
        return RC_NOT_OURS, "no-lease"
    except OSError as e:
        return RC_ERROR, "error %s" % e
    try:
        return _refresh_in(dfd, lease_dir, repo, run_id, lookahead_s, max_hold_s, now,
                           before_rename)
    except OSError as e:
        return RC_ERROR, "error %s" % e
    finally:
        os.close(dfd)


def _with_hold(data: dict, hold_s: int):
    """DATA with its release at acquired_at + hold_s, or None when acquired_at does not parse."""
    acquired = parse_iso(data.get("acquired_at", ""))
    if acquired is None:
        return None
    data["expected_release_at"] = (acquired + timedelta(seconds=hold_s)).strftime(ISO)
    ceiling = data.get("max_hold_s")
    keep = isinstance(ceiling, int) and not isinstance(ceiling, bool) and ceiling > hold_s
    data["max_hold_s"] = ceiling if keep else hold_s  # never lowered (a legacy holder sent a longer one)
    data["declared_hold_s"] = hold_s
    return data


def _set_hold_in(dfd: int, lease_dir: str, repo: str, run_id: str, hold_s: int, lease_id: str,
                 before_rename: Optional[Callable[[], None]]):
    hfd = rlho.open_holders(dfd)
    if hfd is not None:
        try:
            with rsc.locked(rsc.beside(lease_dir, rlho.LOCK_SUFFIX)):
                member, members = _find_member(hfd, repo, run_id, lease_id)
                if member is None:
                    return RC_NOT_OURS, "not-mine holder=none-of-the-holders"
                lost = rlho.lost(dfd, members)
                if lost:
                    return RC_NOT_OURS, lost
                data = _with_hold(member.data, hold_s)
                if data is None:
                    return RC_OVER_HOLD, "over-hold acquired_at=unparseable"
                carry = rlho.top_fresh(dfd, rlho.default_stale_secs())
                rc, why = _replace_member(dfd, hfd, lease_dir, member, repo, run_id, data, before_rename, carry)
        finally:
            os.close(hfd)
        if rc != RC_REFRESHED:
            return rc, why
        return RC_REFRESHED, "extended expected_release_at=%s" % data["expected_release_at"]
    data, why = _read_holder(dfd)
    if data is None:
        return RC_NOT_OURS, why
    if _owner(data) != (repo, run_id):
        return RC_NOT_OURS, "not-mine holder=%s#%s" % _owner(data)
    if lease_id and str(data.get("lease_id", "")) != lease_id:
        return RC_NOT_OURS, "not-mine lease_id=other"
    if _with_hold(data, hold_s) is None:
        return RC_OVER_HOLD, "over-hold acquired_at=unparseable"
    rc, why = _replace_holder(dfd, lease_dir, repo, run_id, data, before_rename)
    if rc != RC_REFRESHED:
        return rc, why
    return RC_REFRESHED, "extended expected_release_at=%s" % data["expected_release_at"]


def set_hold(lease_dir: str, repo: str, run_id: str, hold_s: int, *, lease_id: str = "",
             before_rename: Optional[Callable[[], None]] = None):
    """issue 1580: make (repo, run_id)'s declared hold hold_s seconds from its acquired_at (the dev1
    server's granted extend) -> (exit code, status). With lease_id, the holder's lease_id must match."""
    if not repo or not run_id or isinstance(hold_s, bool) or not isinstance(hold_s, int) or hold_s <= 0:
        return RC_NOT_OURS, "no-identity"
    try:
        dfd = os.open(lease_dir, os.O_RDONLY | os.O_DIRECTORY)
    except (FileNotFoundError, NotADirectoryError):
        return RC_NOT_OURS, "no-lease"
    except OSError as e:
        return RC_ERROR, "error %s" % e
    try:
        return _set_hold_in(dfd, lease_dir, repo, run_id, hold_s, lease_id, before_rename)
    except OSError as e:
        return RC_ERROR, "error %s" % e
    finally:
        os.close(dfd)


def _int_or(value: str, default: int) -> int:
    return int(value) if value.isdigit() else default


def main(argv) -> int:
    if len(argv) != 6:
        print("usage: rig_lease_refresh.py <lease_dir> <repo> <run_id> <lookahead_s> <max_hold_s>",
              file=sys.stderr)
        return RC_ERROR
    _, lease_dir, repo, run_id, lookahead, max_hold = argv
    rc, status = refresh(lease_dir, repo, run_id, _int_or(lookahead, DEFAULT_LOOKAHEAD_S),
                         _int_or(max_hold, DEFAULT_MAX_HOLD_S))
    print("RIG_LEASE_REFRESH=" + status)
    return rc


if __name__ == "__main__":
    sys.exit(main(sys.argv))
