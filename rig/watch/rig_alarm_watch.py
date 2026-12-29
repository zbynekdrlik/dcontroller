#!/usr/bin/env python3
"""dcontroller#259 step 5 -- one look at every venue's alarms, run every 30 s by rig-alarm-watch.timer on dev1: each
start and each end goes once to the session that can act. Read-only for the venues: it only GETs their dcontroller.

It reads `/api/alarms` and `/api/changes` (the mDNS meter's alarms, for dstack) of every venue of
rig/facts/venues.toml, the way the rig test reads its readiness. What is an alarm, whom it is told and in which words
is decided in rig_alarm_watch_decision.py; sending and the pace shared with the lease watch are rig_watch_common.py.
One look sends one receiver one message, whatever it has to say. What nobody took stays in the state and is tried
again at every look, within the pace. A message that only says what is over leaves the last one of the pace to a start
(25.12.2026: a start waited 4 minutes behind ends).

The state is written before the first send and after each one taken: a look killed in a send may tell that once more, it
never swallows it.

What dcontroller's own trial of the alarms makes, or a test on a stream PC that somebody holds outside the plan of
events, is told to nobody (decision.keep, from the rig lease and `/api/events`). A lease or a plan that does not read keeps
nothing back; that the lease does not read is the lease watch's to say.

The owner's phone (decision.PAGES, `airuleset.py notify --dedup-key page:...`) is off until RIG_ALARM_WATCH_PAGES names
the kinds that may page.

The cursor of the mDNS relay this watch replaced is taken over once (then the file is renamed `.taken`), so nothing the
relay told is told twice.

Exit 1, with one ERROR line per cause, when a venue with a production was not read, a venue's changes were not read,
an alarm is with nobody, a page did not go out or the state could not be written.

Environment (the defaults are dev1's; the tests set their own):
  RIG_ALARM_WATCH_VENUES      the venues, default this release's facts/venues.toml
  RIG_ALARM_WATCH_STATE       the state, default <user state dir>/rig-alarm-watch/state.json
  RIG_ALARM_WATCH_PAGES       the kinds that page the owner, split by spaces, default none
  RIG_ALARM_WATCH_OLD_CURSOR  the replaced relay's cursor, default <user state dir>/dcontroller/mdns-relay.json
  the lease answer, the pace, the two commands and the checkout: rig_watch_common.py
"""
from __future__ import annotations

import errno
import http.client
import os
import sys
import time
import urllib.error
import urllib.parse
from dataclasses import dataclass
from pathlib import Path

HERE = os.path.dirname(os.path.realpath(__file__))
sys.path[:0] = [HERE, os.path.join(os.path.dirname(HERE), "bin")]
import rig_watch_common as common  # noqa: E402  (it puts this release's lease/ on sys.path)
import rig_alarm_watch_decision as decision  # noqa: E402
import rig_http  # noqa: E402
import rig_lease_resources as rlr  # noqa: E402
import rig_lease_sidecar as rsc  # noqa: E402
import rig_test_store as store  # noqa: E402

READ_TIMEOUT_S = 10
SEND_BUDGET_S = 180  # no send begins later in a look: hung sessions never keep the next look from the venues
READINESS = "/api/readiness"
NOT_READ = (OSError, ValueError, http.client.HTTPException)
NO_WAY = (errno.EHOSTUNREACH, errno.ENETUNREACH, errno.EHOSTDOWN)


def unreachable(exc: BaseException) -> bool:
    """Nothing answers at the box's address, as when its power is off; a refusal, a reset or a bad answer is a box that
    runs."""
    if isinstance(exc, urllib.error.URLError) and isinstance(exc.reason, BaseException):
        exc = exc.reason
    return isinstance(exc, TimeoutError) or getattr(exc, "errno", None) in NO_WAY


@dataclass(frozen=True)
class Box:
    url: str             # its page
    address: str | None  # where it is dialled when its name leads elsewhere
    lease: str           # its venue's group in the lease's table

    def get(self, path: str):
        return rig_http.get_json(self.url + path, READ_TIMEOUT_S, self.address)

    def page(self, name: str) -> str:
        """The page for the owner's phone."""
        return f"{self.url}/" + (f" (len zo siete v {name.upper()})" if self.address else "")

    def link(self) -> str:
        """Where a session on dev1 reads the alarms: the name alone leads to another venue's box when there is an
        address."""
        if self.address is None:
            return f"{self.url}/ (every page shows the open alarms; the list: {self.reach('/api/alarms')})"
        return f"{self.url}/ on the venue's network, from dev1 {self.reach('/api/alarms')}"

    def reach(self, path: str) -> str:
        """How PATH of the box is read from dev1."""
        if self.address is None:
            return self.url + path
        u = urllib.parse.urlsplit(self.url)
        return f"`curl --resolve {u.hostname}:{u.port or 443}:{self.address} {self.url}{path}`"


