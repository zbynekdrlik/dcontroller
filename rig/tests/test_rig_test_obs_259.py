"""dcontroller#259 step 3 (review of PR #296) -- the stream PC's OBS around the rig test's grade.

rig_links_check.py (imported byte for byte, never edited) stops the stream and the recording it started in its
`finally`, but a stop that fails there is only a line on its stderr, and a grade killed past its grace stops nothing.
So the runner reads OBS itself (rig/bin/obs_outputs.py): before the grade (both off, else the grade does not start)
and in the clean-up, right after the grade and before the load's stop: what is still on is stopped only when the grade
may have left it on (interrupted, timed out, killed, a failed stop on its stderr); after a grade that ended by itself
OBS is only read (an operator may have started the event's stream since). The runner's outside world is
test_rig_test_259's FakePorts; obs_outputs.py runs for real against a stand-in of mediabox's obs_phase2.py (the OBS
websocket).
"""
from __future__ import annotations

import json
import os
import signal
import subprocess
import sys
import threading
import time
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_rig_test_259 import (  # noqa: E402  (the runner's stand-ins)
    NO_EVENT, OBS, OBS_OFF, OBS_OUTPUTS, OFF, STREAM_ON, FakePorts, _bash_lease, _bundle, _lease_dir, _run, _slow_grade,
    _steps, _when, obs_answer, rt)

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "lease"))
import rig_test_routes as rtr  # noqa: E402

ON = {"streaming": True, "recording": True}
RECORDING_ON = {"streaming": False, "recording": True}


# --- the grade's own stop -------------------------------------------------------------------------------

STOP_FAILED = "rig-links-check: StopRecord failed: TimeoutError: obs-websocket request 'StopRecord' got no response\n"
TRACEBACK = "Traceback (most recent call last):\n" + '  File "rig_links_check.py", line 1, in main\n' * 20


@pytest.mark.parametrize("grade, err, verdict, line", [
    ((0, {"pass": True, "fails": [], "notes": []}), STOP_FAILED, "fail",
     "FAIL: StopRecord failed: TimeoutError: obs-websocket request 'StopRecord' got no response"),
    # a grade that died after its finally: the stop's line is above a traceback longer than the tail
    ((1, None), "rig-links-check: StopStream failed: ConnectionRefusedError: [Errno 111] Connection refused\n"
     + TRACEBACK, "error", "FAIL: StopStream failed: ConnectionRefusedError: [Errno 111] Connection refused"),
], ids=["with-a-result", "died-after-its-finally"])
def test_a_stop_the_grade_could_not_do_fails_the_grade(tmp_path, grade, err, verdict, line):
    ports = FakePorts(tmp_path, grade=grade, grade_err=err)
    rc, report = _run(tmp_path, ports)
    assert report["verdict"] == verdict and rc == rt.EXIT[verdict], report
    step = report["steps"][4]
    assert step["step"] == "grade" and not step["ok"] and line in step["lines"], step


def test_the_grades_stop_line_is_the_imported_files_own():
    """The runner reads a stop the grade could not do from this one line of rig_links_check.py: a re-import that
    rewords it must fail here, not drop the FAIL silently."""
    assert 'print(f"rig-links-check: Stop{out} failed: {e}", file=sys.stderr)' in rt.LINKS_CHECK.read_text()
    assert rt._STOP_FAILED.findall("x\nrig-links-check: StopStream failed: OSError: down\n") == [
        "StopStream failed: OSError: down"]


# --- obs_outputs.py against a stand-in OBS ---------------------------------------------------------------

FAKE_OBS = '''"""A stand-in for mediabox's obs_phase2.py: OBS's two outputs in a JSON file ($FAKE_OBS_STATE)."""
import json
import os
import time

STATE = os.environ["FAKE_OBS_STATE"]
OUTPUT = {"GetStreamStatus": "streaming", "GetRecordStatus": "recording", "StopStream": "streaming",
          "StopRecord": "recording"}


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
    """A stop that works turns its output off after `off_after_reads` more status reads of it (a recording closes
    its file); `hang_after_stop` makes every read after a stop hang, `hang` the requests it names (a request OBS
    never answers)."""
    s = _load()
    s["calls"].append(rtype)
    key = OUTPUT[rtype]
    if rtype.startswith("Stop"):
        s["stops"].append(rtype)
        if rtype not in s.get("stop_fails", []) and rtype not in s.get("stop_ignored", []):
            s["closing"][key] = s.get("off_after_reads", 0)
    elif key in s["closing"]:
        if s["closing"][key] <= 0:
            s[key] = False
            del s["closing"][key]
        else:
            s["closing"][key] -= 1
    _save(s)
    if (rtype.startswith("Get") and s.get("hang_after_stop") and s["stops"]) or rtype in s.get("hang", []):
        time.sleep(30)
    if rtype in s.get("stop_fails", []):
        raise RuntimeError(rtype + " failed: code 500")
    return {"outputActive": s[key]} if rtype.startswith("Get") else {}
'''


