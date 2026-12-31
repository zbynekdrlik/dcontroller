"""dcontroller#259 step 4 -- TEST or EVENT, read from the rig's test camera by camera-box's own rule (the bundle's
lib/rig-mode-state.sh, here its copy), and what the check and the rig test make of it. rig-mode-read.sh runs for real,
behind a stand-in sshpass that runs the box-side text here against a stand-in systemctl."""
from __future__ import annotations

import os
import shutil
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_rig_check_259 import PORTS, STEPS, STREAM, STRIH, CheckPorts, Venue  # noqa: E402
from test_rig_test_259 import NO_EVENT, FakePorts, _lease_dir, _run, _steps, rt  # noqa: E402

COPY = Path(__file__).resolve().parent / "camera_box_copy"
LIVE = dict(NO_EVENT, event_live=True)
TEST, EVENT = "enabled active", "disabled inactive"
# the login's stand-in: what `secret exec --file F --env V -- CMD` does, the value a stand-in too
SECRET_EXEC = """import os, sys
a = sys.argv[1:]
assert a[:3:2] == ["secret", "--file"] and a[1] == "exec" and a[4] == "--env" and a[6] == "--", a
os.environ[a[5]] = "stand-in-of-" + os.path.basename(a[3])
os.execvp(a[7], a[7:])
"""
SSHPASS = """#!/usr/bin/env bash
printf '%s\\n' "$SSHPASS" "${@:1:$#-1}" >> "$FAKE_BOX/ssh.log"
[ ! -e "$FAKE_BOX/down" ] || { echo "ssh: connect to host: No route to host" >&2; exit 255; }
exec bash -c "${@: -1}"
"""
SYSTEMCTL = """#!/usr/bin/env bash
[ "$2" = cam2-painter.service ] || exit 9
read -r enabled active < "$FAKE_BOX/painter"
case "$1" in is-enabled) echo "${enabled/none/}" ;; is-active) echo "${active/none/}" ;; *) exit 9 ;; esac
"""


@pytest.fixture
def painter(tmp_path, monkeypatch):
    """PP with a test camera (cam4) whose painter is what the test writes into the returned file."""
    box = tmp_path / "box"
    (box / "bin").mkdir(parents=True)
    for name, text in (("sshpass", SSHPASS), ("systemctl", SYSTEMCTL)):
        (box / "bin" / name).write_text(text)
        (box / "bin" / name).chmod(0o755)
    (box / "airuleset.py").write_text(SECRET_EXEC)
    monkeypatch.setenv("FAKE_BOX", str(box))
    monkeypatch.setenv("PATH", f"{box / 'bin'}:{os.environ['PATH']}")
    venues = rt.store.load_venues()
    venues["pp"]["test_camera"] = "cam4"
    monkeypatch.setattr(rt.store, "load_venues", lambda: venues)
    (box / "painter").write_text(TEST + "\n")
    return box / "painter"


def _libs(scripts):
    (scripts / "lib").mkdir(exist_ok=True)
    for name in ("rig-mode-state.sh", "optical-chain-health.sh"):
        shutil.copy(COPY / name, scripts / "lib" / name)


class ReadsMode:
    """The mode's read runs for real; everything else is the ports it is mixed into."""

    def run(self, cmd, env, timeout, abort=None):
        if str(rt.MODE_READ) in [str(c) for c in cmd]:
            self.calls.append(("mode", [str(c) for c in cmd]))
            env = dict(env)
            assert "CAM_PW" not in env
            return rt.Ports.run(self, cmd, env, timeout, abort)
        return super().run(cmd, env, timeout, abort)


class ModeCheckPorts(ReadsMode, CheckPorts):
    def run(self, cmd, env, timeout, abort=None):
        if str(rt.OBS_OUTPUTS) in [str(c) for c in cmd] and "--stop" not in cmd:
            return rt.Ports.run(self, cmd, env, timeout, abort)
        return super().run(cmd, env, timeout, abort)


class ModeTestPorts(ReadsMode, FakePorts):
    def __init__(self, tmp, **kw):
        super().__init__(tmp, **kw)
        _libs(tmp / "mediabox-helpers" / "scripts")
        os.environ["RIG_AIRULESET"] = str(tmp / "box" / "airuleset.py")


class ModeVenue(Venue):
    def __init__(self, tmp, monkeypatch):
        super().__init__(tmp, monkeypatch)
        _libs(self.scripts)

    def check(self):
        import json
        self.state.write_text(json.dumps(self.obs))
        ports = ModeCheckPorts(self)
        os.environ["RIG_AIRULESET"] = str(self.tmp / "box" / "airuleset.py")
        rc, report = _run(self.tmp, ports, "--kind", "check")
        return rc, report, ports


@pytest.fixture
def pp(painter, tmp_path, monkeypatch):
    return ModeVenue(tmp_path, monkeypatch)


