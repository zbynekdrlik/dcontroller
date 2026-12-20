#!/usr/bin/env python3
"""dcontroller#259 -- one check of the rig lease, run every minute by rig-lease-watch.timer on dev1: a hold past its
declared time and a new ask each go to one session that can act. Read-only for the lease: it only GETs the lease
server.

What is reported, to whom and when is decided in rig_lease_watch_decision.py; airuleset chose the way
(airuleset#1498). A report is sent with `peer_channel.py send --project dcontroller --to <project>`, the text on
stdin: exit 0 means a live session took it, anything else and the next receiver is asked. Once taken it is never sent
again. Until then every check tries it again, at most decision.TRIES times in 10 minutes per receiver, all reports
together; a receiver that did not take one is not asked again in the same check.

A hold no session took for 30 minutes goes into the owner's footer (`airuleset.py notify --owner-notice`), one line
for all such holds; it is cleared as soon as there is none. Without a readable state it is cleared too, because it may
still be there.

The state is written before each send, so a check killed in one has counted that try. What was sent in a check
killed before it saw the answer may come once more, it is never swallowed.

Every decision is one line in the journal. Exit 1 when the lease was not read, the state could not be written, a
report is with nobody or the owner's line was not changed.

Environment (the defaults are dev1's; the tests set their own):
  RIG_LEASE_WATCH_URL       the lease answer, default http://127.0.0.1:8890/rig-lease.json
  RIG_LEASE_WATCH_STATE     the state, default <user state dir>/rig-lease-watch/reported.json
  RIG_PEER_CHANNEL          peer_channel.py, default ~/devel/airuleset/peer_channel.py
  RIG_AIRULESET             airuleset.py, default ~/devel/airuleset/airuleset.py
  RIG_DCONTROLLER_CHECKOUT  the project whose footer shows the owner's line, default ~/devel/dcontroller
"""
from __future__ import annotations

import dataclasses
import http.client
import json
import os
import subprocess
import sys
import time
import urllib.request

sys.path.insert(0, os.path.dirname(os.path.realpath(__file__)))
import rig_lease_watch_decision as decision  # noqa: E402  (it puts this release's lease/ on sys.path)
import rig_lease_sidecar as rsc  # noqa: E402

DEFAULT_URL = "http://127.0.0.1:8890/rig-lease.json"
READ_TIMEOUT_S = 10
PEER_TIMEOUT_S = 30  # a hung session holds peer_channel.py for 12 s
NOTIFY_TIMEOUT_S = 60
OWNER_SLUG = "rig-lease-overdue"
OWNER = "the owner"  # the tries of the owner's line are counted beside the receivers'
TOO_OFTEN = f"tried {decision.TRIES} times in the last {decision.TRIES_WINDOW_S // 60} minutes"


@dataclasses.dataclass
class State:
    taken: set          # the ids a session took, while they are listed
    since: dict         # {id: when it was first tried} of the holds nobody took
    tries: dict         # {receiver: [when it was asked, ...]} of the last 10 minutes
    notice: str | None  # the owner's line that is up, "" for none, None when that is not known


def _path(variable: str, *default: str) -> str:
    return os.environ.get(variable) or os.path.join(os.path.expanduser("~"), *default)


def state_path() -> str:
    home = os.environ.get("XDG_STATE_HOME") or os.path.join(os.path.expanduser("~"), ".local", "state")
    return os.environ.get("RIG_LEASE_WATCH_STATE") or os.path.join(home, "rig-lease-watch", "reported.json")


def fail(words: str) -> None:
    print(f"ERROR: {words}", file=sys.stderr, flush=True)


def read_lease(url: str):
    with urllib.request.urlopen(url, timeout=READ_TIMEOUT_S) as r:
        return json.load(r)


def load(path: str) -> State:
    """A lost or unreadable file is an empty state (a file that does not read is said on stderr)."""
    raw = rsc.read_json(path, "lease watch state")
    if raw is not None:
        try:
            return State({str(i) for i in raw["taken"]}, {i: int(t) for i, t in raw["since"].items()},
                         {to: [int(t) for t in ts] for to, ts in raw["tries"].items()},
                         None if raw["notice"] is None else str(raw["notice"]))
        except (KeyError, TypeError, ValueError, AttributeError) as exc:
            print(f"no lease watch state in {path} ({type(exc).__name__}: {exc}) -- read as empty", file=sys.stderr)
    return State(set(), {}, {}, None)


def save(path: str, state: State) -> None:
    os.makedirs(os.path.dirname(path) or ".", mode=0o700, exist_ok=True)
    rsc.write_json(path, dict(dataclasses.asdict(state), taken=sorted(state.taken)))


