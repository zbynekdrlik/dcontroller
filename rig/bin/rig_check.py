#!/usr/bin/env python3
"""dcontroller#259 step 4 -- what the rig check (rig_test.py --kind check) says about a venue: pure judgements over what
the runner read, each `-> (ok, lines)`. A fault is a line `FAIL: <machine>: <what>`, the rest are facts; a thing that
did not read is a fault ("not read"), never a pass.

What is judged by: the cameras of the venue's strih (`STRIH_CAMERAS`), the camera and port each JPEG XS input belongs to
(`STRIH_JXS_CAMERAS`), the services a camera runs (`mediabox-boxes/<camera>.env`), all of mediabox's box facts in the
helper bundle; the cameras' input format is rig/facts/venues.toml's `camera_input`.
"""
from __future__ import annotations

import os
import re
import sys
from pathlib import Path

HERE = Path(os.path.realpath(__file__)).parent
sys.path.insert(0, str(HERE))
import rig_links_check  # noqa: E402

INTERCOM = "intercom-cambox"
SHADING_PORT = 8770     # the strih's shading panel: its status (contract v2) says for each camera whether its relay answers
NO_RELAY = "relay-unreachable"
RATE_OFF = 0.01         # how far a rate may be from the declared one: 59.94 is 60, 50 is not
ON_PURPOSE = "off on purpose (TEST)"
LINK_RATE_MIN = 0.9     # of a JPEG XS link's 30 pictures: it delivers (what it lost is the rig test's to grade)
STRIH, STREAM = "the strih's OBS", "the stream PC's OBS"


def declared(scripts: Path, boxes: dict) -> dict:
    """{"ports": {camera: port}, "intercom": [camera, ...]} of the venue's BOXES (rig_test.box_facts). Raises ValueError
    or OSError when a camera's own facts are not there."""
    ports = {}
    for entry in boxes["jxs_cameras"].split():
        m = re.fullmatch(r"(\d+):(\d+)", entry)
        if m is None:
            raise ValueError(f"STRIH_JXS_CAMERAS of the strih names no camera and port: {entry!r}")
        ports[f"cam{m[1]}"] = int(m[2])
    intercom = []
    for cam in boxes["cameras"]:
        f = Path(scripts) / "mediabox-boxes" / f"{cam}.env"
        m = re.search(r"^MEDIABOX_SERVICES=(.*)$", f.read_text(encoding="utf-8"), re.MULTILINE)
        if m is None:
            raise ValueError(f"{f.name} names no MEDIABOX_SERVICES")
        if INTERCOM in m[1].split():
            intercom.append(cam)
    return {"ports": ports, "intercom": intercom}


def _said(faults: list, facts: list) -> tuple:
    return not faults, [f"FAIL: {x}" for x in faults] + facts


def _number(value) -> bool:
    return isinstance(value, (int, float)) and not isinstance(value, bool)


def _off(rate: float, want: float) -> bool:
    return abs(rate - want) > want * RATE_OFF


def versions(snap: dict, cameras: list, pins: dict, pins_are: str) -> tuple:
    """Every app against its pin, by the rig test's own rule. A camera's intercom that is stopped is `intercom`'s."""
    faults = []
    for cam in cameras:
        side = snap["cams"].get(cam)
        if side is None:
            faults.append(f"{cam}: versions not read")
            continue
        apps = ["vcapture", "dsync"] + ([] if INTERCOM in side["stopped"] else [INTERCOM])
        rig_links_check._versions(cam, side, pins, apps, faults)
    for name, apps in (("strih", ("obs", "dsync", "intercom-hub")), ("stream", ("obs", "dsync"))):
        rig_links_check._versions(name, snap[name], pins, apps, faults)
    return _said(faults, [pins_are])


def cameras(first: dict, last: dict, cams: list, want: tuple) -> tuple:
    """Each camera's input over the two reads: the format declared (WANT: width, height, pictures a second), pictures
    counting, not black."""
    faults, facts = [], []
    width, height, fps = want
    for cam in cams:
        a, b = first["cams"].get(cam), last["cams"].get(cam)
        if b is None:
            faults.append(f"{cam}: not read")
            continue
        bad = []
        size = b["capture_format"] if isinstance(b["capture_format"], dict) else {}
        got = [size.get(k) for k in ("width", "height", "fps")]
        if not all(map(_number, got)):
            bad.append("input format not read")
        elif (got[0], got[1]) != (width, height) or _off(got[2], fps):
            bad.append(f"input {got[0]}x{got[1]} at {got[2]:g}, {width}x{height} at {fps:g} declared")
        rate, black = b["capture_fps"], b["black"]
        if not _number(rate):
            bad.append("pictures a second not read")
        elif _off(rate, fps):
            bad.append(f"{rate:g} pictures a second captured, {fps:g} declared")
        if black is True:
            bad.append("the picture is black")
        elif black is not False:
            bad.append("black or not: not read")
        bad += _counting(rig_links_check._delta(a, b, "capture_frames"))
        faults += [f"{cam}: {x}" for x in bad]
        if not bad:
            facts.append(f"{cam}: {width}x{height}, {rate:g} pictures a second, not black")
    return _said(faults, facts)


def _counting(new: int | None) -> list:
    if new is None:
        return ["picture count not read twice"]
    if new < 0:
        return ["restarted during the check"]
    return [] if new else ["no new picture between the two reads"]


