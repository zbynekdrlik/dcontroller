#!/usr/bin/env python3
"""dcontroller#259 step 5 -- what rig_alarm_watch.py makes of a venue's answers, whom it tells and in which words. Pure:
the answers, the state and the time go in; the new state, the journal's lines and the messages come out.

An alarm is a `Record`, one per thing wrong from its start to its end, from three sources:
  - `box`: the alarms the venue's own judge keeps (GET /api/alarms), known by key and start;
  - `own`: this watch's, for dcontroller: `box:<venue>`, the venue's box does not answer, and `judge:<venue>`, it
    answers and its judge does not look (`judged_s`) or its history does not read (`error`). Each has to hold for
    CONFIRM_S (a deploy restarts the box) and is over only after WELL_S of good answers (one that starts again and
    again answers now and then). A box that cannot be reached is an alarm only when its last answer said a production
    runs or had such a judge: a rig switched off after its event is normal. One that answers badly (its proxy without
    its server, a refused port, another shape) always is;
  - `mdns`: the starts and ends of dcontroller's mDNS meter among GET /api/changes, for dstack.

Who is told (airuleset#1498): the alarm's project; when no session of it takes it, dcontroller. The end goes to whom
took the start. An alarm that is over before anybody was told is one line, never two messages.

dcontroller proves its alarms on real faults it makes itself, with the venue's machines under its lease (`TRIAL`). A
`box` alarm that begins in such a trial is nobody's to fix: it stays in the journal, told to no session and no phone
(#362). One still open when the machines are given back is told then, nobody made it; one that is over is done with.

A test broadcast of any project is the same (#432): what begins while somebody holds the venue's stream PC and no event of
the venue's plan runs. A tester gives the PC back at once and the production goes off a minute later, so the hold counts
for TAIL_S after it was last seen; an event of the plan ends it at once.
"""
from __future__ import annotations

import os
import re
import sys
from dataclasses import asdict, dataclass, field
from datetime import datetime, timezone

sys.path.insert(0, os.path.dirname(os.path.realpath(__file__)))
import rig_watch_common as common  # noqa: E402  (it puts this release's lease/ on sys.path)
import rig_lease_state as rls  # noqa: E402

US, METER_PROJECT = common.US, "dstack"
TRIAL = "alarm-trial"  # the lease's `job` of dcontroller's own trial of the alarms
STREAM = "stream-"     # the stream PC among a venue's atoms in the lease's table
TAIL_S = 180
CONFIRM_S = 90
WELL_S = 60
JUDGED_S = 60     # the judge looks every 5 s; the page says it stopped from here on, too
FRESH_S = 900     # a venue seen for the first time (or a lost state): what ended before that is not told
GONE_S = 300      # an open alarm the box no longer lists (its history was lost) is over
KEEP_S = 7 * 86400
MOST_LINES = 12
WORDS = 300
PAGE_GAP_S = 600  # airuleset lets one page of a check out in ten minutes
# The judge's word -> the project dcontroller may write to: dsync is reached through dstack (airuleset's peer-links.json).
ROUTE = {"dsync": "dstack"}
# The meter's alarms in Changes and the dstack ticket each answers.
METER = {"mdns": "dstack#286", "mdns-browser": "dstack#319", "network-floor": "dstack#321"}


@dataclass(frozen=True)
class Page:
    kind: str     # its name in RIG_ALARM_WATCH_PAGES and in the page's key
    keys: str     # the alarms' keys, a full match
    words: str    # the owner's words (Slovak); {who}: what it is about (`_who`)
    again: bool = False  # it comes again while it lasts


# The alarms that stop a production: the only ones that may reach the owner's phone, each only when it is switched on
# and while a production runs. A lost clock comes again and again (the owner's rule of 13.9.2026), lost pictures and
# sound too (as camera-box's pager told the owner of them, camera-box#1642).
PAGES = (
    Page("stream-box", r"silent:stream-.*", "streamovací počítač neodpovedá, nebeží na ňom OBS alebo doň nejde žiadny obraz"),
    Page("strih-box", r"silent:strih-.*", "strih neodpovedá, nebeží na ňom program, ktorý strihá, alebo doň nejde žiadny obraz"),
    Page("production", r"production:.*", "streamovanie má poruchu alebo o sebe nedáva vedieť"),
    Page("clocks", r"clocks|clock(-service)?:.*", "stratené spoločné hodiny ({who}), hrozí výpadok zvuku a obrazu", True),
    Page("lost", r"lost:.*", "stráca sa obraz alebo zvuk ({who})", True),
    Page("network", r"network", "naraz prestala odpovedať väčšina zariadení, pravdepodobne sieť"),
)


