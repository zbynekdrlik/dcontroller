"""dcontroller#259 -- what the release test's measurements say, every gate by its name with its figure and its limit: vstack's
verdict of the two recordings, vswitcher's counters, the Dante devices' own counts of lost sound, the versions found. Pure,
each `-> (ok, lines)`; a fault is a line `FAIL: ...`. What is not there is "not measured", a fault, never a pass.

The gates of the picture are vstack's own (recording-verdict decides, by the limits of the release rig/pins.toml names); this
says each of them, and a verdict that did not pass always has its fault said."""
from __future__ import annotations

# Both are read from the stream PC's recording, by the number each box puts on the pictures it makes; vstack takes the
# strih's own recording for the time from the camera to the strih
SIDES = (("strih", "the strih's program at the stream PC"), ("stream", "the stream PC's recording"))
NOT_THERE = (KeyError, TypeError, IndexError, ValueError, AttributeError)
NOT_COVERED = "not measured by this test: the colours, the pictures on the imag screens"
NO_YOUTUBE = "not measured by this run: the video on YouTube"


def _missing(exc: Exception) -> str:
    return "not measured" + (f" (no {exc.args[0]!r} there)" if isinstance(exc, KeyError) and exc.args else "")


class Said:
    """The lines of one judgement."""

    def __init__(self):
        self.lines, self.ok = [], True

    def gate(self, ok: bool, name: str, words: str) -> None:
        self.ok = self.ok and ok is True
        self.lines.append(f"{'' if ok is True else 'FAIL: '}{name}: {words}")

    def measured(self, name: str, of) -> None:
        """The gate OF() -> (ok, words); a figure that is not there = not measured."""
        try:
            ok, words = of()
        except NOT_THERE as exc:
            ok, words = False, _missing(exc)
        self.gate(ok, name, words)


def picture(verdict: dict, schedule: list) -> tuple:
    """vstack's VERDICT of both recordings, judged over the windows of SCHEDULE."""
    said = Said()
    for side, name in SIDES:
        said.measured(f"{name}, lost pictures", lambda: _lost(verdict["full_chain"]["loss"][side]))
        said.measured(f"{name}, one picture held", lambda: _held(verdict["full_chain"]["loss"][side]["hold"]))
    said.measured("the strih's recording, its length", lambda: _long(verdict["nodes"]["strih"]["analyzed_secs"], schedule))
    said.measured("camera to strih, in the strih's recording", lambda: _late(verdict["latency"]["cam_strih_gate"]))
    try:
        _windows(said, verdict["all_cambox_continuity"], schedule)
    except NOT_THERE as exc:
        said.gate(False, "the windows of the cameras", _missing(exc))
    for cam in dict.fromkeys(w["cambox"].lower() for w in schedule):
        said.measured(f"{cam}, picture minus sound", lambda: _in_step(verdict["all_cambox_av_sync"], cam))
    said.measured("frozen cameras", lambda: _frozen(verdict["frozen_leg"], verdict["all_cambox_continuity"]["segments"]))
    if said.ok and verdict.get("overall_pass") is not True:
        said.gate(False, "vstack's verdict", "did not pass, and none of the gates above says why")
    return said.ok, said.lines + [NOT_COVERED]


def _lost(node: dict) -> tuple:
    lost, secs = len(node["missing_ids"]), node["analyzed_secs"]
    return (node["zero_loss"] is True and node["span_ok"] is True and lost == 0,
            f"{lost} in {secs:.0f} s, {node['burn_unreadable']} not readable (limit 0 in at least {node['min_secs']:.0f} s)")


def _held(hold: dict) -> tuple:
    return hold["within_bound"], f"{hold['max_hold_frames']} pictures at most (limit {hold['bound']})"


def _long(secs: float, schedule: list) -> tuple:
    """vstack asks no length of this recording, which alone has the time from the camera to the strih."""
    asked = (schedule[-1]["end_ns"] - schedule[0]["start_ns"]) / 1e9
    return secs >= asked, f"{secs:.0f} s (at least {asked:.0f} s, all windows)"


def _late(gate: dict) -> tuple:
    if gate["p99_ms"] is None:
        return False, "not measured: no picture with both times"
    return gate["pass"], (f"99 % within {gate['p99_ms']:.0f} ms (limit {gate['bound_p99_ms']:.0f} ms), the shortest "
                          f"{gate['min_ms']:.0f} ms (below 0: the clocks are apart)")


