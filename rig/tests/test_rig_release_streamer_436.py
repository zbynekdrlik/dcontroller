"""dcontroller#436 -- the release test where streamer has the stream PC: the six commands of rig/bin/release/stream_obs.py in
its words (stream_streamer.py), run for real against its stand-in (streamer_stand.py), and whole runs with it."""
from __future__ import annotations

import json
import time
from pathlib import Path

import pytest

from release_stands import STEPS, ReleasePorts, left, lines, release, rr, rt
from streamer_stand import FILE, Stand
from test_rig_release_259 import _in_the_cuts
from test_rig_streamer_434 import NAME, PC, _on, _script, obs, scripts, streamer  # noqa: F401  (the fixtures)
from test_rig_test_259 import NO_EVENT, _steps

from release import outcome, stream_streamer  # noqa: E402, I001  (rig/bin, put on the path by release_stands)

ON_AIR = {"program": "test", "preview": "post"}


@pytest.fixture
def do(scripts, tmp_path):  # noqa: F811
    """One command as the release test runs it -> (exit code, its answer, or its words on stderr)."""
    def run(what, *more, of=("--of", "streamer")):
        r = _script(scripts, rr.STREAM_OBS, what, "--state", str(tmp_path / "state"), *of, *more)
        return r.returncode, json.loads(r.stdout) if r.stdout else r.stderr.strip()
    run.state = tmp_path / "state"
    return run


@pytest.fixture
def program(streamer):  # noqa: F811
    """-> (the stand-in, what the commands are called with here, where their limits can be short)."""
    stand = streamer(**ON_AIR)
    return stand, rt.streamer.Streamer(PC)


# --- the marker --------------------------------------------------------------------------------------------

def test_the_marker_is_there_with_test_and_is_never_switched(streamer, do):  # noqa: F811
    stand = streamer(**ON_AIR)
    assert do("burn") == (0, {"said": "TEST has the marker in each picture", "path": None, "at": None})
    assert do("unburn")[1]["said"] == "the marker goes with TEST"
    assert stand.asked == []


def test_the_program_is_found_when_nobody_names_it(streamer, do):  # noqa: F811
    streamer(**ON_AIR)
    assert do("burn", of=())[1]["said"] == "TEST has the marker in each picture"


def test_without_test_on_the_air_there_is_no_marker(streamer, do):  # noqa: F811
    streamer(program="pre", preview="test")
    assert do("burn") == (2, "stream-obs: 'pre' is on the air, and only TEST has the marker")


def test_a_streamer_that_is_too_old_for_this_test_is_said(streamer, do):  # noqa: F811
    streamer(**ON_AIR, version="0.8.0", broadcast={"on": False, "state": "off"})
    assert do("burn") == (2, "stream-obs: streamer 0.8.0 does not say where it sends: this test needs 0.9.0 or a newer one")


# --- the recording -----------------------------------------------------------------------------------------

def test_the_recording_is_the_file_that_was_closed_last(streamer, do):  # noqa: F811
    stand = streamer(**ON_AIR)
    stand.state["recording"]["finished"], stand.closing = "/recordings/2026-12-29 09-00-00.mkv", 5
    before = time.time()
    rc, said = do("record")
    assert rc == 0 and said["said"] == "streamer records" and before < said["at"] < time.time()
    assert do("stop", "--ran", "1") == (0, {"said": "the recording is stopped", "path": FILE, "at": None})
    assert stand.asked == [("recording", {"on": True}), ("recording", {"on": False})] and stand.clients == {"dcontroller"}


def test_the_recording_began_when_it_first_wrote_not_when_it_was_asked_for(program, tmp_path, monkeypatch):
    """A file begins with a key picture, up to 2 s after the command."""
    stand, there = program
    stand.starts["recording"] = "starting"
    reads = []

    def state():
        reads.append(1)
        if len(reads) == 8:
            stand.state["recording"].update(state="writing", file="a.mkv")
        return stand._said()
    monkeypatch.setattr(there, "state", state)
    t0 = time.time()
    _, at = stream_streamer.record(there, tmp_path / "state")
    assert at - t0 > 5 * stream_streamer.READ_EVERY_S


@pytest.mark.parametrize("command, output", [("record", "recording"), ("send", "broadcast")])
def test_what_runs_already_is_somebody_elses(streamer, do, command, output):  # noqa: F811
    stand = streamer(**ON_AIR)
    stand.switch(output, True, "page")
    rc, why = do(command)
    assert rc == 2 and why == f"stream-obs: streamer {'records' if output == 'recording' else 'broadcasts'} already"
    assert stand.asked == [] and not do.state.exists()


@pytest.mark.parametrize("command, output", [("record", "recording"), ("send", "broadcast")])
def test_a_begin_that_streamer_refuses_changed_nothing(streamer, do, command, output):  # noqa: F811
    stand = streamer(program="pro", preview="post")
    assert do(command) == (2, f"stream-obs: streamer refused the {output}: this client is a tool")
    assert stand.state[output]["on"] is False


