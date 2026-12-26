#!/usr/bin/env python3
"""dcontroller#386 -- what the rig's projects are told of the venues' events, in which words and when. Pure: no clock, no
file, no network; rig_event_watch.py reads the plans and sends.

Of each venue's plan (`GET /api/events`) every project is told once:
  a change    a day of the next AHEAD_D days that got an event of its own, another time or none, or whose weekly plan
              changed, once it has stood SETTLE_S (three clicks are one message). A day of the weekly plan that only
              comes nearer is no change.
  the stop    LEAD_S before an event starts: from when to when nobody develops on the rig or installs a new version.
              A change told so late says it itself.
  the end     once an event ran and `stop` is false again (the plan says stop while the production still runs).
What nobody took in time is dropped: a change and a stop at the event's end, an end after OVER_S."""
from __future__ import annotations

from dataclasses import asdict, dataclass, field
from datetime import date, datetime
from zoneinfo import ZoneInfo

AHEAD_D = 14
SETTLE_S = 120
LEAD_S = 12 * 3600
OVER_S = 2 * 3600
RETRY_S = 600  # a project whose session did not take it is asked again after this long
RULE = "no development on the rig and no new version"


@dataclass
class Thing:
    id: str
    line: str
    until: int                                 # told no more from then on
    told: list = field(default_factory=list)   # the projects that took it


@dataclass
class Venue:
    seen: dict = field(default_factory=dict)      # day -> its events in words, as told or taken as known
    pending: dict = field(default_factory=dict)   # day -> [its new words, since when they stand]
    stopped: str = ""                             # what stops the work now, in words; "" when nothing does


@dataclass
class State:
    venues: dict = field(default_factory=dict)
    things: list = field(default_factory=list)
    tried: dict = field(default_factory=dict)     # project -> when it did not take a message


def restore(raw: dict) -> State:
    """Raises KeyError, TypeError or AttributeError when RAW is no state of this watch."""
    venues = {str(n): Venue(dict(v["seen"]), {d: [str(p[0]), int(p[1])] for d, p in v["pending"].items()},
                            str(v["stopped"])) for n, v in raw["venues"].items()}
    things = [Thing(str(t["id"]), str(t["line"]), int(t["until"]), [str(p) for p in t["told"]]) for t in raw["things"]]
    return State(venues, things, {str(p): int(t) for p, t in raw["tried"].items()})


def stored(s: State) -> dict:
    return asdict(s)


def words(events: list) -> str:
    """A day's events: `08:00–13:00 Sunday service`."""
    each = (f"{e['from']}–{e['to']} {e.get('name') or ''}".strip() for e in events)
    return ", ".join(each) or "no event"


def day_words(day: str) -> str:
    d = date.fromisoformat(day)
    return f"{d:%a} {d.day}.{d.month}.{d.year}"


def look(name: str, s: State, doc: dict, now: int) -> str:
    """One answer of a venue's plan into the state; -> the journal's line. Raises KeyError, TypeError, ValueError or
    AttributeError when DOC is no plan, before the state is touched."""
    days = {d["day"]: (words(d["events"]), bool(d["own"]), max((int(e["end"]) for e in d["events"]), default=0))
            for d in doc["upcoming"]}
    starts = [(int(e["start"]), int(e["end"]), d["day"], words([e])) for d in doc["upcoming"] for e in d["events"]]
    today = datetime.fromtimestamp(now, ZoneInfo("Europe/Bratislava")).date()
    stop, running = doc["stop"] is True, doc["running"]
    runs = f"{day_words(running['day'])} {words([running])}" if running else "a production"
    v = s.venues.setdefault(name, Venue())
    here = name.upper()
    ahead = {day for day in {*days, *v.seen} if 0 <= (date.fromisoformat(day) - today).days < AHEAD_D}
    v.seen = {day: w for day, w in v.seen.items() if day in ahead}
    v.pending = {day: p for day, p in v.pending.items() if day in ahead}
    changed = []
    for day in sorted(ahead):
        new, own, end = days.get(day, ("no event", False, 0))
        old = v.seen.get(day)
        if old is None and not own:
            v.seen[day] = new
        elif new == old:
            v.pending.pop(day, None)
        elif v.pending.get(day, [None])[0] != new:
            v.pending[day] = [new, now]
        elif now - v.pending[day][1] >= SETTLE_S:
            del v.pending[day]
            v.seen[day] = new
            changed.append(day)
            was = f", it was {old}" if old else ""
            line = f"{here}, {day_words(day)}: the plan changed to {new}{was}."
            if new != "no event":
                line += f" In that time {RULE}."
            # An earlier change of that day nobody needs any more.
            s.things = [t for t in s.things if not t.id.startswith(f"change {name} {day} ")]
            _add(s, Thing(f"change {name} {day} {now}", line,
                          end or now + ((date.fromisoformat(day) - today).days + 1) * 86400))
    s.things = [t for t in s.things if not t.id.startswith(f"stop {name} ")
                or t.id in {f"stop {name} {start}" for start, *_ in starts}]
    for start, end, day, w in starts:
        thing = Thing(f"stop {name} {start}", f"{here}, {day_words(day)} {w}: from its start to its end {RULE}. Finish "
                      "and check before it, or go on after it.", end)
        if start - LEAD_S <= now < end and day not in v.pending:
            if day in changed or any(t.id.startswith(f"change {name} {day} ") for t in s.things):
                thing.told = ["*"]  # the change says it
            _add(s, thing)
    if stop:
        v.stopped = v.stopped or runs
    elif v.stopped:
        _add(s, Thing(f"over {name} {now}", f"{here}: the event is over ({v.stopped}). Work on the rig may go on.",
                      now + OVER_S))
        v.stopped = ""
    return f"{name}: {'stop: ' + runs if stop else 'no event now'}; {len(starts)} ahead; pending {len(v.pending)}"


def _add(s: State, thing: Thing) -> None:
    if all(t.id != thing.id for t in s.things):
        s.things.append(thing)


def due(s: State, projects: list, now: int) -> dict:
    """{project: the things it has not been told}, without those that did not take one within RETRY_S."""
    out = {}
    for p in projects:
        if now - s.tried.get(p, 0) < RETRY_S:
            continue
        if left := [t for t in s.things if now < t.until and p not in t.told and "*" not in t.told]:
            out[p] = left
    return out


def taken(s: State, project: str, things: list) -> None:
    s.tried.pop(project, None)
    for t in things:
        t.told.append(project)


def forget(s: State, projects: list, now: int) -> list:
    """Drop what is past its time; -> the lines of what some project never took. One told to all stays until then, so
    that it is not told again."""
    lines = []
    for t in s.things:
        missed = [] if "*" in t.told else [p for p in projects if p not in t.told]
        if now >= t.until and missed:
            lines.append(f"{t.id} was never taken by {', '.join(missed)}")
    s.things = [t for t in s.things if now < t.until]
    s.tried = {p: at for p, at in s.tried.items() if now - at < RETRY_S}
    return lines


def message(things: list, links: list) -> str:
    lines = "\n".join(f"- {t.line}" for t in things)
    return (f"The rig's events, from dcontroller's plan (the owner's order, 26.12.2026: during an event {RULE}):\n"
            f"{lines}\nThe plan any time, `stop` says whether an event runs: {' ; '.join(links)}. "
            "What breaks in an event is repaired through dcontroller. No answer is needed.")
