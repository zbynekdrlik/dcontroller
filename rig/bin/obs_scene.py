#!/usr/bin/env python3
"""dcontroller#259 step 3 -- the scene on the stream PC's OBS around the rig test's grade: the test scene on program
before the test's stream starts, the scene found there back after it (rig_test.py runs both).

    obs_scene.py take    --venue pp --state FILE
    obs_scene.py restore --venue pp --state FILE

The test scene (mediabox's `Development`, camera-box issue 1380) is a generated clip and the muted program picture:
a stream of the real scene would send the venue mixer's sound out. Its name, the scenes no tool may ever select (`PRO`,
owner's rule of 27.9.2026) and the OBS client with that guard come from mediabox's helper bundle
(`stream_dev_scene.py`, `obs_phase2.py`, RIG_MEDIABOX_SCRIPTS), the venue's stream PC from rig_links_check's `venue()`.

take: refuses (exit 2, nothing changed) when the stream or the recording is on, the test scene does not exist, or a
scene no tool may select is on program or in the preview: it could not be put back, and Studio Mode moves the old
program into the preview on a cut, so the operator's next cut would send another scene than the one prepared. Else it
writes the program and preview found to FILE, then cuts.

restore: without FILE, with the scene found already on program, with another one there than the test's (somebody cut
meanwhile), or with a never-selected scene in the preview (somebody prepares the event), nothing is touched and a line says so; with an output on nothing
is touched either (exit 1). Else the program and, in Studio Mode, the preview found go back (a preview somebody chose
since stays).

Each cut is read back: the scenes wanted, no transition running, STABLE_READS reads in a row (Studio Mode moves the
old program into the preview only when the transition ends). A program that changes after our cut is somebody's: the
check ends and names it.

stdout: the lines for the report. Exit: 0 done, or rightly left alone; 1 not done (named on stdout; after a failed
take FILE exists, so restore still works); 2 refused, OBS not read, or usage (named on stderr).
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
import rig_links_check  # noqa: E402

READ_EVERY_S = 0.5
STABLE_READS = 4        # 1.5 s of unchanged reads: mediabox's own margin for Studio Mode's swap (PREVIEW_SWAP_MARGIN_S)
DEADLINE_S = 45.0       # the whole command (obs_phase2's own bound is 60 s a request)


class Refused(Exception):
    """Nothing was changed: the reason in plain words."""


class Unfinished(Exception):
    """OBS is not on the scenes wanted: the reason in plain words."""


def _log(msg: str) -> None:
    print(f"obs-scene: {msg}", file=sys.stderr)


class Scenes:
    """The scenes of one OBS, through rig_links_check's `Obs` (the bundle's client and its guard)."""

    def __init__(self, host: str):
        self.obs = rig_links_check.Obs(host)  # puts the bundle's scripts on sys.path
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
        load = self.obs.load()
        return [what for what, key in (("the stream", "streaming"), ("the recording", "recording")) if load[key]]

    def _moving(self) -> bool:
        cursor = self._ask("GetCurrentSceneTransitionCursor", ignore_err=True).get("transitionCursor")
        return isinstance(cursor, (int, float)) and cursor < 1.0

    def bring(self, program: str, preview: str | None) -> dict:
        """PROGRAM on program and, unless None, PREVIEW in the preview: cut, then read until it stays so."""
        cut_from, arrived, stable = None, False, 0
        while True:
            now = self.read()
            if now["program"] != program:
                if cut_from is None and not arrived:
                    cut_from = now["program"]
                    _log(f"program '{cut_from}' -> '{program}'")
                    self._ask("SetCurrentProgramScene", {"sceneName": program})
                elif arrived or now["program"] != cut_from:
                    raise Unfinished(f"somebody cut to '{now['program']}' right after it: left as it is")
                stable = 0
            else:
                arrived = True
                if self._moving():
                    stable = 0
                elif preview and now["preview"] not in (None, preview):
                    _log(f"preview '{now['preview']}' -> '{preview}'")
                    self._ask("SetCurrentPreviewScene", {"sceneName": preview})
                    stable = 0
                else:
                    stable += 1
                    if stable >= STABLE_READS:
                        return now
            time.sleep(READ_EVERY_S)


def _said(s: dict) -> str:
    return f"'{s['program']}'" + (f" (preview '{s['preview']}')" if s.get("preview") else "")


def take(scenes: Scenes, state: Path) -> list:
    on = scenes.outputs_on()
    if on:
        raise Refused(f"{' and '.join(on)} {'is' if len(on) == 1 else 'are'} on: the scene is not touched")
    now = scenes.read()
    if scenes.test not in now["scenes"]:
        raise Refused(f"OBS has no scene '{scenes.test}' (the test's own): nothing is changed")
    for where, name in (("on program", now["program"]), ("in the preview", now["preview"])):
        if name in scenes.never:
            raise Refused(f"'{name}' is {where}: no tool may put it back, so the rig test does not cut away from it; "
                          "put another scene there first")
    state.write_text(json.dumps({"program": now["program"], "preview": now["preview"]}), encoding="utf-8")
    after = scenes.bring(scenes.test, None)
    return [f"the scene {_said(now)} changed to {_said(after)} for the test"]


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
    on = scenes.outputs_on()
    if on:
        raise Unfinished(f"{' and '.join(on)} {'is' if len(on) == 1 else 'are'} on: the scene is left on "
                         f"'{scenes.read()['program']}', it was {_said(was)} before the test")
    now = scenes.read()
    if now["program"] == was["program"]:
        return [f"the scene is on {_said(now)} as before the test"]
    if now["program"] != scenes.test:
        return [f"somebody cut to '{now['program']}' meanwhile: the scene is left as it is"]
    if now["preview"] in scenes.never:
        return [f"'{now['preview']}' is in the preview (somebody prepares the event): the scene is left on "
                f"{_said(now)}, it was {_said(was)} before the test"]
    # take's cut put the old program into the preview; anything else there now is somebody's choice
    preview = was.get("preview") if now["preview"] == was["program"] else now["preview"]
    return [f"the scene is back on {_said(scenes.bring(was['program'], preview))}"]


def main(argv=None) -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("do", choices=("take", "restore"))
    p.add_argument("--venue", required=True)
    p.add_argument("--state", required=True, type=Path, help="what take found (restore reads it)")
    p.add_argument("--deadline", type=obs_outputs.seconds, default=DEADLINE_S, help="seconds for the whole command")
    a = p.parse_args(argv)
    scenes = None
    try:
        with obs_outputs.limited(a.deadline):
            scenes = Scenes(rig_links_check.venue(a.venue)["stream"])
            lines = (take if a.do == "take" else restore)(scenes, a.state)
    except Refused as exc:
        _log(str(exc))
        return 2
    except Unfinished as exc:
        print(exc)
        return 1
    except (Exception, SystemExit) as exc:  # noqa: BLE001 - venue() and obs_phase2 (no websocket-client) exit
        why = f"{type(exc).__name__}: {exc}"
        if scenes is None or (a.do == "take" and not a.state.exists()):
            _log(f"OBS of venue {a.venue} could not be read: {why}")
            return 2
        print(f"the scene could not be {'changed' if a.do == 'take' else 'put back'}: {why}")
        return 1
    print("\n".join(lines))
    return 0


if __name__ == "__main__":
    sys.exit(main())
