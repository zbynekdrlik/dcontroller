"""dcontroller#259 -- the release test (rig-test --kind release, rig/bin/rig_release.py and rig/bin/release/) as its unit
runs it, against the stand-ins of release_stands.py; the lease is the real one."""
from __future__ import annotations

import json
import os
import signal
import subprocess
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

import pytest

from release_stands import (
    CAMERA, CAMS, FILE, PAGE_FLIP, STEPS, STREAM, STRIH, TORN, ReleasePorts, evidence, left, lines, release, rr)
from test_program_audio_tones_1659 import hole, track
from test_rig_test_259 import NO_EVENT, _bash_lease, _lease_dir, _steps, rt

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "lease"))
import rig_test_routes as rtr  # noqa: E402
from release import cuts, judge, painter  # noqa: E402  (rig/bin, put on the path by release_stands)

THE_RIG = STEPS[:STEPS.index("clean-up")]


@pytest.fixture
def ports(tmp_path, monkeypatch):
    return ReleasePorts(tmp_path, monkeypatch)


def _faults(report):
    return {s["step"]: [ln for ln in s["lines"] if ln.startswith("FAIL")] for s in report["steps"] if not s["ok"]}


def _in_the_cuts(ports, do, window=3):
    """DO() once, while the camera of WINDOW is on program."""
    done = []

    def at(what):
        if not done and isinstance(what, float) and sum(w == "program" for w, _ in ports.vsw.told) == window + 1:
            done.append(1)
            do()
    ports.at = at


# --- a good run ------------------------------------------------------------------------------------------

def test_a_good_run_passes_and_leaves_the_rig_as_it_found_it(ports, tmp_path):
    held = []

    def at(what):
        if "recording-verdict" in str(what) or " scp " in str(what):
            held.append(_lease_dir().exists())
    ports.at = at
    rc, report = release(ports, tmp_path)
    assert rc == 0 and report["verdict"] == "pass", report
    assert _steps(report) == [(s, True) for s in STEPS]
    assert report["kind"] == "release" and report["minutes"] == 0 and "evidence" not in report
    assert left(ports) == {} and not _lease_dir().exists() and evidence() == set()
    assert len(held) == 5 and not any(held), "copying and decoding need no rig: the lease is let go before"
    # what was measured is what an event has: four phones, the load for all of it
    _, start, env = next(c for c in ports.calls if c[0] == "load-start")
    assert env["E2E_LOAD_PHONES"] == "4" and start[-1] == str(8 * 60 + rt.LOAD_EXTRA_S)
    # the load ends before the crew's picture goes, which its monitors watch
    order = [c[0] if c[0] != "vsw" else c[1] for c in ports.calls]
    assert order.index("load-stop") < len(order) - 1 - order[::-1].index("ndi/crew")


# --- the recording on the stream PC (#482) ---------------------------------------------------------------

def _others(ports):
    """Files of a service and of somebody's trial beside this test's recording."""
    for name in ("2026-12-26 09-51-30.mp4", "2026-12-27 08-59-58.mp4.part", "2026-12-27 08-59-59.mp4"):
        (ports.box / "rec" / name).write_bytes(b"theirs")
    return sorted(p.name for p in (ports.box / "rec").iterdir())


def _when_judged(ports, do):
    """DO() once, when the copies are here and the verdict is made of them."""
    done = []

    def at(what):
        if not done and "--merge-partials" in str(what):
            done.append(1)
            do()
    ports.at = at


def test_a_passed_run_takes_its_recording_off_the_stream_pc_and_nothing_else(ports, tmp_path):
    before = _others(ports)
    rc, report = release(ports, tmp_path)
    assert rc == 0 and _steps(report) == [(s, True) for s in STEPS] and STEPS[-1] == "recording"
    assert sorted(p.name for p in (ports.box / "rec").iterdir()) == [n for n in before if n != ports.stream_file.name]
    assert (ports.box / "rec" / FILE).exists(), "vswitcher makes its own room"
    assert lines(report, "recording") == [f"{STREAM}:{ports.stream_file}: taken away, 0.00 GB"]


def test_a_run_that_did_not_pass_leaves_its_recording_there(ports, tmp_path):
    ports.decoder(verdict=[(("overall_pass",), False)])
    rc, report = release(ports, tmp_path)
    assert rc == 1 and ports.stream_file.exists() and "recording" not in [s for s, _ in _steps(report)]
    assert any(str(ports.stream_file) in ln for ln in lines(report, "decode")), "its name is in the report"


@pytest.mark.parametrize("change", [
    lambda f: f.write_bytes(f.read_bytes() + b"more"),
    lambda f: os.utime(f, (5, 5)),
    lambda f: (f.rename(f.with_suffix(".moved")), f.symlink_to(f.with_suffix(".moved"))),
], ids=["it-grew", "written-again", "a-link"])
def test_a_recording_that_is_another_file_by_now_stays_and_fails_nothing(ports, tmp_path, change):
    _when_judged(ports, lambda: change(ports.stream_file))
    rc, report = release(ports, tmp_path)
    assert rc == 0 and report["verdict"] == "pass" and ports.stream_file.exists()
    assert lines(report, "recording") == [f"{STREAM}:{ports.stream_file}: stays there, it is not the file that was judged any more"]


def test_a_recording_that_is_gone_already_is_said(ports, tmp_path):
    _when_judged(ports, ports.stream_file.unlink)
    rc, report = release(ports, tmp_path)
    assert rc == 0 and lines(report, "recording") == [f"{STREAM}:{ports.stream_file}: somebody has taken it away already"]


def test_a_recording_that_cannot_be_taken_away_is_said_in_the_machines_words(ports, tmp_path):
    folder = ports.box / "rec"
    _when_judged(ports, lambda: folder.chmod(0o555))
    try:
        rc, report = release(ports, tmp_path)
    finally:
        folder.chmod(0o755)
    [line] = lines(report, "recording")
    assert rc == 0 and ports.stream_file.exists()
    assert line.startswith(f"{STREAM}:{ports.stream_file}: stays there, rc 1: rm: ") and line.endswith("Permission denied"), line


def test_a_stream_pc_that_is_away_by_then_keeps_it_and_the_test_has_passed(ports, tmp_path):
    _when_judged(ports, lambda: ports.down.add("stream"))
    rc, report = release(ports, tmp_path)
    assert rc == 0 and report["verdict"] == "pass" and "evidence" not in report and ports.stream_file.exists()
    assert lines(report, "recording") == [f"{STREAM}:{ports.stream_file}: stays there, rc 255: ssh: connect to host {STREAM} port 22: "
                                          "No route to host"]


def test_the_windows_have_the_names_of_the_cuts_that_were_made(ports, tmp_path):
    when = []
    post = ports.vsw.post

    def told(what, body):
        if what == "program":
            when.append((body["source"], ports.time_ns()))
        return post(what, body)

    ports.vsw.post = told
    seen = []
    ports.at = lambda what: seen.append(json.loads(Path(what.split("--switch-schedule ")[1].split()[0]).read_text())) \
        if "--switch-schedule" in str(what) else None
    release(ports, tmp_path)
    made = when[1:-1]  # the first camera comes on in the set-up, the last cut is the way back
    assert [c for c, _ in made] == CAMS * 2
    assert len(seen) == 2 and seen[0] == seen[1]
    assert [(w["cambox"].lower(), w["start_ns"]) for w in seen[0]] == made
    assert all(a["end_ns"] == b["start_ns"] for a, b in zip(seen[0], seen[0][1:]))
    assert all(60e9 <= w["end_ns"] - w["start_ns"] < 61e9 for w in seen[0])