def boxes() -> dict:
    path = os.environ.get("RIG_ALARM_WATCH_VENUES") or store.VENUES
    out = {}
    for name, facts in store.load_venues(Path(path)).items():
        url = facts["readiness_url"]
        if not url.endswith(READINESS):
            raise store.StoreError(f"{path}: [{name}] readiness_url does not end with {READINESS}")
        out[name] = Box(url.removesuffix(READINESS), facts["readiness_address"], facts["lease"])
    return out


def load(path: str) -> dict:
    """{venue: Venue}; a lost or unreadable state is an empty one (one that does not read is said on stderr)."""
    raw, venues = rsc.read_json(path, "alarm watch state") or {}, {}
    for name, v in raw.items():
        try:
            venues[name] = decision.restore(v)
        except (KeyError, TypeError, ValueError, AttributeError) as exc:
            print(f"no alarm watch state of {name} in {path} ({type(exc).__name__}: {exc}) -- read as empty",
                  file=sys.stderr)
    return venues


def old_cursor(path: str) -> dict | None:
    raw = rsc.read_json(path, "mDNS relay cursor")
    try:
        return None if raw is None else decision.cursor_of(raw)
    except (KeyError, TypeError, ValueError) as exc:
        print(f"no mDNS relay cursor in {path} ({type(exc).__name__}: {exc}) -- not taken over", file=sys.stderr)
        return None


