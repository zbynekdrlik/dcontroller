#!/usr/bin/env python3
"""Issue 1563 -- the rig check of a venue without a painter (Poprad): PASS or FAIL for its links, sound, versions, load.

    scripts/rig_links_check.py --venue pp [--minutes 10] [--drive] [--out result.json]

Reads every box twice over HTTP, at the two ends of the window, and grades the difference: never a loop, never ssh.
`--drive` starts the stream (into restreamer's local ingest) and the recording for the window and stops them after it;
it refuses while either runs. Run it only off air, with the rig lease and no event active in restreamer. Without it the
stream PC has to stream and record by itself, else the verdict is FAIL "no load".

PASS needs all of it: no damaged picture on any link (concealed, undecodable, repeated), no lost sound sample, at most
one lost captured frame per camera and minute, every link running at 30 pictures a second, every resend on with a reserve
of at least one picture on the program link, every app on its pin, the load on at both ends. Data recovered in time is
a note. What could not be read is a FAIL by name. It does not see the picture's content, the sound against the picture,
or the YouTube recording.

Exit: 0 PASS, 1 FAIL, 2 usage or refused.
"""
from __future__ import annotations

import argparse
import http.client
import json
import os
import re
import sys
import time
import urllib.error
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import streamer  # noqa: E402
import vswitcher  # noqa: E402

# dcontroller#259: the pin files, the box facts (strih-boxes/*.env) and obs_phase2.py are mediabox's, read from its pinned
# helper bundle's scripts/ (rig/bin/rig_artifacts.py), never copied here.
HERE = Path(os.environ.get("RIG_MEDIABOX_SCRIPTS") or Path(__file__).resolve().parent).resolve()
# The pins that count are mediabox main's, read live; HERE's are the fallback (dcontroller#259 step 4)
PINS_URL = "https://raw.githubusercontent.com/zbynekdrlik/mediabox/main/scripts"
PINS_TIMEOUT_S = 4         # for each of the files; the first that does not read ends the live read
PIN_FILES = {"obs": ("obs-release.pin", r"^OBS_RELEASE_TAG=(\S+)"),
             "dsync": ("dantesync-version-gate.sh", r"DANTESYNC_VERSION_PIN:-([0-9.]+)\}"),
             "vcapture": ("capture-release.pin", r"^CAPTURE_RELEASE_TAG=(\S+)"),
             "intercom-cambox": ("cambox-intercom-release.pin", r"^INTERCOM_CAMBOX_RELEASE_TAG=(\S+)"),
             "intercom-hub": ("intercom-release.pin", r"^INTERCOM_RELEASE_TAG=(\S+)")}
# An app that has another pin where this program cuts the strih: the hub beside vswitcher (camera-box#1658), the cameras
# beside OBS (PP until vswitcher takes over, camera-box#1441). camera-box makes the two one again later: a file that is not
# there means that the app's own pin counts
CUTTER_PIN_FILES = {("intercom-hub", vswitcher.APP): ("intercom-vswitcher-release.pin", r"^INTERCOM_RELEASE_TAG=(\S+)"),
                    ("vcapture", "obs"): ("capture-obs-release.pin", r"^CAPTURE_RELEASE_TAG=(\S+)")}
CAMERA_HOST = 60           # camN is .6N on the cameras' net
FPS = 30
MIN_FRAMES = 0.98          # of the expected pictures over the window (two reads are never exactly the window apart)
CAPTURE_LOST_PER_MIN = 1   # a camera's single repeated frame is a note, more is a fault
PROGRAM_HOLD_MIN_MS = 34   # one program picture: scripts/lib/strih-box-jxs-resend-facts.sh refuses less
DAMAGE = (("jxs_concealed", "damaged pictures"), ("jxs_undecodable", "unreadable pictures"))
LATE = (("repeated", "pictures shown twice"), ("dropped", "pictures too late"))  # streamer's (dcontroller#434)
SOUND = (("rx_loss", "samples lost"), ("rx_gaps", "gaps"), ("underruns", "underruns"))
CAPTURE = (("capture_dropped", "captured frames dropped"), ("capture_corrupted", "damaged captured frames"))


def _delta(a, b, key):
    """b - a of one counter; None when either read does not carry the number."""
    x, y = (a or {}).get(key), (b or {}).get(key)
    return y - x if isinstance(x, (int, float)) and isinstance(y, (int, float)) else None


def _by_name(snap, side):
    return {c.get("sink_input"): c for c in (snap.get(side) or {}).get("connections", [])}


