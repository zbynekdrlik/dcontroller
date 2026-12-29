"""dcontroller#437 -- the sets that the sound of the release test goes through, by docs/work-locks.md: only one may work in a
set at a time, and work in it breaks the sound for a moment (29.12.2026: 3 ms of the tones). The test takes them as any
program does, reads them while it needs the sound, and gives them back. People come first: one who takes a set ends the test."""
from __future__ import annotations

import http.client
import urllib.parse
from datetime import datetime, timezone
from pathlib import Path

import rig_http

READ, TAKE, GIVE = "/api/locks", "/api/locks/take", "/api/locks/give"
READ_S = 3    # one read; `rig_release` asks again until SILENT_S are over
WRITE_S = 15  # a take whose answer is lost cannot be given back, so its answer is waited for
EVERY_S = 5   # between two reads: the contract asks for 10 s at most
SILENT_S = 10  # so long without an answer is a reason to stop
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


def in_the_way(answer, names: list) -> str:
    """Who has one of the locks NAMES, "" when nobody has."""
    return "; ".join(filter(None, map(holder, named(answer, names))))


class Sets:
    """The locks NAMES of one venue for one run, through PORTS (rig_test.Ports). KEPT holds the lease until it is given back:
    after a run that was killed they can be given back by hand."""

    def __init__(self, ports, url: str, address: str | None, names: list, who: str, client: str, kept: Path):
        self.ports, self.url, self.address, self.names, self.who, self.client = ports, url, address, names, who, client
        self.kept, self.lease, self.until = kept, "", 0

    def _tell(self, path: str, body: dict) -> dict:
        return self.ports.http_post(urllib.parse.urljoin(self.url, path), body, WRITE_S, self.client, self.address)

    def take(self, minutes: int, reason: str) -> str:
        """All of them or none -> until when; raises Held."""
        try:
            got = self._tell(TAKE, {"locks": self.names, "who": self.who, "reason": reason, "minutes": minutes})
        except rig_http.Refusal as exc:
            if exc.code == 409:
                raise Held(exc.words) from exc
            raise
        self.lease, self.until = got["lease"], got["until"]
        self.kept.write_text(self.lease + "\n", encoding="utf-8")
        return _utc(self.until)

    def lost(self) -> str:
        """Who has one of them in this run's place, "" while all of them are this run's; raises one of NOT_READ."""
        for lock in named(self.ports.http_json(urllib.parse.urljoin(self.url, READ), READ_S, self.address), self.names):
            of = lock["holder"] or {}
            if (lock["state"], of.get("who"), of.get("until")) != ("program", self.who, self.until):
                return holder(lock) or f"{lock['name']}: this test's hold is over"
        return ""

    def give(self) -> str:
        given = self._tell(GIVE, {"lease": self.lease})["given"]
        self.kept.unlink(missing_ok=True)
        return f"{', '.join(self.names)} given back" if given else f"{', '.join(self.names)}: the hold was over already"
