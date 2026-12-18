"""dcontroller#259 step 3 -- the on-demand rig test's runner (rig/bin/rig-test, rig_test.py).

What reaches a network or a box is a stand-in (`FakePorts`: the venue's readiness answers, the load's start and
stop, the grade); the lease is the real rig/lib/rig-lease.sh on the test's own lease dir (conftest), so a lease
taken, refused, beaten, lost and released is the real one. The load wrapper runs for real too, against camera-box's
fake sshpass (test_e2e_production_load_1569.py's), so the venue's camera addresses and the totals are the lib's own.
"""
from __future__ import annotations

import http.client
import json
import os
import shutil
import signal
import subprocess
import sys
import threading
import time
from datetime import datetime, timedelta, timezone
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
BIN = ROOT / "rig" / "bin"
sys.path.insert(0, str(BIN))
sys.path.insert(0, str(Path(__file__).resolve().parent))
import rig_test as rt  # noqa: E402
import test_e2e_production_load_1569 as load_base  # noqa: E402  (its fake sshpass, hub and panel)

CAMSET = ROOT / "rig" / "tests" / "camera_box_copy" / "camera-set.sh"
OBS_OUTPUTS = BIN / "obs_outputs.py"
STRIH_PP = """STRIH_ROLE=strih
STRIH_VENUE=pp
STRIH_IP=10.77.8.202
STRIH_NDI_PREFIX=STRIH-PP
STRIH_CAMERAS=1 4 6 7
STRIH_CAMERA_DEV1_NET=10.76.9
"""
STREAM_PP = """STRIH_ROLE=stream
STRIH_VENUE=pp
STRIH_IP=10.77.8.204
STRIH_NDI_PREFIX=STREAM-PP
STRIH_CAMERAS=none
STRIH_CAMERA_DEV1_NET=none
"""
STARTED = ("[5/8 load] issue 1569: the event load for 900s -- cambox monitors on cam1 cam4 ('STRIH-PP (interkom)'), "
           "2 phone(s) on the hub MJPEG (phones on http://10.77.8.202:8790/interkom.mjpeg), the shading panel + "
           "active shading over: cam1 cam4 cam6 cam7 (panel http://10.77.8.202:8770)\n"
           "    cam1 monitor: ok display\n    cam4 monitor: ok display\n"
           "    stream box: ok phones;ok shading;\n    ok: the event load runs (issue 1569)\n")
TOTALS = ("cam1 monitor: 5s window: 150 frames = 30.00 fps\ncam4 monitor: 5s window: 149 frames = 29.80 fps\n"
          "stream box stream-pp.remote.lan:\nphones: viewer 1 connections=120 bytes=2500000\n"
          "phones: viewer 2 connections=120 bytes=2400000\n"
          "shading: previews=1800 preview_errors=0 steps=300 step_errors=0 skipped=40\n")
READY = {"items": [{"name": "stage display", "state": "ok", "why": "health ok"},
                   {"name": "resolume-pp", "state": "ok", "why": "1500 frames received in the newest read"}]}
OFF = {"streaming": False, "recording": False}
OBS_OFF = {"before": OFF, "stopped": [], "stop_failed": {}, "after": OFF}
STREAM_ON = {"streaming": True, "recording": False}
OBS = "the stream PC's OBS"


def _bundle(tmp: Path) -> Path:
    """A helper bundle of mediabox's shape: the PP box facts, camera-set.sh, an obs_phase2.py and the pins."""
    scripts = tmp / "mediabox-helpers" / "scripts"
    (scripts / "strih-boxes").mkdir(parents=True)
    (scripts / "strih-boxes" / "strih-pp.env").write_text(STRIH_PP)
    (scripts / "strih-boxes" / "stream-pp.env").write_text(STREAM_PP)
    shutil.copy(CAMSET, scripts / "camera-set.sh")
    (scripts / "obs_phase2.py").write_text("raise SystemExit('obs_phase2 stand-in: never run in a test')\n")
    (scripts / "obs-release.pin").write_text("OBS_RELEASE_TAG=v0.4.87\n")
    (scripts / "capture-release.pin").write_text("CAPTURE_RELEASE_TAG=v1.9.1\n")
    (scripts / "cambox-intercom-release.pin").write_text("INTERCOM_CAMBOX_RELEASE_TAG=v1.9.60\n")
    (scripts / "intercom-release.pin").write_text("INTERCOM_RELEASE_TAG=v1.9.63\n")
    (scripts / "dantesync-version-gate.sh").write_text('DANTESYNC_VERSION_PIN="${DANTESYNC_VERSION_PIN:-1.35.26}"\n')
    probe = tmp / "probe-tools"
    probe.mkdir()
    (probe / "ndi-recv-probe").write_text("#!/bin/sh\nexit 0\n")
    return tmp


class FakePorts(rt.Ports):
    """The outside world of a run: scripted readiness reads, load start/stop and grade; a clock that moves only
    when the run sleeps; the lease commands run for real."""

    def __init__(self, tmp: Path, reads=None, start=(0, STARTED, ""), stop=(0, "[load] stopped\n", ""), totals=TOTALS,
                 grade=None, tools_missing=(), websocket=True, grade_err=None, obs=(0, OBS_OFF, "")):
        self.tmp = _bundle(tmp)
        self.reads = list(reads if reads is not None else [READY, READY])
        self.start, self.stop, self.totals = start, stop, totals
        self.grade = grade if grade is not None else (0, {"pass": True, "fails": [], "notes": ["cam4: 1 captured frames lost"]})
        self.grade_err = grade_err
        self.obs = obs  # (rc, the JSON answer or raw stdout, stderr), an exception, or "real": obs_outputs.py runs
        self.tools_missing, self.websocket = set(tools_missing), websocket
        self.clock = 1000.0
        self.calls = []
        self.during_grade = None
        airuleset = tmp / "airuleset.py"
        airuleset.write_text("# stand-in: the runner only checks that it is there\n")
        os.environ["RIG_AIRULESET"] = str(airuleset)
        logins = Path(os.environ["RIG_SECRETS_DIR"])
        logins.mkdir(exist_ok=True)
        (logins / "rig-cam-login").write_text("stand-in: the runner only checks that it is there\n")
        self.acquire_then = None

    def artifact(self, name):
        return {"mediabox-helpers": self.tmp / "mediabox-helpers", "probe-tools": self.tmp / "probe-tools"}[name]

    def http_json(self, url, timeout):
        self.calls.append(("read", url))
        r = self.reads.pop(0) if len(self.reads) > 1 else self.reads[0]
        if isinstance(r, BaseException):
            raise r
        return r

    def run(self, cmd, env, timeout, abort=None):
        cmd = [str(c) for c in cmd]
        if cmd[0] == "bash" and "rig_lease_" in cmd[2]:
            r = super().run(cmd, env, timeout)  # the real lease
            if "rig_lease_acquire" in cmd[2] and self.acquire_then is not None:
                raise self.acquire_then
            return r
        if str(rt.LOAD_SH) in cmd:
            kind = cmd[cmd.index(str(rt.LOAD_SH)) + 1]
            self.calls.append((f"load-{kind}", cmd, env))
            if kind == "stop" and self.totals is not None:
                Path(cmd[-1], "e2e-load.txt").write_text(self.totals)
            r = self.start if kind == "start" else self.stop
            if isinstance(r, BaseException):
                raise r
            return rt.Result(*r)
        if str(rt.LINKS_CHECK) in cmd:
            self.calls.append(("grade", cmd, env))
            if self.during_grade:
                got = self.during_grade(cmd, env, timeout, abort)
                if got is not None:
                    return got
            if isinstance(self.grade, BaseException):
                raise self.grade
            rc, result = self.grade
            if result is not None:
                Path(cmd[cmd.index("--out") + 1]).write_text(json.dumps(result))
            last = "RIG CHECK pp: PASS (10 min, 4 cameras, stream + recording)" if rc == 0 else "RIG CHECK pp: FAIL"
            err = self.grade_err if self.grade_err is not None else (
                "" if result is not None else "Traceback ...\nFileNotFoundError: x\n")
            return rt.Result(rc, f"{last}\n", err)
        if str(OBS_OUTPUTS) in cmd:
            self.calls.append(("obs", cmd, env, _lease_dir().exists()))
            if self.obs == "real":
                return super().run(cmd, env, timeout, abort)
            if isinstance(self.obs, BaseException):
                raise self.obs
            rc, answer, err = self.obs
            return rt.Result(rc, answer if isinstance(answer, str) else json.dumps(answer) if answer else "", err)
        raise AssertionError(f"unexpected command {cmd}")

    def which(self, tool):
        return tool not in self.tools_missing

    def python_has(self, module):
        return self.websocket

    def sleep(self, secs):
        self.clock += secs

    def monotonic(self):
        return self.clock

    def now(self):
        return datetime(2026, 12, 19, 18, 0, tzinfo=timezone.utc) + timedelta(seconds=self.clock - 1000)

    def kinds(self):
        return [c[0] for c in self.calls]