def _signal(label, b):
    """An outage at the end of the window, which streamer says at once and counts as lost only when it is over."""
    return [] if b.get("signal", "ok") == "ok" else [f"{label}: the signal is '{b['signal']}' at the end"]


def _link(label, a, b, minutes, program, fails, notes):
    if not a or not b:
        fails.append(f"{label}: not read")
        return
    frames = _delta(a, b, "jxs_frames")
    if frames is None:
        fails.append(f"{label}: jxs_frames not published")
        return
    if frames < 0 or a.get("counters_since") != b.get("counters_since"):
        fails.append(f"{label}: restarted inside the window, its losses are not known")
        return
    if frames < MIN_FRAMES * FPS * 60 * minutes:
        fails.append(f"{label}: {frames} frames in {minutes} min, {int(FPS * 60 * minutes)} expected")
    for key, what in DAMAGE:
        d = _delta(a, b, key)
        if d is None:
            fails.append(f"{label}: {key} not published")
        elif d:
            fails.append(f"{label}: {d} {what}")
    fails += _signal(label, b)
    for key, what in LATE:
        d = _delta(a, b, key)
        if key == "dropped" and d:  # more than the program takes: none of those missed its slot
            d -= _delta(a, b, "surplus") or 0
        if d is None and key in b:
            fails.append(f"{label}: {key} not published")
        elif d:
            fails.append(f"{label}: {d} {what}")
    lost = _delta(a, b, "jxs_lost_frames")  # vswitcher's: a picture that never came, or that the camera left out itself
    if lost is None and "jxs_lost_frames" in b:
        fails.append(f"{label}: jxs_lost_frames not published")
    elif lost:
        (fails if lost > CAPTURE_LOST_PER_MIN * minutes else notes).append(f"{label}: {lost} pictures lost")
    hold = b.get("resend_hold_ms")
    if not isinstance(hold, (int, float)):
        fails.append(f"{label}: resend_hold_ms not published")
    elif hold <= 0:
        fails.append(f"{label}: the resend is off")
    elif program and hold < PROGRAM_HOLD_MIN_MS:
        fails.append(f"{label}: resend reserve {hold:g} ms, under one picture ({PROGRAM_HOLD_MIN_MS} ms): resends come too late")
    asked = _delta(a, b, "jxs_asked_datagrams") or 0
    if asked:
        notes.append(f"{label}: {asked} datagrams asked again, {_delta(a, b, 'jxs_recovered')} recovered, "
                     f"{_delta(a, b, 'jxs_too_late')} slices too late")


def _sound(side, a, b, fails):
    if not a or not b:
        fails.append(f"{side} sound: not read")
        return
    packets = _delta(a, b, "rx_packets")
    if packets is None or packets <= 0:
        fails.append(f"{side} sound: no packet in the window")
    if a.get("counters_since") != b.get("counters_since"):
        fails.append(f"{side} sound: restarted inside the window, its losses are not known")
        return
    fails += _signal(f"{side} sound", b)
    for key, what in SOUND:
        d = _delta(a, b, key)
        if d is None:
            fails.append(f"{side} sound: {key} not published")
        elif d:
            fails.append(f"{side} sound: {d} {what}")


def _versions(label, side, pins, want, fails, cutter=None):
    """CUTTER: the program that cuts the venue's strih; an app beside it may have a pin of its own (None: its one pin)."""
    got, stopped = side.get("versions"), side.get("stopped") or {}
    for app in want:
        v, pin = (got or {}).get(app), pins.get((app, cutter), pins.get(app))
        if app in stopped:
            fails.append(f"{label} {app}: not running ({stopped[app]})")
        elif not v:
            fails.append(f"{label} {app}: version not read")
        elif pin and v.lstrip("v").split("+")[0] != pin.lstrip("v"):
            fails.append(f"{label} {app} {v}, pinned {pin}")


def cuts(side):
    """The program that cuts on a SIDE of a snapshot, by its name in the versions."""
    return (side or {}).get("app") or "obs"