def test_a_camera_the_test_picture_does_not_reach_is_not_recorded(tmp_path, monkeypatch):
    """SNV's cam3 since 31.12.2026: behind the stage, black in TEST. Its box goes on sending."""
    far = CAMS[-1]
    black = {"items": [{"name": c, "state": "ok", "why": ""} for c in CAMS[:-1]]
             + [{"name": far, "state": "idle", "why": "health bad: the picture is black (luma p99 0)"}]}
    ports = ReleasePorts(tmp_path, monkeypatch, reads=[black])
    venues = rt.store.load_venues()
    venues["pp"]["no_test_picture"] = [far]
    monkeypatch.setattr(rt.store, "load_venues", lambda: venues)
    rc, report = release(ports, tmp_path)
    assert rc == 0 and report["verdict"] == "pass", report
    cut = [body["source"] for kind, what, body in (c for c in ports.calls if c[0] == "vsw") if what == "program"]
    assert far not in cut and set(CAMS[:-1]) <= set(cut)
    assert f"{far}: off on purpose (TEST)" in lines(report, "readiness")


def test_the_decoder_gets_what_was_recorded_and_the_painters_own_id(ports, tmp_path):
    release(ports, tmp_path)
    of = {(a[a.index("--extract-partial") + 1] if "--extract-partial" in a else "merge"): a for a in ports.decoded()}
    root = f"{os.environ['RIG_RELEASE_DIR']}/pp-test-1"
    assert of["strih"] == ["--extract-partial", "strih", "--strih", f"{root}/copies/strih.mkv", "--capture-fps", "30",
                           "--cam2-run-id", "4242", "--out",
                           f"{root}/strih.json"]
    assert of["stream"] == ["--extract-partial", "stream", "--stream", f"{root}/copies/stream.mp4", "--capture-fps", "30",
                            "--strih-emit-fps", "30", "--stream-capture-fps", "30", "--cam2-run-id", "4242", "--av-marker-log",
                            f"{root}/markers.csv", "--switch-schedule", f"{root}/schedule.json", "--out", f"{root}/stream.json"]
    assert of["merge"] == ["--merge-partials", f"strih={root}/strih.json", "--merge-partials", f"stream={root}/stream.json",
                           "--min-secs", "300", "--capture-fps", "30", "--strih-emit-fps", "30", "--stream-capture-fps", "30",
                           "--cam2-run-id", "4242", "--switch-schedule", f"{root}/schedule.json", "--out-dir", f"{root}/pictures",
                           "--json", f"{root}/verdict.json", "--av-expected-ms", "-46"]
    # Before the builds of this machine (nice 10 and more), after what people do on it: at the lowest priority the stream PC's
    # recording did not come to its end in an hour (27.12.2026, load 50 to 70).
    run = [c[1][:4] for c in ports.calls if c[0] == "decode"]
    assert len(run) == 4 and all(cmd[:3] == ["nice", "-n", "5"] and cmd[3] != "ionice" for cmd in run)
    [copy, _] = [c[1] for c in ports.calls if c[0].startswith("scp-")]
    assert copy[copy.index("-l") + 1] == "200000", "200 Mb/s: a recording never fills a machine's network card"


def test_the_report_names_every_version_and_what_it_does_not_measure(ports, tmp_path):
    _, report = release(ports, tmp_path)
    assert "strih: dsync 1.35.29, intercom-hub 2.0.4, vswitcher 1.7.0" in lines(report, "versions")
    assert "cam4: dsync 1.35.29, vcapture 2.4.0" in lines(report, "versions")
    assert lines(report, "picture")[-1] == "not measured by this test: the colours, the pictures on the imag screens"
    assert lines(report, "decode")[-1] == "not measured by this run: the video on YouTube"


def test_the_crews_output_that_was_on_stays_and_the_codes_a_dead_test_left_go(ports, tmp_path):
    ports.stream(burn=True)
    ports.vsw.state["ndi"]["crew"]["on"] = ports.vsw.state["measurementCode"] = True
    rc, report = release(ports, tmp_path)
    assert rc == 0 and left(ports) == {"crew": True}, report
    assert lines(report, "clean-up")[:2] == [
        "the strih's vswitcher: the code for measuring is off (it was on before the test)",
        "the stream PC's OBS: the marker is off (it was on before the test)"]


def test_a_graphic_over_the_program_is_off_while_it_records_and_on_again_after_it(ports, tmp_path):
    """SNV, 27.12.2026: Presenter's welcome with its countdown covered the QR codes of the whole recording, 6853 of 11131
    pictures did not read, and the decoder did not come to an end."""
    ports.vsw.state["cg"]["presenter"]["state"] = "on"
    post, seen = ports.vsw.post, []

    def records(what, body):
        if what == "recording":
            seen.append(ports.vsw.state["cg"]["presenter"]["state"])
        return post(what, body)
    ports.vsw.post = records
    rc, report = release(ports, tmp_path)
    assert rc == 0 and seen == ["off", "off"], report
    assert left(ports) == {"graphics": ["presenter"]}
    assert ("cg/presenter", {"on": False, "fadeMs": 0}) in ports.vsw.told
    assert lines(report, "set-up")[-1].endswith(", over the program: the graphic 'presenter', off for the test")
    assert "the strih's vswitcher: the graphic 'presenter' is on as before the test" in lines(report, "clean-up")


def test_a_graphic_that_somebody_puts_over_the_program_ends_the_test_and_stays(ports, tmp_path):
    _in_the_cuts(ports, lambda: ports.vsw.state["cg"]["sp-program"].update(state="fading-in"))
    rc, report = release(ports, tmp_path)
    assert rc == 2 and lines(report, "cuts") == ["the strih's vswitcher: somebody put the graphic 'sp-program' over the program"]
    assert left(ports) == {"graphics": ["sp-program"]}


def test_a_graphic_that_is_on_again_already_is_not_put_on_twice(ports, tmp_path):
    ports.vsw.state["cg"]["presenter"]["state"] = "on"
    _in_the_cuts(ports, lambda: ports.vsw.state["cg"]["presenter"].update(state="on"))
    rc, report = release(ports, tmp_path)
    assert rc == 2 and left(ports) == {"graphics": ["presenter"]}
    assert [b["on"] for what, b in ports.vsw.told if what == "cg/presenter"] == [False], report


# --- each gate fails by its name ---------------------------------------------------------------------------

LOSS, CONT, AV = ("full_chain", "loss"), "all_cambox_continuity", "all_cambox_av_sync"


