"""dcontroller#434 -- streamer as the program that makes the broadcast on a stream PC in OBS's place: what the rig tools
ask of an OBS there, over streamer's HTTP API (its docs/API.md; the status is the rig's service contract v2).

A stream PC is streamer's while streamer says `state: on` and no OBS runs there: beside one, streamer is only tried and
the services go through OBS (`rig_links_check.on_stream`; the server's rule is `video::streamer::on`).

Its pictures are `pre`, `pro`, `post` and `test`. A client that is no person is a tool, and streamer itself refuses it:
PRO in any place, every change of the picture while anything is broadcast or recorded, and a start or a stop without
TEST on the air. A refusal is an OSError with streamer's own words.

GET is the caller's `get(url, quiet)` -> a JSON object or list, {} for no answer.
"""
from __future__ import annotations

import http.client
import os
import urllib.error

import rig_http
from vswitcher import SOUND, _kept

APP = "streamer"
PORT = 8785
CLIENT = "dcontroller"  # `x-client`, what streamer's log keeps of a command
TEST = "test"
PRO = "pro"             # for people only
FIRST = "pre"           # a service begins with it
ANSWER_S = 5.0
OUTPUTS = {"Stream": "broadcast", "Record": "recording"}
RUNS = {"broadcast": "live", "recording": "writing"}


def called(app: str | None) -> str:
    """The program of the stream PC in a report's words: APP is what an answer names, None = its OBS."""
    return f"the stream PC's {APP if app == APP else 'OBS'}"


def is_on(output: dict) -> bool:
    """An output of its state counts as on while it is wanted, since an outage of the broadcast is no end, and while its
    state is any but `off`."""
    return output.get("on") is not False or output.get("state") != "off"


def api(host: str) -> str:
    return f"http://{_at(host)}/api/v1"


def _at(host: str) -> str:
    """Where it is asked. The environment is the tests' own: they never reach a real box."""
    return os.environ.get("RIG_STREAMER_AT") or f"{host}:{PORT}"


def on(host: str) -> dict | None:
    """The status of the streamer that says it is on on HOST, else None. Whether it has the stream PC, or is only tried
    beside an OBS that runs, is `rig_links_check.on_stream`'s to say. There is none where no connection comes about, or
    where somebody else answers. One that takes the connection and does not answer may be broadcasting: that is raised."""
    try:
        status = rig_http.get_json(f"http://{_at(host)}/api/status", ANSWER_S)
    except urllib.error.HTTPError as exc:
        if exc.code < 500:
            return None
        raise OSError(f"streamer's status did not read: {exc}") from exc
    except (urllib.error.URLError, ValueError):
        return None
    except (OSError, http.client.HTTPException) as exc:  # the connection stood
        raise OSError(f"streamer's status did not read: {type(exc).__name__}: {exc}") from exc
    return status if isinstance(status, dict) and status.get("app") == APP and status.get("state") == "on" else None


class Streamer:
    """What rig_links_check's `Obs` is for an OBS: its two outputs and their switch; besides, the picture on the air."""

    def __init__(self, host: str):
        self.api = api(host)

    def state(self) -> dict:
        state = rig_http.get_json(f"{self.api}/state", ANSWER_S)
        if not isinstance(state, dict) or not all(isinstance(state.get(k), kind) for k, kind in (
                ("program", str), ("preview", str), ("sources", list), ("broadcast", dict), ("recording", dict))):
            raise ValueError("streamer's state does not say what is on the air, broadcast and recorded")
        return state

    def command(self, name: str, **args) -> dict:
        return rig_http.post_json(f"{self.api}/{name}", args, ANSWER_S, CLIENT)

    def load(self) -> dict:
        state = self.state()
        return {key: is_on(state[of]) for key, of in (("streaming", "broadcast"), ("recording", "recording"))}

    def runs(self) -> dict:
        """Whether pictures go out now, and into the file."""
        state = self.state()
        return {key: state[of].get("state") == RUNS[of]
                for key, of in (("streaming", "broadcast"), ("recording", "recording"))}

    def call(self, request: str) -> dict:
        """OBS's words for the switches (`StartStream`, `StopRecord` ...), the ones the grade and its clean-up use."""
        on = request.startswith("Start")
        return self.command(OUTPUTS[request.removeprefix("Start" if on else "Stop")], on=on)


PICTURE = {"received": "jxs_frames", "damaged": "jxs_concealed", "lost": "jxs_lost_frames", "resendHoldMs": "resend_hold_ms",
           "asked": "jxs_asked_datagrams", "recovered": "jxs_recovered", "tooLate": "jxs_too_late", "latencyMs": "latency_ms",
           "repeated": "repeated", "dropped": "dropped", "surplus": "surplus", "signal": "signal"}


def side(get, host: str, status: dict) -> dict:
    """What rig_links_check reads of a stream PC: the program's link, the sound and streamer's version. The counts begin
    at `sinceMs`: the engine that counts can start again under the same `run_id` (zbynekdrlik/streamer#13). What streamer
    does not say has no link: not read, never a clean one."""
    inputs = get(f"{api(host)}/inputs")
    counted = isinstance(inputs, dict) and isinstance(inputs.get("sinceMs"), int)
    since = {"counters_since": inputs["sinceMs"] if counted else None, "direction": "in"}
    picture, sound = (inputs.get(k) if counted else None for k in ("picture", "sound"))
    links = []
    if isinstance(picture, dict):
        said = dict(dict.fromkeys(("jxs_lost_frames", "repeated", "dropped")), **_kept(picture, PICTURE))
        links.append(dict(said, **since, kind="jxs", sink_input="JXS PGM src", source=picture.get("from"), jxs_undecodable=0))
    if isinstance(sound, dict) and "packets" in sound:
        links.append(dict(_kept(sound, {**SOUND, "signal": "signal"}), **since, kind="dante", sink_input="dante-input"))
    return {"app": APP, "connections": links, "versions": {APP: status.get("version")}}


def inputs(program: Streamer) -> dict:
    """What obs_inputs.py reads of an OBS: the outputs. streamer has no inputs that somebody sets, no NDI camera and no
    marker outside TEST."""
    return {"app": APP, **program.load(), "burning": [], "jxs": {}, "ndi_cameras": []}
