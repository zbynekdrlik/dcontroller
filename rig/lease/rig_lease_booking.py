#!/usr/bin/env python3
"""issue 1580 (owner 7.12.2026), dcontroller#445 (owner 30.12.2026) -- who may hold the rig, from when and for how long:
ceilings, bookings, asks.

No project holds the rig without consent, a known duration and a reason (7.12.2026: restreamer held it 65 min, and nobody
could tell why or until when). The consent is dcontroller's alone (30.12.2026): it allots the rig, and mediabox, which did
until then, asks like every project.

  - CEILINGS_S is the STANDING consent per repo: a hold up to it needs nothing more. restreamer 4500 s (75 min: its
    e2e-obs-youtube-test runs 49-52 min plus the deploy restart, 60-65 min typical, ~75 max, restreamer's own answer on
    the ticket), songplayer 1800 s (its e2e-resolume / deploy-resolume jobs held 17-18 min on 7.12.2026), any other repo
    900 s.
  - WINDOWS is the time of day a repo may hold the rig at all (owner 15.12.2026, camera-box#1580: restreamer only
    00:00-07:00 local, so the rig is free whenever somebody is at it). A hold that starts outside it, or would end after
    it, needs a BOOKING like a hold past the ceiling does. `RIG_LEASE_WINDOWS` (JSON `{"<repo>": [from_hour, to_hour]}`)
    replaces the table; only the tests set it (rig/tests/conftest.py opens every hour), the units never do. An unreadable
    value keeps the table (the stricter rule) and says so on stderr.
  - A longer hold needs a BOOKING: the `grant` CLI below, on dev1, only by the account the rig tools are installed by (never
    an HTTP route: the write routes' bearer token is shared with the peers). A booking names a repo, optionally one run, the
    parts of the rig, from when it holds, a max hold and an expiry; the first run that uses it owns it.
  - The bookings are the PLAN: from `from` for `max_hold_s` those parts are meant for that repo, so `grant` refuses one that
    overlaps another repo's (one in use counts for as long as its run holds the lease). It locks nobody out: one who is late
    or does not come leaves the rig to the others. It stays usable until `expires_at`, because the one before may run late.
    One without `from` or `resources` (mediabox's, until 30.12.2026) is no consent.
  - A refused acquire or extend is recorded as an ASK (repo, run, wanted hold, reason) and told to dcontroller's session
    (watch/rig_lease_watch.py).

The file `<lease dir>-bookings.json` (beside the lease dir, never inside it) holds
`{"bookings": [...], "asks": [...]}`, written through scripts/rig_lease_sidecar.py.

CLI (on dev1; `--lease-dir` defaults to $RIG_LEASE_DIR or /var/lib/rig-lease/lock):
  rig_lease_booking.py grant  --repo OWNER/NAME --resources NAMES --max-hold-s N --reason TEXT
                              [--from "YYYY-MM-DD HH:MM"] [--run-id ID] [--valid-for-s S]
  rig_lease_booking.py revoke <booking id>
  rig_lease_booking.py list
`--from` is local time, now when left out; `--valid-for-s` counts from it (default: a day). For a hold that goes on, a
longer one: `--run-id` of that run and no `--from`; `--max-hold-s` is then its whole length, from its acquire.
"""
from __future__ import annotations

import argparse
import json
import os
import re
import secrets
import sys
from datetime import datetime, timedelta, timezone
from typing import NamedTuple
from zoneinfo import ZoneInfo

import rig_lease_resources as rlr
import rig_lease_sidecar as rsc
import rig_lease_state as rls