class Look:
    """One look: the venues' state, where it is kept and whether everything went well."""

    def __init__(self, path: str, venues: dict, rig: dict, now: int):
        self.path, self.venues, self.rig, self.now, self.ok = path, venues, rig, now, True
        self.heard: set = set()  # the venues whose box answered this look
        self.links = {name: box.link() for name, box in rig.items()}
        self.until = time.monotonic() + SEND_BUDGET_S

    def fail(self, words: str) -> None:
        self.ok = False
        common.fail(words)

    def save(self) -> None:
        common.write_state(self.path, {name: decision.stored(v) for name, v in self.venues.items()})

    def read(self, name: str) -> None:
        v, box = self.venues[name], self.rig[name]
        try:
            line = decision.answered(name, v, decision.alarms_of(box.get("/api/alarms")), self.now)
        except NOT_READ as exc:
            line, bad = decision.silent(name, v, f"{type(exc).__name__}: {exc}", unreachable(exc), self.now)
            if bad:
                self.fail(line)
            else:
                print(line, flush=True)
            return
        self.heard.add(name)
        print(line, flush=True)
        try:
            decision.changed(v, box.get("/api/changes"), self.now)
        except NOT_READ as exc:
            self.fail(f"{name}: its changes were not read, the mDNS alarms wait: {type(exc).__name__}: {exc}")

    def keep(self) -> None:
        """Hold back what dcontroller's own trial made, or a test on a stream PC somebody holds."""
        try:
            doc, table = common.read_lease(), rlr.load_table()
            atoms = {name: rlr.resolve([box.lease], table) for name, box in self.rig.items()}
            trials = {name: decision.trial_since(doc, a) for name, a in atoms.items()}
            tests = {name: decision.test_since(doc, a) for name, a in atoms.items()}
        except NOT_READ as exc:
            print(f"the rig lease was not read, nothing is kept back: {type(exc).__name__}: {exc}", flush=True)
            trials, tests = {}, {}
        for name, v in self.venues.items():
            trial, test = trials.get(name), self.tested(name, tests.get(name))
            since = min((t for t in (trial, test) if t is not None), default=None)
            if kept := decision.keep(v, since, name in self.heard):
                what = "a test on the held stream PC" if trial is None else "a trial of the alarms"
                print(f"kept: {what} made it: {_names([(name, r) for r in kept])}", flush=True)

    def tested(self, name: str, since: int | None) -> int | None:
        """decision.tested; the plan is read only while a hold or the minutes after one count."""
        v, event = self.venues[name], True
        if since is None and v.test is None:
            return None
        try:
            event = decision.event_runs(self.rig[name].get("/api/events"))
        except NOT_READ as exc:
            print(f"{name}: its plan of events was not read, no test keeps anything back: {type(exc).__name__}: {exc}", flush=True)
        return decision.tested(v, since, event, self.now)

    def send(self, to: str, items: list, why_not: dict) -> str:
        """"" once TO took ITEMS as one message, else why it did not."""
        over = all(decision.waits(r) for _, r in items)
        why = common.send(to, decision.message(to, items, why_not, self.links), over)
        if not why:
            for _, r in items:
                decision.taken(r, to)
            self.save()
            print(f"taken by {to}: {_names(items)}", flush=True)
        return why

    def tell(self) -> None:
        batches: dict = {}
        for name, r in decision.due(self.venues):
            batches.setdefault(decision.receiver(r), []).append((name, r))
        ours, why_not = batches.pop(common.US, []), {}
        for to, items in batches.items():
            why = self.send(to, items, {}) if time.monotonic() < self.until else "no time left in this look"
            if not why:
                continue
            why_not[to] = why
            wait = [x for x in items if why in (common.TOO_OFTEN, common.KEPT) and decision.waits(x[1])]
            if wait:
                print(f"waits for {to} ({why}): {_names(wait)}", flush=True)
            ours += [x for x in items if x not in wait]
        if ours:
            ours.sort(key=lambda x: x[1].end is not None)
            why = self.send(common.US, ours, why_not)
            if why == common.KEPT:
                print(f"waits for {common.US} ({why}): {_names(ours)}", flush=True)
            elif why:
                others = "".join(f"; {to}: {w}" for to, w in why_not.items())
                self.fail(f"nobody took it, the next look tries again: {_names(ours)}: {common.US}: {why}{others}")

    def page(self, on: list) -> None:
        for name, v in self.venues.items():
            now = common.clock()
            for page, lasting in decision.pages_due(v, on, now):
                if time.monotonic() >= self.until:
                    return
                check, what = f"{page.kind}-{name}", f"{name} {', '.join(r.key for r in lasting)}"
                if not common.take_try(f"the owner's phone: {check}"):
                    print(f"the page of {what} waits: {common.TOO_OFTEN}", flush=True)
                    continue
                word, why = common.notify("--body", decision.page_text(name, lasting, page, self.rig[name].page(name)),
                                          "--dedup-key", f"page:{check}:{lasting[0].start}")
                if word == "dedup":  # one page per check in 10 minutes: another alarm of this kind had it
                    print(f"the page of {what} waits: {check} paged within 10 minutes", flush=True)
                elif word in ("sent", "suppressed"):
                    for r in lasting:
                        r.paged_at = now
                    self.save()
                    if word == "sent":
                        print(f"the owner's phone has {what}", flush=True)
                    else:
                        self.fail(f"the page of {what} was suppressed: airuleset's policy does not let it out")
                else:
                    self.fail(f"the page of {what} did not go out: {why or f'notify said {word or chr(63)}'}")


def _names(items: list) -> str:
    return ", ".join(f"{name} {r.key} {'started' if r.end is None else 'ended'}" for name, r in items)


def main() -> int:
    now, path = int(time.time()), common.state_file("RIG_ALARM_WATCH_STATE", "rig-alarm-watch", "state.json")
    try:
        rig = boxes()
    except store.StoreError as exc:
        common.fail(f"the venues were not read: {exc}")
        return 1
    before = load(path)
    relay = common.state_file("RIG_ALARM_WATCH_OLD_CURSOR", "dcontroller", "mdns-relay.json")
    new = [name for name in rig if name not in before]
    cursor = old_cursor(relay) if new else None
    look = Look(path, {name: before.get(name) or decision.new_venue(now, cursor) for name in rig}, rig, now)
    try:
        on = decision.pages_on(os.environ.get("RIG_ALARM_WATCH_PAGES", ""))
    except ValueError as exc:
        on = []
        look.fail(f"RIG_ALARM_WATCH_PAGES: {exc}: nothing pages")
    for name in rig:
        look.read(name)
    look.keep()
    try:
        look.save()
        if cursor:
            os.replace(relay, relay + ".taken")
        look.page(on)
        look.tell()
        for v in look.venues.values():
            decision.forget(v)
        look.save()
    except OSError as exc:
        look.fail(f"the state {path} or the pace cannot be written: {exc}")
    return 0 if look.ok else 1


if __name__ == "__main__":
    sys.exit(main())
