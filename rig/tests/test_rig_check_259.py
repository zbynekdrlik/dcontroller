"""dcontroller#259 step 4 -- the rig check (rig_test.py --kind check): the rig test's sibling without load, lease or any
change to the rig. The boxes' HTTP answers are a stand-in (rig_links_check._get and the runner's http_json, in the
shapes read on SNV 22.12.2026), so is mediabox's obs_phase2.py (the OBS websocket); obs_inputs.py runs for real."""
from __future__ import annotations

import copy
import functools
import http.client
import http.server
import io
import json
import os
import signal
import sys
import threading
import time
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_rig_test_259 import NO_EVENT, READY, STREAM_PP, STRIH_PP, FakePorts, _bundle, _lease_dir, _off, _run, _steps, rt  # noqa: E402

rlc = rt.rig_links_check
PORTS = {1: 7001, 4: 7004, 6: 7006, 7: 7007}
STEPS = ["prepare", "readiness", "versions", "cameras", "strih inputs", "OBS", "intercom", "shading relays"]
STRIH, STREAM = "strih-pp.remote.lan", "stream-pp.remote.lan"

# Answers only reads: any other request raises, as a check that would change the rig must fail here
FAKE_OBS = '''"""A stand-in for mediabox's obs_phase2.py: each host's OBS from $FAKE_OBS_STATE."""
import json
import os
import signal
import time


def _conn(host, password="", port=None):
    box = json.load(open(os.environ["FAKE_OBS_STATE"]))[host]
    if box is None:
        raise ConnectionRefusedError(111, "Connection refused")
    return box


def _rpc(ws, rtype, rdata=None, ignore_err=False, timeout_s=None):
    if rtype in ws.get("hang", []):
        time.sleep(30)
    if rtype == "GetStreamStatus":
        return {"outputActive": ws["streaming"]}
    if rtype == "GetRecordStatus":
        return {"outputActive": ws["recording"]}
    if rtype == "GetInputList":
        return {"inputs": [{"inputName": n, "inputKind": k} for n, (k, _) in ws["inputs"].items()]}
    if rtype == "GetInputSettings":
        return {"inputSettings": ws["inputs"][rdata["inputName"]][1]}
    if rtype == "GetInputDefaultSettings":
        return {"defaultInputSettings": {"genlock_burn": False, "jxs_camera": 0, "jxs_port": 7000}}
    if rtype == "GetSceneList":
        return {"scenes": [{"sceneName": n} for n in ws.get("scenes", {})]}
    if rtype in ("GetSceneItemList", "GetGroupSceneItemList"):
        of = ws["scenes" if rtype == "GetSceneItemList" else "groups"][rdata["sceneName"]]
        return {"sceneItems": [{"sourceName": n, "sceneItemEnabled": on, "isGroup": n in ws.get("groups", {})}
                               for n, on in of]}
    raise AssertionError("the check sent " + rtype)
'''


def _jxs(name, source, **kw):
    return dict({"kind": "jxs", "direction": "in", "sink_input": name, "source": source, "jxs_frames": 1000, "fps": 29.99}, **kw)


rlc_get = rlc._get


