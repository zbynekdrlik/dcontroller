#!/usr/bin/env python3
"""dcontroller#259 step 3 -- the scene on the stream PC's OBS around the rig test's grade: the test scene on program
before the test's stream starts, the scene found there back after it (rig_test.py runs both).

    obs_scene.py take    --venue pp --state FILE [--of obs | streamer]
    obs_scene.py restore --venue pp --state FILE [--of obs | streamer]

The test scene is mediabox's `Development` (camera-box issue 1380), what development streams instead of the real
scene: on stream-pp a generated clip and the muted program picture, on stream-snv the real scene nested, its sound
included (the box facts' `STRIH_STREAM_DEV_SCENE`, `clip` | `nested-pro`; rig_test.py streams the second kind only
when restreamer says no event is live). Its name, the scenes no tool may ever select (`PRO`, the owner's rule of
27.9.2026) and the OBS client with that guard come from mediabox's helper bundle (`stream_dev_scene.py`,
`obs_phase2.py`, RIG_MEDIABOX_SCRIPTS), the venue's stream PC from rig_links_check's `venue()`.

take: with the test scene already on program nothing is changed (a line says so, no FILE). Refuses (exit 2, nothing
changed) when the stream or the recording is on, the test scene does not exist, or a scene no tool may select is on
program or in the preview: it could not be put back, and Studio Mode moves the old program into the preview on a cut,
so the operator's next cut would send another scene than the one prepared. Else it cuts; FILE keeps the program and
preview found and whether the cut landed.

restore: without FILE, with the scene found already on program, with another one there than the test's (somebody cut
meanwhile), or with a never-selected scene in the preview (somebody prepares the event), nothing is touched and a line
says so. Nothing is touched either, and the exit is 1, with an output on, or when OBS never confirmed take's cut and
still shows the old scene (the cut may land later). Else the program and, in Studio Mode, the preview found go back.

A stream PC that streamer has (dcontroller#434) shows pictures in place of scenes: `test` is the test's, `pro` the one no
tool may touch. After a service `post` is on the air and `pro` in the preview: streamer lets a tool take `pro` out of
there and never put it back, so the test runs then and leaves `pre`, the next service's first, in the preview. `pro` in
the preview with `pre` on the air refuses: somebody prepares the service. `--of` names the program the run began with.

Somebody else may work in the same OBS. A cut is sent only from the very scenes that were judged (else they are judged
again), the preview is replaced only while it holds the scene our own cut moved there, and a program that changes
after our cut is somebody's: the command ends and names it. No cut is sent while a transition runs (OBS would change
only the program's name and drop it): the running one is waited out, then the outputs and the scenes are read again. Each cut is read back: no transition running (a scene's
own one is waited out, the cursor does not show it), then STABLE_READS unchanged reads, because Studio Mode moves the
old program into the preview only when the transition ends.

stdout: the lines for the report. Exit: 0 done, or rightly left alone; 1 not done (named on stdout; a take that sent
its cut left FILE, so restore still works); 2 refused, OBS not read, or usage (named on stderr).
"""
from __future__ import annotations

import argparse
import json
import os
import sys
import time
from pathlib import Path

HERE = Path(os.path.realpath(__file__)).parent
sys.path.insert(0, str(HERE))
import obs_outputs  # noqa: E402
import rig_http  # noqa: E402
import rig_links_check  # noqa: E402
import streamer  # noqa: E402

READ_EVERY_S = 0.5
STABLE_READS = 4        # unchanged reads after the transition's end: 1.5 s between the first and the last, mediabox's
                        # own margin for Studio Mode's swap (PREVIEW_SWAP_MARGIN_S)
OWN_TRANSITION_S = 10.0  # a scene's own transition that names no duration (a stinger)
STOOD_S = 1.0           # how long the scenes must have stood before a cut: a quick transition (300 ms by default) is over
DEADLINE_S = 45.0       # the whole command (obs_phase2's own bound is 60 s a request)


class Refused(Exception):
    """Nothing was changed: the reason in plain words."""


