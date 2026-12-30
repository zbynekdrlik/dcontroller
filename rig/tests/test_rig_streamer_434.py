"""dcontroller#434 -- streamer in the place of the stream PC's OBS, in every rig tool that reads or drives that OBS.

The scripts run for real against a stand-in of streamer and of the OBS installed beside it (streamer_stand.py)."""
from __future__ import annotations

import importlib.util
import json
import os
import subprocess
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parent))
from streamer_stand import BESIDE, INPUTS, ON, OURS, Stand  # noqa: E402
from test_rig_check_259 import STREAM, pp  # noqa: E402, F401  (the venue's fixture)
from test_rig_test_259 import OBS_OUTPUTS, OBS_SCENE, FakePorts, _bundle, _run, rt  # noqa: E402

rlc = rt.rig_links_check
NAME = "the stream PC's streamer"
QUIET = {"streaming": False, "recording": False}
BOTH = {"streaming": True, "recording": True}


class Obs:
    """The OBS beside streamer: not running until a test says otherwise."""

    def __init__(self, file: Path):
        self.file = file
        self.say()

    def say(self, runs: str = "no", streaming: bool = False, recording: bool = False) -> None:
        self.file.write_text(json.dumps({"runs": runs, "streaming": streaming, "recording": recording, "asked": []}))

    def asked(self) -> list:
        return json.loads(self.file.read_text())["asked"]


@pytest.fixture
def obs(tmp_path, monkeypatch):
    monkeypatch.setenv("FAKE_OBS_BESIDE", str(tmp_path / "beside.json"))
    return Obs(tmp_path / "beside.json")


@pytest.fixture
def streamer(obs, monkeypatch):
    """A streamer on the stream PC: every script and every read of a test finds this one."""
    made = []

    def make(**state):
        stand = Stand(**state)
        made.append(stand)
        monkeypatch.setenv("RIG_STREAMER_AT", stand.at)
        return stand
    yield make
    for stand in made:
        stand.close()


def _with_obs(tmp: Path) -> Path:
    """The bundle's scripts, its OBS client the stand-in."""
    scripts = tmp / "mediabox-helpers" / "scripts"
    (scripts / "obs_phase2.py").write_text(BESIDE)
    return scripts


@pytest.fixture
def scripts(tmp_path):
    return _with_obs(_bundle(tmp_path))


@pytest.fixture
def here(scripts, monkeypatch):
    """rig_links_check in this process with the bundle's scripts."""
    spec = importlib.util.spec_from_file_location("obs_phase2", scripts / "obs_phase2.py")
    client = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(client)
    monkeypatch.setitem(sys.modules, "obs_phase2", client)
    monkeypatch.setattr(rlc, "HERE", scripts)
    monkeypatch.setattr(sys, "path", list(sys.path))


def _script(scripts, script, *args):
    return subprocess.run([sys.executable, str(script), *args, "--venue", "pp"], capture_output=True, text=True, timeout=60,
                          env=dict(os.environ, RIG_MEDIABOX_SCRIPTS=str(scripts)))


def _on(stand):
    return stand.state["program"], stand.state["preview"]


# --- whose the stream PC is --------------------------------------------------------------------------------

PC = "stream-pp.remote.lan"


@pytest.mark.parametrize("state, runs, whose", [
    ("on", "no", "streamer"), ("off", "no", "obs"), ("off", "yes", "obs"),
    ("on", "yes", "obs"),  # tried beside OBS: the services go through that one
])
def test_the_stream_pc_is_streamers_while_it_is_on_and_no_obs_runs(streamer, obs, here, state, runs, whose):
    streamer(state=state)
    obs.say(runs)
    assert rlc.on_stream(PC) == whose
    assert rlc._side(PC, "stream").get("app") == (whose if whose == "streamer" else None)


def test_a_stream_pc_without_streamer_is_obss(here, obs):
    assert rlc.on_stream(PC) == "obs"