def grade(a, b, minutes, pin, cameras, intercom_off=()):
    """The verdict of the two reads: {"pass", "fails", "notes"}. Pure. INTERCOM_OFF: the cameras whose intercom may
    stand still (a rig in TEST)."""
    fails, notes = [], []
    for end, snap in (("start", a), ("end", b)):
        load = snap.get("load") or {}
        off = [k for k in ("streaming", "recording") if load.get(k) is not True]
        if off:
            fails.append(f"no load at the {end} of the window: {' and '.join(off)} off or not read")
    sa, sb, ta, tb = (_by_name(s, side) for side in ("strih", "stream") for s in (a, b))
    for cam in cameras:
        n = f"JXS {cam} src"
        _link(n, sa.get(n), sb.get(n), minutes, False, fails, notes)
        x, y = (a.get("cams") or {}).get(cam), (b.get("cams") or {}).get(cam)
        if not x or not y:
            fails.append(f"{cam}: not read")
            continue
        if x.get("counters_since") != y.get("counters_since"):
            fails.append(f"{cam}: restarted inside the window, its losses are not known")
        else:
            for key, what in CAPTURE:
                d = _delta(x, y, key)
                if d is None or d:
                    fails.append(f"{cam}: {key} not published" if d is None else f"{cam}: {d} {what}")
            lost = _delta(x, y, "capture_lost")
            if lost is None:
                fails.append(f"{cam}: capture_lost not published")
            elif lost:
                (fails if lost > CAPTURE_LOST_PER_MIN * minutes else notes).append(f"{cam}: {lost} captured frames lost")
        apps = ["vcapture", "intercom-cambox", "dsync"]
        if cam in intercom_off and "intercom-cambox" in (y.get("stopped") or {}):
            apps.remove("intercom-cambox")
            notes.append(f"{cam} intercom-cambox: off on purpose (TEST)")
        _versions(cam, y, pin, apps, fails, cuts(b.get("strih")))
    _link("JXS PGM src", ta.get("JXS PGM src"), tb.get("JXS PGM src"), minutes, True, fails, notes)
    _sound("strih", sa.get("dante-input"), sb.get("dante-input"), fails)
    _sound("stream", ta.get("dante-input"), tb.get("dante-input"), fails)
    for side in ("strih", "stream"):
        want = (cuts(b.get(side)), "dsync") + (("intercom-hub",) if side == "strih" and "intercom-hub" in pin else ())
        _versions(side, b.get(side) or {}, pin, want, fails, cuts(b.get("strih")))
    return {"pass": not fails, "fails": fails, "notes": notes}


def _pin_text(path):
    url = os.environ.get("RIG_PINS_URL") or PINS_URL  # the tests' own
    with urllib.request.urlopen(f"{url}/{path}", timeout=PINS_TIMEOUT_S) as r:
        return r.read(1024 * 1024).decode("utf-8")


def _pins_of(text_of):
    def tag(app, path, pattern):
        m = re.search(pattern, text_of(path), re.MULTILINE)
        if not m:
            raise ValueError(f"{path} names no version of {app}")
        return m.group(1)

    found = {app: tag(app, *of) for app, of in PIN_FILES.items()}
    for (app, cutter), of in CUTTER_PIN_FILES.items():
        try:
            found[app, cutter] = tag(app, *of)
        except FileNotFoundError:
            continue
        except urllib.error.HTTPError as e:
            if e.code != 404:
                raise
    return found


def pins():
    """-> (the pinned version of every app the check grades, which pins they are and when they were read, in words).
    All of them from mediabox main, or all from the helper bundle: never a mix of the two."""
    at = time.strftime("read at %Y-%m-%d %H:%M:%S %Z")
    try:
        return _pins_of(_pin_text), f"pins of mediabox main, {at}"
    except (OSError, http.client.HTTPException, ValueError) as e:
        why = f"{type(e).__name__}: {e}"
        print(f"rig-links-check: the pins of mediabox main did not read: {why}", file=sys.stderr)
    try:
        found = _pins_of(lambda path: (HERE / path).read_text(encoding="utf-8"))
    except (OSError, ValueError) as e:
        raise ValueError(f"no pins: mediabox main did not read ({why}), the helper bundle neither: {e}") from e
    try:
        version = f" {json.loads((HERE.parent / 'MEDIABOX-HELPERS.json').read_text(encoding='utf-8'))['version']}"
    except (OSError, ValueError, KeyError, TypeError) as e:
        print(f"rig-links-check: the helper bundle names no version: {e!r}", file=sys.stderr)
        version = ""
    return found, f"pins of mediabox's helper bundle{version}, {at}: mediabox main did not read ({why})"