@dataclass
class Record:
    source: str
    key: str
    start: int | None        # None: an end whose start was told before this state began
    words: str
    last: str
    project: str
    end: int | None = None
    reason: str = ""
    to: str | None = None    # who took the start
    done: bool = False       # the end was taken, too
    paged_at: int | None = None  # the owner's phone had it last
    gone: int | None = None  # since when the box does not list it
    trial: bool = False      # it began in our trial or somebody's test that still runs

    def due(self) -> bool:
        return not self.done and not self.trial and (self.to is None or self.end is not None)


@dataclass
class Venue:
    since: int                                  # what ended before it is not told
    cursor: dict                                # {"at", "sent"}: how far the Changes are read
    production: str | None = None               # as the last answer said it
    blind: bool = False                         # the last answer had a judge that did not judge
    wrong: dict = field(default_factory=dict)   # {own key: since when}, before it is an alarm
    well: dict = field(default_factory=dict)    # {own key: since when it is good again}, before that is its end
    records: list = field(default_factory=list)
    trial: int | None = None                    # since when our trial or a test ran there, as the last look had it
    test: int | None = None                     # since when tests ran on its stream PC, one hold after the other
    test_seen: int | None = None                # the last look that saw such a hold


def new_venue(now: int, cursor: dict | None) -> Venue:
    return Venue(now - FRESH_S, cursor or {"at": now - FRESH_S, "sent": []})


def cursor_of(raw) -> dict:
    """ValueError, KeyError or TypeError when RAW is none."""
    return {"at": int(raw["at"]), "sent": [str(s) for s in raw.get("sent", [])]}


def stored(venue: Venue) -> dict:
    return asdict(venue)


def _is(value, *kinds) -> bool:
    return value is None if None in kinds and value is None else type(value) in kinds


def restore(raw) -> Venue:
    """The venue `stored` wrote; ValueError, KeyError, TypeError or AttributeError when it does not read."""
    v = Venue(**dict(raw, cursor=cursor_of(raw["cursor"]), records=[Record(**r) for r in raw["records"]]))
    fine = (_is(v.since, int) and _is(v.production, str, None) and _is(v.blind, bool) and _is(v.wrong, dict)
            and all(_is(t, int, None) for t in (v.trial, v.test, v.test_seen))
            and _is(v.well, dict) and all(_is(t, int) for t in [*v.wrong.values(), *v.well.values()])
            and all(all(_is(x, str) for x in (r.source, r.key, r.words, r.last, r.project, r.reason))
                    and all(_is(x, int, None) for x in (r.start, r.end, r.gone, r.paged_at))
                    and _is(r.to, str, None) and _is(r.done, bool)
                    and _is(r.trial, bool) for r in v.records))
    if not fine:
        raise ValueError("a value of another type")
    return v


# --- a venue's answers -------------------------------------------------------------------------------------

def alarms_of(doc) -> dict:
    """DOC as GET /api/alarms gives it, its words cleaned; ValueError when it is not that: never read as "no alarm"."""
    if not (isinstance(doc, dict) and isinstance(doc.get("open"), list) and isinstance(doc.get("ended"), list)
            and _is(doc.get("judged_s"), int, None) and _is(doc.get("production"), str, None)
            and _is(doc.get("error"), str, None)):
        raise ValueError("no list of alarms")
    items = {}
    for a in [*doc["ended"], *doc["open"]]:  # one that ended between the two reads of the box: the open one wins
        if not (isinstance(a, dict) and all(_is(a.get(k), str) for k in ("key", "words", "last", "project"))
                and _is(a.get("start"), int) and _is(a.get("end"), int, None)):
            raise ValueError("an alarm without its key, words, project or start")
        a = {k: common.plain(v, WORDS) for k, v in a.items()}
        items[a["key"], a["start"]] = a
    return {"items": items, "judged_s": doc.get("judged_s"), "production": common.plain(doc.get("production"), WORDS),
            "error": common.plain(doc.get("error"), WORDS)}