ALLOTS = "dcontroller"   # who is asked for a booking, by its name on the peer channel
LIVE_ROOT = "/opt/rig-live"
CEILINGS_S = {"zbynekdrlik/restreamer": 4500, "zbynekdrlik/songplayer": 1800}
DEFAULT_CEILING_S = 900
WINDOWS = {"zbynekdrlik/restreamer": (0, 7)}   # whole local hours: [from, to) the rig may be held
WINDOW_TZ = "Europe/Bratislava"
WINDOWS_ENV = "RIG_LEASE_WINDOWS"
MIN_HOLD_S = 60
MAX_HOLD_S = 14400            # no hold, booked or not, past 4 h
DEFAULT_VALID_S = 86400
MAX_VALID_S = 7 * 86400
MAX_AHEAD_S = 31 * 86400
TYPED_S = 300                 # a `--from` this little past is "now", an older one a slip
ASK_KEEP_S = 3600
ASK_MAX = 20
REASON_MAX = 200

_REPO = re.compile(r"[A-Za-z0-9._-]{1,64}/[A-Za-z0-9._-]{1,100}", re.ASCII)
_RUN_ID = re.compile(r"[A-Za-z0-9._-]{1,64}", re.ASCII)


class Admission(NamedTuple):
    ok: bool
    booking: dict | None   # the booking that admits it, None when the ceiling does (or nothing)
    ceiling_s: int
    begins: str | None = None   # not admitted, but a booking of its own serves it from then on


def bookings_path(lease_dir: str) -> str:
    return rsc.beside(lease_dir, "-bookings.json")


def ceiling_s(repo: str) -> int:
    return CEILINGS_S.get(repo, DEFAULT_CEILING_S)


def windows() -> dict:
    """The hours each repo may hold the rig: WINDOWS, or RIG_LEASE_WINDOWS when it is set (tests)."""
    raw = os.environ.get(WINDOWS_ENV)
    if raw is None:
        return WINDOWS
    try:
        data = json.loads(raw)
        if not isinstance(data, dict):
            raise ValueError("not an object")
        table = {}
        for repo, span in data.items():
            ok = (isinstance(span, list) and len(span) == 2
                  and all(isinstance(h, int) and not isinstance(h, bool) for h in span)
                  and 0 <= span[0] < span[1] <= 24)
            if not ok:
                raise ValueError(f"{repo}: {span!r} is not [from_hour, to_hour] within 0-24")
            table[str(repo)] = (span[0], span[1])
        return table
    except ValueError as exc:   # json.JSONDecodeError is a ValueError
        print(f"[rig-lease] {WINDOWS_ENV} unreadable, the built-in windows apply: {exc}", file=sys.stderr)
        return WINDOWS


def window_text(repo: str) -> str | None:
    """"00:00-07:00 Europe/Bratislava", or None for a repo that may hold the rig at any hour."""
    window = windows().get(repo)
    return None if window is None else f"{window[0]:02d}:00-{window[1]:02d}:00 {WINDOW_TZ}"


def in_window(repo: str, start: datetime, hold_s: int, now: datetime) -> bool:
    """Does the whole hold [start, start + hold_s] lie inside the repo's window, and is it open now?
    The end is measured against the window's end on the day it started, so no hold spans two nights."""
    window = windows().get(repo)
    if window is None:
        return True
    try:
        zone = ZoneInfo(WINDOW_TZ)
    except (OSError, KeyError, ValueError) as exc:   # ZoneInfoNotFoundError is a KeyError
        print(f"[rig-lease] time zone {WINDOW_TZ} unreadable, {repo} needs a booking: {exc}", file=sys.stderr)
        return False
    local = start.astimezone(zone)
    opens = local.replace(hour=window[0], minute=0, second=0, microsecond=0)
    closes = opens + timedelta(hours=window[1] - window[0])
    return opens <= local and max(start + timedelta(seconds=hold_s), now) <= closes


def valid_hold(value) -> bool:
    return isinstance(value, int) and not isinstance(value, bool) and MIN_HOLD_S <= value <= MAX_HOLD_S


def valid_reason(value) -> bool:
    """A one-line, printable reason a person can read on the GET view."""
    return isinstance(value, str) and value.strip() != "" and len(value) <= REASON_MAX and value.isprintable()


def _utcnow() -> datetime:
    return datetime.now(timezone.utc).replace(microsecond=0)