class Venue:
    """PP as its boxes answer: one that is fine, and what a test breaks. `after` is what the second read adds."""

    def __init__(self, tmp, monkeypatch):
        scripts = _bundle(tmp) / "mediabox-helpers" / "scripts"
        (scripts / "obs_phase2.py").write_text(FAKE_OBS)
        jxs = " ".join(f"{n}:{p}" for n, p in PORTS.items())
        (scripts / "strih-boxes" / "strih-pp.env").write_text(f"{STRIH_PP}STRIH_JXS_CAMERAS={jxs}\nSTRIH_JXS_CAMERA_SENDER_BIND=on\n")
        (scripts / "strih-boxes" / "stream-pp.env").write_text(STREAM_PP)
        (scripts / "mediabox-boxes").mkdir()
        self.scripts, self.tmp, self.state = scripts, tmp, tmp / "obs.json"
        for n in PORTS:
            self.box_facts(n, "vcapture intercom-cambox dsync mediabox-status")
        self.cams = {n: {"capture_format": {"width": 1920, "height": 1080, "fps": 60.0}, "capture_fps": 59.991, "black": False,
                         "capture_frames": 1000, "connections": [{"kind": "jxs", "counters_since": "x"}]} for n in PORTS}
        self.services = {n: {"vcapture": "1.9.1+g7af4f6b3c8", "intercom-cambox": "1.9.60", "dsync": "1.35.26"} for n in PORTS}
        self.stopped = {}
        self.sides = {STRIH: {"obs": "v0.4.87", "dsync": "1.35.26", "intercom-hub": "1.9.63"},
                      STREAM: {"obs": "v0.4.87", "dsync": "1.35.26"}}
        self.links = {n: _jxs(f"JXS cam{n} src", f"cam{n}") for n in PORTS}
        self.after = {("cam", n): 600 for n in PORTS} | {("link", n): 300 for n in PORTS}
        settings = {n: {"genlock_burn": False, "jxs_port": p, "jxs_camera": n, "jxs_sender": f"10.77.9.6{n}"} for n, p in PORTS.items()}
        self.obs = {STRIH: {"streaming": False, "recording": False, "inputs": {
                        **{f"JXS cam{n} src": ["camera_box_jxs_source", s] for n, s in settings.items()},
                        "NDI cam1": ["ndi_source", {"genlock_burn": False}], "Browser": ["browser_source", {"url": "x"}]}},
                    STREAM: {"streaming": False, "recording": False, "inputs": {
                        "JXS PGM src": ["camera_box_jxs_source", {"jxs_port": 7100, "jxs_camera": 100}]}}}
        self.shading = {"cameras": {f"cam{n}": {"control": "ok"} for n in PORTS}}
        self.vswitcher = None
        self.reads, self.event = [READY, READY], NO_EVENT
        self.asked = {}
        monkeypatch.setenv("FAKE_OBS_STATE", str(self.state))
        monkeypatch.setattr(rlc, "_get", self.get)

    def box_facts(self, n, services):
        (self.scripts / "mediabox-boxes" / f"cam{n}.env").write_text(f"MEDIABOX_NAME=cam{n}\nMEDIABOX_SERVICES={services}\n")

    def get(self, url, quiet=False):
        host, rest = url.removeprefix("http://").split(":", 1)
        if host == "127.0.0.1":  # the stream PC's streamer, and its OBS's own status (conftest.py)
            return rlc_get(url, quiet)
        port, again = rest.split("/")[0], self.asked.get(url, 0)
        self.asked[url] = again + 1
        n = None if host in self.sides else int(host.rsplit(".", 1)[1]) - 60
        if port == "8780":  # vswitcher, on the strih only
            if host != STRIH or not self.vswitcher:
                return {}
            got = copy.deepcopy(self.vswitcher[rest.split("/", 1)[1]])
            if isinstance(got, list):
                for c in got:
                    c["received"] += self.after[("link", int(c["camera"][3:]))] * again
            return got
        if port == "8893":
            of = self.sides[host] if n is None else self.services[n]
            stopped = self.stopped.get(n, {})
            return {"services": [{"id": k, "version": None if k in stopped else v, "active": stopped.get(k, "active")}
                                 for k, v in of.items()]}
        if port == "8896":
            if self.cams[n] is None:
                return {}
            got = copy.deepcopy(self.cams[n])
            got["capture_frames"] += self.after[("cam", n)] * again
            return got
        assert port == "8899", url
        if host == STREAM:
            return {"connections": []}
        return {"connections": [dict(c, jxs_frames=c["jxs_frames"] + self.after[("link", n)] * again)
                                for n, c in self.links.items() if c]}

    def check(self):
        self.state.write_text(json.dumps(self.obs))
        ports = CheckPorts(self)
        rc, report = _run(self.tmp, ports, "--kind", "check")
        return rc, report, ports

    def faults(self):
        """{step: its faults} of the steps that failed."""
        rc, report, _ = self.check()
        assert rc == (1 if report["verdict"] == "fail" else 0), report
        assert [s["step"] for s in report["steps"]] == STEPS, "every step runs whatever the others say"
        return {s["step"]: [ln.removeprefix("FAIL: ") for ln in s["lines"] if ln.startswith("FAIL: ")]
                for s in report["steps"] if not s["ok"]}


class CheckPorts(FakePorts):
    def __init__(self, venue):
        super().__init__(venue.tmp, reads=venue.reads, event=(venue.event,))
        self.venue = venue

    def http_json(self, url, timeout, address=None):
        if url == f"http://{STRIH}:8770/api/status":
            if isinstance(self.venue.shading, BaseException):
                raise self.venue.shading
            return self.venue.shading
        return super().http_json(url, timeout, address)

    def run(self, cmd, env, timeout, abort=None):
        assert str(rt.OBS_INPUTS) in [str(c) for c in cmd], f"a check runs nothing else: {cmd}"
        self.calls.append(("obs-inputs", cmd))
        return rt.Ports.run(self, cmd, env, timeout, abort)