def strih_inputs(first: dict, last: dict, obs: dict, cams: list, ports: dict) -> tuple:
    """Each camera's JPEG XS input of the strih: set to its declared camera (OBS), its pictures coming (`:8899`)."""
    faults, facts = [], []
    a, b = (rig_links_check._by_name(s, "strih") for s in (first, last))
    if "error" in obs:
        faults.append(f"{STRIH}: which camera each input is on: not read ({obs['error']})")
    for cam in cams:
        name, bad = f"JXS {cam} src", []
        port, number, link = ports.get(cam), int(cam[3:]), b.get(name)
        if port is None:
            bad.append("the venue's facts declare no JPEG XS port for it")
        elif "error" not in obs:
            has = obs["jxs"].get(name)
            if has is None:
                bad.append(f"{STRIH} has no such JPEG XS input")
            elif (has["port"], has["camera"]) != (port, number):
                on = "not read" if has["port"] is None or has["camera"] is None else f"cam{has['camera']}, port {has['port']}"
                bad.append(f"set to {on}; {cam}, port {port} declared")
            elif link and link.get("source") not in (None, cam):
                bad.append(f"its pictures come from {link['source']}")
        rate = (link or {}).get("fps")
        if link is None:
            bad.append("its pictures: not read")
        else:
            if not link.get("source"):
                bad.append("whose pictures come: not read")
            bad += _counting(rig_links_check._delta(a.get(name), link, "jxs_frames"))
            if not _number(rate):
                bad.append("pictures a second not read")
            elif rate < rig_links_check.FPS * LINK_RATE_MIN:
                bad.append(f"{rate:g} pictures a second, {rig_links_check.FPS} expected")
        faults += [f"strih, {name}: {x}" for x in bad]
        if not bad and "error" not in obs:
            facts.append(f"{name}: on {cam}, {rate:g} pictures a second")
    return _said(faults, facts)


def outputs(obs: dict, live: bool | None, why: str, test: bool = False) -> tuple:
    """No test burn on any input of either OBS (a fact when the rig stands in TEST) and no NDI camera input in a scene
    (the cameras are JPEG XS; an operator's emergency source is named, never touched); the stream and the recording on or off are facts, a recording is a fault
    only when restreamer says no event is live (LIVE, None = it does not say: WHY)."""
    faults, facts = [], []
    for name, box in ((STRIH, obs["strih"]), (STREAM, obs["stream"])):
        if "error" in box:
            faults.append(f"{name}: not read ({box['error']})")
            continue
        if box["burning"]:
            burned = f"{name}: the test marker is burned into {', '.join(box['burning'])}"
            if test:
                facts.append(f"{burned}, on purpose (TEST)")
            else:
                faults.append(burned)
        faults += [f"{name}: the NDI camera input {x['input']} ({x['sender']}) is shown in {', '.join(x['scenes'])}"
                   for x in box["ndi_cameras"]]
        if box["recording"] and live is False:
            faults.append(f"{name}: records and no event is live")
        on = [f"{what} {'on' if box[key] else 'off'}" for what, key in (("stream", "streaming"), ("recording", "recording"))]
        facts.append(f"{name}: {', '.join(on)}")
    if live is None:
        faults.append(f"restreamer on the stream PC: whether an event is live: not read ({why})")
    else:
        facts.append(f"restreamer: {'an event is live' if live else 'no event is live'}")
    return _said(faults, facts)


def intercom(snap: dict, cams: list, test_camera: str | None = None) -> tuple:
    """The intercom of each camera whose box facts name it runs, by the box's own status. TEST_CAMERA: the camera whose
    intercom the rig's TEST turned off, None in EVENT."""
    if not cams:
        return _said([f"no camera's box facts name an intercom ({INTERCOM})"], [])
    faults, runs, facts = [], [], []
    for cam in cams:
        box = snap["cams"].get(cam) or {}
        stopped = (box.get("stopped") or {}).get(INTERCOM)
        if stopped and cam == test_camera:
            facts.append(f"{cam}: {ON_PURPOSE}")
        elif stopped:
            faults.append(f"{cam}: the intercom does not run ({stopped})")
        elif (box.get("versions") or {}).get(INTERCOM):
            runs.append(cam)
        else:
            faults.append(f"{cam}: the intercom: not read")
    return _said(faults, ([f"runs: {', '.join(runs)}"] if runs else []) + facts)


def relays(status, why: str, cams: list, test_camera: str | None = None) -> tuple:
    """Each camera's shading relay answers the strih's shading panel (STATUS, its contract v2 status; None: WHY). What
    the relay says of its camera (`no-camera-link`) is a fact: readiness judges the camera's control. TEST_CAMERA as `intercom` has it."""
    if status is None:
        return _said([f"the strih's shading panel: not read ({why})"], [])
    faults, facts = [], []
    said = status.get("cameras") if isinstance(status, dict) else None
    for cam in cams:
        entry = said.get(cam) if isinstance(said, dict) else None
        control = entry.get("control") if isinstance(entry, dict) else None
        if not isinstance(control, str) or not control:
            faults.append(f"{cam}: the shading relay: not read")
        elif control == NO_RELAY and cam == test_camera:
            facts.append(f"{cam}: {ON_PURPOSE}")
        elif control == NO_RELAY:
            faults.append(f"{cam}: the shading relay does not answer")
        else:
            facts.append(f"{cam}: runs" + ("" if control == "ok" else f" ({control})"))
    return _said(faults, facts)