def _as_a_rig_in_test(pp):
    """What TEST leaves off at the test camera and burns into the pictures."""
    pp.stopped[4] = {"intercom-cambox": "inactive"}
    pp.shading["cameras"]["cam4"] = {"control": "relay-unreachable"}
    pp.obs[STRIH]["inputs"]["JXS cam4 src"][1]["genlock_burn"] = True


def _lines(report):
    return {s["step"]: s["lines"] for s in report["steps"]}


def test_a_rig_in_test_says_so_first_and_what_test_turns_off_is_no_fault(pp, painter):
    _as_a_rig_in_test(pp)
    rc, report, ports = pp.check()
    assert rc == 0, report
    assert _steps(report) == [(s, True) for s in ["mode", *STEPS]]
    lines = _lines(report)
    assert lines["mode"] == ["mode: TEST"]
    assert "cam4: off on purpose (TEST)" in lines["intercom"] and "runs: cam1, cam6, cam7" in lines["intercom"]
    assert "cam4: off on purpose (TEST)" in lines["shading relays"]
    assert "the strih's OBS: the test marker is burned into JXS cam4 src, on purpose (TEST)" in lines["OBS"]
    # the login the load uses, by name, never in an argument; the test camera as this machine dials it
    log = (painter.parent / "ssh.log").read_text().splitlines()
    assert log[0] == "stand-in-of-rig-cam-login" and log[-1] == "root@10.76.9.64"
    assert not any("stand-in-of" in c for _, cmd, *_ in [c for c in ports.calls if c[0] == "mode"] for c in cmd)


@pytest.mark.parametrize("state, first", [
    (EVENT, "mode: EVENT"),
    ("none inactive", "mode: not read (the test camera does not say whether it paints), judged as EVENT"),
    (None, "mode: not read (ssh: connect to host: No route to host), judged as EVENT"),
])
def test_in_event_or_unread_all_of_it_is_a_fault(pp, painter, state, first):
    if state is None:
        (painter.parent / "down").touch()
    else:
        painter.write_text(state + "\n")
    _as_a_rig_in_test(pp)
    rc, report, _ = pp.check()
    assert rc == 1 and report["steps"][0] == {"step": "mode", "ok": True, "lines": [first]}
    faults = {s["step"]: [ln for ln in s["lines"] if ln.startswith("FAIL")] for s in report["steps"] if not s["ok"]}
    assert faults == {
        "OBS": ["FAIL: the strih's OBS: the test marker is burned into JXS cam4 src"],
        "intercom": ["FAIL: cam4: the intercom does not run (inactive)"],
        "shading relays": ["FAIL: cam4: the shading relay does not answer"]}


@pytest.mark.parametrize("state", ["enabled inactive", "disabled active"])
def test_a_painter_that_runs_or_starts_at_boot_is_test(pp, painter, state):
    painter.write_text(state + "\n")
    _, report, _ = pp.check()
    assert report["steps"][0]["lines"] == ["mode: TEST"]


def test_test_excuses_the_test_camera_only(pp):
    pp.stopped[6] = {"intercom-cambox": "inactive"}
    pp.shading["cameras"]["cam7"] = {"control": "relay-unreachable"}
    pp.shading["cameras"]["cam4"] = {}
    pp.obs[STRIH]["recording"] = True
    _, report, _ = pp.check()
    faults = [ln for s in report["steps"] for ln in s["lines"] if ln.startswith("FAIL")]
    assert faults == ["FAIL: the strih's OBS: records and no event is live",
                      "FAIL: cam6: the intercom does not run (inactive)", "FAIL: cam4: the shading relay: not read",
                      "FAIL: cam7: the shading relay does not answer"]


def test_a_relay_that_answers_without_a_camera_is_a_fault_in_test_too(pp):
    pp.shading["cameras"]["cam4"] = {"control": "no-camera-link"}
    assert "FAIL: cam4: the shading relay: no-camera-link" in _lines(pp.check()[1])["shading relays"]


@pytest.mark.parametrize("on, event, fault", [
    ("streaming", NO_EVENT, "the stream PC's OBS: the stream is on"),
    ("recording", NO_EVENT, "the stream PC's OBS: the recording is on"),
    (None, {"app": "restreamer"}, "restreamer on the stream PC: whether an event is live: not read (its status has no "
                                  "event_live)"),
])
def test_a_stream_pc_in_use_or_not_read_in_test_is_the_first_fault(pp, on, event, fault):
    if on:
        pp.obs[STREAM][on] = True
    pp.event = event
    _, report, _ = pp.check()
    assert report["steps"][0]["lines"] == ["mode: TEST", f"FAIL: {fault} and the rig stands in TEST"]