def _run(tmp_path, ports, *extra):
    out = tmp_path / "report.json"
    rc = rt.main(["--venue", "pp", "--minutes", "10", "--out", str(out), "--id", "pp-test-1", *extra], ports=ports)
    return rc, json.loads(out.read_text())


def _steps(report):
    return [(s["step"], s["ok"]) for s in report["steps"]]


def _lease_dir():
    return Path(os.environ["RIG_LEASE_DIR"])


def _bash_lease(script, *args, env=None):
    return subprocess.run(["bash", "-c", 'set -uo pipefail; . "$0"; ' + script, str(rt.LEASE_LIB), *args],
                          capture_output=True, text=True, env=dict(os.environ, **(env or {})), timeout=30)


# --- the whole run ---------------------------------------------------------------------------------------

def test_a_ready_rig_under_load_passes_with_every_step_in_order(tmp_path, capsys):
    ports = FakePorts(tmp_path)
    rc, report = _run(tmp_path, ports)
    assert rc == 0, report
    assert report["verdict"] == "pass"
    assert _steps(report) == [("prepare", True), ("lease", True), ("readiness", True), ("load", True),
                              ("grade", True), ("clean-up", True), ("load totals", True)]
    assert set(report) == {"id", "venue", "minutes", "started", "ended", "verdict", "steps"}
    assert report["id"] == "pp-test-1" and report["venue"] == "pp" and report["minutes"] == 10
    assert report["started"].endswith("Z") and report["ended"].endswith("Z") and report["ended"] >= report["started"]
    for s in report["steps"]:
        assert set(s) == {"step", "ok", "lines"} and all(isinstance(x, str) for x in s["lines"])
    assert ports.kinds() == ["read", "read", "load-start", "grade", "load-stop", "obs"]
    assert "note: cam4: 1 captured frames lost" in report["steps"][4]["lines"]
    assert "the lease of pp released" in report["steps"][5]["lines"]
    assert f"{OBS}: stream and record off" in report["steps"][5]["lines"]
    assert not _lease_dir().exists(), "the lease must be released"
    out = capsys.readouterr().out
    assert "RIG TEST pp-test-1: PASS (pp, 10 min)" in out


def test_the_load_and_the_grade_get_the_venue_from_the_bundle_and_the_logins_only_by_name(tmp_path):
    ports = FakePorts(tmp_path)
    _run(tmp_path, ports)
    _, start, env = next(c for c in ports.calls if c[0] == "load-start")
    tool = [sys.executable, str(tmp_path / "airuleset.py"), "secret", "exec"]
    secrets_dir = os.environ["RIG_SECRETS_DIR"]
    assert start[:9] == tool + ["--file", os.path.join(secrets_dir, "rig-cam-login"), "--env", "CAM_PW", "--"]
    assert start[9:18] == tool + ["--file", os.path.join(secrets_dir, "rig-cam-login"), "--env", "STREAM_PW", "--"]
    work = start[21]
    assert start[18:] == ["bash", str(rt.LOAD_SH), "start", work, "10.77.8.202", "stream-pp.remote.lan",
                          str(tmp_path / "probe-tools"), str(10 * 60 + rt.LOAD_EXTRA_S)]
    assert env["CAMERA_ACTIVE_SET"] == "cam1 cam4 cam6 cam7"
    assert env["E2E_LOAD_INTERKOM_SOURCE"] == "STRIH-PP (interkom)"
    assert env["RIG_TEST_CAMERA_NET"] == "10.76.9" and env["PREFLIGHT_EXCLUDED_CAMS"] == ""
    assert env["RIG_MEDIABOX_SCRIPTS"] == str(tmp_path / "mediabox-helpers" / "scripts")
    assert "CAM_PW" not in env and "STREAM_PW" not in env
    _, grade, genv = next(c for c in ports.calls if c[0] == "grade")
    assert grade[:9] == [sys.executable, str(rt.LINKS_CHECK), "--venue", "pp", "--minutes", "10", "--drive", "--out",
                         os.path.join(work, "links-check.json")]
    assert genv["RIG_MEDIABOX_SCRIPTS"] == str(tmp_path / "mediabox-helpers" / "scripts")
    _, stop, _ = next(c for c in ports.calls if c[0] == "load-stop")
    assert stop[18:] == ["bash", str(rt.LOAD_SH), "stop", work]
    assert not Path(work).exists(), "the work dir goes with the run"


def test_the_lease_is_held_scoped_with_its_hold_and_reason_while_the_test_runs(tmp_path):
    ports = FakePorts(tmp_path)
    seen = {}

    def look():
        holders = list((_lease_dir() / "holders").glob("*.json"))
        seen["holder"] = json.loads(holders[0].read_text())

    ports.during_grade = lambda *a: look()
    _run(tmp_path, ports)
    h = seen["holder"]
    assert h["repo"] == "zbynekdrlik/dcontroller" and h["run_id"] == "pp-test-1" and h["job"] == "rig-test pp"
    assert h["resources"] == ["pp-cams", "strih-pp", "stream-pp", "resolume-pp"]
    hold = 10 * 60 + rt.HOLD_EXTRA_S
    assert h["stale_secs"] == 180 and h["declared_hold_s"] == hold and h["max_hold_s"] == hold
    # the hold covers every step's own limit after the acquire
    assert rt.HOLD_EXTRA_S >= (rt.READ_BUDGET_S + rt.LOAD_TIMEOUT_S + rt.GRADE_EXTRA_S + rt.STOP_TIMEOUT_S
                               + rt.OBS_TIMEOUT_S + 2 * rt.LEASE_TIMEOUT_S)
    assert rt.LOAD_EXTRA_S >= rt.GRADE_EXTRA_S, "the load must outlast the grade"
    assert "rig test of pp" in h["reason"]


# --- readiness -------------------------------------------------------------------------------------------

def _off(name="stage display", why="no answer for 30 s"):
    return {"items": [dict(READY["items"][1]), {"name": name, "state": "off", "why": why}]}