@pytest.fixture
def pp(tmp_path, monkeypatch):
    return Venue(tmp_path, monkeypatch)


def test_a_venue_in_order_passes_and_nothing_of_it_is_changed(pp, capsys):
    rc, report, ports = pp.check()
    assert rc == 0, report
    assert (report["kind"], report["minutes"], report["verdict"]) == ("check", 0, "pass")
    assert _steps(report) == [(s, True) for s in STEPS]
    assert report["steps"][0]["lines"][0].startswith("rig tools: ")
    assert set(ports.kinds()) == {"read", "event", "obs-inputs"}, "no load, no grade, no scene, no stop"
    assert not _lease_dir().exists(), "no lease"
    assert ports.clock - 1000 <= 60, "about a minute"
    lines = {s["step"]: s["lines"] for s in report["steps"]}
    assert "cam4: 1920x1080, 59.991 pictures a second, not black" in lines["cameras"]
    assert "JXS cam7 src: on cam7, 29.99 pictures a second" in lines["strih inputs"]
    assert "the strih's OBS: stream off, recording off" in lines["OBS"] and "restreamer: no event is live" in lines["OBS"]
    assert lines["intercom"] == ["runs: cam1, cam4, cam6, cam7"]
    assert "RIG CHECK pp-test-1: PASS (pp, check)" in capsys.readouterr().out


def test_a_rig_left_in_test_names_its_camera_and_every_other_fault_in_one_report(pp):
    """SNV on 22.12.2026: cam2's intercom stopped for the painter, a stage screen off."""
    pp.stopped[4] = {"intercom-cambox": "inactive"}
    pp.reads = [_off()]
    pp.cams[6]["black"] = True
    faults = pp.faults()
    assert faults == {"readiness": [], "cameras": ["cam6: the picture is black"],
                      "intercom": ["cam4: the intercom does not run (inactive)"]}


@pytest.mark.parametrize("change, fault", [
    ({"capture_format": {"width": 1280, "height": 720, "fps": 60.0}}, "input 1280x720 at 60, 1920x1080 at 60 declared"),
    ({"capture_format": {"width": 1920, "height": 1080, "fps": 50.0}, "capture_fps": 50.0},
     "input 1920x1080 at 50, 1920x1080 at 60 declared"),
    ({"capture_format": None}, "input format not read"),
    ({"capture_fps": 41.2}, "41.2 pictures a second captured, 60 declared"),
    ({"capture_fps": None}, "pictures a second not read"),
    ({"black": None}, "black or not: not read"),
    ({"capture_frames": None}, "picture count not read twice"),
])
def test_a_camera_input_off_or_not_read_is_named(change, fault):
    good = {"capture_format": {"width": 1920, "height": 1080, "fps": 60.0}, "capture_fps": 59.94, "black": False}
    a, b = ({"cams": {"cam3": dict(good, capture_frames=n)}} for n in (5, 605))
    assert rt.rig_check.cameras(a, b, ["cam3"], (1920, 1080, 60.0))[0], "59.94 is about 60"
    for snap in (a, b):
        snap["cams"]["cam3"].update(change)
    ok, lines = rt.rig_check.cameras(a, b, ["cam3"], (1920, 1080, 60.0))
    assert not ok and f"FAIL: cam3: {fault}" in lines, lines


def test_a_camera_that_stands_still_restarted_or_is_off_is_named(pp):
    pp.after[("cam", 1)], pp.after[("cam", 4)], pp.cams[7] = 0, -900, None
    assert pp.faults() == {
        "versions": ["cam7: versions not read"],
        "cameras": ["cam1: no new picture between the two reads", "cam4: restarted during the check", "cam7: not read"],
        "intercom": ["cam7: the intercom: not read"]}


def test_a_strih_input_on_another_camera_is_named_whichever_it_is(pp):
    pp.obs[STRIH]["inputs"]["JXS cam6 src"][1].update(jxs_port=7001, jxs_camera=1)
    pp.obs[STRIH]["inputs"]["JXS cam7 src"][1].pop("jxs_port")  # OBS runs it on its kind's default
    assert pp.faults() == {"strih inputs": [
        "strih, JXS cam6 src: set to cam1, port 7001; cam6, port 7006 declared",
        "strih, JXS cam7 src: set to cam7, port 7000; cam7, port 7007 declared"]}


