"""dcontroller#259 -- the release test that goes to YouTube's test stream as well (`rig-test --kind release --youtube`,
rig/bin/release/broadcast.py), against the stand-ins of release_stands.py: restreamer's session is a `curl` on the stream PC
that takes the token from its stdin alone, OBS streams in the stand-in's JSON file, and the judge of YouTube's video answers
in its shape (the judge itself: rig/tests/youtube/)."""
from __future__ import annotations

import os
import signal
import sys
from pathlib import Path

import pytest

from release_stands import SESSION, STEPS, ReleasePorts, evidence, left, lines, release, rr
from test_rig_test_259 import NO_EVENT, _lease_dir, _steps, rt

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "lease"))
import rig_test_routes as rtr  # noqa: E402
from release import box, broadcast, stream_obs  # noqa: E402  (rig/bin, put on the path by release_stands)

WITH = STEPS[:STEPS.index("tones")] + ["YouTube"] + STEPS[STEPS.index("tones"):-1] + ["video", "recording"]


@pytest.fixture
def ports(tmp_path, monkeypatch):
    return ReleasePorts(tmp_path, monkeypatch)


def _while_live(ports, do, after=60.0):
    """DO() once, when OBS has streamed for AFTER seconds."""
    done = []

    def at(what):
        if not done and isinstance(what, float) and ports.streamed_at is not None and what > ports.streamed_at + after:
            done.append(1)
            do()
    ports.at = at


def test_a_good_run_is_live_before_it_records_and_judges_what_a_viewer_gets(ports, tmp_path):
    held = []

    def at(what):
        if "youtube_leg_verdict" in str(what):
            held.append(_lease_dir().exists())
    ports.at = at
    rc, report = release(ports, tmp_path, "--youtube")
    assert rc == 0 and report["verdict"] == "pass" and report["youtube"] is True, report
    assert _steps(report) == [(s, True) for s in WITH]
    assert left(ports) == {} and not _lease_dir().exists() and evidence() == set()
    assert ports.recorded_at - ports.streamed_at >= broadcast.PREROLL_S, "YouTube shifts the sound in its first minutes"
    assert [m for m, _ in ports.asked()] == ["POST", "GET", "GET", "POST", "GET", "GET"] and ports.asked()[3][1] == "/s-1/stop"
    assert held == [False], "the video needs no rig: the lease is let go before"
    [cmd] = [c[1] for c in ports.calls if c[0] == "viewer"]
    assert "--vod=-video1" in cmd, "one word: an id may begin with a dash"
    assert cmd[:3] == ["nice", "-n", "5"] and cmd[cmd.index("--workers") + 1] == "4"
    names = [cmd[i + 1] for i, c in enumerate(cmd) if c == "--windows"]
    assert len(names) == 8 and names[0].startswith("w01-CAM1:") and names[1].startswith("w02-CAM4:")
    began, first = float(cmd[cmd.index("--recording") + 1].rsplit("@", 1)[1]), float(names[0].split(":")[1])
    sent, ended = float(cmd[cmd.index("--publish") + 1]), float(cmd[cmd.index("--unpublish") + 1])
    assert sent + broadcast.PREROLL_S <= began < first and float(names[-1].split(":")[2]) < ended
    assert "w01-CAM1: 0 pictures twice, 0 missing; sound shifted 0 times, unlike the recording 0 times, silent 0 times; " \
           "picture minus sound +12 ms against the recording" in lines(report, "video")
    assert not any("YouTube" in ln for ln in lines(report, "decode"))
    # the sound of the program is asked for before the first picture goes out, and all the time after it
    order = [c[0] for c in ports.calls]
    assert order.index("guard") < order.index("obs-send") and order.count("guard") > broadcast.PREROLL_S / 20


def test_without_the_option_nothing_goes_to_youtube(ports, tmp_path):
    rc, report = release(ports, tmp_path)
    assert rc == 0 and "youtube" not in report and ports.asked() == [] and ports.streamed_at is None
    assert not any(c[0] in ("guard", "viewer") for c in ports.calls)


def test_a_sound_that_is_not_this_tests_keeps_the_program_off_youtube(ports, tmp_path):
    ports.heard = (1, "program-audio verdict=FOREIGN rms=-12.0 reason=a song")
    rc, report = release(ports, tmp_path, "--youtube")
    assert rc == 2 and report["verdict"] == "error" and ports.asked() == [] and ports.streamed_at is None
    assert "not this test's alone, and it goes to YouTube: program-audio verdict=FOREIGN" in lines(report, "YouTube")[0]
    assert left(ports) == {}


