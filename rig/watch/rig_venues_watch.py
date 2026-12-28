#!/usr/bin/env python3
"""dcontroller#347 -- does one venue run older versions than the one it follows? Run daily by rig-venues-watch.timer on dev1.

The owner, 27.12.2026: what runs at SNV and works there goes to PP too, without a question. So nobody has to remember it:
this look reads the services of both venues from their dcontrollers (`GET /api/services`, nothing else) and tells the
project of an app once that a service of it at the follower has been behind the newest release at the leader for STANDS_S,
and again every AGAIN_S while it stays so. Which venue follows which is `follows` in rig/facts/venues.toml, whose app is
whose `[apps]` in rig/facts/projects.toml.

No message, a line in the journal: an app the follower does not have at all (some belong to one venue alone), an app of
nobody. A service that is off counts by the version it last said, and is told only beside one that answers: PP's cameras are
off on most days. One that runs a trial build ("1.3.0-dev.1") counts at the leader by the release it ran before, at the
follower as older than its release. What is not seen here is the tuning of a PC.

The state: {follower: {app: {"lead": {service: its release}, "of": {service: [version, since when older, when told]}}}}, 0 for
never. It is written before the first send and after each one taken. Exit 1, with one ERROR line per cause, when the facts
cannot be read, a venue does not answer or the state cannot be written.

Environment (the defaults are dev1's; the tests set their own):
  RIG_ALARM_WATCH_VENUES     the venues, default this release's facts/venues.toml
  RIG_EVENT_WATCH_PROJECTS   the projects, default this release's facts/projects.toml
  RIG_VENUES_WATCH_STATE     the state, default <user state dir>/rig-venues-watch/state.json
  the pace and the command that sends: rig_watch_common.py
"""
from __future__ import annotations

import os
import re
import sys
import tomllib

HERE = os.path.dirname(os.path.realpath(__file__))
sys.path.insert(0, HERE)
import rig_watch_common as common  # noqa: E402
import rig_alarm_watch as alarms  # noqa: E402  (it puts this release's bin/ and lease/ on sys.path)
import rig_lease_sidecar as rsc  # noqa: E402

STANDS_S = 20 * 3600       # seen by two looks, a day apart
AGAIN_S = 7 * 24 * 3600 - 3600
# the release and what makes it a trial: "-dev.1", "-RC1", ".dev85", "b2", but not git describe's "-3-g3b0fea3"
VERSION = re.compile(r"v?(\d+(?:\.\d+)*)(-[a-z][0-9a-z.-]*|\.?(?:alpha|beta|dev|pre|rc|[ab]\d)[0-9a-z.-]*)?", re.ASCII | re.IGNORECASE)


def number(version) -> tuple | None:
    """"2.4.2+g3b0fea3" -> ((2, 4, 2), True, "2.4.2"), "2.5.0-rc1" -> ((2, 5), False, "2.5.0-rc1"): what is compared, whether
    it is a release, how it is said. None = no version that can be compared."""
    m = VERSION.match(version) if isinstance(version, str) else None
    if m is None:
        return None
    parts = [int(x) for x in m[1].split(".")]
    while len(parts) > 1 and not parts[-1]:  # 2.4 is 2.4.0
        parts.pop()
    return tuple(parts), not m[2], m[1] + (m[2] or "")


def known(services: list, before: dict, releases: bool = False) -> dict:
    """{app: {service: (version, where it runs, whether it answers)}}; one that says none, or with RELEASES a trial build,
    counts by BEFORE = {service: version}."""
    out = {}
    for s in services:
        service, n = str(s.get("id")), number(s.get("version"))
        version = n[2] if n and (n[1] or not releases) else before.get(service)
        if s.get("app") and version:
            where = common.plain(str((s.get("machine") or {}).get("name") or service), 40)
            out.setdefault(s["app"], {})[service] = (version, where, bool(n) and not s.get("error"))
    return out


def compared(was: dict, there: list, here: list, now: int) -> tuple:
    """WAS = a follower's state before, THERE and HERE = the services of the leader and of the follower
    -> (its state, {app: the leader's newest release}, {app: [(version, where it runs, whether it answers, its row of the
    state)]} of the older ones)"""
    leader = known(there, {i: v for a in was.values() for i, v in a["lead"].items()}, releases=True)
    follower = known(here, {i: row[0] for a in was.values() for i, row in a["of"].items()})
    rows = {i: row for a in was.values() for i, row in a["of"].items()}
    state, newest, old = {}, {}, {}
    for app, lead in leader.items():
        newest[app] = max((v for v, _, _ in lead.values()), key=lambda v: number(v)[:2])
        of = {}
        for i, (version, where, on) in follower.get(app, {}).items():
            _, since, told = rows.get(i, ("", 0, 0))
            older = number(version)[:2] < number(newest[app])[:2]
            of[i] = [version, since or now, told] if older else [version, 0, 0]
            if older:
                old.setdefault(app, []).append((version, where, on, of[i]))
        state[app] = {"lead": {i: v for i, (v, _, _) in lead.items()}, "of": of}
    return state, newest, old


