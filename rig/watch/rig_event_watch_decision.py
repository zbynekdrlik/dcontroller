#!/usr/bin/env python3
"""dcontroller#386 -- what the rig's projects are told of the venues' events, in which words and when. Pure: no clock, no
file, no network; rig_event_watch.py reads the plans and sends.

A venue's `days` are the next AHEAD_D days as the projects know them; everything is told by them, not by the last answer:
  a change    a day whose times are others in the venue's plan (`GET /api/events`) for SETTLE_S: clicks that are taken
              back are told to nobody, several are one message. A day that comes into reach is known by its weekday, so
              only an entry of its own that differs is a change; another name is none.
  the stop    LEAD_S before a day's first event: from when to when the work stops. A change told so late, or up to NEAR_S
              before, says it itself; one told earlier does not, the stop still comes. The times are kept, so a venue
              that is silent then is no reason to tell nobody.
  the end     once the venue has said `stop: true` in an event of the plan and `stop: false` for SETTLE_S since: a
              production that takes longer keeps it back, one outside any event (a trial) tells nobody anything. A venue
              that is silent for OVER_S after the event has no end told: it would come hours or days late. Two venues
              that end together are one message.
What a project did not take in its time is a line in the journal: without a session it does no work either."""
from __future__ import annotations

from dataclasses import asdict, dataclass, field
from datetime import date, datetime, timedelta
from zoneinfo import ZoneInfo

TZ = ZoneInfo("Europe/Bratislava")
AHEAD_D = 14
SETTLE_S = 120
LEAD_S = 12 * 3600
NEAR_S = 4 * 3600
OVER_S = 2 * 3600
FRESH_S = 600      # a venue silent for longer says nothing of now
RETRY_S = 600      # nobody took it
UNSURE_S = 3600    # it may have been taken: a hung session has the text and never says so
UNSURE = ("outcome unknown", "imeout", "bad reply", "no answer within")
RULE = "all development and every new version stop"
NONE = "no event"


@dataclass
class Thing:
    id: str                                    # `<change|stop|over> <venue> <day> ...`
    line: str
    until: int                                 # told no more from then on
    told: list = field(default_factory=list)   # the projects that took it; "*": a change of the day says it
    later: dict = field(default_factory=dict)  # project -> not asked again before then


@dataclass
class Venue:
    days: dict = field(default_factory=dict)      # day -> {times, events: [[start, end, words]]}
    pending: dict = field(default_factory=dict)   # day -> [its other times, since when]
    run: list = field(default_factory=list)       # [words, end] of the event it last said `stop: true` in, its end untold
    read_at: int = 0                              # when the venue last answered
    stop_at: int = 0                              # when it last said `stop: true`
    clear: int = 0                                # since when it says `stop: false`, 0 while it does not


@dataclass
class State:
    venues: dict = field(default_factory=dict)
    things: list = field(default_factory=list)


def restore(raw: dict) -> State:
    """Raises KeyError, TypeError, ValueError or AttributeError when RAW is no state of this watch."""
    venues = {str(n): Venue({str(d): {"times": str(r["times"]), "events": [[int(a), int(z), str(w)] for a, z, w in r["events"]]}
                             for d, r in v["days"].items() if date.fromisoformat(d)},
                            {str(d): [str(times), int(since)] for d, (times, since) in v["pending"].items()},
                            [str(v["run"][0]), int(v["run"][1])] if v["run"] else [], int(v["read_at"]),
                            int(v["stop_at"]), int(v["clear"]))
              for n, v in raw["venues"].items()}
    things = [Thing(str(t["id"]), str(t["line"]), int(t["until"]), [str(p) for p in t["told"]],
                    {str(p): int(at) for p, at in t["later"].items()}) for t in raw["things"]]
    return State(venues, things)


def stored(s: State) -> dict:
    return asdict(s)


def day_words(day: str) -> str:
    d = date.fromisoformat(day)
    return f"{d:%a} {d.day}.{d.month}.{d.year}"


def _record(events: list, spans: list) -> dict:
    """A day's events: their times, which decide, and of each from when to when it is and its words, which are told."""
    times = [f"{e['from']}–{e['to']}" for e in events]
    return {"times": ", ".join(times) or NONE,
            "events": [[a, z, f"{t} {e.get('name') or ''}".strip()] for (a, z), t, e in zip(spans, times, events)]}