@pytest.mark.parametrize("answer", [(404, "{}"), (200, "<title>a page</title>"), (200, '{"app": "other", "state": "on"}'), (200, "[]")])
def test_somebody_elses_answer_on_its_port_is_no_streamer(streamer, obs, here, answer):
    streamer().status = answer
    obs.say("yes", streaming=True)
    assert rt.streamer.on(PC) is None and rlc.found_on(PC) == ("obs", dict(QUIET, streaming=True))


@pytest.mark.parametrize("error", [ConnectionRefusedError(111, "refused"), TimeoutError("timed out"), OSError(101, "unreachable")])
def test_where_no_connection_comes_about_there_is_no_streamer(monkeypatch, error):
    """A firewall that drops the port, or a way that is down, does not stop a test of an OBS."""
    def connect(*a, **kw):
        raise error
    monkeypatch.setattr("socket.create_connection", connect)
    assert rt.streamer.on(PC) is None


def test_a_streamer_in_trouble_is_not_no_streamer(streamer):
    streamer().status = (503, "{}")
    with pytest.raises(OSError, match="streamer's status did not read: HTTP Error 503"):
        rt.streamer.on(PC)


def test_whether_obs_runs_beside_streamer_has_to_be_known(streamer, obs, scripts, tmp_path):
    """An OBS that neither answers nor refuses may be on the air: nothing is read as off, cut or written then."""
    stand, file = streamer(), tmp_path / "scene.json"
    obs.say("hangs", streaming=True)
    assert _script(scripts, OBS_OUTPUTS).returncode == 2
    assert _scene(scripts, "take", file).returncode == 2 and not file.exists()
    assert "TimeoutError" in json.loads(_script(scripts, rt.OBS_INPUTS).stdout)["stream"]["error"]
    assert stand.asked == [] and _on(stand) == ("post", "pro")


def test_an_obs_that_streams_beside_a_tried_streamer_is_what_is_read(streamer, obs, scripts):
    streamer()
    obs.say("yes", streaming=True)
    r = _script(scripts, OBS_OUTPUTS)
    found = rt.obs_outputs.parse(r.stdout)
    assert r.returncode == 1 and "app" not in found and found["before"] == dict(QUIET, streaming=True)


# --- its outputs -------------------------------------------------------------------------------------------

@pytest.mark.parametrize("state, before", [
    ({}, QUIET), (ON, BOTH),
    # an outage and a disk that takes nothing are no end; the API lets a wanted end take its time
    ({"broadcast": {"on": True, "state": "retrying"}}, dict(QUIET, streaming=True)),
    ({"recording": {"on": True, "state": "failed"}}, dict(QUIET, recording=True)),
    ({"recording": {"on": False, "state": "writing"}}, dict(QUIET, recording=True)),
])
def test_an_output_is_on_while_it_is_wanted_and_until_it_has_ended(streamer, scripts, state, before):
    stand = streamer(**state)
    r = _script(scripts, OBS_OUTPUTS)
    found = rt.obs_outputs.parse(r.stdout)
    assert (found["app"], found["before"]) == ("streamer", before), r.stderr
    assert r.returncode == (1 if any(before.values()) else 0) and stand.asked == []


def test_what_a_dead_grade_left_on_is_stopped_under_dcontrollers_name(streamer, scripts):
    stand = streamer(program="test", preview="post", **OURS)
    r = _script(scripts, OBS_OUTPUTS, "--stop")
    found = rt.obs_outputs.parse(r.stdout)
    assert r.returncode == 0 and found["stopped"] == ["Stream", "Record"] and found["after"] == QUIET
    assert stand.asked == [("broadcast", {"on": False}), ("recording", {"on": False})] and stand.clients == {"dcontroller"}


def test_a_stop_that_streamer_refuses_is_named(streamer, scripts):
    streamer(program="post", preview="pre", **ON)
    r = _script(scripts, OBS_OUTPUTS, "--stop", "--wait", "0")
    found = rt.obs_outputs.parse(r.stdout)
    assert r.returncode == 1 and found["after"] == BOTH
    assert found["stop_failed"]["Stream"] == "Refusal: HTTP 403: this client is a tool"


