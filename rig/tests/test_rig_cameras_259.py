"""dcontroller#259 step 4, slice 2 -- "Put the cameras back" (rig_test.py --kind cameras): the strih's JPEG XS inputs
that stand on another camera go back to their declared one, under the venue's strih lease. obs_cameras.py, the one place
that writes, and the real lease lib run; mediabox's obs_phase2.py is a stand-in that records every request but reads."""
from __future__ import annotations

import json
import os
import sys
import threading
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "rig" / "lease"))
sys.path.insert(0, str(Path(__file__).resolve().parent))
import rig_lease_resources as rlr  # noqa: E402
from test_rig_check_259 import FAKE_OBS, PORTS, STRIH, CheckPorts, Venue  # noqa: E402
from test_rig_test_259 import NO_EVENT, _bash_lease, _lease_dir, _run, _steps, rt  # noqa: E402

# What a write does here: `on_set` of the host's state names one input and what goes wrong with it
WRITES = '''    if rtype == "SetInputSettings":
        with open(os.environ["FAKE_OBS_STATE"] + ".writes", "a") as f:
            f.write(json.dumps([sorted(rdata), rdata["inputName"], rdata["inputSettings"], rdata["overlay"]]) + "\\n")
        path = os.environ["FAKE_OBS_STATE"]
        state = json.load(open(path))
        name, bad = rdata["inputName"], ws.get("on_set", {}).get(rdata["inputName"])
        for host, box in state.items():
            if box and name in box["inputs"] and box["inputs"][name][0] == "camera_box_jxs_source":
                if bad != "refused" and bad != "ignored":
                    box["inputs"][name][1].update(rdata["inputSettings"])
                if bad == "then on air":
                    box["streaming"] = True
        json.dump(state, open(path, "w"))
        if bad == "refused":
            raise RuntimeError("SetInputSettings failed: 600")
        if bad == "then hangs":
            time.sleep(30)
        ws.clear()
        ws.update(state["strih-pp.remote.lan"])
        return {}
    if rtype == "GetStreamStatus" and os.environ.get("FAKE_OBS_FRESH"):
        ws.update(json.load(open(os.environ["FAKE_OBS_STATE"]))["strih-pp.remote.lan"])
'''


class CameraPorts(CheckPorts):
    def run(self, cmd, env, timeout, abort=None):
        cmd = [str(c) for c in cmd]
        if cmd[0] == "bash" and "rig_lease_" in cmd[2]:
            self.calls.append(("lease", cmd))
            return rt.Ports.run(self, cmd, env, timeout)
        if str(rt.OBS_CAMERAS) in cmd:
            self.calls.append(("put", cmd, _holder()))
            if self.venue.before_put:
                self.venue.before_put(self, abort)
            return rt.Ports.run(self, cmd, env, timeout, abort)
        return super().run(cmd, env, timeout, abort)


def _holder():
    all_of = [json.loads(f.read_text()) for f in (_lease_dir() / "holders").glob("*.json")]
    [ours] = [h for h in all_of if h["run_id"] == "pp-test-1"]
    return ours


class Strih(Venue):
    def __init__(self, tmp, monkeypatch):
        super().__init__(tmp, monkeypatch)
        (self.scripts / "obs_phase2.py").write_text(FAKE_OBS.replace(
            '    if rtype == "GetStreamStatus":\n', WRITES + '    if rtype == "GetStreamStatus":\n', 1))
        self.before_put = None

    def input(self, n):
        return self.obs[STRIH]["inputs"][f"JXS cam{n} src"][1]

    def move(self, n, to, **kw):
        self.input(n).update(jxs_port=PORTS[to], jxs_camera=to, **kw)

    def put(self):
        self.state.write_text(json.dumps(self.obs))
        ports = CameraPorts(self)
        rc, report = _run(self.tmp, ports, "--kind", "cameras")
        return rc, report, ports

    def writes(self):
        f = Path(f"{self.state}.writes")
        return [json.loads(ln) for ln in f.read_text().splitlines()] if f.exists() else []

    def now(self, n):
        s = json.loads(self.state.read_text())[STRIH]["inputs"][f"JXS cam{n} src"][1]
        return s["jxs_camera"], s["jxs_port"]


