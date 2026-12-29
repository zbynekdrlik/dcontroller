#!/usr/bin/env python3
"""dcontroller#259 step 4 -- what the rig check reads from the strih's and the stream PC's OBS, over their websockets:
which outputs are on, which inputs burn the test's marker into the picture, which camera each JPEG XS input is set to,
and which NDI camera inputs a scene shows. Only reads (GetStreamStatus, GetRecordStatus, GetInputList, GetInputSettings,
GetInputDefaultSettings, GetSceneList, GetSceneItemList, GetGroupSceneItemList).

    obs_inputs.py --venue snv [--deadline 15]

The boxes and the OBS client are rig_links_check's own (`venue()`, `Obs`), from mediabox's helper bundle through
RIG_MEDIABOX_SCRIPTS, as obs_outputs.py has them.

An input burns when its own setting `genlock_burn` is on. The filter that draws it (`DistroAV QR Burn (latency probe)`)
stands on every camera input all the time and draws nothing without that setting, so the filter alone is no fault.
An NDI camera input is an NDI source with a sender, named `NDI camN` or receiving a cambox (`CAMN (...)`). The cameras
arrive as JPEG XS; the NDI one is the operator's emergency source, shown = an enabled item of a scene, in a group too.

Prints one JSON object on stdout (`parse()` reads it back), each box with its own answer or its own error:
    {"strih" | "stream": {"streaming": bool, "recording": bool, "burning": [input, ...],
                          "jxs": {input: {"port": n | null, "camera": n | null, "sender": "" | address | null}},
                          "ndi_cameras": [{"input", "sender", "scenes": [scene, ...]}, ...]} | {"error": "<why>"}}
`--side` reads one box alone: the strih's OBS does not run while vswitcher cuts there (dcontroller#329). A stream PC that
streamer has (dcontroller#434) answers for its outputs, with `"app": "streamer"`.
Exit: 0 printed; 2 the venue's facts did not read (stderr), or usage.
"""
from __future__ import annotations

import argparse
import json
import os
import re
import sys
from pathlib import Path

HERE = Path(os.path.realpath(__file__)).parent
sys.path.insert(0, str(HERE))
import obs_outputs  # noqa: E402
import rig_links_check  # noqa: E402
import streamer  # noqa: E402

SIDES = ("strih", "stream")
JXS_KIND = "camera_box_jxs_source"
BURN = "genlock_burn"
NDI_KIND = "ndi_source"
NDI_CAMERA = re.compile(r"NDI cam\d+", re.IGNORECASE)
CAMBOX_SENDER = re.compile(r"CAM\d+ \(", re.IGNORECASE)
DEADLINE_S = 15.0  # for each box: its reads take ~0.1 s


def _whole(value) -> int | None:
    """OBS writes a whole number as 7002 or as 7002.0."""
    if isinstance(value, bool) or not isinstance(value, (int, float)) or value != int(value):
        return None
    return int(value)


def mapping(settings: dict) -> dict:
    """The camera a JPEG XS input is set to, the port it comes on and the one address it takes pictures from ("" = any),
    from its settings over its kind's defaults."""
    sender = settings.get("jxs_sender", "")
    return {"port": _whole(settings.get("jxs_port")), "camera": _whole(settings.get("jxs_camera")),
            "sender": sender if isinstance(sender, str) else None}


def _shown(ask, names: set) -> dict:
    """{input: the scenes that show it} of NAMES."""
    def on(items: list) -> set:
        found = set()
        for item in items:
            if not item["sceneItemEnabled"]:
                continue
            if item.get("isGroup"):  # a group holds no group
                found |= on(ask("GetGroupSceneItemList", {"sceneName": item["sourceName"]})["sceneItems"])
            else:
                found.add(item["sourceName"])
        return found
    shown = {name: [] for name in names}
    for scene in ask("GetSceneList")["scenes"]:
        for name in names & on(ask("GetSceneItemList", {"sceneName": scene["sceneName"]})["sceneItems"]):
            shown[name].append(scene["sceneName"])
    return shown


def read(host: str) -> dict:
    """One OBS. A request it does not answer raises: a box read in part would hide what was not read."""
    obs = rig_links_check.Obs(host)

    def ask(request: str, data: dict | None = None) -> dict:
        return obs.o._rpc(obs.ws, request, data)

    found = dict(obs.load(), burning=[], jxs={}, ndi_cameras=[])
    defaults, ndi = None, {}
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
            found["jxs"][name] = mapping(settings)
        sender = settings.get("ndi_source_name")
        if item["inputKind"] == NDI_KIND and sender and (NDI_CAMERA.fullmatch(name) or CAMBOX_SENDER.match(sender)):
            ndi[name] = sender
    shown = _shown(ask, set(ndi)) if ndi else {}
    found["ndi_cameras"] = [{"input": name, "sender": ndi[name], "scenes": shown[name]} for name in ndi if shown[name]]
    return found


def _is_box(box) -> bool:
    if not isinstance(box, dict):
        return False
    if isinstance(box.get("error"), str):
        return True
    return (all(isinstance(box.get(key), bool) for _, key in obs_outputs.OUTPUTS) and isinstance(box.get("burning"), list)
            and isinstance(box.get("jxs"), dict) and all(isinstance(v, dict) for v in box["jxs"].values())
            and isinstance(box.get("ndi_cameras"), list) and all(isinstance(v, dict) for v in box["ndi_cameras"]))


def parse(text: str, sides=SIDES) -> dict | None:
    """The JSON this script prints for SIDES, None when TEXT is not that shape."""
    try:
        found = json.loads(text)
    except ValueError:
        return None
    return found if isinstance(found, dict) and all(_is_box(found.get(side)) for side in sides) else None


def main(argv=None) -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--venue", required=True)
    p.add_argument("--side", action="append", choices=SIDES, help="this box only (default: both)")
    p.add_argument("--deadline", type=obs_outputs.seconds, default=DEADLINE_S, help="seconds for each box")
    a = p.parse_args(argv)
    try:
        boxes = rig_links_check.venue(a.venue)
    except (Exception, SystemExit) as exc:  # noqa: BLE001 - venue() exits with its reason
        print(f"obs-inputs: the facts of venue {a.venue} did not read: {exc}", file=sys.stderr)
        return 2
    found = {}
    for side in a.side or SIDES:
        try:
            with obs_outputs.limited(a.deadline):
                of = rig_links_check.found_on(boxes[side])[0] if side == "stream" else "obs"
                found[side] = read(boxes[side]) if of == "obs" else streamer.inputs(streamer.Streamer(boxes[side]))
        except (Exception, SystemExit) as exc:  # noqa: BLE001 - the other box is still read; obs_phase2 exits
            found[side] = {"error": f"{type(exc).__name__}: {exc}"}
            print(f"obs-inputs: OBS at {boxes[side]} did not read: {found[side]['error']}", file=sys.stderr)
    print(json.dumps(found))
    return 0


if __name__ == "__main__":
    sys.exit(main())