def test_a_service_on_streamer_is_seen_beside_an_idle_obs(streamer, obs, scripts, here):
    """Somebody opens OBS during a service: nothing is started and no input is written."""
    streamer(program="pro", preview="post", **ON)
    obs.say("yes")
    r = _script(scripts, OBS_OUTPUTS)
    found = rt.obs_outputs.parse(r.stdout)
    assert r.returncode == 1 and (found["app"], found["before"]) == ("streamer", BOTH)
    assert rlc.main(["--venue", "pp", "--minutes", "0.1", "--drive"]) == 2 and obs.asked() == []
    # the check reads that one too
    assert json.loads(_script(scripts, rt.OBS_INPUTS).stdout)["stream"]["app"] == "streamer"
    assert rlc._side(PC, "stream")["app"] == "streamer"


def test_a_streamer_that_does_not_answer_in_time_is_not_no_streamer(streamer, obs, scripts, here, monkeypatch):
    """It may be broadcasting beside an idle OBS."""
    stand = streamer(program="pro", preview="post", **ON)
    obs.say("yes")
    stand.slow_s = 7
    r = _script(scripts, OBS_OUTPUTS)
    assert r.returncode == 2 and "streamer's status did not read: TimeoutError" in r.stderr and r.stdout == ""
    monkeypatch.setattr(rt.streamer, "ANSWER_S", 0.2)
    with pytest.raises(OSError):
        rlc.found_on(PC)
    assert "app" not in rlc._side(PC, "stream"), "judged by its OBS, which the check's OBS step says was not read"


def test_the_clean_up_stops_only_the_program_the_test_drove(streamer, obs, scripts):
    """Somebody went back to OBS during the test and began the event there."""
    stand = streamer(program="test", preview="post", **OURS)
    obs.say("yes", streaming=True, recording=True)
    r = _script(scripts, OBS_OUTPUTS, "--stop", "--of", "streamer")
    assert r.returncode == 0 and rt.obs_outputs.parse(r.stdout)["before"] == BOTH and not stand.busy()
    assert obs.asked() == []
    # and the other way round
    stand.state.update(ON)
    assert _script(scripts, OBS_OUTPUTS, "--stop", "--of", "obs").returncode == 0
    assert obs.asked() == ["StopStream", "StopRecord"] and stand.busy()


# --- its picture -------------------------------------------------------------------------------------------

def _scene(scripts, do, file):
    return _script(scripts, OBS_SCENE, do, "--state", str(file))


@pytest.mark.parametrize("was, back, said", [
    (("post", "pro"), ("post", "pre"), "'pro' was in the preview: no tool may put it there"),  # after a service
    (("pre", "post"), ("pre", "post"), None),
    (("post", "test"), ("post", "test"), None),
])
def test_test_goes_on_the_air_and_the_former_picture_back(streamer, scripts, tmp_path, was, back, said):
    stand, file = streamer(program=was[0], preview=was[1]), tmp_path / "scene.json"
    r = _scene(scripts, "take", file)
    assert r.returncode == 0 and _on(stand) == ("test", was[0]), r.stderr
    assert r.stdout == f"the scene '{was[0]}' (preview '{was[1]}') changed to 'test' (preview '{was[0]}') for the test\n"
    r = _scene(scripts, "restore", file)
    assert r.returncode == 0 and _on(stand) == back, r.stderr
    assert r.stdout.splitlines() == [f"the scene is back on '{back[0]}' (preview '{back[1]}')"] + ([said] if said else [])
    assert not any(args.get("source") == "pro" for _, args in stand.asked)