def _fake_obs(tmp, monkeypatch, **state):
    """The bundle's obs_phase2.py replaced by FAKE_OBS (the stream PC's OBS websocket), its state in a file."""
    scripts = tmp / "mediabox-helpers" / "scripts"
    (scripts / "obs_phase2.py").write_text(FAKE_OBS)
    path = tmp / "obs-state.json"
    path.write_text(json.dumps(dict({"streaming": False, "recording": False, "hosts": [], "calls": [], "stops": [],
                                     "closing": {}}, **state)))
    monkeypatch.setenv("FAKE_OBS_STATE", str(path))
    return scripts, path


def _obs_outputs(scripts, *args, venue="pp"):
    return subprocess.run([sys.executable, str(OBS_OUTPUTS), "--venue", venue, *args], capture_output=True, text=True,
                          timeout=60, env=dict(os.environ, RIG_MEDIABOX_SCRIPTS=str(scripts)))


def test_obs_outputs_stops_only_what_is_on_on_the_venues_stream_pc(tmp_path, monkeypatch):
    scripts, state = _fake_obs(_bundle(tmp_path), monkeypatch, streaming=True)
    r = _obs_outputs(scripts, "--stop")
    assert r.returncode == 0, r.stderr
    got = json.loads(r.stdout)
    assert set(got["off_after"]) == {"Stream"} and got["off_after"]["Stream"] >= 0
    assert dict(got, off_after={}) == obs_answer(STREAM_ON, OFF, stopped=["Stream"])
    s = json.loads(state.read_text())
    assert set(s["hosts"]) == {"stream-pp.remote.lan"}, "rig_links_check's venue(): the stream PC as dev1 dials it"
    assert s["stops"] == ["StopStream"]
    assert "StopStream done" in r.stderr


def test_obs_outputs_reads_again_until_a_stopped_recording_has_closed_its_file(tmp_path, monkeypatch):
    scripts, state = _fake_obs(_bundle(tmp_path), monkeypatch, recording=True, off_after_reads=3)
    r = _obs_outputs(scripts, "--stop")
    assert r.returncode == 0, r.stderr
    got = json.loads(r.stdout)
    assert got["after"] == OFF and got["stopped"] == ["Record"] and got["off_after"]["Record"] >= 2 * 1.0
    calls = json.loads(state.read_text())["calls"]
    assert calls[calls.index("StopRecord"):].count("GetRecordStatus") == 4, calls


def test_obs_outputs_without_stop_only_reads(tmp_path, monkeypatch):
    scripts, state = _fake_obs(_bundle(tmp_path), monkeypatch, streaming=True, recording=True)
    r = _obs_outputs(scripts)
    assert r.returncode == 1 and json.loads(r.stdout) == obs_answer(ON, ON)
    assert json.loads(state.read_text())["stops"] == []


def test_obs_outputs_until_off_reads_until_a_recording_has_closed_and_stops_nothing(tmp_path, monkeypatch):
    """After a grade that ended by itself: its own StopRecord took, the recording still closes its file."""
    scripts, state = _fake_obs(_bundle(tmp_path), monkeypatch, recording=True, closing={"recording": 3})
    r = _obs_outputs(scripts, "--until-off")
    assert r.returncode == 0, r.stderr
    got = json.loads(r.stdout)
    assert set(got["off_after"]) == {"Record"} and got["off_after"]["Record"] >= 1.5, got
    assert dict(got, off_after={}) == obs_answer(RECORDING_ON, OFF)
    s = json.loads(state.read_text())
    assert s["stops"] == [] and s["calls"].count("GetRecordStatus") == 4, s["calls"]


def test_obs_outputs_until_off_names_an_output_still_on_after_its_wait_and_stops_nothing(tmp_path, monkeypatch):
    scripts, state = _fake_obs(_bundle(tmp_path), monkeypatch, streaming=True)
    r = _obs_outputs(scripts, "--until-off", "--wait", "1.5")
    assert r.returncode == 1, r.stderr
    assert json.loads(r.stdout) == obs_answer(STREAM_ON, STREAM_ON)
    s = json.loads(state.read_text())
    assert s["stops"] == [] and s["calls"].count("GetStreamStatus") >= 3, "read again while the wait lasts"


def test_obs_outputs_refuses_stop_and_until_off_together(tmp_path, monkeypatch):
    scripts, state = _fake_obs(_bundle(tmp_path), monkeypatch, streaming=True)
    r = _obs_outputs(scripts, "--stop", "--until-off")
    assert r.returncode == 2 and "not allowed with argument" in r.stderr and r.stdout == "", r.stderr
    assert json.loads(state.read_text())["calls"] == []


