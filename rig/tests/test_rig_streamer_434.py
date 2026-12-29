"""dcontroller#434 -- streamer in the place of the stream PC's OBS, in every rig tool that reads or drives that OBS.

The scripts run for real against a stand-in of streamer (streamer_stand.py) and of the OBS installed beside it. In these
tests the bundle's obs_phase2.py ends whoever imports it: nothing may ask the OBS that streamer replaces."""
from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parent))
from streamer_stand import INPUTS, OFF, ON, Stand  # noqa: E402
from test_rig_check_259 import STREAM, pp  # noqa: E402, F401  (the venue's fixture)
from test_rig_test_259 import OBS_OUTPUTS, OBS_SCENE, FakePorts, _bundle, _run, rt  # noqa: E402

rlc = rt.rig_links_check
NAME = "the stream PC's streamer"
QUIET = {"streaming": False, "recording": False}
BOTH = {"streaming": True, "recording": True}


@pytest.fixture
def streamer(monkeypatch):
    """streamer has the stream PC: every script and every read of a test finds this one."""
    made = []

    def make(**state):
        stand = Stand(**state)
        made.append(stand)
        monkeypatch.setenv("RIG_STREAM_AT_8785", stand.at)
        monkeypatch.setenv("RIG_STREAM_AT_8899", stand.obs_at)
        return stand
    yield make
    for stand in made:
        stand.close()


@pytest.fixture
def scripts(tmp_path):
    return _bundle(tmp_path) / "mediabox-helpers" / "scripts"


def _script(scripts, script, *args):
    return subprocess.run([sys.executable, str(script), *args, "--venue", "pp"], capture_output=True, text=True, timeout=60,
                          env=dict(os.environ, RIG_MEDIABOX_SCRIPTS=str(scripts)))


def _on(stand):
    return stand.state["program"], stand.state["preview"]


# --- whose the stream PC is --------------------------------------------------------------------------------

@pytest.mark.parametrize("state, obs, is_streamers", [
    ("on", "off", True), ("off", "off", False), ("off", "on", False),
    ("on", "on", False),  # tried beside OBS: the services go through that one
])
def test_the_stream_pc_is_streamers_while_it_is_on_and_obs_is_not(streamer, state, obs, is_streamers):
    streamer(state=state, obs=obs)
    assert bool(rt.streamer.has(rlc._get, "stream-pp.remote.lan")) is is_streamers


def test_a_stream_pc_without_streamer_is_obss():
    assert rt.streamer.has(rlc._get, "stream-pp.remote.lan") is None


# --- its outputs -------------------------------------------------------------------------------------------