def test_an_event_live_in_test_is_the_first_fault(pp):
    pp.event = LIVE
    pp.cams[1]["black"] = True
    rc, report, _ = pp.check()
    assert rc == 1
    assert report["steps"][0] == {"step": "mode", "ok": False, "lines": [
        "mode: TEST", "FAIL: restreamer on the stream PC: an event is live and the rig stands in TEST"]}
    assert len(report["steps"]) == len(STEPS) + 1, "the other steps still run"


def test_an_event_live_in_event_is_no_fault(pp, painter):
    painter.write_text(EVENT + "\n")
    pp.event = LIVE
    rc, report, _ = pp.check()
    assert rc == 0, report


def test_a_venue_without_a_test_camera_has_no_mode_and_nobody_logs_in(tmp_path, monkeypatch):
    rc, report, ports = Venue(tmp_path, monkeypatch).check()
    assert rc == 0 and "mode" not in _lines(report) and "mode" not in ports.kinds()
    assert rt.store.load_venues()["pp"]["test_camera"] is None
    assert rt.store.load_venues()["snv"]["test_camera"] == "cam2"


# --- an NDI camera input that a scene shows ---------------------------------------------------------------

@pytest.fixture
def plain(tmp_path, monkeypatch):
    return Venue(tmp_path, monkeypatch)


def _ndi(pp, name, sender, **scenes):
    pp.obs[STRIH]["inputs"][name] = ["ndi_source", {"ndi_source_name": sender}]
    pp.obs[STRIH].setdefault("scenes", {}).update(scenes)


@pytest.mark.parametrize("name, sender", [("NDI cam6", "CAM6 (usb)"), ("Backup", "CAM6 (usb)"), ("NDI cam6", "X (y)")])
def test_an_ndi_camera_input_a_scene_shows_is_named_and_left(plain, name, sender):
    _ndi(plain, name, sender, **{"Cam 6": [[name, True]], "Off": [[name, False]], "Grid": [["[in a group", True]]})
    plain.obs[STRIH]["groups"] = {"[in a group": [[name, True]]}
    assert plain.faults() == {"OBS": [f"the strih's OBS: the NDI camera input {name} ({sender}) is shown in Cam 6, Grid"]}


@pytest.mark.parametrize("name, sender, shown", [
    ("NDI cam6", "CAM6 (usb)", False), ("NDI cam6", "", True), ("PGM", "STRIH-PP (2ME PGM)", True)])
def test_an_ndi_input_not_shown_without_a_sender_or_of_no_camera_is_no_finding(plain, name, sender, shown):
    _ndi(plain, name, sender, **{"Cam 6": [[name, shown]]})
    assert plain.faults() == {}


# --- the rig test -----------------------------------------------------------------------------------------

def test_the_rig_test_in_test_grades_without_the_test_cameras_intercom(painter, tmp_path):
    ports = ModeTestPorts(tmp_path)
    rc, report = _run(tmp_path, ports)
    assert rc == 0, report
    assert report["steps"][0]["lines"] == ["mode: TEST"] and _steps(report)[1:3] == [("prepare", True), ("lease", True)]
    grade = next(c[1] for c in ports.calls if c[0] == "grade")
    assert grade[grade.index("--intercom-off") + 1] == "cam4"


def test_the_rig_test_in_event_grades_every_intercom(painter, tmp_path):
    painter.write_text(EVENT + "\n")
    ports = ModeTestPorts(tmp_path)
    rc, report = _run(tmp_path, ports)
    assert rc == 0 and report["steps"][0]["lines"] == ["mode: EVENT"]
    assert "--intercom-off" not in next(c[1] for c in ports.calls if c[0] == "grade")


def test_an_event_live_in_test_ends_the_rig_test_before_its_lease(painter, tmp_path):
    ports = ModeTestPorts(tmp_path, event=(LIVE,))
    rc, report = _run(tmp_path, ports)
    assert rc == 1 and report["verdict"] == "fail"
    assert _steps(report) == [("mode", False), ("prepare", True), ("clean-up", True)]
    assert "load-start" not in ports.kinds() and not _lease_dir().exists()


def test_the_grade_leaves_out_only_the_stopped_intercom_it_was_told_of():
    def side(stopped):
        return {"versions": {"vcapture": "1", "dsync": "1"}, "stopped": stopped}
    cams = {f"cam{n}": side({"intercom-cambox": "inactive"}) for n in PORTS}
    snap = {"cams": cams, "load": None}
    pins = {"vcapture": "1", "dsync": "1", "intercom-cambox": "1"}
    r = rt.rig_links_check.grade(snap, snap, 1, pins, list(cams), intercom_off=["cam4"])
    said = [f for f in r["fails"] if "intercom-cambox" in f]
    assert said == [f"cam{n} intercom-cambox: not running (inactive)" for n in PORTS if n != 4]
    assert "cam4 intercom-cambox: off on purpose (TEST)" in r["notes"]
    cams["cam4"] = side({})  # it runs, or did not read: judged as ever
    r = rt.rig_links_check.grade(snap, snap, 1, pins, list(cams), intercom_off=["cam4"])
    assert "cam4 intercom-cambox: version not read" in r["fails"]