def test_readiness_fails_by_name_and_nothing_is_loaded(tmp_path):
    ports = FakePorts(tmp_path, reads=[_off(), _off(), _off(), _off()])
    rc, report = _run(tmp_path, ports)
    assert rc == 1 and report["verdict"] == "fail"
    assert _steps(report) == [("prepare", True), ("lease", True), ("readiness", False), ("clean-up", True)]
    lines = report["steps"][2]["lines"]
    assert "stage display: off (no answer for 30 s)" in lines and "ready: resolume-pp" in lines
    assert "load-start" not in ports.kinds() and "grade" not in ports.kinds() and "load-stop" not in ports.kinds()
    assert not _lease_dir().exists()


def test_a_line_idle_after_a_restart_is_read_again_until_two_reads_agree(tmp_path):
    idle = {"items": [{"name": "resolume-pp", "state": "idle", "why": "counts no frames yet"}]}
    ok = {"items": [{"name": "resolume-pp", "state": "ok", "why": "1500 frames"}]}
    ports = FakePorts(tmp_path)
    ports.reads = [idle, ok, ok]
    step = rt.readiness(ports, "http://pp/api/readiness")
    assert step.ok and step.lines == ["all 1 ready (3 reads): resolume-pp"]


def test_two_reads_that_agree_on_a_problem_fail_only_after_the_settle_time(tmp_path):
    ports = FakePorts(tmp_path)
    ports.reads = [_off(), _off(), _off(), _off()]
    t0 = ports.clock
    step = rt.readiness(ports, "http://pp/api/readiness")
    assert not step.ok and ports.clock - t0 >= rt.READ_SETTLE_S


def test_readiness_that_keeps_changing_fails_after_the_budget(tmp_path):
    ports = FakePorts(tmp_path)
    ports.reads = [READY if i % 2 else _off() for i in range(30)]
    step = rt.readiness(ports, "http://pp/api/readiness")
    assert not step.ok and step.lines[0].startswith("the reads did not agree in 90 s")


def test_an_unreachable_venue_box_and_an_empty_event_set_fail_by_name(tmp_path):
    ports = FakePorts(tmp_path)
    ports.reads = [OSError("timed out")]
    step = rt.readiness(ports, "http://pp/api/readiness")
    assert not step.ok and step.lines == ["the venue's dcontroller (http://pp/api/readiness) does not answer: "
                                          "OSError: timed out"]
    ports.reads = [{"items": []}]
    assert rt.readiness(ports, "http://x").lines == ["the venue's dcontroller names nothing the event needs "
                                                     "(no [[event]] in its config)"]
    ports.reads = [{"nothing": 1}]
    assert "answered no readiness" in rt.readiness(ports, "http://x").lines[0]
    ports.reads = [http.client.IncompleteRead(b"{\"ite")]
    assert rt.readiness(ports, "http://x").lines[0].startswith("the venue's dcontroller (http://x) does not answer: "
                                                               "IncompleteRead")
    ports.reads = [ValueError("Expecting value: line 1 column 1 (char 0)")]
    assert rt.readiness(ports, "http://x").lines == ["the venue's dcontroller (http://x) answered no readiness: the "
                                                     "answer is no JSON (Expecting value: line 1 column 1 (char 0))"]
    ports.reads = [{"items": [{"name": "tv"}]}]
    assert rt.readiness(ports, "http://x").lines == ["tv: (no state)"]


def test_the_readiness_url_can_be_given(tmp_path):
    ports = FakePorts(tmp_path)
    _run(tmp_path, ports, "--readiness-url", "http://elsewhere:1/api/readiness")
    assert ("read", "http://elsewhere:1/api/readiness") in ports.calls
    ports2 = FakePorts(tmp_path / "b")
    (tmp_path / "b").mkdir(exist_ok=True)
    _run(tmp_path / "b", ports2)
    assert ("read", "http://companion-pp:18797/api/readiness") in ports2.calls


# --- the lease -------------------------------------------------------------------------------------------

def test_a_rig_held_by_another_holder_is_an_error_naming_it_and_the_holder_keeps_it(tmp_path):
    r = _bash_lease('rig_lease_acquire "$@"', "zbynekdrlik/restreamer", "777", "", "e2e", "2099-01-01T00:00:00Z",
                    env={"RIG_LEASE_RESOURCES": "stream-pp"})
    assert r.returncode == 0, r.stdout + r.stderr
    ports = FakePorts(tmp_path)
    rc, report = _run(tmp_path, ports)
    assert rc == 2 and report["verdict"] == "error"
    assert _steps(report) == [("prepare", True), ("lease", False), ("clean-up", True)]
    assert "is held by zbynekdrlik/restreamer#777" in report["steps"][1]["lines"][0]
    assert ports.kinds() == [], "nothing is read or loaded without the lease"
    holders = [json.loads(p.read_text())["run_id"] for p in (_lease_dir() / "holders").glob("*.json")]
    assert holders == ["777"], "the other holder's lease is never released"


SLOW_CHILD = """import signal, sys, time
from pathlib import Path
mark = Path(sys.argv[1])
def stop(*a):
    time.sleep(float(sys.argv[2]))  # a child that takes its time to stop what it started
    mark.write_text("SIGINT")
    sys.exit(0)
signal.signal(signal.SIGINT, stop)
mark.write_text("started")
time.sleep(60)
"""


def _slow_grade(tmp_path, stop_s=0.0):
    """A grade that runs as a real child through the real Ports.run: it marks its start and a SIGINT (STOP_S
    seconds after it)."""
    mark = tmp_path / "child.mark"
    script = tmp_path / "slow_child.py"
    script.write_text(SLOW_CHILD)

    def grade(cmd, env, timeout, abort):
        return rt.Ports.run(rt.Ports(), [sys.executable, str(script), str(mark), str(stop_s)], env, timeout,
                            abort=abort)
    return mark, grade


def _when(mark, then):
    """THEN once the child marked its start; never when it did not start in 20 s (the test then fails on its own).
    A test that sends a signal joins the thread before it puts the old handler back."""
    def wait():
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline:
            if mark.exists() and mark.read_text() == "started":
                then()
                return
            time.sleep(0.05)
    t = threading.Thread(target=wait, daemon=True)
    t.start()
    return t


def test_a_lease_lost_during_the_grade_stops_it_at_once_and_is_an_error(tmp_path):
    ports = FakePorts(tmp_path)
    mark, ports.during_grade = _slow_grade(tmp_path)
    releaser = _when(mark, lambda: _bash_lease('rig_lease_release "$@"', "pp-test-1"))
    venues = rt.store.load_venues()
    test = rt.RigTest(ports, "pp-test-1", "pp", 10, venues["pp"], str(tmp_path / "r.json"), beat_every=0.1)
    t0 = time.monotonic()
    report = test.run()
    releaser.join(timeout=30)
    assert time.monotonic() - t0 < 30, "the grade must not run on without the lease"
    assert mark.read_text() == "SIGINT", "the grade's child gets SIGINT, so it stops what it started"
    assert report["verdict"] == "error"
    names = [s["step"] for s in report["steps"]]
    assert names == ["prepare", "lease", "readiness", "load", "lease lost", "clean-up", "load totals"], names
    assert report["steps"][4]["lines"][0].startswith("the lease was lost at")
    clean = report["steps"][5]
    assert not clean["ok"] and any(ln.startswith("the lease was lost at") for ln in clean["lines"]), clean