@pytest.fixture
def pp(tmp_path, monkeypatch):
    return Strih(tmp_path, monkeypatch)


def _step(report, name):
    [s] = [s for s in report["steps"] if s["step"] == name]
    return s


def _wrote(n):
    return [["inputName", "inputSettings", "overlay"], f"JXS cam{n} src", {"jxs_port": PORTS[n], "jxs_camera": n}, True]


def test_only_the_wrong_inputs_go_back_and_nothing_else_of_them_is_written(pp):
    pp.move(4, 7, genlock_latency_ms_src=70)
    pp.move(6, 1)
    rc, report, ports = pp.put()
    assert rc == 0, report
    assert (report["kind"], report["minutes"], report["wrong_inputs"]) == ("cameras", 0, [])
    assert _steps(report) == [(s, True) for s in ("prepare", "lease", "event", "put back", "strih inputs", "clean-up")]
    assert pp.writes() == [_wrote(4), _wrote(6)]
    assert _step(report, "put back")["lines"] == [
        "JXS cam1 src: on cam1, port 7001, cam1's sender",
        "JXS cam4 src: was on cam7, port 7007, cam4's sender; now on cam4, port 7004, cam4's sender",
        "JXS cam6 src: was on cam1, port 7001, cam6's sender; now on cam6, port 7006, cam6's sender",
        "JXS cam7 src: on cam7, port 7007, cam7's sender"]
    assert pp.now(4) == (4, 7004) and pp.now(6) == (6, 7006)
    [put] = [c for c in ports.calls if c[0] == "put"]
    assert put[2]["resources"] == ["strih-pp"], "the strih alone, never the whole venue"
    assert put[2]["repo"] == "zbynekdrlik/dcontroller" and "cameras" in put[2]["reason"]
    assert put[2]["declared_hold_s"] <= 600
    assert not _lease_dir().exists(), "given back"


def test_nothing_wrong_writes_nothing(pp):
    rc, report, _ = pp.put()
    assert rc == 0 and pp.writes() == [] and report["wrong_inputs"] == []


@pytest.mark.parametrize("on", ["streaming", "recording"])
def test_a_strih_that_streams_or_records_is_not_touched(pp, on):
    pp.move(4, 7)
    pp.obs[STRIH][on] = True
    rc, report, _ = pp.put()
    assert rc == 2 and report["verdict"] == "error" and pp.writes() == []
    word = {"streaming": "the stream", "recording": "the recording"}[on]
    assert _step(report, "put back")["lines"] == [f"the strih's OBS: {word} is on: nothing is changed"]
    assert "wrong_inputs" not in report and not _lease_dir().exists()


@pytest.mark.parametrize("event, why", [
    (dict(NO_EVENT, event_live=True), "restreamer on the stream PC: an event is live: nothing is changed"),
    (OSError("timed out"), "restreamer on the stream PC: whether an event is live: not read (OSError: timed out): "
                           "nothing is changed"),
])
def test_an_event_live_or_not_read_changes_nothing(pp, event, why):
    pp.move(4, 7)
    pp.event = event
    rc, report, ports = pp.put()
    assert rc == 2 and _step(report, "event") == {"step": "event", "ok": False, "lines": [why]}
    assert pp.writes() == [] and "put" not in ports.kinds() and not _lease_dir().exists()


def _hold(resource):
    r = _bash_lease('rig_lease_acquire "$@"', "o/other", "77", "", "soak", "2026-12-19T19:00:00Z",
                    env={"RIG_LEASE_RESOURCES": resource})
    assert r.returncode == 0, r.stdout + r.stderr


def test_a_strih_somebody_else_holds_is_refused_and_stays_theirs(pp):
    _hold("strih-pp")
    pp.move(4, 7)
    rc, report, ports = pp.put()
    assert rc == 2 and pp.writes() == [] and "put" not in ports.kinds()
    assert _step(report, "lease")["lines"][0].startswith("the rig (strih-pp) is held by o/other#77")
    assert _lease_dir().exists(), "never released by us"


def test_somebody_who_holds_only_the_stream_pc_is_no_reason(pp):
    _hold("stream-pp")
    pp.move(4, 7)
    rc, report, _ = pp.put()
    assert rc == 0, report
    left = [json.loads(f.read_text())["run_id"] for f in (_lease_dir() / "holders").glob("*.json")]
    assert left == ["77"], "theirs stays, ours is given back"


