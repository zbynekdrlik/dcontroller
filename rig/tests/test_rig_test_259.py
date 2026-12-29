"""dcontroller#259 step 3 -- the on-demand rig test's runner (rig/bin/rig-test, rig_test.py).

What reaches a network or a box is a stand-in (`FakePorts`: the venue's readiness answers, the load's start and
stop, the grade); the lease is the real rig/lib/rig-lease.sh on the test's own lease dir (conftest), so a lease
taken, refused, beaten, lost and released is the real one. The load wrapper runs for real too, against camera-box's
fake sshpass (test_e2e_production_load_1569.py's), so the venue's camera addresses and the totals are the lib's own.
"""
from __future__ import annotations

import http.client
import http.server
import json
import os
import shutil
import signal
import ssl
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
OBS_SCENE = BIN / "obs_scene.py"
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
STRIH_STREAM_DEV_SCENE=clip
"""
STARTED = ("[5/8 load] issue 1569: the event load for 900s -- cambox monitors on cam1 cam4 ('STRIH-PP (interkom)'), "
           "2 phone(s) on the hub MJPEG (phones on http://10.77.8.202:8790/interkom.mjpeg), the shading panel + "
           "active shading over: cam1 cam4 cam6 cam7 (panel http://10.77.8.202:8770)\n"
           "    cam1 monitor: ok display\n    cam4 monitor: ok display\n"
           "    stream box: ok phones;ok shading;\n    ok: the event load runs (issue 1569)\n")
# ndi-recv-probe's last line: `rate: …` when it is stopped inside its run (as the load's stop does), `TOTAL: …` at its end
TOTALS = ("cam1 monitor: rate: 30.0 fps (150 frames / 5.01s)\n"
          "cam4 monitor: TOTAL: 8940 frames in 300.00s active = 29.80 fps\n"
          "stream box stream-pp.remote.lan:\nphones: viewer 1 connections=120 bytes=2500000\n"
          "phones: viewer 2 connections=120 bytes=2400000\n"
          "shading: previews=1800 preview_errors=0 steps=300 step_errors=0 skipped=40\n")
READY = {"items": [{"name": "stage display", "state": "ok", "why": "health ok"},
                   {"name": "resolume-pp", "state": "ok", "why": "1500 frames received in the newest read"}]}
OFF = {"streaming": False, "recording": False}
STREAM_ON = {"streaming": True, "recording": False}
OBS = "the stream PC's OBS"


def obs_answer(before, after, stopped=(), stop_failed=None, off_after=None, error=None):
    """obs_outputs.py's JSON (rig/bin/obs_outputs.py holds its contract)."""
    return {"before": before, "stopped": list(stopped), "stop_failed": stop_failed or {}, "off_after": off_after or {},
            "after": after, "error": error}


OBS_OFF = obs_answer(OFF, OFF)
# restreamer's contract v2 status on the stream PC, as read on stream-snv 19.12.2026
NO_EVENT = {"app": "restreamer", "contract": 2, "ingest_listening": True, "event_live": False}


def _bundle(tmp: Path) -> Path:
    """A helper bundle of mediabox's shape: the PP box facts, camera-set.sh, an obs_phase2.py and the pins."""
    scripts = tmp / "mediabox-helpers" / "scripts"
    (scripts / "strih-boxes").mkdir(parents=True)
    (scripts / "strih-boxes" / "strih-pp.env").write_text(STRIH_PP)
    (scripts / "strih-boxes" / "stream-pp.env").write_text(STREAM_PP)
    shutil.copy(CAMSET, scripts / "camera-set.sh")
    (scripts / "obs_phase2.py").write_text("raise SystemExit('obs_phase2 stand-in: never run in a test')\n")
    (scripts / "stream_dev_scene.py").write_text('STREAM_DEV_SCENE = "Development"\n')
    (scripts / "obs-release.pin").write_text("OBS_RELEASE_TAG=v0.4.87\n")
    (scripts / "capture-release.pin").write_text("CAPTURE_RELEASE_TAG=v1.9.1\n")
    (scripts / "cambox-intercom-release.pin").write_text("INTERCOM_CAMBOX_RELEASE_TAG=v1.9.60\n")
    (scripts / "intercom-release.pin").write_text("INTERCOM_RELEASE_TAG=v1.9.63\n")
    (scripts / "dantesync-version-gate.sh").write_text('DANTESYNC_VERSION_PIN="${DANTESYNC_VERSION_PIN:-1.35.26}"\n')
    probe = tmp / "probe-tools"
    probe.mkdir()
    (probe / "ndi-recv-probe").write_text("#!/bin/sh\nexit 0\n")
    phone = tmp / "intercom-phone"
    phone.mkdir()
    (phone / "intercom-phone").write_text("#!/bin/sh\nexit 0\n")
    return tmp


