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
import subprocess
import sys
from pathlib import Path

HERE = Path(os.path.realpath(__file__)).parent
sys.path.insert(0, str(HERE))
import rig_links_check  # noqa: E402
import streamer  # noqa: E402

INTERCOM = "intercom-cambox"
SHADING_PORT = 8770     # the strih's shading panel: its status (contract v2) says for each camera whether its relay answers
NO_RELAY = "relay-unreachable"
RATE_OFF = 0.01         # how far a rate may be from the declared one: 59.94 is 60, 50 is not
ON_PURPOSE = "off on purpose (TEST)"
NO_PICTURE = "gets no test picture (TEST)"
NO_SENDER = "its declared sender: not read"
LINK_RATE_MIN = 0.9     # of a JPEG XS link's 30 pictures: it delivers (what it lost is the rig test's to grade)
STRIH = "the strih's OBS"
VSWITCHER = "the strih's vswitcher"  # in OBS's place (#329); it ties no camera to a sender and is set on its own page
COUNTED_S = 1.0         # vswitcher counts anew once a second: a window of its reads may hold a second less


def declared(scripts: Path, boxes: dict) -> dict:
    """{"ports": {camera: port}, "intercom": [camera, ...], "addresses": addresses(), "senders": senders()} of the venue's BOXES (rig_test.box_facts). Raises ValueError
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
    found = addresses(scripts, sorted(set(ports) | set(boxes["cameras"])))
    return {"ports": ports, "intercom": intercom, "addresses": found, "senders": senders(boxes, found)}


def input_of(cam: str) -> str:
    return f"JXS {cam} src"


def addresses(scripts: Path, cams: list) -> dict:
    """{camera: the address its box sends from} by camera_resolve of the bundle's camera-set.sh, as mediabox derives a
    declared sender; a camera it does not know is left out."""
    # each camera on its own, as strih-jxs-sender.sh does it: one the file does not know must not lose the others
    script = ('f="$1"; shift; for c; do (CAMERA_ACTIVE_SET="$c"; . "$f" >&2 && camera_resolve "$c" >&2 && echo "$c $CAMERA_IP"); done; '
              'exit 0')
    try:
        r = subprocess.run(["bash", "-c", script, "rig-check", str(Path(scripts) / "camera-set.sh"), *cams], capture_output=True,
                           text=True, timeout=20)
    except (OSError, subprocess.TimeoutExpired) as exc:
        print(f"rig-check: the cameras' addresses did not read: {exc!r}", file=sys.stderr)
        return {}
    if r.stderr.strip():
        print(f"rig-check: camera-set.sh: {r.stderr.strip()}", file=sys.stderr)
    return dict(ln.split() for ln in r.stdout.splitlines() if re.fullmatch(r"cam\d+ \d+(\.\d+){3}", ln))


def senders(boxes: dict, found: dict) -> dict:
    """{camera: the one address its input takes pictures from} by the strih's `STRIH_JXS_CAMERA_SENDER_BIND` and the
    addresses FOUND: "" (any sender) while it is off; a camera whose sender cannot be derived is left out."""
    if boxes["jxs_sender_bind"] == "off":
        return dict.fromkeys(boxes["cameras"], "")
    return {c: found[c] for c in boxes["cameras"] if c in found} if boxes["jxs_sender_bind"] == "on" else {}


def to_put_back(boxes: dict, facts: dict) -> dict:
    """{input: {"camera", "port", "sender"}} of the venue's cameras, as obs_cameras.py takes it (FACTS: declared());
    sender None = it could not be derived. Raises ValueError for a camera without a declared port."""
    found = {}
    for cam in boxes["cameras"]:
        if cam not in facts["ports"]:
            raise ValueError(f"STRIH_JXS_CAMERAS of the strih names no port of {cam}")
        found[input_of(cam)] = {"camera": int(cam[3:]), "port": facts["ports"][cam], "sender": facts["senders"].get(cam)}
    return found


def _whose(sender: str | None, cams: dict) -> str:
    """A sender in words, by the cameras' addresses CAMS."""
    if not sender:
        return "sender not read" if sender is None else "no sender"
    return next((f"{cam}'s sender" for cam, address in cams.items() if address == sender), f"sender {sender}")