def test_obs_outputs_names_a_failed_stop_and_an_output_that_stays_on(tmp_path, monkeypatch):
    scripts, _ = _fake_obs(_bundle(tmp_path), monkeypatch, streaming=True, recording=True,
                           stop_fails=["StopStream"], stop_ignored=["StopRecord"])
    r = _obs_outputs(scripts, "--stop", "--wait", "0.5")
    assert r.returncode == 1, r.stderr
    assert json.loads(r.stdout) == obs_answer(ON, ON, stopped=["Record"],
                                              stop_failed={"Stream": "RuntimeError: StopStream failed: code 500"})


def test_obs_outputs_past_its_deadline_still_says_what_it_did(tmp_path, monkeypatch):
    scripts, _ = _fake_obs(_bundle(tmp_path), monkeypatch, streaming=True, hang_after_stop=True)
    r = _obs_outputs(scripts, "--stop", "--deadline", "2")
    assert r.returncode == 1, r.stderr
    assert json.loads(r.stdout) == obs_answer(STREAM_ON, None, stopped=["Stream"],
                                              error="OutOfTime: no answer within 2 s")


def test_obs_outputs_cut_inside_a_stop_still_says_what_it_did_and_ends_at_its_deadline(tmp_path, monkeypatch):
    """The stop OBS never answers is the case the deadline is for: it must not become a failed stop the script runs
    on past (the alarm fires once)."""
    scripts, state = _fake_obs(_bundle(tmp_path), monkeypatch, streaming=True, recording=True, hang=["StopStream"])
    t0 = time.monotonic()
    r = _obs_outputs(scripts, "--stop", "--deadline", "2")
    assert time.monotonic() - t0 < 10, "the deadline ends the check"
    assert r.returncode == 1, r.stderr
    assert json.loads(r.stdout) == obs_answer(ON, None, stop_failed={"Stream": "OutOfTime: no answer within 2 s"},
                                              error="OutOfTime: no answer within 2 s")
    assert json.loads(state.read_text())["stops"] == ["StopStream"], "nothing more after the deadline"


def test_obs_outputs_refuses_a_deadline_that_is_no_deadline(tmp_path):
    scripts = _bundle(tmp_path) / "mediabox-helpers" / "scripts"
    for bad in ("0", "-1"):
        r = _obs_outputs(scripts, "--deadline", bad)
        assert r.returncode == 2 and "--deadline" in r.stderr and r.stdout == "", r.stderr


@pytest.mark.parametrize("state, venue, words", [
    ({"unreachable": True}, "pp", "ConnectionRefusedError"),
    (None, "pp", "obs_phase2 stand-in: never run in a test"),  # the bundle's obs_phase2.py exits (no websocket-client)
    ({}, "snv", "declare no whole venue 'snv'"),
], ids=["unreachable", "no-websocket-client", "unknown-venue"])
def test_obs_outputs_that_cannot_read_obs_exits_2_naming_why(tmp_path, monkeypatch, state, venue, words):
    scripts = _bundle(tmp_path) / "mediabox-helpers" / "scripts"
    if state is not None:
        scripts, _ = _fake_obs(tmp_path, monkeypatch, **state)
    r = _obs_outputs(scripts, "--stop", venue=venue)
    assert r.returncode == 2 and r.stdout == "" and words in r.stderr, r.stderr


def test_the_runner_reads_the_obs_answer_through_the_scripts_own_contract():
    assert rt.obs_outputs.parse(json.dumps(OBS_OFF)) == OBS_OFF
    for bad in ("", "[]", json.dumps(dict(OBS_OFF, after={"streaming": True})), json.dumps(dict(OBS_OFF, stopped=None)),
                json.dumps(dict(OBS_OFF, stopped=["Fire"])), json.dumps(dict(OBS_OFF, stop_failed={"Fire": "x"})),
                json.dumps(dict(OBS_OFF, stop_failed={"Stream": 1})), json.dumps(dict(OBS_OFF, off_after={"Fire": 1})),
                json.dumps(dict(OBS_OFF, off_after={"Stream": "1 s"})), json.dumps(dict(OBS_OFF, off_after={"Stream": True})),
                json.dumps(dict(OBS_OFF, after=None, error=None))):
        assert rt.obs_outputs.parse(bad) is None, bad
    assert rt.obs_outputs.parse(json.dumps(dict(OBS_OFF, off_after={"Record": 3}))) is not None


# --- before the grade: the runner's own read -------------------------------------------------------------