class FakePorts(rt.Ports):
    """The outside world of a run: scripted readiness reads, load start/stop and grade; a clock that moves only
    when the run sleeps; the lease commands run for real."""

    def __init__(self, tmp: Path, reads=None, start=(0, STARTED, ""), stop=(0, "[load] stopped\n", ""), totals=TOTALS,
                 grade=None, tools_missing=(), websocket=True, grade_err=None, obs_pre=(0, OBS_OFF, ""),
                 obs=(0, OBS_OFF, ""), scene=(0, "the scene 'POST' changed to 'Development' for the test\n", ""),
                 scene_back=(0, "the scene is back on 'POST'\n", ""), event=(NO_EVENT,)):
        self.tmp = tmp if (tmp / "mediabox-helpers").exists() else _bundle(tmp)
        # obs_scene.py's take (SCENE) and restore (SCENE_BACK): (rc, stdout, stderr) or an exception; SCENE "real"
        # runs both. A take that changed something leaves its file, as the script does
        self.scene, self.scene_back = scene, scene_back
        self.reads = list(reads if reads is not None else [READY, READY])
        self.start, self.stop, self.totals = start, stop, totals
        self.grade = grade if grade is not None else (0, {"pass": True, "fails": [], "notes": ["cam4: 1 captured frames lost"]})
        self.grade_err = grade_err
        # obs_outputs.py before the load and before the grade (OBS_PRE, a list = one for each) and after the grade
        # (OBS): (rc, its JSON or raw stdout, stderr), an exception, or "real" (the script runs, against the
        # bundle's obs_phase2.py); EVENT: restreamer's answers (the last one stays)
        self.event = list(event)
        self.obs_pre, self.obs = obs_pre, obs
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
        self.hub = "1.9.77"  # the version of the strih's intercom hub; None = no answer
        self.pictures = {}  # a camera's address -> its whole video status
        self.displays = {}  # a camera's address -> its video status' `display`s, one per read (the last one stays)

    def artifact(self, name):
        return {n: self.tmp / n for n in ("mediabox-helpers", "probe-tools", "intercom-phone")}[name]

    def http_json(self, url, timeout, address=None):
        if url == "http://stream-pp.remote.lan:8910/api/status":
            self.calls.append(("event", url))
            got = self.event.pop(0) if len(self.event) > 1 else self.event[0]
            if isinstance(got, BaseException):
                raise got
            return got
        if url.endswith(":8790/api/state"):
            if self.hub is None:
                raise OSError("no route")
            return {"version": self.hub}
        if url.endswith(":8896/video.json"):
            cam = url.split("/")[2].split(":")[0]
            if cam in self.pictures:
                return self.pictures[cam]
            got = self.displays.get(cam, [])
            if not got:
                raise OSError("no route")
            return {"display": got.pop(0) if len(got) > 1 else got[0]}
        self.calls.append(("read", url, address))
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
            got = self.obs_pre if "grade" not in self.kinds() else self.obs
            if isinstance(got, list):
                got = got[self.kinds().count("obs")]
            self.calls.append(("obs", cmd, env, _lease_dir().exists()))
            if got == "real":
                return super().run(cmd, env, timeout, abort)
            if isinstance(got, BaseException):
                raise got
            rc, answer, err = got
            return rt.Result(rc, answer if isinstance(answer, str) else json.dumps(answer) if answer else "", err)
        if str(OBS_SCENE) in cmd:
            do = cmd[cmd.index(str(OBS_SCENE)) + 1]
            self.calls.append((f"scene-{do}", cmd, env, _lease_dir().exists(), abort))
            if self.scene == "real":
                return super().run(cmd, env, timeout, abort)
            got = self.scene if do == "take" else self.scene_back
            if do == "take" and (isinstance(got, BaseException) or got[0] != 2):
                Path(cmd[cmd.index("--state") + 1]).write_text('{"program": "POST", "preview": null}')
            if isinstance(got, BaseException):
                raise got
            return rt.Result(*got)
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
    assert set(report) == {"id", "venue", "kind", "minutes", "started", "ended", "verdict", "steps"}
    assert report["id"] == "pp-test-1" and report["venue"] == "pp" and report["minutes"] == 10
    assert report["kind"] == "test"
    release = Path(rt.__file__).resolve().parents[1].name  # an old server runs an old release (dcontroller#329)
    assert report["steps"][0]["lines"][0] == f"rig tools: {release}"
    assert report["started"].endswith("Z") and report["ended"].endswith("Z") and report["ended"] >= report["started"]
    for s in report["steps"]:
        assert set(s) == {"step", "ok", "lines"} and all(isinstance(x, str) for x in s["lines"])
    assert ports.kinds() == ["read", "read", "obs", "event", "load-start", "obs", "event", "scene-take", "event", "grade",
                             "obs", "scene-restore", "load-stop"]
    assert ports.calls[10][1][-1] == "--until-off", "a grade that ended by itself: OBS is only read after it"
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
    assert rt.CLEANUP_S >= rt.STOP_TIMEOUT_S + rt.OBS_TIMEOUT_S + 2 * rt.LEASE_TIMEOUT_S
    assert rt.HOLD_EXTRA_S >= (rt.READ_BUDGET_S + rt.LOAD_TIMEOUT_S + rt.OBS_TIMEOUT_S + rt.GRADE_EXTRA_S
                               + rt.CLEANUP_S)
    assert rt.LOAD_EXTRA_S >= rt.GRADE_EXTRA_S, "the load must outlast the grade"
    assert "rig test of pp" in h["reason"]
    assert h["no_copies"] is True, "a background copy would cost the pictures it measures (#400)"


