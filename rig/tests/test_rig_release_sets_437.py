"""dcontroller#437 -- the release test holds the sets its tones go through (docs/work-locks.md): work in master Live broke
them for 3 ms on 29.12.2026 and the test was red without a fault of any product. Against the stand-ins of release_stands.py,
whose dcontroller gives and takes the locks by the contract."""
from __future__ import annotations

import os
import signal

import pytest

from release_stands import STEPS, ReleasePorts, evidence, left, lines, release, rr
from test_rig_release_259 import _in_the_cuts
from test_rig_test_259 import _lease_dir, _steps, rt

TAKEN = ["Master Ableton is held by sound engineer: fohmixer tablet"]


@pytest.fixture
def ports(tmp_path, monkeypatch):
    return ReleasePorts(tmp_path, monkeypatch)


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
    assert found == ["l-1\n"]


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
    assert rc == 2 and lines(report, "locks") == ["master-live: not taken: OSError: timed out"]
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
    assert ports.sets.told[-1] == ("give", {"lease": "l-1"}) and not _lease_dir().exists()
    ports.sets.program.clear()  # what the others have is theirs
    assert left(ports) == {}


def test_a_person_who_takes_the_set_waits_a_few_seconds_for_the_test_to_end(ports, tmp_path):
    began, off = [], []
    _in_the_cuts(ports, lambda: (began.append(ports.clock), ports.sets.press()))
    post = ports.sets.post
    ports.sets.post = lambda what, body: (off.append(ports.clock) if what == "give" else None, post(what, body))[1]
    release(ports, tmp_path)
    assert 0 < off[0] - began[0] < 30, "the look every 5 s, and what lies over the picture and the tones off"


def test_a_set_taken_in_the_last_seconds_of_the_recording_is_seen_too(ports, tmp_path):
    def at(what):
        if isinstance(what, float) and sum(w == "program" for w, _ in ports.vsw.told) == 9 and not ports.sets.person:
            at.since = getattr(at, "since", ports.clock)
            if ports.clock - at.since >= rr.cuts.SEGMENT_S + rr.cuts.TAIL_S - 1:
                ports.sets.press()
    ports.at = at
    rc, report = release(ports, tmp_path)
    assert ports.sets.person and rc == 2 and _steps(report)[-3] == ("cuts", False)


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
    [line] = [ln for ln in lines(report, "clean-up") if ln.startswith("master-live")]
    assert line.startswith("master-live: not given back (OSError: timed out), free by themselves in ") and line.endswith(" min")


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