def test_a_write_obs_refuses_half_way_says_where_each_input_is(pp):
    pp.move(1, 4)
    pp.move(4, 1)
    pp.move(6, 7)
    pp.obs[STRIH]["on_set"] = {"JXS cam4 src": "refused"}
    rc, report, _ = pp.put()
    assert rc == 1 and report["wrong_inputs"] == ["JXS cam4 src", "JXS cam6 src"]
    assert _step(report, "put back")["lines"] == [
        "FAIL: the strih's OBS: RuntimeError: SetInputSettings failed: 600",
        "FAIL: strih, JXS cam4 src: on cam1, port 7001, cam4's sender; cam4, port 7004, cam4's sender declared",
        "FAIL: strih, JXS cam6 src: on cam7, port 7007, cam6's sender; cam6, port 7006, cam6's sender declared",
        "JXS cam1 src: was on cam4, port 7004, cam1's sender; now on cam1, port 7001, cam1's sender",
        "JXS cam7 src: on cam7, port 7007, cam7's sender"]
    assert not _lease_dir().exists()


def test_a_write_that_does_not_stick_is_named_and_the_next_one_still_goes(pp):
    pp.move(4, 1)
    pp.move(6, 7)
    pp.obs[STRIH]["on_set"] = {"JXS cam4 src": "ignored"}
    rc, report, _ = pp.put()
    assert rc == 1 and report["wrong_inputs"] == ["JXS cam4 src"] and pp.now(6) == (6, 7006)
    assert _step(report, "put back")["lines"][0] == (
        "FAIL: strih, JXS cam4 src: on cam1, port 7001, cam4's sender; cam4, port 7004, cam4's sender declared: the write did not change it")


def test_a_strih_that_goes_on_air_half_way_gets_no_further_write(pp, monkeypatch):
    monkeypatch.setenv("FAKE_OBS_FRESH", "1")
    pp.move(1, 4)
    pp.move(6, 7)
    pp.obs[STRIH]["on_set"] = {"JXS cam1 src": "then on air"}
    rc, report, _ = pp.put()
    assert rc == 1 and pp.writes() == [_wrote(1)] and report["wrong_inputs"] == ["JXS cam6 src"]
    lines = _step(report, "put back")["lines"]
    assert lines[0] == "FAIL: the strih's OBS: the stream is on: nothing more is changed"
    assert "FAIL: strih, JXS cam6 src: on cam7, port 7007, cam6's sender; cam6, port 7006, cam6's sender declared" in lines


def test_an_input_tied_to_another_cameras_sender_is_put_back_whole(pp):
    """After the operator's pick OBS takes the pictures from the picked camera's box alone."""
    pp.move(4, 7, jxs_sender="10.77.9.67")
    pp.input(6)["jxs_sender"] = ""
    rc, report, _ = pp.put()
    assert rc == 0, report
    keys = ["inputName", "inputSettings", "overlay"]
    assert pp.writes() == [
        [keys, "JXS cam4 src", {"jxs_port": 7004, "jxs_camera": 4, "jxs_sender": "10.77.9.64"}, True],
        [keys, "JXS cam6 src", {"jxs_sender": "10.77.9.66"}, True]]
    assert _step(report, "put back")["lines"][1:3] == [
        "JXS cam4 src: was on cam7, port 7007, cam7's sender; now on cam4, port 7004, cam4's sender",
        "JXS cam6 src: was on cam6, port 7006, no sender; now on cam6, port 7006, cam6's sender"]


def test_an_input_whose_declared_sender_cannot_be_derived_is_not_written_and_said(pp):
    camset = pp.scripts / "camera-set.sh"
    text = camset.read_text()
    assert text.count("cam4) CAMERA_IP=") == 1
    camset.write_text(text.replace("cam4) CAMERA_IP=", "cam44) CAMERA_IP="))
    pp.move(4, 7)
    pp.move(6, 7)
    rc, report, _ = pp.put()
    assert rc == 1 and pp.writes() == [_wrote(6)] and pp.now(4) == (7, 7007)
    assert _step(report, "put back")["lines"][0] == (
        "FAIL: strih, JXS cam4 src: on cam7, port 7007, sender 10.77.9.64; cam4, port 7004 declared: its declared sender: "
        "not read: not changed")