def _on(has: dict | None, cams: dict | None = None) -> str:
    """The camera and port an input is set to, in words; with CAMS (the cameras' addresses) its sender too."""
    if has is None or has["port"] is None or has["camera"] is None:
        return "not read"
    return f"cam{has['camera']}, port {has['port']}" + ("" if cams is None else f", {_whose(has['sender'], cams)}")


def _said(faults: list, facts: list) -> tuple:
    return not faults, [f"FAIL: {x}" for x in faults] + facts


def _number(value) -> bool:
    return isinstance(value, (int, float)) and not isinstance(value, bool)


def _off(rate: float, want: float) -> bool:
    return abs(rate - want) > want * RATE_OFF


def versions(snap: dict, cameras: list, pins: dict, pins_are: str) -> tuple:
    """Every app against its pin, by the rig test's own rule. A camera's intercom that is stopped is `intercom`'s."""
    faults, cutter = [], rig_links_check.cuts(snap["strih"])
    for cam in cameras:
        side = snap["cams"].get(cam)
        if side is None:
            faults.append(f"{cam}: versions not read")
            continue
        apps = ["vcapture", "dsync"] + ([] if INTERCOM in side["stopped"] else [INTERCOM])
        rig_links_check._versions(cam, side, pins, apps, faults, cutter)
    for name, apps in (("strih", (cutter, "dsync", "intercom-hub")),
                       ("stream", (rig_links_check.cuts(snap["stream"]), "dsync"))):
        rig_links_check._versions(name, snap[name], pins, apps, faults, cutter)
    return _said(faults, [pins_are])


def cameras(first: dict, last: dict, cams: list, want: tuple, filmed: list | None = None) -> tuple:
    """Each camera's input over the two reads: the format declared (WANT: width, height, pictures a second), pictures
    counting, not black. Of one that is not among FILMED (None = all are) only that its computer answers."""
    faults, facts = [], []
    width, height, fps = want
    for cam in cams:
        a, b = first["cams"].get(cam), last["cams"].get(cam)
        if b is None:
            faults.append(f"{cam}: not read")
            continue
        if filmed is not None and cam not in filmed:
            facts.append(f"{cam}: {NO_PICTURE}")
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


def strih_inputs(first: dict, last: dict, obs: dict, cams: list, facts_of: dict) -> tuple:
    """Each camera's JPEG XS input of the strih: set to its declared camera, port and sender (OBS; FACTS_OF is
    declared()'s), its pictures coming (`:8899`)."""
    faults, facts = [], []
    who, senders = (VSWITCHER, False) if obs.get("app") == "vswitcher" else (STRIH, True)
    took = (last["strih"].get("read_at") or 0) - (first["strih"].get("read_at") or 0)
    a, b = (rig_links_check._by_name(s, "strih") for s in (first, last))
    if "error" in obs:
        faults.append(f"{who}: which camera each input is on: not read ({obs['error']})")
    for cam in cams:
        name, bad = input_of(cam), []
        port, number, link = facts_of["ports"].get(cam), int(cam[3:]), b.get(name)
        sender = facts_of["senders"].get(cam)
        if port is None:
            bad.append("the venue's facts declare no JPEG XS port for it")
        elif "error" not in obs:
            has = obs["jxs"].get(name)
            if has is None:
                bad.append(f"{who} has no such JPEG XS input")
            elif (has["port"], has["camera"]) != (port, number):
                bad.append(f"set to {_on(has)}; {cam}, port {port} declared")
            elif link and link.get("source") not in (None, cam):
                bad.append(f"its pictures come from {link['source']}")
            if not senders:
                pass
            elif sender is None:
                bad.append(NO_SENDER)
            elif has is not None and has["sender"] != sender:
                tied, wanted = (_whose(x, facts_of["addresses"]) for x in (has["sender"], sender))
                bad.append(f"tied to {tied}; {wanted} declared")
        rate = (link or {}).get("fps")
        new = rig_links_check._delta(a.get(name), link, "jxs_frames")
        if rate is None and new is not None and took > COUNTED_S:
            rate = min(new / (took - COUNTED_S), float(rig_links_check.FPS))
        if link is None:
            bad.append("its pictures: not read")
        else:
            if not link.get("source"):
                bad.append("whose pictures come: not read")
            bad += _counting(new)
            if not _number(rate):
                bad.append("pictures a second not read")
            elif rate < rig_links_check.FPS * LINK_RATE_MIN:
                bad.append(f"{rate:g} pictures a second, {rig_links_check.FPS} expected")
        faults += [f"strih, {name}: {x}" for x in bad]
        if not bad and "error" not in obs:
            facts.append(f"{name}: on {cam}, {rate:g} pictures a second")
    return _said(faults, facts)


