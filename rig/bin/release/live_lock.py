"""dcontroller#437 -- the sets that the sound of the release test goes through, by docs/work-locks.md: only one may work in a
set at a time, and work in it breaks the sound for a moment (29.12.2026: 3 ms of the tones). The test takes them as any
program does, reads them while it needs the sound, and gives them back. People come first: one who takes a set ends the test."""
from __future__ import annotations

import http.client
import json
import time
import urllib.error
import urllib.parse
from datetime import datetime, timezone
from pathlib import Path

import rig_http

READ, TAKE, GIVE = "/api/locks", "/api/locks/take", "/api/locks/give"
READ_S = 3    # one read; `rig_release` asks again until SILENT_S are over
WRITE_S = 15  # a take whose answer is lost cannot be given back, so its answer is waited for
EVERY_S = 5   # between two reads: the contract asks for 10 s at most
SILENT_S = 10  # so long without an answer is a reason to stop
KEPT = "lock-lease"  # the file in a run's folder that holds what gives its sets back, until they are
NOT_READ = (OSError, http.client.HTTPException, ValueError, KeyError, TypeError)


class Held(Exception):
    """Somebody has one of the sets, or an event begins too soon: dcontroller's own words."""


def _utc(at: int) -> str:
    return datetime.fromtimestamp(at, timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def named(answer, names: list) -> list:
    """The locks NAMES of an ANSWER of `GET /api/locks`; raises one of NOT_READ when it does not say one of them."""
    found = {lock["id"]: lock for lock in answer["locks"]}
    if missing := [name for name in names if name not in found]:
        raise ValueError(f"it knows no lock {', '.join(missing)}")
    return [found[name] for name in names]


def holder(lock: dict) -> str:
    """Whose LOCK is, "" when it is free."""
    if lock["state"] == "free":
        return ""
    of = lock["holder"]
    return f"{lock['name']} is held by {of['who']}: {of['reason']}" + (f", until {_utc(of['until'])}" if of["until"] else "")


def held(answer, names: list) -> list:
    """Those of the locks NAMES that somebody has; each one's `holder` can say who."""
    return [lock for lock in named(answer, names) if holder(lock)]


def _not_begun(exc: OSError) -> bool:
    """dcontroller did not do what it was asked, it only starts: it said so (5xx), or the question never left (a URLError: behind
    the box's proxy a dcontroller that is down is a closed connection, not a refused one)."""
    if isinstance(exc, urllib.error.URLError):
        return not isinstance(exc.reason, TimeoutError)
    return isinstance(exc, rig_http.Answered) and exc.code >= 500


class Sets:
    """The locks NAMES of one venue for one run, through PORTS (rig_test.Ports). REASON is this run's alone. KEPT, a file, holds
    the lease until it is given back, for a run that is killed (`give_left`)."""

    def __init__(self, ports, url: str, address: str | None, names: list, who: str, reason: str, client: str, kept: Path):
        self.ports, self.url, self.address, self.names, self.who, self.client = ports, url, address, names, who, client
        self.reason, self.kept, self.lease, self.until = reason, kept, "", 0

    def _tell(self, path: str, body: dict) -> dict:
        return self.ports.http_post(urllib.parse.urljoin(self.url, path), body, WRITE_S, self.client, self.address)

    def _read(self) -> list:
        return named(self.ports.http_json(urllib.parse.urljoin(self.url, READ), READ_S, self.address), self.names)

    def take(self, minutes: int) -> str:
        """All of them or none -> until when; raises Held, or one of NOT_READ (then `lease` says whether they are held)."""
        until = self.ports.monotonic() + SILENT_S
        while not self.lease:
            try:
                got = self._tell(TAKE, {"locks": self.names, "who": self.who, "reason": self.reason, "minutes": minutes})
                self.lease, self.until = got["lease"], got["until"]
            except OSError as exc:
                if isinstance(exc, rig_http.Refusal) and exc.code == 409:
                    raise Held(exc.words) from exc
                if not _not_begun(exc) or self.ports.monotonic() >= until:
                    raise
                self.ports.sleep(1.0)
        self.kept.write_text(json.dumps({"lease": self.lease, "until": self.until, "locks": self.names, "url": self.url,
                                         "address": self.address}) + "\n", encoding="utf-8")
        return _utc(self.until)

    def unanswered(self) -> str:
        """Until when a take whose answer never came holds one of them all the same, "" when it does not or does not say."""
        try:
            return next((_utc(of["until"]) for of in (lock["holder"] or {} for lock in self._read())
                         if (of.get("who"), of.get("reason")) == (self.who, self.reason)), "")
        except NOT_READ:
            return ""

    def lost(self) -> str:
        """Who has one of them in this run's place, "" while all of them are this run's; raises one of NOT_READ."""
        for lock in self._read():
            of = lock["holder"] or {}
            if (lock["state"], of.get("who"), of.get("until")) != ("program", self.who, self.until):
                return holder(lock) or f"{lock['name']}: this test's hold is over"
        return ""

    def give(self) -> str:
        given = self._tell(GIVE, {"lease": self.lease})["given"]
        self.lease = ""
        self.kept.unlink(missing_ok=True)
        return f"{', '.join(self.names)} given back" if given else f"{', '.join(self.names)}: the hold was over already"


def give_left(kept: Path, client: str) -> str:
    """The sets that a killed run left held, given back by what it KEPT, which goes with it: also when their time is over, or
    when it cannot be used -> what to say, "" when it left none."""
    try:
        held = json.loads(kept.read_text(encoding="utf-8"))
        names, until, address = ", ".join(held["locks"]), _utc(held["until"]), held["address"]
        url, body = urllib.parse.urljoin(held["url"], GIVE), {"lease": held["lease"]}
    except FileNotFoundError:
        return ""
    except NOT_READ as exc:
        kept.unlink(missing_ok=True)
        return f"it held a set, and what gives it back could not be used: {type(exc).__name__}: free by itself when its time is over"
    if held["until"] <= time.time():
        kept.unlink(missing_ok=True)
        return f"{names}: the hold is over by itself since {until}"
    try:
        given = rig_http.post_json(url, body, READ_S, client, address)["given"]
        kept.unlink(missing_ok=True)
    except NOT_READ as exc:
        return f"{names} may be held until {until}: not given back yet ({type(exc).__name__}: {exc}); {kept} has the lease"
    return f"{names} given back" if given else f"{names}: the hold was over already"
