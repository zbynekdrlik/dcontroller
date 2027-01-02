"""dcontroller#437 -- the release test holds the sets its tones go through (docs/work-locks.md): work in master Live broke
them for 3 ms on 29.12.2026 and the test was red without a fault of any product. Against the stand-ins of release_stands.py,
whose dcontroller gives and takes the locks by the contract."""
from __future__ import annotations

import json
import os
import signal
import threading
import time
from http.server import HTTPServer
from urllib.error import URLError

import pytest

from release_stands import STEPS, ReleasePorts, evidence, left, lines, release, rr
from test_program_audio_tones_1659 import hole, track
from test_rig_release_259 import _Answers, _in_the_cuts
from test_rig_test_259 import _lease_dir, _steps, rt

TAKEN = ["Master Ableton is held by sound engineer: fohmixer tablet"]


@pytest.fixture
def ports(tmp_path, monkeypatch):
    return ReleasePorts(tmp_path, monkeypatch)


class _Gives(_Answers):
    """A dcontroller that takes sets back."""
    got, given = [], True

    def do_POST(self):  # noqa: N802
        self.got.append((self.path, json.loads(self.rfile.read(int(self.headers["Content-Length"])))))
        self.send_response(200)
        self.end_headers()
        self.wfile.write(json.dumps({"given": self.given}).encode())


def _order(ports):
    return [c[1] if c[0] in ("vsw", "sets") else c[0] for c in ports.calls]


def test_the_sets_are_this_tests_from_the_lease_until_the_tones_are_off(ports, tmp_path):
    seen = []

    def at(what):
        if isinstance(what, float) and (ports.box / "run" / "rig-pilot-tones").exists():
            seen.append(ports.sets.program["master-live"]["who"])
    ports.at = at
    rc, report = release(ports, tmp_path)
    assert rc == 0 and _steps(report) == [(s, True) for s in STEPS]
    [(_, take), (_, give)] = ports.sets.told
    assert take["locks"] == ["master-live"] and take["who"] == "zbynekdrlik/dcontroller" and give == {"lease": "l-1"}
    assert take["minutes"] * 60 >= rr.hold_s(4) > (take["minutes"] - 1) * 60, "as long as the lease"
    assert lines(report, "locks")[0].startswith("master-live taken, held until 2026-")
    assert "master-live given back" in lines(report, "clean-up")
    assert set(seen) == {"zbynekdrlik/dcontroller"} and len(seen) > 400
    assert ports.sets.sounding == [False], "given back when the tones are off"
    order = _order(ports)
    assert order.index("take") < order.index("obs-burn") and order.index("give") < order.index("load-stop")
    assert left(ports) == {} and evidence() == set(), "nor is its lease left on this machine's disk"


def test_the_lease_of_the_sets_lies_on_the_disk_while_they_are_held(ports, tmp_path):
    found = []

    def look():
        path = rr.decode.root() / "pp-test-1" / "lock-lease"
        found.append(path.read_text())
    _in_the_cuts(ports, look)
    release(ports, tmp_path)
    [held] = map(json.loads, found)
    assert held["lease"] == "l-1" and held["locks"] == ["master-live"] and held["until"] > ports.sets.now()


@pytest.mark.parametrize("whose", ["person", "program", "own", "event"])
def test_a_set_that_is_somebody_elses_costs_nobody_the_rig(ports, tmp_path, whose):
    if whose == "person":
        ports.sets.press()
    elif whose == "event":
        ports.sets.event_in = 1500
    else:
        ports.sets.work("zbynekdrlik/dasio" if whose == "program" else "zbynekdrlik/dcontroller")
    rc, report = release(ports, tmp_path)
    assert rc == 2 and report["verdict"] == "error", "nothing was measured"
    assert _steps(report) == [("mode", True), ("prepare", True), ("lease", True), ("locks", False), ("clean-up", True)]
    said = {"person": TAKEN[0], "event": "an event begins in 25 min"}.get(whose, "Master Ableton is held by zbynekdrlik/")
    assert lines(report, "locks")[0].startswith(f"not free: {said}")
    assert rt.store.rig_was_held(report), "so who asked for the test asks again"
    assert ports.vsw.told == [] and not [c for c in ports.calls if c[0].startswith(("obs-", "load", "scene"))]
    assert not _lease_dir().exists() and left(ports) == {} and evidence() == set()


