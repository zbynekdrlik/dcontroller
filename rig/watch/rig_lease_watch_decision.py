#!/usr/bin/env python3
"""dcontroller#259 -- what rig_lease_watch.py reports of one GET /rig-lease.json answer, to whom, and when. Pure: the
answer, the state and the time go in; the new reports, the journal's lines and the owner's line come out.

  - A hold past its declared time. `holders` lists every holder of the lease, the whole rig's (`resources` null)
    and each scoped one, each with its own `overdue` (rig_lease_state.holder_keys: held past its own
    `expected_release_at`). A holder that declared no hold (`declared_hold_s` null) rolls that time forward with
    every beat: it gave no end, and is past that time only because its beats stopped. The top-level keys repeat one of these
    holders and a `resources` entry names the covering one without an `overdue`, so neither is asked. Only an
    answer without `holders` (the server could not read its resource table) is told by its top-level keys.
  - A new ask: a refused acquire or extend (rig_lease_booking.record_ask). A run that keeps asking moves its
    ask's `at`, so an ask is its repo, run, kind and length.

A hold is its repo, run and `acquired_at` (an extend keeps that), so once a session took its report it is never
reported again, also when it was extended and is past its time again. What is no longer listed is forgotten.

Who is told (airuleset#1498): of a hold its own project, then dcontroller, the lease's manager, then the owner; of an
ask camera-box, which grants the bookings, then dcontroller, never the owner.
"""
from __future__ import annotations

import os
import sys
from dataclasses import dataclass
from zoneinfo import ZoneInfo

sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(os.path.realpath(__file__))), "lease"))
import rig_lease_booking as rlb  # noqa: E402
import rig_lease_state as rls  # noqa: E402

MANAGER, GRANTER = "dcontroller", "camera-box"
# A session takes 6 messages in 10 minutes from dcontroller, its own session's included (airuleset's
# peer_policy.py). A try counts even when it failed: a hung session has taken the text and never says so.
TRIES, TRIES_WINDOW_S = 3, 600
OWNER_AFTER_S = 1800


@dataclass(frozen=True)
class Report:
    id: str            # what it is about: remembered once a session took it
    line: str          # the same thing in the journal
    messages: tuple    # ((receiver, its text), ...) in the order they are asked
    owner: str | None  # the hold in the owner's line (Slovak); None: never the owner's


@dataclass(frozen=True)
class Decision:
    reports: list  # what no session took yet
    kept: set      # the ids taken before and still listed
    lines: list    # a journal line for everything that needs no message


def decide(doc, taken) -> Decision:
    """ValueError when DOC is no lease answer: the caller says so, it never reads as a free rig."""
    if not isinstance(doc, dict) or doc.get("schema") != rls.SCHEMA_VERSION or not isinstance(doc.get("held"), bool):
        raise ValueError("no rig lease answer (schema and held)")
    reports, kept, lines = [], set(), []

    def judge(due: bool, word: str, report: Report) -> None:
        if report.id in taken:
            kept.add(report.id)
            lines.append(f"{report.line}: {word}, reported before")
        elif due:
            reports.append(report)
        else:
            lines.append(f"{report.line}: {word}")

    for hold in _holds(doc):
        judge(hold.get("overdue") is True, _word(hold), _hold(hold))
    for ask in _dicts(doc.get("asks")):
        judge(True, "an ask", _ask(ask))
    if not reports and not lines:
        lines.append("the rig is free, nobody asks: nothing to report")
    return Decision(reports, kept, lines)


def recent(tries, now: int) -> list:
    """The times in TRIES that still count."""
    return [t for t in tries if now - TRIES_WINDOW_S < t <= now]


def may_try(tries, now: int) -> bool:
    return len(recent(tries, now)) < TRIES


def owner_line(reports, since: dict, now: int) -> str:
    """The owner's one line: every hold no session took for OWNER_AFTER_S since it was first tried (a hold that was
    in time again meanwhile is tried anew); "" for none."""
    holds = [r.owner for r in reports if r.owner and now - since[r.id] >= OWNER_AFTER_S]
    return (f"Rig je obsadený dlhšie, než bolo povedané, a žiadna relácia to neprevzala: {'; '.join(holds)}. "
            f"Spusti reláciu {MANAGER}, hlásenie jej príde samo.") if holds else ""


def _plain(value):
    """A holder's words as one short printable line: they go into a command's arguments and the journal."""
    if isinstance(value, list):
        return [_plain(v) for v in value]
    if not isinstance(value, str):
        return value
    return "".join(c if c.isprintable() else " " for c in value[:rlb.REASON_MAX])


def _dicts(value) -> list:
    return [{k: _plain(x) for k, x in v.items()} for v in value if isinstance(v, dict)] if isinstance(value, list) else []


