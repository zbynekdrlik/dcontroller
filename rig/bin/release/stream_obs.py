#!/usr/bin/env python3
"""dcontroller#259 -- the stream PC's OBS in the release test: its marker over the program that comes from the strih, and
its recording (rig_release.py runs this as a command of its own, as rig_test.py runs obs_outputs.py).

    stream_obs.py burn   --venue snv --state FILE    the marker on; FILE keeps what was found, written before the change
    stream_obs.py unburn --venue snv --state FILE    the marker off, also when it was on: only a test that died leaves it there;
                                                     its filter as FILE found it. No FILE = burn changed nothing
    stream_obs.py record --venue snv --state FILE    records, and the file grows; FILE is written right before it is asked for
    stream_obs.py stop   --venue snv --state FILE --ran SECONDS   stops the recording that began SECONDS ago; another one, or
                                                     one without FILE, is somebody else's

The marker is a number and a time in the lower right corner of each picture that OBS makes (its source's own setting
`genlock_burn`, drawn by a filter that stands on the source all the time): vstack finds a picture lost on the way or in
OBS by it. The scene is obs_scene.py's, OBS and its guard (`PRO` is never selected) are the helper bundle's.

stdout: one JSON object {"said": words, "path": the finished recording's file or null}. Exit: 0 done, or as found
already; 1 not done, or not known; 2 refused or OBS not read, nothing changed (why on stderr, no JSON), or usage."""
from __future__ import annotations

import argparse
import json
import os
import sys
import time
from pathlib import Path

HERE = Path(os.path.realpath(__file__)).parent
sys.path.insert(0, str(HERE.parent))
import obs_inputs  # noqa: E402
import obs_outputs  # noqa: E402
import rig_links_check  # noqa: E402

PROGRAM = "JXS PGM src"  # the strih's program on every stream PC, by mediabox's name (rig_links_check grades it by the same)
FILTER = "DistroAV QR Burn (latency probe)"
DEADLINE_S = {"burn": 20.0, "unburn": 20.0, "record": 25.0, "stop": 80.0}  # a recording closes its file first
GROWS_S = 10.0
READ_EVERY_S = 0.5
OURS_S = 20.0  # how far the recording's own time may be from SECONDS: two starts of this command on a busy machine


class Refused(Exception):
    """Nothing was changed: the reason in plain words."""


class NotDone(Exception):
    """OBS is not as asked for: the reason in plain words."""


class Obs:
    def __init__(self, host: str):
        self.obs = rig_links_check.Obs(host)

    def ask(self, request: str, data: dict | None = None) -> dict:
        return self.obs.o._rpc(self.obs.ws, request, data) or {}

    def marker(self) -> dict:
        """{"burn", "filter"}: the source's setting and whether its filter draws."""
        kinds = {i["inputName"]: i["inputKind"] for i in self.ask("GetInputList")["inputs"]}
        if PROGRAM not in kinds:
            raise Refused(f"OBS has no source '{PROGRAM}'")
        drawn = [f for f in self.ask("GetSourceFilterList", {"sourceName": PROGRAM})["filters"] if f["filterName"] == FILTER]
        if not drawn:
            raise Refused(f"'{PROGRAM}' has no filter '{FILTER}', which draws the marker")
        on = self.ask("GetInputSettings", {"inputName": PROGRAM})["inputSettings"].get(obs_inputs.BURN) is True
        return {"burn": on, "filter": drawn[0]["filterEnabled"] is True}

    def set_marker(self, want: dict) -> None:
        self.ask("SetSourceFilterEnabled", {"sourceName": PROGRAM, "filterName": FILTER, "filterEnabled": want["filter"]})
        self.ask("SetInputSettings", {"inputName": PROGRAM, "inputSettings": {obs_inputs.BURN: want["burn"]}, "overlay": True})
        if (now := self.marker()) != want:
            raise NotDone(f"the marker is {_on(now)}, {_on(want)} was asked for")