def test_a_sigterm_interrupts_the_grade_with_sigint_and_cleans_up(tmp_path):
    ports = FakePorts(tmp_path)
    mark, ports.during_grade = _slow_grade(tmp_path)
    old = signal.signal(signal.SIGTERM, rt._on_term)
    sender = _when(mark, lambda: os.kill(os.getpid(), signal.SIGTERM))
    try:
        rc, report = _run(tmp_path, ports)
    finally:
        sender.join(timeout=30)
        signal.signal(signal.SIGTERM, old)
    assert rc == 2 and report["verdict"] == "error"
    assert mark.read_text() == "SIGINT"
    assert [s for s, _ in _steps(report)] == ["prepare", "lease", "readiness", "load", "stopped", "clean-up",
                                             "load totals"]
    assert "load-stop" in ports.kinds() and not _lease_dir().exists()


def test_a_ctrl_c_stops_like_a_sigterm_through_the_clis_handlers(tmp_path):
    old = {sig: signal.getsignal(sig) for sig in (signal.SIGTERM, signal.SIGINT)}
    real_main = rt.main
    try:
        rt.main = lambda: 0
        try:
            assert rt.cli() == 0
        finally:
            rt.main = real_main
        assert signal.getsignal(signal.SIGTERM) is rt._on_term and signal.getsignal(signal.SIGINT) is rt._on_term
        ports = FakePorts(tmp_path)
        mark, ports.during_grade = _slow_grade(tmp_path)
        sender = _when(mark, lambda: os.kill(os.getpid(), signal.SIGINT))
        try:
            rc, report = _run(tmp_path, ports)
        finally:
            sender.join(timeout=30)
    finally:
        for sig, handler in old.items():
            signal.signal(sig, handler)
    assert rc == 2 and mark.read_text() == "SIGINT"
    assert "stopped" in [s for s, _ in _steps(report)] and not _lease_dir().exists()


def test_a_second_stop_while_stopping_is_only_a_line(tmp_path, capsys):
    ports = FakePorts(tmp_path)
    mark, ports.during_grade = _slow_grade(tmp_path, stop_s=2.0)  # still stopping when the second stop comes

    def twice():
        os.kill(os.getpid(), signal.SIGTERM)
        time.sleep(0.5)
        os.kill(os.getpid(), signal.SIGTERM)

    old = signal.signal(signal.SIGTERM, rt._on_term)
    sender = _when(mark, twice)
    try:
        rc, report = _run(tmp_path, ports)
    finally:
        sender.join(timeout=30)
        signal.signal(signal.SIGTERM, old)
    assert mark.read_text() == "SIGINT"
    assert rc == 2 and report["verdict"] == "error" and report["ended"] is not None
    assert not _lease_dir().exists()
    assert "the run is already stopping and cleaning up" in capsys.readouterr().err


def test_a_sigterm_during_the_clean_up_never_stops_it(tmp_path, capsys):
    ports = FakePorts(tmp_path)
    stop = ports.stop

    def stop_then_sigterm():
        os.kill(os.getpid(), signal.SIGTERM)
        return stop

    ports.stop = None
    real_run = ports.run

    def run(cmd, env, timeout, abort=None):
        if str(rt.LOAD_SH) in [str(c) for c in cmd] and "stop" in [str(c) for c in cmd]:
            ports.stop = stop_then_sigterm()
        return real_run(cmd, env, timeout, abort)

    ports.run = run
    old = signal.signal(signal.SIGTERM, rt._on_term)
    try:
        rc, report = _run(tmp_path, ports)
    finally:
        signal.signal(signal.SIGTERM, old)
    assert rc == 0 and report["verdict"] == "pass", report
    assert "stopped" not in [s for s, _ in _steps(report)]
    assert "the lease of pp released" in report["steps"][5]["lines"] and not _lease_dir().exists()
    assert "the run is already stopping and cleaning up" in capsys.readouterr().err


def test_an_interrupted_acquire_still_releases_what_it_took(tmp_path):
    ports = FakePorts(tmp_path)
    ports.acquire_then = rt.Stopped()
    rc, report = _run(tmp_path, ports)
    assert rc == 2 and [s for s, _ in _steps(report)] == ["prepare", "stopped", "clean-up"]
    assert report["steps"][2]["lines"] == ["the lease of pp released (its acquire was interrupted)"]
    assert not _lease_dir().exists(), "the holder the interrupted join wrote is released"


def test_a_timed_out_acquire_still_releases_what_it_took(tmp_path):
    ports = FakePorts(tmp_path)
    ports.acquire_then = subprocess.TimeoutExpired("rig_lease_acquire", 30)
    rc, report = _run(tmp_path, ports)
    assert rc == 2 and [s for s, _ in _steps(report)] == ["prepare", "lease", "clean-up"]
    assert report["steps"][1]["lines"] == ["the lease of pp was not answered in 30 s"]
    assert report["steps"][2]["lines"] == ["the lease of pp released (its acquire was interrupted)"]
    assert not _lease_dir().exists(), "the holder the timed-out join wrote is released"


def test_a_second_runner_on_the_same_report_is_refused_and_never_touches_it(tmp_path, capsys):
    out = tmp_path / "report.json"
    live = {"id": "pp-test-1", "venue": "pp", "minutes": 1, "started": "2026-12-19T18:00:00Z", "ended": None,
            "verdict": None, "steps": [{"step": "prepare", "ok": True, "lines": []}]}
    with rt.store.runner_lock(str(out)):
        out.write_text(json.dumps(live))
        assert rt.main(["--venue", "pp", "--minutes", "1", "--out", str(out), "--id", "pp-test-1"],
                       ports=FakePorts(tmp_path)) == 2
        assert json.loads(out.read_text()) == live, "the running runner's report is never overwritten"
        assert rt.store.lock_held(str(out))
    assert f"another runner holds {out}.lock" in capsys.readouterr().err


def test_a_lock_file_unlinked_before_its_flock_is_taken_again(tmp_path, monkeypatch):
    out = str(tmp_path / "report.json")
    real_flock, calls = rt.store.fcntl.flock, []

    def flock(fd, op):
        calls.append(op)
        if len(calls) == 1:  # a dead lock dropped (or a runner's end) between this runner's open and its flock
            os.unlink(out + ".lock")
        return real_flock(fd, op)

    monkeypatch.setattr(rt.store.fcntl, "flock", flock)
    with rt.store.runner_lock(out):
        monkeypatch.setattr(rt.store.fcntl, "flock", real_flock)
        assert len(calls) == 2 and rt.store.lock_held(out), "the lock held is the file at the path"


def test_a_stop_inside_a_shielded_section_waits_for_its_end():
    rt._reset_stop()
    ran = []
    with pytest.raises(rt.Stopped):
        with rt._shielded():
            rt._on_term(signal.SIGTERM, None)  # a child's start or its interruption is never cut
            ran.append("the section ran to its end")
    assert ran == ["the section ran to its end"]
    rt._reset_stop()


def test_a_shield_in_another_thread_never_defers_the_main_threads_stop():
    """The lease's beat runs Ports.run in its own thread: its shields must not swallow the runner's stop."""
    rt._reset_stop()
    inside, done = threading.Event(), threading.Event()

    def beat_like():
        with rt._shielded():
            inside.set()
            done.wait(10)

    t = threading.Thread(target=beat_like)
    t.start()
    try:
        assert inside.wait(10)
        with pytest.raises(rt.Stopped):
            rt._on_term(signal.SIGTERM, None)
    finally:
        done.set()
        t.join(10)
        rt._reset_stop()