@pytest.mark.parametrize("pre, line", [
    ((1, obs_answer(STREAM_ON, STREAM_ON), ""),
     f"{OBS}: the stream is already on: the STEP did not start and nothing is stopped (an event may be live)"),
    ((1, obs_answer(ON, ON), ""), f"{OBS}: the stream and the recording are already on: the STEP did not start "
                                  "and nothing is stopped (an event may be live)"),
    ((2, None, "obs-outputs: OBS of venue pp could not be read: ConnectionRefusedError: [Errno 111] refused\n"),
     f"{OBS} could not be read before the STEP (rc 2): the STEP did not start"),
    (subprocess.TimeoutExpired("obs_outputs.py", 100),
     f"{OBS} did not answer before the STEP in 100 s: the STEP did not start"),
], ids=["stream-on", "both-on", "not-read", "no-answer"])
@pytest.mark.parametrize("step", ["load", "grade"])
def test_the_load_and_the_grade_start_only_when_obs_reads_both_outputs_off(tmp_path, pre, line, step):
    """The drive's own refusal comes after rig_links_check's first reads: a grade that dies or is stopped before it
    was never refused, so only the runner's own read lets the clean-up stop anything. And an event already live must
    not get the load either (found by the review of 19.12.2026: the load started before OBS was read)."""
    ports = FakePorts(tmp_path, obs_pre=pre if step == "load" else [(0, OBS_OFF, ""), pre])
    rc, report = _run(tmp_path, ports)
    assert rc == 2 and report["verdict"] == "error", report
    failed = report["steps"][3 if step == "load" else 4]
    assert failed["step"] == step and not failed["ok"] and line.replace("STEP", step) in failed["lines"], failed
    assert ports.kinds() == {"load": ["read", "read", "obs"],
                             "grade": ["read", "read", "obs", "event", "load-start", "obs", "load-stop"]}[step]
    assert not any("--stop" in c[1] for c in ports.calls if c[0] == "obs")
    clean = next(s for s in report["steps"] if s["step"] == "clean-up")
    assert clean["ok"] and not any("OBS" in ln for ln in clean["lines"]), "no grade, no clean-up OBS check"


@pytest.mark.parametrize("step, event", [("load", ({"event_live": True},)), ("grade", (NO_EVENT, {"event_live": True}))])
def test_an_event_live_on_the_stream_pc_stops_the_test_before_anything_streams(tmp_path, step, event):
    """Restreamer sends what OBS streams to the event's viewers as soon as it comes, so a test stream started while an
    event is live, its own stream not yet on, would be on air."""
    ports = FakePorts(tmp_path, event=event)
    rc, report = _run(tmp_path, ports)
    assert rc == 2 and report["verdict"] == "error"
    failed = report["steps"][3 if step == "load" else 4]
    assert failed["step"] == step and failed["lines"] == [
        f"restreamer on the stream PC has an event live: the test's stream would go out: the {step} did not start"]
    assert "grade" not in ports.kinds() and "scene-take" not in ports.kinds()
    assert ("load-start" in ports.kinds()) == (step == "grade")


def test_an_event_that_goes_live_while_the_scene_is_taken_starts_no_stream(tmp_path):
    ports = FakePorts(tmp_path, event=(NO_EVENT, NO_EVENT, {"event_live": True}))
    rc, report = _run(tmp_path, ports)
    assert rc == 2 and "grade" not in ports.kinds() and ports.kinds()[-2:] == ["scene-restore", "load-stop"]
    assert report["steps"][4]["lines"] == [
        "restreamer on the stream PC has an event live: the test's stream would go out: the grade did not start"]


def test_the_grades_watch_asks_at_its_pace_and_only_a_yes_stops(monkeypatch):
    clock, asks = [100.0], []
    answers = [(None, "OSError: down"), (False, ""), (None, "no event_live"), (True, "")]

    def ask():
        asks.append(clock[0])
        return answers[len(asks) - 1]
    monkeypatch.setattr(rt.time, "monotonic", lambda: clock[0])
    lost = threading.Event()
    watch = rt.GradeWatch(lost, ask, 10)
    stopped = []
    for _ in range(50):
        stopped.append(watch.is_set())
        clock[0] += 1
    assert asks == [110, 120, 130, 140] and stopped.index(True) == 40 and all(stopped[40:])
    watch = rt.GradeWatch(lost, ask, 10)
    lost.set()
    assert watch.is_set() and not watch.live and len(asks) == 4, "a lost lease stops it without an ask"


