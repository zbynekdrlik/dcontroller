"""dcontroller#259 step 3 (found 19.12.2026) -- the scene on the stream PC's OBS around the rig test's grade.

The runner started the stream and the recording on whatever scene was on program (stream-pp: `POST`, the real one with
the venue mixer's sound); camera-box's own PP run put mediabox's test scene on first and the old one back after. Now
rig/bin/obs_scene.py does it: `take` right before the grade, `restore` in the clean-up. The runner's outside world is
test_rig_test_259's FakePorts; obs_scene.py runs for real against a stand-in of mediabox's obs_phase2.py that models
Studio Mode: the old program goes into the preview when the transition ends.
"""
from __future__ import annotations

import json
import os
import subprocess
import sys
import time
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_rig_test_259 import (  # noqa: E402  (the runner's stand-ins)
    OBS, OBS_SCENE, OFF, STREAM_ON, FakePorts, _bash_lease, _bundle, _lease_dir, _run, _slow_grade, _steps, _when,
    obs_answer, rt)

FAKE_OBS = '''"""A stand-in for mediabox's obs_phase2.py: OBS's scenes and outputs in a JSON file ($FAKE_OBS_STATE)."""
import json
import os
import time

STATE = os.environ["FAKE_OBS_STATE"]
NEVER_PROGRAM_SCENES = frozenset({"PRO"})


def _load():
    with open(STATE) as f:
        return json.load(f)


def _save(s):
    with open(STATE, "w") as f:
        json.dump(s, f)


def _conn(host, password="", port=None):
    s = _load()
    s["hosts"].append(host)
    _save(s)
    if s.get("unreachable"):
        raise ConnectionRefusedError(111, "Connection refused")
    return host


def _rpc(ws, rtype, rdata=None, ignore_err=False, timeout_s=None):
    """`program` is what OBS names, `air` what it puts out. A cut in Studio Mode names its scene at once and runs a
    transition of `transition_ms` (the cursor shows it) or `own_ms` {scene: ms} (a scene's own, the cursor does not); at its
    end the scene is on air and the old program goes into the preview. A cut while one runs changes only the name
    (OBS 30-32, TransitionToScene). Somebody else's hands: `operator_cut` / `operator_preview` on the first scene
    read after our cut's transition, `at_read` [n, {changes}] on the n-th scene read. `stream_at`: somebody starts
    the stream then. `tbar`: the T-bar was moved and returned, the cursor stands at 0.0. `ignores_cuts`: OBS takes a
    cut and does nothing."""
    s = _load()
    out = {}
    if s.get("pending") and time.time() >= s["pending"]["until"]:
        done = s.pop("pending")
        s["air"], s["preview"] = done["to"], done["old"]
    if s.get("stream_at") and time.time() >= s["stream_at"]:
        s["streaming"] = True
    own = s.get("own_ms", {})
    if rtype in ("SetCurrentProgramScene", "SetCurrentPreviewScene"):
        name = rdata["sceneName"]
        s["sets"].append([rtype, name])
        if name in NEVER_PROGRAM_SCENES:
            raise RuntimeError("refused: " + name)
        if rtype == "SetCurrentPreviewScene":
            s["preview"] = name
        elif not s.get("ignores_cuts"):
            if s["preview"] is None:
                s["air"] = name
            elif not s.get("pending"):
                ms = own.get(name, s.get("transition_ms", 0))
                s["pending"] = {"until": time.time() + ms / 1000, "old": s["program"], "to": name}
            s["program"] = name
    elif rtype == "GetSceneList":
        s["reads"] = s.get("reads", 0) + 1
        if s.get("at_read") and s["reads"] == s["at_read"][0]:
            s.update(s.pop("at_read")[1])
        if s.get("operator_cut") and s["sets"]:
            s["program"] = s["air"] = s.pop("operator_cut")
            s.pop("pending", None)
        if s.get("operator_preview") and s["sets"] and not s.get("pending"):
            s["preview"] = s.pop("operator_preview")
        out = {"currentProgramSceneName": s["program"], "currentPreviewSceneName": s["preview"],
               "scenes": [{"sceneName": n} for n in s["scenes"]]}
    elif rtype == "GetCurrentSceneTransitionCursor":
        shown = s.get("pending") and s["pending"]["to"] not in own
        out = {"transitionCursor": 0.5 if shown else 0.0 if s.get("tbar") else 1.0}
    elif rtype == "GetSceneSceneTransitionOverride":
        ms = own.get(rdata["sceneName"])
        out = {"transitionName": "Fade" if ms else None, "transitionDuration": ms}
    elif rtype == "GetStreamStatus":
        out = {"outputActive": s["streaming"]}
    elif rtype == "GetRecordStatus":
        out = {"outputActive": s["recording"]}
    else:
        raise AssertionError("unexpected request " + rtype)
    _save(s)
    if rtype in s.get("hang", []):
        time.sleep(30)
    return out
'''