def test_a_recording_that_writes_nothing_is_not_done_and_is_ended(program, tmp_path, monkeypatch):
    stand, there = program
    stand.starts["recording"] = "failed"
    monkeypatch.setattr(stream_streamer, "WRITES_S", 0.3)
    with pytest.raises(outcome.NotDone, match=r"^streamer was asked to record and writes no file in 0.3 s$"):
        stream_streamer.record(there, tmp_path / "state")
    assert stream_streamer.stop(there, tmp_path / "state", 0.5) == ("the recording is stopped, streamer wrote no file then", None)
    assert stand.state["recording"]["on"] is False


def test_a_begin_whose_answer_was_lost_is_ended(streamer, do):  # noqa: F811
    stand = streamer(**ON_AIR)
    stand.breaks = 503
    assert do("record")[0] == 1 and stand.state["recording"]["on"] is True
    stand.breaks = None
    assert do("stop", "--ran", "1")[1] == {"said": "the recording is stopped", "path": FILE, "at": None}


def test_a_recording_in_two_files_is_none_to_judge(streamer, do):  # noqa: F811
    """Its disk failed for a moment, or the program that writes was started anew: streamer goes on in a new file."""
    stand = streamer(**ON_AIR)
    do("record")
    stand.file = "/recordings/2026-12-30 01-25-00.mkv"
    stand.state["recording"]["file"] = "2026-12-30 01-25-00.mkv"
    assert do("stop", "--ran", "1") == (0, {
        "said": "the recording is stopped, it broke off: '2026-12-30 01-21-40.mkv' and '2026-12-30 01-25-00.mkv'", "path": None,
        "at": None})
    assert stand.state["recording"]["on"] is False


# --- the broadcast -----------------------------------------------------------------------------------------

def test_it_sends_to_restreamer_on_its_own_pc_and_ends(streamer, do):  # noqa: F811
    stand = streamer(**ON_AIR)
    before = time.time()
    rc, said = do("send")
    assert rc == 0 and said["said"] == "streamer sends to restreamer" and before < said["at"] < time.time()
    rc, said = do("quiet", "--ran", "1", "--no-event")
    assert rc == 0 and said["said"] == "the broadcast is ended" and before < said["at"] < time.time()
    assert stand.asked == [("broadcast", {"on": True}), ("broadcast", {"on": False})]


@pytest.mark.parametrize("to", ["10.77.9.204:1234", "127.0.0.10:1234", None])
def test_it_sends_nowhere_else(streamer, do, to):  # noqa: F811
    stand = streamer(**ON_AIR)
    stand.state["broadcast"]["to"] = to
    assert do("send") == (2, "stream-obs: streamer does not send to restreamer on its own PC: nothing is sent")
    assert stand.asked == [] and not do.state.exists()


def test_a_broadcast_that_does_not_go_out_is_not_done_and_is_ended(program, tmp_path, monkeypatch):
    stand, there = program
    stand.starts["broadcast"] = "connecting"
    monkeypatch.setattr(stream_streamer, "LIVE_S", 0.3)
    with pytest.raises(outcome.NotDone, match=r"^streamer was asked to broadcast and is not live in 0.3 s$"):
        stream_streamer.send(there, tmp_path / "state")
    assert stream_streamer.quiet(there, tmp_path / "state", 0.5)[0] == "the broadcast is ended"
    assert stand.state["broadcast"]["on"] is False


def test_an_outage_is_no_end_and_no_new_begin(streamer, do):  # noqa: F811
    stand = streamer(**ON_AIR)
    do("send")
    stand.state["broadcast"]["state"] = "retrying"
    assert do("quiet", "--ran", "1")[1]["said"] == "the broadcast is ended" and stand.state["broadcast"]["on"] is False


# --- whose it is ------------------------------------------------------------------------------------------

ENDS = [("record", "stop", "recording"), ("send", "quiet", "broadcast")]


@pytest.mark.parametrize("begin, end, output", ENDS)
def test_only_what_this_test_began_is_ended(streamer, do, begin, end, output):  # noqa: F811
    stand, does = streamer(**ON_AIR), {"stop": "records", "quiet": "broadcasts"}[end]
    assert do(end, "--ran", "1")[1] == {"said": f"streamer was not asked to {begin if end == 'stop' else 'broadcast'}", "path": None,
                                        "at": None}
    do(begin)
    stand.switch(output, False, "page")
    assert do(end, "--ran", "1")[1] == {"said": f"streamer did not {does[:-1]} any more", "path": None, "at": None}
    stand.switch(output, True, "page")
    assert do(end, "--ran", "1") == (1, {"said": f"streamer {does} for page, not for this test: left on", "path": None, "at": None})
    stand.switch(output, True, "dcontroller")  # another run of ours, or somebody's rig test
    stand.state[output]["sinceMs"] -= 60_000
    rc, said = do(end, "--ran", "1")
    assert rc == 1 and said["said"].endswith("not since this test asked for it 1 s ago: left on, check who started it")
    assert stand.state[output]["on"] is True and [a for a in stand.asked if a[1] == {"on": False}] == []


