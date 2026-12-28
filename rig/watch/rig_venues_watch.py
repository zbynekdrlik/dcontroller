#!/usr/bin/env python3
"""dcontroller#347 -- does one venue run older versions than the one it follows? Run daily by rig-venues-watch.timer on dev1.

The owner, 27.12.2026: what runs at SNV and works there goes to PP too, without a question. So nobody has to remember it:
this look reads the services of both venues from their dcontrollers (`GET /api/services`, nothing else) and tells the
project of an app once that a service of it at the follower has been behind the newest release at the leader for STANDS_S,
and again every AGAIN_S while it stays so. Which venue follows which is `follows` in rig/facts/venues.toml, whose app is
whose `[apps]` in rig/facts/projects.toml.

No message, a line in the journal: an app the follower does not have at all (some belong to one venue alone), an app of
nobody. A trial build ("1.3.0-dev.1") is older than its release and never what the follower is asked to run. A service that
does not answer or says no version that reads is left out (that it is silent is the alarms' to say), and since when it is older
stays known: PP's cameras are off on most days. What is not seen here is the tuning of a PC.

The state: {follower: {app: {"new": the leader's newest release, "of": {service: [first seen older, last told]}}}}. It is
written before the first send and after each one taken. Exit 1, with one ERROR line per cause, when the facts cannot be read, a
venue does not answer or the state cannot be written.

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


def versions(services: list) -> tuple:
    """-> ({app: [((what is compared, a release), version, where it runs, its service)]} of the services that say one,
    {service: its app} of those that do not)"""
    out, silent = {}, {}
    for s in services:
        if not s.get("app"):
            continue
        if s.get("error") or (n := number(s.get("version"))) is None:
            silent[s.get("id")] = s["app"]
            continue
        where = (s.get("machine") or {}).get("name") or s.get("id")
        out.setdefault(s["app"], []).append((n[:2], n[2], common.plain(str(where), 40), s.get("id")))
    return out, silent


def newest(rows: list) -> tuple:
    """-> (what is compared, how it is said) of the newest release of one app's ROWS, ((), "") without one."""
    return max((r[:2] for r in rows if r[0][1]), default=((), ""))


def behind(leader: dict, follower: dict) -> dict:
    """{app: (the leader's newest release, "1.4.0 on cam1, cam4; 1.5.0 on cam6": the follower's older ones, their services)}"""
    out = {}
    for app, rows in leader.items():
        top, said = newest(rows)
        old, ids = {}, []
        for n, version, where, service in sorted(follower.get(app, [])):
            if n < top:
                old.setdefault(version, []).append(where)
                ids.append(service)
        if old:
            out[app] = (said, "; ".join(f"{v} on {', '.join(at)}" for v, at in old.items()), ids)
    return out


def remembered(was: dict, there: tuple, here: tuple, now: int) -> dict:
    """The state of a follower after a look: WAS before it, THERE and HERE = versions() of the leader and of the follower.
    A service that is silent stays as it was. What counts as new is no less than before while a service of the leader is
    silent or runs a trial build; a leader that went back to an older release counts as it is."""
    out = {}
    for app in {*was, *there[0]}:
        before, rows = was.get(app) or {"new": "", "of": {}}, there[0].get(app, [])
        top, said = newest(rows)
        if before["new"] and (app in there[1].values() or not all(r[0][1] for r in rows)):
            top, said = max((top, said), (number(before["new"])[:2], before["new"]))
        of = {i: x for i, x in before["of"].items() if i in here[1]}
        of |= {i: before["of"].get(i, [now, 0]) for n, _, _, i in here[0].get(app, []) if n < top}
        if of:
            out[app] = {"new": said, "of": of}
    return out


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
    """The one message of a project about its APPS of behind()."""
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
        try:
            there, here = (versions(rig[v].get("/api/services")) for v in (leader, follower))
        except (*alarms.NOT_READ, TypeError, AttributeError) as exc:
            common.fail(f"{follower} against {leader}: not compared: {type(exc).__name__}: {exc}")
            ok = False
            continue
        old, was = behind(there[0], here[0]), state.get(follower) if isinstance(state.get(follower), dict) else {}
        for app in sorted(set(there[0]) - set(here[0])):
            print(f"{follower}: no {app} answers there, at {leader} {max(there[0][app])[1]}", flush=True)
        seen = state[follower] = remembered(was, there, here, now)
        tell = {}
        for app, (new, rows, ids) in sorted(old.items()):
            print(f"{follower}: {app} {rows}, at {leader} {new}", flush=True)
            if app not in owners:
                print(f"{follower}: {app} is no project's of facts/projects.toml [apps]", flush=True)
            elif any(now - since >= STANDS_S and now - told >= AGAIN_S for since, told in (seen[app]["of"][i] for i in ids)):
                tell.setdefault(owners[app], {})[app] = (new, rows)
        try:
            common.write_state(path, state)
            for project, apps in sorted(tell.items()):
                if why := common.send(project, words(follower, leader, apps), over=True):
                    print(f"{project} did not take it: {why}", flush=True)
                    continue
                print(f"taken by {project}: {', '.join(sorted(apps))}", flush=True)
                for app in apps:
                    for i in old[app][2]:
                        seen[app]["of"][i][1] = now
                common.write_state(path, state)
        except OSError as exc:
            common.fail(f"the state {path} or the pace cannot be written: {exc}")
            return 1
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