def _load(lease_dir: str) -> dict:
    data = rsc.read_json(bookings_path(lease_dir), "bookings file") or {}
    return {key: [e for e in data.get(key, []) if isinstance(e, dict)] if isinstance(data.get(key), list) else []
            for key in ("bookings", "asks")}


def _begins(booking: dict) -> datetime | None:
    return rls.parse_ts(booking.get("from"))


def _live(booking: dict, now: datetime) -> bool:
    begins, until = _begins(booking), rls.parse_ts(booking.get("expires_at"))
    return (begins is not None and until is not None and now < until and bool(_parts(booking))
            and (until - begins).total_seconds() <= MAX_VALID_S)


def _listed(b: dict, now: datetime) -> bool:
    """A hold that began under it may still go on: past `expires_at` it admits nothing new, but says how long that one may be."""
    return valid_hold(b.get("max_hold_s")) and _live(b, now - timedelta(seconds=b["max_hold_s"] + 60))


def _parts(booking: dict) -> set:
    """The atoms it is for; none said = it is for none."""
    parts = booking.get("resources")
    return {str(p) for p in parts} if isinstance(parts, list) else set()


def covers(booking: dict, atoms) -> bool:
    """ATOMS (None = the whole rig, all there are) lie inside what BOOKING is for."""
    if atoms is None:
        try:
            atoms = rlr.load_table().atoms
        except rlr.TableError as exc:
            print(f"[rig-lease] resource table unreadable, no booking covers the whole rig: {exc}", file=sys.stderr)
            return False
    return set(atoms) <= _parts(booking)


def _serves(b: dict, repo: str, run_id: str, hold_s: int, now: datetime, atoms) -> bool:
    """B serves this hold, now or from its `from` on."""
    return (b.get("repo") == repo and _live(b, now) and valid_hold(b.get("max_hold_s"))
            and b["max_hold_s"] >= hold_s and b.get("run_id") in (None, "", run_id)
            and b.get("used_by") in (None, "", run_id) and covers(b, atoms))


def _pick(bookings: list, repo: str, run_id: str, hold_s: int, now: datetime, atoms):
    """The booking that serves (repo, run_id, hold) now: one already this run's first, then the one for the fewest parts,
    then the shortest."""
    usable = [b for b in bookings if _serves(b, repo, run_id, hold_s, now, atoms) and _begins(b) <= now]
    usable.sort(key=lambda b: (b.get("used_by") != run_id and b.get("run_id") != run_id, len(_parts(b)), b["max_hold_s"]))
    return usable[0] if usable else None


def admit(lease_dir: str, repo: str, run_id: str, hold_s: int, now: datetime | None = None,
          start: datetime | None = None, atoms=None) -> Admission:
    """May (repo, run_id) hold ATOMS (None = the whole rig) for hold_s seconds from `start` (default now; an extend passes
    its acquire)? Inside the ceiling and the repo's window always; else only with a usable booking.
    Read-only: binding the booking is bind(), after the hold is really taken."""
    ceiling = ceiling_s(repo)
    now = now or _utcnow()
    if hold_s <= ceiling and in_window(repo, start or now, hold_s, now):
        return Admission(True, None, ceiling)
    bookings = _load(lease_dir)["bookings"]
    if booking := _pick(bookings, repo, run_id, hold_s, now, atoms):
        return Admission(True, booking, ceiling)
    later = [b["from"] for b in bookings if _serves(b, repo, run_id, hold_s, now, atoms)]
    return Admission(False, None, ceiling, min(later, default=None))


def _recent(ask: dict, now: datetime) -> bool:
    at = rls.parse_ts(ask.get("at"))
    return at is not None and (now - at).total_seconds() <= ASK_KEEP_S


def _prune(data: dict, now: datetime) -> dict:
    """Drop bookings under which no hold can go on any more and asks older than ASK_KEEP_S (at most ASK_MAX asks kept, newest)."""
    asks = [a for a in data["asks"] if _recent(a, now)]
    return {"bookings": [b for b in data["bookings"] if _listed(b, now)], "asks": asks[-ASK_MAX:]}