def test_an_input_that_is_gone_or_of_another_kind_is_named(pp):
    del pp.obs[STRIH]["inputs"]["JXS cam1 src"]
    pp.obs[STRIH]["inputs"]["JXS cam4 src"][0] = "ndi_source"
    rc, report, _ = pp.put()
    assert rc == 1 and pp.writes() == []
    assert [ln for ln in _step(report, "put back")["lines"] if ln.startswith("FAIL")] == [
        f"FAIL: strih, JXS cam{n} src: not read; cam{n}, port {PORTS[n]}, cam{n}'s sender declared: no such JPEG XS input" for n in (1, 4)]


def test_a_stop_in_the_middle_reads_where_each_input_is_and_gives_the_lease_back(pp, monkeypatch):
    pp.move(4, 7)
    pp.move(6, 7)
    pp.obs[STRIH]["on_set"] = {"JXS cam4 src": "then hangs"}

    def stop_soon(ports, abort):
        def look():
            while not pp.writes():
                threading.Event().wait(0.05)
            os.kill(os.getpid(), 15)
        threading.Thread(target=look, daemon=True).start()
    pp.before_put = stop_soon
    old = rt.signal.getsignal(rt.signal.SIGTERM), rt.signal.getsignal(rt.signal.SIGINT)
    rt.install_stop_handlers()
    try:
        rc, report, _ = pp.put()
    finally:
        rt.signal.signal(rt.signal.SIGTERM, old[0])
        rt.signal.signal(rt.signal.SIGINT, old[1])
    assert rc == 2 and report["wrong_inputs"] == ["JXS cam6 src"]
    lines = _step(report, "clean-up")["lines"]
    assert lines[0] == "FAIL: strih, JXS cam6 src: on cam7, port 7007, cam6's sender; cam6, port 7006, cam6's sender declared"
    assert "JXS cam4 src: on cam4, port 7004, cam4's sender" in lines and "the lease of strih-pp released" in lines
    assert not _lease_dir().exists()


def test_an_obs_that_stops_answering_ends_in_time_and_is_read_again(pp):
    pp.move(4, 7)
    pp.obs[STRIH]["on_set"] = {"JXS cam4 src": "then hangs"}
    pp.state.write_text(json.dumps(pp.obs))
    declared = {f"JXS cam{n} src": {"camera": n, "port": p, "sender": f"10.77.9.6{n}"} for n, p in PORTS.items()}
    env = dict(os.environ, RIG_MEDIABOX_SCRIPTS=str(pp.scripts))
    r = rt.Ports().run([sys.executable, str(rt.OBS_CAMERAS), "--venue", "pp", "--declared", json.dumps(declared),
                        "--deadline", "1"], env, 20)
    found = rt.obs_cameras.parse(r.out)
    assert r.rc == 1 and found["error"] == "OutOfTime: no answer within 1 s"
    assert found["inputs"]["JXS cam4 src"]["after"] == {"camera": 4, "port": 7004, "sender": "10.77.9.64"}


def test_inputs_back_without_pictures_fail(pp):
    pp.move(4, 7)
    pp.after[("link", 4)] = 0
    rc, report, _ = pp.put()
    assert rc == 1 and _step(report, "put back")["ok"] and report["wrong_inputs"] == []
    assert _step(report, "strih inputs")["lines"][0] == (
        "FAIL: strih, JXS cam4 src: no new picture between the two reads")


def test_the_check_says_which_inputs_can_be_put_back(pp):
    pp.move(4, 7)
    del pp.obs[STRIH]["inputs"]["JXS cam1 src"]  # nothing to put back
    assert pp.check()[1]["wrong_inputs"] == ["JXS cam4 src"]
    pp.obs[STRIH] = None
    assert "wrong_inputs" not in pp.check()[1], "not read is not known"


def test_each_venues_strih_is_a_resource_of_its_lease():
    table = rlr.load_table()
    for venue, facts in rt.store.load_venues().items():
        assert f"strih-{venue}" in rlr.resolve([facts["lease"]], table)