def test_a_stop_inside_popen_still_interrupts_the_child_it_started(tmp_path, monkeypatch):
    rt._reset_stop()
    started = {}
    real_popen = rt.subprocess.Popen

    def popen_then_stop(*args, **kwargs):
        child = real_popen(*args, **kwargs)
        started["pid"] = child.pid
        rt._on_term(signal.SIGTERM, None)  # the stop lands after the fork, before Popen returned
        return child

    monkeypatch.setattr(rt.subprocess, "Popen", popen_then_stop)
    try:
        with pytest.raises(rt.Stopped):
            rt.Ports().run(["sleep", "30"], dict(os.environ), 60)
    finally:
        rt._reset_stop()
    with pytest.raises(ProcessLookupError):
        os.killpg(started["pid"], 0)  # the child's group got its SIGINT and is gone


def test_a_stop_at_the_entry_of_the_interrupt_still_interrupts_the_child(monkeypatch):
    """A step ended for another reason (here its time limit) and the first stop lands as the except path enters
    its shield: the child still gets its SIGINT."""
    rt._reset_stop()
    real_shielded, calls, started = rt._shielded, [], {}
    real_popen = rt.subprocess.Popen

    def popen(*args, **kwargs):
        child = real_popen(*args, **kwargs)
        started["pid"] = child.pid
        return child

    def shielded():
        calls.append(1)
        if len(calls) == 2:  # the except path's shield: the stop's handler runs at its entry
            raise rt.Stopped()
        return real_shielded()

    monkeypatch.setattr(rt.subprocess, "Popen", popen)
    monkeypatch.setattr(rt, "_shielded", shielded)
    try:
        with pytest.raises(rt.Stopped):
            rt.Ports().run(["sleep", "30"], dict(os.environ), 0.3)
    finally:
        rt._reset_stop()
    with pytest.raises(ProcessLookupError):
        os.killpg(started["pid"], 0)


def test_a_stop_between_the_first_save_and_the_run_is_a_refusal_in_its_report(tmp_path, monkeypatch):
    def stopped(self):
        raise rt.Stopped()

    monkeypatch.setattr(rt.RigTest, "run", stopped)
    ports = FakePorts(tmp_path)
    rc, report = _run(tmp_path, ports)
    assert rc == 2 and report["verdict"] == "error"
    assert report["steps"] == [{"step": "refused", "ok": False, "lines": ["stopped before the test began"]}]


def test_a_stop_before_the_test_began_is_a_refusal_in_its_report(tmp_path, monkeypatch, capsys):
    real_write, calls = rt.store.rlsc.write_json, []

    def write_json(path, data):
        calls.append(path)
        if len(calls) == 1:  # the first save: a stop that comes before the run
            raise rt.Stopped()
        return real_write(path, data)

    monkeypatch.setattr(rt.store.rlsc, "write_json", write_json)
    ports = FakePorts(tmp_path)
    rc, report = _run(tmp_path, ports)
    assert rc == 2 and report["verdict"] == "error"
    assert report["steps"] == [{"step": "refused", "ok": False, "lines": ["stopped before the test began"]}]
    assert ports.kinds() == [] and not _lease_dir().exists()


def test_the_cli_names_a_stop_that_came_before_the_run(capsys):
    old = {sig: signal.getsignal(sig) for sig in (signal.SIGTERM, signal.SIGINT)}
    real_main = rt.main

    def stopped():
        raise rt.Stopped()

    try:
        rt.main = stopped
        assert rt.cli() == 2
    finally:
        rt.main = real_main
        for sig, handler in old.items():
            signal.signal(sig, handler)
    assert "stopped before the test began" in capsys.readouterr().err


def test_no_command_starts_once_the_lease_is_lost(tmp_path):
    lost = threading.Event()
    lost.set()
    with pytest.raises(rt.LeaseLost):
        rt.Ports().run(["touch", str(tmp_path / "ran")], dict(os.environ), 10, abort=lost)
    assert not (tmp_path / "ran").exists()


# --- prepare ---------------------------------------------------------------------------------------------

@pytest.mark.parametrize("ports_kw, missing", [
    ({"tools_missing": ("sshpass",)}, "missing on this machine: sshpass"),
    ({"websocket": False}, "missing: the Python module websocket (websocket-client)"),
])
def test_a_missing_tool_is_an_error_before_the_lease(tmp_path, ports_kw, missing):
    ports = FakePorts(tmp_path, **ports_kw)
    rc, report = _run(tmp_path, ports)
    assert rc == 2 and report["verdict"] == "error"
    assert _steps(report) == [("prepare", False), ("clean-up", True)]
    assert any(missing in ln for ln in report["steps"][0]["lines"]), report["steps"][0]
    assert not _lease_dir().exists() and ports.kinds() == []


def test_a_missing_login_is_an_error_before_the_lease(tmp_path):
    ports = FakePorts(tmp_path)
    (Path(os.environ["RIG_SECRETS_DIR"]) / "rig-cam-login").unlink()
    rc, report = _run(tmp_path, ports)
    assert rc == 2 and not _lease_dir().exists()
    assert any(ln.startswith("missing: the login rig-cam-login in this account's secret store")
               for ln in report["steps"][0]["lines"]), report["steps"][0]


def test_the_probe_tools_must_carry_ndi_recv_probe(tmp_path):
    ports = FakePorts(tmp_path)
    (tmp_path / "probe-tools" / "ndi-recv-probe").unlink()
    rc, report = _run(tmp_path, ports)
    assert rc == 2 and any("missing: ndi-recv-probe in the probe tools" in ln for ln in report["steps"][0]["lines"])


def test_a_pinned_input_that_cannot_be_fetched_is_an_error(tmp_path):
    ports = FakePorts(tmp_path)

    def broken(name):
        raise rt.rig_artifacts.ArtifactError("https://x has sha256 0, the pin says 1: refused")

    ports.artifact = broken
    rc, report = _run(tmp_path, ports)
    assert rc == 2 and report["steps"][0]["lines"] == ["a pinned input is missing: https://x has sha256 0, the pin "
                                                       "says 1: refused"]


def test_the_box_facts_follow_rig_links_check_and_its_pins_come_from_the_bundle(tmp_path):
    """The replacement of camera-box's venue and pin tests (rig/bin/PROVENANCE.md): rig_links_check.py reads
    both from RIG_MEDIABOX_SCRIPTS, and the runner's box facts dial the boxes by the same rule."""
    scripts = _bundle(tmp_path) / "mediabox-helpers" / "scripts"
    code = ("import json, sys; sys.path.insert(0, sys.argv[1]); import rig_links_check as r; "
            "print(json.dumps({'venue': r.venue('pp'), 'pins': r.pins(), 'here': str(r.HERE)}))")
    p = subprocess.run([sys.executable, "-c", code, str(BIN)], capture_output=True, text=True, timeout=30,
                       env=dict(os.environ, RIG_MEDIABOX_SCRIPTS=str(scripts)))
    assert p.returncode == 0, p.stderr
    got = json.loads(p.stdout)
    assert got["here"] == str(scripts.resolve())
    assert got["pins"] == {"obs": "v0.4.87", "dsync": "1.35.26", "vcapture": "v1.9.1", "intercom-cambox": "v1.9.60",
                           "intercom-hub": "v1.9.63"}
    mine = rt.box_facts(scripts, "pp")
    assert mine["cameras"] == got["venue"]["cameras"] == ["cam1", "cam4", "cam6", "cam7"]
    assert mine["stream"] == got["venue"]["stream"] == "stream-pp.remote.lan"
    assert mine["camera_net"] == got["venue"]["camera_net"] == "10.76.9"
    assert (mine["strih_lan"], mine["ndi_prefix"]) == ("10.77.8.202", "STRIH-PP")
    with pytest.raises(ValueError, match="declare no whole venue 'snv'"):
        rt.box_facts(scripts, "snv")


