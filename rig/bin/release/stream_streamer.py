"""dcontroller#436 -- the six commands of stream_obs.py where streamer has the stream PC (zbynekdrlik/streamer, docs/API.md,
from NEEDS on: it ends what a tool began when TEST leaves the air).

The marker is not switched: TEST, the strih's program, has it in each picture and nothing else ever has. So with TEST on the
air it is there, and it goes when the scene is put back.

FILE of `record` and `send` keeps when streamer says that this test's own began (`since`), which stays through an outage and a
new start of streamer: only that one is ended. It is empty while the answer to the begin is not known. A streamer that is
started anew goes on with what was wanted, so an end waits until it answers. The state's `atMs` is when that state began: it
says nothing about now."""
from __future__ import annotations

import http.client
import json
import re
import time
from pathlib import Path, PurePosixPath

import rig_http
import streamer

from .outcome import NotDone, Refused, ours

NEEDS = (0, 11, 0)
WRITES_S = 10.0   # until the first picture is in the file: it begins with a key picture
LIVE_S = 20.0
ANSWERS_S = 35.0  # for its end: streamer may be starting anew
CLOSES_S = 30.0   # until the file is complete: a disk can stand for a while
READ_EVERY_S = 0.1  # so exactly is the begin known
AGAIN_S = 1.0
HERE = ("127.0.0.1:", "localhost:", "[::1]:")
DOES = {"recording": "records", "broadcast": "broadcasts"}
NO_ANSWER = (OSError, http.client.HTTPException, ValueError)


def _begin(program: streamer.Streamer, what: str, file: Path) -> dict:
    """WHAT began by this test's command -> what FILE keeps of it."""
    if streamer.is_on(program.state()[what]):
        raise Refused(f"streamer {DOES[what]} already")
    file.touch()
    try:
        program.command(what, on=True)
    except rig_http.Refusal as exc:
        file.unlink()
        raise Refused(f"streamer refused the {what}: {exc.words}") from exc
    now = program.state()[what]
    if streamer.is_on(now) and now.get("by") != streamer.CLIENT:  # somebody was faster, and the command changed nothing
        file.unlink()
        raise Refused(f"streamer {DOES[what]} already, for {now.get('by') or 'a service'}")
    if not streamer.is_on(now):
        raise NotDone(f"streamer was asked for the {what}, and somebody ended it at once")
    kept = {"since": now["sinceMs"]}
    file.write_text(json.dumps(kept), encoding="utf-8")
    return kept


def _ours(now: dict, what: str, kept: dict, ran: float) -> None:
    does = f"streamer {DOES[what]}"
    if now.get("by") != streamer.CLIENT:
        raise NotDone(f"{does} for {now.get('by') or 'a service'}, not for this test: left on")
    if not kept:  # the answer to the begin was lost
        ours(does, time.time() - now["sinceMs"] / 1000, ran)
    elif now["sinceMs"] != kept["since"]:
        raise NotDone(f"{does} for {streamer.CLIENT}, but it was begun anew since this test asked for it: left on, check who started it")


def _end(program: streamer.Streamer, what: str, kept: dict, ran: float) -> tuple:
    """This test's WHAT ended -> (what streamer said of it right before that, None when it was off by itself; what it says
    then). The command is sent again when its answer was lost: asked for twice, off is off."""
    began, was = time.monotonic(), None
    while True:
        try:
            now = program.state()[what]
            if not streamer.is_on(now):
                return was, now
            if was is not None:
                time.sleep(READ_EVERY_S)
                if now.get("on") is False:  # it is ending
                    continue
            _ours(now, what, kept, ran + time.monotonic() - began)
            was = now
            program.command(what, on=False)
        except rig_http.Refusal as exc:
            raise NotDone(f"streamer refused to end the {what}: {exc.words}") from exc
        except NO_ANSWER:
            if time.monotonic() - began >= ANSWERS_S:
                raise
            time.sleep(AGAIN_S)


def _kept(file: Path) -> dict:
    return json.loads(file.read_text(encoding="utf-8") or "{}")


def burn(program: streamer.Streamer, file: Path) -> str:
    now = program.state()
    if now["program"] != streamer.TEST:
        raise Refused(f"'{now['program']}' is on the air, and only TEST has the marker")
    has = re.match(r"(\d+)\.(\d+)\.(\d+)", str(now.get("version")))
    if not has or tuple(map(int, has.groups())) < NEEDS:
        raise Refused(f"streamer {now.get('version')} runs, the test needs {'.'.join(map(str, NEEDS))} or newer: an older one "
                      "goes on with the test's recording and broadcast when somebody takes TEST off the air")
    if not isinstance(now["broadcast"].get("to"), str):
        raise Refused(f"streamer {now['version']} does not say where it sends (`broadcast.to`)")
    return "TEST has the marker in each picture"


def unburn(program: streamer.Streamer, file: Path) -> str:
    return "the marker goes with TEST"


def record(program: streamer.Streamer, file: Path) -> tuple:
    kept, until = _begin(program, "recording", file), time.monotonic() + WRITES_S
    while time.monotonic() < until:
        now = program.state()["recording"]
        if now.get("state") == streamer.RUNS["recording"] and now.get("file"):
            at = time.time()  # its `sinceMs` is when it was asked
            file.write_text(json.dumps(dict(kept, file=now["file"])), encoding="utf-8")
            return "streamer records", at
        time.sleep(READ_EVERY_S)
    raise NotDone(f"streamer was asked to record and writes no file in {WRITES_S:g} s")


def stop(program: streamer.Streamer, file: Path, ran: float) -> tuple:
    if not file.exists():
        return "streamer was not asked to record", None
    kept = _kept(file)
    was, now = _end(program, "recording", kept, ran)
    if was is None:
        return "streamer did not record any more", None
    first, last = kept.get("file"), was.get("file")
    if first and first != last:  # its disk failed, or the program that writes
        return f"the recording is stopped, it broke off: '{first}', then {repr(last) if last else 'no file'}", None
    if not last:
        return "the recording is stopped, streamer wrote no file", None
    until = time.monotonic() + CLOSES_S
    while PurePosixPath(path := now.get("finished") or "").name != last:
        if time.monotonic() >= until:
            raise NotDone(f"the recording is stopped, its file '{last}' is not complete after {CLOSES_S:g} s")
        time.sleep(READ_EVERY_S)
        now = program.state()["recording"]
    return "the recording is stopped", path


def send(program: streamer.Streamer, file: Path) -> tuple:
    if not str(program.state()["broadcast"].get("to")).startswith(HERE):
        raise Refused("streamer does not send to restreamer on its own PC: nothing is sent")
    _begin(program, "broadcast", file)
    until = time.monotonic() + LIVE_S
    while time.monotonic() < until:
        if program.state()["broadcast"].get("state") == streamer.RUNS["broadcast"]:
            return "streamer sends to restreamer", time.time()
        time.sleep(READ_EVERY_S)
    raise NotDone(f"streamer was asked to broadcast and is not live in {LIVE_S:g} s")


def quiet(program: streamer.Streamer, file: Path, ran: float, no_event: bool = False) -> tuple:
    """NO_EVENT is for an OBS, whose time begins anew when it connects again."""
    if not file.exists():
        return "streamer was not asked to broadcast", None
    was, _ = _end(program, "broadcast", _kept(file), ran)
    return ("streamer did not broadcast any more", None) if was is None else ("the broadcast is ended", time.time())
