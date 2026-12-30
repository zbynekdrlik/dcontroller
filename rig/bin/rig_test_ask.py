#!/usr/bin/env python3
"""dcontroller#259 step 4 -- a release of another project asks for a venue's release test: wait until nobody holds the
venue nor a set its sound goes through, start the test through the rig server, follow its report, end by its verdict. The lane any project starts it by:
.github/workflows/release-test.yml. It runs on the rig server's machine, as its account (the token of a start is read here).

  rig-test-ask --venue snv [--youtube] --caller <project>@<version> [--wait-min 120] --out <dir>

Exit 0 = the test passed; 1 = it measured a fault; 2 = nothing proven: refused, the rig held to the end of the wait, an
error of the test or of this program, no report. `<dir>/report.json` is the last report read, as GET /rig-test.json lists it,
whenever there is one; with $GITHUB_STEP_SUMMARY it is written there in words too.

Nothing is started while an event runs at the venue or begins before the longest test would be off the rig (its
dcontroller's plan of events), nor while the plan or the lease cannot be read. A holder that is dead (`stale`) is not waited
for: the test's own acquire takes the lease over. A test that ended only because somebody took the rig or a set between the
look and its start is asked for again, RACES times at most; nothing else is measured twice. A program that holds a set
the test waits for is told once (release/ask_holder.py): it cannot see this wait. This program's own end never stops a
started test: the test puts the rig back itself.
"""
from __future__ import annotations

import argparse
import http.client
import json
import os
import re
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path

HERE = Path(os.path.realpath(__file__)).parent
sys.path[:0] = [str(HERE), str(HERE.parent / "lease")]
import rig_http  # noqa: E402
import rig_test_routes as rtr  # noqa: E402
from release import ask_holder, live_lock  # noqa: E402

store = rtr.store

SERVER = "http://127.0.0.1:8890"
POLL_S = 20
HTTP_S = 30
ROOM_S = 7500  # before an event: longer than a release test may hold the rig (rig_release.hold_s), so it is back by then
RACES = 3  # so many tests that found the rig taken: the look and the test's own lease do not agree
READINESS, EVENTS = "/api/readiness", "/api/events"
AWAY_S = 600  # the rig server restarts in seconds; one that is away for this long is not coming back by itself
TEST_MAX_S = rtr.RELEASE_MAX_S + rtr.RELEASE_STOP_GRACE_S  # the unit's own end
WAIT_MAX_MIN = 600
CALLER = re.compile(r"[A-Za-z0-9][A-Za-z0-9._/@+-]{0,79}", re.ASCII)
MAX_ANSWER = 16 * 1024 * 1024


class Away(Exception):
    """The rig server gave no usable answer: why."""


class Lost(Away):
    """No usable answer to a request the server may have taken."""


class NoToken(Exception):
    """This machine has no usable token of a start: waiting does not help."""


class RigServer:
    """The two routes of the rig server (lease/rig_test_routes.py)."""

    def __init__(self, url: str, token_file: str):
        self.url, self.token_file = url.rstrip("/"), token_file

    def _ask(self, request: urllib.request.Request) -> tuple[int, dict]:
        try:
            with urllib.request.urlopen(request, timeout=HTTP_S) as r:
                status, raw = r.status, r.read(MAX_ANSWER)
        except urllib.error.HTTPError as exc:
            with exc:
                status, raw = exc.code, exc.read(MAX_ANSWER)
        except (OSError, ValueError, http.client.HTTPException) as exc:
            never_sent = isinstance(getattr(exc, "reason", exc), ConnectionRefusedError)
            raise (Away if never_sent else Lost)(f"no answer of the rig server: {exc}") from exc
        try:
            answer = json.loads(raw)
        except ValueError as exc:
            raise Lost(f"no answer of the rig server in JSON (HTTP {status})") from exc
        if not isinstance(answer, dict):
            raise Lost(f"no JSON object from the rig server (HTTP {status})")
        return status, answer

    def listing(self) -> dict:
        status, answer = self._ask(urllib.request.Request(self.url + rtr.LIST_PATH))
        if status != 200 or not isinstance(answer.get("runs"), list):
            raise Away(f"no answer of the rig server with its tests: HTTP {status} {answer.get('error', '')}".rstrip())
        return answer

    def start(self, body: dict) -> tuple[int, dict]:
        try:
            token = Path(self.token_file).read_text(encoding="utf-8").strip()
        except OSError as exc:
            raise NoToken(f"the token of a start is not readable: {exc.strerror}") from exc
        if not re.fullmatch(r"[!-~]+", token):  # its text would stand in the exception of the request, in a public log
            raise NoToken("the token of a start is no token")
        return self._ask(urllib.request.Request(self.url + rtr.START_PATH, json.dumps(body).encode(), {
            "Content-Type": "application/json", "Authorization": f"Bearer {token}"}))


