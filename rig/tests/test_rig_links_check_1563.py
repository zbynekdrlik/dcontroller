"""Issue 1563 -- the rig check of a venue without a painter (PP): links, sound, versions and load over a window.

The bad case is stream-pp on 16.12.2026 (issue 1553): the resend read "on" with a 7 ms reserve, every check was green and
1226 pictures of the service were damaged."""
import importlib.util
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parent.parent.parent
spec = importlib.util.spec_from_file_location("rig_links_check", ROOT / "rig" / "bin" / "rig_links_check.py")
rlc = importlib.util.module_from_spec(spec)
spec.loader.exec_module(rlc)

PINS = {"obs": "v0.4.90", "dsync": "1.35.26", "vcapture": "1.9.15", "intercom-cambox": "1.9.66"}


def _jxs(name, frames, **kw):
    c = {"id": f"jxs:x:{name}", "kind": "jxs", "direction": "in", "sink_input": name, "counters_since": "2026-12-16T21:15:20+01:00",
         "jxs_frames": frames, "jxs_lost_slices": 0, "jxs_concealed": 0, "jxs_undecodable": 0, "underruns": 0,
         "resend_hold_ms": 27, "jxs_asked_datagrams": 0, "jxs_recovered": 0, "jxs_too_late": 0, "bpp": 8.0, "fps": 30.0}
    c.update(kw)
    return c


def _dante(packets, **kw):
    c = {"id": "dante:x:dante-input", "kind": "dante", "direction": "in", "sink_input": "dante-input",
         "counters_since": "2026-12-16T21:15:20+01:00", "rx_packets": packets, "rx_loss": 0, "rx_gaps": 0, "underruns": 0}
    c.update(kw)
    return c


def _snap(frames, packets, cams=("cam6",)):
    s = {"strih": {"connections": [_jxs("JXS cam6 src", frames), _dante(packets)], "versions": {"obs": "v0.4.90", "dsync": "1.35.26"}},
         "stream": {"connections": [_jxs("JXS PGM src", frames, resend_hold_ms=70), _dante(packets)],
                    "versions": {"obs": "v0.4.90", "dsync": "1.35.26"}},
         "load": {"streaming": True, "recording": True}, "cams": {}}
    for c in cams:
        s["cams"][c] = {"capture_frames": frames * 2, "capture_lost": 0, "capture_dropped": 0, "capture_corrupted": 0,
                        "counters_since": "x", "versions": {"vcapture": "1.9.15+g7af4f6b3c8", "intercom-cambox": "1.9.66", "dsync": "1.35.26"}}
    return s


def _grade(a, b, minutes=10):
    return rlc.grade(a, b, minutes, PINS, cameras=["cam6"])


def _clean():
    return _snap(1000, 10000), _snap(19000, 190000)


def test_a_clean_loaded_window_passes():
    r = _grade(*_clean())
    assert r["pass"] is True and not r["fails"], r


def test_the_service_of_16_12_2026_fails():
    a, b = _clean()
    pgm = b["stream"]["connections"][0]
    pgm.update(jxs_lost_slices=105, jxs_concealed=14, resend_hold_ms=7, jxs_asked_datagrams=12, jxs_too_late=40)
    b["stream"]["connections"][1].update(rx_loss=160, rx_gaps=5)
    r = _grade(a, b)
    text = "\n".join(r["fails"])
    assert r["pass"] is False
    for what in ("JXS PGM src: 14 damaged pictures", "resend reserve 7 ms", "stream sound: 160 samples lost"):
        assert what in text, text


def test_data_recovered_in_time_is_reported_not_failed():
    a, b = _clean()
    b["stream"]["connections"][0].update(jxs_asked_datagrams=300, jxs_recovered=300)
    r = _grade(a, b)
    assert r["pass"] is True and any("300 recovered" in n for n in r["notes"]), r


@pytest.mark.parametrize("load", [{"streaming": False, "recording": True}, {"streaming": True, "recording": False}, {}])
def test_no_load_is_no_pass(load):
    a, b = _clean()
    b["load"] = load
    r = _grade(a, b)
    assert r["pass"] is False and any("no load" in f for f in r["fails"]), r


