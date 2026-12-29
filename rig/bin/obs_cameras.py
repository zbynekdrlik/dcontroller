#!/usr/bin/env python3
"""dcontroller#259 step 4, slice 2 -- the strih's JPEG XS inputs back on their declared cameras: the only place of the
rig tools that writes an input's settings in OBS (rig_test.py --kind cameras runs it, under the strih's lease).

    obs_cameras.py --venue snv --declared '{"JXS cam2 src": {"camera": 2, "port": 7002, "sender": "10.77.9.62"}, ...}'
                   --asked '{"JXS cam2 src": {"camera": 5, "port": 7000, "sender": "10.77.9.65"}}' --restreamer URL

An operator picks the camera of such an input in its "Kamera" list, which writes `jxs_port`, `jxs_camera` and, since obs
v0.4.86, `jxs_sender`: the one address the input takes pictures from ("" = any). All three go back, as mediabox's
obs_jxs_inputs.py --enforce-mapping does it. OBS then
reopens the receiver by itself (it retries a port still taken by another input every second). Every declared input is
read first; only the wrong ones are written, and of these three settings only those that differ. ASKED is what the operator
confirmed: an input not in it, or no longer set as it says (null = not as confirmed), is left and said. Right before each
write the rig is read again: the strih's or the stream PC's OBS streaming or recording, an event live in restreamer, or
any of them not read = nothing more is written; an input right by now is left. Each write is read back.

An input whose declared sender is null (the caller could not derive it) is not written: it might stay black.

A request OBS refuses or does not answer ends the writes; the inputs not known then are read once more over a
connection of its own.

Prints one JSON object on stdout (`parse()` reads it back):
    {"error": "<what ended the writes>" | null,
     "inputs": {input: {"before": {"camera", "port", "sender"} | null, "after": the same | null = not known,
                        "problem": "<why it is not as declared>" | null}}}
Exit: 0 every input as declared; 1 not every one; 2 no write was sent: the rig in use, OBS not read, or usage
(stderr names why, no JSON).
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
import rig_http  # noqa: E402
import rig_links_check  # noqa: E402
import streamer  # noqa: E402

KEYS = {"port": "jxs_port", "camera": "jxs_camera", "sender": "jxs_sender"}
DEADLINE_S = 20.0  # all of it takes well under a second
AGAIN_S = 5.0      # the second read after a failure


STRIH = "the strih's OBS"
ASK_S = 3.0        # restreamer's answer


class InUse(Exception):
    """The rig may serve an event: why, in plain words."""


class Strih:
    def __init__(self, venue: dict, restreamer: str):
        self.stream, self.restreamer = venue["stream"], restreamer
        self.obs = rig_links_check.Obs(venue["strih"])
        self.kinds = {i["inputName"]: i["inputKind"] for i in self.ask("GetInputList")["inputs"]}
        self.defaults = self.ask("GetInputDefaultSettings", {"inputKind": obs_inputs.JXS_KIND})["defaultInputSettings"]

    def ask(self, request: str, data: dict | None = None) -> dict:
        return self.obs.o._rpc(self.obs.ws, request, data)

    def free(self) -> None:
        for name, read in ((STRIH, lambda: (None, self.obs.load())),
                           (streamer.called(None), lambda: rig_links_check.found_on(self.stream))):
            try:
                app, load = read()
                if app == streamer.APP:
                    name = streamer.called(app)
                on = obs_scene.on_of(load)
            except (Exception, SystemExit) as exc:  # noqa: BLE001 - a box that is not read may be on air
                raise InUse(f"{name}: not read ({type(exc).__name__}: {exc})") from exc
            if on:
                raise InUse(f"{name}: {obs_scene.are_on(on)}")
        busy = rig_http.event_busy(*rig_http.event_live(lambda: rig_http.get_json(self.restreamer, ASK_S)))
        if busy:
            raise InUse(busy[0])

    def on(self, name: str) -> dict | None:
        """The camera, port and sender NAME is set to; None when it is no JPEG XS input of this OBS."""
        if self.kinds.get(name) != obs_inputs.JXS_KIND:
            return None
        set_by_hand = self.ask("GetInputSettings", {"inputName": name})["inputSettings"]
        return obs_inputs.mapping({**self.defaults, **set_by_hand})


def put_back(strih: Strih, declared: dict, asked: dict, found: dict, written: list) -> None:
    """Fill FOUND and WRITTEN, the inputs a write was sent for (the caller's: what was done survives an exception)."""
    strih.free()
    for name in declared:
        on = strih.on(name)
        found["inputs"][name] = {"before": on, "after": on, "problem": None if on else "no such JPEG XS input"}
    for name, want in declared.items():
        entry = found["inputs"][name]
        if entry["before"] in (None, want):
            continue
        if want["sender"] is None:
            entry["problem"] = "its declared sender: not read: not changed"
            continue
        if name not in asked:
            entry["problem"] = "not confirmed: not changed"
            continue
        strih.free()
        entry["before"] = entry["after"] = strih.on(name)
        if entry["before"] == want:
            continue
        if entry["before"] != asked[name]:
            entry["problem"] = "not as confirmed: not changed"
            continue
        written.append(name)
        print(f"obs-cameras: {name}: {entry['before']} -> {want}", file=sys.stderr)
        entry["after"] = None
        strih.ask("SetInputSettings", {"inputName": name, "overlay": True,
                                       "inputSettings": {key: want[k] for k, key in KEYS.items()
                                                         if want[k] != entry["before"][k]}})
        entry["after"] = strih.on(name)
        if entry["after"] != want:
            entry["problem"] = "the write did not change it"


def _is_pair(value) -> bool:
    return value is None or (isinstance(value, dict) and set(value) == set(KEYS))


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
    p.add_argument("--asked", required=True, type=json.loads, help="the inputs confirmed, as they stood then (JSON)")
    p.add_argument("--restreamer", required=True, help="the URL of restreamer's status on the stream PC")
    p.add_argument("--deadline", type=obs_outputs.seconds, default=DEADLINE_S, help="seconds for the writes")
    a = p.parse_args(argv)
    found, written = {"error": None, "inputs": {}}, []
    try:
        venue = rig_links_check.venue(a.venue)
        with obs_outputs.limited(a.deadline):
            put_back(Strih(venue, a.restreamer), a.declared, a.asked, found, written)
    except (Exception, SystemExit) as exc:  # noqa: BLE001 - venue() and obs_phase2 (no websocket-client) exit
        in_use = isinstance(exc, InUse)
        why = str(exc) if in_use else f"{STRIH}: {type(exc).__name__}: {exc}"
        if not written:
            print(f"{why}: nothing is changed", file=sys.stderr)
            return 2
        found["error"] = f"{why}: nothing more is changed" if in_use else why
        for name, want in a.declared.items():
            entry = found["inputs"][name]
            if name not in written and entry["problem"] is None and entry["before"] != want:
                entry["problem"] = "not changed"
        unknown = [n for n, e in found["inputs"].items() if e["after"] is None and e["before"] is not None]
        if unknown:
            try:
                with obs_outputs.limited(AGAIN_S):
                    strih = Strih(venue, a.restreamer)
                    for name in unknown:
                        found["inputs"][name]["after"] = strih.on(name)
            except (Exception, SystemExit) as again:  # noqa: BLE001 - said as not known
                print(f"obs-cameras: not read again: {type(again).__name__}: {again}", file=sys.stderr)
    print(json.dumps(found))
    done = all(found["inputs"][n]["after"] == w for n, w in a.declared.items())
    return 0 if done and found["error"] is None else 1


if __name__ == "__main__":
    sys.exit(main())
