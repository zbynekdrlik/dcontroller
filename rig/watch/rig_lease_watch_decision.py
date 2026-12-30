#!/usr/bin/env python3
"""dcontroller#259 -- what rig_lease_watch.py reports of one GET /rig-lease.json answer, to whom, and when. Pure: the
answer, the state and the time go in; the new reports, the journal's lines and the owner's line come out.

  - A hold past its declared time. `holders` lists every holder of the lease, the whole rig's (`resources` null)
    and each scoped one, each with its own `overdue` (rig_lease_state.holder_keys: held past its own
    `expected_release_at`). A holder that declared no hold (`declared_hold_s` null) rolls that time forward with
    every beat: it gave no end, and is past that time only because its beats stopped. The top-level keys repeat one of these
    holders and a `resources` entry names the covering one without an `overdue`, so neither is asked. Only an
    answer without `holders` (the server could not read its resource table) is told by its top-level keys.
  - A hold nobody gave (#447): longer than its project may hold the rig without asking, with no booking of it for these parts
    and that long. The HTTP routes refuse such a one; the shared client (lib/rig-lease.sh), which mediabox's scripts use,
    asks nobody. dcontroller's own holds, its tests, are not judged. One found given stays so, because the booking may
    expire before the hold ends; an extend is judged anew.
  - A new ask: a refused acquire or extend (rig_lease_booking.record_ask). A run that keeps asking moves its
    ask's `at`, so an ask is its repo, run, kind and length.

A hold is its repo, run and `acquired_at` (an extend keeps that), so once a session took its report it is never
reported again, also when it was extended and is past its time again. What is no longer listed is forgotten.

Who is told (airuleset#1498): of a late hold its own project, then dcontroller, the lease's manager, then the owner; of an
ask and of a hold nobody gave dcontroller alone, which allots the rig (owner 30.12.2026, #445), never the owner.
"""
from __future__ import annotations

import os
import sys
from dataclasses import dataclass

sys.path.insert(0, os.path.dirname(os.path.realpath(__file__)))
import rig_watch_common as common  # noqa: E402  (it puts this release's lease/ on sys.path)
import rig_lease_booking as rlb  # noqa: E402
import rig_lease_state as rls  # noqa: E402

MANAGER = common.US
SLACK_S = 60   # a hold this little longer than given is no other one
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
        length = _long(hold)
        if length is None or not isinstance(doc.get("bookings"), list):
            continue
        booked = max((b["max_hold_s"] for b in _dicts(doc["bookings"]) if _for(b, hold)), default=None)
        report = _not_given(hold, length, booked, _dicts(doc["bookings"]))
        if report.id in taken or (booked or 0) + SLACK_S >= length:
            kept.add(report.id)
        else:
            reports.append(report)
    for ask in _dicts(doc.get("asks")):
        judge(True, "an ask", _ask(ask))
    if not reports and not lines:
        lines.append("the rig is free, nobody asks: nothing to report")
    return Decision(reports, kept, lines)


def owner_line(reports, since: dict, now: int) -> str:
    """The owner's one line: every hold no session took for OWNER_AFTER_S since it was first tried (a hold that was
    in time again meanwhile is tried anew); "" for none."""
    holds = [r.owner for r in reports if r.owner and now - since[r.id] >= OWNER_AFTER_S]
    return (f"Rig je obsadený dlhšie, než bolo povedané, a žiadna relácia to neprevzala: {'; '.join(holds)}. "
            f"Spusti reláciu {MANAGER}, hlásenie jej príde samo.") if holds else ""


def _dicts(value) -> list:
    return [{k: common.plain(x) for k, x in v.items()} for v in value if isinstance(v, dict)] if isinstance(value, list) else []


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
    project = common.project_of(h)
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


def _consent(project: str) -> int:
    return next((s for repo, s in rlb.CEILINGS_S.items() if common.project_of({"repo": repo}) == project), rlb.DEFAULT_CEILING_S)


def _long(h: dict) -> int | None:
    """The length of a hold that somebody has to have given: longer than its project's standing consent. None = no such one."""
    project, since, until = common.project_of(h), rls.parse_ts(h.get("acquired_at")), rls.parse_ts(h.get("expected_release_at"))
    if project in ("", common.US) or since is None or until is None:
        return None
    declared = h.get("declared_hold_s")
    length = declared if isinstance(declared, int) and declared > 0 else int((until - since).total_seconds())
    return length if length > _consent(project) + SLACK_S else None