def test_a_strih_input_tied_to_another_cameras_sender_is_named(pp):
    """OBS takes an input's pictures from its `jxs_sender` alone."""
    pp.obs[STRIH]["inputs"]["JXS cam4 src"][1]["jxs_sender"] = "10.77.9.67"
    pp.obs[STRIH]["inputs"]["JXS cam6 src"][1]["jxs_sender"] = "10.0.0.9"
    del pp.obs[STRIH]["inputs"]["JXS cam7 src"][1]["jxs_sender"]
    assert pp.faults() == {"strih inputs": [
        "strih, JXS cam4 src: tied to cam7's sender; cam4's sender declared",
        "strih, JXS cam6 src: tied to sender 10.0.0.9; cam6's sender declared",
        "strih, JXS cam7 src: tied to no sender; cam7's sender declared"]}
    wrong = pp.check()[1]["wrong_inputs"]
    assert [(w["input"], w["from"], w["to"]) for w in wrong][:2] == [
        ("JXS cam4 src", "cam4, port 7004, cam7's sender", "cam4, port 7004, cam4's sender"),
        ("JXS cam6 src", "cam6, port 7006, sender 10.0.0.9", "cam6, port 7006, cam6's sender")] and len(wrong) == 3


def test_a_venue_that_binds_no_sender_wants_none(pp):
    f = pp.scripts / "strih-boxes" / "strih-pp.env"
    f.write_text(f.read_text().replace("SENDER_BIND=on", "SENDER_BIND=off"))
    for n in (1, 6, 7):
        pp.obs[STRIH]["inputs"][f"JXS cam{n} src"][1]["jxs_sender"] = ""
    assert pp.faults() == {"strih inputs": ["strih, JXS cam4 src: tied to cam4's sender; no sender declared"]}


@pytest.mark.parametrize("fact", ["", "STRIH_JXS_CAMERA_SENDER_BIND=maybe\n"])
def test_a_sender_that_cannot_be_derived_is_said_and_offers_nothing(pp, fact):
    f = pp.scripts / "strih-boxes" / "strih-pp.env"
    f.write_text(f.read_text().replace("STRIH_JXS_CAMERA_SENDER_BIND=on\n", fact))
    pp.obs[STRIH]["inputs"]["JXS cam6 src"][1].update(jxs_port=7001, jxs_camera=1)
    _, report, _ = pp.check()
    [step] = [s for s in report["steps"] if s["step"] == "strih inputs"]
    assert "FAIL: strih, JXS cam1 src: its declared sender: not read" in step["lines"]
    assert "FAIL: strih, JXS cam6 src: set to cam1, port 7001; cam6, port 7006 declared" in step["lines"]
    assert report["wrong_inputs"] == []


def test_a_strih_input_that_is_missing_or_gets_no_pictures_is_named(pp):
    del pp.obs[STRIH]["inputs"]["JXS cam1 src"]
    pp.after[("link", 4)] = 0
    pp.links[6].update(fps=12.0, source="cam1")
    pp.links[7] = None
    assert pp.faults() == {"strih inputs": [
        "strih, JXS cam1 src: the strih's OBS has no such JPEG XS input",
        "strih, JXS cam4 src: no new picture between the two reads",
        "strih, JXS cam6 src: its pictures come from cam1",
        "strih, JXS cam6 src: 12 pictures a second, 30 expected",
        "strih, JXS cam7 src: its pictures: not read"]}


def test_an_input_that_does_not_say_whose_pictures_come_is_not_ok(pp):
    pp.links[6].update(source=None)
    assert pp.faults() == {"strih inputs": ["strih, JXS cam6 src: whose pictures come: not read"]}


def test_an_obs_without_any_input_is_not_read_never_without_a_burn(pp):
    pp.obs[STREAM]["inputs"] = {}
    [said] = pp.faults()["OBS"]
    assert said.startswith("the stream PC's OBS: not read (") and "no input" in said


@pytest.mark.parametrize("answer", [["a list"], http.client.IncompleteRead(b"{")])
def test_a_box_that_answers_nonsense_is_not_read_and_the_rest_is_judged(pp, monkeypatch, answer):
    class Reply(io.BytesIO):
        def read(self, *a):
            if isinstance(answer, BaseException):
                raise answer
            return json.dumps(answer).encode()
    real, stand = rlc_get, rlc._get
    monkeypatch.setattr(rlc.urllib.request, "urlopen", lambda url, timeout: Reply())
    monkeypatch.setattr(rlc, "_get", lambda url, quiet=False: real(url) if ".64:" in url else stand(url, quiet))
    faults = pp.faults()
    assert faults == {"versions": ["cam4: versions not read"], "cameras": ["cam4: not read"],
                      "intercom": ["cam4: the intercom: not read"]}