def _save(lease_dir: str, data: dict) -> None:
    if data["bookings"] or data["asks"]:
        rsc.write_json(bookings_path(lease_dir), data)
    else:
        rsc.remove(bookings_path(lease_dir))


def bind(lease_dir: str, repo: str, run_id: str, hold_s: int, now: datetime | None = None, atoms=None) -> bool:
    """Mark the booking that admitted this hold as used by run_id. False when none serves it any more."""
    now = now or _utcnow()
    path = bookings_path(lease_dir)
    with rsc.locked(path):
        data = _prune(_load(lease_dir), now)
        booking = _pick(data["bookings"], repo, run_id, hold_s, now, atoms)
        if booking is None:
            return False
        if booking.get("used_by") != run_id:
            booking["used_by"] = run_id
            booking["used_at"] = rls.format_ts(now)
        _save(lease_dir, data)
        return True


def record_ask(lease_dir: str, *, repo: str, run_id: str, job: str, kind: str, max_hold_s: int,
               reason: str, atoms=None, now: datetime | None = None) -> None:
    """Remember a refused acquire / extend of ATOMS (None = the whole rig), the newest one per repo + run + kind."""
    now = now or _utcnow()
    path = bookings_path(lease_dir)
    with rsc.locked(path):
        data = _prune(_load(lease_dir), now)
        data["asks"] = [a for a in data["asks"]
                        if (a.get("repo"), a.get("run_id"), a.get("kind")) != (repo, run_id, kind)]
        data["asks"].append({"repo": repo, "run_id": run_id, "job": job, "kind": kind, "max_hold_s": max_hold_s,
                             "ceiling_s": ceiling_s(repo), "window": window_text(repo), "reason": reason,
                             "resources": None if atoms is None else list(atoms), "at": rls.format_ts(now)})
        _save(lease_dir, _prune(data, now))


def same_project(a, b) -> bool:
    """Two repos of one project, with or without the account: mediabox's scripts write `mediabox` (#447). For what is shown,
    told and granted by hand; a hold is admitted for its whole repo alone."""
    return str(a or "").rsplit("/", 1)[-1] == str(b or "").rsplit("/", 1)[-1]


def serves_hold(b: dict, holder: dict, now: datetime) -> bool:
    """Booking B is for this running hold of its project: it has begun, the hold began before its expiry, and it is for all its
    parts and for its run."""
    run, since, until = holder.get("run_id"), rls.parse_ts(holder.get("acquired_at")), rls.parse_ts(b.get("expires_at"))
    return (valid_hold(b.get("max_hold_s")) and (_begins(b) or now) <= now and since is not None and until is not None
            and since < until and b.get("run_id") in (None, "", run)
            and b.get("used_by") in (None, "", run) and covers(b, holder.get("resources")))


def _held(lease_dir: str, now: datetime) -> list:
    """The living holders, as the lease lists them."""
    return [h for h in rls.lease_view(lease_dir, now)["holders"] if not h["stale"]]


def _holder_of(b: dict, held: list):
    """The holder that is the run of booking B, or None."""
    return next((h for h in held if (h["repo"], h["run_id"]) == (b.get("repo"), b.get("used_by"))), None)


def _overlaps(b: dict, held: list, repo: str, begins: datetime, ends: datetime, atoms: set, now: datetime) -> bool:
    """B is another repo's plan for one of ATOMS in [BEGINS, ENDS). One in use lasts as long as its run holds the lease."""
    if b.get("repo") == repo or not valid_hold(b.get("max_hold_s")) or not _parts(b) & atoms:
        return False
    at = _begins(b)
    until = at + timedelta(seconds=b["max_hold_s"])
    if b.get("used_by"):
        holder = _holder_of(b, held)
        if holder is None or not (holder["resources"] is None or atoms & set(holder["resources"])):
            return False
        until = rls.parse_ts(holder["expected_release_at"]) or until
    elif not _live(b, now):
        return False
    return at < ends and begins < until