def test_what_was_not_read_fails_by_name():
    a, b = _clean()
    b["cams"] = {}
    b["strih"]["connections"] = [c for c in b["strih"]["connections"] if c["kind"] != "jxs"]
    del b["stream"]["connections"][1]["rx_loss"]
    text = "\n".join(_grade(a, b)["fails"])
    for what in ("cam6: not read", "JXS cam6 src: not read", "stream sound: rx_loss not published"):
        assert what in text, text


def test_a_restart_inside_the_window_fails():
    a, b = _clean()
    b["stream"]["connections"][0].update(jxs_frames=50, counters_since="2026-12-17T07:00:00+01:00")
    assert any("restarted" in f for f in _grade(a, b)["fails"])


def test_a_link_that_stood_still_fails():
    a, b = _clean()
    b["strih"]["connections"][0]["jxs_frames"] = a["strih"]["connections"][0]["jxs_frames"] + 100
    assert any("JXS cam6 src" in f and "frames" in f for f in _grade(a, b)["fails"])


def test_a_version_off_its_pin_fails():
    a, b = _clean()
    b["stream"]["versions"]["obs"] = "v0.4.89"
    assert any("stream obs v0.4.89, pinned v0.4.90" in f for f in _grade(a, b)["fails"])


def test_single_lost_captures_are_a_note_and_many_a_fail():
    a, b = _clean()
    b["cams"]["cam6"]["capture_lost"] = 2
    assert _grade(a, b)["pass"] is True
    b["cams"]["cam6"]["capture_lost"] = 60
    assert any("cam6: 60 captured frames lost" in f for f in _grade(a, b)["fails"])


def test_a_resend_switched_off_is_named():
    a, b = _clean()
    b["stream"]["connections"][0]["resend_hold_ms"] = 0
    assert any("resend is off" in f for f in _grade(a, b)["fails"])


def test_a_service_that_is_stopped_is_said_so_not_as_an_unread_version(monkeypatch):
    """dcontroller#259, the first run from dcontroller (SNV, 19.12.2026): "cam2 intercom-cambox: version not read" for a
    service camera-box stops in TEST mode. The box's own status says it is inactive."""
    services = [{"id": "vcapture", "version": "1.9.15+g7af4f6b3c8", "active": "active"},
                {"id": "intercom-cambox", "version": None, "active": "inactive"}, {"id": "dsync", "version": None},
                {"id": "obs", "version": "v0.4.90", "active": "unknown"}]  # the box could not ask systemd in time
    monkeypatch.setattr(rlc, "_get", lambda url, quiet=False: {"services": services} if url.endswith(":8893/api/status") else {
        "connections": [{"kind": "jxs", "counters_since": "x"}], "capture_frames": 1, "capture_lost": 0,
        "capture_dropped": 0, "capture_corrupted": 0})
    v = {"strih": "s", "stream": "t", "cameras": ["cam2"], "camera_net": "10.0.0"}
    snap = rlc.snapshot(v, {"streaming": True, "recording": True})
    fails = rlc.grade(snap, snap, 1, PINS, ["cam2"])["fails"]
    assert "cam2 intercom-cambox: not running (inactive)" in fails
    assert "cam2 dsync: version not read" in fails and not any("cam2 vcapture" in f for f in fails), fails
    assert not any("obs" in f for f in fails), "a state that says nothing is graded by the version"


@pytest.mark.parametrize("state, fails", [("on", []), ("off", ["stream obs: not running (inactive)"]),
                                          (None, ["stream obs: not running (inactive)"])])
def test_an_app_that_says_it_is_on_runs_whatever_its_unit_says(monkeypatch, state, fails):
    """dcontroller#259, SNV 22.12.2026: both OBS started outside `strih-obs.service`. The box's status said
    `active: inactive` of the unit beside `state: on`, the app's own word, and every check called them not running."""
    services = [{"id": "obs", "version": "v0.4.90", "active": "inactive", "state": state},
                {"id": "dsync", "version": "1.35.26", "active": "active", "state": None}]
    monkeypatch.setattr(rlc, "_get", lambda url, quiet=False: {"services": services})
    found = []
    rlc._versions("stream", rlc._services("t"), PINS, ("obs", "dsync"), found)
    assert found == fails


