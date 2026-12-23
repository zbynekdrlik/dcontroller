"""dcontroller#329 -- vswitcher as the program that cuts on a strih in OBS's place: what the rig test and the rig check
read of it, in the shapes they read of an OBS box. Only GETs on its port (its docs/API.md; the status is the rig's service
contract v2). A healthy OBS that says `state: on` has the strih; else the vswitcher that says it, beside an OBS with
a fault (one that crashed goes on saying `on`) only when a camera comes to it.

GET is the caller's `get(url, quiet)` -> a JSON object or list, {} for no answer.
"""
from __future__ import annotations

import re
import time  # noqa: F401

APP = "vswitcher"
PORT = 8780
OBS_PORT = 8899


def cutting(get, host: str) -> dict | None:
    """The status of the vswitcher that cuts on HOST, None when none runs there, it is off, or OBS cuts."""
    def on(port: int, app: str) -> dict | None:
        status = get(f"http://{host}:{port}/api/status", quiet=True)
        return status if isinstance(status, dict) and status.get("app") == app and status.get("state") == "on" else None

    found = on(PORT, APP)
    obs = on(OBS_PORT, "obs") if found else None
    if obs and (obs.get("health") == "ok" or not _a_camera_comes(found)):
        return None
    return found


def _a_camera_comes(status: dict) -> bool:
    links = [x for x in status.get("links") or [] if isinstance(x, dict)]
    return any(str(x.get("id")).startswith("camera/") and x.get("health") == "ok" for x in links)


def _cameras(get, host: str) -> list:
    cameras = get(f"http://{host}:{PORT}/api/v1/cameras")
    return [c for c in cameras if isinstance(c, dict) and c.get("way") == "jpeg-xs"] if isinstance(cameras, list) else []


def _state(get, host: str) -> dict:
    state = get(f"http://{host}:{PORT}/api/v1/state")
    return state if isinstance(state, dict) else {}


def _kept(of: dict, names: dict) -> dict:
    """The fields of OF under the names an OBS box gives them; what vswitcher does not say stays unsaid, never 0."""
    return {name: of[key] for key, name in names.items() if of.get(key) is not None}


CAMERA = {"received": "jxs_frames", "damaged": "jxs_concealed", "lost": "jxs_lost_frames", "resendHoldMs": "resend_hold_ms",
          "asked": "jxs_asked_datagrams", "recovered": "jxs_recovered", "tooLate": "jxs_too_late", "latencyMs": "latency_ms"}
SOUND = {"packets": "rx_packets", "lost": "rx_loss", "gaps": "rx_gaps", "underruns": "underruns"}


def side(get, host: str, status: dict) -> dict:
    """What rig_links_check reads of a strih: its links and vswitcher's version. Its counts begin with its run."""
    since = {"counters_since": status.get("run_id"), "direction": "in"}
    # a picture that came and could not be read is one of `lost`
    links = [dict({"jxs_lost_frames": None, **_kept(c, CAMERA)}, **since, kind="jxs", sink_input=f"JXS {c.get('camera')} src", source=c.get("camera"),
                  jxs_undecodable=0) for c in _cameras(get, host)]
    sound = _state(get, host).get("sound")
    if isinstance(sound, dict) and "packets" in sound:
        links.append(dict(_kept(sound, SOUND), **since, kind="dante", sink_input="dante-input"))
    return {"app": APP, "connections": links, "versions": {APP: status.get("version")}}


def inputs(get, host: str) -> dict:
    """What obs_inputs.py reads of an OBS: the outputs, and each camera's port. vswitcher burns no test marker, sends no
    stream and ties no camera to a sender. Raises ValueError for an answer that does not say it."""
    state = _state(get, host)
    if not isinstance(state.get("recording"), dict):
        raise ValueError("vswitcher's state does not say whether it records")
    records = [state["recording"], *(state.get("cameraRecordings") or {}).values()]
    jxs = {}
    for c in _cameras(get, host):
        camera, port = re.fullmatch(r"cam(\d+)", str(c.get("camera"))), re.search(r":(\d+)$", str(c.get("address")))
        jxs[f"JXS {c.get('camera')} src"] = {"camera": int(camera[1]) if camera else None,
                                             "port": int(port[1]) if port else None, "sender": None}
    return {"app": APP, "streaming": False, "recording": any(r.get("active") is True for r in records), "burning": [],
            "jxs": jxs, "ndi_cameras": []}