def test_no_intercom_in_any_cameras_facts_is_a_fault(pp):
    for n in PORTS:
        pp.box_facts(n, "vcapture dsync mediabox-status")
    assert pp.faults() == {"intercom": ["no camera's box facts name an intercom (intercom-cambox)"]}


def test_a_stop_does_not_wait_for_a_box_that_hangs(monkeypatch):
    """The rig test's stop turns the stream off: a snapshot under way must let it go at once."""
    hang = threading.Event()

    def get(url, quiet=False):
        if threading.current_thread() is not threading.main_thread():
            hang.wait(20)
        return {}

    def stop(signum, frame):
        raise KeyboardInterrupt
    monkeypatch.setattr(rlc, "_get", get)
    old = signal.signal(signal.SIGALRM, stop)
    signal.setitimer(signal.ITIMER_REAL, 0.3)
    start = time.monotonic()
    try:
        with pytest.raises(KeyboardInterrupt):
            rlc.snapshot({"strih": "a", "stream": "b", "cameras": ["cam1"], "camera_net": "10.0.0"}, None)
        assert time.monotonic() - start < 3
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0)
        signal.signal(signal.SIGALRM, old)
        hang.set()


def test_a_camera_without_a_declared_port_is_named(pp):
    (pp.scripts / "strih-boxes" / "strih-pp.env").write_text(f"{STRIH_PP}STRIH_JXS_CAMERAS=1:7001 4:7004 6:7006\n"
                                                              "STRIH_JXS_CAMERA_SENDER_BIND=on\n")
    assert pp.faults() == {"strih inputs": [
        "strih, JXS cam7 src: the venue's facts declare no JPEG XS port for it"]}


def test_a_burn_on_any_input_of_either_obs_is_named(pp):
    pp.obs[STRIH]["inputs"]["NDI cam1"][1]["genlock_burn"] = True
    pp.obs[STREAM]["inputs"]["JXS PGM src"][1]["genlock_burn"] = True
    assert pp.faults() == {"OBS": ["the strih's OBS: the test marker is burned into NDI cam1",
                                   "the stream PC's OBS: the test marker is burned into JXS PGM src"]}


@pytest.mark.parametrize("event, faults, fact", [
    (NO_EVENT, ["the strih's OBS: records and no event is live"], "restreamer: no event is live"),
    (dict(NO_EVENT, event_live=True), [], "restreamer: an event is live"),
    ({"app": "restreamer"}, ["restreamer on the stream PC: whether an event is live: not read (its status has no "
                             "event_live)"], None),
])
def test_a_recording_is_a_fault_only_when_no_event_is_live_and_a_stream_is_a_fact(pp, event, faults, fact):
    pp.obs[STRIH]["recording"], pp.obs[STREAM]["streaming"], pp.event = True, True, event
    _, report, _ = pp.check()
    [step] = [s for s in report["steps"] if s["step"] == "OBS"]
    assert [ln for ln in step["lines"] if ln.startswith("FAIL")] == [f"FAIL: {x}" for x in faults]
    assert step["ok"] is not bool(faults)
    assert "the strih's OBS: stream off, recording on" in step["lines"]
    assert "the stream PC's OBS: stream on, recording off" in step["lines"]
    assert fact is None or fact in step["lines"]


def test_an_obs_that_does_not_answer_is_not_read_and_the_other_is_still_judged(pp):
    pp.obs[STRIH] = None
    pp.obs[STREAM]["inputs"]["JXS PGM src"][1]["genlock_burn"] = True
    refused = "not read (ConnectionRefusedError: [Errno 111] Connection refused)"
    assert pp.faults() == {
        "strih inputs": [f"the strih's OBS: which camera each input is on: {refused}"],
        "OBS": [f"the strih's OBS: {refused}", "the stream PC's OBS: the test marker is burned into JXS PGM src"]}


def test_an_obs_that_hangs_costs_its_own_deadline_only(pp):
    pp.obs[STRIH]["hang"] = ["GetInputList"]
    pp.state.write_text(json.dumps(pp.obs))
    env = dict(os.environ, RIG_MEDIABOX_SCRIPTS=str(pp.scripts))
    r = rt.Ports().run([sys.executable, str(rt.OBS_INPUTS), "--venue", "pp", "--deadline", "1"], env, 20)
    got = rt.obs_inputs.parse(r.out)
    assert got["strih"] == {"error": "OutOfTime: no answer within 1 s"}
    assert got["stream"]["jxs"] == {"JXS PGM src": {"port": 7100, "camera": 100, "sender": ""}}