def grant(lease_dir: str, *, repo: str, max_hold_s: int, reason: str, atoms: list, begins: datetime | None = None,
          valid_for_s: int = DEFAULT_VALID_S, run_id: str | None = None, now: datetime | None = None) -> dict:
    """A booking of ATOMS from BEGINS (now; from its acquire when RUN_ID holds the lease). The asks it answers (same repo,
    the run when named, nothing outside ATOMS) go away. ValueError on anything it cannot honour."""
    if not isinstance(repo, str) or not _REPO.fullmatch(repo):
        raise ValueError("repo must be owner/name")
    if run_id is not None and (not isinstance(run_id, str) or not _RUN_ID.fullmatch(run_id)):
        raise ValueError("run_id must be a GitHub run id")
    if not valid_hold(max_hold_s):
        raise ValueError(f"max_hold_s must be an integer {MIN_HOLD_S}..{MAX_HOLD_S}")
    if not valid_reason(reason):
        raise ValueError(f"reason must be one printable line of at most {REASON_MAX} characters")
    if isinstance(valid_for_s, bool) or not isinstance(valid_for_s, int) or not 60 <= valid_for_s <= MAX_VALID_S:
        raise ValueError(f"valid_for_s must be an integer 60..{MAX_VALID_S}")
    if not atoms:
        raise ValueError("a booking names the parts of the rig it is for")
    now = now or _utcnow()
    held = _held(lease_dir, now)
    goes_on = next((h for h in held if same_project(h["repo"], repo) and h["run_id"] == run_id), None) if run_id and begins is None else None
    if goes_on is not None:
        begins = rls.parse_ts(goes_on["acquired_at"])
    elif begins is not None and (now - begins).total_seconds() > TYPED_S:
        raise ValueError(f"it begins in the past: {rls.format_ts(begins)}")
    else:
        begins = max(begins or now, now)
    if (begins - now).total_seconds() > MAX_AHEAD_S:
        raise ValueError(f"it begins more than {MAX_AHEAD_S // 86400} days ahead")
    booking = {"id": secrets.token_hex(4), "repo": repo, "run_id": run_id, "resources": sorted(atoms), "from": rls.format_ts(begins),
               "max_hold_s": max_hold_s, "reason": reason, "granted_at": rls.format_ts(now),
               "expires_at": rls.format_ts(begins + timedelta(seconds=valid_for_s)), "used_by": None}
    path = bookings_path(lease_dir)
    with rsc.locked(path):
        data = _prune(_load(lease_dir), now)
        ends = begins + timedelta(seconds=max_hold_s)
        if taken := next((b for b in data["bookings"] if _overlaps(b, held, repo, begins, ends, set(atoms), now)), None):
            raise ValueError(f"{taken['repo']} has it from {taken['from']} for {taken['max_hold_s'] // 60} min "
                             f"(booking {taken.get('id')}: {taken.get('reason')})")
        data["bookings"].append(booking)
        data["asks"] = [a for a in data["asks"]
                        if not (a.get("repo") == repo and (run_id is None or a.get("run_id") == run_id)
                                and isinstance(a.get("max_hold_s"), int) and a["max_hold_s"] <= max_hold_s
                                and covers(booking, a.get("resources")))]
        _save(lease_dir, data)
    return booking


def revoke(lease_dir: str, booking_id: str, now: datetime | None = None) -> bool:
    path = bookings_path(lease_dir)
    with rsc.locked(path):
        data = _prune(_load(lease_dir), now or _utcnow())
        keep = [b for b in data["bookings"] if b.get("id") != booking_id]
        found = len(keep) != len(data["bookings"])
        data["bookings"] = keep
        _save(lease_dir, data)
    return found


def view(lease_dir: str, now: datetime | None = None) -> dict:
    """{bookings: those under which somebody may hold the rig, asks: the recent ones} for GET /rig-lease.json. Never raises on a
    broken file (read as empty, one stderr line)."""
    return _prune(_load(lease_dir), now or _utcnow())