def _holds(doc: dict) -> list:
    if isinstance(doc.get("holders"), list):
        return _dicts(doc["holders"])
    if not doc["held"]:
        return []
    top = doc.get("holder") if isinstance(doc.get("holder"), dict) else {}
    own = ("overdue", "stale", "reason", "declared_hold_s", "ttl_s", "heartbeat_age_s")
    return _dicts([dict(top, resources=None, **{k: doc.get(k) for k in own})])


def _run(entry: dict) -> str:
    return f"{entry.get('repo') or '?'}#{entry.get('run_id') or '?'}"


def _word(h: dict) -> str:
    """How a hold stands, in the journal."""
    if rls.parse_ts(h.get("expected_release_at")) is None:
        return "its end is not known"
    if not h.get("declared_hold_s"):
        return "its beats stopped" if h.get("overdue") is True else "no end given"
    return "past its time" if h.get("overdue") is True else "in time"


def _hold(h: dict) -> Report:
    run, since, until = _run(h), h.get("acquired_at"), h.get("expected_release_at")
    parts = h.get("resources")
    parts = ", ".join(map(str, parts)) if isinstance(parts, list) else None
    project = _project(h)
    facts = (f"Rig lease overdue: {project or 'an unknown holder'} (run {h.get('run_id') or '?'}) holds "
             f"{parts or 'the whole rig'} since {_local(since)} (local time)")
    owner = f"{project or 'neznámy držiteľ'} drží {parts or 'celý rig'} od {_local(since)}, koniec "
    if h.get("declared_hold_s"):
        facts += f", {_minutes(h.get('ttl_s'))} past the end it declared ({_local(until)})."
        facts += " It no longer beats." if h.get("stale") is True else ""
        owner += f"mal byť {_local(until)}"
    else:
        facts += f". It declared no end and no longer beats (last {_minutes(h.get('heartbeat_age_s'))} ago)."
        owner += "neudal a už sa neozýva"
    asks = {MANAGER: "You get this because it reached no session of the holder: please find out whether that run still "
                     "works, and have the lease released or extended."}
    if project:
        asks = {project: "Please release it now, or extend it if that run still needs the rig: it keeps every other "
                         "job off these machines.", **{k: v for k, v in asks.items() if k != project}}
    return Report(f"hold:{run}:{since}", f"hold {run} of {parts or 'the whole rig'} since {since} until {until}",
                  _messages(facts, h, asks, "holders"), owner)


def _ask(a: dict) -> Report:
    run, kind, hold_s, at = _run(a), a.get("kind"), a.get("max_hold_s"), a.get("at")
    wants = "extend its hold of the rig to" if kind == "extend" else "hold the rig for"
    window = a.get("window")
    hours = f", only {window.split()[0]}" if isinstance(window, str) and window.strip() else ""
    facts = (f"Rig lease ask: {_project(a) or 'an unknown project'} (run {a.get('run_id') or '?'}) wants to {wants} "
             f"{_minutes(hold_s)} (refused {_local(at)} local time; without a booking it may hold it for "
             f"{_minutes(a.get('ceiling_s'))}{hours}).")
    asks = {GRANTER: "Please answer it: grant a booking (rig_lease_booking.py grant on dev1) or refuse it.",
            MANAGER: f"You get this because it reached no session of {GRANTER}, which grants the bookings: please see that "
                     "the ask gets an answer."}
    return Report(f"ask:{run}:{kind}:{hold_s}", f"ask {run} to {kind} {hold_s} s at {at}",
                  _messages(facts, a, asks, "asks"), None)


def _messages(facts: str, entry: dict, asks: dict, where: str) -> tuple:
    """ASKS is {receiver: what it should do}."""
    reason = f'Its reason: "{entry["reason"]}".' if entry.get("reason") else "It gave no reason."
    look = f"Look at `{where}` in http://dev1:8890/rig-lease.json (the rig server)."
    return tuple((to, f"{facts} {reason} {do} {look}") for to, do in asks.items())


def _project(entry: dict) -> str:
    """The peer channel's name of the project behind ENTRY's repo (the same as the repo's), "" when it names none."""
    return str(entry.get("repo") or "").rsplit("/", 1)[-1].strip()


def _minutes(seconds) -> str:
    return f"{abs(seconds) // 60} min" if isinstance(seconds, int) else "? min"


def _local(ts) -> str:
    """A served UTC time as local day and time, `?` when it does not read."""
    t = rls.parse_ts(ts)
    if t is None:
        return "?"
    t = t.astimezone(ZoneInfo(rlb.WINDOW_TZ))
    return f"{t.day}.{t.month}. {t:%H:%M}"