def test_a_sound_that_comes_while_it_is_live_ends_the_stream_at_once(ports, tmp_path):
    def song():
        ports.heard = (1, "program-audio verdict=FOREIGN rms=-12.0 reason=a song")
    _while_live(ports, song)
    rc, report = release(ports, tmp_path, "--youtube")
    assert rc == 2 and left(ports) == {} and ports.asked()[-1] == ("POST", "/s-1/stop")
    assert ports.recorded_at is None and "reason=a song" in lines(report, "YouTube")[0]
    clean = lines(report, "clean-up")
    first = next(ln for ln in clean if "stream" in ln)
    assert "the stream is ended" in first, clean


def test_the_sound_and_an_event_are_asked_for_all_the_time_it_streams(ports, tmp_path):
    """The event load takes minutes to start, in one command: nothing is asked meanwhile."""
    asked = []

    def at(what):
        if "rig-test-load.sh start" in str(what):
            ports.clock += 200
        if str(broadcast.GUARD) in str(what) and ports.streamed_at is not None:
            asked.append(ports.clock)
    ports.at = at
    rc, report = release(ports, tmp_path, "--youtube")
    assert rc == 0, report
    assert max(b - a for a, b in zip([ports.streamed_at, *asked], asked)) < 30


def test_an_event_that_is_live_before_the_stream_begins_keeps_obs_off(ports, tmp_path):
    def at(what):
        if "rig-test-load.sh start" in str(what):
            ports.event[:] = [dict(NO_EVENT, event_live=True)]
    ports.at = at
    rc, report = release(ports, tmp_path, "--youtube")
    assert rc == 2 and ports.streamed_at is None and ports.asked() == [] and left(ports) == {}
    assert lines(report, "YouTube")[0].endswith("has an event live: the test's stream would go out: the broadcast did not start")


def test_an_obs_that_connected_again_is_stopped_all_the_same(ports, tmp_path):
    """Its time begins anew then (libobs, obs_output_begin_data_capture)."""
    def again():
        ports.streamed_at = ports.clock
    _while_live(ports, again, after=300.0)
    rc, report = release(ports, tmp_path, "--youtube")
    assert rc == 0 and left(ports) == {}, report
    assert any("which began anew" in ln for ln in lines(report, "cuts")), report


def test_a_stream_that_may_still_run_keeps_the_scene_of_the_test(ports, tmp_path):
    """The operator's scene carries the hall's sound. Whether the younger stream is an event's is not known here."""
    def again():
        ports.streamed_at = ports.clock
        ports.event[:] = [{}]
    _while_live(ports, again, after=300.0)
    rc, report = release(ports, tmp_path, "--youtube")
    assert rc == 2 and ports.obs_now()["streaming"] and "scene-restore" not in [c[0] for c in ports.calls]
    clean = lines(report, "clean-up")
    assert any(ln.startswith("FAIL") and "it may still stream to YouTube" in ln for ln in clean), clean
    assert any(ln.startswith("FAIL") and "the scene is not put back" in ln and "'POST'" in ln for ln in clean), clean


def test_an_events_own_stream_is_left_on_with_the_scene_put_back(ports, tmp_path):
    def event():
        ports.streamed_at = ports.clock
        ports.event[:] = [dict(NO_EVENT, event_live=True)]
    _while_live(ports, event, after=300.0)
    rc, report = release(ports, tmp_path, "--youtube")
    assert rc == 2 and ports.obs_now()["streaming"] and "scene-restore" in [c[0] for c in ports.calls]


class LateObs:
    """An OBS whose stream begins SLOW seconds after it was asked for (None = never), by its own clock."""

    def __init__(self, monkeypatch, slow):
        self.now, self.slow, self.began, self.told = 1000.0, slow, None, []
        clock = type("Clock", (), {"monotonic": lambda: self.now, "time": lambda: self.now, "sleep": self.sleep})
        monkeypatch.setattr(stream_obs, "time", clock)

    def sleep(self, secs):
        self.now += secs

    def ask(self, request, data=None):
        self.told.append(request)
        if request == "StartStream":
            self.began = self.now + self.slow if self.slow is not None else None
        elif request == "StopStream":
            assert self.on(), "OBS refuses it before the stream is on"
            self.began = None
        elif request == "GetStreamServiceSettings":
            return {"streamServiceSettings": {"server": "rtmp://127.0.0.1:1234/live"}}
        return {"outputActive": self.on(), "outputDuration": (self.now - self.began) * 1000 if self.on() else 0}

    def on(self):
        return self.began is not None and self.now >= self.began


