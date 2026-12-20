#!/usr/bin/env python3
"""dcontroller#259 -- what rig_lease_watch.py reports of one GET /rig-lease.json answer. Pure: the answer and
what was reported before go in, the new reports and the journal's lines come out.

  - A hold past its declared time. `holders` lists every holder of the lease, the whole rig's (`resources` null)
    and each scoped one, each with its own `overdue` (rig_lease_state.holder_keys: held past its own
    `expected_release_at`). A holder that declared no hold (`declared_hold_s` null) rolls that time forward with
    every beat: it gave no end, and is past that time only because its beats stopped. The top-level keys repeat one of these
    holders and a `resources` entry names the covering one without an `overdue`, so neither is asked. Only an
    answer without `holders` (the server could not read its resource table) is told by its top-level keys.
  - A new ask: a refused acquire or extend (rig_lease_booking.record_ask). A run that keeps asking moves its
    ask's `at`, so an ask is its repo, run, kind and length; its first `at` goes into the dedup key only.

A hold is its repo, run and `acquired_at` (an extend keeps that), so it is reported once, also when it was extended
and is past its time again. What is no longer listed is forgotten.
"""
from __future__ import annotations

import os
import sys
from dataclasses import dataclass
from zoneinfo import ZoneInfo

sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(os.path.realpath(__file__))), "lease"))
import rig_lease_booking as rlb  # noqa: E402
import rig_lease_state as rls  # noqa: E402


@dataclass(frozen=True)
class Report:
    id: str         # what it is about: remembered once it was handed over
    dedup_key: str  # airuleset's: the same key is sent once, also when that send failed
    text: str       # the message, plain Slovak
    line: str       # the same thing in the journal


@dataclass(frozen=True)
class Decision:
    reports: list  # the new ones, to hand over
    kept: set      # the ids reported before and still listed
    lines: list    # a journal line for everything that needs no message


def decide(doc, reported) -> Decision:
    """ValueError when DOC is no lease answer: the caller says so, it never reads as a free rig."""
    if not isinstance(doc, dict) or doc.get("schema") != rls.SCHEMA_VERSION or not isinstance(doc.get("held"), bool):
        raise ValueError("no rig lease answer (schema and held)")
    reports, kept, lines = [], set(), []

    def judge(due: bool, word: str, report: Report) -> None:
        if report.id in reported:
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


def _dicts(value) -> list:
    return [v for v in value if isinstance(v, dict)] if isinstance(value, list) else []


def _holds(doc: dict) -> list:
    if isinstance(doc.get("holders"), list):
        return _dicts(doc["holders"])
    if not doc["held"]:
        return []
    top = doc.get("holder") if isinstance(doc.get("holder"), dict) else {}
    return [dict(top, resources=None, **{k: doc.get(k) for k in ("overdue", "stale", "reason", "declared_hold_s")})]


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
    if h.get("declared_hold_s"):
        gone = " Už sa neozýva." if h.get("stale") is True else ""
        holds = (f"drží {parts or 'celý rig'} dlhšie, než povedal: od {_local(since)}, mal skončiť "
                 f"{_local(until)}.{gone}")
    else:
        holds = f"drží {parts or 'celý rig'} od {_local(since)}, koniec neudal a už sa neozýva."
    return Report(
        id=f"hold:{run}:{since}",
        dedup_key=f"rig-lease-overdue:{run}:{since}",
        text=f"Rig: {_who(h)} {holds} {_reason(h)}",
        line=f"hold {run} of {parts or 'the whole rig'} since {since} until {until}")


def _ask(a: dict) -> Report:
    run, kind, hold_s, at = _run(a), a.get("kind"), a.get("max_hold_s"), a.get("at")
    wants = "predĺžiť držanie rigu na" if kind == "extend" else "držať rig"
    window = a.get("window")
    hours = f", len {window.split()[0]}" if isinstance(window, str) and window.strip() else ""
    return Report(
        id=f"ask:{run}:{kind}:{hold_s}",
        dedup_key=f"rig-lease-ask:{run}:{kind}:{hold_s}:{at}",
        text=f"Žiadosť o rig ({_local(at)}): {_who(a)} chce {wants} {_minutes(hold_s)}, bez súhlasu smie "
             f"{_minutes(a.get('ceiling_s'))}{hours}. {_reason(a)}",
        line=f"ask {run} to {kind} {hold_s} s at {at}")


def _who(entry: dict) -> str:
    return str(entry.get("repo") or "neznámy držiteľ").rsplit("/", 1)[-1]


def _reason(entry: dict) -> str:
    return f"Dôvod: {entry['reason']}" if entry.get("reason") else "Dôvod nepovedal."


def _minutes(seconds) -> str:
    return f"{round(seconds / 60)} min" if isinstance(seconds, int) else "? min"


def _local(ts) -> str:
    """A served UTC time as local day and time, `?` when it does not read."""
    t = rls.parse_ts(ts)
    if t is None:
        return "?"
    t = t.astimezone(ZoneInfo(rlb.WINDOW_TZ))
    return f"{t.day}.{t.month}. {t:%H:%M}"