def told_as(rows: list) -> str:
    """The older ones in words: 1.4.0 on cam1, cam4 (last seen); 1.5.0 on cam6"""
    by = {}
    for version, where, on, _ in sorted(rows, key=lambda r: (number(r[0])[:2], r[1])):
        by.setdefault(version, []).append(where + ("" if on else " (last seen)"))
    return "; ".join(f"{v} on {', '.join(at)}" for v, at in by.items())


def facts() -> tuple:
    """-> ([(follower, leader)], {app: its project})"""
    with open(os.environ.get("RIG_ALARM_WATCH_VENUES") or alarms.store.VENUES, "rb") as f:
        venues = tomllib.load(f)
    pairs = [(name, v["follows"]) for name, v in venues.items() if v.get("follows")]
    if wrong := [f"{a} follows {b}" for a, b in pairs if b not in venues]:
        raise ValueError(f"no such venue: {', '.join(wrong)}")
    path = os.environ.get("RIG_EVENT_WATCH_PROJECTS") or os.path.join(os.path.dirname(HERE), "facts", "projects.toml")
    with open(path, "rb") as f:
        doc = tomllib.load(f)
    if wrong := sorted(set(doc["apps"].values()) - set(doc["rig"])):
        raise ValueError(f"[apps] names no project of `rig`: {', '.join(wrong)}")
    return pairs, doc["apps"]


def words(follower: str, leader: str, apps: dict) -> str:
    """The one message of a project about its APPS = {app: (the leader's release, the older ones)}."""
    up, top = follower.upper(), leader.upper()
    rows = " ".join(f"{app}: {old}, at {top} {new}." for app, (new, old) in sorted(apps.items()))
    return (f"dcontroller: {up} runs older versions of yours than {top}. {rows} {up} follows {top} "
            f"without a question to the owner (his word of 27.12.2026, https://github.com/zbynekdrlik/dcontroller/issues/347): "
            f"please bring {up} to the same version and settings, outside its events, or write there why it has to stay.")


def main() -> int:
    now, path = common.clock(), common.state_file("RIG_VENUES_WATCH_STATE", "rig-venues-watch", "state.json")
    try:
        (pairs, owners), rig = facts(), alarms.boxes()
    except (alarms.store.StoreError, OSError, ValueError, KeyError, AttributeError) as exc:
        common.fail(f"the venues or the projects were not read: {type(exc).__name__}: {exc}")
        return 1
    state, ok = rsc.read_json(path, "venues watch state") or {}, True
    for follower, leader in pairs:
        was = state.get(follower) if isinstance(state.get(follower), dict) else {}
        try:
            there, here = (rig[v].get("/api/services") for v in (leader, follower))
            state[follower], newest, old = compared(was, there, here, now)
        except (*alarms.NOT_READ, TypeError, AttributeError) as exc:
            common.fail(f"{follower} against {leader}: not compared: {type(exc).__name__}: {exc}")
            ok = False
            continue
        for app, a in sorted(state[follower].items()):
            if not a["of"]:
                print(f"{follower}: no {app} there, at {leader} {newest[app]}", flush=True)
        tell = {}
        for app, rows in sorted(old.items()):
            print(f"{follower}: {app} {told_as(rows)}, at {leader} {newest[app]}", flush=True)
            if app not in owners:
                print(f"{follower}: {app} is no project's of facts/projects.toml [apps]", flush=True)
            elif any(on and now - since >= STANDS_S and now - told >= AGAIN_S for _, _, on, (_, since, told) in rows):
                tell.setdefault(owners[app], {})[app] = (newest[app], told_as(rows))
        try:
            common.write_state(path, state)
            for project, apps in sorted(tell.items()):
                if why := common.send(project, words(follower, leader, apps), over=True):
                    print(f"{project} did not take it: {why}", flush=True)
                    continue
                print(f"taken by {project}: {', '.join(sorted(apps))}", flush=True)
                for app in apps:
                    for *_, row in old[app]:
                        row[2] = now
                common.write_state(path, state)
        except OSError as exc:
            common.fail(f"the state {path} or the pace cannot be written: {exc}")
            return 1
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
