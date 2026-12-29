#!/usr/bin/env python3
"""dcontroller#259 step 3 -- the stream PC's OBS outputs around the rig test's grade: is the stream on, is the
recording on; with --stop each one on is stopped and both are read again until off; with --until-off nothing is
stopped, both are only read again until off (rig_test.py runs it before the load and before the grade with neither,
and in its clean-up).

    obs_outputs.py --venue pp [--stop | --until-off] [--of obs | streamer] [--wait 60] [--deadline 80]

The grade (rig_links_check.py --drive) stops what it started in its `finally`, but a stop that fails there is only a
line on its stderr, and a grade killed past its grace (SIGKILL) stops nothing. Whether an output on is the test's own
is the caller's call: the rig test stops only after its own read before the grade showed both off, while it still
holds the venue's lease, and only when the grade may have left an output on (it did not end by itself, or a stop of
its `finally` failed); after a grade that ended by itself it only reads (--until-off: a recording closes its file
first), since an output on then is somebody else's.

The venue's stream PC and the OBS client are rig_links_check's own (`venue()`, `Obs`): the box facts and
obs_phase2.py come from mediabox's helper bundle through RIG_MEDIABOX_SCRIPTS (rig/bin/PROVENANCE.md). OBS's
websocket is on the rig LAN without a login. A stream PC that streamer has (dcontroller#434) is read and stopped there
(`rig_links_check.stream`), and the answer has `"app": "streamer"`. `--of` names the program the run began with: the clean-up
stops nothing of another one that took the PC over since. Without it, and with both programs running, the one that has an
output on is the one named: nothing may be started beside it.

Prints one JSON object on stdout once OBS was read (`parse()` reads it back):
    {"before": {"streaming": bool, "recording": bool}, "stopped": ["Stream" | "Record", ...],
     "stop_failed": {"Stream" | "Record": "<error>"}, "off_after": {"Stream" | "Record": <s until it read off>},
     "after": {"streaming": bool, "recording": bool} | null, "error": "<why after is null>" | null}
Without --stop nothing is stopped ("stopped" and "stop_failed" stay empty); without --stop and --until-off "after" is
"before". "after" is null when a read after the first one failed or the deadline cut it. Every read and every stop is
a line on stderr. "off_after" counts from the stops (--stop) or from the first read (--until-off).

Exit: 0 both off at the end; 1 one still on, or not read again; 2 OBS could not be read at all (stderr
names why, no JSON) or usage.
"""
from __future__ import annotations

import argparse
import contextlib
import json
import os
import signal
import sys
import time
from pathlib import Path

HERE = Path(os.path.realpath(__file__)).parent
sys.path.insert(0, str(HERE))
import rig_links_check  # noqa: E402
import streamer  # noqa: E402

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
    if found.get("app", streamer.APP) != streamer.APP:
        return None
    after, error = found.get("after"), found.get("error")
    if not (_is_read(after) or (after is None and isinstance(error, str))):
        return None
    return found


def outputs(host: str, stop: bool, found: dict, wait: float = WAIT_S, until_off: bool = False, of: str | None = None) -> dict:
    """Fill FOUND (the caller's: what was done survives an exception) with the two outputs on HOST. With STOP each
    one on is stopped, on a connection of its own as rig_links_check's `finally` does; with STOP or UNTIL_OFF both
    are read every READ_EVERY_S until off or WAIT has passed. A stop that fails is named and the read after it still
    runs; a read that fails raises."""
    of, before = (of, rig_links_check.stream(host, of).load()) if of else rig_links_check.found_on(host)
    if of == streamer.APP:
        found["app"] = of
    found.update(before=before, stopped=[], stop_failed={}, off_after={}, after=None, error=None)
    _log(f"{host}: {_said(before)}")
    if not (stop or until_off) or not any(before.values()):
        found["after"] = before
        return found
    for out, key in OUTPUTS:
        if not stop or not before[key]:
            continue
        try:
            rig_links_check.stream(host, of).call(f"Stop{out}")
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
    reader, t0 = rig_links_check.stream(host, of), time.monotonic()
    while True:
        after, took = reader.load(), round(time.monotonic() - t0, 1)
        for out, key in OUTPUTS:
            if before[key] and not after[key]:
                found["off_after"].setdefault(out, took)
        if not any(after.values()) or took >= wait:
            break
        time.sleep(READ_EVERY_S)
    found["after"] = after
    _log(f"{host} {took:g} s {'after the stops' if stop else 'later'}: {_said(after)}")
    return found


@contextlib.contextmanager
def limited(secs: float):
    """OutOfTime raised where the section is once SECS have passed (SIGALRM: the main thread only)."""
    armed = [True]

    def out_of_time(signum, frame):
        if armed[0]:
            raise OutOfTime(f"no answer within {secs:g} s")

    signal.signal(signal.SIGALRM, out_of_time)
    signal.setitimer(signal.ITIMER_REAL, secs)
    try:
        yield
    finally:
        armed[0] = False
        signal.setitimer(signal.ITIMER_REAL, 0)


def seconds(text: str) -> float:
    value = float(text)
    if not value > 0:  # 0 would disarm the alarm
        raise argparse.ArgumentTypeError(f"{text} is not a positive number of seconds")
    return value


def main(argv=None) -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--venue", required=True)
    how = p.add_mutually_exclusive_group()
    how.add_argument("--stop", action="store_true", help="stop each output that is on, then read both again")
    how.add_argument("--until-off", action="store_true", help="stop nothing, read both again until they are off")
    p.add_argument("--of", choices=("obs", streamer.APP), help="the stream PC's program (default: the one found there)")
    p.add_argument("--wait", type=float, default=WAIT_S, help="seconds an output may take to read off")
    p.add_argument("--deadline", type=seconds, default=DEADLINE_S, help="seconds for the whole check")
    a = p.parse_args(argv)
    found = {}
    try:
        with limited(a.deadline):
            outputs(rig_links_check.venue(a.venue)["stream"], a.stop, found, a.wait, a.until_off, a.of)
    except (Exception, SystemExit) as exc:  # noqa: BLE001 - venue() and obs_phase2 (no websocket-client) exit
        if "before" not in found:
            _log(f"OBS of venue {a.venue} could not be read: {type(exc).__name__}: {exc}")
            return 2
        if found["after"] is None:
            found["error"] = f"{type(exc).__name__}: {exc}"
            _log(f"OBS of venue {a.venue} not read again: {found['error']}")
    print(json.dumps(found))
    return 0 if found["after"] is not None and not any(found["after"].values()) else 1


if __name__ == "__main__":
    sys.exit(main())