@pytest.mark.parametrize("verdict, line", [
    ([((*LOSS, "strih", "missing_ids"), [7, 8]), ((*LOSS, "strih", "zero_loss"), False)],
     "FAIL: the strih's program at the stream PC, lost pictures: 2 in 376 s, 0 not readable (limit 0 in at least 300 s)"),
    ([((*LOSS, "stream", "analyzed_secs"), 120), ((*LOSS, "stream", "span_ok"), False)],
     "FAIL: the stream PC's recording, lost pictures: 0 in 120 s, 0 not readable (limit 0 in at least 300 s)"),
    ([((*LOSS, "stream", "hold", "max_hold_frames"), 9), ((*LOSS, "stream", "hold", "within_bound"), False)],
     "FAIL: the stream PC's recording, one picture held: 9 pictures at most (limit 4)"),
    ([(("latency", "cam_strih_gate", "p99_ms"), 512.0), (("latency", "cam_strih_gate", "pass"), False)],
     "FAIL: camera to strih, in the strih's recording: 99 % within 512 ms (limit 400 ms), the shortest 77 ms (below 0: the clocks are "
     "apart)"),
    ([(("nodes", "strih", "analyzed_secs"), 60.0)], "FAIL: the strih's recording, its length: 60 s (at least 480 s, all windows)"),
    ([((CONT, "segments", 2, "gaps"), 2)],
     "FAIL: cam6, window 1: 1751 pictures, 0 not readable (limit 4), 0 twice (limit 1), 2 missing (limit 1)"),
    ([((CONT, "segments", 5, "copies"), 3)],
     "FAIL: cam4, window 2: 1751 pictures, 0 not readable (limit 4), 3 twice (limit 1), 0 missing (limit 1)"),
    ([((CONT, "segments", 0, "undecodable"), 5)],
     "FAIL: cam1, window 1: 1751 pictures, 5 not readable (limit 4), 0 twice (limit 1), 0 missing (limit 1)"),
    ([((CONT, "segments", 3, "frames"), 0)],
     "FAIL: cam7, window 1: 0 pictures, 0 not readable (limit 4), 0 twice (limit 1), 0 missing (limit 1)"),
    ([((CONT, "total_undecodable"), 16), ((CONT, "run_wide_undecodable_within_floor"), False)],
     "FAIL: all windows, not readable: 16 of 14008 pictures (limit 15)"),
    ([((CONT, "overall_pass"), False)], "FAIL: all windows: did not pass"),
    ([((CONT, "cadence_judder_gate", "worst_paired_fraction"), 0.2), ((CONT, "cadence_judder_gate", "pass"), False)],
     "FAIL: judder: 0.200 of the pictures at worst (limit 0.05)"),
    ([((CONT, "cadence_uniformity_gate", "worst_uniform_fraction"), 0.5), ((CONT, "cadence_uniformity_gate", "pass"), False)],
     "FAIL: even steps: 0.500 of the pictures at worst (at least 0.95)"),
    ([((CONT, "duplication_masked_cadence", "worst_raw_duplicate_fraction"), 0.17), ((CONT, "duplication_masked_cadence", "pass"), False)],
     "FAIL: doubled pictures: 0.170 at worst (limit 0.1 in a masked window)"),
    ([((CONT, "tear", "windows", 1, "tear_frames"), 40), ((CONT, "tear", "windows", 1, "tear_gate_pass"), False)],
     "FAIL: torn pictures: 40 in a window at worst (limit 0.005 of them, from 6 on)"),
    ([((CONT, "tear", "signal_operable"), False)], "FAIL: torn pictures: not measured: the small codes that show it were not readable"),
    ([((CONT, "cold_cut_onset", "worst_wakeup_latency_ns"), 300_000_000), ((CONT, "cold_cut_onset", "pass"), False)],
     "FAIL: first picture after a cut: after 300 ms at worst in 3 cuts (limit 67 ms)"),
    ([((AV, "cam6", "av_offset_ms"), -120.0), ((AV, "cam6", "gate_pass"), False)],
     "FAIL: cam6, picture minus sound: -120 ms (limit -46 +-30 ms)"),
    ([((AV, "cam6"), {"av_offset_ms": None, "gate_pass": False, "verdict": "unknown"})],
     "FAIL: cam6, picture minus sound: not measured (unknown)"),
    ([(("frozen_leg", "frozen"), [{"cambox": "CAM7"}])], "FAIL: frozen cameras: cam7"),
    ([((*LOSS,), {})], "FAIL: the strih's program at the stream PC, lost pictures: not measured (no 'strih' there)"),
    ([((CONT, "tear"), {})], "FAIL: torn pictures: not measured (no 'signal_operable' there)"),
    ([(("overall_pass",), False)], "FAIL: vstack's verdict: did not pass, and none of the gates above says why"),
], ids=lambda v: v[6:46] if isinstance(v, str) else None)
def test_a_picture_gate_fails_by_its_name_with_its_figure_and_its_limit(ports, tmp_path, verdict, line):
    ports.decoder(verdict=[*verdict, (("overall_pass",), False)])
    rc, report = release(ports, tmp_path)
    assert rc == 1 and report["verdict"] == "fail", report
    assert set(_faults(report)) == {"picture"} and line in _faults(report)["picture"], _faults(report)
    assert left(ports) == {}


def test_a_verdict_of_other_windows_than_the_cuts_never_passes(ports, tmp_path):
    ports.decoder(verdict=[((CONT, "segments", 0, "cambox"), "CAM7")])
    rc, report = release(ports, tmp_path)
    assert rc == 1 and "FAIL: the windows of the cameras: 8 judged, 8 were cut, or in another order" in lines(report, "picture")


def test_a_hole_in_the_sound_fails_it_by_its_time_on_its_channel(ports, tmp_path):
    ports.sound = [track(6.0), track(6.0, edit=hole(3.45, 48))]
    rc, report = release(ports, tmp_path)
    assert rc == 1 and set(_faults(report)) == {"sound"}, report
    [gate, where] = _faults(report)["sound"]
    assert gate.startswith("FAIL: channel 2 of the stream PC's recording: 1 clicks, steps or gaps in 489 s (limit 0), ")
    assert "at 3.4" in where


def test_a_sound_shorter_than_the_recording_never_passes(ports, tmp_path):
    ports.heard_s = 60.0
    rc, report = release(ports, tmp_path)
    assert rc == 1 and _faults(report) == {"sound": [
        f"FAIL: channel {k} of the stream PC's recording: only 60 s of sound, 480 s were recorded" for k in (1, 2)]}, report


def test_a_judge_of_the_sound_that_hangs_leaves_the_picture_judged(ports, tmp_path):
    def at(what):
        if str(rr.TONES_JUDGE) in str(what):
            raise subprocess.TimeoutExpired(what, 1)
    ports.at = at
    rc, report = release(ports, tmp_path)
    assert rc == 1 and _faults(report) == {"sound": ["FAIL: the recorded sound: not measured: its judge gave no answer"]}, report
    assert "its sound: not judged in 600 s" in lines(report, "decode") and _steps(report)[-2] == ("picture", True)


def test_the_recording_starts_when_the_tones_have_come_all_the_way(ports, tmp_path):
    """Through FOH, the mixer and OBS's delay of the sound a tone takes a second (28.12.2026): a recording that starts with
    the painter's word has none at its beginning, and that is no hole."""
    seen = []
    ports.at = lambda what: seen.append((ports.clock, str(what)))
    release(ports, tmp_path)
    asked = next(at for at, what in seen if "> /run/rig-pilot-tones" in what)
    recorded = next(at for at, what in seen if f"{rr.STREAM_OBS} record" in what)
    assert recorded - asked >= 3


def test_tones_that_do_not_come_fail_the_run_and_the_picture_is_measured_all_the_same(ports, tmp_path):
    (ports.box / "no-tones").touch()
    ports.sound = [track(6.0, level=0.0)] * 2
    rc, report = release(ports, tmp_path)
    assert rc == 1 and set(_faults(report)) == {"tones", "sound"}, report
    assert lines(report, "tones") == ["cam4: the tones are not on: no word of the painter in 10 s"]
    assert "not measured: the 17527 Hz tone is not in the track" in _faults(report)["sound"][0]
    assert left(ports) == {}