# --- readiness in TEST ------------------------------------------------------------------------------------

def _control(cam, control="relay-unreachable", why=None):
    """An entry as the box says it: with WHY the part's own words (#454), the state's word beside them in `value`."""
    item = {"name": f"{cam} shading control", "state": "idle", "why": why or f'/cameras/{cam}/control is "{control}", wanted "ok"',
            "read": {"kind": "service", "target": "10.77.8.202:8770", "pointer": f"/cameras/{cam}/control"}}
    return dict(item, value=control) if why else item


@pytest.mark.parametrize("control, ok", [("relay-unreachable", True), ("no-camera-link", False)])
def test_readiness_excuses_that_relay_by_its_state_whatever_words_say_it(pp, painter, control, ok):
    painter.write_text(TEST + "\n")
    words = "cambox je vypnutý alebo nie je v sieti"
    pp.reads = [{"items": [{"name": "resolume-pp", "state": "ok", "why": ""}, _control("cam4", control, words)]}]
    _, report, _ = pp.check()
    [step] = [s for s in report["steps"] if s["step"] == "readiness"]
    assert step["ok"] is ok
    said = "cam4 shading control: " + ("off on purpose (TEST)" if ok else f"idle ({words})")
    assert said in step["lines"]


@pytest.mark.parametrize("state, off, control, ok", [
    (TEST, "cam4", "relay-unreachable", True), (EVENT, "cam4", "relay-unreachable", False),
    (TEST, "cam6", "relay-unreachable", False), (TEST, "cam4", "no-camera-link", False)])
def test_readiness_excuses_the_test_cameras_relay_that_is_off_in_test_only(pp, painter, state, off, control, ok):
    painter.write_text(state + "\n")
    pp.reads = [{"items": [{"name": "resolume-pp", "state": "ok", "why": ""}, _control(off, control)]}]
    _, report, _ = pp.check()
    [step] = [s for s in report["steps"] if s["step"] == "readiness"]
    assert step["ok"] is ok
    if ok:
        assert step["lines"][1:] == ["cam4 shading control: off on purpose (TEST)"]
        assert step["lines"][0].startswith("1 ready (") and step["lines"][0].endswith(": resolume-pp")
    else:
        assert f'{off} shading control: idle (/cameras/{off}/control is "{control}", wanted "ok")' in step["lines"]


# --- a camera the test picture cannot reach (#464) ------------------------------------------------------------

def _black(name, why="health bad: the picture is black (luma p99 0)", state="idle"):
    return {"name": name, "state": state, "why": why, "read": {"kind": "service", "target": f"10.77.9.6{name[3:]}:8896"}}


@pytest.fixture
def far(pp, monkeypatch):
    """cam6 stands where no cable brings the painter's picture (SNV's cam3, behind the stage since 31.12.2026)."""
    venues = rt.store.load_venues()
    venues["pp"]["no_test_picture"] = ["cam6"]
    monkeypatch.setattr(rt.store, "load_venues", lambda: venues)
    pp.cams[6]["black"] = True
    pp.reads = [{"items": [{"name": "resolume-pp", "state": "ok", "why": ""}, _black("cam6")]}] * 2
    return pp


def test_in_test_the_black_picture_of_a_camera_out_of_the_painters_reach_is_no_fault(far):
    _as_a_rig_in_test(far)
    rc, report, _ = far.check()
    assert rc == 0, report
    lines = _lines(report)
    assert "cam6: gets no test picture (TEST)" in lines["cameras"]
    assert not any(ln.startswith("cam6: 1920x1080") for ln in lines["cameras"])
    assert "cam6: off on purpose (TEST)" in lines["readiness"]


def test_in_an_event_it_is_a_camera_like_any_other(far, painter):
    painter.write_text(EVENT + "\n")
    rc, report, _ = far.check()
    assert rc == 1
    assert "FAIL: cam6: the picture is black" in _lines(report)["cameras"]
    assert "cam6: idle (health bad: the picture is black (luma p99 0))" in _lines(report)["readiness"]


def test_its_computer_has_to_answer_in_test_too(far):
    _as_a_rig_in_test(far)
    far.cams[6] = None
    far.reads = [{"items": [{"name": "resolume-pp", "state": "ok", "why": ""}, _black("cam6", "no answer", "off")]}] * 2
    rc, report, _ = far.check()
    assert rc == 1
    assert "FAIL: cam6: not read" in _lines(report)["cameras"] and "cam6: off (no answer)" in _lines(report)["readiness"]