def plan(lease_dir: str, atoms, holders: list, now: datetime | None = None) -> list:
    """What is still to come on a venue's ATOMS, the earliest first: {repo, reason, from, until, resources}. HOLDERS: the
    lease's own list. One in use is a holder and stands there; one whose hours are over is no plan, it only may still be used."""
    now, out = now or _utcnow(), []
    for b in view(lease_dir, now)["bookings"]:
        parts = _parts(b) & set(atoms)
        if not parts or b.get("used_by") or not _live(b, now):
            continue
        begins = _begins(b)
        until = begins + timedelta(seconds=b["max_hold_s"])
        # who takes the lease through lib/rig-lease.sh binds no booking
        there = any(same_project(h["repo"], b.get("repo")) and b.get("run_id") in (None, "", h["run_id"])
                    and (h["resources"] is None or parts & set(h["resources"])) for h in holders)
        if until <= now or (begins <= now and there):
            continue
        out.append({"repo": b.get("repo"), "reason": b.get("reason"), "from": b["from"], "until": rls.format_ts(until),
                    "resources": sorted(parts)})
    return sorted(out, key=lambda p: p["from"])


def _ours() -> bool:
    """This account is the one the rig tools are installed by: a stop for who grants by habit, no lock."""
    try:
        return os.stat(os.environ.get("RIG_LIVE_ROOT") or LIVE_ROOT).st_uid == os.geteuid()
    except OSError:
        return False


def _local(text: str) -> datetime:
    return datetime.strptime(text, "%Y-%m-%d %H:%M").replace(tzinfo=ZoneInfo(WINDOW_TZ)).astimezone(timezone.utc)


def _default_lease_dir() -> str:
    return os.environ.get("RIG_LEASE_DIR", "") or "/var/lib/rig-lease/lock"


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description="the bookings of the rig: who, which part, from when, how long")
    sub = parser.add_subparsers(dest="cmd", required=True)
    for name in ("grant", "revoke", "list"):
        p = sub.add_parser(name)
        p.add_argument("--lease-dir", default=_default_lease_dir())
    g = sub.choices["grant"]
    g.add_argument("--repo", required=True)
    g.add_argument("--resources", required=True, help="atoms or groups of rig-lease-resources.txt, comma-joined")
    g.add_argument("--from", dest="begins", help="local time, YYYY-MM-DD HH:MM; now when left out")
    g.add_argument("--max-hold-s", type=int, required=True)
    g.add_argument("--reason", required=True)
    g.add_argument("--run-id")
    g.add_argument("--valid-for-s", type=int, default=DEFAULT_VALID_S)
    sub.choices["revoke"].add_argument("booking_id")
    args = parser.parse_args(argv)
    if args.cmd != "list" and not _ours():
        print(f"rig_lease_booking.py: refused: {ALLOTS} allots the rig. Ask its session on the peer channel: which part, from "
              "when, how long, the ticket.", file=sys.stderr)
        return 2
    if args.cmd == "grant":
        try:
            booking = grant(args.lease_dir, repo=args.repo, max_hold_s=args.max_hold_s, reason=args.reason,
                            atoms=rlr.resolve(rlr.split_names(args.resources), rlr.load_table()),
                            begins=_local(args.begins) if args.begins else None,
                            valid_for_s=args.valid_for_s, run_id=args.run_id)
        except rlr.UnknownResources as exc:
            print(f"rig_lease_booking.py: refused: no part of the rig: {', '.join(exc.names)}", file=sys.stderr)
            return 2
        except (ValueError, rlr.TableError, rls.LeaseUnread) as exc:
            print(f"rig_lease_booking.py: refused: {exc}", file=sys.stderr)
            return 2
        print(json.dumps(booking))
        return 0
    if args.cmd == "revoke":
        if not revoke(args.lease_dir, args.booking_id):
            print(f"rig_lease_booking.py: no live booking {args.booking_id}", file=sys.stderr)
            return 1
        return 0
    print(json.dumps(view(args.lease_dir)))
    return 0


if __name__ == "__main__":
    sys.exit(main())