def test_an_event_that_goes_live_during_the_grade_stops_the_tests_stream(tmp_path):
    """Its viewers would get the test's stream, and the grade's own stop at its end would take the event off air."""
    live = {"event_live": True}
    ports = FakePorts(tmp_path, event=(NO_EVENT, NO_EVENT, NO_EVENT, NO_EVENT, OSError("one missed ask"), live))
    mark, ports.during_grade = _slow_grade(tmp_path)
    venues = rt.store.load_venues()
    report = rt.RigTest(ports, "pp-test-1", "pp", 10, venues["pp"], str(tmp_path / "r.json"), event_every=0.1).run()
    assert report["verdict"] == "error", report
    grade = report["steps"][4]
    assert grade["step"] == "grade" and grade["lines"] == [
        "restreamer on the stream PC: an event went live during the grade: the grade was stopped"], grade
    assert mark.read_text() == "SIGINT", "the grade got its SIGINT: it stops its stream itself"
    assert _post_obs(ports)[1] == WITH_STOP and ports.kinds()[-3:] == ["obs", "scene-restore", "load-stop"]
    assert not _lease_dir().exists()


@pytest.mark.parametrize("answer", [OSError("timed out"), ValueError("Expecting value"), {"app": "x"}, []])
def test_an_unread_restreamer_stops_only_a_test_scene_with_the_programs_sound(tmp_path, answer):
    """stream-pp's restreamer still serves its page there (19.12.2026); its test scene is a generated clip. SNV's nests
    the program with its sound: it may only be streamed when restreamer says that nobody gets it."""
    ports = FakePorts(tmp_path / "clip", event=(answer,))
    rc, report = _run(tmp_path / "clip", ports)
    assert rc == 0, report
    note = [ln for ln in report["steps"][4]["lines"] if ln.startswith("note: restreamer on the stream PC does not say")]
    assert len(note) == 1 and "no sound of the program" in note[0]
    ports = FakePorts(tmp_path / "nested", event=(answer,))
    facts = ports.tmp / "mediabox-helpers" / "scripts" / "strih-boxes" / "stream-pp.env"
    facts.write_text(facts.read_text().replace("DEV_SCENE=clip", "DEV_SCENE=nested-pro"))
    rc, report = _run(tmp_path / "nested", ports)
    assert rc == 2 and "load-start" not in ports.kinds()
    assert any("the test scene carries the program's sound: the load did not start" in ln
               for ln in report["steps"][3]["lines"]), report["steps"][3]


# --- the clean-up ----------------------------------------------------------------------------------------

STREAM_STOP_FAILED = "rig-links-check: StopStream failed: ConnectionResetError: [Errno 104] reset\n"
READ_ONLY = [sys.executable, str(OBS_OUTPUTS), "--venue", "pp", "--of", "obs", "--until-off"]
WITH_STOP = [sys.executable, str(OBS_OUTPUTS), "--venue", "pp", "--of", "obs", "--stop"]
NOT_BY_US = "not stopped by the rig test, check who started it"


def _post_obs(ports):
    """The clean-up's OBS check (the one after the grade) and where it ran: before the load's stop."""
    kinds = ports.kinds()
    post = [i for i, k in enumerate(kinds) if k == "obs" and i > kinds.index("grade")]
    assert len(post) == 1, kinds
    assert post[0] < kinds.index("load-stop"), f"OBS is checked right after the grade, before the load's stop: {kinds}"
    return ports.calls[post[0]]


def test_the_clean_up_stops_what_the_grade_left_on_and_says_so(tmp_path, monkeypatch):
    ports = FakePorts(tmp_path, obs_pre="real", obs="real", grade_err=STREAM_STOP_FAILED)
    _, state = _fake_obs(tmp_path, monkeypatch)

    def leave_the_stream_on(cmd, env, timeout, abort):  # the grade's own StopStream failed (its stderr says so)
        s = json.loads(state.read_text())
        state.write_text(json.dumps(dict(s, streaming=True)))

    ports.during_grade = leave_the_stream_on
    rc, report = _run(tmp_path, ports)
    assert rc == 1 and report["verdict"] == "fail", report
    assert ports.kinds() == ["read", "read", "obs", "event", "load-start", "obs", "event", "scene-take", "event", "grade",
                             "obs", "scene-restore", "load-stop"]
    *pre, post = [c for c in ports.calls if c[0] == "obs"]
    assert [c[1] for c in pre] == [[sys.executable, str(OBS_OUTPUTS), "--venue", "pp"]] * 2
    assert post[1] == WITH_STOP
    assert post[2]["RIG_MEDIABOX_SCRIPTS"] == str(tmp_path / "mediabox-helpers" / "scripts")
    assert post[3], "OBS is checked while the run still holds the lease"
    assert "FAIL: StopStream failed: ConnectionResetError: [Errno 104] reset" in report["steps"][4]["lines"]
    clean = report["steps"][5]
    stopped = [ln for ln in clean["lines"] if ln.startswith(f"{OBS}: the stream was still on: stopped (off after ")]
    assert clean["ok"] and len(stopped) == 1 and f"{OBS}: stream and record off" in clean["lines"], clean
    assert (clean["lines"].index(f"{OBS}: stream and record off") < clean["lines"].index("[load] stopped")
            < clean["lines"].index("the lease of pp released")), clean
    s = json.loads(state.read_text())
    assert s["streaming"] is False and s["stops"] == ["StopStream"]
    assert not _lease_dir().exists()