def _windows(said: Said, found: dict, schedule: list) -> None:
    segments = found["segments"]
    if [s["cambox"] for s in segments] != [w["cambox"] for w in schedule]:
        said.gate(False, "the windows of the cameras", f"{len(segments)} judged, {len(schedule)} were cut, or in another order")
    each, once = found["per_window_undecodable_floor"], found["segment_singleton_copies_allowance"]
    gaps = found["segment_singleton_gaps_allowance"]
    turn = {}
    for s in segments:
        cam = s["cambox"].lower()
        turn[cam] = turn.get(cam, 0) + 1
        within = (s["frames"] > 0 and s["undecodable"] <= each and s["copies"] <= once and s["gaps"] <= gaps)
        said.gate(within, f"{cam}, window {turn[cam]}",
                  f"{s['frames']} pictures, {s['undecodable']} not readable (limit {each}), {s['copies']} twice (limit {once}), "
                  f"{s['gaps']} missing (limit {gaps})")
    said.measured("all windows, not readable", lambda: (
        found["run_wide_undecodable_within_floor"] is True and any(s["frames"] for s in segments),
        f"{found['total_undecodable']} of {sum(s['frames'] for s in segments)} pictures (limit {found['run_undecodable_floor']})"))
    said.measured("all windows", lambda: (found["overall_pass"], "passed" if found["overall_pass"] else "did not pass"))
    judder, even = found["cadence_judder_gate"], found["cadence_uniformity_gate"]
    said.measured("judder", lambda: (judder["pass"], f"{judder['worst_paired_fraction']:.3f} of the pictures at worst "
                                                     f"(limit {judder['bound_paired_fraction']:g})"))
    said.measured("even steps", lambda: (even["pass"], f"{even['worst_uniform_fraction']:.3f} of the pictures at worst "
                                                       f"(at least {even['min_uniform_fraction']:g})"))
    twice = found["duplication_masked_cadence"]
    said.measured("doubled pictures", lambda: (twice["pass"], f"{twice['worst_raw_duplicate_fraction']:.3f} at worst "
                                                              f"(limit {twice['bound_duplicate_fraction']:g} in a masked window)"))
    tear, cold = found["tear"], found["cold_cut_onset"]
    said.measured("torn pictures", lambda: _torn(tear))
    said.measured("first picture after a cut", lambda: (
        cold["pass"], f"after {cold['worst_wakeup_latency_ns'] / 1e6:.0f} ms at worst in {cold['cold_transitions_found']} cuts "
                      f"(limit {cold['wakeup_latency_max_ns'] / 1e6:.0f} ms)"))


def _torn(tear: dict) -> tuple:
    if tear["signal_operable"] is not True:
        return False, "not measured: the small codes that show it were not readable"
    windows = tear["windows"]
    return (bool(windows) and all(w["tear_gate_pass"] is True and w["decodable_frames"] > 0 for w in windows),
            f"{max(w['tear_frames'] for w in windows)} in a window at worst (limit {tear['tear_fraction_ceiling']:g} of them, "
            f"from {tear['tear_frame_count_floor']} on)")


def _in_step(av: dict, cam: str) -> tuple:
    of = av[cam]
    if of["av_offset_ms"] is None:
        return False, f"not measured ({of['verdict']})"
    return of["gate_pass"], f"{of['av_offset_ms']:.0f} ms (limit {av['expected_ms']:.0f} +-{av['gate_tolerance_ms']:.0f} ms)"


def _frozen(leg: dict, segments: list) -> tuple:
    if not any(s["frames"] for s in segments):
        return False, "not measured: no picture was read"
    names = [str(f.get("cambox")).lower() for f in leg["frozen"]]
    return not names, ", ".join(names) or "none (limit none)"


# -- vswitcher's counters over the recording --------------------------------------------------------------------------------
CAMERA_FAULTS = {"damaged": "damaged", "lost": "lost", "repeated": "repeated", "dropped": "dropped", "offClock": "off the clock",
                 "tooLate": "too late"}
SOUND_FAULTS = {"lost": "samples lost", "gaps": "gaps", "underruns": "underruns"}


def counters(before: dict, after: dict, cameras: list) -> tuple:
    """vswitcher's `cameras` and `sound` read before the recordings and after them: {"cameras", "sound"} each, None =
    not read. Every camera's pictures came, the sound came, and no count of a fault rose."""
    said = Said()
    a, b = ({c["camera"]: c for c in r["cameras"] if isinstance(c, dict) and "camera" in c} if isinstance(r["cameras"], list) else {}
            for r in (before, after))
    for cam in cameras:
        said.measured(f"{cam} at vswitcher", lambda: _rose(a[cam], b[cam], "received", "pictures", CAMERA_FAULTS))
    said.measured("the sound at vswitcher", lambda: _rose(before["sound"], after["sound"], "packets", "packets", SOUND_FAULTS))
    return said.ok, said.lines


def _rose(a: dict, b: dict, flow: str, what: str, faults: dict) -> tuple:
    came, rose = b[flow] - a[flow], {k: b[k] - a[k] for k in faults}
    if came < 0 or any(n < 0 for n in rose.values()):
        return False, "not measured: vswitcher counted anew in between"
    words = ", ".join(f"{n} {faults[k]}" for k, n in rose.items() if n) or "no fault counted"
    return came > 0 and not any(rose.values()), f"{came} {what}, {words} (limit 0)"