def test_a_dcontroller_that_does_not_answer_gives_no_set(ports, tmp_path):
    ports.sets.down = True
    rc, report = release(ports, tmp_path)
    assert rc == 2 and lines(report, "locks") == ["master-live: not taken for this test: OSError: timed out"]
    assert not rt.store.rig_was_held(report) and ports.vsw.told == [] and not _lease_dir().exists()


def _worked_after(ports):
    del ports.sets.program["master-live"]
    ports.sets.work("zbynekdrlik/dasio")


@pytest.mark.parametrize("take, says", [
    (lambda ports: ports.sets.press(), TAKEN[0]),
    (_worked_after, "Master Ableton is held by zbynekdrlik/dasio: driver 1.0.23, until 2026-"),
    (lambda ports: ports.sets.program["master-live"].update(until=ports.sets.program["master-live"]["until"] + 5),
     "Master Ableton is held by zbynekdrlik/dcontroller: "),  # another run of this project has another end
    (lambda ports: ports.sets.program.clear(), "Master Ableton: this test's hold is over"),
])
def test_a_set_taken_while_it_records_ends_the_test_as_not_measured(ports, tmp_path, take, says):
    began = []

    def taken():
        began.append(ports.clock)
        take(ports)
    _in_the_cuts(ports, taken)
    rc, report = release(ports, tmp_path)
    assert rc == 2 and report["verdict"] == "error"
    assert _steps(report)[-4:] == [("tones", True), ("cuts", False), ("clean-up", True), ("load totals", True)], "nothing is judged"
    [line] = lines(report, "cuts")
    assert line.startswith(says) and line.endswith(": its sound may break, so it is not measured and the test ends")
    assert not rt.store.rig_was_held(report)
    assert ports.sets.told[-1] == ("give", {"lease": "l-1"}) and ports.sets.sounding == [False] and not _lease_dir().exists()
    ports.sets.program.clear()  # what the others have is theirs
    assert left(ports) == {}


def test_a_person_who_takes_the_set_waits_a_few_seconds_for_the_test_to_end(ports, tmp_path):
    began, off = [], []
    _in_the_cuts(ports, lambda: (began.append(ports.clock), ports.sets.press()))
    post = ports.sets.post
    ports.sets.post = lambda what, body: (off.append(ports.clock) if what == "give" else None, post(what, body))[1]
    release(ports, tmp_path)
    assert 0 < off[0] - began[0] < 30, "the look every 5 s, and what lies over the picture and the tones off"


def test_a_set_taken_while_the_recording_is_being_stopped_makes_no_fault_of_the_sound(ports, tmp_path):
    """The stream PC records until it is told to stop, seconds after the last window, and all of that is judged."""
    ports.sound = [track(6.0, edit=hole(5.9, 144))] * 2

    def at(what):
        if f"{rr.STREAM_OBS} stop" in str(what):
            ports.sets.press()
    ports.at = at
    rc, report = release(ports, tmp_path)
    assert ports.sets.person and rc == 2 and _steps(report)[-3] == ("cuts", False)


def test_a_set_taken_while_the_load_starts_is_seen_before_the_tones(ports, tmp_path):
    """The load's start is one command of minutes: nothing is read meanwhile."""
    def at(what):
        if "rig-test-load.sh start" in str(what):
            ports.sets.press()
    ports.at = at
    rc, report = release(ports, tmp_path)
    assert ports.sets.person and rc == 2 and ("tones", False) in _steps(report) and "cuts" not in dict(_steps(report))
    assert (ports.box / "run" / "rig-pilot-tones.csv").read_text().count("on,") == 0, "the tones never sounded"