# --- readiness -------------------------------------------------------------------------------------------

def _off(name="stage display", why="no answer for 30 s"):
    return {"items": [dict(READY["items"][1]), {"name": name, "state": "off", "why": why}]}


def test_a_thing_not_ready_fails_the_test_by_name_and_the_load_still_runs(tmp_path):
    ports = FakePorts(tmp_path, reads=[_off(), _off(), _off(), _off()])
    rc, report = _run(tmp_path, ports)
    assert rc == 1 and report["verdict"] == "fail"
    assert _steps(report) == [("prepare", True), ("lease", True), ("readiness", False), ("load", True),
                              ("grade", True), ("clean-up", True), ("load totals", True)]
    lines = report["steps"][2]["lines"]
    assert "stage display: off (no answer for 30 s)" in lines and "ready: resolume-pp" in lines
    assert not _lease_dir().exists()


def test_a_camera_that_is_not_ready_gets_no_load(tmp_path):
    ports = FakePorts(tmp_path, reads=[_off("cam4", "no answer")] * 4)
    rc, report = _run(tmp_path, ports)
    assert rc == 1 and report["verdict"] == "fail"
    _, _, env = next(c for c in ports.calls if c[0] == "load-start")
    assert env["CAMERA_ACTIVE_SET"] == "cam1 cam4 cam6 cam7" and env["PREFLIGHT_EXCLUDED_CAMS"] == "cam4"
    load = next(s for s in report["steps"] if s["step"] == "load")
    assert load["ok"] and load["lines"][0] == "not ready, so without load: cam4"


def _sends(black=True, connected=True, sink="strih.lan:7004", seen="2026-12-28T10:24:02Z", kind="jxs"):
    return {"black": black, "read_at": "2026-12-28T10:24:06Z", "capture_window_at": seen,
            "connections": [{"kind": kind, "direction": "out", "connected": connected, "sink": sink}]}


@pytest.mark.parametrize("sink", ["strih.lan:7004", "10.77.8.202:7004"])
def test_a_camera_that_is_only_switched_off_gets_the_load_and_fails_the_test(tmp_path, sink):
    """Its box runs and sends, the picture is black: PP's cameras are on during a service only, when nothing is tested."""
    ports = FakePorts(tmp_path, reads=[_screens("cam4", "cam6", cam4="idle", cam6="idle")] * 4)
    ports.pictures = {"10.76.9.64": _sends(sink=sink)}
    rc, report = _run(tmp_path, ports)
    assert rc == 1 and report["verdict"] == "fail", "the camera is still not ready"
    _, _, env = next(c for c in ports.calls if c[0] == "load-start")
    assert env["PREFLIGHT_EXCLUDED_CAMS"] == "cam6" and env["E2E_LOAD_DISPLAY_CAMS"] == "cam4"
    load = next(s for s in report["steps"] if s["step"] == "load")
    assert load["ok"] and load["lines"][:2] == ["not ready, so without load: cam6", "a black picture, loaded all the same: cam4"]


@pytest.mark.parametrize("status", [
    _sends(black=False), _sends(connected=False), _sends(sink="dev1.lan:7999"), _sends(sink=None), _sends(kind="ndi"),
    _sends(seen="2026-12-28T10:20:00Z"), _sends(seen=None), dict(_sends(), connections=5), dict(_sends(), connections=[]),
    {"black": True}, [], {}])
def test_a_camera_whose_box_does_not_send_its_black_picture_to_the_strih_gets_no_load(tmp_path, status):
    ports = FakePorts(tmp_path, reads=[_off("cam4", "health bad")] * 4)
    ports.pictures = {"10.76.9.64": status}
    _run(tmp_path, ports)
    _, _, env = next(c for c in ports.calls if c[0] == "load-start")
    assert env["PREFLIGHT_EXCLUDED_CAMS"] == "cam4"


def test_a_camera_not_ready_in_any_of_reads_that_disagree_gets_no_load(tmp_path):
    ports = FakePorts(tmp_path, reads=[_off("cam4", "no answer") if i % 2 == 0 else READY for i in range(30)])
    rc, report = _run(tmp_path, ports)
    assert rc == 1 and report["verdict"] == "fail"
    _, _, env = next(c for c in ports.calls if c[0] == "load-start")
    assert env["PREFLIGHT_EXCLUDED_CAMS"] == "cam4"