def words(record: dict) -> str:
    return ", ".join(w for _, _, w in record["events"]) or NONE


def _weekly(events: list, day: date) -> dict:
    """What DAY has by its weekday's entry."""
    def at(d: date, clock: str) -> int:
        return int(datetime.fromisoformat(f"{d.isoformat()}T{clock}").replace(tzinfo=TZ).timestamp())
    events = sorted(events, key=lambda e: e["from"])  # as the days of the answer are
    return _record(events, [[at(day, e["from"]), at(day + timedelta(days=e["to"] <= e["from"]), e["to"])] for e in events])


def _on(v: Venue, now: int) -> list:
    """The event of the days that is on by its times: [words, end]."""
    return next(([f"{day_words(day)} {w}", end] for day, r in sorted(v.days.items()) for start, end, w in r["events"]
                 if start <= now < end), [])


def look(name: str, s: State, doc: dict, now: int) -> str:
    """One answer of a venue's plan into the state; -> the journal's line. Raises KeyError, TypeError, ValueError or
    AttributeError when DOC is no plan, before the state is touched."""
    plan = {d["day"]: _record(d["events"], [[int(e["start"]), int(e["end"])] for e in d["events"]])
            for d in doc["upcoming"]}
    slots, stop = {p["slot"]: p["events"] for p in doc["plan"]}, doc["stop"] is True
    today = datetime.fromtimestamp(int(doc["now"]), TZ).date()  # the venue's own: its answer begins with that day
    reach = [today + timedelta(days=n) for n in range(AHEAD_D)]
    runs = doc["running"] and (doc["running"]["day"],
                               _record([doc["running"]], [[int(doc["running"]["start"]), int(doc["running"]["end"])]]))
    weekly = {d: _weekly(slots.get(f"{d:%A}".lower(), []), d) for d in reach}
    v = s.venues.setdefault(name, Venue())
    if runs and runs[0] < today.isoformat():  # yesterday's, over midnight: the answer's days no longer have it
        v.days.setdefault(*runs)
    for d in reach:
        day = d.isoformat()
        new, old = plan.get(day) or _record([], []), v.days.setdefault(day, weekly[d])
        ahead = any(end > now for _, end, _ in old["events"] + new["events"])
        if new["times"] == old["times"] or not ahead:
            v.pending.pop(day, None)
            v.days[day] = new
        elif v.pending.get(day, [""])[0] != new["times"]:
            v.pending[day] = [new["times"], now]
        elif now - v.pending[day][1] >= SETTLE_S:
            del v.pending[day]
            v.days[day] = new
            _change(name, s, day, old, new, now)
    v.read_at = now
    if stop:
        v.stop_at, v.clear, v.run = now, 0, _on(v, now) or v.run
    else:
        v.clear = v.clear or now
    return f"{name}: {'stop' if stop else 'no stop'}; {sum(r['times'] != NONE for r in v.days.values())} days with " \
           f"events known; pending {len(v.pending)}"


def _change(name: str, s: State, day: str, old: dict, new: dict, now: int) -> None:
    # What was to be told of the day as it was is told to nobody any more.
    s.things = [t for t in s.things if t.id.split()[:3] not in (["change", name, day], ["stop", name, day])]
    line = f"{name.upper()}, {day_words(day)}: the plan changed to {words(new)}, it was {words(old)}."
    until = max(end for _, end, _ in old["events"] + new["events"])
    if new["events"]:
        line += f" In that time {RULE}."
        lead = min(start for start, _, _ in new["events"]) - LEAD_S
        if now >= lead - NEAR_S:
            s.things.append(Thing(_stop_id(name, day, new), "", until, ["*"]))
        else:
            until = lead  # from then on the stop says it
    s.things.append(Thing(f"change {name} {day} {now}", line, until))


def _stop_id(name: str, day: str, record: dict) -> str:
    return f"stop {name} {day} {record['times']}"