DIED_BEFORE_STARTING = "Traceback (most recent call last):\nConnectionRefusedError: [Errno 111] Connection refused\n"


@pytest.mark.parametrize("grade, err, verdict", [
    (rt.Stopped(), None, "error"),
    (subprocess.TimeoutExpired("rig_links_check", 1200), None, "error"),
    ((-9, None), "", "error"),  # killed by a signal (not the runner's): its `finally` never ran
    ((0, {"pass": True, "fails": [], "notes": []}), STREAM_STOP_FAILED, "fail"),
    ((1, None), STREAM_STOP_FAILED + TRACEBACK, "error"),
    # A grade with no result may have died after OBS acted on a Start whose answer never came (a 60 s timeout,
    # a reset socket): the output is on but not in its `started`, so its `finally` left it on. The check runs
    # right after the grade, so the output on is the run's own (review 3 of PR #296).
    ((1, None), "Traceback (most recent call last):\nTimeoutError: StartStream: no answer within 60 s\n", "error"),
    ((1, None), DIED_BEFORE_STARTING, "error"),
], ids=["stopped", "timed-out", "killed", "stop-failed", "stop-failed-then-died", "start-unanswered",
        "died-without-a-result"])
def test_a_grade_that_may_have_left_an_output_on_gets_the_stop(tmp_path, grade, err, verdict):
    ports = FakePorts(tmp_path, grade=grade, grade_err=err,
                      obs=(0, obs_answer(STREAM_ON, OFF, stopped=["Stream"], off_after={"Stream": 0.4}), ""))
    rc, report = _run(tmp_path, ports)
    assert report["verdict"] == verdict and rc == rt.EXIT[verdict], report
    assert _post_obs(ports)[1] == WITH_STOP
    clean = report["steps"][-2]
    assert clean["step"] == "clean-up" and clean["ok"], clean
    assert f"{OBS}: the stream was still on: stopped (off after 0.4 s)" in clean["lines"], clean
    assert not _lease_dir().exists()


@pytest.mark.parametrize("grade, err, verdict", [
    ((0, {"pass": True, "fails": [], "notes": []}), "", "fail"),
    ((1, {"pass": False, "fails": ["JXS PGM src: 3 damaged pictures"], "notes": []}), "", "fail"),
], ids=["passed", "failed"])
def test_after_a_grade_that_ended_by_itself_obs_is_only_read_never_stopped(tmp_path, grade, err, verdict):
    """Its own `finally` stopped what it started: an output on after it is somebody's, maybe the event's stream an
    operator started meanwhile. It is named, never stopped."""
    ports = FakePorts(tmp_path, grade=grade, grade_err=err, obs=(1, obs_answer(STREAM_ON, STREAM_ON), ""))
    rc, report = _run(tmp_path, ports)
    assert report["verdict"] == verdict and rc == rt.EXIT[verdict], report
    assert _post_obs(ports)[1] == READ_ONLY
    assert not any("--stop" in c[1] for c in ports.calls if c[0] == "obs"), ports.calls
    clean = report["steps"][5]
    assert clean["step"] == "clean-up" and not clean["ok"], clean
    assert f"FAIL: {OBS}: the stream is on after the grade: {NOT_BY_US}" in clean["lines"], clean
    assert "the lease of pp released" in clean["lines"] and not _lease_dir().exists()


def test_the_read_after_a_grade_waits_for_a_recording_to_close_and_stops_nothing(tmp_path, monkeypatch):
    ports = FakePorts(tmp_path, obs_pre="real", obs="real")
    _, state = _fake_obs(tmp_path, monkeypatch)

    def leave_the_recording_closing(cmd, env, timeout, abort):  # the grade's StopRecord took, its file still closes
        s = json.loads(state.read_text())
        state.write_text(json.dumps(dict(s, recording=True, closing={"recording": 2})))

    ports.during_grade = leave_the_recording_closing
    rc, report = _run(tmp_path, ports)
    assert rc == 0 and report["verdict"] == "pass", report
    assert _post_obs(ports)[1] == READ_ONLY
    clean = report["steps"][5]["lines"]
    closed = [ln for ln in clean if ln.startswith(f"{OBS}: the recording was on after the grade: off after ")]
    assert len(closed) == 1 and f"{OBS}: stream and record off" in clean, clean
    s = json.loads(state.read_text())
    assert s["recording"] is False and s["stops"] == [], "the rig test stopped nothing"