def _screens(*cams, state="ok", **others):
    """An answer whose event set names the cameramen's monitors on CAMS; OTHERS: a camera's own item by state."""
    return {"items": [{"name": f"{c} cameraman screen", "state": state, "why": "", "read": {"kind": "screen", "target": c}}
                      for c in cams] + [{"name": c, "state": s, "why": ""} for c, s in others.items()]}


@pytest.mark.parametrize("answer,displays,phones", [
    (_screens("cam6"), "cam6", "3"),
    (_screens("cam6", "cam1"), "cam1 cam6", "2"),
    (_screens("cam6", state="off"), "cam6", "3"),  # the monitor is off, its camera is on: the event has it
    (_screens("cam6", cam6="off"), "none", "3"),  # its camera is off: no monitor, and nobody else gets one
    (_screens("cam6", cam4="off"), "cam6", "3"),  # a phone pulls from the hub: its camera may be off
    (_screens("cam9"), "cam1 cam4", "2"),  # not a camera of this venue: the first two have one
    (_screens(cam1="off"), "cam4 cam6", "2"),  # none named: the first two that are ready
])
def test_the_event_set_says_who_watches_on_a_monitor_and_everybody_else_has_a_phone(tmp_path, answer, displays, phones):
    ports = FakePorts(tmp_path, reads=[answer] * 4)
    _run(tmp_path, ports)
    _, _, env = next(c for c in ports.calls if c[0] == "load-start")
    assert (env.get("E2E_LOAD_DISPLAY_CAMS"), env.get("E2E_LOAD_PHONES")) == (displays, phones)


@pytest.mark.parametrize("hub, program", [("2.0.4", True), ("10.0.0", True), ("1.9.77", False), (None, False), ("x", False)])
def test_the_phones_take_their_picture_the_way_the_strihs_hub_gives_it(tmp_path, hub, program):
    """SNV, 25.12.2026 21:05: the hub beside vswitcher (2.0.4) has no MJPEG, it answers 404: a phone's picture is in
    its call. The hub beside OBS (PP, 1.9.77) has only the MJPEG."""
    ports = FakePorts(tmp_path)
    ports.hub = hub
    _run(tmp_path, ports)
    _, _, env = next(c for c in ports.calls if c[0] == "load-start")
    assert env.get("E2E_LOAD_PHONE_BIN") == (str(tmp_path / "intercom-phone" / "intercom-phone") if program else None)


def test_the_phone_program_must_be_in_its_pinned_input(tmp_path):
    ports = FakePorts(tmp_path)
    (tmp_path / "intercom-phone" / "intercom-phone").unlink()
    rc, report = _run(tmp_path, ports)
    assert rc == 2 and any("missing: the phone program" in ln for ln in report["steps"][0]["lines"]), report["steps"][0]


IN_CALL = ("stream box stream-pp.remote.lan:\n"
           "phone=1 pictures={} skipped=0 longest_pause_ms=120 video_kbps=4010 lost_packets=0 packets=300000 sound=30000 reconnects={}\n"
           "phone=2 pictures=18020 skipped=1 longest_pause_ms=340 video_kbps=4005 lost_packets=2 packets=300100 sound=30000 reconnects=0\n"
           "shading: previews=1800 preview_errors=0 steps=300 step_errors=0 skipped=40\n")


@pytest.mark.parametrize("pictures, reconnects, fail", [
    (18000, 0, None),
    (15000, 0, None),
    (14999, 0, "phone 1 got 14999 pictures in at least 600 s, 0 reconnects"),
    (18000, 1, "phone 1 got 18000 pictures in at least 600 s, 1 reconnects"),
    (0, 0, "phone 1 got 0 pictures in at least 600 s, 0 reconnects"),
])
def test_a_phone_in_the_call_has_its_picture_over_the_whole_load(tmp_path, pictures, reconnects, fail):
    """25 of 30 pictures a second and no reconnect: camera-box's own measure (its vswitcher_e2e_judge.py)."""
    ports = FakePorts(tmp_path, totals=IN_CALL.format(pictures, reconnects),
                      start=(0, "cambox monitors on none ('STRIH-PP (interkom)'), 2 phone(s) in the call of the hub\n", ""))
    ports.hub = "2.0.4"
    ports.during_grade = lambda *a: ports.sleep(600)
    _, report = _run(tmp_path, ports)
    totals = report["steps"][-1]
    assert totals["step"] == "load totals" and totals["ok"] is (fail is None), totals
    assert f"2 phone(s) in the call: {pictures}, 18020 pictures, the longest pause 340 ms" in totals["lines"], totals
    if fail:
        assert fail in totals["lines"], totals