def test_a_stream_that_comes_late_is_ended_too(monkeypatch, tmp_path):
    obs, state = LateObs(monkeypatch, slow=stream_obs.SENDS_S + 8), tmp_path / "sent"
    with pytest.raises(stream_obs.NotDone):
        stream_obs.send(obs, state)
    said, ended = stream_obs.quiet(obs, state, obs.now - 1000)
    assert said == "the stream is ended" and ended is not None
    obs.now += 600
    assert not obs.on()


@pytest.mark.parametrize("slow", [22, 29])
def test_a_stop_right_after_obs_was_asked_waits_as_long_for_the_stream(monkeypatch, tmp_path, slow):
    """The runner is stopped in the middle of `send`; OBS gives up a connect after 30 s."""
    obs, state = LateObs(monkeypatch, slow), tmp_path / "sent"
    state.touch()
    obs.ask("StartStream")
    obs.now += 1
    assert stream_obs.quiet(obs, state, 1.0)[0] == "the stream is ended"


def test_a_stream_that_began_anew_is_said(monkeypatch, tmp_path):
    obs, state = LateObs(monkeypatch, slow=1), tmp_path / "sent"
    stream_obs.send(obs, state)
    obs.began = obs.now + 300
    obs.now += 312
    said, _ = stream_obs.quiet(obs, state, 313.0, no_event=True)
    assert said == "the stream is ended, which began anew 12 s before"


@pytest.mark.parametrize("slow, within", [(None, stream_obs.SENDS_S + 1), (1, 1)])
def test_a_stream_that_never_came_is_waited_for_and_one_that_ended_is_not(monkeypatch, tmp_path, slow, within):
    obs, state = LateObs(monkeypatch, slow), tmp_path / "sent"
    if slow is None:
        with pytest.raises(stream_obs.NotDone):
            stream_obs.send(obs, state)
    else:
        stream_obs.send(obs, state)
        obs.began = None
    t0 = obs.now
    assert stream_obs.quiet(obs, state, obs.now - 1000)[1] is None
    assert obs.now - t0 <= within and "StopStream" not in obs.told
    assert stream_obs.DEADLINE_S["quiet"] >= 2 * stream_obs.SENDS_S, "it waits, and OBS takes its time to end"


def test_a_stop_while_it_is_live_puts_everything_back(ports, tmp_path):
    _while_live(ports, lambda: os.kill(os.getpid(), signal.SIGTERM))
    old = signal.signal(signal.SIGTERM, rt._on_term)
    try:
        rc, report = release(ports, tmp_path, "--youtube")
    finally:
        signal.signal(signal.SIGTERM, old)
    assert rc == 2 and left(ports) == {} and ports.asked()[-1] == ("POST", "/s-1/stop") and not _lease_dir().exists()
    assert "stopped" in [s["step"] for s in report["steps"]]


@pytest.mark.parametrize("answers, words", [
    (('409 {"error": "busy", "holder": {"requester": "restreamer CI", "session_id": "s-9"}}',),
     "no broadcast for this test: HTTP 409 (busy, restreamer CI has its session s-9)"),
    (('503 {"error": "not_provisioned", "detail": "no oauth file"}',), "HTTP 503 (not_provisioned, no oauth file)"),
    (('503 {"error": "starting_up"}',), "it still starts itself after 60 s"),
    ((SESSION[0], '200 {"state": "failed", "reason": "no quota"}'), "the broadcast is failed: no quota"),
])
def test_a_broadcast_that_does_not_come_ends_the_test_before_it_records(ports, tmp_path, answers, words):
    ports.session(*answers)
    rc, report = release(ports, tmp_path, "--youtube")
    assert rc == 2 and words in " ".join(lines(report, "YouTube")) and ports.recorded_at is None and left(ports) == {}


HOLDS = '200 {"reconciled": true, "holder": {"session_id": "s-7", "requester": "%s"}}'


@pytest.mark.parametrize("answers, asked, words", [
    (("lost", HOLDS % "dcontroller rig-test pp-test-1", "202 {}"), [("GET", "/status"), ("POST", "/s-7/stop")], "the broadcast is told to end"),
    (("lost", HOLDS % "restreamer CI"), [("GET", "/status")], "no broadcast was made"),
    (("lost", '200 {"reconciled": true, "holder": null}'), [("GET", "/status")], "no broadcast was made"),
    (("lost", "lost"), [("GET", "/status")] * 2, "the broadcast on YouTube may still be open"),
])
def test_a_session_whose_answer_was_lost_is_looked_for_and_ended(ports, tmp_path, answers, asked, words):
    ports.session(*answers)
    rc, report = release(ports, tmp_path, "--youtube")
    assert rc == 2 and left(ports) == {} and ports.asked()[1:] == asked
    assert any(words in ln for ln in lines(report, "clean-up")), report