@pytest.mark.parametrize("begin, end, output", ENDS)
def test_an_end_that_streamer_refuses_is_named(streamer, do, begin, end, output):  # noqa: F811
    """A person put PRO on the air meanwhile: what runs is that person's now."""
    stand = streamer(**ON_AIR)
    do(begin)
    stand.state.update(program="pro", preview="test")
    assert do(end, "--ran", "1") == (1, {"said": f"streamer refused to end the {output}: this client is a tool", "path": None,
                                         "at": None})


# --- whole runs -------------------------------------------------------------------------------------------

@pytest.fixture
def ports(tmp_path, monkeypatch, streamer):  # noqa: F811
    p = ReleasePorts(tmp_path, monkeypatch)
    p.has_streamer(streamer(program="post", preview="pre"))
    return p


def test_a_good_run_passes_and_leaves_streamer_as_it_found_it(ports, tmp_path):
    rc, report = release(ports, tmp_path)
    assert rc == 0 and report["verdict"] == "pass", report
    assert _steps(report) == [(s, True) for s in STEPS]
    assert left(ports) == {} and _on(ports.stand) == ("post", "pre")
    said = [ln for step in report["steps"] for ln in step["lines"]]
    assert "stream: dsync 1.35.29, streamer 0.9.0" in lines(report, "versions")
    assert f"{NAME}: TEST has the marker in each picture" in lines(report, "set-up")
    assert f"{NAME}: the marker goes with TEST" in lines(report, "clean-up")
    assert not any("OBS" in ln for ln in said), said
    asked = [c[1] for c in ports.calls if c[0].startswith("obs-")]
    assert asked and all(cmd[cmd.index("--of") + 1] == "streamer" for cmd in asked)
    [copied] = [c[1] for c in ports.calls if c[0] == "scp-stream"]
    assert copied[-2].endswith(ports.stand.state["recording"]["finished"]) and Path(copied[-1]).name == "stream.mkv"


def test_a_good_run_with_youtube_sends_and_ends_its_broadcast(ports, tmp_path):
    rc, report = release(ports, tmp_path, "--youtube")
    assert rc == 0 and report["verdict"] == "pass", report
    assert left(ports) == {} and _on(ports.stand) == ("post", "pre")
    assert [a for a in ports.stand.asked if a[0] in ("broadcast", "recording")] == [
        ("broadcast", {"on": True}), ("recording", {"on": True}), ("recording", {"on": False}), ("broadcast", {"on": False})]


def test_an_event_in_the_cuts_ends_the_test_and_everything_goes_back(ports, tmp_path):
    _in_the_cuts(ports, lambda: ports.event.__setitem__(slice(None), [dict(NO_EVENT, event_live=True)]))
    rc, report = release(ports, tmp_path)
    assert rc == 2 and lines(report, "cuts") == ["restreamer on the stream PC: an event went live: the test ends"]
    assert left(ports) == {} and _on(ports.stand) == ("post", "pre")
    assert f"{NAME}: the recording is stopped ({ports.stream_file})" in lines(report, "clean-up")


def test_a_streamer_that_cannot_do_this_test_ends_it_before_anything_is_recorded(ports, tmp_path):
    del ports.stand.state["broadcast"]["to"]
    rc, report = release(ports, tmp_path)
    assert rc == 2 and lines(report, "set-up")[0].startswith(f"{NAME}: stream-obs: streamer 0.9.0 does not say where it sends")
    assert left(ports) == {} and _on(ports.stand) == ("post", "pre")


def test_an_operators_recording_ends_the_test_and_stays(ports, tmp_path):
    done = []

    def at(what):
        if "stream_obs.py record" in str(what) and not done:
            done.append(ports.stand.switch("recording", True, "page"))
    ports.at = at
    rc, report = release(ports, tmp_path)
    assert rc == 2 and lines(report, "cuts") == [f"{NAME}: stream-obs: streamer records already"]
    assert left(ports) == {"stream PC records": True} and f"{NAME}: streamer was not asked to record" in lines(report, "clean-up")


def test_an_obs_is_asked_by_its_name_too(tmp_path, monkeypatch):
    ports = ReleasePorts(tmp_path, monkeypatch)
    assert release(ports, tmp_path)[0] == 0
    asked = [c[1] for c in ports.calls if c[0].startswith("obs-")]
    assert asked and all(cmd[cmd.index("--of") + 1] == "obs" for cmd in asked)


def test_the_stand_in_answers_as_streamers_simulator(streamer):  # noqa: F811
    """Its 0.9.0, 30.12.2026: the state while it records, and after it."""
    stand = streamer(**ON_AIR)
    there = rt.streamer.Streamer(PC)
    there.command("recording", on=True)
    now = there.state()["recording"]
    assert set(now) == {"on", "by", "sinceMs", "state", "file", "fitsHours"} and now["state"] == "writing"
    there.command("recording", on=False)
    assert there.state()["recording"] == {"on": False, "by": "dcontroller", "state": "off", "fitsHours": 40, "finished": FILE}
    assert isinstance(stand, Stand)