@pytest.mark.parametrize("silent_s, ok", [(8, True), (14, False)])
def test_a_dcontroller_that_starts_again_is_asked_again_for_ten_seconds(ports, tmp_path, silent_s, ok):
    since = []

    def at(what):
        if since and ports.clock - since[0] >= silent_s:
            ports.sets.down = False
    _in_the_cuts(ports, lambda: (since.append(ports.clock), setattr(ports.sets, "down", True)))
    cut = ports.at
    ports.at = lambda what: (cut(what), at(what))
    rc, report = release(ports, tmp_path)
    assert (rc == 0) is ok and left(ports) == {}
    if not ok:
        assert report["verdict"] == "error"
        assert lines(report, "cuts") == ["whose the sets are was not read for 10 s, so the sound is not measured: OSError: timed out"]


def test_a_set_that_cannot_be_given_back_is_said_and_fails_nothing(ports, tmp_path):
    ports.sets.lose_give = True
    rc, report = release(ports, tmp_path)
    assert rc == 0
    [first] = [ln for ln in lines(report, "clean-up") if "master-live" in ln]
    [last] = lines(report, "locks back")
    assert first.startswith("master-live: not given back yet (OSError: timed out), free by themselves in ") and first.endswith(" min")
    assert last.startswith("master-live: not given back yet")
    assert "pp-test-1/lock-lease" in evidence() and report["evidence"].endswith("pp-test-1"), "what gives them back is not lost"


def test_a_dcontroller_that_was_away_at_the_clean_up_gets_the_sets_back_after_the_decoding(ports, tmp_path):
    ports.sets.lose_give = True

    def at(what):
        if "recording-verdict" in str(what):
            ports.sets.lose_give = False
    ports.at = at
    rc, report = release(ports, tmp_path)
    assert rc == 0 and _steps(report)[-2:] == [("locks back", True), ("recording", True)], "the sets first, somebody may wait"
    assert lines(report, "locks back") == ["master-live given back"]
    assert left(ports) == {} and evidence() == set()


def test_a_dcontroller_that_only_starts_is_asked_again_for_the_sets(ports, tmp_path):
    post, asked = ports.sets.post, []

    def starts(what, body):
        asked.append(what)
        if len(asked) == 1:
            raise rt.rig_http.Answered(500, "just started, the production is not read yet")
        if len(asked) == 2:
            raise URLError(ConnectionRefusedError(111, "Connection refused"))
        if len(asked) == 3:
            raise URLError(ConnectionResetError(104, "Connection reset by peer"))  # the box's proxy, with nobody behind it
        return post(what, body)
    ports.sets.post = starts
    rc, _ = release(ports, tmp_path)
    assert rc == 0 and asked == ["take"] * 4 + ["give"]


@pytest.mark.parametrize("error, times", [
    (lambda: rt.rig_http.Answered(500, "not taken: disk I/O error"), 11), (lambda: rt.rig_http.Refusal(400, "who: no program"), 1),
    (lambda: OSError("timed out"), 1), (lambda: ConnectionResetError(104, "reset"), 1), (lambda: URLError(TimeoutError("timed out")), 1),
    (lambda: ValueError("no JSON"), 1)])
def test_a_take_that_fails_is_no_held_set_and_only_a_start_is_waited_for(ports, tmp_path, error, times):
    asked = []

    def fails(what, body):
        asked.append(what)
        raise error()
    ports.sets.post = fails
    rc, report = release(ports, tmp_path)
    assert rc == 2 and asked == ["take"] * times and not rt.store.rig_was_held(report)
    assert _steps(report)[-2:] == [("locks", False), ("clean-up", True)] and evidence() == set()