# -- the sound lost on the Dante devices, as each counts it itself (#340) -----------------------------------------------------
# Each of them is lost sound (camera-box's dante_loss_figures.py, by dasio's word)
LOST = {"rx.gaps": "gaps", "rx.lost_frames": "samples lost", "rx.late_packets": "packets too late", "tx.restarts": "flows sent anew",
        "tx.send_errors": "packets not sent", "tx.silent_samples": "samples sent silent", "engine.missed": "blocks skipped",
        "engine.restarts": "starts of its engine", "app.missed": "blocks its program missed", "app.late": "blocks its program gave late"}
SETTLED_S = 10  # the counts of a device's program come now and then (crates/api/src/losses.rs)


def loss_read(answer: dict, at: float) -> dict:
    """GET /api/losses, got AT (this machine's clock, seconds) -> {device in small letters: {"at": when it was read, ...}}."""
    return {n["device"].lower(): dict(n, at=at - n["age_s"]) for n in answer["nodes"]}


def settled(read: dict, devices: list, end: float) -> bool:
    """Whether every one of DEVICES was read late enough after END for its counts to hold all of the time before."""
    return all(d.lower() in read and read[d.lower()]["at"] >= end + SETTLED_S for d in devices)


def dante(reads: list, devices: list, start: float, end: float) -> tuple:
    """READS (loss_read) from before START to after END, some between them: no count of a loss of DEVICES rose, and each
    got sound between any two reads of it. Another device's losses are said, not judged."""
    said = Said()
    for name in devices:
        seen = [r[name.lower()] for r in reads if name.lower() in r]
        said.measured(f"{name}, lost sound", lambda: _device(seen, start, end))
    for name in sorted(set(reads[0]) & set(reads[-1]) - {d.lower() for d in devices}) if reads else []:
        a, b = reads[0][name], reads[-1][name]
        try:
            lost = _losses(a, b) if a["run_start_unix_ms"] == b["run_start_unix_ms"] else {}
        except NOT_THERE as exc:
            said.lines.append(f"{name}, not judged: {_missing(exc)}")
            continue
        if lost:
            said.lines.append(f"{b['device']} counted a loss too, not judged: {_counts(lost)}")
    return said.ok, said.lines


def _losses(a: dict, b: dict) -> dict:
    def count(read: dict, key: str) -> int:
        part, name = key.split(".")
        return 0 if read[part] is None else read[part][name]  # None: the device has no such part
    return {k: n for k in LOST if (n := count(b, k) - count(a, k))}


def _counts(lost: dict) -> str:
    return ", ".join(f"{n} {LOST[k]}" for k, n in lost.items())


def _device(seen: list, start: float, end: float) -> tuple:
    if not seen or seen[0]["at"] > start or seen[-1]["at"] < end + SETTLED_S:
        return False, "not measured: it was not read before the recording and after it"
    a, b = seen[0], seen[-1]
    if len({r["run_start_unix_ms"] for r in seen}) > 1:
        return False, "not measured: it started again in between"
    if a["app"] is None or b["app"] is None:
        return False, "not measured: its program hands no counts over"
    lost = _losses(a, b)
    if lost:
        return False, f"{_counts(lost)} (limit 0)"
    if b["app"]["startup_missed"] != a["app"]["startup_missed"]:
        return False, "not measured: its program started or loaded a set in between"
    if any(y["read_unix_ms"] > x["read_unix_ms"] and y["rx"]["packets"] <= x["rx"]["packets"] for x, y in zip(seen, seen[1:])):
        return False, "not measured: no sound came to it for a while"
    return True, f"no count rose in {b['rx']['packets'] - a['rx']['packets']} packets (limit 0)"


# -- what was tested ----------------------------------------------------------------------------------------------------
WANTED = {"camera": ("vcapture", "dsync"), "strih": ("dsync",), "stream": ("dsync",)}


def versions(snap: dict, cameras: list, cuts: str, sends: str) -> tuple:
    """Every service's version as the machines say it (rig_links_check.snapshot), for the caller to compare: a release
    test may run what no pin names yet. CUTS: the program that cuts on the strih, SENDS: the stream PC's. One that did not read is
    a fault."""
    said = Said()
    machines = [(cam, snap["cams"].get(cam), WANTED["camera"]) for cam in cameras]
    machines += [("strih", snap["strih"], (cuts, *WANTED["strih"])),
                 ("stream", snap["stream"], (sends, *WANTED["stream"]))]
    for name, side, wanted in machines:
        got = {k: v for k, v in ((side or {}).get("versions") or {}).items() if k and v}
        missing = [w for w in wanted if w not in got]
        words = ", ".join(f"{k} {v}" for k, v in sorted(got.items()))
        said.gate(not missing, name, words + (f"{'; ' if words else ''}not read: {', '.join(missing)}" if missing else ""))
    return said.ok, said.lines