def _vswitcher(received, sound=True, **kw):
    """The strih's side as vswitcher 0.12.0 gives it (dcontroller#329); SOUND: what is counted of the sound."""
    camera = dict({"camera": "cam6", "way": "jpeg-xs", "address": "0.0.0.0:7006", "received": received, "damaged": 0, "lost": 0,
                   "resendHoldMs": 27, "asked": 0, "recovered": 0, "tooLate": 0}, **kw)
    said = {"signal": "ok", "delayMs": 31}
    counted = {"packets": received * 10, "lost": 0, "gaps": 0, "underruns": 0} if sound else {}
    answers = {"cameras": [camera, {"camera": "cam1", "way": "ndi"}], "state": {"sound": said},
               "sound": {**said, **counted}}
    side = rlc.vswitcher.side(lambda url, quiet=False: answers[url.rsplit("/", 1)[1]], "s", {"run_id": "r", "version": "0.12.0"})
    return {**side, "versions": {**side["versions"], "dsync": "1.35.26"}, "stopped": {}}


def _cut(**kw):
    a, b = _clean()
    a["strih"], b["strih"] = _vswitcher(1000), _vswitcher(19000, **kw)
    return a, b


def test_a_strih_that_vswitcher_cuts_is_graded_by_its_counts():
    r = _grade(*_cut())
    assert r["pass"], r["fails"]  # OBS's version is not asked for
    assert _grade(*_cut(damaged=2))["fails"] == ["JXS cam6 src: 2 damaged pictures"]
    assert _grade(*_cut(lost=11))["fails"] == ["JXS cam6 src: 11 pictures lost"]
    r = _grade(*_cut(lost=10))  # one a minute is a camera's own
    assert r["pass"] and "JXS cam6 src: 10 pictures lost" in r["notes"]


def test_what_vswitcher_does_not_say_is_not_published_never_a_pass():
    a, b = _cut(resendHoldMs=None, sound=False)
    assert _grade(a, b)["fails"] == ["JXS cam6 src: resend_hold_ms not published", "strih sound: not read"]


def test_losses_vswitcher_does_not_say_are_no_pass():
    a, b = _cut()
    for side in (a, b):
        del side["strih"]["connections"][0]["jxs_lost_frames"]
    a["strih"], b["strih"] = _vswitcher(1000, lost=None), _vswitcher(19000, lost=None)
    assert _grade(a, b)["fails"] == ["JXS cam6 src: jxs_lost_frames not published"]


def test_a_strih_is_read_from_the_program_that_has_its_cameras(monkeypatch):
    """dcontroller#329: an OBS that crashed goes on saying `on`, so with both on its counts decide."""
    monkeypatch.setattr(rlc.vswitcher.time, "sleep", lambda s: None)

    def cuts(obs, reads=(), vsw="on"):
        got = iter(reads)

        def get(url, quiet=False):
            if url.endswith("video-connections.json"):
                counts = next(got)
                return {} if counts is None else {"run_id": "r1", "connections": [
                    {"id": i, "direction": "in", "source": cam, "frames_received": n}
                    for i, (cam, n) in enumerate(zip(("cam2", "cam3", None), counts))]}
            return obs if ":8899/" in url else {"app": "vswitcher", "state": vsw}
        return (rlc.vswitcher.cutting(get, "s") or {}).get("app")

    on = {"app": "obs", "state": "on", "health": "warn"}
    assert cuts(on, [(100, None, 9), (250, None, 9)]) is None
    assert cuts(on, [(100, None, 9), (100, None, 900)]) == "vswitcher"  # graphics are no camera
    assert cuts(on, [(100, 900, 9), (5, 1050, 9)]) is None  # an input opened again counts anew
    # a read that failed says nothing: asked once more
    assert cuts(on, [None, (100, 1, 9), (100, 1, 9)]) == "vswitcher"
    assert cuts(on, [(100, 1, 9), None, (250, 1, 9)]) is None
    assert cuts(on, [None, None, None]) == "vswitcher"
    assert cuts({"app": "obs", "state": "off", "health": "ok"}) == "vswitcher"
    assert cuts({}) == "vswitcher"
    assert cuts({}, vsw="off") is None
