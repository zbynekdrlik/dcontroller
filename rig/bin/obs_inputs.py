#!/usr/bin/env python3
"""dcontroller#259 step 4 -- what the rig check reads from the strih's and the stream PC's OBS, over their websockets:
which outputs are on, which inputs burn the test's marker into the picture, and which camera each JPEG XS input is set
to. Only reads (GetStreamStatus, GetRecordStatus, GetInputList, GetInputSettings, GetInputDefaultSettings).

    obs_inputs.py --venue snv [--deadline 15]

The boxes and the OBS client are rig_links_check's own (`venue()`, `Obs`), from mediabox's helper bundle through
RIG_MEDIABOX_SCRIPTS, as obs_outputs.py has them.

An input burns when its own setting `genlock_burn` is on. The filter that draws it (`DistroAV QR Burn (latency probe)`)
stands on every camera input all the time and draws nothing without that setting, so the filter alone is no fault.

Prints one JSON object on stdout (`parse()` reads it back), each box with its own answer or its own error:
    {"strih" | "stream": {"streaming": bool, "recording": bool, "burning": [input, ...],
                          "jxs": {input: {"port": n | null, "camera": n | null}}} | {"error": "<why it was not read>"}}
Exit: 0 printed; 2 the venue's facts did not read (stderr), or usage.
"""
from __future__ import annotations

import argparse
import json
import os
import sys
from pathlib import Path

HERE = Path(os.path.realpath(__file__)).parent
sys.path.insert(0, str(HERE))
import obs_outputs  # noqa: E402
import rig_links_check  # noqa: E402

SIDES = ("strih", "stream")
JXS_KIND = "camera_box_jxs_source"
BURN = "genlock_burn"
DEADLINE_S = 15.0  # for each box: its reads take ~0.1 s


def _whole(value) -> int | None:
    """OBS writes a whole number as 7002 or as 7002.0."""
    if isinstance(value, bool) or not isinstance(value, (int, float)) or value != int(value):
        return None
    return int(value)


def read(host: str) -> dict:
    """One OBS. A request it does not answer raises: a box read in part would hide what was not read."""
    obs = rig_links_check.Obs(host)

    def ask(request: str, data: dict | None = None) -> dict:
        return obs.o._rpc(obs.ws, request, data)

    found = dict(obs.load(), burning=[], jxs={})
    defaults = None
    inputs = ask("GetInputList")["inputs"]
    if not inputs:  # an empty or another scene collection: "no burn" would be said of nothing
        raise ValueError("it has no input")
    for item in inputs:
        name, jxs = item["inputName"], item["inputKind"] == JXS_KIND
        if jxs and defaults is None:
            defaults = ask("GetInputDefaultSettings", {"inputKind": JXS_KIND})["defaultInputSettings"]
        # OBS answers only what was set by hand; the rest of a JPEG XS input is its kind's defaults
        settings = {**(defaults if jxs else {}), **ask("GetInputSettings", {"inputName": name})["inputSettings"]}
        if settings.get(BURN) is True:
            found["burning"].append(name)
        if jxs:
            found["jxs"][name] = {"port": _whole(settings.get("jxs_port")), "camera": _whole(settings.get("jxs_camera"))}
    return found


def _is_box(box) -> bool:
    if not isinstance(box, dict):
        return False
    if isinstance(box.get("error"), str):
        return True
    return (all(isinstance(box.get(key), bool) for _, key in obs_outputs.OUTPUTS) and isinstance(box.get("burning"), list)
            and isinstance(box.get("jxs"), dict) and all(isinstance(v, dict) for v in box["jxs"].values()))


def parse(text: str) -> dict | None:
    """The JSON this script prints, None when TEXT is not that shape."""
    try:
        found = json.loads(text)
    except ValueError:
        return None
    return found if isinstance(found, dict) and all(_is_box(found.get(side)) for side in SIDES) else None


def main(argv=None) -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--venue", required=True)
    p.add_argument("--deadline", type=obs_outputs.seconds, default=DEADLINE_S, help="seconds for each box")
    a = p.parse_args(argv)
    try:
        boxes = rig_links_check.venue(a.venue)
    except (Exception, SystemExit) as exc:  # noqa: BLE001 - venue() exits with its reason
        print(f"obs-inputs: the facts of venue {a.venue} did not read: {exc}", file=sys.stderr)
        return 2
    found = {}
    for side in SIDES:
        try:
            with obs_outputs.limited(a.deadline):
                found[side] = read(boxes[side])
        except (Exception, SystemExit) as exc:  # noqa: BLE001 - the other box is still read; obs_phase2 exits
            found[side] = {"error": f"{type(exc).__name__}: {exc}"}
            print(f"obs-inputs: OBS at {boxes[side]} did not read: {found[side]['error']}", file=sys.stderr)
    print(json.dumps(found))
    return 0


if __name__ == "__main__":
    sys.exit(main())