@pytest.mark.parametrize("who, count, by, line", [
    ("cam6", "damaged", 4, "FAIL: cam6 at vswitcher: 14670 pictures, 4 damaged (limit 0)"),
    ("cam1", "tooLate", 3, "FAIL: cam1 at vswitcher: 14670 pictures, 2 too late (limit 0)"),
    ("cam1", "received", 5, "FAIL: cam1 at vswitcher: not measured: vswitcher counted anew in between"),
    ("sound", "gaps", 3, "FAIL: the sound at vswitcher: 14670 packets, 1 gaps (limit 0)"),
])
def test_a_count_of_vswitcher_that_rises_fails_by_its_name(ports, tmp_path, who, count, by, line):
    _in_the_cuts(ports, lambda: ports.vsw.faults.update({(who, count): by}))
    rc, report = release(ports, tmp_path)
    assert rc == 1 and _faults(report) == {"vswitcher": [line]}, _faults(report)


@pytest.mark.parametrize("change, line", [
    ({("FOH-pp", "app.late"): 9}, "FAIL: foh-pp, lost sound: 7 blocks its program gave late (limit 0)"),
    ({("mbc-pp", "rx.gaps"): 2, ("mbc-pp", "rx.lost_frames"): 96}, "FAIL: mbc-pp, lost sound: 1 gaps, 48 samples lost (limit 0)"),
    ({("mbc-pp", "run_start_unix_ms"): 6}, "FAIL: mbc-pp, lost sound: not measured: it started again in between"),
    ({("mbc-pp", "app"): None}, "FAIL: mbc-pp, lost sound: not measured: its program hands no counts over"),
    ({("mbc-pp", "app.startup_missed"): 9}, "FAIL: mbc-pp, lost sound: not measured: its program started or loaded a set in between"),
    ({("mbc-pp", "rx.packets"): 400}, "FAIL: mbc-pp, lost sound: not measured: no sound came to it for a while"),
    ({("mbc-pp", "gone"): 1}, "FAIL: mbc-pp, lost sound: not measured: it was not read before the recording and after it"),
    ({("mbc-pp", "age_s"): 55}, "FAIL: mbc-pp, lost sound: not measured: it was not read before the recording and after it"),
], ids=lambda v: v[6:60] if isinstance(v, str) else None)
def test_sound_lost_on_a_dante_device_fails_by_its_name(ports, tmp_path, change, line):
    _in_the_cuts(ports, lambda: ports.losses.update(change))
    rc, report = release(ports, tmp_path)
    assert rc == 1 and _faults(report) == {"Dante loss": [line]}, report


@pytest.mark.parametrize("part, count", [("rx", "gaps"), ("tx", "restarts"), ("app", "late")])
def test_a_count_that_the_box_does_not_give_is_no_count_of_zero(part, count):
    def read(at, packets):
        n = {"device": "mbc-pp", "at": at, "run_start_unix_ms": 1, "read_unix_ms": int(at * 1000), "engine": None,
             "rx": {"packets": packets, "gaps": 0, "lost_frames": 0, "late_packets": 0},
             "tx": {"restarts": 0, "send_errors": 0, "silent_samples": 0}, "app": {"missed": 0, "late": 0, "startup_missed": 0}}
        return {"mbc-pp": n}
    reads = [read(1.0, 5), read(120.0, 50)]
    assert judge.dante(reads, ["mbc-pp"], 2.0, 100.0) == (True, ["mbc-pp, lost sound: no count rose in 45 packets (limit 0)"])
    for r in reads:
        del r["mbc-pp"][part][count]
    assert judge.dante(reads, ["mbc-pp"], 2.0, 100.0) == (False, [f"FAIL: mbc-pp, lost sound: not measured (no '{count}' there)"])
    assert judge.dante(reads, ["other"], 2.0, 100.0)[1][-1] == f"mbc-pp, not judged: not measured (no '{count}' there)"


def test_the_losses_of_another_device_are_said_and_fail_nothing(ports, tmp_path):
    _in_the_cuts(ports, lambda: ports.losses.update({("stage-pp", "rx.gaps"): 5}))
    rc, report = release(ports, tmp_path)
    assert rc == 0 and "stage-pp counted a loss too, not judged: 4 gaps" in lines(report, "Dante loss")


def test_a_phone_that_saw_too_little_fails_the_run(tmp_path, monkeypatch):
    ports = ReleasePorts(tmp_path, monkeypatch)
    ports.totals = ports.totals.replace("phone=3 pictures=99999", "phone=3 pictures=99")
    rc, report = release(ports, tmp_path)
    assert rc == 1 and [s for s, ok in _steps(report) if not ok] == ["load totals"]
    assert lines(report, "load totals")[0].startswith("phone 3 got 99 pictures in at least")


def test_a_version_that_does_not_read_fails_by_its_machine(ports, tmp_path, monkeypatch):
    monkeypatch.setattr(ports, "versions", lambda host: {} if host == CAMERA else ReleasePorts.versions(ports, host))
    rc, report = release(ports, tmp_path)
    assert rc == 1 and _faults(report) == {"versions": ["FAIL: cam4: not read: vcapture, dsync"]}, report


# --- nothing is begun ---------------------------------------------------------------------------------------

def test_a_venue_without_a_test_camera_has_no_release_test(tmp_path, capsys):
    out = tmp_path / "r.json"
    assert rt.main(["--venue", "pp", "--kind", "release", "--out", str(out), "--id", "pp-1"]) == 2
    report = json.loads(out.read_text())
    why = "venue pp has no test camera to paint the test picture, so it has no release test"
    assert report["steps"] == [{"step": "refused", "ok": False, "lines": [why]}] and report["kind"] == "release"
    assert why in capsys.readouterr().err


@pytest.mark.parametrize("mode, first", [
    ("EVENT", "mode: EVENT"), (None, "mode: not read (no route), judged as EVENT")])
def test_a_venue_that_is_not_in_test_is_left_alone(ports, tmp_path, mode, first):
    ports.mode = mode
    rc, report = release(ports, tmp_path)
    assert rc == 2 and [s for s, _ in _steps(report)] == ["mode", "prepare", "clean-up"]
    assert lines(report, "mode") == [first, "FAIL: the release test needs the painter's test picture, which the test camera "
                                            "paints only in TEST: nothing is done"]
    assert ports.vsw.told == [] and left(ports) == {} and not _lease_dir().exists() and evidence() == set()


def test_a_stream_pc_in_use_in_test_ends_the_run_before_the_lease(tmp_path, monkeypatch):
    ports = ReleasePorts(tmp_path, monkeypatch, event=[dict(NO_EVENT, event_live=True)])
    rc, report = release(ports, tmp_path)
    assert rc == 1 and lines(report, "mode") == [
        "mode: TEST", "FAIL: restreamer on the stream PC: an event is live and the rig stands in TEST"]
    assert "lease" not in [s for s, _ in _steps(report)] and ports.vsw.told == []