@pytest.mark.parametrize("obs, lines", [
    ((1, obs_answer(OFF, RECORDING_ON), ""), [f"FAIL: {OBS}: the recording is on after the grade: {NOT_BY_US}"]),
    ((1, obs_answer(ON, ON), ""), [f"FAIL: {OBS}: the stream is on after the grade: {NOT_BY_US}",
                                   f"FAIL: {OBS}: the recording is on after the grade: {NOT_BY_US}"]),
    ((1, obs_answer(RECORDING_ON, None, error="OutOfTime: no answer within 80 s"), ""),
     [f"FAIL: {OBS}: the recording was on after the grade: {NOT_BY_US}",
      f"FAIL: {OBS} could not be read again (OutOfTime: no answer within 80 s): the stream and the recording may "
      "still be on"]),
    ((2, None, "obs-outputs: OBS of venue pp could not be read: ConnectionRefusedError: [Errno 111] refused\n"),
     [f"FAIL: {OBS} could not be read (rc 2): the stream and the recording may still be on"]),
    (subprocess.TimeoutExpired("obs_outputs.py", 100),
     [f"FAIL: {OBS} did not answer in 100 s: the stream and the recording may still be on"]),
], ids=["came-on", "both-on", "out-of-time", "not-read", "no-answer"])
def test_the_read_after_a_grade_fails_what_is_on_or_not_read(tmp_path, obs, lines):
    ports = FakePorts(tmp_path, obs=obs)
    rc, report = _run(tmp_path, ports)
    assert rc == 1 and report["verdict"] == "fail", report
    clean = report["steps"][5]
    assert clean["step"] == "clean-up" and not clean["ok"], clean
    said = [ln for ln in clean["lines"] if OBS in ln]
    assert said == [*lines, f"{OBS}: the scene is back on 'POST'"], "the outputs first, then the scene"
    assert _post_obs(ports)[1] == READ_ONLY


@pytest.mark.parametrize("obs, line", [
    ((1, obs_answer(RECORDING_ON, RECORDING_ON, stopped=["Record"]), ""),
     f"FAIL: {OBS}: the recording was still on: StopRecord sent, it is still on"),
    ((1, obs_answer(STREAM_ON, STREAM_ON, stop_failed={"Stream": "RuntimeError: StopStream failed: code 500"}), ""),
     f"FAIL: {OBS}: the stream was still on: StopStream failed: RuntimeError: StopStream failed: code 500"),
    ((1, obs_answer(STREAM_ON, None, stopped=["Stream"], error="OutOfTime: no answer within 80 s"), ""),
     f"FAIL: {OBS} could not be read after the stop (OutOfTime: no answer within 80 s): the stream and the "
     "recording may still be on"),
    ((2, None, "obs-outputs: OBS of venue pp could not be read: ConnectionRefusedError: [Errno 111] refused\n"),
     f"FAIL: {OBS} could not be read (rc 2): the stream and the recording may still be on"),
    ((0, "not json", ""), f"FAIL: {OBS} could not be read (rc 0): the stream and the recording may still be on"),
    (subprocess.TimeoutExpired("obs_outputs.py", 100),
     f"FAIL: {OBS} did not answer in 100 s: the stream and the recording may still be on"),
], ids=["stays-on", "stop-failed", "out-of-time", "not-read", "not-json", "no-answer"])
def test_the_clean_up_fails_when_an_output_stays_on_or_obs_cannot_be_read(tmp_path, obs, line):
    ports = FakePorts(tmp_path, obs=obs, grade_err=STREAM_STOP_FAILED)  # the grade may have left an output on
    rc, report = _run(tmp_path, ports)
    assert rc == 1 and report["verdict"] == "fail", report
    assert _post_obs(ports)[1] == WITH_STOP
    clean = report["steps"][5]
    assert clean["step"] == "clean-up" and not clean["ok"] and line in clean["lines"], clean
    assert "the lease of pp released" in clean["lines"] and not _lease_dir().exists()


def test_a_stopped_output_that_closes_on_its_own_with_a_failed_stop_is_named_and_ok(tmp_path):
    ports = FakePorts(tmp_path, grade_err=STOP_FAILED, obs=(0, obs_answer(RECORDING_ON, OFF, stop_failed={
        "Record": "RuntimeError: StopRecord failed: code 501"}, off_after={"Record": 3.2}), ""))
    rc, report = _run(tmp_path, ports)
    assert rc == 1 and report["steps"][4]["step"] == "grade" and not report["steps"][4]["ok"], report
    clean = report["steps"][5]
    assert clean["ok"] and _post_obs(ports)[1] == WITH_STOP, clean
    assert (f"{OBS}: the recording was still on: StopRecord failed: RuntimeError: StopRecord failed: code 501; "
            "off after 3.2 s") in clean["lines"]