def answered(name: str, v: Venue, doc: dict, now: int) -> str:
    """Take in an answer (`alarms_of`); -> its line for the journal."""
    known = {(r.key, r.start): r for r in v.records if r.source == "box"}
    for at, a in doc["items"].items():
        r = known.get(at)
        if r is None:
            if a["end"] is not None and a["end"] < v.since:
                continue
            r = Record("box", a["key"], a["start"], a["words"], a["last"], a["project"].strip() or US)
            v.records.append(r)
        if not r.done:
            r.last, r.end, r.reason, r.gone = a["last"], a.get("end"), a.get("reason") or "", None
    if doc["error"] is None:
        for at, r in known.items():
            if at not in doc["items"] and r.end is None:
                r.gone = now if r.gone is None else min(r.gone, now)
                if now - r.gone >= GONE_S:
                    r.end, r.reason = r.gone, "the box no longer lists it"
        v.records = [r for r in v.records if r.source != "box" or not r.done or (r.key, r.start) in doc["items"]]
    judged, blind = doc["judged_s"], []
    if judged is not None and judged >= JUDGED_S:
        blind.append(f"its judge last looked {judged // 60} min ago")
    if doc["error"] is not None:
        blind.append(f"its history does not read: {doc['error']}")
    if judged is None or doc["production"] is not None:  # a judge just started does not know it yet: the last word holds
        v.production = doc["production"]
    v.blind = bool(blind)
    _own(v, f"box:{name}", "", True, now)
    _own(v, f"judge:{name}", f"{name.upper()}'s dcontroller does not judge its alarms: {'; '.join(blind)}" if blind
         else "", True, now)
    if judged is None:
        return f"{name}: answers, judges nothing (its config has no [alarms])"
    still = sum(1 for a in doc["items"].values() if a["end"] is None)
    return f"{name}: production {v.production or 'not known yet'}, judged {judged} s ago, {still} open"


def silent(name: str, v: Venue, why: str, unreachable: bool, now: int) -> tuple:
    """The box did not answer, or not with its alarms; UNREACHABLE: as when its power is off. -> (its line for the
    journal, whether that is an error)."""
    key = f"box:{name}"
    due = v.production == "on" or v.blind or not unreachable
    _own(v, key, f"{name.upper()}'s dcontroller box does not answer, nobody judges that venue: {why}", due, now)
    if due:
        last = ("its last one had a production" if v.production == "on" else "its last one had a judge that did not judge"
                if v.blind else "but the box is there")
        return f"{name}: no answer, {last}: {why}", True
    return f"{name}: no answer, no production in its last one (a rig that is off): {why}", False


def _own(v: Venue, key: str, why: str, due: bool, now: int) -> None:
    """One of this watch's alarms: WHY it is wrong now ("" = it is not), whether it counts (DUE)."""
    why = common.plain(why, WORDS)
    r = next((r for r in v.records if r.source == "own" and r.key == key and r.end is None), None)
    if not why:
        if r or key in v.wrong:
            v.well[key] = min(v.well.get(key, now), now)
            if now - v.well[key] >= WELL_S:
                v.wrong.pop(key, None)
                since = v.well.pop(key)
                if r:
                    r.end, r.reason = max(since, r.start), "over"
        return
    v.well.pop(key, None)
    if r:
        r.last = why
    elif due:
        v.wrong[key] = min(v.wrong.get(key, now), now)
        if now - v.wrong[key] >= CONFIRM_S:
            v.records.append(Record("own", key, v.wrong.pop(key), why, why, US))
    else:
        v.wrong.pop(key, None)


def _entry(e: dict) -> str:
    """A meter entry's identity within its second, as the relay before this watch wrote it into its cursor."""
    k = f"{e['at']}|{e.get('rx_label', '')}|{bool(e.get('ok'))}"
    return k if e["what"] == "mdns" else f"{k}|{e['what']}|{e.get('rx_device', '')}"


def changed(v: Venue, entries, now: int) -> None:
    """Take in the meter's entries of GET /api/changes after the cursor, oldest first. ValueError when ENTRIES are
    none."""
    if not isinstance(entries, list) or not all(isinstance(e, dict) for e in entries):
        raise ValueError("no list of changes")
    entries = [e for e in entries if e.get("kind") == "status" and e.get("what") in METER]
    if not all(_is(e.get("at"), int) for e in entries):
        raise ValueError("a change without its time")
    for e in sorted(entries, key=lambda e: (e["at"], _entry(e))):
        at, cur = e["at"], v.cursor
        if at < cur["at"] or (at == cur["at"] and _entry(e) in cur["sent"]):
            continue
        v.cursor = {"at": at, "sent": sorted({_entry(e), *(cur["sent"] if at == cur["at"] else [])})}
        _meter(v, {k: common.plain(x, WORDS) for k, x in e.items()})
    v.records = [r for r in v.records if r.source != "mdns" or r.end is not None or r.to is None
                 or now - r.start < KEEP_S]  # its end was never written (the server was restarted meanwhile)