@pytest.mark.parametrize("breaks, step, words", [
    (lambda p: setattr(p, "room", 5 * 10**9), "prepare", "no room to decode: 5.0 GB free, 12.8 GB needed"),
    (lambda p: setattr(p, "websocket", False), "prepare", "missing: the Python module numpy"),
    (lambda p: (p.tmp / "probe-tools" / "recording-verdict").unlink(), "prepare", "missing: recording-verdict in the probe tools"),
    (lambda p: setattr(p, "cutter", "obs"), "versions",
     "FAIL: strih: vswitcher does not say that it cuts there; this test cuts and records with it"),
    (lambda p: (p.box / "painter").write_text("failed\n"), "painter", "cam4: the painter does not run (failed)"),
    (lambda p: (p.box / "run_id").write_text(""), "painter", "cam4: the painter does not say its run id"),
    (lambda p: (p.box / "silent").touch(), "painter", "cam4: the painter plays no marker: its log stood at 2002 lines for 2 s"),
    (lambda p: (p.box / "presenter").write_text(PAGE_FLIP + TORN), "painter",
     "cam4: the painter draws torn pictures: it found the graphics card taken when it started; cam2-painter has to be started again"),
    (lambda p: p.down.add("camera"), "painter", "cam4: rc 255: ssh: connect to host 10.76.9.64 port 22: No route to host"),
    (lambda p: p.vsw.state.update(recording={"active": True, "file": "x.mkv"}), "set-up",
     "the strih's vswitcher records already (x.mkv): nothing is changed"),
    (lambda p: setattr(p.vsw, "down", True), "set-up", "the strih's vswitcher: OSError: timed out"),
    (lambda p: p.stream(filter=None), "set-up", "the stream PC's OBS: stream-obs: 'JXS PGM src' has no filter"),
    (lambda p: p.stream(inputs=["x"]), "set-up", "the stream PC's OBS: stream-obs: OBS has no source 'JXS PGM src'"),
], ids=lambda v: v if isinstance(v, str) and len(v) < 10 else "")
def test_what_the_test_needs_and_does_not_find_ends_it_before_a_recording(ports, tmp_path, breaks, step, words):
    breaks(ports)
    was = json.dumps(ports.vsw.state)
    rc, report = release(ports, tmp_path)
    assert rc == 2 and [s for s, ok in _steps(report) if not ok] == [step], report
    assert any(ln.startswith(words) for ln in lines(report, step)), lines(report, step)
    assert json.dumps(ports.vsw.state) == was and not [a for a in ports.obs_now()["asked"] if a[0] == "StartRecord"]
    assert not _lease_dir().exists() and evidence() == set()


@pytest.mark.parametrize("before, now", [(TORN, PAGE_FLIP), (TORN, ""), ("", "")], ids=["drawn-well-since", "silent-since", "silent"])
def test_the_painters_newest_start_says_how_it_draws(ports, tmp_path, before, now):
    """A painter that says nothing about its way goes on: its pictures are judged."""
    (ports.box / "before").write_text("2026-12-26 frame-probe start: mode=paint run_id=1717 fps=60\n" + before)
    (ports.box / "presenter").write_text(now)
    rc, report = release(ports, tmp_path)
    assert rc == 0 and lines(report, "painter")[0] == "cam4: run id 4242", report


@pytest.mark.parametrize("off, way, most", [(-1.0, 0.02, 1.0), (1.0, 0.02, 1.0), (0.0, 1.1, 1.1)], ids=["slow", "fast", "read-too-slowly"])
def test_a_clock_that_is_off_would_put_the_cuts_in_the_wrong_place(ports, tmp_path, off, way, most):
    ports.clock_off, ports.way_s = off, way
    rc, report = release(ports, tmp_path)
    assert rc == 2 and ports.vsw.told == [] and lines(report, "painter") == [
        f"cam4: up to {most} s lie between its clock and this machine's (limit 0.8 s): the cuts could not be placed"]


def test_the_time_a_login_takes_is_not_the_clocks_fault(ports, tmp_path):
    ports.login_s, ports.clock_off = 9.0, 0.3
    rc, report = release(ports, tmp_path)
    assert rc == 0 and lines(report, "painter")[-1] == "cam4: its clock is within 0.3 s of this machine's", report


def test_a_clock_that_is_not_read_ends_the_test_in_the_words_of_ssh(ports, tmp_path):
    (ports.box / "here" / "sshpass").write_text("#!/bin/bash\necho 'Connection closed by remote host' >&2; exit 255\n")
    rc, report = release(ports, tmp_path)
    assert rc == 2 and lines(report, "painter") == ["cam4: rc 255: Connection closed by remote host"], report


def test_a_clock_is_known_as_closely_as_the_quickest_reads_of_it():
    first, second = "0 2000000000 3000000000\n", "4000000000 4250000000 7000000000\n"  # 2 s there, 1 back; 0.25 there, 2.75 back
    assert painter.clock_within(first) == 2.0 and painter.clock_within(first + second) == 1.0
    assert painter.clock_within("") is None and painter.clock_within("1  2\n") is None


def test_a_camera_that_is_not_ready_ends_the_run_before_anything_is_changed(tmp_path, monkeypatch):
    off = {"items": [{"name": "cam6", "state": "off", "why": ""}, {"name": "stage display", "state": "ok", "why": ""}]}
    ports = ReleasePorts(tmp_path, monkeypatch, reads=[off])
    rc, report = release(ports, tmp_path)
    assert rc == 1 and _steps(report)[-3:] == [("readiness", False), ("cameras", False), ("clean-up", True)]
    assert lines(report, "cameras") == ["not ready, so nothing is recorded: cam6"] and ports.vsw.told == []


@pytest.mark.parametrize("why, passes", [("no-camera-link", True), ("the panel did not answer", False), ("on program", False)])
def test_no_camera_with_its_shading_control_fails_no_release(tmp_path, monkeypatch, why, passes):
    """28.12.2026 14:18, the first run through the workflow: readiness said "not judged here" of every shading
    control, and the load's totals failed the release for the same reason. A camera last seen on program has its
    control: it was off program most of the time, so something else kept it from a step."""
    ports = ReleasePorts(tmp_path, monkeypatch)
    ports.totals = (ports.totals[:ports.totals.index("shading:")]
                    + "shading: previews=3336 preview_errors=0 steps=0 step_errors=0 skipped=205\n"
                    f"shading: no step on cam4: {why}\nshading: no step on cam6: relay-unreachable\n")
    rc, report = release(ports, tmp_path)
    said = f"the active shading made no step: cam4: {why}, cam6: relay-unreachable"
    assert said in lines(report, "load totals"), report
    assert [s for s, ok in _steps(report) if not ok] == ([] if passes else ["load totals"])
    assert rc == (0 if passes else 1)


def test_what_is_only_switched_off_between_events_is_said_and_fails_no_release(tmp_path, monkeypatch, capsys):
    # 28.12.2026: the stage TVs are off and the test camera stands without its camera's control: no run could ever pass
    off = {"items": [{"name": "cam4", "state": "ok", "why": ""}, {"name": "cam6", "state": "ok", "why": ""},
                     {"name": "stage TV SD2", "state": "idle", "why": 'health is "bad", wanted "ok"'},
                     {"name": "cam4 shading control", "state": "off", "why": ""},
                     {"name": "cam6 cameraman screen", "state": "ok", "why": "", "read": {"kind": "screen", "target": "cam6"}}]}
    ports = ReleasePorts(tmp_path, monkeypatch, reads=[off])
    rc, report = release(ports, tmp_path)
    assert rc == 0 and report["verdict"] == "pass", _faults(report)
    assert "      not ready, not judged here: cam4 shading control: off\n" in capsys.readouterr().out, "who runs it by hand reads it too"
    assert lines(report, "readiness")[:2] == ['not ready, not judged here: stage TV SD2: idle (health is "bad", wanted "ok")',
                                              "not ready, not judged here: cam4 shading control: off"], report
    _, _, env = next(c for c in ports.calls if c[0] == "load-start")
    assert env["E2E_LOAD_DISPLAY_CAMS"] == "cam6", "the load goes to the camera that has a monitor, not to the first two"