# --- the load and the grade ------------------------------------------------------------------------------

def test_a_load_that_does_not_start_fails_and_is_still_stopped(tmp_path):
    ports = FakePorts(tmp_path, start=(1, "    stream box: down phones preflight: phones: x gave no picture\n",
                                       "ERROR: [5/8 load] issue 1569: the event load is NOT running\n"))
    rc, report = _run(tmp_path, ports)
    assert rc == 1 and report["verdict"] == "fail"
    assert _steps(report) == [("prepare", True), ("lease", True), ("readiness", True), ("load", False),
                              ("clean-up", True)]
    assert report["steps"][3]["lines"][-1] == "the event load is not running"
    assert any("down phones preflight" in ln for ln in report["steps"][3]["lines"])
    assert ports.kinds()[-1] == "load-stop" and "grade" not in ports.kinds()


def test_a_load_whose_wrapper_refuses_is_an_error(tmp_path):
    ports = FakePorts(tmp_path, start=(2, "", "rig-test-load: STREAM_PW is not set\n"))
    rc, report = _run(tmp_path, ports)
    assert rc == 2 and report["verdict"] == "error"
    assert report["steps"][3]["lines"] == ["rig-test-load: STREAM_PW is not set",
                                           "the load could not be started (rc 2: an input or a login is missing)"]


@pytest.mark.parametrize("stop, line", [
    ((1, "", "ssh: connect to host stream-pp.remote.lan port 22: No route to host\n"), "the load's stop failed (rc 1)"),
    (subprocess.TimeoutExpired("rig-test-load.sh", 300), "the load's stop did not end in 300 s"),
])
def test_a_load_stop_that_fails_fails_the_test_and_the_lease_is_still_released(tmp_path, stop, line):
    ports = FakePorts(tmp_path, stop=stop, totals=None)
    rc, report = _run(tmp_path, ports)
    assert rc == 1 and report["verdict"] == "fail"
    clean = report["steps"][5]
    assert clean["step"] == "clean-up" and not clean["ok"] and line in clean["lines"]
    assert "the lease of pp released" in clean["lines"] and not _lease_dir().exists()


def test_a_clean_up_part_that_raises_never_skips_the_release(tmp_path):
    ports = FakePorts(tmp_path, stop=OSError("[Errno 12] Cannot allocate memory"))
    rc, report = _run(tmp_path, ports)
    assert rc == 1
    clean = report["steps"][5]["lines"]
    assert "the load's stop failed: OSError: [Errno 12] Cannot allocate memory" in clean
    assert "the lease of pp released" in clean and not _lease_dir().exists()


def test_a_grade_fail_names_every_problem(tmp_path):
    ports = FakePorts(tmp_path, grade=(1, {"pass": False, "fails": ["JXS PGM src: 3 damaged pictures"], "notes": []}))
    rc, report = _run(tmp_path, ports)
    assert rc == 1 and report["verdict"] == "fail"
    assert report["steps"][4]["lines"] == ["RIG CHECK pp: FAIL", "FAIL: JXS PGM src: 3 damaged pictures"]
    assert _steps(report)[-2:] == [("clean-up", True), ("load totals", True)]


@pytest.mark.parametrize("grade, first", [
    ((2, None), "the grade refused to run:"),
    ((1, None), "the grade ended without a result (rc 1):"),
    (subprocess.TimeoutExpired("rig_links_check", 1200), f"the grade did not end in {10 * 60 + rt.GRADE_EXTRA_S} s"),
])
def test_a_grade_without_a_verdict_is_an_error_and_the_rig_is_still_cleaned(tmp_path, grade, first):
    ports = FakePorts(tmp_path, grade=grade)
    rc, report = _run(tmp_path, ports)
    assert rc == 2 and report["verdict"] == "error"
    assert report["steps"][4]["step"] == "grade" and report["steps"][4]["lines"][0] == first
    assert _steps(report)[-2:] == [("clean-up", True), ("load totals", True)]
    assert not _lease_dir().exists()


def test_a_load_that_did_not_reach_its_targets_fails_even_when_the_grade_passed(tmp_path):
    totals = TOTALS.replace("bytes=2400000", "bytes=0").replace("cam4 monitor: 5s window: 149 frames = 29.80 fps",
                                                                 "cam4 monitor: (no answer)")
    ports = FakePorts(tmp_path, totals=totals)
    rc, report = _run(tmp_path, ports)
    assert rc == 1 and report["verdict"] == "fail"
    lines = report["steps"][-1]["lines"]
    assert report["steps"][-1]["step"] == "load totals" and not report["steps"][-1]["ok"]
    assert "cam4 monitor received no frames: cam4 monitor: (no answer)" in lines
    assert "phone 2 got no picture: 0 bytes" in lines


def test_a_stop_cleans_up_and_is_an_error(tmp_path):
    ports = FakePorts(tmp_path, grade=rt.Stopped())
    rc, report = _run(tmp_path, ports)
    assert rc == 2 and report["verdict"] == "error"
    assert [s for s, _ in _steps(report)] == ["prepare", "lease", "readiness", "load", "stopped", "clean-up",
                                             "load totals"]
    assert not _lease_dir().exists()


def test_a_bug_is_a_named_line_never_a_traceback_in_the_report(tmp_path):
    ports = FakePorts(tmp_path)
    ports.reads = [RuntimeError("boom")]
    rc, report = _run(tmp_path, ports)
    assert rc == 2 and report["verdict"] == "error"
    assert report["steps"][2] == {"step": "internal", "ok": False, "lines": ["RuntimeError: boom"]}
    assert "Traceback" not in json.dumps(report)
    assert not _lease_dir().exists()


def test_the_partial_report_is_written_after_every_step(tmp_path):
    ports = FakePorts(tmp_path)
    seen = {}
    out = tmp_path / "report.json"

    def look(*a):
        seen.update(json.loads(out.read_text()), lock=rt.store.lock_held(str(out)))

    ports.during_grade = look
    _run(tmp_path, ports)
    assert seen["ended"] is None and seen["verdict"] is None
    assert [s["step"] for s in seen["steps"]] == ["prepare", "lease", "readiness", "load"]
    assert seen["lock"] is True, "the runner holds its report's lock while it runs"
    assert not rt.store.lock_held(str(out)) and not Path(str(out) + ".lock").exists()


# --- the stream PC's OBS after the grade -----------------------------------------------------------------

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


FAKE_OBS = '''"""A stand-in for mediabox's obs_phase2.py: OBS's two outputs in a JSON file ($FAKE_OBS_STATE)."""
import json
import os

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
    s = _load()
    s["calls"].append(rtype)
    if rtype.startswith("Stop") and rtype not in s.get("stop_fails", []) and rtype not in s.get("stop_ignored", []):
        s[OUTPUT[rtype]] = False
    _save(s)
    if rtype in s.get("stop_fails", []):
        raise RuntimeError(rtype + " failed: code 500")
    return {"outputActive": s[OUTPUT[rtype]]} if rtype.startswith("Get") else {}
'''