@pytest.mark.parametrize("state, why", [
    ({"program": "pro", "preview": "post"}, "'pro' is on program"),
    ({"program": "pre", "preview": "pro"}, "'pro' is in the preview"),  # somebody prepares the service
    ({"program": "post", "preview": "pre", "broadcast": {"on": True, "state": "retrying"}}, "the stream is on"),
])
def test_a_service_and_its_preparation_are_not_touched(streamer, scripts, tmp_path, state, why):
    stand, file = streamer(**state), tmp_path / "scene.json"
    r = _scene(scripts, "take", file)
    assert r.returncode == 2 and why in r.stderr and stand.asked == [] and not file.exists()


def test_test_already_on_the_air_stays_as_it_is(streamer, scripts, tmp_path):
    stand, file = streamer(program="test", preview="pre"), tmp_path / "scene.json"
    assert _scene(scripts, "take", file).returncode == 0 and stand.asked == [] and not file.exists()
    assert _scene(scripts, "restore", file).stdout == "the scene was not changed\n"


@pytest.mark.parametrize("now, left", [
    (("pre", "test"), "somebody cut to 'pre' meanwhile"),
    (("test", "pro"), "'pro' is in the preview (somebody prepares the event)"),
])
def test_what_somebody_else_did_during_the_test_is_left(streamer, scripts, tmp_path, now, left):
    stand, file = streamer(program=now[0], preview=now[1]), tmp_path / "scene.json"
    file.write_text(json.dumps({"program": "post", "preview": "pro", "landed": True}))
    r = _scene(scripts, "restore", file)
    assert r.returncode == 0 and left in r.stdout and stand.asked == [] and _on(stand) == now


def test_somebodys_choice_for_the_preview_stays_when_the_picture_goes_back(streamer, scripts, tmp_path):
    stand, file = streamer(program="test", preview="pre"), tmp_path / "scene.json"
    file.write_text(json.dumps({"program": "post", "preview": "test", "landed": True}))
    assert _scene(scripts, "restore", file).returncode == 0 and _on(stand) == ("post", "pre")


def test_a_fade_is_waited_out_before_the_cut(streamer, scripts, tmp_path):
    stand = streamer(program="post", preview="pre", transition={"active": True, "kind": "fade", "durationMs": 2000})
    reads, get = [], stand._get

    def fades(path):
        if path == "/api/v1/state":
            reads.append(path)
            stand.state["transition"]["active"] = len(reads) < 5
        return get(path)
    stand._get = fades
    stand.during = lambda name: reads.append(stand.state["transition"]["active"])
    assert _scene(scripts, "take", tmp_path / "scene.json").returncode == 0 and _on(stand) == ("test", "post")
    assert True not in reads, "no command was sent while the fade ran"


def test_a_cut_that_streamer_refuses_changed_nothing(streamer, scripts, tmp_path):
    """A person starts the broadcast right before it."""
    stand, file = streamer(program="post", preview="pre"), tmp_path / "scene.json"
    stand.during = lambda name: stand.state.update(ON)
    r = _scene(scripts, "take", file)
    assert r.returncode == 2 and "streamer refused the cut to 'test': HTTP 403" in r.stderr, r.stderr
    assert not file.exists() and _on(stand) == ("post", "pre")


def test_a_cut_that_may_still_be_done_is_put_back(streamer, scripts, tmp_path):
    """streamer answers 503 when its picture is slow, and the command stays in its queue."""
    stand, file = streamer(program="post", preview="pre"), tmp_path / "scene.json"
    stand.breaks = 503
    assert _scene(scripts, "take", file).returncode == 1 and file.exists() and _on(stand) == ("test", "post")
    stand.breaks = None
    assert _scene(scripts, "restore", file).returncode == 0 and _on(stand) == ("post", "pre")


def test_the_picture_is_changed_in_the_program_the_run_began_with(streamer, obs, scripts, tmp_path):
    """OBS was opened since the read before the test; its scenes are not touched (the stand-in has none)."""
    stand, file = streamer(program="post", preview="pre"), tmp_path / "scene.json"
    obs.say("yes")
    r = _script(scripts, OBS_SCENE, "take", "--state", str(file), "--of", "streamer")
    assert r.returncode == 0 and _on(stand) == ("test", "post"), r.stderr
    r = _script(scripts, OBS_SCENE, "restore", "--state", str(file), "--of", "streamer")
    assert r.returncode == 0 and _on(stand) == ("post", "pre"), r.stderr