class Box:
    """The stream PC's OBS of a test and obs_scene.py run against it."""

    def __init__(self, tmp: Path, monkeypatch, **state):
        self.scripts = (tmp / "mediabox-helpers" / "scripts") if (tmp / "mediabox-helpers").exists() \
            else _bundle(tmp) / "mediabox-helpers" / "scripts"
        (self.scripts / "obs_phase2.py").write_text(FAKE_OBS)
        self.path, self.found = tmp / "obs-state.json", tmp / "obs-scene.json"
        state = dict({"streaming": False, "recording": False, "program": "POST", "preview": "Development",
                      "scenes": ["Development", "POST", "PRO", "PRE"], "hosts": [], "sets": []}, **state)
        self.write(dict({"air": state["program"]}, **state))
        monkeypatch.setenv("FAKE_OBS_STATE", str(self.path))

    def read(self) -> dict:
        return json.loads(self.path.read_text())

    def write(self, state: dict) -> None:
        self.path.write_text(json.dumps(state))

    def change(self, **state) -> None:
        self.write(dict(self.read(), **state))

    def on(self) -> tuple:
        s = self.read()
        return s["program"], s["preview"]

    def run(self, do: str, *extra: str):
        return subprocess.run([sys.executable, str(OBS_SCENE), do, "--venue", "pp", "--state", str(self.found), *extra],
                              capture_output=True, text=True, timeout=60,
                              env=dict(os.environ, RIG_MEDIABOX_SCRIPTS=str(self.scripts)))


@pytest.fixture
def box(tmp_path, monkeypatch):
    def make(**state):
        return Box(tmp_path, monkeypatch, **state)
    return make


# --- obs_scene.py ----------------------------------------------------------------------------------------

@pytest.mark.parametrize("program, preview", [("POST", "Development"), ("POST", "PRE"), ("PRE", "PRE"),
                                              ("POST", None)])
def test_the_test_scene_goes_on_and_what_was_there_comes_back(box, program, preview):
    b = box(program=program, preview=preview, transition_ms=800)
    r = b.run("take")
    assert r.returncode == 0, r.stdout + r.stderr
    assert b.on() == ("Development", program if preview else None), "Studio Mode's swap, waited out"
    assert r.stdout.startswith(f"the scene '{program}'") and "changed to 'Development'" in r.stdout
    assert set(b.read()["hosts"]) == {"stream-pp.remote.lan"}
    r = b.run("restore")
    assert r.returncode == 0, r.stdout + r.stderr
    assert b.on() == (program, preview) and b.read()["air"] == program
    assert r.stdout.strip() == f"the scene is back on '{program}'" + (f" (preview '{preview}')" if preview else "")


@pytest.mark.parametrize("preview", ["POST", "PRO"])
def test_the_test_scene_already_on_program_is_left_there_and_said(box, preview):
    """A run killed during its grade leaves it on: the next report must not read as if it had put it there."""
    b = box(program="Development", preview=preview)
    r = b.run("take")
    assert r.returncode == 0 and r.stdout.startswith(
        f"the test scene 'Development' (preview '{preview}') was already on program: nothing is changed"), r.stdout
    r = b.run("restore")
    assert r.returncode == 0 and r.stdout.strip() == "the scene was not changed"
    assert b.read()["sets"] == [] and b.on() == ("Development", preview)


@pytest.mark.parametrize("state, words", [
    ({"streaming": True}, "the stream is on: the scene is not touched"),
    ({"streaming": True, "recording": True}, "the stream and the recording are on: the scene is not touched"),
    ({"scenes": ["POST", "PRO"]}, "OBS has no scene 'Development'"),
    ({"program": "PRO"}, "'PRO' is on program: no tool may put it back"),
    ({"preview": "PRO"}, "'PRO' is in the preview: no tool may put it back"),
    ({"unreachable": True}, "OBS of venue pp could not be read: ConnectionRefusedError"),
])
def test_a_take_that_could_not_be_undone_changes_nothing(box, state, words):
    b = box(**state)
    r = b.run("take")
    assert r.returncode == 2 and r.stdout == "" and words in r.stderr, r.stderr
    assert b.read()["sets"] == [] and not b.found.exists()