def test_reads_that_did_not_agree_fail_the_release_and_the_report_names_what_came_and_went(tmp_path, monkeypatch):
    def read(state):
        return {"items": [{"name": "cam4", "state": "ok", "why": ""}, {"name": "cam6", "state": "ok", "why": ""},
                          {"name": "stage TV SD2", "state": "idle", "why": ""}, {"name": "lyric wall", "state": state, "why": ""}]}
    ports = ReleasePorts(tmp_path, monkeypatch, reads=[read("ok" if i % 2 else "off") for i in range(30)])
    rc, report = release(ports, tmp_path)
    assert rc == 1 and list(_faults(report)) == ["readiness"], "the rest is still measured"
    assert _steps(report)[-1] == ("sound", True)
    first = lines(report, "readiness")[0]
    assert first.startswith("the reads did not agree in 90 s (") and "changed: lyric wall (off, ok);" in first, report
    assert not any("not judged" in x for x in lines(report, "readiness"))


@pytest.mark.parametrize("read, says", [
    (OSError("no route to host"), "does not answer: OSError: no route to host"),
    ({"items": []}, "names nothing the event needs"),
])
def test_a_readiness_that_was_not_read_ends_the_release_test(tmp_path, monkeypatch, read, says):
    ports = ReleasePorts(tmp_path, monkeypatch, reads=[read])
    rc, report = release(ports, tmp_path)
    assert rc == 1 and _steps(report)[-2:] == [("readiness", False), ("clean-up", True)]
    assert says in lines(report, "readiness")[-1] and ports.vsw.told == []


# --- it ends in the middle -----------------------------------------------------------------------------------

def test_a_stop_in_the_middle_of_the_cuts_puts_everything_back(ports, tmp_path):
    _in_the_cuts(ports, lambda: os.kill(os.getpid(), signal.SIGTERM))
    old = signal.signal(signal.SIGTERM, rt._on_term)
    try:
        rc, report = release(ports, tmp_path)
    finally:
        signal.signal(signal.SIGTERM, old)
    assert rc == 2 and report["verdict"] == "error"
    assert [s for s, _ in _steps(report)] == [*THE_RIG[:-1], "stopped", "clean-up", "load totals"], report
    back = lines(report, "clean-up")
    assert back[:5] == ["the strih's vswitcher: the code for measuring is off as before the test",
                        "the stream PC's OBS: the marker is off as before the test", "the strih's vswitcher: the recording is stopped",
                        f"the stream PC's OBS: the recording is stopped ({ports.stream_file})", "cam4: the tones are off"]
    assert left(ports) == {} and not _lease_dir().exists() and ports.decoded() == []


def test_a_lost_lease_ends_the_cuts_and_still_puts_back_what_is_this_tests(ports, tmp_path):
    run = rr.RigRelease(ports, "pp-test-1", "pp", 0, rt.store.load_venues()["pp"], str(tmp_path / "r.json"), beat_every=0.05)

    def lose():
        _bash_lease('rig_lease_release "$@"', "pp-test-1")
        assert run.abort.wait(20)
    _in_the_cuts(ports, lose)
    report = run.run()
    assert report["verdict"] == "error" and "lease lost" in [s for s, _ in _steps(report)], report
    assert left(ports) == {}
    assert any(ln.startswith("FAIL: the stream PC's OBS: the scene is not put back: the lease is no longer this run's")
               for ln in lines(report, "clean-up"))


def test_a_program_that_somebody_cut_to_ends_the_test_and_stays(ports, tmp_path):
    _in_the_cuts(ports, lambda: ports.vsw.cut("bible"))
    rc, report = release(ports, tmp_path)
    assert rc == 2 and lines(report, "cuts") == ["somebody cut the strih to 'bible': the test ends, that stays"]
    assert left(ports) == {"program": "bible", "preview": "cam6"}
    assert "the strih's vswitcher: somebody cut to 'bible' meanwhile: left there, it stood on 'moderatori' before the test" \
        in lines(report, "clean-up")


def test_a_preview_that_somebody_chose_stays(ports, tmp_path):
    _in_the_cuts(ports, lambda: ports.vsw.state.update(preview="ableset"), window=8)
    rc, report = release(ports, tmp_path)
    assert rc == 0 and left(ports) == {"preview": "ableset"}
    assert "the strih's vswitcher: on 'moderatori' (preview 'ableset'), the preview somebody chose meanwhile" in lines(report, "clean-up")


@pytest.mark.parametrize("nth, verdict", [(4, 2), (10, 0)], ids=["in-the-cuts", "at-the-way-back"])
def test_a_cut_that_vswitcher_did_not_do_leaves_no_wrong_preview(ports, tmp_path, nth, verdict):
    """1 = the set-up's, 2 to 9 the cuts, 10 the way back's, which is asked for again."""
    post, cut = ports.vsw.post, []

    def refuses(what, body):
        if what == "program":
            cut.append(body)
            if len(cut) == nth:
                raise OSError("HTTP 503: too late")
        return post(what, body)
    ports.vsw.post = refuses
    rc, report = release(ports, tmp_path)
    assert rc == verdict and left(ports) == {}, report
    assert "the strih's vswitcher: on 'moderatori' (preview 'bible') as before the test" in lines(report, "clean-up")


def test_an_event_that_goes_live_ends_the_test(ports, tmp_path):
    _in_the_cuts(ports, lambda: ports.event.__setitem__(slice(None), [dict(NO_EVENT, event_live=True)]))
    rc, report = release(ports, tmp_path)
    assert rc == 2 and lines(report, "cuts") == ["restreamer on the stream PC: an event went live: the test ends"]
    assert left(ports) == {}


@pytest.mark.parametrize("what, still, line", [
    (lambda p: p.down.add("camera"), {"tones": True},
     "FAIL: cam4: the tones may still sound, 1080 s at most: rc 255: ssh: connect to host 10.76.9.64 port 22: No route to host"),
    (lambda p: setattr(p.vsw, "down", True), {"program": "cam7", "preview": "cam6", "code": True, "crew": True, "strih records": True},
     "FAIL: the strih's vswitcher: it may still record: OSError: timed out"),
    (lambda p: p.stream(down=True), {"stream PC records": True, "marker": True},
     "FAIL: the stream PC's OBS: it may still record: stream-obs: OBS of venue pp could not be read: ConnectionRefusedError: "
     "[Errno 111] Connection refused"),
], ids=["the-test-camera", "vswitcher", "the-stream-pc"])
def test_a_machine_that_does_not_answer_at_the_clean_up_is_named_and_the_others_are_put_back(ports, tmp_path, what, still, line):
    def dies():
        what(ports)
        os.kill(os.getpid(), signal.SIGTERM)
    _in_the_cuts(ports, dies, window=4)
    old = signal.signal(signal.SIGTERM, rt._on_term)
    try:
        rc, report = release(ports, tmp_path)
    finally:
        signal.signal(signal.SIGTERM, old)
    assert rc == 2 and line in _faults(report)["clean-up"], report
    assert left(ports) == still and not _lease_dir().exists()