def test_the_clean_up_leaves_obs_alone_when_the_grade_refused_or_never_ran(tmp_path):
    # refused (exit 2): OBS came on between the runner's read and the drive's check, so the grade started nothing
    ports = FakePorts(tmp_path / "refused", grade=(2, None),
                      grade_err="rig-links-check: refused, the stream PC is already streaming or recording\n")
    rc, report = _run(tmp_path / "refused", ports)
    assert rc == 2 and ports.kinds().count("obs") == 2 and "obs" not in ports.kinds()[ports.kinds().index("grade"):]
    clean = report["steps"][5]
    assert clean["step"] == "clean-up" and clean["ok"], clean
    assert f"{OBS}: not touched: the grade refused (exit 2), so it started nothing" in clean["lines"]
    # never ran: the readiness was not read, or the load failed before it
    for name, kw in (("not-read", {"reads": [OSError("no route")] * 9}),
                     ("no-load", {"start": (1, "", "ERROR: the event load is NOT running\n")})):
        ports = FakePorts(tmp_path / name, **kw)
        _, report = _run(tmp_path / name, ports)
        assert "grade" not in ports.kinds() and ports.kinds().count("obs") == (name == "no-load"), name
        assert not any("OBS" in ln for s in report["steps"] for ln in s["lines"]), report


IGNORING_CHILD = """import signal, sys, time
from pathlib import Path
signal.signal(signal.SIGINT, signal.SIG_IGN)  # a grade that never gets to its finally: SIGKILL after the grace
Path(sys.argv[1]).write_text("started")
time.sleep(60)
"""


def test_a_grade_killed_mid_run_still_gets_the_obs_check(tmp_path, monkeypatch):
    monkeypatch.setattr(rt, "INTERRUPT_GRACE_S", 0.5)
    ports = FakePorts(tmp_path, obs=(0, obs_answer(STREAM_ON, OFF, stopped=["Stream"], off_after={"Stream": 0.4}), ""))
    mark, script = tmp_path / "child.mark", tmp_path / "ignoring_child.py"
    script.write_text(IGNORING_CHILD)
    ports.during_grade = lambda cmd, env, timeout, abort: rt.Ports.run(
        rt.Ports(), [sys.executable, str(script), str(mark)], env, timeout, abort=abort)
    old = signal.signal(signal.SIGTERM, rt._on_term)
    sender = _when(mark, lambda: os.kill(os.getpid(), signal.SIGTERM))
    try:
        rc, report = _run(tmp_path, ports)
    finally:
        sender.join(timeout=30)
        signal.signal(signal.SIGTERM, old)
    assert mark.read_text() == "started", "the child never ran a finally: it was killed"
    assert rc == 2 and [s for s, _ in _steps(report)] == ["prepare", "lease", "readiness", "load", "stopped",
                                                         "clean-up", "load totals"]
    assert ports.kinds()[-3:] == ["obs", "scene-restore", "load-stop"] and _post_obs(ports)[1] == WITH_STOP
    clean = report["steps"][5]
    assert clean["ok"] and f"{OBS}: the stream was still on: stopped (off after 0.4 s)" in clean["lines"], clean
    assert not _lease_dir().exists()


def test_a_lost_lease_reads_obs_but_never_stops_it(tmp_path):
    """The lease is no longer this run's: an output on may be the new holder's (an event may be live)."""
    ports = FakePorts(tmp_path, obs=(1, obs_answer(STREAM_ON, STREAM_ON), ""))
    mark, ports.during_grade = _slow_grade(tmp_path)
    releaser = _when(mark, lambda: _bash_lease('rig_lease_release "$@"', "pp-test-1"))
    venues = rt.store.load_venues()
    report = rt.RigTest(ports, "pp-test-1", "pp", 10, venues["pp"], str(tmp_path / "r.json"), beat_every=0.1).run()
    releaser.join(timeout=30)
    assert report["verdict"] == "error"
    post = [c for c in ports.calls if c[0] == "obs"][2:]
    assert len(post) == 1 and post[0][1] == READ_ONLY, post
    clean = report["steps"][5]
    assert f"FAIL: {OBS}: the stream is on, not stopped: the lease is no longer this run's" in clean["lines"], clean


def test_the_units_stop_timeout_and_the_lease_cover_the_clean_up():
    """A systemctl stop of a test: the running child's SIGINT grace and SIGKILL, then the whole clean-up (the load's
    stop, OBS, the beat, the release, each past its own limit) end before systemd's SIGKILL of the runner."""
    assert rt.OBS_TIMEOUT_S > rt.obs_outputs.DEADLINE_S
    assert rt.STOP_S >= rt.INTERRUPT_GRACE_S + rt.CLEANUP_S
    assert rtr.STOP_GRACE_S >= rt.STOP_S