class Unfinished(Exception):
    """OBS is not on the scenes wanted, or may not stay there: the reason in plain words."""


class Moved(Exception):
    """Somebody changed the scenes or the outputs since they were judged: nothing was sent, judge again."""


def _log(msg: str) -> None:
    print(f"obs-scene: {msg}", file=sys.stderr)


class Scenes:
    """The scenes of one OBS, through rig_links_check's `Obs` (the bundle's client and its guard)."""

    warning = None  # what the program said of the newest cut, for the report

    def __init__(self, obs: rig_links_check.Obs):
        self.obs = obs  # it put the bundle's scripts on sys.path
        import stream_dev_scene  # the bundle's
        self.test = stream_dev_scene.STREAM_DEV_SCENE
        self.never = frozenset(self.obs.o.NEVER_PROGRAM_SCENES)

    def _ask(self, request: str, data: dict | None = None, ignore_err: bool = False) -> dict:
        return self.obs.o._rpc(self.obs.ws, request, data, ignore_err=ignore_err)

    def read(self) -> dict:
        """{"program", "preview" (None without Studio Mode), "scenes"}."""
        r = self._ask("GetSceneList")
        return {"program": r.get("currentProgramSceneName"), "preview": r.get("currentPreviewSceneName") or None,
                "scenes": [s.get("sceneName") for s in r.get("scenes", [])]}

    def outputs_on(self) -> list:
        return on_of(self.obs.load())

    def in_the_way(self, now: dict) -> str | None:
        """A scene of NOW that no tool may put back once it is gone, and where it stands."""
        for where, name in (("on program", now["program"]), ("in the preview", now["preview"])):
            if name in self.never:
                return f"'{name}' is {where}"
        return None

    def back(self, preview: str | None) -> str | None:
        """What goes into the preview for the PREVIEW found."""
        return preview

    def _moving(self) -> bool:
        cursor = self._ask("GetCurrentSceneTransitionCursor", ignore_err=True).get("transitionCursor")
        return isinstance(cursor, (int, float)) and 0.0 < cursor < 1.0  # OBS's own rule: 0.0 is a T-bar put back

    def _own_transition_s(self, program: str) -> float:
        """How long PROGRAM's own transition (a per-scene override) runs: the cursor does not show it."""
        r = self._ask("GetSceneSceneTransitionOverride", {"sceneName": program}, ignore_err=True)
        if not r.get("transitionName"):
            return 0.0
        ms = r.get("transitionDuration")
        return ms / 1000 if isinstance(ms, (int, float)) else OWN_TRANSITION_S

    def _wait_out(self, program: str) -> None:
        """Until no transition runs: the one the cursor shows, the one PROGRAM itself may have come on with, and for
        at least STOOD_S (the cursor does not show a quick transition an operator clicked either)."""
        until = time.monotonic() + max(STOOD_S, self._own_transition_s(program))
        while self._moving() or time.monotonic() < until:
            time.sleep(READ_EVERY_S)

    def cut(self, judged: dict, program: str, preview: str | None, note=lambda landed: None) -> dict:
        """From the scenes JUDGED (a read()) to PROGRAM, read back until it stays; then PREVIEW (None = whatever OBS
        leaves) goes into the preview, but only over the scene our own cut put there. NOTE(False) right before the
        cut is sent, NOTE(True) once it landed. Moved = not JUDGED any more, nothing was sent.

        Nothing is sent while a transition runs: OBS (30-32, TransitionToScene) would only change the program's name
        and drop the cut, and every read would say it landed with the other scene still on air."""
        own = self._own_transition_s(program)
        self._wait_out(judged["program"])
        if self.outputs_on():  # judged off before the wait: somebody may have started the event's stream since
            raise Moved()
        now = self.read()
        if (now["program"], now["preview"]) != (judged["program"], judged["preview"]):
            raise Moved()
        left = now["program"]
        _log(f"program '{left}' -> '{program}'")
        note(False)
        self._ask("SetCurrentProgramScene", {"sceneName": program})
        ends, landed, stable = time.monotonic() + own, False, 0
        while stable < STABLE_READS:
            time.sleep(READ_EVERY_S)
            now = self.read()
            if now["program"] != program:
                if landed or now["program"] != left:
                    raise Unfinished(f"somebody cut to '{now['program']}' right after it: left as it is")
                stable = 0
                continue
            if not landed:
                landed = True
                note(True)
            if time.monotonic() < ends or self._moving():
                stable = 0
            elif preview and now["preview"] == left != preview:
                _log(f"preview '{left}' -> '{preview}'")
                self._ask("SetCurrentPreviewScene", {"sceneName": preview})
                stable = 0
            else:
                stable += 1
        return now


