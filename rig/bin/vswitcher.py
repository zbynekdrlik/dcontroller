"""dcontroller#329 -- vswitcher as the program that cuts on a strih in OBS's place: what the rig test and the rig check
read of it, in the shapes they read of an OBS box. Only GETs on its port (its docs/API.md; the status is the rig's service
contract v2). A strih is read from the vswitcher that says `state: on` unless OBS says it too and gets the cameras:
an OBS that crashed goes on saying `on`.

GET is the caller's `get(url, quiet)` -> a JSON object or list, {} for no answer.
"""
from __future__ import annotations

import re
import time

APP = "vswitcher"
PORT = 8780
OBS_PORT = 8899
OBS_COUNTS_S = 7  # OBS's log gives its counts every 5 s


def says_on(get, at: str, app: str) -> dict | None:
    """The status of the APP that answers at AT (host:port) and says it is on, else None."""
    status = get(f"http://{at}/api/status", quiet=True)
    return status if isinstance(status, dict) and status.get("app") == app and status.get("state") == "on" else None


def cutting(get, host: str) -> dict | None:
    """The status of the vswitcher that cuts on HOST, None when none runs there, it is off, or OBS cuts."""
    found = says_on(get, f"{host}:{PORT}", APP)
    return None if found and says_on(get, f"{host}:{OBS_PORT}", "obs") and _obs_gets_cameras(get, host) else found


def _obs_gets_cameras(get, host: str) -> bool:
    """Whether OBS's pictures of a camera grow (the server's `vswitcher::on` decides by the same). A read that fails says
    nothing and is asked once more; an OBS not read twice gets none."""
    def pictures() -> dict | None:
        read = get(f"http://{host}:{OBS_PORT}/video-connections.json")
        lines = read.get("connections") if isinstance(read, dict) else None
        return {(read.get("run_id"), c.get("id")): c["frames_received"] for c in lines if isinstance(c, dict)
                and c.get("direction") == "in" and c.get("source") and isinstance(c.get("frames_received"), int)
                } if isinstance(lines, list) else None

    before = pictures()
    for _ in range(2):
        time.sleep(OBS_COUNTS_S)
        now = pictures()
        if before is not None and now is not None:
            return any(n > before.get(line, n) for line, n in now.items())
        before = before if now is None else now
    return False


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
    # its counts are left out while nobody counts: then the sound is not read
    sound = get(f"http://{host}:{PORT}/api/v1/sound")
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