def _on(marker: dict) -> str:
    return "on" if marker["burn"] and marker["filter"] else "off"


def burn(obs: Obs, state: Path) -> str:
    found, want = obs.marker(), {"burn": True, "filter": True}
    state.write_text(json.dumps(found), encoding="utf-8")
    if found == want:
        return "the marker was on already"
    obs.set_marker(want)
    return "the marker is on"


def unburn(obs: Obs, state: Path) -> str:
    try:
        found = json.loads(state.read_text(encoding="utf-8"))
    except FileNotFoundError:
        return "the marker was not changed"
    want = {"burn": False, "filter": found["filter"]}
    if obs.marker() != want:
        obs.set_marker(want)
    return "the marker is off" + (" (it was on before the test)" if _on(found) == "on" else " as before the test")


def record(obs: Obs, state: Path) -> str:
    if obs.ask("GetRecordStatus")["outputActive"]:
        raise Refused("OBS records already")
    state.touch()
    obs.ask("StartRecord")
    until, sizes = time.monotonic() + GROWS_S, []
    while time.monotonic() < until:
        time.sleep(READ_EVERY_S)
        now = obs.ask("GetRecordStatus")
        if now["outputActive"]:
            sizes.append(now["outputBytes"])
            if sizes[-1] > sizes[0]:
                return "OBS records"
    raise NotDone(f"OBS was asked to record, its file does not grow in {GROWS_S:g} s")


def stop(obs: Obs, state: Path, ran: float) -> tuple:
    if not state.exists():
        return "OBS was not asked to record", None
    now = obs.ask("GetRecordStatus")
    if not now["outputActive"]:
        return "OBS did not record any more", None
    took = now["outputDuration"] / 1000
    if abs(took - ran) > OURS_S:
        raise NotDone(f"OBS records for {took:.0f} s, not since this test asked for it {ran:.0f} s ago: left on, check who started it")
    path = obs.ask("StopRecord").get("outputPath")
    while obs.ask("GetRecordStatus")["outputActive"]:  # until the deadline
        time.sleep(READ_EVERY_S)
    if not path:
        raise NotDone("the recording is stopped, OBS does not say in which file")
    return "the recording is stopped", path


def parse(text: str) -> dict | None:
    """The JSON this command prints, None when TEXT is not that shape."""
    try:
        found = json.loads(text)
    except ValueError:
        return None
    ok = isinstance(found, dict) and isinstance(found.get("said"), str) and isinstance(found.get("path", 0), (str, type(None)))
    return found if ok else None


def main(argv=None) -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("do", choices=tuple(DEADLINE_S))
    p.add_argument("--venue", required=True)
    p.add_argument("--state", type=Path, required=True)
    p.add_argument("--ran", type=float)
    a = p.parse_args(argv)
    if a.do == "stop" and a.ran is None:
        p.error("stop needs --ran")
    obs, path = None, None
    try:
        with obs_outputs.limited(DEADLINE_S[a.do]):
            obs = Obs(rig_links_check.venue(a.venue)["stream"])
            if a.do == "stop":
                said, path = stop(obs, a.state, a.ran)
            else:
                said = {"burn": burn, "unburn": unburn, "record": record}[a.do](obs, a.state)
    except Refused as exc:
        print(f"stream-obs: {exc}", file=sys.stderr)
        return 2
    except (Exception, SystemExit) as exc:  # noqa: BLE001 - venue() and obs_phase2 (no websocket-client) exit
        said = str(exc) if isinstance(exc, NotDone) else f"{type(exc).__name__}: {exc}"
        if obs is None:
            print(f"stream-obs: OBS of venue {a.venue} could not be read: {said}", file=sys.stderr)
            return 2
        print(json.dumps({"said": said, "path": None}))
        return 1
    print(json.dumps({"said": said, "path": path}))
    return 0


if __name__ == "__main__":
    sys.exit(main())