def test_a_phone_in_the_call_that_says_nothing_got_no_picture():
    step = rt.load_totals("phone=1 pictures=x reconnects=0\n", [], 2)
    assert step.lines[:2] == ["phone 1 got no picture: no line in the totals", "phone 2 got no picture: no line in the totals"]


def _shown(frames, state="receiving", **more):
    return {"state": state, "frames_presented": frames, "source": "STRIH-PP (interkom)", **more}


@pytest.mark.parametrize("displays,ok,line", [
    ([_shown(100), _shown(18100)], True, "cam6 monitor (the cameraman's own): 30.0 fps"),
    ([_shown(100, "camera_info"), _shown(18100, "camera_info")], True, "cam6 monitor (the cameraman's own): 30.0 fps"),
    ([_shown(100, "camera_info"), _shown(18100)], True, "cam6 monitor (the cameraman's own): 30.0 fps"),
    ([_shown(100), _shown(100)], False, "cam6 monitor (the cameraman's own) got no picture under load"),
    ([_shown(100), _shown(9100, "connecting")], False, "cam6 monitor (the cameraman's own): connecting at the end of the load"),
    ([_shown(100), _shown(50)], False, "cam6 monitor (the cameraman's own): its counter fell from 100 to 50, vcapture restarted"),
    ([_shown(100), None], False, "cam6 monitor (the cameraman's own) was not read at the end of the load"),
])
def test_a_monitor_that_really_shows_the_intercom_is_the_load_and_gets_no_second_receiver(tmp_path, displays, ok, line):
    """Two NDI receivers on one host share UDP 5960: the kernel gives the picture to one of them (cam5, 23.12.2026)."""
    ports = FakePorts(tmp_path, reads=[_screens("cam6")] * 4,
                      start=(0, "cambox monitors on none ('STRIH-PP (interkom)'), 2 phone(s)\n", ""))
    ports.displays["10.76.9.66"] = displays
    ports.during_grade = lambda *a: ports.sleep(600)
    _, report = _run(tmp_path, ports)
    _, _, env = next(c for c in ports.calls if c[0] == "load-start")
    assert (env["E2E_LOAD_DISPLAY_CAMS"], env["E2E_LOAD_PHONES"]) == ("none", "3")
    totals = report["steps"][-1]
    assert totals["step"] == "load totals" and totals["ok"] is ok and line in totals["lines"], totals
    assert report["verdict"] == ("pass" if ok else "fail")


def test_a_monitor_that_shows_nothing_gets_the_stand_in(tmp_path):
    ports = FakePorts(tmp_path, reads=[_screens("cam6")] * 4)
    ports.displays["10.76.9.66"] = [_shown(0, "searching")]
    _run(tmp_path, ports)
    _, _, env = next(c for c in ports.calls if c[0] == "load-start")
    assert env["E2E_LOAD_DISPLAY_CAMS"] == "cam6"


def test_a_monitor_only_one_of_disagreeing_reads_names_is_loaded(tmp_path):
    ports = FakePorts(tmp_path, reads=[_screens("cam6") if i % 2 == 0 else READY for i in range(30)])
    _run(tmp_path, ports)
    _, _, env = next(c for c in ports.calls if c[0] == "load-start")
    assert env["E2E_LOAD_DISPLAY_CAMS"] == "cam6" and env["E2E_LOAD_PHONES"] == "3"


def test_with_no_camera_ready_for_the_load_the_links_are_graded_without_it(tmp_path):
    ports = FakePorts(tmp_path, reads=[_off("cam4", "no answer")] * 4,
                      start=(1, "", "e2e-load: no strih camera to load\n"))
    rc, report = _run(tmp_path, ports)
    assert rc == 1 and report["verdict"] == "fail"
    assert [s for s, _ in _steps(report)] == ["prepare", "lease", "readiness", "load", "grade", "clean-up"]
    load = report["steps"][3]
    assert not load["ok"] and load["lines"][0] == "not ready, so without load: cam4"
    assert load["lines"][-1] == "no camera is ready for the load: the links are graded without it"


def test_a_readiness_that_is_not_read_ends_the_run_with_nothing_loaded(tmp_path):
    for number, reads in enumerate(([OSError("no route")] * 9, [{"items": []}] * 9, [{"no": "items"}] * 9)):
        ports = FakePorts(tmp_path, reads=reads)
        rc, report = _run(tmp_path, ports)
        assert rc == 1 and report["verdict"] == "fail", number
        assert _steps(report) == [("prepare", True), ("lease", True), ("readiness", False), ("clean-up", True)], number
        assert "load-start" not in ports.kinds() and "grade" not in ports.kinds()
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
    assert not step.ok and step.lines[0] == ("the reads did not agree in 90 s (10 reads), changed: stage display (off, ok); the last read:")