def test_a_reader_that_gives_no_answer_reads_neither_obs(pp, monkeypatch):
    monkeypatch.setattr(CheckPorts, "run", lambda self, cmd, env, timeout, abort=None: rt.Result(1, "", "x\nboom\n"))
    faults = pp.faults()
    assert faults["OBS"] == ["the strih's OBS: not read (rc 1 / boom)", "the stream PC's OBS: not read (rc 1 / boom)"]
    assert set(faults) == {"OBS", "strih inputs"}


def test_an_intercom_runs_only_where_the_box_facts_name_it(pp):
    pp.box_facts(1, "vcapture dsync mediabox-status")
    pp.stopped[1] = {"intercom-cambox": "inactive"}
    del pp.services[6]["intercom-cambox"]
    faults = pp.faults()
    assert faults["intercom"] == ["cam6: the intercom: not read"]


def test_a_shading_relay_that_does_not_answer_or_has_no_camera_is_named(pp):
    pp.shading["cameras"] = {"cam1": {"control": "relay-unreachable"}, "cam4": {"control": "no-camera-link"},
                             "cam6": {"control": None}}
    rc, report, _ = pp.check()
    assert rc == 1 and report["steps"][-1]["lines"] == [
        "FAIL: cam1: the shading relay does not answer", "FAIL: cam4: the shading relay: no-camera-link",
        "FAIL: cam6: the shading relay: not read", "FAIL: cam7: the shading relay: not read"]


def test_a_shading_panel_that_does_not_answer_is_not_read(pp):
    pp.shading = OSError("timed out")
    assert pp.faults() == {"shading relays": ["the strih's shading panel: not read (OSError: timed out)"]}


def test_an_answer_of_an_unknown_shape_fails_its_step_and_the_others_still_run(pp):
    pp.shading = {"cameras": ["cam1"]}
    pp.links[1]["sink_input"] = ["JXS cam1 src"]  # no name: the strih's links cannot be told apart
    faults = pp.faults()
    assert faults["strih inputs"][0].startswith("not read: TypeError")
    assert len(faults["shading relays"]) == len(PORTS)


def test_without_its_facts_or_tools_the_check_is_an_error(pp):
    (pp.scripts / "mediabox-boxes" / "cam4.env").unlink()
    rc, report, _ = pp.check()
    assert rc == 2 and report["verdict"] == "error" and _steps(report) == [("prepare", False)]
    assert "cam4.env" in report["steps"][0]["lines"][0]


# --- the pins ---------------------------------------------------------------------------------------------

@pytest.fixture
def main_pins(pp, monkeypatch, tmp_path):
    """mediabox main's scripts/ on a loopback server (raw.githubusercontent.com's stand-in): newer than the bundle."""
    here = tmp_path / "main"
    here.mkdir()
    for name in ("cambox-intercom-release.pin", "intercom-release.pin", "dantesync-version-gate.sh"):
        (here / name).write_text((pp.scripts / name).read_text())
    (here / "obs-release.pin").write_text("OBS_RELEASE_TAG=v0.4.97\nOBS_RELEASE_COMMIT=x\n")
    (here / "capture-release.pin").write_text("CAPTURE_RELEASE_TAG=v1.9.1\n")

    class Quiet(http.server.SimpleHTTPRequestHandler):
        def log_message(self, *a):
            pass

        def do_GET(self):  # a file whose text is the number of an error is answered with it
            file = here / self.path.strip("/")
            if file.is_file() and file.read_text() == "500":
                return self.send_error(500)
            return super().do_GET()

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Quiet, directory=str(here)))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    monkeypatch.setenv("RIG_PINS_URL", f"http://127.0.0.1:{server.server_address[1]}")
    yield here
    server.shutdown()
    server.server_close()


def _versions(pp):
    _, report, _ = pp.check()
    return next(s["lines"] for s in report["steps"] if s["step"] == "versions")


def test_the_versions_are_judged_by_camera_box_mains_pins_read_live(pp, main_pins):
    lines = _versions(pp)
    assert lines[:2] == ["FAIL: strih obs v0.4.87, pinned v0.4.97", "FAIL: stream obs v0.4.87, pinned v0.4.97"]
    assert len(lines) == 3 and lines[2].startswith("pins of mediabox main, read at 20")


@pytest.mark.parametrize("broken", ["gone", "names nothing"])
def test_pins_of_main_read_in_part_are_the_bundles_all_of_them(pp, main_pins, broken):
    """The rig matches the bundle; main's OBS pin differs, so one pin of main used beside the bundle's shows."""
    (pp.scripts.parent / "MEDIABOX-HELPERS.json").write_text('{"version": "1.8.41"}')
    if broken == "gone":
        (main_pins / "intercom-release.pin").unlink()
    else:
        (main_pins / "intercom-release.pin").write_text("# moved\n")
    [line] = _versions(pp)
    assert line.startswith("pins of mediabox's helper bundle 1.8.41, read at 20")
    why = "HTTPError: HTTP Error 404" if broken == "gone" else "ValueError: intercom-release.pin names no version"
    assert f"mediabox main did not read ({why}" in line