def test_an_obs_that_streams_somewhere_else_is_never_started(ports, tmp_path):
    ports.stream(server="rtmp://a.rtmp.youtube.com/live2")
    rc, report = release(ports, tmp_path, "--youtube")
    assert rc == 2 and ports.streamed_at is None and left(ports) == {}
    assert "nothing is sent" in lines(report, "YouTube")[0] and "k3y" not in str(report)
    assert ports.asked()[-1] == ("POST", "/s-1/stop")


def test_a_broadcast_that_does_not_go_live_in_time_ends_the_test(ports, tmp_path):
    ports.session(SESSION[0], '200 {"state": "starting"}')
    rc, report = release(ports, tmp_path, "--youtube")
    assert rc == 2 and lines(report, "YouTube") == ["the broadcast is not live after 420 s"]
    assert not ports.obs_now()["streaming"]


def test_a_broadcast_that_does_not_end_is_named_and_the_rig_is_put_back(ports, tmp_path):
    ports.session(SESSION[0], SESSION[2], '500 {"error": "boom"}')
    rc, report = release(ports, tmp_path, "--youtube")
    assert rc == 2 and left(ports) == {} and not _lease_dir().exists()
    assert any(ln.startswith("FAIL") and "the broadcast on YouTube may still be open" in ln and "HTTP 500 (boom)" in ln
               for ln in lines(report, "clean-up")), report


@pytest.mark.parametrize("watched, words", [
    ({"overall": "FAIL", "reasons": ["w03-cam6: 4 pictures of the recording are not in the video"], "windows": None},
     "FAIL: w03-cam6: 4 pictures of the recording are not in the video"),
    ({"overall": "UNKNOWN", "reasons": [], "windows": []}, "FAIL: YouTube's video: not measured: UNKNOWN, 0 of 8 windows"),
    ({"overall": "PASS", "reasons": [], "windows": []}, "FAIL: YouTube's video: not measured: PASS, 0 of 8 windows"),
])
def test_a_video_that_is_not_what_was_sent_fails_the_run_by_its_reason(ports, tmp_path, watched, words):
    ports.watched = watched
    rc, report = release(ports, tmp_path, "--youtube")
    assert rc == 1 and report["verdict"] == "fail" and lines(report, "video")[0] == words
    assert dict(_steps(report))["picture"] is True, "what was recorded is judged all the same"
    kept = {p for p in evidence() if "youtube" in p}
    assert kept == {"pp-test-1/youtube.json", "pp-test-1/youtube-leg-verdict.log"}, "no video stays on this machine"


def test_a_video_that_never_comes_is_an_error_after_everything_else_is_judged(ports, tmp_path):
    ports.session(*SESSION[:4], '200 {"state": "processing"}')
    rc, report = release(ports, tmp_path, "--youtube")
    assert rc == 2 and lines(report, "video") == ["YouTube made no video of it in 30 min"]
    assert dict(_steps(report))["sound"] is True and left(ports) == {}


def test_the_token_never_leaves_the_stream_pc():
    script = broadcast.ask_script("POST", body={"requester": "it's me"})
    assert "Bearer" in script and "curl -sS" in script and "-K -" in script and "api-token" in script
    assert broadcast.answer('{"state": "ready"}\n200\n') == (200, {"state": "ready"})
    with pytest.raises(box.NoAnswer):
        broadcast.answer("curl: (7) Failed to connect")


def test_only_a_release_test_goes_to_youtube(tmp_path, capsys):
    assert rt.main(["--venue", "snv", "--kind", "check", "--youtube", "--out", str(tmp_path / "r.json"), "--id", "snv-1"]) == 2
    assert "only a release test goes to YouTube" in (tmp_path / "r.json").read_text()


def test_the_server_takes_the_option_for_a_release_test_alone():
    cmd = rtr.runner_command("snv-1", "snv", "release", 0, "/r/snv-1.json", {}, youtube=True)
    assert "--youtube" in cmd and "--youtube" not in rtr.runner_command("snv-1", "snv", "release", 0, "/r/snv-1.json", {})
    assert rtr.RELEASE_MAX_S >= rr.MAX_S and rr.hold_s(3, True) - rr.hold_s(3) >= broadcast.PREROLL_S + broadcast.READY_S