def test_a_readiness_that_answers_only_now_and_then_says_so(tmp_path):
    ports = FakePorts(tmp_path)
    ports.reads = [READY if i % 2 else OSError("timed out") for i in range(30)]
    step = rt.readiness(ports, "http://pp/api/readiness")
    assert step.lines[0] == "the reads did not agree in 90 s (10 reads), 5 without an answer; the last read:"
    ports.reads = [_screens("cam6") if i % 2 else _screens() for i in range(30)]
    step = rt.readiness(ports, "http://pp/api/readiness")
    assert "changed: cam6 cameraman screen (not named, ok)" in step.lines[0]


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
    # a URL given by hand is dialled as it is: the venue's address belongs to the venue's own URL
    assert ("read", "http://elsewhere:1/api/readiness", None) in ports.calls


def test_the_venues_readiness_is_read_from_the_box_itself_at_its_address(tmp_path):
    """19.12.2026: the facts named a forwarder somebody starts by hand (companion-pp:18797), so a run failed
    whenever it was not up. The box serves its page itself over TLS on the venue's LAN (dcontroller#247)."""
    ports = FakePorts(tmp_path)
    _run(tmp_path, ports)
    facts = rt.store.load_venues()["pp"]
    assert facts["readiness_url"].startswith("https://") and facts["readiness_address"]
    reads = {c[1:] for c in ports.calls if c[0] == "read"}
    assert reads == {(facts["readiness_url"], facts["readiness_address"])}


def test_a_venue_box_that_does_not_answer_is_named_with_its_address(tmp_path):
    ports = FakePorts(tmp_path)
    ports.reads = [OSError("timed out")]
    step = rt.readiness(ports, "https://dc.example/api/readiness", address="10.0.0.9")
    assert not step.ok and step.lines == ["the venue's dcontroller (https://dc.example/api/readiness at 10.0.0.9) "
                                          "does not answer: OSError: timed out"]


def test_a_certificate_that_does_not_check_is_no_answer_not_bad_json(tmp_path):
    ports = FakePorts(tmp_path)  # ssl.SSLCertVerificationError is an OSError AND a ValueError
    ports.reads = [ssl.SSLCertVerificationError("certificate verify failed")]
    assert "does not answer: SSLCertVerificationError" in rt.readiness(ports, "https://x/api/readiness").lines[0]


class _Box(http.server.BaseHTTPRequestHandler):
    """A venue box's TLS side: its readiness, and the Host it was asked for."""
    hosts: list = []

    def do_GET(self):
        self.hosts.append(self.headers["Host"])
        code = 200 if self.path == "/api/readiness" else 404
        body = json.dumps(READY).encode() if code == 200 else b'{"error": "no such page"}'
        self.send_response(code)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):  # noqa: N802
        """A command that says what it is to be answered."""
        type(self).hosts.append(self.headers["Host"])
        code, answer = json.loads(self.rfile.read(int(self.headers["Content-Length"])))["answer"]
        self.send_response(code)
        self.end_headers()
        self.wfile.write(json.dumps(answer).encode())

    def log_message(self, *a):
        pass


@pytest.fixture
def tls_box(tmp_path, monkeypatch):
    """An HTTPS server on 127.0.0.1 with a certificate for dc.example, which this process trusts."""
    cert, key = tmp_path / "cert.pem", tmp_path / "key.pem"
    subprocess.run(["openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1", "-nodes",
                    "-keyout", str(key), "-out", str(cert), "-days", "2", "-subj", "/CN=dc.example",
                    "-addext", "subjectAltName=DNS:dc.example"], check=True, capture_output=True)
    monkeypatch.setenv("SSL_CERT_FILE", str(cert))
    _Box.hosts = []
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), _Box)
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    ctx.load_cert_chain(cert, key)
    server.socket = ctx.wrap_socket(server.socket, server_side=True)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    yield server.server_address[1]
    server.shutdown()
    server.server_close()


def test_the_read_dials_the_address_and_checks_the_certificate_for_the_urls_name(tls_box):
    ports = rt.Ports()
    url = f"https://dc.example:{tls_box}/api/readiness"
    assert ports.http_json(url, 5, "127.0.0.1") == READY
    assert _Box.hosts == [f"dc.example:{tls_box}"]
    with pytest.raises(ssl.SSLCertVerificationError):  # another box behind that address is refused
        ports.http_json(f"https://other.example:{tls_box}/api/readiness", 5, "127.0.0.1")
    with pytest.raises(OSError, match="HTTP 404"):
        ports.http_json(f"https://dc.example:{tls_box}/nothing", 5, "127.0.0.1")