def test_a_cut_obs_never_confirmed_may_still_land_so_the_restore_never_says_ok(box):
    """OBS stuck, the cut still queued: one read of the old scene proves nothing (review of 19.12.2026)."""
    b = box(ignores_cuts=True)
    r = b.run("take", "--deadline", "3")
    assert r.returncode == 1 and r.stdout.startswith("the scene could not be changed: "), r.stdout + r.stderr
    assert [s[1] for s in b.read()["sets"]] == ["Development"], "one cut, never a second one over an operator's"
    r = b.run("restore")
    assert r.returncode == 1 and b.read()["sets"] == [["SetCurrentProgramScene", "Development"]]
    assert r.stdout.startswith("OBS never confirmed the cut to 'Development': it may still land; now 'POST' ")
    b.change(program="Development", preview="POST", ignores_cuts=False)  # it landed: now it can be put back
    assert b.run("restore").returncode == 0 and b.on() == ("POST", "Development")


def test_an_operators_cut_after_ours_is_left(box):
    b = box(operator_cut="PRE")
    r = b.run("take")
    assert r.returncode == 1 and "somebody cut to 'PRE' right after it: left as it is" in r.stdout
    r = b.run("restore")
    assert r.returncode == 0 and "somebody cut to 'PRE' meanwhile" in r.stdout and b.on()[0] == "PRE"


@pytest.mark.parametrize("state, rc, words", [
    ({"streaming": True}, 1, "the stream is on: the scene is left on 'Development', it was 'POST' (preview "
                             "'Development') before the test"),
    ({"preview": "PRO"}, 0, "'PRO' is in the preview (somebody prepares the event): the scene is left on "),
    ({"program": "PRO", "preview": "PRE"}, 0, "somebody cut to 'PRO' meanwhile: the scene is left as it is"),
])
def test_a_restore_never_cuts_over_somebodys_work(box, state, rc, words):
    b = box()
    assert b.run("take").returncode == 0
    b.change(sets=[], **state)
    r = b.run("restore")
    assert r.returncode == rc and words in r.stdout, r.stdout + r.stderr
    assert b.read()["sets"] == []


def test_a_preview_chosen_during_the_test_stays(box):
    b = box()
    assert b.run("take").returncode == 0
    b.change(preview="PRE")
    assert b.run("restore").returncode == 0 and b.on() == ("POST", "PRE")


@pytest.mark.parametrize("do", ["take", "restore"])
def test_a_cut_between_the_read_and_ours_is_judged_again(box, do):
    """Somebody puts PRO on air between the read that was judged and our cut: PRO is never cut away."""
    b = box()
    if do == "restore":
        assert b.run("take").returncode == 0
    b.change(sets=[], reads=0, at_read=[2, {"program": "PRO", "air": "PRO"}])
    r = b.run(do)
    assert b.on()[0] == "PRO" and b.read()["sets"] == [], r.stdout + r.stderr
    assert r.returncode == (2 if do == "take" else 0)
    assert ("'PRO' is on program" in r.stderr) if do == "take" else ("somebody cut to 'PRO' meanwhile" in r.stdout)
    assert b.found.exists() == (do == "restore"), "a take that sent nothing leaves nothing to put back"


@pytest.mark.parametrize("chosen", ["PRO", "PRE"])
def test_a_preview_chosen_while_the_scene_goes_back_stays(box, chosen):
    b = box()
    assert b.run("take").returncode == 0
    b.change(sets=[], operator_preview=chosen)
    r = b.run("restore")
    assert r.returncode == 0 and b.on() == ("POST", chosen), r.stdout + r.stderr
    assert r.stdout.strip() == f"the scene is back on 'POST' (preview '{chosen}')"


def test_a_scenes_own_transition_is_waited_out(box):
    """Studio Mode swaps when the transition ends; the cursor does not show a scene's own (override) transition."""
    b = box(preview="PRE", own_ms={"POST": 3000, "Development": 3000})
    assert b.run("take").returncode == 0 and b.on() == ("Development", "POST")
    r = b.run("restore")
    assert r.returncode == 0 and "pending" not in b.read(), "the report came before OBS's swap"
    assert b.on() == ("POST", "PRE") and b.read()["air"] == "POST"


