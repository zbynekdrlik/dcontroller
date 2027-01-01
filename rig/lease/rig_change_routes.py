#!/usr/bin/env python3
"""dcontroller#478 -- a computer of a venue that updates itself holds itself for some minutes, in the ordinary lease: so
no test and no project starts while it restarts a program. Its updater asks the venue's dcontroller (docs/may-change.md),
which knows the plan of events; that box asks here, with the token it starts the rig test with:

  POST /rig-change/take  {venue, part, computer, minutes, who, reason}  with `Authorization: Bearer <token>`
       200 {lease, until}   `part` is held for `who` until then (RFC 3339), or until it is given back. Nobody beats for
                            it: its beat is the take itself and it is stale when its minutes are over, so it ends by
                            itself also when the computer died
       409 {error}          somebody holds the part, or waits for it in the line; the asker keeps no place there
       400 {error}          a venue rig/facts/venues.toml does not name, a part that is none of its, minutes not a whole
                            1..15 (the hold nobody has to ask for, rig_lease_booking.DEFAULT_CEILING_S), a wrong word
       401 {error}          no or a wrong bearer token
       503 {error}          the lease or the venues cannot be read
  POST /rig-change/give  {lease}   200 {given}: false when it was over already; 400 for a hold not taken here

The lock is the lease's own (rig_lease_write.acquire and release); the hold stands in every list of it as the job
`change <computer>`.
"""
from __future__ import annotations

import re
import secrets
import sys
from datetime import datetime, timezone

import rig_lease_holders as rlho
import rig_lease_resources as rlr
import rig_lease_state as rls
import rig_lease_write as rlw

TAKE_PATH = "/rig-change/take"
GIVE_PATH = "/rig-change/give"
PATHS = (TAKE_PATH, GIVE_PATH)
MAX_BODY = 4096
MINUTES = range(1, 16)
RUN = "change-"  # what the run id of every hold taken here begins with
_COMPUTER = re.compile(r"[a-z0-9][a-z0-9-]{0,39}", re.ASCII)


def _bad(why: str) -> rlw.Reply:
    return rlw.Reply(400, {"error": why})


def _asked(body: dict, venues: dict) -> tuple:
    """-> (part, computer, minutes) of a take; raises its 400."""
    venue = body.get("venue")
    if not isinstance(venue, str) or venue not in venues:
        raise _bad(f"venue must be one of: {', '.join(sorted(venues))}")
    parts = rlr.resolve(rlr.split_names(venues[venue]["lease"]), rlr.load_table())
    if body.get("part") not in parts:
        raise _bad(f"part must be one of {venue}'s: {', '.join(parts)}")
    computer = body.get("computer")
    if not isinstance(computer, str) or not _COMPUTER.fullmatch(computer):
        raise _bad("computer must be its name in lower case")
    minutes = body.get("minutes")
    if isinstance(minutes, bool) or not isinstance(minutes, int) or minutes not in MINUTES:
        raise _bad(f"minutes must be a whole number from {MINUTES.start} to {MINUTES.stop - 1}")
    return body["part"], computer, minutes


def _in_the_way(part: str, refused: dict, lease_dir: str, stale_secs: int) -> str:
    """Who has or waits for PART, in words."""
    if refused.get("queued"):
        return f"{refused['queued'].get('repo')} waits for it"
    holders = rls.lease_view(lease_dir, datetime.now(timezone.utc), stale_secs)["holders"]
    held = [h for h in holders if not h["stale"] and (h["resources"] is None or part in h["resources"])]
    if not held:
        return "held by somebody"
    return f"held by {held[0]['repo']}" + (f": {held[0]['reason']}" if held[0]["reason"] else "")


def _take(body: dict, venues: dict, lease_dir: str, stale_secs: int) -> rlw.Reply:
    part, computer, minutes = _asked(body, venues)
    who, run_id = body.get("who"), f"{RUN}{computer}-{secrets.token_hex(4)}"
    ask = {"repo": who, "run_id": run_id, "run_url": f"https://github.com/{who}", "job": f"change {computer}",
           "max_hold_s": minutes * 60, "reason": body.get("reason"), "resources": [part]}
    done = rlw.acquire(lease_dir, ask, stale_secs, silent_s=minutes * 60)
    if done.status == 200:
        return rlw.Reply(200, {"lease": done.payload["lease_id"], "until": done.payload["expected_release_at"]}, done.note)
    if done.status == 409:
        rlw.clear_ticket(lease_dir, who, run_id)
        return rlw.Reply(409, {"error": _in_the_way(part, done.payload, lease_dir, stale_secs)}, done.note)
    if done.status == 403:
        return rlw.Reply(409, {"error": f"{who} needs a booking for it now"}, done.note)
    if done.status == 400:
        raise _bad(f"{done.payload.get('field')} is not right")
    return done


def _give(body: dict, lease_dir: str) -> rlw.Reply:
    """Only a hold of _take: the venue's box asks for anybody on its network, so no test's lease goes this way."""
    lease = body.get("lease")
    if not isinstance(lease, str) or not rlho.valid_lease_id(lease):
        raise _bad("lease is not right")
    held = rlho.record_by_lease_id(lease_dir, lease, under_foreign_top=True)
    if held is not None and not str(held.get("run_id", "")).startswith(RUN):
        raise _bad("lease is not a computer's own hold")
    return rlw.Reply(200, {"given": rlw.release(lease_dir, {"lease_id": lease}).payload["released"]})


def handle(path: str, auth_header: str | None, raw: bytes | None, venues, lease_dir: str, stale_secs: int,
           token_file: str) -> rlw.Reply:
    """One POST of PATHS; `venues()` reads the venues' facts. Never raises."""
    try:
        if not rlw.authorized(auth_header, token_file):
            return rlw.Reply(401, {"error": "unauthorized"})
        if raw is None:
            return _bad(f"the body must be a JSON object of at most {MAX_BODY} bytes")
        body = rlw.parse_body(raw)
        if path == TAKE_PATH:
            return _take(body, venues(), lease_dir, stale_secs)
        return _give(body, lease_dir)
    except rlw.Reply as reply:
        return reply
    except Exception as exc:  # noqa: BLE001 - one route's bug is a 503 with its name, never a dropped connection
        print(f"rig-change routes: {path} raised {exc!r}", file=sys.stderr)
        return rlw.Reply(503, {"error": f"the lease could not be asked: {type(exc).__name__}"})