def venue_url(readiness_url: str, path: str) -> str:
    if not readiness_url.endswith(READINESS):
        raise store.StoreError(f"the venue's readiness_url does not end with {READINESS}")
    return readiness_url.removesuffix(READINESS) + path


def events_of(url: str, address: str | None) -> dict:
    """The venue's plan of events, from its own dcontroller."""
    try:
        return rig_http.get_json(url, HTTP_S, address)
    except (OSError, ValueError, http.client.HTTPException) as exc:
        raise Away(f"no answer with the plan of events: {exc}") from exc


def sets_in_the_way(url: str, address: str | None, names: list) -> list:
    """The sets the test needs that somebody works in (their locks at the venue's dcontroller)."""
    if not names:
        return []
    try:
        return live_lock.held(rig_http.get_json(url, HTTP_S, address), names)
    except live_lock.NOT_READ as exc:
        raise Away(f"no answer with the venue's locks: {type(exc).__name__}: {exc}") from exc


def an_event(plan) -> str:
    """Why the plan of events leaves no room for a test now, "" when it does."""
    unclear = "the plan of events does not say whether there is room for a test"
    if not isinstance(plan, dict) or not isinstance(plan.get("now"), int) or not isinstance(plan.get("stop"), bool) or "next" not in plan:
        return unclear
    if plan["stop"]:
        return "an event runs"
    after = plan["next"]
    if after is None:
        return ""
    if not isinstance(after, dict) or not isinstance(after.get("start"), int):
        return unclear
    if after["start"] - plan["now"] < ROOM_S:
        return f"the event {after.get('name')} begins {after.get('day')} at {after.get('from')}"
    return ""


def in_the_way(listing: dict, venue: str) -> str:
    """Why the venue is not free now, "" when it is. What cannot be read is never free."""
    leases = listing.get("leases")
    if not isinstance(leases, dict):
        return str(listing.get("leases_error") or "the rig server did not say who holds the venue")
    holders = [h for h in leases.get(venue, {}).get("holders", []) if h.get("stale") is not True]
    return "; ".join(f"{h.get('repo')} holds {', '.join(h.get('resources') or [])}"
                     + (f" ({h['job']})" if h.get("job") else "")
                     + (f", expected back {h['expected_release_at']}" if h.get("expected_release_at") else "")
                     for h in holders)


def started_since(listing: dict, seen: set, body: dict) -> str | None:
    """The test that runs now, did not in SEEN and is what BODY asked for: a start whose answer was lost."""
    running = {r.get("id") for r in listing.get("running") or []}
    return next((str(r["id"]) for r in listing["runs"]
                 if r.get("id") in running - seen and r.get("venue") == body["venue"] and r.get("kind") == body["kind"]
                 and (r.get("youtube") is True) == (body.get("youtube") is True)), None)


def ask(server: RigServer, events, venue: str, youtube: bool, wait_s: float, *, sets=list, tell=lambda held, left_s: [],
        now=time.monotonic, sleep=time.sleep, say=print) -> tuple:
    """EVENTS reads the venue's plan of events, SETS the sets the test needs that somebody works in. TELL lets their holders
    know, once only they are in the way, for how long the test still waits -> its lines for the log.
    -> (the exit code, the last report read or None)."""
    body = {"venue": venue, "kind": "release", **({"youtube": True} if youtube else {})}
    until, told, report, races = now() + wait_s, None, None, 0
    seen = None  # the tests there were when a start was sent whose answer is still missing
    while True:
        try:
            listing = server.listing()
            run_id = started_since(listing, seen, body) if seen is not None else None
            seen = None
            why = "" if run_id else an_event(events()) or in_the_way(listing, venue)
            if not run_id and not why and (held := sets()):
                why = "; ".join(map(live_lock.holder, held))
                for line in tell(held, until - now()):
                    say(line)
            if not run_id and not why:
                try:
                    status, answer = server.start(body)
                except Lost:
                    seen = {r.get("id") for r in listing["runs"]}
                    raise
                if status == 202:
                    run_id = str(answer.get("id"))
                elif status == 409:
                    why = str(answer.get("error"))
                else:
                    say(f"the rig server refused the start: HTTP {status} {answer.get('error', '')}")
                    return 2, report
            if run_id:
                say(f"the release test {run_id} started")
                code, report = follow(server, run_id, now=now, sleep=sleep, say=say)
                if report is None or not store.rig_was_held(report):
                    return code, report
                races += 1
                why = "somebody took the rig or a set before the test could"
                if races == RACES:
                    say(f"{why}, {RACES} times")
                    return 2, report
        except NoToken as exc:
            say(str(exc))
            return 2, report
        except Away as exc:
            why = str(exc)
        if now() >= until:
            say(f"{venue} did not come free in {wait_s / 60:.0f} min: {why}")
            return 2, report
        if why != told:
            say(f"waiting for {venue}: {why}")
            told = why
        sleep(POLL_S)