def test_a_scenes_own_transition_without_a_duration_is_waited_out_too(monkeypatch):
    s = rt.obs_scene.Scenes.__new__(rt.obs_scene.Scenes)
    for answer, secs in (({"transitionName": "Stinger", "transitionDuration": None}, rt.obs_scene.OWN_TRANSITION_S),
                         ({"transitionName": "Fade", "transitionDuration": 700}, 0.7), ({"transitionName": None}, 0.0)):
        monkeypatch.setattr(s, "_ask", lambda *a, answer=answer, **k: answer, raising=False)
        assert s._own_transition_s("POST") == secs
    assert rt.obs_scene.OWN_TRANSITION_S >= 5


def _running(old, to, ms=1500):
    return {"until": time.time() + ms / 1000, "old": old, "to": to}


def test_a_restore_while_the_takes_own_transition_still_runs_waits_for_it(box):
    """A stop during the take: OBS, cut again while a transition runs, changes only the name of the program and drops
    the cut, so the read-back said "back on 'POST'" with the test scene on air (second review, 19.12.2026)."""
    b = box()
    b.found.write_text(json.dumps({"program": "POST", "preview": "Development", "landed": False}))
    b.change(program="Development", pending=_running("POST", "Development"))
    r = b.run("restore")
    assert r.returncode == 0, r.stdout + r.stderr
    assert b.read()["air"] == "POST" and b.on() == ("POST", "Development")


def test_a_take_while_an_operators_cut_still_fades_waits_for_it(box):
    b = box(program="PRE", preview="POST", air="POST", pending=_running("POST", "PRE"))
    r = b.run("take")
    assert r.returncode == 0, r.stdout + r.stderr
    assert b.read()["air"] == "Development" and r.stdout.startswith("the scene 'PRE' (preview 'POST') changed")
    assert b.run("restore").returncode == 0 and b.read()["air"] == "PRE" and b.on() == ("PRE", "POST")


def test_a_take_waits_out_the_own_transition_of_the_scene_somebody_cut_to(box):
    b = box(program="PRE", preview="POST", air="POST", own_ms={"PRE": 2500}, pending=_running("POST", "PRE", 2500))
    r = b.run("take")
    assert r.returncode == 0 and b.read()["air"] == "Development", r.stdout + r.stderr


@pytest.mark.parametrize("do", ["take", "restore"])
def test_a_stream_somebody_starts_while_we_wait_is_never_cut(box, do):
    """The outputs were judged before the wait for a running transition (third review, 19.12.2026)."""
    b = box()
    if do == "restore":
        assert b.run("take").returncode == 0
    old, to = ("Development", "POST") if do == "take" else ("POST", "Development")  # its end changes no name
    b.change(sets=[], stream_at=time.time() + 1.2, pending=_running(old, to, 2000))
    r = b.run(do)
    assert b.read()["sets"] == [] and r.returncode == (2 if do == "take" else 1), r.stdout + r.stderr
    assert "the stream is on" in r.stdout + r.stderr


def test_a_t_bar_left_at_its_start_is_no_running_transition(box):
    """OBS's own check is 0 < t < 1: at 0.0 it cuts."""
    b = box(tbar=True)
    assert b.run("take", "--deadline", "15").returncode == 0 and b.on()[0] == "Development"


def test_a_quick_transition_just_started_is_waited_out(box):
    """A quick transition is not the selected one, so the cursor does not show it: the scenes must have stood for a
    moment before our cut."""
    b = box(program="PRE", preview="POST", air="POST", pending=_running("POST", "PRE", 700))
    hidden = b.scripts / "obs_phase2.py"
    hidden.write_text(hidden.read_text().replace('shown = s.get("pending") and', 'shown = False and'))
    r = b.run("take")
    assert r.returncode == 0 and b.read()["air"] == "Development", r.stdout + r.stderr


def test_a_cut_back_by_somebody_after_a_landed_take_is_as_before(box):
    b = box()
    assert b.run("take").returncode == 0
    b.change(program="POST", air="POST", preview="Development", sets=[])
    r = b.run("restore")
    assert r.returncode == 0 and r.stdout.strip() == "the scene is on 'POST' (preview 'Development') as before the test"
    assert b.read()["sets"] == []