def tell(s: State, venues: list, now: int) -> None:
    """The stops and the ends that are due, of the VENUES answering or not; what is long past goes."""
    s.venues = {name: v for name, v in s.venues.items() if name in venues}
    yesterday = (datetime.fromtimestamp(now, TZ).date() - timedelta(days=1)).isoformat()
    over, ending = [], False
    for name, v in s.venues.items():
        v.days = {d: r for d, r in v.days.items() if d >= yesterday or any(end > now for _, end, _ in r["events"])}
        v.pending = {d: p for d, p in v.pending.items() if d in v.days}
        for day, r in sorted(v.days.items()):
            settling = day in v.pending and now - v.pending[day][1] < 2 * SETTLE_S  # a silent venue settles nothing
            if not r["events"] or settling:
                continue
            first, last = min(a for a, _, _ in r["events"]), max(z for _, z, _ in r["events"])
            stop = _stop_id(name, day, r)
            if first - LEAD_S <= now < last and all(t.id != stop for t in s.things):
                s.things.append(Thing(stop, f"{name.upper()}, {day_words(day)} {words(r)}: in that time {RULE}. Finish "
                                      "and check before it, or go on after it.", last))
        if not v.run or _on(v, now):
            continue
        if now >= max(v.run[1], v.stop_at) + OVER_S:
            v.run = []
        elif v.clear:
            over.append(name)
            ending = ending or now - v.clear < SETTLE_S
    if ending:  # two venues that end together are one message
        return
    ended = [(name, s.venues[name].run[0]) for name in over]
    for name in over:
        s.venues[name].run = []
    still, busy = [], []
    for name, v in s.venues.items():
        says = v.read_at == v.stop_at and now - v.read_at < FRESH_S  # `stop: true`, just now
        if v.run and now < v.run[1]:
            still.append(f"{name.upper()}'s event runs until {datetime.fromtimestamp(v.run[1], TZ):%H:%M}")
        elif v.run and says:
            still.append(f"{name.upper()}'s production still runs")
        elif says:
            busy.append(name.upper())
    for name, was in ended:
        coming = [(start, f"{n.upper()} {day_words(day)} {w}") for n, v in s.venues.items()
                  for day, r in v.days.items() for start, _, w in r["events"] if now < start <= now + LEAD_S]
        then = f"{', '.join(still)}: the stop holds" if still else "Work may go on"
        if busy and not still:
            then += f", but not at {', '.join(busy)}, where a production runs"
        if coming and not still:
            then += f" until the next: {min(coming)[1]}"
        s.things.append(Thing(f"over {name} {now}", f"{name.upper()}: the event is over ({was}). {then}.", now + OVER_S))


def due(s: State, projects: list, now: int) -> dict:
    """{project: the things it has not been told}, without those it is not to be asked about yet."""
    left = {p: [t for t in s.things if t.later.get(p, 0) <= now < t.until and p not in t.told and "*" not in t.told]
            for p in projects}
    return {p: things for p, things in left.items() if things}


def taken(project: str, things: list) -> None:
    for t in things:
        t.told.append(project)
        t.later.pop(project, None)


def refused(project: str, things: list, why: str, now: int) -> None:
    """WHY nobody took THINGS decides when PROJECT is asked about them again; what is new meanwhile does not wait. One
    not asked at all (the shared pace) is no call here."""
    for t in things:
        t.later[project] = now + (UNSURE_S if any(word in why for word in UNSURE) else RETRY_S)


def forget(s: State, projects: list, now: int) -> list:
    """Drop what is past its time; -> the lines of what some project never took. One told to all stays until then, so
    that it is not told again."""
    lines = []
    for t in s.things:
        missed = [] if "*" in t.told else [p for p in projects if p not in t.told]
        if now >= t.until and missed:
            lines.append(f"{t.id}: not taken by {', '.join(missed)}")
    s.things = [t for t in s.things if now < t.until]
    return lines


def message(things: list, links: list) -> str:
    lines = "\n".join(f"- {t.line}" for t in things)
    return (f"The rig's events, from dcontroller's plan (the owner's order, 26.12.2026: during an event {RULE}):\n"
            f"{lines}\nThe plan any time, `stop` says whether an event runs: {' ; '.join(links)}. "
            "What breaks in an event is repaired through dcontroller. No answer is needed.")