@pytest.mark.parametrize("state, before", [
    ({}, QUIET), (ON, BOTH),
    # an outage and a disk that takes nothing are no end; a wanted end is one only when the file is closed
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
    stand = streamer(program="test", preview="post", **ON)
    r = _script(scripts, OBS_OUTPUTS, "--stop")
    found = rt.obs_outputs.parse(r.stdout)
    assert r.returncode == 0 and found["stopped"] == ["Stream", "Record"] and found["after"] == QUIET
    assert stand.asked == [("broadcast", {"on": False}), ("recording", {"on": False})] and stand.clients == {"dcontroller"}


def test_a_stop_that_streamer_refuses_is_named(streamer, scripts):
    streamer(program="post", preview="pre", **ON)
    r = _script(scripts, OBS_OUTPUTS, "--stop", "--wait", "0")
    found = rt.obs_outputs.parse(r.stdout)
    assert r.returncode == 1 and found["after"] == BOTH
    assert found["stop_failed"]["Stream"] == "OSError: HTTP 403: this client is a tool"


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


# --- the grade ---------------------------------------------------------------------------------------------

@pytest.fixture
def grade(streamer, scripts, tmp_path, monkeypatch):
    """rig_links_check.py --drive in this process over a window without time: only the stream PC's side is judged."""
    monkeypatch.setattr(rlc, "HERE", scripts)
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


def test_what_streamer_does_not_say_is_not_read_never_a_pass(grade):
    stand, main = grade()
    stand.inputs = None
    assert main()[1] == ["JXS PGM src: not read", "stream sound: not read"]
    stand.inputs = {"sinceMs": INPUTS["sinceMs"], "picture": {k: v for k, v in INPUTS["picture"].items() if k != "lost"}}
    stand.grows = {"picture": {"received": 200}}
    assert main()[1] == ["JXS PGM src: jxs_lost_frames not published", "stream sound: not read"]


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
    rc, report = _run(tmp_path, ports)
    lines = [ln for step in report["steps"] for ln in step["lines"]]
    assert rc == 0, report
    assert [ln for ln in lines if ln.startswith("the stream PC's")] == [
        f"{NAME}: the scene 'post' (preview 'pro') changed to 'test' (preview 'post') for the test",
        f"{NAME}: stream and record off", f"{NAME}: the scene is back on 'post' (preview 'pre')",
        f"{NAME}: 'pro' was in the preview: no tool may put it there"]
    assert _on(stand) == ("post", "pre")


def test_a_service_on_streamer_starts_no_load(streamer, tmp_path):
    stand = streamer(program="pro", preview="post", **ON)
    ports = FakePorts(tmp_path, obs_pre="real")
    rc, report = _run(tmp_path, ports)
    assert rc == 2 and "load-start" not in ports.kinds() and stand.asked == []
    assert report["steps"][-2]["lines"][0].startswith(f"{NAME}: the stream and the recording are already on: ")


def test_with_streamer_an_unread_restreamer_always_stops_the_test(streamer, tmp_path):
    """Its TEST may be the strih's program with its sound; Poprad's OBS has a clip there."""
    streamer()
    ports = FakePorts(tmp_path, obs_pre="real", event=(OSError("timed out"),))
    rc, report = _run(tmp_path, ports)
    assert rc == 2 and "load-start" not in ports.kinds(), report


def test_the_rig_check_reads_streamer_and_its_version(streamer, pp):  # noqa: F811
    stand = streamer()
    pp.obs[STREAM] = None
    pp.sides[STREAM]["obs"] = "v0.0.1"  # installed beside it, off
    rc, report, _ = pp.check()
    steps = {s["step"]: s for s in report["steps"]}
    assert rc == 0, report
    assert f"{NAME}: stream off, recording off" in steps["OBS"]["lines"]
    stand.state.update(ON)
    assert pp.faults() == {"OBS": [f"{NAME}: records and no event is live"]}


def test_the_strihs_inputs_are_not_put_back_while_streamer_broadcasts(streamer, tmp_path):
    streamer(broadcast={"on": True, "state": "live"})
    strih = rt.obs_cameras.Strih.__new__(rt.obs_cameras.Strih)
    strih.stream, strih.restreamer = "stream-pp.remote.lan", "http://127.0.0.1:9"
    strih.obs = type("O", (), {"load": lambda self: dict(QUIET)})()
    with pytest.raises(rt.obs_cameras.InUse, match=f"^{NAME}: the stream is on$"):
        strih.free()


def test_the_release_test_says_what_streamer_does_not_have_yet(streamer, scripts, tmp_path):
    stand = streamer()
    r = _script(scripts, OBS_OUTPUTS.parent / "release" / "stream_obs.py", "burn", "--state", str(tmp_path / "marker.json"))
    assert r.returncode == 2 and "no marker for the release test yet" in r.stderr and stand.asked == []


def test_the_stand_in_refuses_what_streamer_refuses_a_tool(streamer):
    """As the simulator 0.3.0 did it, 29.12.2026: PRO nowhere, no change of the picture under an output that is on, no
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
    assert _on(stand) == ("pre", "test") and stand.state["broadcast"] == OFF