def test_pro_put_in_the_preview_between_the_read_and_the_cut_is_judged_again(box):
    b = box(at_read=[2, {"preview": "PRO"}])
    r = b.run("take")
    assert r.returncode == 2 and "'PRO' is in the preview" in r.stderr and b.read()["sets"] == []


def test_the_file_of_the_scene_found_is_replaced_whole(box, monkeypatch):
    """It is written again once the cut landed: a stop between must never leave it empty (the old scene's name)."""
    b = box()
    assert b.run("take").returncode == 0
    assert json.loads(b.found.read_text()) == {"program": "POST", "preview": "Development", "landed": True}
    real = os.replace
    seen = []
    monkeypatch.setattr(os, "replace", lambda a, c: (seen.append((Path(a).read_text(), b.found.read_text())), real(a, c)))
    rt.obs_scene.save_state(b.found, {"program": "PRE", "preview": None, "landed": False})
    assert len(seen) == 1 and json.loads(seen[0][1])["program"] == "POST", "the old file stood until the new was whole"
    assert json.loads(b.found.read_text())["program"] == "PRE" and [x.name for x in b.found.parent.glob("obs-scene*")] == [
        "obs-scene.json"]


def test_a_restore_without_a_take_touches_nothing(box):
    b = box()
    r = b.run("restore")
    assert r.returncode == 0 and r.stdout.strip() == "the scene was not changed" and b.read()["hosts"] in (
        [], ["stream-pp.remote.lan"]) and b.read()["sets"] == []


def test_an_obs_that_stops_answering_ends_at_the_deadline(box):
    b = box(hang=["SetCurrentProgramScene"])
    r = b.run("take", "--deadline", "2")
    assert r.returncode == 1 and "OutOfTime" in r.stdout and b.found.exists()


# --- the runner --------------------------------------------------------------------------------------------

def test_the_runner_streams_the_test_scene_and_puts_the_old_one_back(tmp_path, monkeypatch):
    b = Box(tmp_path, monkeypatch)
    on_air = []
    ports = FakePorts(tmp_path, scene="real")
    ports.during_grade = lambda *a: on_air.append(b.on())
    (b.scripts / "obs_phase2.py").write_text(FAKE_OBS)
    rc, report = _run(tmp_path, ports)
    assert rc == 0, report
    assert on_air == [("Development", "POST")] and b.on() == ("POST", "Development")
    grade, clean = report["steps"][4], report["steps"][5]
    assert any(x.startswith(f"{OBS}: the scene 'POST'") for x in grade["lines"]), grade
    assert f"{OBS}: the scene is back on 'POST' (preview 'Development')" in clean["lines"], clean


def test_a_scene_that_cannot_be_taken_is_an_error_and_nothing_streams(tmp_path):
    ports = FakePorts(tmp_path, scene=(2, "", "obs-scene: 'PRO' is on program: no tool may put it back\n"))
    rc, report = _run(tmp_path, ports)
    assert rc == 2 and report["verdict"] == "error"
    grade = report["steps"][4]
    assert grade["step"] == "grade" and any("'PRO' is on program" in x for x in grade["lines"]), grade
    assert "grade" not in ports.kinds() and "scene-restore" not in ports.kinds(), "nothing was changed"
    assert not _lease_dir().exists()


def test_a_test_scene_already_on_is_in_the_report_however_the_grade_ends(tmp_path, monkeypatch):
    b = Box(tmp_path, monkeypatch, program="Development", preview="POST")
    ports = FakePorts(tmp_path, scene="real", grade=subprocess.TimeoutExpired("rig_links_check", 1200))
    _, report = _run(tmp_path, ports)
    clean = report["steps"][5]
    assert clean["step"] == "clean-up" and any("was already on program" in ln for ln in clean["lines"]), clean
    assert "scene-restore" not in ports.kinds() and b.read()["sets"] == []


def test_a_scene_taken_halfway_is_restored(tmp_path):
    ports = FakePorts(tmp_path, scene=(1, "the scene could not be changed: OutOfTime: no answer within 45 s\n", ""))
    rc, report = _run(tmp_path, ports)
    assert rc == 2 and "grade" not in ports.kinds()
    assert ports.kinds()[-2:] == ["scene-restore", "load-stop"]