def test_a_recording_of_somebody_else_on_the_stream_pc_is_left_on_and_named(ports, tmp_path):
    def another():
        ports.recorded_at = ports.clock  # it was ended and begun again by an operator
    _in_the_cuts(ports, another, window=6)
    rc, report = release(ports, tmp_path)
    assert rc == 2 and left(ports) == {"stream PC records": True}
    assert "OBS records for" in lines(report, "cuts")[0] and "left on, check who started it" in lines(report, "cuts")[0]


def test_a_recording_of_somebody_else_on_the_strih_is_left_on_and_named(ports, tmp_path):
    _in_the_cuts(ports, lambda: ports.vsw.state.update(recording={"active": True, "file": "theirs.mkv"}), window=8)
    rc, report = release(ports, tmp_path)
    assert rc == 2 and left(ports) == {"strih records": True}
    words = f"the strih's vswitcher: it records theirs.mkv, not {FILE} of the release test: left on, check who started it"
    assert lines(report, "cuts") == [words] and words in lines(report, "clean-up")


def test_a_recording_of_the_strih_that_ends_early_ends_the_test(ports, tmp_path):
    _in_the_cuts(ports, lambda: ports.vsw.state.update(recording={"active": False}), window=1)
    rc, report = release(ports, tmp_path)
    assert rc == 2 and lines(report, "cuts") == ["the strih's vswitcher: it does not record any more"] and left(ports) == {}
    assert sum(what == "program" for what, _ in ports.vsw.told) == 3, "the set-up's cut, the first window's, the way back's"


def test_a_recording_that_somebody_began_on_the_stream_pc_right_before_ours_stays(ports, tmp_path):
    def at(what):
        if "stream_obs.py record" in str(what):
            ports.stream(recording=True)
            ports.recorded_at = ports.clock - 3
    ports.at = at
    rc, report = release(ports, tmp_path)
    assert rc == 2 and left(ports) == {"stream PC records": True}, report
    assert lines(report, "cuts") == ["the stream PC's OBS: stream-obs: OBS records already"]
    assert "the stream PC's OBS: OBS was not asked to record" in lines(report, "clean-up")


def test_a_recording_that_the_strih_began_since_the_set_up_is_never_taken_over(ports, tmp_path):
    ports.at = lambda what: ports.vsw.state.update(recording={"active": True, "file": "theirs.mkv"}) \
        if "stream_obs.py record" in str(what) else None
    rc, report = release(ports, tmp_path)
    assert rc == 2 and left(ports) == {"strih records": True}
    assert lines(report, "cuts") == ["the strih's vswitcher: it records already (theirs.mkv)"]


def test_a_recording_that_writes_nothing_ends_the_test(ports, tmp_path):
    ports.stream(grows=0)
    rc, report = release(ports, tmp_path)
    assert rc == 2 and lines(report, "cuts") == [
        f"the stream PC's OBS: OBS was asked to record, its file does not grow in {rr.stream_obs.GROWS_S:g} s"]
    assert left(ports) == {}


# --- what is decoded --------------------------------------------------------------------------------------------

def test_a_decode_without_room_says_so_after_the_rig_is_back(ports, tmp_path):
    def full(what):
        if "stat -c" in str(what):
            ports.room = 10 * 10**9
    ports.at = full
    rc, report = release(ports, tmp_path)
    assert rc == 2 and _steps(report)[-1] == ("decode", False)
    assert lines(report, "decode") == ["no room to decode: 10.0 GB free, 10.2 GB needed (0.0 GB of recordings, 10 GB stay free for "
                                       "everybody else)"]
    assert not [c for c in ports.calls if c[0].startswith("scp-")] and left(ports) == {} and not _lease_dir().exists()


@pytest.mark.parametrize("breaks, words", [
    (lambda p: p.decoder(fails=["strih"]), "the strih's recording: not decoded (rc 1) / ffmpeg: moov atom not found"),
    (lambda p: setattr(p, "broken_copy", "stream"), "the copy of stream-pp.remote.lan:"),
    (lambda p: (p.box / "rec" / FILE).unlink(), f"the recording {{rec}}/{FILE} is not there or was not read"),
    (lambda p: _in_the_cuts(p, lambda: p.down.add("strih")), f"rc 255: ssh: connect to host {STRIH} port 22: No route to host"),
], ids=["decoder", "copy", "recording-gone", "machine-gone"])
def test_a_recording_that_cannot_be_judged_is_an_error_and_never_a_pass(ports, tmp_path, breaks, words):
    breaks(ports)
    rc, report = release(ports, tmp_path)
    assert rc == 2 and _steps(report)[-1] == ("decode", False), report
    assert lines(report, "decode")[-1].startswith(words.format(rec=ports.box / "rec")), lines(report, "decode")
    assert not any("copies" in f for f in evidence()), "no recording is kept here"


def test_a_failed_run_keeps_its_evidence_and_only_the_newest_three_stay(ports, tmp_path):
    root = Path(os.environ["RIG_RELEASE_DIR"])
    for k in range(4):
        old = root / f"pp-old-{k}"
        (old / "copies").mkdir(parents=True)
        (old / "verdict.json").write_text("{}")
        os.utime(old, (1000 + k, 1000 + k))
    running = rt.store.runner_lock(str(root / "pp-old-0"))
    ports.decoder(verdict=[(("overall_pass",), False)])
    with running:
        _, report = release(ports, tmp_path)
    assert report["evidence"] == str(root / "pp-test-1")
    kept = evidence()
    assert {f.split("/")[0] for f in kept} == {"pp-old-0", "pp-old-2", "pp-old-3", "pp-test-1"}, "one that runs is not counted"
    assert {f for f in kept if f.startswith("pp-test-1/")} == {f"pp-test-1/{n}" for n in (
        "markers.csv", "schedule.json", "tones.csv", "strih.json", "stream.json", "strih.log", "stream.log", "sound.log", "sound.json",
        "verdict.json", "verdict.log")}
    assert "pp-old-0/copies" in kept and "pp-old-3/copies" not in kept


def test_a_stop_while_it_decodes_ends_both_decoders(ports, tmp_path):
    """The rig is free by then: nothing is left of it to put back, and no decoder goes on without its run."""
    program, marks = tmp_path / "probe-tools" / "recording-verdict", tmp_path / "marks"
    marks.mkdir()
    program.write_text(f"#!/bin/bash\necho $$ > {marks}/$2; exec sleep 60\n")
    done = []

    def stop(what):
        if "recording-verdict" in str(what) and not done:
            done.append(1)
            subprocess.Popen([sys.executable, "-c", (
                "import os, signal, sys, time\nfor _ in range(200):\n    time.sleep(0.1)\n"
                f"    if len([f for f in os.listdir({str(marks)!r}) if open({str(marks)!r} + '/' + f).read()]) == 2: break\n"
                f"os.kill({os.getpid()}, signal.SIGTERM)")])
    ports.at = stop
    old, t0 = signal.signal(signal.SIGTERM, rt._on_term), time.monotonic()
    try:
        rc, report = release(ports, tmp_path)
    finally:
        signal.signal(signal.SIGTERM, old)
    assert rc == 2 and _steps(report)[-1] == ("stopped", False) and time.monotonic() - t0 < 50, report
    assert _steps(report).count(("clean-up", True)) == 1
    for f in marks.iterdir():
        assert not Path(f"/proc/{f.read_text().strip()}").exists(), f"the decoder of {f.name} still runs"