def _fake_obs(tmp, monkeypatch, **state):
    """The bundle's obs_phase2.py replaced by FAKE_OBS (the stream PC's OBS websocket), its state in a file."""
    scripts = tmp / "mediabox-helpers" / "scripts"
    (scripts / "obs_phase2.py").write_text(FAKE_OBS)
    path = tmp / "obs-state.json"
    path.write_text(json.dumps(dict({"streaming": False, "recording": False, "hosts": [], "calls": []}, **state)))
    monkeypatch.setenv("FAKE_OBS_STATE", str(path))
    return scripts, path


def _obs_outputs(scripts, *args, venue="pp"):
    return subprocess.run([sys.executable, str(OBS_OUTPUTS), "--venue", venue, *args], capture_output=True, text=True,
                          timeout=60, env=dict(os.environ, RIG_MEDIABOX_SCRIPTS=str(scripts)))


def test_obs_outputs_stops_only_what_is_on_on_the_venues_stream_pc(tmp_path, monkeypatch):
    scripts, state = _fake_obs(_bundle(tmp_path), monkeypatch, streaming=True)
    r = _obs_outputs(scripts, "--stop")
    assert r.returncode == 0, r.stderr
    assert json.loads(r.stdout) == {"before": STREAM_ON, "stopped": ["Stream"], "stop_failed": {}, "after": OFF}
    s = json.loads(state.read_text())
    assert set(s["hosts"]) == {"stream-pp.remote.lan"}, "rig_links_check's venue(): the stream PC as dev1 dials it"
    assert "StopStream" in s["calls"] and "StopRecord" not in s["calls"]
    assert "StopStream done" in r.stderr


def test_obs_outputs_without_stop_only_reads(tmp_path, monkeypatch):
    scripts, state = _fake_obs(_bundle(tmp_path), monkeypatch, streaming=True, recording=True)
    r = _obs_outputs(scripts)
    on = {"streaming": True, "recording": True}
    assert r.returncode == 1 and json.loads(r.stdout) == {"before": on, "stopped": [], "stop_failed": {}, "after": on}
    assert not [c for c in json.loads(state.read_text())["calls"] if c.startswith("Stop")]


def test_obs_outputs_names_a_failed_stop_and_an_output_that_stays_on(tmp_path, monkeypatch):
    scripts, _ = _fake_obs(_bundle(tmp_path), monkeypatch, streaming=True, recording=True,
                           stop_fails=["StopStream"], stop_ignored=["StopRecord"])
    r = _obs_outputs(scripts, "--stop", "--wait", "0.5")
    on = {"streaming": True, "recording": True}
    assert r.returncode == 1, r.stderr
    assert json.loads(r.stdout) == {"before": on, "stopped": ["Record"],
                                    "stop_failed": {"Stream": "RuntimeError: StopStream failed: code 500"}, "after": on}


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


def test_the_clean_up_stops_what_the_grade_left_on_and_says_so(tmp_path, monkeypatch):
    ports = FakePorts(tmp_path, obs="real")
    _, state = _fake_obs(tmp_path, monkeypatch, streaming=True)
    rc, report = _run(tmp_path, ports)
    assert rc == 0 and report["verdict"] == "pass", report
    assert ports.kinds() == ["read", "read", "load-start", "grade", "load-stop", "obs"]
    _, cmd, env, lease_held = ports.calls[-1]
    assert cmd == [sys.executable, str(OBS_OUTPUTS), "--venue", "pp", "--stop"]
    assert env["RIG_MEDIABOX_SCRIPTS"] == str(tmp_path / "mediabox-helpers" / "scripts")
    assert lease_held, "OBS is checked while the run still holds the lease"
    clean = report["steps"][5]["lines"]
    assert f"{OBS}: the stream was still on: stopped" in clean and f"{OBS}: stream and record off" in clean, clean
    assert clean.index(f"{OBS}: stream and record off") < clean.index("the lease of pp released")
    s = json.loads(state.read_text())
    assert s["streaming"] is False and "StopStream" in s["calls"]
    assert not _lease_dir().exists()


@pytest.mark.parametrize("obs, line", [
    ((1, {"before": {"streaming": False, "recording": True}, "stopped": ["Record"], "stop_failed": {},
          "after": {"streaming": False, "recording": True}}, ""),
     f"FAIL: {OBS}: the recording was still on: StopRecord sent, it is still on"),
    ((1, {"before": STREAM_ON, "stopped": [], "stop_failed": {"Stream": "RuntimeError: StopStream failed: code 500"},
          "after": STREAM_ON}, ""),
     f"FAIL: {OBS}: the stream was still on: StopStream failed: RuntimeError: StopStream failed: code 500"),
    ((2, None, "obs-outputs: OBS of venue pp could not be read: ConnectionRefusedError: [Errno 111] refused\n"),
     f"FAIL: {OBS} could not be read (rc 2): the stream and the recording may still be on"),
    ((0, "not json", ""), f"FAIL: {OBS} could not be read (rc 0): the stream and the recording may still be on"),
    (subprocess.TimeoutExpired("obs_outputs.py", 90),
     f"FAIL: {OBS} did not answer in 90 s: the stream and the recording may still be on"),
], ids=["stays-on", "stop-failed", "not-read", "not-json", "no-answer"])
def test_the_clean_up_fails_when_an_output_stays_on_or_obs_cannot_be_read(tmp_path, obs, line):
    ports = FakePorts(tmp_path, obs=obs)
    rc, report = _run(tmp_path, ports)
    assert rc == 1 and report["verdict"] == "fail", report
    clean = report["steps"][5]
    assert clean["step"] == "clean-up" and not clean["ok"] and line in clean["lines"], clean
    assert "the lease of pp released" in clean["lines"] and not _lease_dir().exists()


def test_the_clean_up_leaves_obs_alone_when_the_grade_refused_or_never_ran(tmp_path):
    # refused (exit 2): the stream PC was already streaming or recording, so the run started nothing there
    ports = FakePorts(tmp_path / "refused", grade=(2, None),
                      grade_err="rig-links-check: refused, the stream PC is already streaming or recording\n")
    rc, report = _run(tmp_path / "refused", ports)
    assert rc == 2 and "obs" not in ports.kinds()
    clean = report["steps"][5]
    assert clean["step"] == "clean-up" and clean["ok"], clean
    assert f"{OBS}: not touched: the grade refused, so this run started nothing on it" in clean["lines"]
    # never ran: the readiness or the load failed before it
    for name, kw in (("not-ready", {"reads": [_off(), _off(), _off(), _off()]}),
                     ("no-load", {"start": (1, "", "ERROR: the event load is NOT running\n")})):
        ports = FakePorts(tmp_path / name, **kw)
        _, report = _run(tmp_path / name, ports)
        assert "grade" not in ports.kinds() and "obs" not in ports.kinds(), name
        assert not any("OBS" in ln for s in report["steps"] for ln in s["lines"]), report


IGNORING_CHILD = """import signal, sys, time
from pathlib import Path
signal.signal(signal.SIGINT, signal.SIG_IGN)  # a grade that never gets to its finally: SIGKILL after the grace
Path(sys.argv[1]).write_text("started")
time.sleep(60)
"""


def test_a_grade_killed_mid_run_still_gets_the_obs_check(tmp_path, monkeypatch):
    monkeypatch.setattr(rt, "INTERRUPT_GRACE_S", 0.5)
    ports = FakePorts(tmp_path, obs=(0, {"before": STREAM_ON, "stopped": ["Stream"], "stop_failed": {}, "after": OFF},
                                     ""))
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
    assert ports.kinds()[-2:] == ["load-stop", "obs"] and ports.calls[-1][1][-1] == "--stop"
    clean = report["steps"][5]
    assert clean["ok"] and f"{OBS}: the stream was still on: stopped" in clean["lines"], clean
    assert not _lease_dir().exists()


