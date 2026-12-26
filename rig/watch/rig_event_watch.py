#!/usr/bin/env python3
"""dcontroller#386 -- one look at every venue's plan of events, run every minute by rig-event-watch.timer on dev1: each
project of rig/facts/projects.toml is told once of a changed plan, of the stop that comes and of the event's end.
Read-only for the venues: it only GETs `/api/events` of their dcontroller.

What is told, when and in which words is decided in rig_event_watch_decision.py; the venues are read the way the alarm
watch reads them, sending and the pace shared by all watches are rig_watch_common.py. One look sends one project one
message, and leaves the last try of the shared pace to an alarm that starts. A project with no session is asked again
after 10 minutes, one that may have taken it (a hung session) after an hour, one the pace held back in the next look.

The state is written before the first send and after each one taken: a look killed in a send may tell that once more.

A venue whose dcontroller has no plan yet (an older version answers 404) is a line in the journal. One that does not
answer, too: that a box is silent is the alarm watch's to say, and its stop is told by the plan last read.

Exit 1, with one ERROR line per cause, when the projects or the venues cannot be read, the state cannot be written, or an
answer is an error or no plan.

Environment (the defaults are dev1's; the tests set their own):
  RIG_ALARM_WATCH_VENUES     the venues, default this release's facts/venues.toml
  RIG_EVENT_WATCH_PROJECTS   the projects, default this release's facts/projects.toml
  RIG_EVENT_WATCH_STATE      the state, default <user state dir>/rig-event-watch/state.json
  the pace and the command that sends: rig_watch_common.py
"""
from __future__ import annotations

import os
import sys
import time
import tomllib
import urllib.error

HERE = os.path.dirname(os.path.realpath(__file__))
sys.path.insert(0, HERE)
import rig_watch_common as common  # noqa: E402
import rig_alarm_watch as alarms  # noqa: E402  (it puts this release's bin/ and lease/ on sys.path)
import rig_event_watch_decision as decision  # noqa: E402
import rig_lease_sidecar as rsc  # noqa: E402

SEND_BUDGET_S = 240
NO_PLAN = (KeyError, TypeError, ValueError, AttributeError)


def projects() -> list:
    path = os.environ.get("RIG_EVENT_WATCH_PROJECTS") or os.path.join(os.path.dirname(HERE), "facts", "projects.toml")
    with open(path, "rb") as f:
        names = tomllib.load(f)["rig"]
    if not names or not all(isinstance(n, str) and n for n in names):
        raise ValueError(f"{path}: `rig` is no list of names")
    return names


def load(path: str) -> decision.State:
    raw = rsc.read_json(path, "event watch state")
    if raw is None:
        return decision.State()
    try:
        return decision.restore(raw)
    except NO_PLAN as exc:
        print(f"no event watch state in {path} ({type(exc).__name__}: {exc}) -- read as empty", file=sys.stderr)
        return decision.State()


def read(name: str, box: alarms.Box, state: decision.State, now: int) -> bool:
    """One venue's plan into the state; -> False when its answer is no plan."""
    try:
        doc = box.get("/api/events")
    except urllib.error.HTTPError as exc:
        if exc.code == 404:
            print(f"{name}: no plan of events there (HTTP 404)", flush=True)
            return True
        common.fail(f"{name}: its /api/events answers HTTP {exc.code}")
        return False
    except alarms.NOT_READ as exc:
        print(f"{name}: not read: {type(exc).__name__}: {exc}", flush=True)
        return True
    try:
        print(decision.look(name, state, doc, now), flush=True)
    except NO_PLAN as exc:
        common.fail(f"{name}: its /api/events is no plan: {type(exc).__name__}: {exc}")
        return False
    return True


def main() -> int:
    now, path = common.clock(), common.state_file("RIG_EVENT_WATCH_STATE", "rig-event-watch", "state.json")
    try:
        rig, names = alarms.boxes(), projects()
    except (alarms.store.StoreError, OSError, ValueError, KeyError) as exc:
        common.fail(f"the venues or the projects were not read: {type(exc).__name__}: {exc}")
        return 1
    state = load(path)
    ok = all([read(name, box, state, now) for name, box in rig.items()])
    links = [f"{name.upper()} {box.reach('/api/events')}" for name, box in rig.items()]
    until = time.monotonic() + SEND_BUDGET_S
    decision.tell(state, list(rig), now)
    try:
        for line in decision.forget(state, names, now):
            print(line, flush=True)
        common.write_state(path, decision.stored(state))
        for project, things in decision.due(state, names, now).items():
            if time.monotonic() >= until:
                print("no time left in this look, the next one goes on", flush=True)
                break
            ids = ", ".join(t.id for t in things)
            if why := common.send(project, decision.message(things, links), over=True):
                if why != common.KEPT:
                    decision.refused(state, project, why, now)
                print(f"{project} did not take {ids}: {why}", flush=True)
            else:
                decision.taken(state, project, things)
                print(f"taken by {project}: {ids}", flush=True)
            common.write_state(path, decision.stored(state))
    except OSError as exc:
        common.fail(f"the state {path} or the pace cannot be written: {exc}")
        return 1
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
