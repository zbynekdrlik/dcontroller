#!/usr/bin/env python3
"""dcontroller#259 step 3 -- the stream PC's OBS outputs around the rig test's grade: is the stream on, is the
recording on; with --stop each one on is stopped and both are read again (rig_test.py runs it before the grade
without --stop, and in its clean-up).

    obs_outputs.py --venue pp [--stop] [--wait 60] [--deadline 80]

The grade (rig_links_check.py --drive) stops what it started in its `finally`, but a stop that fails there is only a
line on its stderr, and a grade killed past its grace (SIGKILL) stops nothing. Whether an output on is the test's own
is the caller's call: the rig test stops only after its own read before the grade showed both off, while it still
holds the venue's lease.

The venue's stream PC and the OBS client are rig_links_check's own (`venue()`, `Obs`): the box facts and
obs_phase2.py come from mediabox's helper bundle through RIG_MEDIABOX_SCRIPTS (rig/bin/PROVENANCE.md). OBS's
websocket is on the rig LAN without a login.

Prints one JSON object on stdout once OBS was read (`parse()` reads it back):
    {"before": {"streaming": bool, "recording": bool}, "stopped": ["Stream" | "Record", ...],
     "stop_failed": {"Stream" | "Record": "<error>"}, "off_after": {"Stream" | "Record": <s after the stops>},
     "after": {"streaming": bool, "recording": bool} | null, "error": "<why after is null>" | null}
Without --stop nothing is stopped and "after" is "before". "after" is null when the read after the stops failed or
the deadline cut it. Every read and every stop is a line on stderr.

Exit: 0 both off at the end; 1 one still on, or not read after the stops; 2 OBS could not be read at all (stderr
names why, no JSON) or usage.
"""
from __future__ import annotations

import argparse
import json
import os
import signal
import sys
import time
from pathlib import Path

HERE = Path(os.path.realpath(__file__)).parent
sys.path.insert(0, str(HERE))
import rig_links_check  # noqa: E402

OUTPUTS = (("Stream", "streaming"), ("Record", "recording"))
# How long a stopped output may take to read off: a recording first closes its file (mediabox's obs_phase2 #355 saw
# many seconds for a large one; the rig test records at most 30 min).
WAIT_S = 60.0
READ_EVERY_S = 1.0
# The whole check: a connect or a request OBS never answers is cut here (obs_phase2's own bound is 60 s a request),
# and what was done is still printed. The rig test's limit for this script is above it.
DEADLINE_S = 80.0


class OutOfTime(Exception):
    """The deadline passed (SIGALRM) while OBS had not answered. It fires once: it ends the check wherever it lands."""


def _log(msg: str) -> None:
    print(f"obs-outputs: {msg}", file=sys.stderr)


def _said(load: dict) -> str:
    return " ".join(f"{key}={load[key]}" for _, key in OUTPUTS)


def _is_read(read) -> bool:
    return isinstance(read, dict) and all(isinstance(read.get(key), bool) for _, key in OUTPUTS)


def parse(text: str) -> dict | None:
    """The JSON this script prints, None when TEXT is not that shape."""
    names = {out for out, _ in OUTPUTS}
    try:
        found = json.loads(text)
    except ValueError:
        return None
    if not isinstance(found, dict) or not _is_read(found.get("before")):
        return None
    stopped, failed, off = found.get("stopped"), found.get("stop_failed"), found.get("off_after")
    if not isinstance(stopped, list) or not set(stopped) <= names:
        return None
    if not isinstance(failed, dict) or not set(failed) <= names or not all(isinstance(v, str) for v in failed.values()):
        return None
    if not isinstance(off, dict) or not set(off) <= names \
            or not all(isinstance(v, (int, float)) and not isinstance(v, bool) for v in off.values()):
        return None
    after, error = found.get("after"), found.get("error")
    if not (_is_read(after) or (after is None and isinstance(error, str))):
        return None
    return found


def outputs(host: str, stop: bool, found: dict, wait: float = WAIT_S) -> dict:
    """Fill FOUND (the caller's: what was done survives an exception) with OBS's two outputs on HOST. With STOP each
    one on is stopped, on a connection of its own as rig_links_check's `finally` does, and both are read every
    READ_EVERY_S until off or WAIT has passed. A stop that fails is named and the read after it still runs; a read
    that fails raises."""
    before = rig_links_check.Obs(host).load()
    found.update(before=before, stopped=[], stop_failed={}, off_after={}, after=None, error=None)
    _log(f"{host}: {_said(before)}")
    if not stop or not any(before.values()):
        found["after"] = before
        return found
    for out, key in OUTPUTS:
        if not before[key]:
            continue
        try:
            rig_links_check.Obs(host).call(f"Stop{out}")
        except OutOfTime as exc:  # the stop OBS never answered: named, and the check ends here
            found["stop_failed"][out] = f"{type(exc).__name__}: {exc}"
            _log(f"Stop{out} cut by the deadline: {found['stop_failed'][out]}")
            raise
        except Exception as exc:  # noqa: BLE001 - the other output still has to be stopped, the read still runs
            found["stop_failed"][out] = f"{type(exc).__name__}: {exc}"
            _log(f"Stop{out} failed: {found['stop_failed'][out]}")
            continue
        found["stopped"].append(out)
        _log(f"Stop{out} done")
    reader, t0 = rig_links_check.Obs(host), time.monotonic()
    while True:
        after, took = reader.load(), round(time.monotonic() - t0, 1)
        for out, key in OUTPUTS:
            if before[key] and not after[key]:
                found["off_after"].setdefault(out, took)
        if not any(after.values()) or took >= wait:
            break
        time.sleep(READ_EVERY_S)
    found["after"] = after
    _log(f"{host} {took:g} s after the stops: {_said(after)}")
    return found


def _seconds(text: str) -> float:
    value = float(text)
    if not value > 0:  # 0 would disarm the alarm
        raise argparse.ArgumentTypeError(f"{text} is not a positive number of seconds")
    return value


def main(argv=None) -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--venue", required=True)
    p.add_argument("--stop", action="store_true", help="stop each output that is on, then read both again")
    p.add_argument("--wait", type=float, default=WAIT_S, help="seconds a stopped output may take to read off")
    p.add_argument("--deadline", type=_seconds, default=DEADLINE_S, help="seconds for the whole check")
    a = p.parse_args(argv)
    found, armed = {}, [True]

    def out_of_time(signum, frame):
        if armed[0]:
            raise OutOfTime(f"no answer within {a.deadline:g} s")

    signal.signal(signal.SIGALRM, out_of_time)
    signal.setitimer(signal.ITIMER_REAL, a.deadline)
    try:
        try:
            outputs(rig_links_check.venue(a.venue)["stream"], a.stop, found, a.wait)
        finally:
            armed[0] = False
            signal.setitimer(signal.ITIMER_REAL, 0)
    except (Exception, SystemExit) as exc:  # noqa: BLE001 - venue() and obs_phase2 (no websocket-client) exit
        if "before" not in found:
            _log(f"OBS of venue {a.venue} could not be read: {type(exc).__name__}: {exc}")
            return 2
        if found["after"] is None:
            found["error"] = f"{type(exc).__name__}: {exc}"
            _log(f"OBS of venue {a.venue} not read after the stops: {found['error']}")
    print(json.dumps(found))
    return 0 if found["after"] is not None and not any(found["after"].values()) else 1


if __name__ == "__main__":
    sys.exit(main())