def test_a_lost_lease_reads_obs_but_never_stops_it(tmp_path):
    """The lease is no longer this run's: an output on may be the new holder's (an event may be live)."""
    ports = FakePorts(tmp_path, obs=(1, {"before": STREAM_ON, "stopped": [], "stop_failed": {}, "after": STREAM_ON},
                                     ""))
    mark, ports.during_grade = _slow_grade(tmp_path)
    releaser = _when(mark, lambda: _bash_lease('rig_lease_release "$@"', "pp-test-1"))
    venues = rt.store.load_venues()
    report = rt.RigTest(ports, "pp-test-1", "pp", 10, venues["pp"], str(tmp_path / "r.json"), beat_every=0.1).run()
    releaser.join(timeout=30)
    assert report["verdict"] == "error"
    obs = [c for c in ports.calls if c[0] == "obs"]
    assert len(obs) == 1 and obs[0][1] == [sys.executable, str(OBS_OUTPUTS), "--venue", "pp"], obs
    clean = report["steps"][5]
    assert f"FAIL: {OBS}: the stream is on, not stopped: the lease is no longer this run's" in clean["lines"], clean


# --- the load totals and the load's own lib --------------------------------------------------------------

def test_load_totals_read_the_libs_own_report():
    step = rt.load_totals(TOTALS, ["cam1", "cam4"], 2)
    assert step.ok and step.lines == ["cam1 monitor: 30.00 fps", "cam4 monitor: 29.80 fps", "2 phone(s): 4900000 bytes",
                                      "shading: 1800 previews, 0 errors"]
    assert rt.load_totals("", ["cam1"], 1).lines == ["cam1 monitor received no frames: no line in the totals",
                                                     "phone 1 got no picture: no line in the totals",
                                                     "the shading panel got no preview: no line in the totals",
                                                     "1 phone(s): 0 bytes"]
    bad = rt.load_totals(TOTALS.replace("previews=1800", "previews=0"), [], 0)
    assert not bad.ok and bad.lines[0].startswith("the shading panel got no preview: shading: previews=0")


def test_the_planned_load_comes_from_the_start_line():
    assert rt.planned_load(STARTED) == (["cam1", "cam4"], 2)
    assert rt.planned_load("cambox monitors on none ('X (interkom)'), 0 phone(s)") == ([], 0)


def test_the_wrapper_starts_and_stops_the_libs_load_on_dev1s_camera_net(tmp_path):
    """rig-test-load.sh for real: the venue's cameras dialled on RIG_TEST_CAMERA_NET (10.76.9.x for Poprad), the
    load's totals afterwards read by the runner as passing."""
    env, probe_dir, cam, st, out = load_base._rig(tmp_path)
    env.update(RIG_MEDIABOX_SCRIPTS=str(CAMSET.parent), CAMERA_ACTIVE_SET="cam1 cam4 cam6",
               E2E_LOAD_INTERKOM_SOURCE="STRIH-PP (interkom)", RIG_TEST_CAMERA_NET="10.76.9")
    start = subprocess.run(["bash", str(rt.LOAD_SH), "start", str(out), "127.0.0.9", "127.0.0.8", str(probe_dir), "60"],
                           capture_output=True, text=True, env=env, timeout=120)
    try:
        assert start.returncode == 0, start.stdout + start.stderr
        assert (out / "e2e-load.state").read_text().splitlines() == ["cam cam1 10.76.9.61", "cam cam4 10.76.9.64",
                                                                    "stream 127.0.0.8"]
        assert rt.planned_load(start.stdout) == (["cam1", "cam4"], 1)
    finally:
        stop = subprocess.run(["bash", str(rt.LOAD_SH), "stop", str(out)], capture_output=True, text=True, env=env,
                              timeout=120)
    assert stop.returncode == 0, stop.stdout + stop.stderr
    step = rt.load_totals((out / "e2e-load.txt").read_text(), ["cam1", "cam4"], 1)
    assert step.ok, step.lines


def test_the_wrapper_refuses_without_its_inputs(tmp_path):
    env = {k: v for k, v in os.environ.items() if k not in ("CAM_PW", "STREAM_PW")}
    r = subprocess.run(["bash", str(rt.LOAD_SH), "stop", str(tmp_path)], capture_output=True, text=True, env=env,
                       timeout=30)
    assert r.returncode == 2 and "RIG_MEDIABOX_SCRIPTS is not set" in r.stderr
    r = subprocess.run(["bash", str(rt.LOAD_SH), "bogus", "x"], capture_output=True, text=True, timeout=30,
                       env=dict(env, RIG_MEDIABOX_SCRIPTS=str(CAMSET.parent), CAMERA_ACTIVE_SET="cam1",
                                E2E_LOAD_INTERKOM_SOURCE="X", CAM_PW="a", STREAM_PW="b"))
    assert r.returncode == 2 and "usage:" in r.stderr


# --- the command line ------------------------------------------------------------------------------------

@pytest.mark.parametrize("argv, words", [
    (["--venue", "xx"], "unknown venue 'xx' (known: pp)"),
    (["--venue", "pp", "--minutes", "0"], "--minutes must be 1..30"),
    (["--venue", "pp", "--minutes", "31"], "--minutes must be 1..30"),
    (["--venue", "pp", "--id", "Bad Id"], "bad id 'Bad Id'"),
])
def test_the_command_line_refuses_before_touching_anything(tmp_path, capsys, argv, words):
    ports = FakePorts(tmp_path)
    assert rt.main(argv + ["--out", str(tmp_path / "r.json")], ports=ports) == 2
    assert words in capsys.readouterr().err
    assert not (tmp_path / "r.json").exists() and ports.kinds() == []


def test_a_refusal_of_a_run_the_server_named_is_written_into_its_report(tmp_path, capsys):
    ports = FakePorts(tmp_path)
    out = tmp_path / "pp-x.json"
    assert rt.main(["--venue", "pp", "--minutes", "45", "--id", "pp-x", "--out", str(out)], ports=ports) == 2
    report = json.loads(out.read_text())
    assert report["verdict"] == "error" and report["ended"] is not None
    assert report["steps"] == [{"step": "refused", "ok": False, "lines": ["--minutes must be 1..30"]}]


def test_the_logins_default_to_the_accounts_secret_store_by_name(monkeypatch):
    monkeypatch.delenv("RIG_SECRETS_DIR")
    assert rt._secret_file("rig-cam-login") == os.path.join(os.path.expanduser("~"), ".secrets", "rig-cam-login")


def test_the_default_report_goes_to_the_report_dir(tmp_path):
    ports = FakePorts(tmp_path)
    assert rt.main(["--venue", "pp", "--minutes", "1"], ports=ports) == 0
    reports = list(Path(os.environ["RIG_TEST_DIR"]).glob("pp-*.json"))
    assert len(reports) == 1 and json.loads(reports[0].read_text())["verdict"] == "pass"


def test_the_entry_runs_the_runner_of_its_own_release():
    r = subprocess.run([str(BIN / "rig-test"), "--venue", "nowhere"], capture_output=True, text=True, timeout=30)
    assert r.returncode == 2 and "unknown venue 'nowhere'" in r.stderr