def run(args: list, timeout_s: int, text: str = "") -> tuple:
    """-> (the last word it printed, "") of a Python command that ended with 0, else ("", what went wrong)."""
    try:
        r = subprocess.run([sys.executable, *args], input=text, capture_output=True, encoding="utf-8",
                           errors="replace", timeout=timeout_s)
    except subprocess.TimeoutExpired:
        return "", f"no answer within {timeout_s} s"
    except OSError as exc:
        return "", f"{type(exc).__name__}: {exc}"
    if r.returncode == 0:
        return (r.stdout.split() or [""])[-1], ""
    return "", ((r.stderr.strip() or r.stdout.strip()).splitlines() or [f"exit {r.returncode}"])[-1][:200]


def to_a_session(report, state: State, path: str, now: int, silent: dict) -> str:
    """"" once a session took REPORT, else why none did. SILENT is {receiver: why it did not take one} of this check."""
    asked = []
    for to, text in report.messages:
        if to not in silent and not decision.may_try(state.tries.get(to, []), now):
            silent[to] = TOO_OFTEN
        if to not in silent:
            state.tries[to] = [*state.tries.get(to, []), now]
            save(path, state)
            _, why = run(["-I", _path("RIG_PEER_CHANNEL", "devel", "airuleset", "peer_channel.py"), "send",
                          "--project", decision.MANAGER, "--to", to], PEER_TIMEOUT_S, text)
            if not why:
                state.taken.add(report.id)
                state.since.pop(report.id, None)
                save(path, state)
                print(f"{report.line}: taken by {to}" + (f" ({'; '.join(asked)})" if asked else ""), flush=True)
                return ""
            silent[to] = why
        asked.append(f"{to}: {silent[to]}")
    return "; ".join(asked)


def to_the_owner(line: str, state: State, path: str, now: int) -> str:
    """Make LINE the owner's one ("" = none). "" when it is, else what went wrong."""
    if line == state.notice:
        return ""
    if line:
        if not decision.may_try(state.tries.get(OWNER, []), now):
            return f"the owner's line was not put up: {TOO_OFTEN}"
        state.tries[OWNER] = [*state.tries.get(OWNER, []), now]
        state.notice = None  # from here until notify has answered nobody knows whether it is up
        save(path, state)
    args = ["--body", line, "--owner-notice", OWNER_SLUG] if line else ["--clear-owner-notice", OWNER_SLUG]
    word, why = run([_path("RIG_AIRULESET", "devel", "airuleset", "airuleset.py"), "notify", *args,
                     "--cwd", _path("RIG_DCONTROLLER_CHECKOUT", "devel", "dcontroller")], NOTIFY_TIMEOUT_S)
    if not why and line and word not in ("sent", "suppressed"):  # notify ends with 0 when its send failed, too
        why = f"notify said {word or 'nothing'}"
    if why:
        return f"the owner's line was not {'put up' if line else 'cleared'}, the next check tries again: {why}"
    state.notice = line
    save(path, state)
    print(f"the owner's line: {line or 'none'}", flush=True)
    return ""


def main() -> int:
    url, path, now = os.environ.get("RIG_LEASE_WATCH_URL") or DEFAULT_URL, state_path(), int(time.time())
    before = load(path)
    try:
        decided = decision.decide(read_lease(url), before.taken)
    except (OSError, ValueError, http.client.HTTPException) as exc:
        fail(f"the rig lease was not read from {url}: {type(exc).__name__}: {exc}")
        return 1
    for line in decided.lines:
        print(line, flush=True)
    tries = {to: decision.recent(ts, now) for to, ts in before.tries.items()}
    state = State(decided.kept, {r.id: min(before.since.get(r.id, now), now) for r in decided.reports if r.owner},
                  {to: ts for to, ts in tries.items() if ts}, before.notice)
    try:
        if state != before:
            save(path, state)
        silent: dict = {}
        left = [(r, why) for r in decided.reports if (why := to_a_session(r, state, path, now, silent))]
        problem = to_the_owner(decision.owner_line([r for r, _ in left], state.since, now), state, path, now)
    except OSError as exc:
        fail(f"the state {path} cannot be written: {exc}")
        return 1
    ok = not problem
    for report, why in left:
        if report.owner and report.owner in (state.notice or ""):
            print(f"{report.line}: the owner has it, no session took it: {why}", flush=True)
        else:
            ok = False
            fail(f"{report.line}: nobody took it, the next check tries again: {why}")
    if problem:
        fail(problem)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
