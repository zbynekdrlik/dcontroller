#!/usr/bin/env python3
"""dcontroller#259 -- one check of the rig lease, run every minute by rig-lease-watch.timer on dev1: a hold past
its declared time and a new ask are reported once each. Read-only for the lease: it only GETs the lease server.

What is reported is decided in rig_lease_watch_decision.py. A report goes to `airuleset.py notify --body <text>
--dedup-key <key>`; whether it reaches a phone is airuleset's policy. The answers `sent`, `suppressed` and `dedup`
mean it was handed over and it is remembered; anything else is logged and tried again by the next check.

Every decision is one line in the journal. Exit 1 when the lease was not read, the state could not be written or
a report was not handed over.

Environment (the defaults are dev1's; the tests set their own):
  RIG_LEASE_WATCH_URL    the lease answer, default http://127.0.0.1:8890/rig-lease.json
  RIG_LEASE_WATCH_STATE  what was reported, default <user state dir>/rig-lease-watch/reported.json
  RIG_AIRULESET          airuleset.py, default ~/devel/airuleset/airuleset.py
"""
from __future__ import annotations

import http.client
import json
import os
import subprocess
import sys
import urllib.request

sys.path.insert(0, os.path.dirname(os.path.realpath(__file__)))
import rig_lease_watch_decision as decision  # noqa: E402  (it puts this release's lease/ on sys.path)
import rig_lease_sidecar as rsc  # noqa: E402

DEFAULT_URL = "http://127.0.0.1:8890/rig-lease.json"
READ_TIMEOUT_S = 10
NOTIFY_TIMEOUT_S = 60
HANDED_OVER = ("sent", "suppressed", "dedup")


def state_path() -> str:
    home = os.environ.get("XDG_STATE_HOME") or os.path.join(os.path.expanduser("~"), ".local", "state")
    return os.environ.get("RIG_LEASE_WATCH_STATE") or os.path.join(home, "rig-lease-watch", "reported.json")


def airuleset_py() -> str:
    return os.environ.get("RIG_AIRULESET") or os.path.join(os.path.expanduser("~"), "devel", "airuleset",
                                                           "airuleset.py")


def fail(words: str) -> None:
    print(f"ERROR: {words}", file=sys.stderr, flush=True)


def read_lease(url: str):
    with urllib.request.urlopen(url, timeout=READ_TIMEOUT_S) as r:
        return json.load(r)


def load(path: str) -> set:
    """The ids reported so far. A lost or unreadable file is an empty one (said on stderr by read_json)."""
    ids = (rsc.read_json(path, "lease watch state") or {}).get("reported")
    return {i for i in ids if isinstance(i, str)} if isinstance(ids, list) else set()


def save(path: str, ids: set) -> None:
    os.makedirs(os.path.dirname(path) or ".", mode=0o700, exist_ok=True)
    rsc.write_json(path, {"reported": sorted(ids)})


def hand_over(report) -> tuple:
    """-> (handed over?, airuleset's word or what went wrong)."""
    cmd = [sys.executable, airuleset_py(), "notify", "--body", report.text, "--dedup-key", report.dedup_key]
    try:
        r = subprocess.run(cmd, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=NOTIFY_TIMEOUT_S)
    except (OSError, subprocess.TimeoutExpired) as exc:
        return False, f"{type(exc).__name__}: {exc}"
    word = (r.stdout.split() or [""])[-1]
    if r.returncode == 0 and word in HANDED_OVER:
        return True, word
    return False, f"notify rc {r.returncode}: {(r.stderr.strip() or r.stdout.strip() or 'no answer')[-300:]}"


def main() -> int:
    url, path = os.environ.get("RIG_LEASE_WATCH_URL") or DEFAULT_URL, state_path()
    reported = load(path)
    try:
        decided = decision.decide(read_lease(url), reported)
    except (OSError, ValueError, http.client.HTTPException) as exc:
        fail(f"the rig lease was not read from {url}: {type(exc).__name__}: {exc}")
        return 1
    for line in decided.lines:
        print(line, flush=True)
    ids, ok = set(decided.kept), True
    try:
        # Before any message: a state that cannot be written would repeat an ask with every new `at`.
        if decided.reports or ids != reported:
            save(path, ids)
        for report in decided.reports:
            done, word = hand_over(report)
            if done:
                ids.add(report.id)
                save(path, ids)
                print(f"{report.line}: reported ({word})", flush=True)
            else:
                ok = False
                fail(f"{report.line}: NOT reported, the next check tries again: {word}")
    except OSError as exc:
        fail(f"the state {path} cannot be written: {exc}")
        return 1
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