def test_a_test_picture_that_is_dark_is_said(streamer, scripts, tmp_path):
    stand = streamer(program="post", preview="pre")
    stand.state["sources"][3]["signal"] = "off"
    r = _scene(scripts, "take", tmp_path / "scene.json")
    assert r.returncode == 0 and r.stdout.splitlines()[1:] == ["'test' has no picture"]


# --- the grade ---------------------------------------------------------------------------------------------

@pytest.fixture
def grade(streamer, here, tmp_path, monkeypatch):
    """rig_links_check.py --drive in this process over a window without time: only the stream PC's side is judged."""
    monkeypatch.setattr(rlc.time, "sleep", lambda s: None)
    monkeypatch.setattr(rlc, "_services", lambda host: {"versions": {"dsync": "1.35.26"}, "stopped": {}})
    monkeypatch.setattr(rlc, "_camera", lambda host: None)
    monkeypatch.setattr(rlc.vswitcher, "cutting", lambda get, host: None)
    monkeypatch.setattr(rlc, "_object", lambda url: {})

    def run(**state):
        stand = streamer(**dict({"program": "test", "preview": "post"}, **state))
        stand.grows = {"picture": {"received": 200}, "sound": {"packets": 100}}
        out = tmp_path / "grade.json"

        def main():
            rc = rlc.main(["--venue", "pp", "--minutes", "0.1", "--drive", "--out", str(out)])
            fails = json.loads(out.read_text())["fails"] if out.exists() else []
            return rc, [f for f in fails if f.startswith(("no load", "stream", "JXS PGM"))]
        return stand, main
    return run


def test_the_grade_drives_streamer_and_reads_its_counts(grade):
    stand, main = grade()
    assert main() == (1, [])  # the rest of the venue is not there
    assert stand.asked == [("broadcast", {"on": True}), ("recording", {"on": True}), ("recording", {"on": False}),
                           ("broadcast", {"on": False})]


def test_the_grade_refuses_while_streamer_broadcasts(grade):
    stand, main = grade(broadcast={"on": True, "state": "connecting"})
    assert main() == (2, []) and stand.asked == []


def test_a_broadcast_that_does_not_go_out_is_no_load(grade):
    stand, main = grade()
    stand.starts = {"broadcast": "connecting", "recording": "failed"}
    assert main()[1] == [f"no load at the {end} of the window: streaming and recording off or not read"
                         for end in ("start", "end")]
    assert not stand.busy()


def test_a_loss_on_the_way_to_streamer_is_a_fault(grade):
    stand, main = grade()
    stand.grows = {"picture": {"received": 200, "damaged": 2, "lost": 3}, "sound": {"packets": 100, "lost": 480}}
    assert main()[1] == ["JXS PGM src: 2 damaged pictures", "JXS PGM src: 3 pictures lost", "stream sound: 480 samples lost"]


def test_pictures_that_come_too_late_are_a_fault(grade):
    stand, main = grade()
    stand.grows = {"picture": {"received": 200, "repeated": 4, "dropped": 5}, "sound": {"packets": 100}}
    assert main()[1] == ["JXS PGM src: 4 pictures shown twice", "JXS PGM src: 5 pictures too late"]
    # more than the program takes is no fault
    stand.inputs["picture"]["surplus"] = 0
    stand.grows = {"picture": {"received": 200, "dropped": 5, "surplus": 5}, "sound": {"packets": 100}}
    assert main()[1] == []
    stand.grows = {"picture": {"received": 200, "dropped": 7, "surplus": 5}, "sound": {"packets": 100}}
    assert main()[1] == ["JXS PGM src: 2 pictures too late"]