# --- the parts alone --------------------------------------------------------------------------------------------------

class _Answers(BaseHTTPRequestHandler):
    got = []

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.got.append((self.path, self.headers["x-client"], self.headers["Content-Type"], body))
        status, answer = body.pop("answer")
        self.send_response(status)
        self.end_headers()
        self.wfile.write(answer.encode())

    def log_message(self, *args):
        pass


def test_a_command_over_http_says_who_sent_it_and_a_refusal_comes_in_the_boxs_words():
    server = HTTPServer(("127.0.0.1", 0), _Answers)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    ports, url = rt.Ports(), f"http://127.0.0.1:{server.server_port}/api/v1/program"
    try:
        assert ports.http_post(url, {"source": "cam2", "answer": [200, '{"ok": true}']}, 5, "a test") == {"ok": True}
        assert _Answers.got == [("/api/v1/program", "a test", "application/json", {"source": "cam2"})]
        for answer, words in (('{"ok": false, "error": {"message": "no source cam9"}}', "HTTP 404: no source cam9"),
                              ("not found", "HTTP 404: not found"), ("[]", r"HTTP 404: \[\]"), ("null", "HTTP 404: null"),
                              ('{"ok": false, "reason": "x"}', 'HTTP 404: {"ok": false, "reason": "x"}')):
            with pytest.raises(OSError, match=words):
                ports.http_post(url, {"answer": [404, answer]}, 5, "a test")
    finally:
        server.shutdown()
        server.server_close()


def test_every_camera_is_cut_to_twice_at_least_and_for_300_s():
    assert cuts.plan(["cam2", "cam3", "cam5"]) == ["cam2", "cam3", "cam5"] * 2
    assert len(cuts.plan(["cam2"])) == 5 and len(cuts.plan(["cam1", "cam2"])) == 6
    with pytest.raises(ValueError, match="no times that grow"):
        cuts.windows([("cam1", 5), ("cam2", 5)], 9)
    with pytest.raises(ValueError, match="no times that grow"):
        cuts.windows([], 9)


def _at_the_command(ports, what, done):
    """A stop that lands while the command WHAT is on its way: whether vswitcher got it (DONE) nobody knows here."""
    post = ports.vsw.post

    def told(path, body):
        ours = (path, body.get("source")) == what
        got = post(path, body) if done or not ours else None
        if ours:
            ports.vsw.post = post
            raise rt.Stopped()
        return got
    ports.vsw.post = told


@pytest.mark.parametrize("done", [True, False], ids=["done", "not-done"])
@pytest.mark.parametrize("what, run", [
    (("program", "cam6"), lambda vs: vs.cut("cam6")), (("measurement-code", None), lambda vs: vs.light("code")),
    (("ndi/crew", None), lambda vs: vs.light("crew")), (("recording", None), lambda vs: vs.record()),
], ids=["cut", "code", "crew", "recording"])
def test_a_stop_while_a_command_is_on_its_way_is_put_back_too(ports, what, run, done):
    vs = cuts.Vswitcher(ports, "http://strih-pp.remote.lan:8780/api/v1", "dcontroller rig-test pp-test-1")
    vs.found = vs.state()
    vs.cut("cam1")
    vs.cut("cam4")
    _at_the_command(ports, what, done)
    with pytest.raises(rt.Stopped):
        run(vs)
    assert left(ports) != {}
    if vs.asked_record:
        assert vs.stop_recording() == (None if done else "it does not record any more")
    for lit in list(vs.lit):
        vs.put_back(lit)
    assert vs.program_back() == "on 'moderatori' (preview 'bible') as before the test"
    assert left(ports) == {}


def test_a_cut_of_somebody_right_before_ours_at_the_way_back_stays(ports):
    vs = cuts.Vswitcher(ports, "http://strih-pp.remote.lan:8780/api/v1", "dcontroller rig-test pp-test-1")
    vs.found = vs.state()
    vs.cut("cam1")
    reads = []

    def at(what):
        reads.append(what)
        if len(reads) == 2:  # between its first read and its own cut's
            ports.vsw.cut("bible")
    ports.at = at
    assert vs.program_back() == "somebody cut to 'bible' meanwhile: left there, it stood on 'moderatori' before the test"
    assert ports.vsw.state["program"] == "bible"


def test_a_preview_that_somebody_chose_stays_also_when_it_is_put_back_twice(ports):
    vs = cuts.Vswitcher(ports, "http://strih-pp.remote.lan:8780/api/v1", "dcontroller rig-test pp-test-1")
    vs.found = vs.state()
    vs.cut("cam1")
    ports.vsw.state["preview"] = "ableset"
    post = ports.vsw.post

    def refuses(what, body):
        if what == "preview":
            ports.vsw.post = post
            raise OSError("HTTP 503: too late")
        return post(what, body)
    ports.vsw.post = refuses
    with pytest.raises(OSError):
        vs.program_back()
    assert vs.program_back() == "on 'moderatori' (preview 'ableset'), the preview somebody chose meanwhile"


def test_a_set_up_that_cut_to_nothing_new_leaves_the_preview_alone(ports):
    ports.vsw.state.update(program="cam1")
    vs = cuts.Vswitcher(ports, "http://strih-pp.remote.lan:8780/api/v1", "dcontroller rig-test pp-test-1")
    vs.found = vs.state()
    vs.cut("cam1")
    ports.vsw.told.clear()
    assert vs.program_back() == "on 'cam1' (preview 'bible') as before the test" and ports.vsw.told == []


# --- the unit -----------------------------------------------------------------------------------------------------

def test_the_units_limits_hold_the_longest_run_and_its_way_back():
    cmd = rtr.runner_command("snv-1", "snv", "release", 0, "/r/snv-1.json", {})
    assert f"--property=RuntimeMaxSec={rtr.RELEASE_MAX_S}" in cmd and rtr.RELEASE_MAX_S >= rr.MAX_S
    assert f"--property=TimeoutStopSec={rtr.RELEASE_STOP_GRACE_S}" in cmd and rtr.RELEASE_STOP_GRACE_S >= rr.STOP_S
    assert cmd[-8:] == [str(rtr.RELEASE / "bin" / "rig-test"), "--venue", "snv", "--kind", "release", "--id", "snv-1", "--out",
                        "/r/snv-1.json"][-8:] and "--minutes" not in cmd
    assert rr.recorded_s(3) == 360 and rr.recorded_s(2) == 360 and rr.recorded_s(1) == 300, "300 s at least, two rounds at least"
    assert rr.hold_s(3) >= rr.recorded_s(3) + rt.HOLD_EXTRA_S + rr.OWN_CLEANUP_S


def test_the_lease_says_what_it_is_for_and_how_long(ports, tmp_path):
    seen = []
    _in_the_cuts(ports, lambda: seen.extend(json.loads(f.read_text()) for f in (_lease_dir() / "holders").glob("*.json")))
    release(ports, tmp_path)
    [h] = seen
    assert h["job"] == "rig-release pp" and h["reason"] == "dcontroller release test of pp: 8 min recorded (#259)"
    assert h["declared_hold_s"] == rr.hold_s(4) and h["resources"] == ["pp-cams", "strih-pp", "stream-pp", "resolume-pp"]