def test_a_command_dials_the_address_and_checks_the_certificate_for_the_urls_name(tls_box):
    ports, url = rt.Ports(), f"https://dc.example:{tls_box}/api/locks/take"
    assert ports.http_post(url, {"answer": [200, {"lease": "l"}]}, 5, "a test", "127.0.0.1") == {"lease": "l"}
    assert _Box.hosts == [f"dc.example:{tls_box}"]
    with pytest.raises(rt.rig_http.Refusal, match="HTTP 409: Master Ableton is held by dasio") as refused:
        ports.http_post(url, {"answer": [409, {"why": "Master Ableton is held by dasio", "lock": {}}]}, 5, "a test", "127.0.0.1")
    assert (refused.value.code, refused.value.words) == (409, "Master Ableton is held by dasio")
    with pytest.raises(OSError, match="HTTP 500") as away:
        ports.http_post(url, {"answer": [500, {}]}, 5, "a test", "127.0.0.1")
    assert not isinstance(away.value, rt.rig_http.Refusal)
    with pytest.raises(OSError, match="CERTIFICATE_VERIFY_FAILED"):
        ports.http_post(url.replace("dc.example", "other.example"), {"answer": [200, {}]}, 5, "a test", "127.0.0.1")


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


def test_the_box_facts_follow_rig_links_check_and_its_fallback_pins_come_from_the_bundle(tmp_path):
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
    pins, said = got["pins"]
    assert said.startswith("pins of mediabox's helper bundle, read at ") and "mediabox main did not read (" in said
    assert pins == {"obs": "v0.4.87", "dsync": "1.35.26", "vcapture": "v1.9.1", "intercom-cambox": "v1.9.60",
                    "intercom-hub": "v1.9.63"}
    mine = rt.box_facts(scripts, "pp")
    assert mine["cameras"] == got["venue"]["cameras"] == ["cam1", "cam4", "cam6", "cam7"]
    assert mine["stream"] == got["venue"]["stream"] == "stream-pp.remote.lan"
    assert mine["camera_net"] == got["venue"]["camera_net"] == "10.76.9"
    assert (mine["strih_lan"], mine["ndi_prefix"]) == ("10.77.8.202", "STRIH-PP")
    with pytest.raises(ValueError, match="declare no whole venue 'snv'"):
        rt.box_facts(scripts, "snv")


def test_cameras_on_this_machines_own_lan_are_dialled_there(tmp_path):
    """SNV's box facts say `STRIH_CAMERA_DEV1_NET=direct` (camera_resolve's own address); the check dialled
    `direct.62`, so every SNV camera read "not read" (19.12.2026, read-only run)."""
    scripts = _bundle(tmp_path) / "mediabox-helpers" / "scripts"
    boxes = scripts / "strih-boxes"
    (boxes / "strih-snv.env").write_text(
        STRIH_PP.replace("=pp", "=snv").replace("10.77.8.202", "10.77.9.22").replace("STRIH-PP", "STRIH-SNV")
        .replace("CAMERAS=1 4 6 7", "CAMERAS=2 3 5").replace("NET=10.76.9", "NET=direct"))
    (boxes / "stream-snv.env").write_text(
        STREAM_PP.replace("=pp", "=snv").replace("10.77.8.204", "10.77.9.204").replace("STREAM-PP", "STREAM-SNV"))
    v = rt.box_facts(scripts, "snv")
    assert v["cameras"] == ["cam2", "cam3", "cam5"] and v["camera_net"] == "10.77.9"
    assert (v["strih"], v["stream"], v["strih_lan"]) == ("10.77.9.22", "10.77.9.204", "10.77.9.22")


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
    assert report["steps"][4]["lines"] == ["RIG CHECK pp: FAIL", "FAIL: JXS PGM src: 3 damaged pictures",
                                           f"{OBS}: the scene 'POST' changed to 'Development' for the test"]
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
    totals = TOTALS.replace("bytes=2400000", "bytes=0").replace(
        "cam4 monitor: TOTAL: 8940 frames in 300.00s active = 29.80 fps", "cam4 monitor: (no answer)")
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


# --- the load totals and the load's own lib --------------------------------------------------------------

def test_a_monitor_that_died_during_the_load_fails():
    line = "cam5 monitor: rate: 30.0 fps (150 frames / 5.00s) windows=3 empty=0 first_empty_at=- last_read_ago={}\n"
    dead = rt.load_totals(line.format(285), ["cam5"], 0)
    assert dead.lines[0] == "cam5 monitor: stopped 285 s before the end of the load, after 3 reads of 5 s"
    fine = rt.load_totals(line.format(6), ["cam5"], 0)
    assert "cam5 monitor: 30.0 fps" in fine.lines and not any("stopped" in ln for ln in fine.lines)


def test_a_monitor_without_pictures_for_a_while_fails_with_when_and_how_long():
    """cam5, 22.12.2026: only its last 5 s were kept (0 frames), so nobody could say since when."""
    line = "cam5 monitor: rate: {} fps ({} frames / 5.00s) windows=60 empty={} first_empty_at={} last_read_ago=2\n"
    ended = rt.load_totals(line.format("0.0", 0, 2, 290), ["cam5"], 0)
    assert ended.lines[0] == "cam5 monitor: no picture in 2 of 60 reads of 5 s, the first after 290 s; at the stop 0.0 fps"
    gap = rt.load_totals(line.format("30.0", 150, 3, 40), ["cam5"], 0)
    assert gap.lines[0] == "cam5 monitor: no picture in 3 of 60 reads of 5 s, the first after 40 s; at the stop 30.0 fps"
    fine = rt.load_totals(line.format("30.0", 150, 0, "-"), ["cam5"], 0)
    assert "cam5 monitor: 30.0 fps" in fine.lines and not any("no picture" in ln for ln in fine.lines)