def _meter(v: Venue, e: dict) -> None:
    label, device = str(e.get("rx_label") or "?"), str(e.get("rx_device") or "")
    key = f"{e['what']}:{label}" + (f":{device}" if e["what"] != "mdns" else "")
    words = str(e.get("message") or f"{label}: {e.get('name_after') or '?'}")
    if e["what"] == "mdns" and device not in ("", label):
        words += f"; Dante devices at that address: {device}"
    words += f" ({METER[e['what']]})"
    r = next((r for r in v.records if r.source == "mdns" and r.key == key and r.end is None), None)
    if e.get("ok"):
        if r is None:  # its start was told before this state began
            r = Record("mdns", key, None, words, words, METER_PROJECT, to=METER_PROJECT)
            v.records.append(r)
        r.end, r.last = e["at"], words
        return
    if r is not None and r.to is None:
        r.last = words  # still to be told: one start is enough
        return
    if r is not None:  # started again with no end: the server was restarted meanwhile
        v.records.remove(r)
    v.records.append(Record("mdns", key, e["at"], words, words, METER_PROJECT))


# --- our own trial of the alarms, and a test on a leased stream PC -------------------------------------------

def _held_since(doc, atoms, ours) -> int | None:
    """Since when a living holder that OURS takes has one of ATOMS in DOC, the lease's answer; None when none has.
    ValueError when DOC is no such answer."""
    if not isinstance(doc, dict) or not isinstance(doc.get("holders"), list):
        raise ValueError("no list of the lease's holders")
    since = [rls.parse_ts(h.get("acquired_at")) for h in doc["holders"] if isinstance(h, dict)
             and ours(h) and h.get("stale") is not True
             and (h.get("resources") is None or set(h["resources"]) & set(atoms))]
    return min((int(t.timestamp()) for t in since if t is not None), default=None)


def trial_since(doc, atoms) -> int | None:
    """Since when a trial of ours holds a machine of the venue with ATOMS."""
    return _held_since(doc, atoms, lambda h: h.get("job") == TRIAL and common.project_of(h) == US)


def test_since(doc, atoms) -> int | None:
    """Since when anybody holds the stream PC among ATOMS."""
    return _held_since(doc, [a for a in atoms if a.startswith(STREAM)], lambda h: True)


def event_runs(doc) -> bool:
    """Whether an event of the plan runs, by GET /api/events; ValueError when DOC is no such answer."""
    if not isinstance(doc, dict) or "running" not in doc:
        raise ValueError("no plan of events")
    return doc["running"] is not None


def tested(v: Venue, since: int | None, event: bool, now: int) -> int | None:
    """Since when what begins at V is a test's, None when it is not: somebody holds its stream PC SINCE then (None:
    nobody), or did until TAIL_S ago, and no EVENT of the plan runs."""
    if event or (since is None and v.test_seen is not None and now - v.test_seen >= TAIL_S):
        v.test = v.test_seen = None
    elif since is not None:
        v.test, v.test_seen = since if v.test is None else min(v.test, since), now
    return v.test


def keep(v: Venue, since: int | None, heard: bool) -> list:
    """Hold back what began in the trial or test that runs SINCE then (None: none does). What is over at the first answer
    (HEARD) after it was its own too: no look may have seen it. -> the alarms it made, for the journal."""
    kept, began = [], v.trial if since is None else since
    if heard or since is not None:
        v.trial = since
    for r in v.records:
        if r.source != "box" or r.to is not None or r.done:
            continue
        if r.end is None:
            r.trial = since is not None and r.start >= since
        elif began is not None and r.start >= began:
            r.done = True
        if r.trial or r.done:
            kept.append(r)
    return kept


# --- who is told -------------------------------------------------------------------------------------------

def due(venues: dict) -> list:
    """[(venue, record)] of everything somebody is to be told: what is open first, then the oldest."""
    out = [(name, r) for name, v in venues.items() for r in v.records if r.due()]
    return sorted(out, key=lambda x: (x[1].end is not None, x[1].start or x[1].end))


def receiver(r: Record) -> str:
    return common.name_now(r.to or ROUTE.get(r.project, r.project))