class Pictures(Scenes):
    """The same of a streamer, whose pictures are `program` and `preview` by their ids."""

    def __init__(self, program: streamer.Streamer):
        self.obs, self.test, self.never = program, streamer.TEST, frozenset({streamer.PRO})

    def read(self) -> dict:
        s = self.obs.state()
        return {"program": s["program"], "preview": s["preview"], "scenes": [x.get("id") for x in s["sources"]]}

    def in_the_way(self, now: dict) -> str | None:
        if now["preview"] == streamer.PRO and now["program"] != streamer.FIRST:
            return None  # after the service
        return super().in_the_way(now)

    def back(self, preview: str | None) -> str | None:
        return streamer.FIRST if preview == streamer.PRO else preview

    def _wait_out(self, program: str) -> None:
        while (self.obs.state().get("transition") or {}).get("active") is not False:
            time.sleep(READ_EVERY_S)

    def cut(self, judged: dict, program: str, preview: str | None, note=lambda landed: None) -> dict:
        """As `Scenes.cut`. streamer's answer to a command comes after the change, so what is read then is on the air. A
        cut that it refuses (Refused) changed nothing."""
        self._wait_out(judged["program"])
        if self.outputs_on():
            raise Moved()
        now = self.read()
        if (now["program"], now["preview"]) != (judged["program"], judged["preview"]):
            raise Moved()
        left = now["program"]
        _log(f"program '{left}' -> '{program}'")
        note(False)
        try:
            said = self.obs.command("program", source=program, kind="cut")
        except rig_http.Refusal as exc:
            raise Refused(f"streamer refused the cut to '{program}': {exc}") from exc
        self.warning = f"'{program}' has no picture" if said.get("warning") == "no_signal" else None
        now = self.read()
        if now["program"] == program:
            note(True)
            if preview and now["preview"] == left != preview:
                _log(f"preview '{left}' -> '{preview}'")
                self.obs.command("preview", source=preview)
                now = self.read()
        if now["program"] != program:
            raise Unfinished(f"somebody cut to '{now['program']}' right after it: left as it is")
        return now


def scenes_of(host: str, of: str | None = None) -> Scenes:
    program = rig_links_check.stream(host, of)
    return Pictures(program) if isinstance(program, streamer.Streamer) else Scenes(program)


def _said(s: dict) -> str:
    return f"'{s['program']}'" + (f" (preview '{s['preview']}')" if s.get("preview") else "")


def on_of(load: dict) -> list:
    return [what for what, key in (("the stream", "streaming"), ("the recording", "recording")) if load[key]]


def are_on(on: list) -> str:
    return f"{' and '.join(on)} {'is' if len(on) == 1 else 'are'} on"


def take(scenes: Scenes, state: Path) -> list:
    while True:  # judged again when somebody changed the scenes since the read
        on = scenes.outputs_on()
        if on:
            raise Refused(f"{are_on(on)}: the scene is not touched")
        now = scenes.read()
        if now["program"] == scenes.test:
            return [f"the test scene {_said(now)} was already on program: nothing is changed, nothing is put back"]
        if scenes.test not in now["scenes"]:
            raise Refused(f"OBS has no scene '{scenes.test}' (the test's own): nothing is changed")
        held = scenes.in_the_way(now)
        if held:
            raise Refused(f"{held}: no tool may put it back, so the rig test does not cut away from it; put another scene "
                          "there first")

        def note(landed: bool) -> None:
            save_state(state, {"program": now["program"], "preview": now["preview"], "landed": landed})

        try:
            after = scenes.cut(now, scenes.test, None, note)
        except Moved:
            continue
        except Refused:
            state.unlink(missing_ok=True)  # nothing to put back
            raise
        return [f"the scene {_said(now)} changed to {_said(after)} for the test"] + ([scenes.warning] if scenes.warning else [])