def _for(b: dict, h: dict) -> bool:
    """Booking B is for hold H, however long: its project, all its parts, its run."""
    run = h.get("run_id")
    return (common.project_of(b) == common.project_of(h) and rlb.valid_hold(b.get("max_hold_s")) and b.get("run_id") in (None, "", run)
            and b.get("used_by") in (None, "", run) and rlb.covers(b, h.get("resources")))


def _not_given(h: dict, length: int, booked: int | None, bookings: list) -> Report:
    run, since, until, project = _run(h), h.get("acquired_at"), h.get("expected_release_at"), common.project_of(h)
    parts = h.get("resources") if isinstance(h.get("resources"), list) else None
    what = ", ".join(map(str, parts)) if parts else "the whole rig"
    repo = next((b.get("repo") for b in bookings if common.project_of(b) == project), None)
    repo = repo or (h["repo"] if "/" in str(h.get("repo")) else f"OWNER/{project}")
    has = "it has no booking for that" if booked is None else f"the longest it has for that is {_minutes(booked)}"
    facts = (f"Rig lease not given: {project} (run {h.get('run_id') or '?'}) holds {what} from {_local(since)} to {_local(until)} "
             f"({_minutes(length)}, local time). Without a booking it may hold it for {_minutes(_consent(project))}; {has}.")
    asks = {MANAGER: "You allot the rig: have it given back in time, or grant the rest (rig_lease_booking.py grant --repo "
                     f"{repo} --run-id {h.get('run_id') or '?'} --resources {','.join(map(str, parts)) if parts else 'all'} --max-hold-s "
                     f"{length} on dev1)."}
    declared = f":{length}" if h.get("declared_hold_s") else ""   # without one its end moves with every beat
    return Report(f"long:{run}:{since}{declared}", f"hold {run} of {what} for {_minutes(length)}, not given",
                  _messages(facts, h, asks, "holders"), None)


def _ask(a: dict) -> Report:
    run, kind, hold_s, at = _run(a), a.get("kind"), a.get("max_hold_s"), a.get("at")
    parts = a.get("resources")
    parts = [str(p) for p in parts] if isinstance(parts, list) else None
    what = ", ".join(parts) if parts else "the whole rig"
    wants = f"extend its hold of {what} to" if kind == "extend" else f"hold {what} for"
    window = a.get("window")
    hours = f", only {window.split()[0]}" if isinstance(window, str) and window.strip() else ""
    facts = (f"Rig lease ask: {common.project_of(a) or 'an unknown project'} (run {a.get('run_id') or '?'}) wants to {wants} "
             f"{_minutes(hold_s)} (refused {_local(at)} local time; without a booking it may hold it for "
             f"{_minutes(a.get('ceiling_s'))}{hours}).")
    own = f" --run-id {a.get('run_id') or '?'}" if kind == "extend" else ""   # it counts from that run's acquire
    # The repository as the ask says it: a booking is compared with that, not with the project's name of today (#427).
    asks = {MANAGER: f"You allot the rig: answer that project with its hours (rig_lease_booking.py grant --repo {a.get('repo') or '?'}"
                     f"{own} --resources {','.join(parts) if parts else 'all'} --max-hold-s {hold_s} on dev1) or say why not "
                     "now and when."}
    return Report(f"ask:{run}:{kind}:{hold_s}", f"ask {run} to {kind} {what} {hold_s} s at {at}",
                  _messages(facts, a, asks, "asks"), None)


def _messages(facts: str, entry: dict, asks: dict, where: str) -> tuple:
    """ASKS is {receiver: what it should do}."""
    reason = f'Its reason: "{entry["reason"]}".' if entry.get("reason") else "It gave no reason."
    look = f"Look at `{where}` in http://dev1:8890/rig-lease.json (the rig server)."
    return tuple((to, f"{facts} {reason} {do} {look}") for to, do in asks.items())


def _minutes(seconds) -> str:
    return f"{abs(seconds) // 60} min" if isinstance(seconds, int) else "? min"


def _local(ts) -> str:
    """A served UTC time as local day and time, `?` when it does not read."""
    t = rls.parse_ts(ts)
    return "?" if t is None else common.local(t)