def venue(name):
    """The boxes of a venue from the box facts: {"strih", "stream" = host to dial, "cameras", "camera_net"}."""
    v = {}
    for f in sorted((HERE / "strih-boxes").glob("*.env")):
        facts = dict(re.findall(r"^([A-Z0-9_]+)=(.*)$", f.read_text(), re.MULTILINE))
        if facts.get("STRIH_VENUE") != name:
            continue
        # dev1 reaches Poprad's boxes by name through the venue's router, SNV's on their own address
        v[facts["STRIH_ROLE"]] = f"{f.stem}.remote.lan" if name == "pp" else facts["STRIH_IP"]
        if facts["STRIH_ROLE"] == "strih":
            v["cameras"] = [f"cam{n}" for n in facts["STRIH_CAMERAS"].split() if n.isdigit()]
            v["camera_net"] = facts["STRIH_CAMERA_DEV1_NET"]
    if not {"strih", "stream", "cameras"} <= set(v):
        raise SystemExit(f"rig-links-check: the box facts declare no whole venue '{name}'")
    if v["camera_net"] in ("", "none", "direct"):  # direct: camera_resolve's own address (dcontroller#259)
        v["camera_net"] = "10.77.9"
    return v


def _get(url, quiet=False):
    """QUIET: a program that may not be there (vswitcher beside an OBS): asked shortly, its silence is not said."""
    try:
        with urllib.request.urlopen(url, timeout=3 if quiet else 10) as r:
            answer = json.loads(r.read())
        if not isinstance(answer, (dict, list)):
            raise ValueError("its answer is no JSON object or list")
        return answer
    except (OSError, ValueError, http.client.HTTPException) as e:
        if not quiet:
            print(f"  could not read {url}: {e}", file=sys.stderr)
        return {}


def _object(url):
    answer = _get(url)
    if isinstance(answer, dict):
        return answer
    print(f"  could not read {url}: its answer is no JSON object", file=sys.stderr)
    return {}


# a unit in one of these does not run; `unknown` (the box could not ask systemd in time), `activating` and `reloading`
# say nothing against it, its version decides
STOPPED = ("inactive", "failed", "deactivating")


def _services(host):
    """The box's own status: {"versions": {service: version}, "stopped": {service: its unit's state}}. An app whose own
    status says `state: on` runs, also when it was started outside its unit (both OBS at SNV, 22.12.2026)."""
    services = _object(f"http://{host}:8893/api/status").get("services", [])
    return {"versions": {s.get("id"): s.get("version") for s in services},
            "stopped": {s.get("id"): s["active"] for s in services
                        if s.get("active") in STOPPED and s.get("state") != "on"}}


def _instead(host, side, app):
    """The program that has the box in its OBS's place and its status, or its OBS's None. APP: the stream PC's program when
    a run knows it. A stream PC whose OBS neither answers nor refuses is read as OBS's: what reads or drives that OBS
    itself says so."""
    if side == "strih":
        return vswitcher, vswitcher.cutting(_get, host)
    if app == "obs":
        return streamer, None
    try:
        status = streamer.on(host)
        if app == streamer.APP:
            return streamer, status or {}
        return streamer, status if status and found_on(host)[0] == streamer.APP else None
    except Exception as e:  # noqa: BLE001 - said, and judged by the program it began with, else by its OBS
        print(f"  could not read which program has {host}: {type(e).__name__}: {e}", file=sys.stderr)
        return streamer, {} if app else None


def _side(host, side, app=None):
    of, status = _instead(host, side, app)
    if status is not None:
        found, own = _services(host), of.side(_get, host, status)
        return {**own, "versions": {**found["versions"], **own["versions"]}, "stopped": found["stopped"],
                "read_at": time.monotonic()}
    return {"connections": _object(f"http://{host}:8899/video-connections.json").get("connections", []), **_services(host)}


CAMERA_KEYS = ("capture_frames", "capture_lost", "capture_dropped", "capture_corrupted", "capture_format", "capture_fps",
               "black")


def _camera(host):
    d = _object(f"http://{host}:8896/video.json")
    if not d:
        return None
    since = next((c.get("counters_since") for c in d.get("connections", []) if c.get("kind") == "jxs"), None)
    return dict({k: d.get(k) for k in CAMERA_KEYS}, counters_since=since, **_services(host))


def snapshot(v, load, app=None):
    """Every box read once (APP: the stream PC's program, None = the one found), all at the same time: a box that does not answer costs its own timeout only. A stop
    (SIGINT, the lease lost) leaves at once, never after a hung read: the clean-up turns the stream off."""
    pool = ThreadPoolExecutor(max_workers=len(v["cameras"]) + 2)
    try:
        sides = {side: pool.submit(_side, v[side], side, app) for side in ("strih", "stream")}
        cams = {cam: pool.submit(_camera, f"{v['camera_net']}.{CAMERA_HOST + int(cam[3:])}") for cam in v["cameras"]}
        return {"load": load, "cams": {cam: d for cam, f in cams.items() if (d := f.result())},
                **{side: f.result() for side, f in sides.items()}}
    finally:
        pool.shutdown(wait=False, cancel_futures=True)