def test_no_pins_at_all_fail_the_versions_by_name(pp):
    (pp.scripts / "obs-release.pin").unlink()
    faults = pp.faults()
    assert set(faults) == {"versions"} and "no pins: mediabox main did not read" in faults["versions"][0]


def test_a_version_off_its_pin_is_named_by_machine(pp):
    pp.services[6]["dsync"], pp.sides[STRIH]["intercom-hub"], pp.services[7]["vcapture"] = "1.35.20", "1.9.60", None
    assert pp.faults() == {"versions": ["cam6 dsync 1.35.20, pinned 1.35.26", "cam7 vcapture: version not read",
                                        "strih intercom-hub 1.9.60, pinned v1.9.63"]}


def test_the_rig_tests_grade_uses_the_same_pins_and_says_which(pp, main_pins, monkeypatch, tmp_path, capsys):
    monkeypatch.setattr(rlc, "HERE", pp.scripts)
    monkeypatch.setattr(rlc.time, "sleep", lambda s: None)
    monkeypatch.setattr(rlc, "Obs", lambda host: type("O", (), {"load": lambda self: {"streaming": True, "recording": True}})())
    out = tmp_path / "grade.json"
    assert rlc.main(["--venue", "pp", "--minutes", "0.1", "--out", str(out)]) == 1
    got = json.loads(out.read_text())
    assert "stream obs v0.4.87, pinned v0.4.97" in got["fails"]
    assert got["notes"][0].startswith("pins of mediabox main, read at 20")


def _cut_by_vswitcher(pp):
    """vswitcher in place of the strih's OBS (dcontroller#329), as 0.12.0's simulator answers."""
    pp.obs[STRIH] = None
    pp.links = {}  # what camera-box's follower still says of OBS is not asked
    pp.sides[STRIH]["obs"] = "v0.0.1"
    pp.vswitcher = {
        "api/status": {"app": "vswitcher", "version": "0.12.0", "run_id": "r1", "state": "on"},
        "api/v1/state": {"recording": {"active": False}, "cameraRecordings": {}, "sound": {"signal": "ok", "delayMs": 31}},
        "api/v1/sound": {"signal": "ok", "delayMs": 31, "packets": 0, "lost": 0, "gaps": 0, "underruns": 0},
        "api/v1/cameras": [{"camera": f"cam{n}", "way": "jpeg-xs", "address": f"0.0.0.0:{p}", "signal": "ok", "received": 5000,
                            "damaged": 0, "lost": 0, "shown": 5000, "repeated": 0, "dropped": 0, "offClock": 0}
                           for n, p in PORTS.items()]}


@pytest.fixture
def cut(pp, monkeypatch):
    _cut_by_vswitcher(pp)
    # each read 11 s after the one before: what 300 pictures take, and the second that may be missing
    clock = iter(range(0, 1100, 11))
    monkeypatch.setattr(rlc.time, "monotonic", functools.partial(next, clock))
    return pp


def test_a_strih_that_vswitcher_cuts_is_judged_by_vswitcher_and_its_obs_is_not_asked(cut):
    rc, report, _ = cut.check()
    steps = {s["step"]: s for s in report["steps"]}
    assert rc == 0, report
    assert "JXS cam4 src: on cam4, 30 pictures a second" in steps["strih inputs"]["lines"]
    assert "the strih's vswitcher: stream off, recording off" in steps["OBS"]["lines"]
    assert report["wrong_inputs"] == []


def test_what_vswitcher_does_not_get_or_does_wrong_is_named_and_nothing_is_offered_to_put_back(cut):
    cams = cut.vswitcher["api/v1/cameras"]
    cams[0]["address"] = "0.0.0.0:7009"
    cut.after[("link", 4)] = 0
    cut.after[("link", 6)] = 100
    del cams[3]
    cut.vswitcher["api/v1/state"]["recording"]["active"] = True
    cut.vswitcher["api/status"]["version"] = None
    faults = cut.faults()
    assert faults["strih inputs"] == [
        "strih, JXS cam1 src: set to cam1, port 7009; cam1, port 7001 declared",
        "strih, JXS cam4 src: no new picture between the two reads",
        "strih, JXS cam4 src: 0 pictures a second, 30 expected",
        "strih, JXS cam6 src: 10 pictures a second, 30 expected",
        "strih, JXS cam7 src: the strih's vswitcher has no such JPEG XS input",
        "strih, JXS cam7 src: its pictures: not read"]
    assert faults["OBS"] == ["the strih's vswitcher: records and no event is live"]
    assert faults["versions"] == ["strih vswitcher: version not read"]