def follow(server: RigServer, run_id: str, *, now, sleep, say) -> tuple:
    """The started test to its end, each step said as it is done -> (the exit code, the report or None)."""
    began = answered = now()
    said, report = 0, None
    while True:
        sleep(POLL_S)
        try:
            found = next((r for r in server.listing()["runs"] if r.get("id") == run_id), None)
            if found is None:
                raise Away(f"no answer of the rig server about {run_id}")
        except Away as exc:
            if now() - answered >= AWAY_S:
                say(f"{exc}; the test goes on without us and puts the rig back itself")
                return 2, report
            continue
        answered, report = now(), found
        steps = report.get("steps") or []
        for step in steps[said:]:
            say(f"{'ok  ' if step.get('ok') is True else 'FAIL'} {step.get('step')}")
            for line in step.get("lines") or []:
                say(f"       {line}")
        said = len(steps)
        if report.get("ended") is not None:
            say(f"{run_id}: {report.get('verdict')}")
            return {"pass": 0, "fail": 1}.get(report.get("verdict"), 2), report
        if now() - began >= TEST_MAX_S:
            say(f"{run_id} did not end in {TEST_MAX_S // 60} min")
            return 2, report


def summary(caller: str, report: dict | None) -> str:
    """The run's page on GitHub: the verdict and every fault in the report's own words."""
    if report is None:
        return f"## Release test for {caller}: nothing measured\n\nWhy: the run's log.\n"
    faults = [s for s in report.get("steps") or [] if s.get("ok") is not True]
    out = [f"## Release test for {caller}: {report.get('verdict') or 'no end'}", "",
           f"`{report.get('id')}`, {report.get('started')} to {report.get('ended')}", ""]
    out += [f"- {'ok' if s.get('ok') is True else '**FAIL**'} {s.get('step')}" for s in report.get("steps") or []]
    for s in faults:
        out += ["", f"### {s.get('step')}", "", "```", *[str(line).replace("```", "'''") for line in s.get("lines") or []], "```"]
    return "\n".join(out) + "\n"


def _caller(text: str) -> str:
    if not CALLER.fullmatch(text):
        raise argparse.ArgumentTypeError("a project and its version, like restreamer@1.4.2")
    return text


def _venue(text: str) -> str:
    if text not in store.load_venues():
        raise argparse.ArgumentTypeError("no venue of facts/venues.toml")
    return text


def _wait(text: str) -> int:
    if not text.isdecimal() or not 1 <= int(text) <= WAIT_MAX_MIN:
        raise argparse.ArgumentTypeError(f"whole minutes from 1 to {WAIT_MAX_MIN}")
    return int(text)


def cli(argv: list | None = None) -> int:
    p = argparse.ArgumentParser(prog="rig-test-ask", description="Ask for a venue's release test and end by its verdict.")
    p.add_argument("--venue", required=True, type=_venue)
    p.add_argument("--youtube", action="store_true", help="with YouTube's own recording")
    p.add_argument("--caller", required=True, type=_caller, help="who asks: <project>@<version>")
    p.add_argument("--wait-min", type=_wait, default=120, help="how long to wait for a free venue (default 120)")
    p.add_argument("--out", required=True, help="the directory report.json is written to")
    p.add_argument("--server", default=SERVER, help=argparse.SUPPRESS)
    p.add_argument("--readiness-url", help=argparse.SUPPRESS)
    a = p.parse_args(argv)
    facts = store.load_venues()[a.venue]
    events, locks = (venue_url(a.readiness_url or facts["readiness_url"], path) for path in (EVENTS, live_lock.READ))
    names = (facts["release"] or {}).get("locks", [])
    address = None if a.readiness_url else facts["readiness_address"]

    def say(line: str) -> None:
        print(line, flush=True)

    say(f"release test of {a.venue}{' with YouTube' if a.youtube else ''} for {a.caller}")
    code, report = ask(RigServer(a.server, rtr.default_token_file()), lambda: events_of(events, address), a.venue,
                       a.youtube, a.wait_min * 60, sets=lambda: sets_in_the_way(locks, address, names),
                       tell=ask_holder.Holders(a.venue, a.caller).tell, say=say)
    if report is not None:
        Path(a.out).mkdir(parents=True, exist_ok=True)
        Path(a.out, "report.json").write_text(json.dumps(report, indent=1) + "\n", encoding="utf-8")
    if os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as f:
            f.write(summary(a.caller, report))
    return code