def waits(r: Record) -> bool:
    """Its receiver had its share of messages: what is over waits for it, what is open goes to dcontroller now."""
    return r.end is not None


def taken(r: Record, to: str) -> None:
    r.to = r.to or to
    r.done = r.end is not None


def forget(v: Venue) -> None:
    """What was told whole and no box lists."""
    v.records = [r for r in v.records if r.source == "box" or not r.done]


def message(to: str, items: list, why_not: dict, links: dict) -> str:
    """ITEMS [(venue, record)] for TO; WHY_NOT {receiver: why it took none}; LINKS {venue: where to look}."""
    lines = [f"- {_line(name, r, to, why_not)}" for name, r in items[:MOST_LINES]]
    if len(items) > MOST_LINES:
        lines.append(f"- and {len(items) - MOST_LINES} more, see the list")
    asks = []
    if any(r.end is None and receiver(r) == to for _, r in items):
        asks.append("Please find the cause of what is open and fix it. One more message comes when it ends, none while "
                    "it lasts.")
    if any(receiver(r) != to for _, r in items):
        asks.append("Please act on what is marked \"for\" another project: no session of it took it, so nobody else "
                    "knows.")
    if not asks:
        asks.append("It is over: please find the cause if you do not know it yet, nothing else is needed.")
    look = " ".join(f"{name.upper()}: {links[name]}." for name in sorted({name for name, _ in items}))
    return "\n".join(["Venue alarms from dcontroller (local times):", *lines, " ".join(asks), f"Look: {look}"])


def _line(name: str, r: Record, to: str, why_not: dict) -> str:
    where, since = name.upper(), _at(r.start)
    if r.end is None:
        now = f"; now: {r.last}" if r.last != r.words else ""
        text = f"{where} STARTED {since}: {r.words}{now}"
    else:
        reason = f" ({r.reason})" if r.reason not in ("", "over") else ""
        if r.start is None:
            text = f"{where} ENDED {_at(r.end)}: {r.last}{reason}"
        elif r.to is None:
            text = f"{where} OVER ALREADY, {since} to {_at(r.end)}: {r.last}{reason}"
        else:
            text = f"{where} ENDED {_at(r.end)} (since {since}): {r.words}{reason}"
    first = receiver(r)
    return text + (f" [for {first}: {why_not.get(first, 'not taken')}]" if first != to else "")


def _at(unix: int | None) -> str:
    try:
        return common.local(datetime.fromtimestamp(unix, timezone.utc))
    except (TypeError, ValueError, OverflowError, OSError):
        return "?"


# --- the owner's phone -------------------------------------------------------------------------------------

def pages_on(words: str) -> list:
    """The PAGES named in WORDS, split at spaces; ValueError for a name there is none of."""
    names = words.split()
    unknown = [n for n in names if n not in [p.kind for p in PAGES]]
    if unknown:
        raise ValueError(f"no such page: {', '.join(unknown)} (there are {', '.join(p.kind for p in PAGES)})")
    return [p for p in PAGES if p.kind in names]


def pages_due(v: Venue, on: list, now: int) -> list:
    """[(page, the open alarms it is about, oldest first)]: what the owner's phone is to be told of V now. One page is
    about all of its kind, and none is tried within PAGE_GAP_S of the last."""
    out = []
    for page in on if v.production == "on" else []:
        mine = [r for r in v.records if r.source == "box" and re.fullmatch(page.keys, r.key)]
        last = max((r.paged_at for r in mine if r.paged_at is not None), default=None)
        lasting = sorted((r for r in mine if r.end is None and not r.trial), key=lambda r: (r.start, r.key))
        if (last is None or now - last >= PAGE_GAP_S) and any(page.again or r.paged_at is None for r in lasting):
            out.append((page, lasting))
    return out


def _who(r: Record) -> str:
    """What R is about, out of its words: "cam2 clock: why", "3 clocks lost their lock: cam2, cam3, strih",
    "cam7 → strih-pp: never arrived 12 ..."."""
    if r.key == "clocks":
        return r.last.partition(": ")[2]
    return r.last.partition(" clock: " if r.key.startswith("clock") else ": ")[0]


def page_text(name: str, lasting: list, page: Page, url: str) -> str:
    who = ", ".join(map(_who, lasting))
    has = ", ".join(sorted({r.to or r.project for r in lasting}))
    return f"Rig {name.upper()}, od {_at(lasting[0].start)}: {page.words.format(who=who)}. Hlásenie má {has}. {url}"