def _wrong(name: str, has: dict, want: dict, cams: dict) -> dict:
    """One of a report's `wrong_inputs`: what the page confirms and `--kind cameras --inputs` takes back."""
    return {"input": name, "was": has, "from": _on(has, cams), "to": _on(want, cams)}


def as_asked(asked: list, targets: dict, cams: dict) -> dict:
    """{input: how it stood when it was confirmed} of ASKED (`wrong_inputs` sent back), None for one that is declared
    otherwise by now."""
    return {w["input"]: w["was"] if w["input"] in targets and _on(targets[w["input"]], cams) == w["to"] else None
            for w in asked}


def wrong_inputs(obs: dict, cams: list, facts: dict) -> list | None:
    """The cameras' inputs of the strih whose camera, port or sender is not the declared one (_wrong), None when OBS was
    not read: what `--kind cameras` can put back (not an input that is not there, or whose declared sender is not
    known)."""
    if "error" in obs:
        return None
    if obs.get("app") == "vswitcher":  # its cameras are set at its installation, nothing here writes them
        return []
    wrong = []
    for cam in cams:
        has, port, sender = obs["jxs"].get(input_of(cam)), facts["ports"].get(cam), facts["senders"].get(cam)
        want = {"camera": int(cam[3:]), "port": port, "sender": sender}
        if None not in (has, port, sender) and has != want:
            wrong.append(_wrong(input_of(cam), has, want, facts["addresses"]))
    return wrong


def put_back(inputs: dict, targets: dict, cams: dict, error: str | None = None) -> tuple:
    """-> (ok, lines, the inputs still wrong): where each input of TARGETS (to_put_back) is by INPUTS (obs_cameras.py's
    `inputs`), and what ended the writes (ERROR). CAMS: the cameras' addresses."""
    faults, facts, wrong = [error] if error else [], [], []
    for name, want in targets.items():
        was, now, problem = (inputs[name][k] for k in ("before", "after", "problem"))
        if now == want:
            facts.append(f"{name}: on {_on(now, cams)}" if was == now else
                         f"{name}: was on {_on(was, cams)}; now on {_on(now, cams)}")
            continue
        at = f"on {_on(now, cams)}" if now else f"was on {_on(was, cams)}, now not read" if was else "not read"
        declared_as = _on(want, None if want["sender"] is None else cams)
        faults.append(f"strih, {name}: {at}; {declared_as} declared" + (f": {problem}" if problem else ""))
        if now and want["sender"] is not None:
            wrong.append(_wrong(name, now, want, cams))
    return *_said(faults, facts), wrong


def outputs(obs: dict, live: bool | None, why: str, test: bool = False) -> tuple:
    """No test burn on any input of either OBS (a fact when the rig stands in TEST) and no NDI camera input in a scene
    (the cameras are JPEG XS; an operator's emergency source is named, never touched); the stream and the recording on or off are facts, a recording is a fault
    only when restreamer says no event is live (LIVE, None = it does not say: WHY)."""
    faults, facts = [], []
    strih = VSWITCHER if obs["strih"].get("app") == "vswitcher" else STRIH
    for name, box in ((strih, obs["strih"]), (streamer.called(obs["stream"].get("app")), obs["stream"])):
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
    """Each camera's shading relay answers the strih's shading panel (STATUS, its contract v2 status; None: WHY) and has
    its camera. TEST_CAMERA as `intercom` has it: only its relay that does not answer is off on purpose."""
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
        elif control != "ok":
            faults.append(f"{cam}: the shading relay: {control}")
        else:
            facts.append(f"{cam}: runs")
    return _said(faults, facts)
