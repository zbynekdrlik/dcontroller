"""dcontroller#436 -- the six commands of stream_obs.py where streamer has the stream PC (zbynekdrlik/streamer, docs/API.md,
from 0.9.0 on).

The marker is not switched: TEST, the strih's program, has it in each picture and nothing else ever has. So with TEST on the
air it is there, and it goes when the scene is put back. streamer says who began a recording or a broadcast and when, and an
outage of its connection is no end and no new begin of the broadcast."""
from __future__ import annotations

import time
from pathlib import Path, PurePosixPath

import rig_http
import streamer

from .outcome import NotDone, Refused, ours

WRITES_S = 10.0  # until the first picture is in the file: it begins with a key picture
LIVE_S = 20.0
READ_EVERY_S = 0.1  # so exactly is the begin known
HERE = ("127.0.0.1:", "localhost:", "[::1]:")


def _begin(program: streamer.Streamer, what: str) -> None:
    try:
        program.command(what, on=True)
    except rig_http.Refusal as exc:
        raise Refused(f"streamer refused the {what}: {exc.words}") from exc


def _end(program: streamer.Streamer, what: str) -> dict:
    """WHAT ended -> what streamer says of it then."""
    try:
        program.command(what, on=False)
    except rig_http.Refusal as exc:
        raise NotDone(f"streamer refused to end the {what}: {exc.words}") from exc
    while streamer.is_on(now := program.state()[what]):  # until the deadline
        time.sleep(READ_EVERY_S)
    return now


def _ours(state: dict, what: str, does: str, ran: float) -> None:
    now = state[what]
    if now.get("by") != streamer.CLIENT:
        raise NotDone(f"streamer {does} for {now.get('by') or 'a service'}, not for this test: left on")
    ours(f"streamer {does}", (state["atMs"] - now["sinceMs"]) / 1000, ran)


def burn(program: streamer.Streamer, state: Path) -> str:
    now = program.state()
    if now["program"] != streamer.TEST:
        raise Refused(f"'{now['program']}' is on the air, and only TEST has the marker")
    if not isinstance(now["broadcast"].get("to"), str):
        raise Refused(f"streamer {now.get('version')} does not say where it sends: this test needs 0.9.0 or a newer one")
    return "TEST has the marker in each picture"


def unburn(program: streamer.Streamer, state: Path) -> str:
    return "the marker goes with TEST"


def record(program: streamer.Streamer, state: Path) -> tuple:
    if streamer.is_on(program.state()["recording"]):
        raise Refused("streamer records already")
    state.touch()
    _begin(program, "recording")
    until = time.monotonic() + WRITES_S
    while time.monotonic() < until:
        now = program.state()["recording"]
        if now.get("state") == streamer.RUNS["recording"] and now.get("file"):
            state.write_text(now["file"], encoding="utf-8")
            return "streamer records", time.time()  # its `sinceMs` is when it was asked
        time.sleep(READ_EVERY_S)
    raise NotDone(f"streamer was asked to record and writes no file in {WRITES_S:g} s")


def stop(program: streamer.Streamer, state: Path, ran: float) -> tuple:
    if not state.exists():
        return "streamer was not asked to record", None
    now = program.state()
    if not streamer.is_on(now["recording"]):
        return "streamer did not record any more", None
    _ours(now, "recording", "records", ran)
    first, file = state.read_text(encoding="utf-8"), now["recording"].get("file")
    now = _end(program, "recording")
    if file is None:
        return "the recording is stopped, streamer wrote no file then", None
    if first not in ("", file):  # its disk failed, or the program that writes
        return f"the recording is stopped, it broke off: '{first}' and '{file}'", None
    while PurePosixPath(path := now.get("finished") or "").name != file:  # until the deadline: the file is closed first
        time.sleep(READ_EVERY_S)
        now = program.state()["recording"]
    return "the recording is stopped", path


def send(program: streamer.Streamer, state: Path) -> tuple:
    now = program.state()["broadcast"]
    if streamer.is_on(now):
        raise Refused("streamer broadcasts already")
    if not str(now.get("to")).startswith(HERE):
        raise Refused("streamer does not send to restreamer on its own PC: nothing is sent")
    state.touch()
    _begin(program, "broadcast")
    until = time.monotonic() + LIVE_S
    while time.monotonic() < until:
        if program.state()["broadcast"].get("state") == streamer.RUNS["broadcast"]:
            return "streamer sends to restreamer", time.time()
        time.sleep(READ_EVERY_S)
    raise NotDone(f"streamer was asked to broadcast and is not live in {LIVE_S:g} s")


def quiet(program: streamer.Streamer, state: Path, ran: float, no_event: bool = False) -> tuple:
    """NO_EVENT is for an OBS that connected again."""
    if not state.exists():
        return "streamer was not asked to broadcast", None
    now = program.state()
    if not streamer.is_on(now["broadcast"]):
        return "streamer did not broadcast any more", None
    _ours(now, "broadcast", "broadcasts", ran)
    _end(program, "broadcast")
    return "the broadcast is ended", time.time()