def test_an_outage_that_lasts_at_the_end_is_a_fault_before_it_is_counted(grade):
    """streamer counts a gap as lost only when the next picture comes."""
    stand, main = grade()
    get, reads = stand._get, []

    def stops(path):
        if path == "/api/v1/inputs":
            reads.append(path)
            if len(reads) == 2:
                stand.inputs["picture"]["signal"], stand.inputs["sound"]["signal"] = "late", "lost"
        return get(path)
    stand._get = stops
    assert main()[1] == ["JXS PGM src: the signal is 'late' at the end", "stream sound: the signal is 'lost' at the end"]


def test_the_grade_ends_only_what_it_started(grade, obs):
    """Somebody goes back to OBS in the window and begins the event there; streamer still runs, or is switched off."""
    for left in ("on", "off"):
        stand, main = grade()
        obs.say()

        def takes_over(name):
            if name == "recording" and stand.state["broadcast"]["on"]:
                obs.say("yes")
                stand.on = left
        stand.during = takes_over
        # the window's end is read from streamer too: OBS has no output on and no link
        assert main()[1] == ([] if left == "on" else ["stream streamer: version not read"])
        assert not stand.busy() and obs.asked() == [], left


def test_what_streamer_does_not_say_is_not_read_never_a_pass(grade):
    stand, main = grade()
    stand.inputs = None
    assert main()[1] == ["JXS PGM src: not read", "stream sound: not read"]
    stand.inputs = {"sinceMs": INPUTS["sinceMs"], "picture": {k: v for k, v in INPUTS["picture"].items() if k != "lost"}}
    stand.grows = {"picture": {"received": 200}}
    assert main()[1] == ["JXS PGM src: jxs_lost_frames not published", "stream sound: not read"]
    del stand.inputs["picture"]["repeated"], stand.inputs["picture"]["dropped"]
    stand.inputs["picture"]["lost"] = 0
    assert main()[1] == ["JXS PGM src: repeated not published", "JXS PGM src: dropped not published", "stream sound: not read"]


def test_an_engine_that_started_again_in_the_window_is_named(grade):
    stand, main = grade()
    get = stand._get

    def anew(path):
        if path == "/api/v1/inputs":
            stand.inputs["sinceMs"] += 1
        return get(path)
    stand._get = anew
    assert main()[1] == ["JXS PGM src: restarted inside the window, its losses are not known",
                         "stream sound: restarted inside the window, its losses are not known"]


# --- the runner, the check and the other tools --------------------------------------------------------------

def test_the_rig_tests_report_names_streamer_from_the_load_to_the_clean_up(streamer, tmp_path):
    stand = streamer()
    ports = FakePorts(tmp_path, obs_pre="real", obs="real", scene="real")
    _with_obs(ports.tmp)
    rc, report = _run(tmp_path, ports)
    lines = [ln for step in report["steps"] for ln in step["lines"]]
    assert rc == 0, report
    assert [ln for ln in lines if ln.startswith("the stream PC's")] == [
        f"{NAME}: the scene 'post' (preview 'pro') changed to 'test' (preview 'post') for the test",
        f"{NAME}: stream and record off", f"{NAME}: the scene is back on 'post' (preview 'pre')",
        f"{NAME}: 'pro' was in the preview: no tool may put it there"]
    assert _on(stand) == ("post", "pre")
    for kind in ("scene-take", "grade", "scene-restore"):
        [cmd] = [c[1] for c in ports.calls if c[0] == kind]
        assert cmd[cmd.index("--of") + 1] == "streamer", kind
    assert ["--of" in c[1] for c in ports.calls if c[0] == "obs"] == [False, False, True], "asked anew before each start"