def test_load_totals_read_the_libs_own_report():
    step = rt.load_totals(TOTALS, ["cam1", "cam4"], 2)
    assert step.ok and step.lines == ["cam1 monitor: 30.0 fps", "cam4 monitor: 29.80 fps", "2 phone(s): 4900000 bytes",
                                      "shading: 1800 previews, 0 errors, 300 steps, 0 failed"]
    assert rt.load_totals("", ["cam1"], 1).lines == ["cam1 monitor received no frames: no line in the totals",
                                                     "phone 1 got no picture: no line in the totals",
                                                     "the shading panel got no preview: no line in the totals",
                                                     "1 phone(s): 0 bytes"]
    bad = rt.load_totals(TOTALS.replace("previews=1800", "previews=0"), [], 0)
    assert not bad.ok and bad.lines[0].startswith("the shading panel got no preview: shading: previews=0")
    still = rt.load_totals("cam1 monitor: rate: 0.0 fps (0 frames / 5.01s)\n", ["cam1"], 0)
    assert still.lines[0] == "cam1 monitor received no frames: cam1 monitor: rate: 0.0 fps (0 frames / 5.01s)"


def test_a_shading_load_without_one_step_fails_with_each_cameras_reason():
    """SNV, 19.12.2026 15:02: 1782 previews, steps=0 skipped=169, and the totals said nothing: the event's active
    shading had not run."""
    text = ("shading: previews=1782 preview_errors=0 steps=0 step_errors=0 skipped=169\n"
            "shading: no step on cam3: no-camera-link\nshading: no step on cam5: on program\n")
    step = rt.load_totals(text, [], 0)
    assert not step.ok and step.lines == [
        "the active shading made no step: cam3: no-camera-link, cam5: on program",
        "shading: 1782 previews, 0 errors, 0 steps, 0 failed"]
    one = rt.load_totals(text.replace("steps=0 step", "steps=4 step"), [], 0)
    assert one.ok and one.lines == ["shading: 1782 previews, 0 errors, 4 steps, 0 failed",
                                    "shading: no step on cam3: no-camera-link", "shading: no step on cam5: on program"]
    failed = rt.load_totals(text.replace("steps=0 step_errors=0", "steps=4 step_errors=3")
                            + "shading: 2 failed on cam7\nshading: 1 failed on cam6\n", [], 0)
    assert not failed.ok and failed.lines[0] == "the active shading: 3 of 7 steps failed (cam7 2, cam6 1)"
    assert "shading: no step on cam3: no-camera-link" in failed.lines
    none = rt.load_totals("shading: previews=9 preview_errors=0 steps=0 step_errors=4 skipped=0\n"
                          "shading: no step on cam7: the panel refused its kelvin\nshading: 4 failed on cam7\n", [], 0)
    assert none.lines[:2] == ["the active shading: 4 of 4 steps failed (cam7 4)",
                              "the active shading made no step: cam7: the panel refused its kelvin"]


def test_no_shading_step_is_no_fault_when_only_switched_off_cameras_were_left():
    """PP between two services: every camera is off, so there is nothing to shade; one that is on still has to be shaded."""
    text = ("shading: previews=1782 preview_errors=0 steps=0 step_errors=0 skipped=9\n"
            "shading: no step on cam1: relay-unreachable\nshading: no step on cam4: no-camera-link\n")
    said = "the active shading made no step: cam1: relay-unreachable, cam4: no-camera-link"
    dark = rt.load_totals(text, [], 0, dark=("cam1", "cam4", "cam6"))
    assert dark.ok and said in dark.lines
    assert not rt.load_totals(text, [], 0, dark=("cam1",)).ok and not rt.load_totals(text, [], 0).ok
    assert not rt.load_totals("shading: previews=1782 preview_errors=0 steps=0 step_errors=0 skipped=9\n", [], 0, dark=("cam1",)).ok
    for why in ("the panel did not answer", "the panel does not list it"):
        assert not rt.load_totals(text.replace("relay-unreachable", why), [], 0, dark=("cam1", "cam4")).ok, "the panel's own fault"
    failed = "shading: previews=9 preview_errors=0 steps=0 step_errors=2 skipped=0\nshading: no step on cam1: x\n"
    assert not rt.load_totals(failed, [], 0, dark=("cam1",)).ok, "a step that failed is a fault"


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
    (["--venue", "xx"], "unknown venue 'xx' (known: pp, snv)"),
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