def test_the_intercom_beside_vswitcher_has_its_own_pin(cut, main_pins):
    """camera-box#1658: vswitcher's phones need another hub than OBS's, pinned in a file of its own until the two are one.
    SNV, 25.12.2026: `strih intercom-hub 2.0.3, pinned v1.9.77`, the pin of a strih that OBS cuts."""
    (main_pins / "obs-release.pin").write_text("OBS_RELEASE_TAG=v0.4.87\n")
    (main_pins / "intercom-vswitcher-release.pin").write_text("INTERCOM_RELEASE_TAG=v2.0.3\n")
    cut.sides[STRIH]["intercom-hub"] = "2.0.3"
    [line] = _versions(cut)
    assert line.startswith("pins of mediabox main, read at 20")


def test_the_intercom_beside_vswitcher_off_its_own_pin_is_named(cut, main_pins):
    (main_pins / "obs-release.pin").write_text("OBS_RELEASE_TAG=v0.4.87\n")
    (main_pins / "intercom-vswitcher-release.pin").write_text("INTERCOM_RELEASE_TAG=v2.0.3\n")
    assert _versions(cut)[0] == "FAIL: strih intercom-hub 1.9.63, pinned v2.0.3"


def test_the_intercom_beside_obs_keeps_obss_pin(pp, main_pins):
    (main_pins / "obs-release.pin").write_text("OBS_RELEASE_TAG=v0.4.87\n")
    (main_pins / "intercom-vswitcher-release.pin").write_text("INTERCOM_RELEASE_TAG=v2.0.3\n")
    [line] = _versions(pp)
    assert line.startswith("pins of mediabox main, read at 20")


@pytest.mark.parametrize("text", ["# moved\n", "500"])
@pytest.mark.parametrize("file", ["intercom-vswitcher-release.pin", "capture-obs-release.pin"])
def test_a_pin_of_one_cutter_that_does_not_read_is_never_taken_for_one_that_is_gone(cut, main_pins, file, text):
    (main_pins / file).write_text(text)
    assert "mediabox main did not read (" in _versions(cut)[-1]


def test_the_cameras_of_a_strih_that_obs_cuts_have_their_own_pin(pp, main_pins):
    """PP, 27.12.2026: `cam1 vcapture 2.0.4, pinned v2.3.0`, the pin of the cameras of a strih that vswitcher cuts. PP's keep
    the version with the NDI output until vswitcher takes over there (camera-box#1441)."""
    (main_pins / "obs-release.pin").write_text("OBS_RELEASE_TAG=v0.4.87\n")
    (main_pins / "capture-release.pin").write_text("CAPTURE_RELEASE_TAG=v2.3.0\n")
    (main_pins / "capture-obs-release.pin").write_text("CAPTURE_RELEASE_TAG=v1.9.1\n")
    [line] = _versions(pp)
    assert line.startswith("pins of mediabox main, read at 20")


def test_a_camera_beside_obs_off_its_own_pin_is_named(pp, main_pins):
    (main_pins / "obs-release.pin").write_text("OBS_RELEASE_TAG=v0.4.87\n")
    (main_pins / "capture-obs-release.pin").write_text("CAPTURE_RELEASE_TAG=v2.0.4\n")
    lines = _versions(pp)
    assert [x.split(" vcapture ")[0] for x in lines[:-1]] == ["FAIL: cam1", "FAIL: cam4", "FAIL: cam6", "FAIL: cam7"]
    assert all(x.endswith(", pinned v2.0.4") for x in lines[:-1])


def test_the_cameras_beside_vswitcher_keep_the_one_pin(cut, main_pins):
    (main_pins / "obs-release.pin").write_text("OBS_RELEASE_TAG=v0.4.87\n")
    (main_pins / "capture-obs-release.pin").write_text("CAPTURE_RELEASE_TAG=v2.0.4\n")
    [line] = _versions(cut)
    assert line.startswith("pins of mediabox main, read at 20")


def test_a_vswitcher_that_is_off_leaves_the_strih_to_obs(pp):
    _cut_by_vswitcher(pp)
    pp.vswitcher["api/status"]["state"] = "off"
    assert "the strih's OBS: not read" in pp.faults()["OBS"][0]
