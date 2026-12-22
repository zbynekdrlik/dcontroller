#!/usr/bin/env python3
"""dcontroller#259 step 4, slice 2 -- the strih's JPEG XS inputs back on their declared cameras: the only place of the
rig tools that writes an input's settings in OBS (rig_test.py --kind cameras runs it, under the strih's lease).

    obs_cameras.py --venue snv --declared '{"JXS cam2 src": {"camera": 2, "port": 7002, "sender": "10.77.9.62"}, ...}'

An operator picks the camera of such an input in its "Kamera" list, which writes `jxs_port` and `jxs_camera`; OBS then
reopens the receiver by itself (it retries a port still taken by another input every second). Every declared input is
read first; only those on another camera or port are written, and only these two settings. Right before each write the
outputs and the input are read again: the strih on air = nothing more is written, an input right by now is left. Each
write is read back.

An input takes pictures from the sender named in its `jxs_sender` alone (any, when empty). One bound to another sender
than its declared camera's is not written: camera and port alone would leave it black.

A request OBS refuses or does not answer ends the writes; the inputs not known then are read once more over a
connection of its own.

Prints one JSON object on stdout (`parse()` reads it back):
    {"error": "<what ended the writes>" | null,
     "inputs": {input: {"before": {"camera", "port"} | null, "after": {"camera", "port"} | null = not known,
                        "problem": "<why it is not as declared>" | null}}}
Exit: 0 every input as declared; 1 not every one; 2 nothing was changed: the strih streams or records, OBS not read, or
usage (stderr names why, no JSON).
"""
from __future__ import annotations

import argparse
import json
import os
import sys
from pathlib import Path

HERE = Path(os.path.realpath(__file__)).parent
sys.path.insert(0, str(HERE))
import obs_inputs  # noqa: E402
import obs_outputs  # noqa: E402
import obs_scene  # noqa: E402
import rig_links_check  # noqa: E402

DEADLINE_S = 20.0  # all of it takes well under a second
AGAIN_S = 5.0      # the second read after a failure


class OnAir(Exception):
    """The strih streams or records."""


class Strih:
    def __init__(self, host: str):
        self.obs = rig_links_check.Obs(host)
        self.kinds = {i["inputName"]: i["inputKind"] for i in self.ask("GetInputList")["inputs"]}
        self.defaults = self.ask("GetInputDefaultSettings", {"inputKind": obs_inputs.JXS_KIND})["defaultInputSettings"]

    def ask(self, request: str, data: dict | None = None) -> dict:
        return self.obs.o._rpc(self.obs.ws, request, data)

    def off_air(self) -> None:
        on = obs_scene.on_of(self.obs.load())
        if on:
            raise OnAir(obs_scene.are_on(on))

    def settings(self, name: str) -> dict | None:
        """NAME's settings; None when it is no JPEG XS input of this OBS."""
        if self.kinds.get(name) != obs_inputs.JXS_KIND:
            return None
        return {**self.defaults, **self.ask("GetInputSettings", {"inputName": name})["inputSettings"]}

    def on(self, name: str) -> dict | None:
        settings = self.settings(name)
        return None if settings is None else obs_inputs.pair(settings)


def put_back(host: str, declared: dict, found: dict) -> None:
    """Fill FOUND (the caller's: what was done survives an exception). OnAir before any write = nothing was changed."""
    strih = Strih(host)
    strih.off_air()
    for name in declared:
        on = strih.on(name)
        found["inputs"][name] = {"before": on, "after": on, "problem": None if on else "no such JPEG XS input"}
    for name, want in declared.items():
        entry, target = found["inputs"][name], {"camera": want["camera"], "port": want["port"]}
        if entry["before"] in (None, target):
            continue
        strih.off_air()
        settings = strih.settings(name)
        entry["before"] = entry["after"] = obs_inputs.pair(settings)
        if entry["before"] == target:
            continue
        sender = settings.get("jxs_sender")
        if sender and sender != want["sender"]:
            entry["problem"] = (f"it takes pictures from {sender} only, cam{want['camera']} sends from {want['sender']}: "
                                "not changed")
            continue
        print(f"obs-cameras: {name}: {entry['before']} -> {target}", file=sys.stderr)
        entry["after"] = None
        strih.ask("SetInputSettings", {"inputName": name, "overlay": True,
                                       "inputSettings": {"jxs_port": want["port"], "jxs_camera": want["camera"]}})
        entry["after"] = strih.on(name)
        if entry["after"] != target:
            entry["problem"] = "the write did not change it"


def _is_pair(value) -> bool:
    return value is None or (isinstance(value, dict) and set(value) == {"camera", "port"})


def parse(text: str) -> dict | None:
    """The JSON this script prints, None when TEXT is not that shape."""
    try:
        found = json.loads(text)
    except ValueError:
        return None
    if not isinstance(found, dict) or not isinstance(found.get("inputs"), dict):
        return None
    ok = all(isinstance(e, dict) and {"before", "after", "problem"} <= set(e) and _is_pair(e["before"])
             and _is_pair(e["after"]) for e in found["inputs"].values())
    return found if ok and "error" in found else None


def main(argv=None) -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--venue", required=True)
    p.add_argument("--declared", required=True, type=json.loads, help="each input's camera, port and sender (JSON)")
    p.add_argument("--deadline", type=obs_outputs.seconds, default=DEADLINE_S, help="seconds for the writes")
    a = p.parse_args(argv)
    found = {"error": None, "inputs": {}}
    try:
        host = rig_links_check.venue(a.venue)["strih"]
        with obs_outputs.limited(a.deadline):
            put_back(host, a.declared, found)
    except (Exception, SystemExit) as exc:  # noqa: BLE001 - venue() and obs_phase2 (no websocket-client) exit
        air = isinstance(exc, OnAir)
        why = str(exc) if air else f"{type(exc).__name__}: {exc}"
        if len(found["inputs"]) < len(a.declared):  # still reading: no write was sent
            print(f"{why}: nothing is changed", file=sys.stderr)
            return 2
        found["error"] = f"{why}: nothing more is changed" if air else why
        unknown = [n for n, e in found["inputs"].items() if e["after"] is None and e["before"] is not None]
        if unknown:
            try:
                with obs_outputs.limited(AGAIN_S):
                    strih = Strih(host)
                    for name in unknown:
                        found["inputs"][name]["after"] = strih.on(name)
            except (Exception, SystemExit) as again:  # noqa: BLE001 - said as not known
                print(f"obs-cameras: not read again: {type(again).__name__}: {again}", file=sys.stderr)
    print(json.dumps(found))
    done = all(found["inputs"][n]["after"] == {"camera": w["camera"], "port": w["port"]} for n, w in a.declared.items())
    return 0 if done and found["error"] is None else 1


if __name__ == "__main__":
    sys.exit(main())