def test_a_take_whose_answer_is_lost_says_until_when_the_set_is_held(ports, tmp_path):
    post = ports.sets.post

    def lost(what, body):
        post(what, body)
        raise OSError("timed out")
    ports.sets.post = lost
    rc, report = release(ports, tmp_path)
    [why, still] = lines(report, "locks")
    assert rc == 2 and why == "master-live: not taken for this test: OSError: timed out"
    assert still.startswith("held for it until 2026-") and still.endswith("all the same: the answer that gives them back was lost")


def test_a_disk_that_does_not_take_the_lease_gives_the_set_back(ports, tmp_path, monkeypatch):
    write = rr.live_lock.Path.write_text

    def full(path, *args, **kw):
        if path.name == "lock-lease":
            raise OSError(28, "No space left on device")
        return write(path, *args, **kw)
    monkeypatch.setattr(rr.live_lock.Path, "write_text", full)
    rc, report = release(ports, tmp_path)
    assert rc == 2 and "No space left on device" in lines(report, "locks")[0]
    assert "master-live given back" in lines(report, "clean-up") and left(ports) == {}


def test_the_sets_of_a_killed_run_are_given_back_by_what_it_kept(tmp_path):
    server = HTTPServer(("127.0.0.1", 0), _Gives)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    kept = tmp_path / "lock-lease"
    left_by = {"lease": "l-9", "until": int(time.time()) + 3600, "locks": ["master-live"], "address": None,
               "url": f"http://127.0.0.1:{server.server_port}/api/readiness"}
    try:
        assert rr.live_lock.give_left(kept, "a test") == "", "it left none"
        for given, says in ((True, "master-live given back"), (False, "master-live: the hold was over already")):
            _Gives.given = given
            kept.write_text(json.dumps(left_by))
            assert rr.live_lock.give_left(kept, "a test") == says and not kept.exists()
        assert _Gives.got == [("/api/locks/give", {"lease": "l-9"})] * 2
    finally:
        server.shutdown()
        server.server_close()
    kept.write_text(json.dumps(left_by))
    said = rr.live_lock.give_left(kept, "a test")
    assert said.startswith("master-live may be held until 20") and str(kept) in said and kept.exists()
    kept.write_text(json.dumps(dict(left_by, until=1_798_300_000)))
    assert rr.live_lock.give_left(kept, "a test") == "master-live: the hold is over by itself since 2026-12-26T15:46:40Z"
    assert not kept.exists(), "nobody is asked about it any more"
    for broken in ("", "l-9", "[]", '{"lease": "l-9"}'):
        kept.write_text(broken)
        assert rr.live_lock.give_left(kept, "a test").startswith("it held a set, and what gives it back could not be used: ")
        assert not kept.exists()


def test_a_stop_while_the_sets_are_asked_for_gives_them_back(ports, tmp_path):
    """Its lease comes with the answer alone."""
    post = ports.sets.post

    def stopped(what, body):
        answer = post(what, body)
        if what == "take":
            os.kill(os.getpid(), signal.SIGTERM)
        return answer
    ports.sets.post = stopped
    old = signal.signal(signal.SIGTERM, rt._on_term)
    try:
        rc, report = release(ports, tmp_path)
    finally:
        signal.signal(signal.SIGTERM, old)
    assert rc == 2 and [s for s, _ in _steps(report)] == ["mode", "prepare", "lease", "stopped", "clean-up"]
    assert left(ports) == {} and not _lease_dir().exists() and evidence() == set()


def test_a_venue_without_sets_asks_for_none(ports, tmp_path):
    rt.store.load_venues()["pp"]["release"]["locks"] = []
    ports.sets.down = True
    rc, report = release(ports, tmp_path)
    assert rc == 0 and _steps(report) == [(s, True) for s in STEPS if s != "locks"] and ports.sets.told == []


def test_the_test_names_no_lease_in_its_report(ports, tmp_path):
    ports.sets.press()
    release(ports, tmp_path)
    ports.sets.person.clear()
    release(ports, tmp_path)
    assert "l-1" not in (tmp_path / "report.json").read_text() and os.environ["RIG_RELEASE_DIR"]