def save_state(path: Path, found: dict) -> None:
    """Replaced whole: a stop between two writes must not leave an empty file and lose the scene's name."""
    new = path.with_name(path.name + ".new")
    new.write_text(json.dumps(found), encoding="utf-8")
    os.replace(new, path)


def load_state(path: str | Path) -> dict | None:
    """What take found, None without the file."""
    try:
        found = json.loads(Path(path).read_text(encoding="utf-8"))
    except FileNotFoundError:
        return None
    if not isinstance(found, dict) or not isinstance(found.get("program"), str):
        raise ValueError(f"{path} names no program scene")
    return found


def restore(scenes: Scenes, state: Path) -> list:
    was = load_state(state)
    if was is None:
        return ["the scene was not changed"]
    while True:
        on = scenes.outputs_on()
        now = scenes.read()
        if on:
            raise Unfinished(f"{are_on(on)}: the scene is left on '{now['program']}', it was {_said(was)} before the "
                             "test")
        if now["program"] == was["program"]:
            if not was.get("landed"):
                raise Unfinished(f"OBS never confirmed the cut to '{scenes.test}': it may still land; now {_said(now)} "
                                 "as before the test")
            return [f"the scene is on {_said(now)} as before the test"]
        if now["program"] != scenes.test:
            return [f"somebody cut to '{now['program']}' meanwhile: the scene is left as it is"]
        if now["preview"] in scenes.never:
            return [f"'{now['preview']}' is in the preview (somebody prepares the event): the scene is left on "
                    f"{_said(now)}, it was {_said(was)} before the test"]
        # take's cut put the old program into the preview; anything else there now is somebody's choice
        preview = was.get("preview") if now["preview"] == was["program"] else now["preview"]
        try:
            after = scenes.cut(now, was["program"], scenes.back(preview))
            return [f"the scene is back on {_said(after)}"] + (
                [] if scenes.back(preview) == preview else [f"'{preview}' was in the preview: no tool may put it there"])
        except Moved:
            continue


def main(argv=None) -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("do", choices=("take", "restore"))
    p.add_argument("--venue", required=True)
    p.add_argument("--state", required=True, type=Path, help="what take found (restore reads it)")
    p.add_argument("--of", choices=("obs", streamer.APP), help="the stream PC's program (default: the one found there)")
    p.add_argument("--deadline", type=obs_outputs.seconds, default=DEADLINE_S, help="seconds for the whole command")
    a = p.parse_args(argv)
    scenes = None
    try:
        with obs_outputs.limited(a.deadline):
            scenes = scenes_of(rig_links_check.venue(a.venue)["stream"], a.of)
            lines = (take if a.do == "take" else restore)(scenes, a.state)
    except Refused as exc:
        _log(str(exc))
        return 2
    except Unfinished as exc:
        print(exc)
        return 1
    except (Exception, SystemExit) as exc:  # noqa: BLE001 - venue() and obs_phase2 (no websocket-client) exit
        why = f"{type(exc).__name__}: {exc}"
        if isinstance(exc, obs_outputs.OutOfTime) and scenes is not None:
            why += " (or a transition that does not end)"
        if scenes is None or (a.do == "take" and not a.state.exists()):
            _log(f"OBS of venue {a.venue} could not be read: {why}")
            return 2
        print(f"the scene could not be {'changed' if a.do == 'take' else 'put back'}: {why}")
        return 1
    print("\n".join(lines))
    return 0


if __name__ == "__main__":
    sys.exit(main())