class Obs:
    """The stream PC's OBS: is it streaming and recording, and the switch for --drive."""

    def __init__(self, host):
        sys.path.insert(0, str(HERE))
        import obs_phase2
        self.o, self.ws = obs_phase2, obs_phase2._conn(host)

    def call(self, request):
        r = self.o._rpc(self.ws, request)
        return r.get("responseData", r)

    def load(self):
        return {"streaming": bool(self.call("GetStreamStatus").get("outputActive")),
                "recording": bool(self.call("GetRecordStatus").get("outputActive"))}


def _obs_runs(host):
    """Whether an OBS runs on HOST, by its own websocket: its status follows a log and may be wrong or silent. An OBS that
    neither answers nor refuses is not known: its error is raised."""
    try:
        Obs(host)
    except ConnectionRefusedError:
        return False
    return True


def on_stream(host):
    """Which program has the stream PC HOST, "obs" or "streamer" (dcontroller#434): beside an OBS that runs, streamer is
    only tried."""
    return streamer.APP if streamer.on(host) and not _obs_runs(host) else "obs"


def stream(host, app=None):
    """What makes the broadcast on the stream PC HOST. APP: the one a run began with. Only that one is stopped at its end,
    whatever took the PC over since."""
    return streamer.Streamer(host) if (app or on_stream(host)) == streamer.APP else Obs(host)


def found_on(host):
    """(which program, its outputs) before something is started on the stream PC HOST: the one that has it, but with both
    programs running the one that has an output on, for that may be a service."""
    app = on_stream(host)
    load = stream(host, app).load()
    if app == "obs" and not any(load.values()) and streamer.on(host):
        beside = streamer.Streamer(host).load()
        if any(beside.values()):
            return streamer.APP, beside
    return app, load


def running(program):
    """Whether the stream PC's PROGRAM streams and records now: an OBS output that is on does, a broadcast of streamer's
    may still connect."""
    return program.runs() if isinstance(program, streamer.Streamer) else program.load()


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--venue", required=True, choices=("pp", "snv"))
    p.add_argument("--minutes", type=float, default=10)
    p.add_argument("--drive", action="store_true", help="start and stop the stream and the recording (off air only)")
    p.add_argument("--intercom-off", action="append", default=[], metavar="CAMERA",
                   help="this camera's intercom may stand still: the rig is in TEST")
    p.add_argument("--of", choices=("obs", streamer.APP), help="the stream PC's program (default: the one found there)")
    p.add_argument("--out", help="write the result JSON here")
    a = p.parse_args(argv)
    v, (pin, pins_are) = venue(a.venue), pins()
    app = a.of or on_stream(v["stream"])
    program = stream(v["stream"], app)
    started = []
    if a.drive and any(found_on(v["stream"])[1].values()):
        print("rig-links-check: refused, the stream PC is already streaming or recording", file=sys.stderr)
        return 2
    try:
        if a.drive:
            for out in ("Stream", "Record"):
                program.call(f"Start{out}")
                started.append(out)
                time.sleep(3)
            time.sleep(10)
        first = snapshot(v, running(program), app)
        t0 = time.monotonic()
        time.sleep(a.minutes * 60)
        last = snapshot(v, running(stream(v["stream"], app)), app)
        took = (time.monotonic() - t0) / 60
    finally:
        for out in reversed(started):
            try:
                stream(v["stream"], app).call(f"Stop{out}")
            except Exception as e:  # noqa: BLE001 - the other output still has to be stopped
                print(f"rig-links-check: Stop{out} failed: {e}", file=sys.stderr)
    r = grade(first, last, round(min(took, a.minutes + 1), 2), pin, v["cameras"], a.intercom_off)
    r["notes"].insert(0, pins_are)
    r.update(venue=a.venue, minutes=a.minutes, at=time.strftime("%Y-%m-%dT%H:%M:%S%z"), start=first, end=last)
    if a.out:
        Path(a.out).write_text(json.dumps(r, indent=1))
    for n in r["notes"]:
        print(f"  note  {n}")
    for f in r["fails"]:
        print(f"  FAIL  {f}")
    print(f"RIG CHECK {a.venue}: {'PASS' if r['pass'] else 'FAIL'} ({a.minutes:g} min, {len(v['cameras'])} cameras, stream + recording)")
    return 0 if r["pass"] else 1


if __name__ == "__main__":
    sys.exit(main())