def test_the_scene_goes_back_in_the_program_it_was_taken_in(streamer, obs, tmp_path):
    """The release test reads the stream PC again after the scene was taken: a broadcast begun on the other program since
    ends the test, and is no reason to put that one's picture back."""
    stand = streamer(program="post", preview="pre")
    obs.say("yes")
    ports = FakePorts(tmp_path, obs_pre="real")
    _with_obs(ports.tmp)
    run = rt.RigTest(ports, "pp-test-1", "pp", 10, rt.store.load_venues()["pp"], str(tmp_path / "r.json"))
    run.scripts, run.boxes, run.work = ports.tmp / "mediabox-helpers" / "scripts", {"dev_scene": "clip", "stream": PC}, str(tmp_path)
    assert run._stream_pc_free("set-up") == (None, []) and run.stream_app == "obs"
    run._take_scene("set-up")
    stand.state.update(ON, program="test", preview="post")
    step, _ = run._stream_pc_free("load")
    assert step.lines[0].startswith(f"{NAME}: the stream and the recording are already on: ")
    run._restore_scene()
    assert [c[1][c[1].index("--of") + 1] for c in ports.calls if c[0].startswith("scene-")] == ["obs", "obs"]


def test_a_service_on_streamer_starts_no_load(streamer, tmp_path):
    stand = streamer(program="pro", preview="post", **ON)
    ports = FakePorts(tmp_path, obs_pre="real")
    _with_obs(ports.tmp)
    rc, report = _run(tmp_path, ports)
    assert rc == 2 and "load-start" not in ports.kinds() and stand.asked == []
    assert report["steps"][-2]["lines"][0].startswith(f"{NAME}: the stream and the recording are already on: ")


def test_with_streamer_an_unread_restreamer_always_stops_the_test(streamer, tmp_path):
    """Its TEST may be the strih's program with its sound; Poprad's OBS has a clip there."""
    streamer()
    ports = FakePorts(tmp_path, obs_pre="real", event=(OSError("timed out"),))
    _with_obs(ports.tmp)
    rc, report = _run(tmp_path, ports)
    assert rc == 2 and "load-start" not in ports.kinds(), report


def test_the_rig_check_reads_streamer_and_its_version(streamer, pp, monkeypatch):  # noqa: F811
    stand = streamer()
    monkeypatch.setattr(rlc, "_obs_runs", lambda host: False)
    pp.obs[STREAM] = None
    pp.sides[STREAM]["obs"] = "v0.0.1"  # installed beside it, off
    rc, report, _ = pp.check()
    steps = {s["step"]: s for s in report["steps"]}
    assert rc == 0, report
    assert f"{NAME}: stream off, recording off" in steps["OBS"]["lines"]
    stand.state.update(ON)
    assert pp.faults() == {"OBS": [f"{NAME}: records and no event is live"]}


@pytest.mark.parametrize("obs_runs", ["no", "yes"])
def test_the_strihs_inputs_are_not_put_back_while_streamer_broadcasts(streamer, obs, here, obs_runs):
    streamer(broadcast={"on": True, "state": "live"})
    obs.say(obs_runs)
    strih = rt.obs_cameras.Strih.__new__(rt.obs_cameras.Strih)
    strih.stream, strih.restreamer = "stream-pp.remote.lan", "http://127.0.0.1:9"
    strih.obs = type("O", (), {"load": lambda self: dict(QUIET)})()
    with pytest.raises(rt.obs_cameras.InUse, match=f"^{NAME}: the stream is on$"):
        strih.free()


def test_the_stand_in_refuses_what_streamer_refuses_a_tool(streamer):
    """As its simulator does it (0.3.0 on 29.12.2026, 0.9.0 on 30.12.2026): PRO nowhere, no change of the picture under an output that is on, no
    output without TEST."""
    stand = streamer(program="test", preview="pre")
    s = rt.streamer.Streamer("stream-pp.remote.lan")
    s.call("StartStream")
    for name, args in (("program", {"source": "pre", "kind": "cut"}), ("preview", {"source": "post"})):
        with pytest.raises(OSError, match="HTTP 403"):
            s.command(name, **args)
    s.call("StopStream")
    with pytest.raises(OSError, match="HTTP 403"):
        s.command("preview", source="pro")
    s.command("program", source="pre", kind="cut")
    with pytest.raises(OSError, match="HTTP 403"):
        s.call("StartStream")
    assert _on(stand) == ("pre", "test") and stand.state["broadcast"]["state"] == "off"