def test_a_lease_lost_while_the_scene_goes_back_stops_it(tmp_path):
    ports = FakePorts(tmp_path, scene_back=rt.LeaseLost())
    rc, report = _run(tmp_path, ports)
    [call] = [c for c in ports.calls if c[0] == "scene-restore"]
    assert call[4] is not None, "the restore watches the lease's beat"
    clean = report["steps"][5]
    assert not clean["ok"] and (f"FAIL: {OBS}: the lease was lost while the scene was put back: check it; 'POST' was on "
                                "program before the test") in clean["lines"], clean


def test_a_take_that_does_not_end_is_an_error_and_restored(tmp_path):
    ports = FakePorts(tmp_path, scene=subprocess.TimeoutExpired("obs_scene.py", rt.SCENE_TIMEOUT_S))
    rc, report = _run(tmp_path, ports)
    assert rc == 2 and "grade" not in ports.kinds() and "scene-restore" in ports.kinds()


@pytest.mark.parametrize("restored, line", [
    ((1, "the stream is on: the scene is left on 'Development'\n", ""),
     f"FAIL: {OBS}: the stream is on: the scene is left on 'Development'"),
    ((2, "", "obs-scene: OBS of venue pp could not be read: OSError: down\n"),
     f"FAIL: {OBS}: the scene could not be put back (rc 2): 'POST' was on program before the test"),
    (subprocess.TimeoutExpired("x", 1),
     f"FAIL: {OBS}: the scene was not put back in 65 s: "
     "'POST' was on program before the test"),
])
def test_a_scene_not_put_back_fails_the_clean_up_by_name(tmp_path, restored, line):
    ports = FakePorts(tmp_path, scene_back=restored)
    rc, report = _run(tmp_path, ports)
    clean = report["steps"][5]
    assert rc == 1 and not clean["ok"] and line in clean["lines"], clean
    assert "the lease of pp released" in clean["lines"], "one part's failure never skips the next"


def test_an_output_left_on_by_somebody_is_checked_before_the_scene(tmp_path):
    ports = FakePorts(tmp_path, obs=(1, obs_answer(STREAM_ON, STREAM_ON), ""))
    _run(tmp_path, ports)
    assert ports.kinds()[-3:] == ["obs", "scene-restore", "load-stop"]


def test_a_lost_lease_leaves_the_scene_and_names_it(tmp_path):
    """The rig is another holder's now (camera-box's E2E uses the same test scene): nothing of OBS is changed."""
    ports = FakePorts(tmp_path, obs=(0, obs_answer(OFF, OFF), ""))
    mark, ports.during_grade = _slow_grade(tmp_path)
    releaser = _when(mark, lambda: _bash_lease('rig_lease_release "$@"', "pp-test-1"))
    venues = rt.store.load_venues()
    report = rt.RigTest(ports, "pp-test-1", "pp", 10, venues["pp"], str(tmp_path / "r.json"), beat_every=0.1).run()
    releaser.join(timeout=30)
    assert report["verdict"] == "error" and "scene-restore" not in ports.kinds()
    clean = report["steps"][5]
    assert (f"FAIL: {OBS}: the scene is not put back: the lease is no longer this run's; 'POST' was on program before "
            "the test") in clean["lines"], clean


def test_the_bundle_must_carry_the_test_scenes_name(tmp_path):
    ports = FakePorts(tmp_path)
    (ports.tmp / "mediabox-helpers" / "scripts" / "stream_dev_scene.py").unlink()
    rc, report = _run(tmp_path, ports)
    assert rc == 2 and _steps(report)[0] == ("prepare", False)
    assert any("stream_dev_scene.py in the helper bundle" in x for x in report["steps"][0]["lines"])


def test_the_budgets_cover_the_scene():
    assert rt.SCENE_TIMEOUT_S > rt.obs_scene.DEADLINE_S
    assert rt.CLEANUP_S >= rt.STOP_TIMEOUT_S + rt.OBS_TIMEOUT_S + rt.SCENE_TIMEOUT_S + 2 * rt.LEASE_TIMEOUT_S
    assert rt.HOLD_EXTRA_S >= rt.READ_BUDGET_S + rt.LOAD_TIMEOUT_S + rt.OBS_TIMEOUT_S + rt.SCENE_TIMEOUT_S \
        + rt.GRADE_EXTRA_S + rt.CLEANUP_S
