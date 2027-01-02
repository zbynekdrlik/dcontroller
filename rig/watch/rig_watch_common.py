#!/usr/bin/env python3
"""mcontrol#259 -- what every watch of the rig shares (rig_lease_watch.py, rig_alarm_watch.py): a message to a
project's live session, airuleset's `notify`, the one pace of both, the small state files and the words.

A session takes 6 messages in 10 minutes from mcontrol, its own session's included (airuleset's peer_policy.py),
so all watches TOGETHER ask one receiver at most TRIES times in 10 minutes: the pace is one file under a lock, written
before each send. A try counts even when it failed: a hung session has taken the text and never says so.

Environment (the defaults are dev1's; the tests set their own):
  RIG_LEASE_WATCH_URL       the lease answer, default http://127.0.0.1:8890/rig-lease.json
  RIG_WATCH_PACE            the shared pace, default <user state dir>/rig-watch/pace.json
  RIG_PEER_CHANNEL          peer_channel.py, default ~/devel/airuleset/peer_channel.py
  RIG_AIRULESET             airuleset.py, default ~/devel/airuleset/airuleset.py
  RIG_MCONTROL_CHECKOUT  the project notify speaks for, default ~/devel/mcontrol
"""
from __future__ import annotations

import json
import os
import subprocess
import sys
import time
import urllib.request
from datetime import datetime
from zoneinfo import ZoneInfo

sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(os.path.realpath(__file__))), "lease"))
import rig_lease_booking as rlb  # noqa: E402
import rig_lease_sidecar as rsc  # noqa: E402

US = "mcontrol"
# A project's old name on the peer channel -> its name now (#427). A hold, a venue's older server or an alarm told before may
# still say the old one, and a message to it reaches nobody. A line goes once nothing says it any more.
RENAMED = {"camera-box": "mediabox", "dcontroller": "mcontrol"}
TRIES, TRIES_WINDOW_S = 3, 600
TOO_OFTEN = f"tried {TRIES} times in the last {TRIES_WINDOW_S // 60} minutes"
KEPT = f"the last message in {TRIES_WINDOW_S // 60} minutes is a start's"
LEASE_URL = "http://127.0.0.1:8890/rig-lease.json"
READ_TIMEOUT_S = 10
PEER_TIMEOUT_S = 30  # a hung session holds peer_channel.py for 12 s
NOTIFY_TIMEOUT_S = 60


def fail(words: str) -> None:
    print(f"ERROR: {words}", file=sys.stderr, flush=True)


def path_of(variable: str, *default: str) -> str:
    return os.environ.get(variable) or os.path.join(os.path.expanduser("~"), *default)


def state_file(variable: str, *default: str) -> str:
    home = os.environ.get("XDG_STATE_HOME") or os.path.join(os.path.expanduser("~"), ".local", "state")
    return os.environ.get(variable) or os.path.join(home, *default)


def lease_url() -> str:
    return os.environ.get("RIG_LEASE_WATCH_URL") or LEASE_URL


def read_lease():
    with urllib.request.urlopen(lease_url(), timeout=READ_TIMEOUT_S) as r:
        return json.load(r)


def name_now(project: str) -> str:
    return RENAMED.get(project, project)


def project_of(entry: dict) -> str:
    """The peer channel's name of the project behind ENTRY's repo (the same as the repo's), "" when it names none."""
    return name_now(str(entry.get("repo") or "").rsplit("/", 1)[-1].strip())


def write_state(path: str, data: dict) -> None:
    os.makedirs(os.path.dirname(path) or ".", mode=0o700, exist_ok=True)
    rsc.write_json(path, data)


def plain(value, most: int = rlb.REASON_MAX):
    """Somebody else's words as one short printable line: they go into a command's arguments and the journal."""
    if isinstance(value, list):
        return [plain(v, most) for v in value]
    if not isinstance(value, str):
        return value
    return "".join(c if c.isprintable() else " " for c in value[:most])


def local(t: datetime) -> str:
    t = t.astimezone(ZoneInfo(rlb.WINDOW_TZ))
    return f"{t.day}.{t.month}. {t:%H:%M}"


def recent(tries, now: int) -> list:
    """The times in TRIES that still count."""
    return [t for t in tries if now - TRIES_WINDOW_S < t <= now]


def clock() -> int:
    return int(time.time())


def take_try(to: str, keep: int = 0) -> bool:
    """Count one more try of TO in the shared pace; False when it has had its share but KEEP of it. OSError when the
    pace cannot be written: then nothing may be sent. The time is read under the lock: a look runs for minutes, and one
    that brought its own start would drop the tries another watch made since."""
    path = state_file("RIG_WATCH_PACE", "rig-watch", "pace.json")
    os.makedirs(os.path.dirname(path) or ".", mode=0o700, exist_ok=True)
    with rsc.locked(path):
        now, pace = clock(), {}
        for who, times in (rsc.read_json(path, "rig watch pace") or {}).items():
            if isinstance(times, list) and (left := recent([t for t in times if type(t) is int], now)):
                pace[who] = left
        if len(pace.get(to, [])) >= TRIES - keep:
            return False
        pace[to] = [*pace.get(to, []), now]
        rsc.write_json(path, pace)
    return True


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


def send(to: str, text: str, over: bool = False) -> str:
    """"" once a live session of TO took TEXT, else why none did (TOO_OFTEN, KEPT: it was not asked). TEXT with nothing
    but what is OVER, or of the plan of events (#386), leaves the last try to something that starts."""
    if not take_try(to, keep=1 if over else 0):
        return KEPT if over else TOO_OFTEN
    return run(["-I", path_of("RIG_PEER_CHANNEL", "devel", "airuleset", "peer_channel.py"), "send",
                "--project", US, "--to", to], PEER_TIMEOUT_S, text)[1]


def notify(*args: str) -> tuple:
    """`airuleset.py notify`: (its last word, "") or ("", what went wrong). It ends with 0 when its send failed, too:
    its word decides."""
    return run([path_of("RIG_AIRULESET", "devel", "airuleset", "airuleset.py"), "notify", *args,
                "--cwd", path_of("RIG_MCONTROL_CHECKOUT", "devel", "mcontrol")], NOTIFY_TIMEOUT_S)
