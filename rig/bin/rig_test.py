#!/usr/bin/env python3
"""dcontroller#259 step 3 -- the on-demand rig test of a venue: ONE report, everything OK under the event's load
or each problem by name (owner 18.12.2026 ~19:25: "vzdy vsetko pozapiname a dam test, a na poziadanie dostanem
report ci je vsetko pod zatazou ok alebo je nejaky problem a aky").

    rig-test --venue pp --minutes 10 [--readiness-url URL] [--out FILE] [--id ID]
    rig-test --venue pp --kind check | cameras [the same]
    rig-test --venue snv --kind release [the same]      its steps: rig_release.py

A `check` (step 4, `RigCheck`) changes nothing on the rig, takes no lease and is done in about a minute: its steps are
below the test's. The steps of the test, in order, each one entry of the report (rig_test_store.py holds its format):
  mode         only at a venue with a test camera (venues.toml `test_camera`), first in the report: TEST or EVENT, read
               from that camera's painter by camera-box's own rule (rig-mode-read.sh, the cameras' login). In TEST its
               intercom off is no fault; an event live, the stream PC's OBS on, or either not read in TEST ends the run. Not read = said, judged as EVENT
  prepare      the pinned inputs (rig/pins.toml: mediabox's helper bundle, vstack's probe tools), the venue's box
               facts from the bundle, the login files (by name, never read here) and the tools the load and the
               grade run (bash, sshpass, ssh, scp, curl, timeout, setsid, Python's websocket for obs_phase2.py,
               airuleset.py for the logins)
  lease        the venue's lease group (rig/facts/venues.toml `lease`) through rig/lib/rig-lease.sh: a scoped
               holder that declares its hold and reason and beats every 30 s (reclaimable 180 s after a death).
               A lease lost while the test runs stops the step running at once
  readiness    the venue dcontroller's GET /api/readiness (#294), read every 10 s until two reads agree; a read
               that is not all ok waits until 20 s have passed (a video line reads idle for ~10 s after a
               restart). Every item ok, else each one not ok by name with its reason: the test fails, and its load
               runs all the same (22.12.2026: stage TVs that were off hid what the rig loses). Not read = the end
  load         nothing starts while the stream PC may serve an event: its OBS streams or records, or is not read, or
               its restreamer has an event live (= an error). Then the event load (rig/lib/e2e-production-load.sh,
               camera-box issue 1569), none on a camera that is not ready, unless it is only switched off and its box
               sends a black picture: cambox monitors on the intercom NDI,
               phones on the hub's MJPEG or in its call, the shading panel with active shading
  grade        the stream PC read again the same way (rig/bin/obs_outputs.py, restreamer's status): in use = an error,
               the grade does not start and nothing of OBS is stopped. The test scene goes on program
               (rig/bin/obs_scene.py take; not possible = an error). Then rig/bin/rig_links_check.py
               --venue V --minutes N --drive: stream + record on for the window and off after it, every link graded
               over the window; a stop it could not do (only a line on its stderr) fails it. Restreamer is asked on
               every 10 s: an event that goes live stops the grade (= an error)
  clean-up     always, each part even when another fails: after a grade that ran (OBS read off before it) and did
               not refuse, OBS checked first, right after it and under the lease: an output on is stopped only when
               the grade may have left it on (interrupted, timed out, killed, a failed stop on its stderr), else OBS
               is only read for up to 60 s and an output still on is a FAIL line, never stopped (an operator may
               have started the event's stream; with the lease lost it may be the new holder's); the scene found
               before the test put back (obs_scene.py restore; with the lease lost only named); the load stopped;
               the lease released
  load totals  the load's own totals at its stop: every monitor received frames, every phone got bytes, the
               shading panel served previews (camera-box 18.12.2026: a load that did not run fails the test)
Any other step that fails ends the run, after the clean-up.

The steps of a check, every one run whatever the others say (rig_check.py judges, every fault by machine):
  mode            as the test reads it; in TEST the test camera's intercom and shading relay off and the test marker
                  burned in are no faults, a stream PC in use (as above) is the first one
  prepare         the helper bundle, the venue's box facts, Python's websocket
  readiness       as the test reads it
  (a strih that vswitcher cuts, #329, is read from vswitcher, :8780, in the place of its OBS in every step; a stream PC
  that streamer has, #434, from streamer, :8785, whose TEST is the test scene)
  versions        every app against its pin: mediabox main's read live, else the helper bundle's (the report says
                  which; the test's grade has the same rule, rig_links_check.pins)
  cameras         each camera's input: the format rig/facts/venues.toml declares, pictures counting, not black
  strih inputs    each camera's JPEG XS input on the strih: on its declared camera, its pictures coming
  OBS             no test marker burned into an input, no NDI camera input in a scene; a recording with no event live is a fault
  intercom        runs on each camera whose box facts name it
  shading relays  each camera's answers the strih's shading panel
What was not read fails its step.

A `cameras` run (step 4, `RigCameras`) puts the strih's JPEG XS inputs back on their declared cameras, in half a minute:
  prepare       as the check
  lease         the strih alone; held by somebody else = an error, as the test
  stream PC     free: its OBS neither streams nor records, restreamer has no event live; else, or not read, an error
  put back      obs_cameras.py: only the wrong inputs the operator confirmed (--inputs) are written, while they stand as
                confirmed, each before and after named. The strih, the stream PC and restreamer are read again before each
                write: in use or not read = no further write (an error when there was none)
  strih inputs  as the check: on their cameras, their pictures coming
  clean-up      the lease released; before it, when the writes ended without saying where each input is, that read

Verdict and exit: pass 0; fail 1 (the rig: not ready, the load not running, a link or a version off, a clean-up
problem); error 2 (the test could not judge: an input or a tool missing, the lease held by another holder or lost,
the stream PC in use or not read (also when the readiness named it), its test scene not on program, the grade refused or without a result, a stop).
Every external call has a timeout; every failure is a named line of the report, never a traceback (a bug's traceback
goes to stderr, the report names it). The runner holds
`<report>.lock` for its whole run (rig_test_store.runner_lock): that is how the rig server tells it runs.
"""
from __future__ import annotations

import argparse
import contextlib
import http.client
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
import traceback
from dataclasses import dataclass
from datetime import datetime, timedelta, timezone
from pathlib import Path

HERE = Path(os.path.realpath(__file__)).parent
# the release that made a report: the server starts the runs of the one it was started with (dcontroller#329)
TOOLS_ARE = f"rig tools: {HERE.parent.name}"
sys.path.insert(0, str(HERE))
sys.modules.setdefault("rig_test", sys.modules[__name__])  # run as a script: rig_release.py gets this module, no second one
import rig_artifacts  # noqa: E402
import obs_cameras  # noqa: E402
import obs_inputs  # noqa: E402
import obs_outputs  # noqa: E402
import obs_scene  # noqa: E402
import rig_check  # noqa: E402
import rig_http  # noqa: E402
import rig_links_check  # noqa: E402
import streamer  # noqa: E402
import vswitcher  # noqa: E402
import rig_test_store as store  # noqa: E402

LEASE_LIB = HERE.parent / "lib" / "rig-lease.sh"
LOAD_SH = HERE / "rig-test-load.sh"
MODE_READ = HERE / "rig-mode-read.sh"
LINKS_CHECK = HERE / "rig_links_check.py"
OBS_CAMERAS = HERE / "obs_cameras.py"
OBS_INPUTS = HERE / "obs_inputs.py"
OBS_OUTPUTS = HERE / "obs_outputs.py"
OBS_SCENE = HERE / "obs_scene.py"
RESTREAMER = "restreamer on the stream PC"
EVENT_IS_LIVE = f"{RESTREAMER} has an event live: the test's stream would go out: "
RESTREAMER_PORT = 8910    # its rig-service status (contract v2), on every stream PC
VCAPTURE_PORT = 8896  # a camera's video service
HUB_PORT = 8790        # the intercom hub on the strih
# The states of vcapture's monitor that receive the intercom's picture: the whole of it, or its four tiles under the
# camera's own (the third layout, vstack#119).
INTERCOM_SHOWN = ("receiving", "camera_info")
REPO = "zbynekdrlik/dcontroller"
TOOLS = ("bash", "sshpass", "ssh", "scp", "curl", "timeout", "setsid")
MINUTES = range(1, 31)
LEASE_STALE_S = 180       # this holder beats every BEAT_S: three minutes of silence make it reclaimable
BEAT_S = 30
READ_INTERVAL_S = 10
READ_SETTLE_S = 20
READ_BUDGET_S = 90
READ_TIMEOUT_S = 5
LEASE_TIMEOUT_S = 30
MODE_TIMEOUT_S = 40       # rig-mode-read.sh's own ssh ends in 20 s
LOAD_TIMEOUT_S = 600      # the lib's every ssh / scp has its own 60 s limit
STOP_TIMEOUT_S = 300
OBS_TIMEOUT_S = int(obs_outputs.DEADLINE_S) + 20  # obs_outputs.py ends by its own deadline, printing what it did
INPUTS_TIMEOUT_S = 2 * int(obs_inputs.DEADLINE_S) + 20  # the same for obs_inputs.py, one deadline for each box
SCENE_TIMEOUT_S = int(obs_scene.DEADLINE_S) + 20  # the same for obs_scene.py
# rig_links_check past its window: the drive's 16 s, two snapshots of up to ~12 reads of 10 s each, OBS's calls
GRADE_EXTRA_S = 600
LOAD_EXTRA_S = GRADE_EXTRA_S  # the load outlasts the grade (it is stopped right after it)
INTERRUPT_GRACE_S = 30    # after a SIGINT (rig_links_check stops the stream and the recording it started)
KILL_WAIT_S = 10          # after the SIGKILL
KILL_S = INTERRUPT_GRACE_S + KILL_WAIT_S  # a child past its limit or stopped: its SIGINT grace, then the SIGKILL
# the clean-up at its longest: the load's stop, OBS's check, the scene and the release each past its limit, the
# beat's join
CLEANUP_S = STOP_TIMEOUT_S + OBS_TIMEOUT_S + SCENE_TIMEOUT_S + LEASE_TIMEOUT_S + 4 * KILL_S + LEASE_TIMEOUT_S + 5
STOP_S = KILL_S + CLEANUP_S  # a stop: the running child's interruption, then the clean-up (the unit's stop timeout)
# the lease's declared hold past the window: every step's own limit after the acquire, plus a margin
HOLD_EXTRA_S = (READ_BUDGET_S + READ_INTERVAL_S + 2 * OBS_TIMEOUT_S + 3 * READ_TIMEOUT_S + LOAD_TIMEOUT_S
                + SCENE_TIMEOUT_S + GRADE_EXTRA_S + 5 * KILL_S + CLEANUP_S + 60)
EVENT_EVERY_S = 10        # how often restreamer is asked during the grade whether an event is live
POLL_S = 1.0              # how often a running command looks whether the lease was lost
PUT_TIMEOUT_S = int(obs_cameras.DEADLINE_S + obs_cameras.AGAIN_S) + 10  # the same for obs_cameras.py
SETTLE_S = 8              # after the inputs were put back: OBS reopens the receiver and publishes a count of it
# the strih's hold: the runner's own limits after the acquire (a box's three reads of 10 s in each of two snapshots)
CAMERAS_HOLD_S = (READ_TIMEOUT_S + OBS_TIMEOUT_S + PUT_TIMEOUT_S + SETTLE_S + 12 + 2 * 30 + 2 * INPUTS_TIMEOUT_S + 4 * KILL_S
                  + LEASE_TIMEOUT_S + 5)
CHECK_WINDOW_S = 12       # between the check's two reads of the boxes: they publish their counters every 5 s
TAIL = 15
EXIT = {"pass": 0, "fail": 1, "error": 2}


class Stopped(Exception):
    """The runner was asked to stop (SIGTERM, SIGINT): the clean-up still runs."""


class LeaseLost(Exception):
    """The lease's beat said it is not this run's any more: the step running stops, the clean-up still runs."""


class GradeWatch:
    """What stops a running grade: the lease LOST, or an event live on the stream PC (ASK, every EVERY seconds: the
    event's viewers would get the test's stream, and the grade's own stop at its end would take the event off air).
    Ports.run asks `is_set()` every POLL_S. An ask without an answer changes nothing: the next one comes."""

    def __init__(self, lost: threading.Event, ask, every: float):
        self.lost, self.ask, self.every, self.live = lost, ask, every, False
        self.asked = time.monotonic()  # the runner asked right before this

    def is_set(self) -> bool:
        if not self.lost.is_set() and not self.live and time.monotonic() - self.asked >= self.every:
            self.live = self.ask()[0] is True
            self.asked = time.monotonic()
        return self.live or self.lost.is_set()


class Failed(Exception):
    """A step failed: `error` True = the test could not judge, else the rig failed it."""

    def __init__(self, step: "Step", error: bool):
        super().__init__(step.step)
        self.step, self.error = step, error


@dataclass
class Result:
    rc: int
    out: str
    err: str


@dataclass
class Step:
    step: str
    ok: bool
    lines: list
    unready: tuple = ()  # the names a readiness that was read found not ready: the load runs all the same
    screens: tuple = ()  # the cameras whose cameraman has a monitor, as the event set names them

    def as_json(self) -> dict:
        return {"step": self.step, "ok": self.ok, "lines": [str(x) for x in self.lines]}


def _secret_file(name: str) -> str:
    """A login of this account's secret store, by name (`$RIG_SECRETS_DIR`, else ~/.secrets). Never read here:
    only `airuleset.py secret exec` reads it."""
    return os.path.join(os.environ.get("RIG_SECRETS_DIR") or os.path.join(os.path.expanduser("~"), ".secrets"), name)


def _airuleset() -> str:
    return os.environ.get("RIG_AIRULESET") or os.path.join(os.path.expanduser("~"), "devel", "airuleset",
                                                           "airuleset.py")


def _interrupt(p: subprocess.Popen) -> None:
    """SIGINT to the child's process group (a Python child runs its `finally`: rig_links_check stops the stream
    and the recording it started), SIGKILL when it is still there after the grace."""
    for sig, wait in ((signal.SIGINT, INTERRUPT_GRACE_S), (signal.SIGKILL, KILL_WAIT_S)):
        try:
            os.killpg(p.pid, sig)
        except ProcessLookupError:
            print(f"rig-test: no process of group {p.pid} left for {sig.name}", file=sys.stderr)
        try:
            p.communicate(timeout=wait)
            return
        except subprocess.TimeoutExpired:
            print(f"rig-test: pid {p.pid} still runs {wait} s after {sig.name}", file=sys.stderr)


class Ports:
    """The outside world of one run. Tests replace what reaches a network, a box or the clock."""

    def artifact(self, name: str) -> Path:
        return rig_artifacts.ensure(rig_artifacts.load_pins()[name])

    def http_json(self, url: str, timeout: float, address: str | None = None):
        """A GET's JSON; with ADDRESS (https only) dialled there, checked as the URL's host."""
        return rig_http.get_json(url, timeout, address)

    def http_post(self, url: str, body: dict, timeout: float, client: str, address: str | None = None):
        """A command's JSON answer; a refusal is an OSError in the box's words."""
        return rig_http.post_json(url, body, timeout, client, address)

    def run(self, cmd: list, env: dict, timeout: float, abort: threading.Event | GradeWatch | None = None) -> Result:
        """One command in a session of its own. On a timeout, a stop or ABORT set (the lease lost; the grade's: or an
        event live) its group gets SIGINT, then SIGKILL, and subprocess.TimeoutExpired / Stopped / LeaseLost goes
        on."""
        if abort is not None and abort.is_set():
            raise LeaseLost()
        deadline = time.monotonic() + timeout
        p = None
        try:
            with _shielded():  # a stop inside Popen raises once `p` is set, so the child still gets its SIGINT
                p = subprocess.Popen([str(c) for c in cmd], env=env, stdin=subprocess.DEVNULL,
                                     stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, errors="replace",
                                     start_new_session=True)
            while True:
                left = deadline - time.monotonic()
                try:
                    out, err = p.communicate(timeout=max(0.01, min(left, POLL_S) if abort is not None else left))
                    return Result(p.returncode, out, err)
                except subprocess.TimeoutExpired:
                    if abort is not None and abort.is_set():
                        raise LeaseLost()
                    if time.monotonic() >= deadline:
                        raise subprocess.TimeoutExpired(cmd, timeout)
        except BaseException:
            if p is not None:
                try:
                    with _shielded():  # the child's SIGINT, its grace and the SIGKILL fallback run to their end
                        _interrupt(p)
                except Stopped:
                    if p.returncode is None:  # the stop landed before the shield: the child is still there
                        with _shielded():
                            _interrupt(p)
                    raise
            raise

    def which(self, tool: str) -> bool:
        return shutil.which(tool) is not None

    def python_has(self, module: str) -> bool:
        try:
            return subprocess.run([sys.executable, "-c", f"import {module}"], capture_output=True,
                                  timeout=30).returncode == 0
        except (OSError, subprocess.TimeoutExpired) as exc:
            print(f"rig-test: could not ask python for {module}: {exc!r}", file=sys.stderr)
            return False

    def is_file(self, path: str) -> bool:
        return os.path.isfile(path)

    def sleep(self, secs: float) -> None:
        time.sleep(secs)

    def monotonic(self) -> float:
        return time.monotonic()

    def time_ns(self) -> int:
        """This machine's wall clock, which the test camera's painter shares (dsync)."""
        return time.time_ns()

    def free_bytes(self, path: str) -> int:
        return shutil.disk_usage(path).free

    def now(self) -> datetime:
        return datetime.now(timezone.utc)


def _tail(text: str, n: int = TAIL) -> list:
    return [ln.rstrip() for ln in (text or "").splitlines() if ln.strip()][-n:]


# rig_links_check's `finally`: a stop of the stream or the recording it could not do is only this line on its stderr
_STOP_FAILED = re.compile(r"^rig-links-check: (Stop\w+ failed: .*)$", re.MULTILINE)
_OBS_NAMES = {"streaming": "the stream", "recording": "the recording"}


def _on(read: dict) -> list:
    return [_OBS_NAMES[key] for _, key in obs_outputs.OUTPUTS if read[key]]


# How the clean-up checks OBS after the grade (obs_outputs.py's flag): STOP what is on (the grade may have left it
# on), READ only (the grade ended by itself: an output on is somebody else's), or read with the LEASE LOST
STOP, READ, LEASE_LOST = "--stop", "--until-off", "lease lost"


def obs_lines(found: dict, how: str) -> tuple:
    """-> (ok, lines) of obs_outputs.py's answer in the clean-up, checked HOW (STOP, READ or LEASE_LOST): what was
    on, what was done, what is still on or not read again (a FAIL line each)."""
    lines, after, name_of = [], found["after"], streamer.called(found.get("app"))
    for out, key in obs_outputs.OUTPUTS:
        name, was, now = _OBS_NAMES[key], found["before"][key], None if after is None else after[key]
        off = "" if out not in found["off_after"] else f"off after {found['off_after'][out]:g} s"
        if not was and not now:
            continue
        if how != STOP:
            state = "is on" if now else "was on"
            said = (f"{name} was on after the grade: {off or 'off'}" if now is False else
                    f"{name} {state} after the grade: not stopped by the rig test, check who started it" if how == READ
                    else f"{name} {state}, not stopped: the lease is no longer this run's")
        elif not was:
            said = f"{name} is on"
        elif out in found["stopped"]:
            said = f"{name} was still on: " + (f"stopped ({off})" if now is False else
                                               f"Stop{out} sent, it is still on" if now else f"Stop{out} sent")
        elif out in found["stop_failed"]:
            said = f"{name} was still on: Stop{out} failed: {found['stop_failed'][out]}" + (f"; {off}" if off else "")
        else:
            said = f"{name} was still on: not stopped"
        lines.append(f"{name_of}: {said}" if now is False else f"FAIL: {name_of}: {said}")
    if after is None:
        again = "after the stop" if how == STOP else "again"
        return False, lines + [f"FAIL: {name_of} could not be read {again} ({found['error']}): the stream and the "
                               "recording may still be on"]
    if _on(after):
        return False, lines
    return True, lines + [f"{name_of}: stream and record off"]


def box_facts(scripts: Path, venue: str) -> dict:
    """The venue's boxes from mediabox's box facts (the helper bundle's `strih-boxes/*.env`): rig_links_check's own
    `venue()` (the cameras, the strih and the stream box as this machine dials them, the cameras' net), plus the
    strih's name (`strih_name`, also its lease's), its LAN address (the stream box's view of it, for the phone and shading loops), its NDI prefix, its
    JPEG XS inputs (`jxs_cameras`, `STRIH_JXS_CAMERAS`, and `jxs_sender_bind`, as they stand) and what the stream box's test scene is made of
    (`dev_scene`: `clip` = no sound of the program). Raises ValueError naming what
    is missing."""
    rig_links_check.HERE = Path(scripts)  # the module reads its facts from HERE at call time
    dev_scene = ""
    try:
        v = rig_links_check.venue(venue)
    except SystemExit as exc:
        raise ValueError(str(exc)) from exc
    except KeyError as exc:
        raise ValueError(f"the box facts of venue '{venue}' lack {exc}") from exc
    strih = None
    for f in sorted((Path(scripts) / "strih-boxes").glob("*.env")):
        facts = dict(re.findall(r"^([A-Z0-9_]+)=(.*)$", f.read_text(encoding="utf-8"), re.MULTILINE))
        if facts.get("STRIH_VENUE") == venue and facts.get("STRIH_ROLE") == "strih":
            strih, strih_name = facts, f.stem
        if facts.get("STRIH_VENUE") == venue and facts.get("STRIH_ROLE") == "stream":
            dev_scene = facts.get("STRIH_STREAM_DEV_SCENE", "").strip()
    need = [k for k in ("STRIH_IP", "STRIH_NDI_PREFIX") if not (strih or {}).get(k, "").strip()]
    if need or not v["cameras"]:
        raise ValueError(f"the strih of venue '{venue}' lacks {', '.join(need) or 'STRIH_CAMERAS'}")
    return dict(v, strih_name=strih_name, strih_lan=strih["STRIH_IP"].strip(), ndi_prefix=strih["STRIH_NDI_PREFIX"].strip(),
                jxs_cameras=strih.get("STRIH_JXS_CAMERAS", "").strip(),
                jxs_sender_bind=strih.get("STRIH_JXS_CAMERA_SENDER_BIND", "").strip(), dev_scene=dev_scene)


def read_readiness(ports: Ports, url: str, address: str | None = None, test_camera: str | None = None, far: tuple = ()) -> tuple:
    """One read: ("items", [(name, state, why)], [camera of a `screen` item]) | ("unreachable", reason, []) | ("bad",
    reason, []). TEST_CAMERA: the camera
    whose shading relay is off on purpose (the rig stands in TEST): that is its state while the relay does not answer; one
    that answers without a camera is a fault as ever. FAR: the cameras its test picture does not reach, on purpose without
    their picture; one whose computer does not answer (`off`) is a fault."""
    try:
        data = ports.http_json(url, READ_TIMEOUT_S, address)
    except (OSError, http.client.HTTPException) as exc:  # before ValueError: a certificate error is both
        return ("unreachable", f"{type(exc).__name__}: {exc}", [])
    except ValueError as exc:
        return ("bad", f"the answer is no JSON ({exc})", [])
    items = data.get("items") if isinstance(data, dict) else None
    if not isinstance(items, list):
        return ("bad", "the answer has no items list", [])
    parsed, screens = [], []
    for it in items:
        it = it if isinstance(it, dict) else {}
        name = it.get("name") if isinstance(it.get("name"), str) and it.get("name") else "(unnamed)"
        state = it.get("state") if isinstance(it.get("state"), str) else "(no state)"
        why = it.get("why") if isinstance(it.get("why"), str) else ""
        read = it.get("read") if isinstance(it.get("read"), dict) else {}
        # `value`: the state's word, since 1.26.3; a server before it has the word in its why alone
        no_relay = it.get("value") == rig_check.NO_RELAY or f'"{rig_check.NO_RELAY}"' in why
        if test_camera and state != "ok" and no_relay and read.get("pointer") == f"/cameras/{test_camera}/control":
            state, why = rig_check.ON_PURPOSE, ""
        if test_camera and state == "idle" and name in far:
            state, why = rig_check.ON_PURPOSE, ""
        parsed.append((name, state, why))
        if read.get("kind") == "screen" and isinstance(read.get("target"), str):
            screens.append(read["target"])
    return ("items", parsed, screens)


NO_CAMERA = "no strih camera to load"  # e2e_load_plan's word (rig/lib/e2e-production-load.sh)
FINE = ("ok", rig_check.ON_PURPOSE)  # the states of an item that is as it should be
STRIH_NAME = "strih.lan"  # what every camera box calls its venue's strih
DARK_FRESH_S = 30  # vcapture looks at its picture every 5 s
# why the shading made no step on a camera without its control; "on program" is said only of one that has it, and any
# other reason is the panel's
CAMERA_AWAY = ("relay-unreachable", "no-camera-link", "camera-not-answering")
DISAGREED = "the reads did not agree"  # among a readiness step's `unready`
NOT_JUDGED = "not ready, not judged here: "  # a line of a readiness that passed all the same (the release test)


def _agree_key(read: tuple):
    kind, body, _ = read
    return (kind, tuple((n, s) for n, s, _ in body)) if kind == "items" else (kind,)


def _all_ok(read: tuple) -> bool:
    return read[0] == "items" and bool(read[1]) and all(s in FINE for _, s, _ in read[1])


def _changed(answers: list, reads: int) -> str:
    """What differed between READS that did not agree: the items with more than one state, each with its states as they
    came, and the reads without an answer. ANSWERS: {name: state} of each read that had one."""
    named = {n: list(dict.fromkeys(a.get(n, "not named") for a in answers)) for n in dict.fromkeys(n for a in answers for n in a)}
    items = [f"{n} ({', '.join(states)})" for n, states in named.items() if len(states) > 1]
    parts = [f"changed: {', '.join(items)}"] if items else []
    if len(answers) < reads:
        parts.append(f"{reads - len(answers)} without an answer")
    return "".join(f", {p}" for p in parts)


def readiness(ports: Ports, url: str, abort: threading.Event | None = None, address: str | None = None,
              test_camera: str | None = None, far: tuple = ()) -> Step:
    """Read until two reads agree (all ok at once, else after READ_SETTLE_S), at most READ_BUDGET_S."""
    box = f"the venue's dcontroller ({url} at {address})" if address else f"the venue's dcontroller ({url})"
    t0, prev, reads, agreed = ports.monotonic(), None, 0, False
    seen = []  # every name one of the reads found not ready
    answers = []  # {name: state} of each read that had an answer
    screens = []  # every camera one of the reads named with a monitor
    while True:
        cur = read_readiness(ports, url, address, test_camera, far)
        reads += 1
        if cur[0] == "items":
            seen += [n for n, s, _ in cur[1] if s not in FINE and n not in seen]
            screens += [c for c in cur[2] if c not in screens]
            answers.append({n: s for n, s, _ in cur[1]})
        elapsed = ports.monotonic() - t0
        agreed = prev is not None and _agree_key(prev) == _agree_key(cur)
        if agreed and (_all_ok(cur) or elapsed >= READ_SETTLE_S):
            break
        if elapsed >= READ_BUDGET_S:
            break
        if abort is not None and abort.is_set():
            raise LeaseLost()
        prev = cur
        ports.sleep(READ_INTERVAL_S)
    lines = [] if agreed else [f"{DISAGREED} in {elapsed:.0f} s ({reads} reads){_changed(answers, reads)}; the last read:"]
    kind, body, _ = cur
    if kind == "unreachable":
        return Step("readiness", False, lines + [f"{box} does not answer: {body}"])
    if kind == "bad":
        return Step("readiness", False, lines + [f"{box} answered no readiness: {body}"])
    if not body:
        return Step("readiness", False, lines + ["the venue's dcontroller names nothing the event needs "
                                                 "(no [[event]] in its config)"])
    bad = [f"{n}: {s} ({w})" if w else f"{n}: {s}" for n, s, w in body if s not in FINE]
    off = [f"{n}: {s}" for n, s, _ in body if s == rig_check.ON_PURPOSE]
    ok_names = [n for n, s, _ in body if s == "ok"]
    if agreed and not bad:
        how_many = f"{len(ok_names)}" if off else f"all {len(body)}"
        return Step("readiness", True, [f"{how_many} ready ({reads} reads): {', '.join(ok_names)}"] + off,
                    screens=tuple(screens))
    return Step("readiness", False, lines + bad + off + ([f"ready: {', '.join(ok_names)}"] if ok_names else []),
                unready=tuple(n for n, s, _ in body if s not in FINE) if agreed else (*seen, DISAGREED),
                screens=tuple(screens))


# ndi-recv-probe's `rate: 30.0 fps (150 frames / 5.01s)` (its last line when the stop ends it) or `TOTAL: … = 29.80 fps`
_FPS = re.compile(r"(?:=|rate:)\s*([0-9]+(?:\.[0-9]+)?)\s*fps")
_WINDOWS = re.compile(r" windows=(\d+) empty=(\d+) first_empty_at=(\d+|-) last_read_ago=(\d+)$")  # the lib's _e2e_load_rates_text
MONITOR_SILENT_S = 20  # the probe writes a read every 5 s; the stop waits up to 10 s for it to end
_BYTES = re.compile(r"^phones: viewer (\d+) connections=(\d+) bytes=(\d+)")
_IN_CALL = re.compile(r"^phone=(\d+) pictures=(\d+) .*\blongest_pause_ms=(\d+) .*\breconnects=(\d+)$")  # intercom-phone's line
PHONE_FPS = 25  # of 30: camera-box's measure of a phone in the load (its scripts/vswitcher_e2e_judge.py)
_SHADING = re.compile(r"^shading: previews=(\d+) preview_errors=(\d+) steps=(\d+) step_errors=(\d+)")
_NO_STEP = re.compile(r"^shading: no step on (\S+): (.+)")
_FAILED_ON = re.compile(r"^shading: (\d+) failed on (\S+)")


def load_totals(text: str, monitors: list, phones: int, watched: tuple = ((), ()), secs: float = 0, dark: tuple = ()) -> Step:
    """The load's totals at its stop (the lib's e2e-load.txt): every monitor a frame rate above 0, every phone
    viewer bytes above 0, a phone in the hub's call its pictures over the SECS the load ran at least and one call for
    all of them, the shading panel previews above 0, its active shading at least one step and none failed.
    A generator missing from the totals fails; each camera that got no step is named with its reason. WATCHED: the
    fails and notes of the cameramen's own monitors. DARK: the cameras that may be without their control (the run's
    `_unshaded_ok`: those only switched off, in a release test any), so no step is no fault when none was left but them
    and the camera is the reason."""
    fails, notes = list(watched[0]), list(watched[1])
    lines = [ln.strip() for ln in text.splitlines() if ln.strip()]
    for cam in monitors:
        line = next((ln for ln in lines if ln.startswith(f"{cam} monitor:")), None)
        m = _FPS.search(line or "")
        w = _WINDOWS.search(line or "")
        if m and w and int(w.group(2)):
            fails.append(f"{cam} monitor: no picture in {w.group(2)} of {w.group(1)} reads of 5 s, the first after "
                         f"{w.group(3)} s; at the stop {m.group(1)} fps")
        elif m and w and int(w.group(4)) > MONITOR_SILENT_S:
            fails.append(f"{cam} monitor: stopped {w.group(4)} s before the end of the load, after {w.group(1)} reads of 5 s")
        elif m is None or float(m.group(1)) <= 0:
            fails.append(f"{cam} monitor received no frames: {line or 'no line in the totals'}")
        else:
            notes.append(f"{cam} monitor: {m.group(1)} fps")
    viewers = {int(m.group(1)): int(m.group(3)) for m in map(_BYTES.match, lines) if m}
    calls = {k: rest for k, *rest in ([int(x) for x in m.groups()] for m in map(_IN_CALL.match, lines) if m)}
    for k in range(1, phones + 1):
        if k in calls:
            pictures, _, again = calls[k]
            if again or not pictures or pictures < PHONE_FPS * secs:
                fails.append(f"phone {k} got {pictures} pictures in at least {secs:.0f} s, {again} reconnects")
            continue
        got = viewers.get(k)
        if not got:
            fails.append(f"phone {k} got no picture: {'no line in the totals' if got is None else '0 bytes'}")
    if calls:
        notes.append(f"{phones} phone(s) in the call: {', '.join(str(calls[k][0]) for k in sorted(calls))} pictures, "
                     f"the longest pause {max(pause for _, pause, _ in calls.values())} ms")
    elif phones:
        notes.append(f"{phones} phone(s): {sum(viewers.values())} bytes")
    m = next((m for m in map(_SHADING.match, lines) if m), None)
    if m is None or int(m.group(1)) == 0:
        fails.append(f"the shading panel got no preview: {m.group(0) if m else 'no line in the totals'}")
    else:
        steps, failed = int(m.group(3)), int(m.group(4))
        unshaded = [x for x in map(_NO_STEP.match, lines) if x]
        if failed:
            where = ", ".join(f"{x.group(2)} {x.group(1)}" for x in map(_FAILED_ON.match, lines) if x)
            fails.append(f"the active shading: {failed} of {steps + failed} steps failed" + (f" ({where})" if where else ""))
        if not steps:
            why = ", ".join(f"{x.group(1)}: {x.group(2)}" for x in unshaded) or "no reason in the totals"
            only_dark = unshaded and all(x.group(1) in dark and x.group(2) in CAMERA_AWAY for x in unshaded)
            (notes if only_dark else fails).append(f"the active shading made no step: {why}")
        notes.append(f"shading: {m.group(1)} previews, {m.group(2)} errors, {steps} steps, {failed} failed")
        if steps:
            notes += [x.group(0) for x in unshaded]
    return Step("load totals", not fails, fails + notes)


def planned_load(out: str) -> tuple:
    """The monitors and the phone count the load's start announced."""
    m = re.search(r"cambox monitors on (.*?) \('", out)
    monitors = [] if m is None or m.group(1) == "none" else m.group(1).split()
    p = re.search(r"(\d+) phone\(s\)", out)
    return monitors, int(p.group(1)) if p else 0


class Lease:
    """The venue's lease through rig/lib/rig-lease.sh, as a scoped holder of this run."""

    def __init__(self, ports: Ports, run_id: str, venue: str, group: str, hold_s: int, reason: str,
                 job: str = "rig-test"):
        self.ports, self.run_id, self.group, self.hold_s = ports, run_id, group, hold_s
        self.refused = False  # another holder holds the rig: nothing of this run was written
        self.job, self.reason = f"{job} {venue}", reason

    def _bash(self, script: str, args: list, extra: dict) -> Result:
        env = dict(os.environ, **extra)
        return self.ports.run(["bash", "-c", 'set -uo pipefail; . "$0"; ' + script, str(LEASE_LIB), *args], env,
                              LEASE_TIMEOUT_S)

    def acquire(self) -> Step:
        until = store.utc(self.ports.now() + timedelta(seconds=self.hold_s))
        try:
            r = self._bash('rig_lease_acquire "$@"', [REPO, self.run_id, "", self.job, until], {
                "RIG_LEASE_RESOURCES": self.group,
                "RIG_LEASE_HOLDER_STALE_SECS": str(LEASE_STALE_S),
                "RIG_LEASE_HOLDER_MAX_HOLD_SECS": str(self.hold_s),
                "RIG_LEASE_HOLDER_DECLARED_HOLD_SECS": str(self.hold_s),
                "RIG_LEASE_HOLDER_REASON": self.reason,
                "RIG_LEASE_HOLDER_NO_COPIES": "1",  # it measures lost pictures (#400)
            })
        except subprocess.TimeoutExpired:
            return Step("lease", False, [f"the lease of {self.group} was not answered in {LEASE_TIMEOUT_S} s"])
        if r.rc == 0:
            how = "reclaimed from a dead holder" if "RIG_LEASE_RECLAIMED" in r.out else "taken"
            return Step("lease", True, [f"the lease of {self.group} {how}, held until {until}"])
        held = re.search(r"RIG_LEASE_HELD_BY=(.*)", r.out)
        if r.rc == 1 and held:
            self.refused = True
            return Step("lease", False, [store.held_line(self.group, held.group(1).strip())])
        return Step("lease", False, [f"the lease of {self.group} could not be taken (rc {r.rc})"] + _tail(r.out + r.err))

    def beat(self) -> Result:
        return self._bash('rig_lease_refresh_if_mine "$@"', [REPO, self.run_id], {
            "RIG_LEASE_MAX_HOLD_SECS": str(self.hold_s)})

    def release(self) -> Result:
        """Releases only a holder of this run (the lib's rule), so it is safe after an interrupted acquire too."""
        return self._bash('rig_lease_release "$@"', [self.run_id], {})


class Beater(threading.Thread):
    """The holder's beat every BEAT_S. A beat that says the lease is not ours any more (rc 1) or past its
    declared hold (rc 3) names the loss, sets ABORT (the running step stops) and ends; a filesystem error (rc 2)
    is retried."""

    def __init__(self, lease: Lease, abort: threading.Event, every: float = BEAT_S):
        super().__init__(name="rig-test-lease-beat", daemon=True)
        self.lease, self.abort, self.every, self.halt = lease, abort, every, threading.Event()
        self.lost = None
        self.errors = 0

    def run(self) -> None:
        while not self.halt.wait(self.every):
            try:
                r = self.lease.beat()
            except Exception as exc:  # noqa: BLE001 - a beat that cannot run is counted, the test goes on
                self.errors += 1
                print(f"rig-test: the lease beat could not run: {exc!r}", file=sys.stderr)
                continue
            if r.rc in (1, 3):
                status = re.search(r"RIG_LEASE_REFRESH=(\S+)", r.out)
                self.lost = (f"the lease was lost at {store.utc(self.lease.ports.now())} "
                             f"({status.group(1) if status else f'rc {r.rc}'})")
                self.abort.set()
                return
            if r.rc:
                self.errors += 1
                print(f"rig-test: the lease beat failed (rc {r.rc}): {r.err.strip()}", file=sys.stderr)

    def stop(self) -> None:
        self.halt.set()
        if self.is_alive():
            self.join(timeout=LEASE_TIMEOUT_S + 5)


_CLEANING = False
_STOPPED = False
_SHIELD = 0
_PENDING = False


def _reset_stop() -> None:
    global _CLEANING, _STOPPED, _SHIELD, _PENDING
    _CLEANING = _STOPPED = _PENDING = False
    _SHIELD = 0


def _on_term(signum, frame):
    """SIGTERM (`systemctl --user stop rig-test-<id>`) or SIGINT (Ctrl-C): the run stops where it is and cleans
    up. Only the first stop raises: a second one, or any stop once the clean-up runs, is only a line, so the load
    and the lease are never left half-stopped and the report always gets its verdict. Inside a shielded section
    (a child's start, its interruption) the first stop waits for the section's end."""
    global _STOPPED, _PENDING
    if _CLEANING or _STOPPED:
        print("rig-test: stop asked again: the run is already stopping and cleaning up", file=sys.stderr)
        return
    _STOPPED = True
    if _SHIELD:
        _PENDING = True
        return
    raise Stopped()


@contextlib.contextmanager
def _shielded():
    """A section of the main thread a stop must not cut: a stop asked inside it raises Stopped at its end. Only
    the main thread shields (a signal handler runs only there); the lease's beat thread never defers a stop."""
    global _SHIELD, _PENDING
    if threading.current_thread() is not threading.main_thread():
        yield
        return
    _SHIELD += 1
    try:
        yield
    finally:
        _SHIELD -= 1
    if not _SHIELD and _PENDING and not _CLEANING:
        _PENDING = False
        raise Stopped()


def install_stop_handlers() -> None:
    signal.signal(signal.SIGTERM, _on_term)
    signal.signal(signal.SIGINT, _on_term)


class RigTest:
    """One run: the steps, the clean-up, the report."""

    kind = "test"
    tools = TOOLS

    def __init__(self, ports: Ports, run_id: str, venue: str, minutes: int, facts: dict, out: str,
                 readiness_url: str | None = None, beat_every: float = BEAT_S, event_every: float = EVENT_EVERY_S):
        self.ports, self.id, self.venue, self.minutes, self.facts, self.out = ports, run_id, venue, minutes, facts, out
        # the facts' address is the facts' URL's own: a URL given by hand is dialled as it is
        self.url = readiness_url or facts["readiness_url"]
        self.address = None if readiness_url else facts["readiness_address"]
        self.beat_every, self.event_every = beat_every, event_every
        self.report = {"id": run_id, "venue": venue, "kind": self.kind, "minutes": minutes,
                       "started": store.utc(ports.now()),
                       "ended": None, "verdict": None, "steps": []}
        self.test_camera = None  # the venue's test camera while the rig stands in TEST, else None
        self.boxes, self.scripts, self.probe, self.phone, self.work = None, None, None, None, None
        self.lease, self.lease_held, self.beater = None, False, None
        self.abort = threading.Event()
        self.load_tried, self.load_started, self.load_since = False, "", None
        self.screens = ()  # the cameras whose cameraman has a monitor at the event
        self.watching = {}  # the monitors that are their own load: camera -> (frames presented, when) at its start
        self.unready = ()  # something the event needs was not ready: the verdict is fail, whatever the load gives
        self.dark = []  # the cameras among them that are only switched off: their boxes run and get the load
        # obs_was_off: OBS read both outputs off right before the grade, which then ran: the clean-up checks OBS.
        # grade_refused: it exited 2, so it started nothing. grade_left_on: it may have left an output on (it was
        # interrupted, timed out or killed, or a stop of its `finally` failed); False once it ended by itself with
        # every stop done, then an output on is somebody else's and the clean-up only reads
        self.obs_was_off, self.grade_refused, self.grade_left_on = False, False, True
        # the stream PC's program by the newest read of its outputs before its scene was taken: the test drives and
        # stops that one alone, whatever takes the PC over since
        self.stream_app = "obs"
        self.scene_state = ""  # obs_scene.py's file, named before its take runs: what was on program before the test
        self.scene_left = []   # what the take said when it changed nothing (no file): the clean-up says it
        self.is_back = None    # what put_back() found, once it ran

    # -- the report ----------------------------------------------------------------------------------------
    def save(self) -> None:
        store.rlsc.write_json(self.out, self.report)

    def keep(self) -> None:
        """The report as it stands, saved; a disk that does not take it stops no test."""
        try:
            self.save()
        except OSError as exc:
            print(f"rig-test: the report {self.out} could not be written: {exc}", file=sys.stderr)

    def add(self, step: Step, first: bool = False) -> Step:
        self.report["steps"].insert(0 if first else len(self.report["steps"]), step.as_json())
        self.keep()
        return step

    def need(self, step: Step, error: bool = False) -> None:
        self.add(step)
        if not step.ok:
            raise Failed(step, error)

    # -- the steps -----------------------------------------------------------------------------------------
    def _websocket_missing(self) -> list:
        return [] if self.ports.python_has("websocket") else [
            "missing: the Python module websocket (websocket-client), which obs_phase2.py talks to OBS with"]

    def prepare(self) -> Step:
        lines, ok = [], True
        try:
            self.scripts = self.ports.artifact("mediabox-helpers") / "scripts"
            self.probe = self.ports.artifact("probe-tools")
            self.phone = self.ports.artifact("intercom-phone") / "intercom-phone"
        except (rig_artifacts.ArtifactError, KeyError) as exc:
            return Step("prepare", False, [f"a pinned input is missing: {exc}"])
        lines += [TOOLS_ARE, f"mediabox helpers: {self.scripts}", f"probe tools: {self.probe}"]
        try:
            self.boxes = box_facts(self.scripts, self.venue)
        except (OSError, ValueError) as exc:
            return Step("prepare", False, lines + [str(exc)])
        b = self.boxes
        lines.append(f"{self.venue}: cameras {' '.join(b['cameras'])}, strih {b['strih_lan']} ({b['ndi_prefix']}), "
                     f"stream {b['stream']}")
        logins = {self.facts["cam_login"], self.facts["stream_login"]}
        for path, what in [(self.probe / "ndi-recv-probe", "ndi-recv-probe in the probe tools"),
                           (self.phone, "the phone program"),
                           (self.scripts / "camera-set.sh", "camera-set.sh in the helper bundle"),
                           (self.scripts / "obs_phase2.py", "obs_phase2.py in the helper bundle"),
                           (self.scripts / "stream_dev_scene.py", "stream_dev_scene.py in the helper bundle"),
                           (Path(_airuleset()), "airuleset.py (the logins)")] + [
                (Path(_secret_file(n)), f"the login {n} in this account's secret store") for n in sorted(logins)]:
            if not self.ports.is_file(str(path)):
                ok = False
                lines.append(f"missing: {what} ({path})")
        missing = [t for t in self.tools if not self.ports.which(t)]
        if missing:
            ok = False
            lines.append(f"missing on this machine: {', '.join(missing)}")
        no_websocket = self._websocket_missing()
        return Step("prepare", ok and not no_websocket, lines + no_websocket)

    def _login(self, name: str, var: str) -> list:
        """The start of a command that gets the login NAME as VAR in its environment."""
        return [sys.executable, _airuleset(), "secret", "exec", "--file", _secret_file(name), "--env", var, "--"]

    def _host(self, cam: str) -> str:
        """CAM's box as this machine dials it."""
        return f"{self.boxes['camera_net']}.{rig_links_check.CAMERA_HOST + int(cam[3:])}"

    def _mode(self, cam: str) -> tuple:
        """-> ("TEST" | "EVENT" | None = not read, why None)."""
        try:
            r = self.ports.run(self._login(self.facts["cam_login"], "CAM_PW") + ["bash", str(MODE_READ), self._host(cam)],
                               dict(os.environ, RIG_MEDIABOX_SCRIPTS=str(self.scripts)), MODE_TIMEOUT_S)
        except subprocess.TimeoutExpired:
            return None, f"no answer in {MODE_TIMEOUT_S} s"
        except OSError as exc:
            return None, f"{type(exc).__name__}: {exc}"
        said = r.out.strip()
        if r.rc == 0 and said in ("TEST", "EVENT"):
            return said, ""
        return None, (_tail(r.err) or [f"rc {r.rc}"])[0]

    def mode(self) -> Step | None:
        """The report's first entry, once the venue's boxes are known; None at a venue without a test camera."""
        cam = self.facts["test_camera"]
        if cam is None:
            return None
        mode, why = self._mode(cam)
        lines = [f"mode: {mode}" if mode else f"mode: not read ({why}), judged as EVENT"]
        if mode == "TEST":
            self.test_camera = cam
        return self.add(Step("mode", not (faults := self._mode_faults()), lines + [f"FAIL: {x}" for x in faults]), first=True)

    def _mode_faults(self) -> list:
        """What the mode read says against the run."""
        return [f"{x} and the rig stands in TEST" for x in self._stream_pc_busy()] if self.test_camera else []

    def _far(self) -> tuple:
        """The cameras without a picture in TEST: the painter's does not reach them (the venue's `no_test_picture`)."""
        return tuple(self.facts["no_test_picture"]) if self.test_camera else ()

    def _filmed(self) -> list:
        """The cameras with a picture to judge: all in an event, in TEST those the test picture reaches."""
        return [c for c in self.boxes["cameras"] if c not in self._far()]

    def _cameras_not_ready(self) -> list:
        return [c for c in self.boxes["cameras"] if c in self.unready]

    def _without_load(self) -> list:
        """The cameras whose box is off, or lent to another project's test, which the load would disturb."""
        return [c for c in self._cameras_not_ready() if c not in self.dark]

    def _left_out(self) -> list:
        out = self._without_load()
        return ([f"not ready, so without load: {' '.join(out)}"] if out else []) + (
            [f"a black picture, loaded all the same: {' '.join(self.dark)}"] if self.dark else [])

    def _sends_black(self, cam: str) -> bool:
        """The box of CAM captures and sends to the strih now, only its camera is off."""
        try:
            v = self.ports.http_json(f"http://{self._host(cam)}:{VCAPTURE_PORT}/video.json", READ_TIMEOUT_S)
            seen, read = (datetime.fromisoformat(v[k]) for k in ("capture_window_at", "read_at"))
            sinks = [str(c.get("sink")).rsplit(":", 1)[0] for c in v["connections"] if c.get("kind") == "jxs" and c.get("connected") is True]
            return v["black"] is True and (read - seen).total_seconds() <= DARK_FRESH_S and any(s in (STRIH_NAME, self.boxes["strih_lan"]) for s in sinks)
        except (OSError, http.client.HTTPException, ValueError, AttributeError, KeyError, TypeError) as exc:
            print(f"rig-test: {cam}'s picture was not read: {type(exc).__name__}: {exc}", file=sys.stderr)
            return False

    def _screen(self, cam: str) -> dict | None:
        """What CAM's own video service says of the cameraman's monitor (vcapture's `display`); None = not read."""
        try:
            d = self.ports.http_json(f"http://{self._host(cam)}:{VCAPTURE_PORT}/video.json", READ_TIMEOUT_S).get("display")
        except (OSError, http.client.HTTPException, ValueError, AttributeError) as exc:
            print(f"rig-test: {cam}'s monitor was not read: {type(exc).__name__}: {exc}", file=sys.stderr)
            return None
        return d if isinstance(d, dict) and isinstance(d.get("frames_presented"), int) else None

    def _viewers(self) -> dict:
        """The lib's knobs for who watches the intercom's picture: the event set's monitors on the cameras that get a
        load (none named: the first two), a phone for everybody else, whose camera may be off (a phone pulls from the
        hub). A monitor that receives the picture is its own load and gets no stand-in: two NDI receivers on one host
        share UDP 5960 and only one of them gets the picture (cam5, 23.12.2026), which may leave the cameraman without
        one (24.12.2026, zbynekdrlik/vswitcher#35)."""
        cams = self.boxes["cameras"]
        ready = [c for c in cams if c not in self._without_load()]
        monitors = [c for c in cams if c in self.screens] or ready[:2]
        stand_ins = []
        for cam in (c for c in monitors if c in ready):
            shown = self._screen(cam)
            if shown is not None and shown.get("state") in INTERCOM_SHOWN:
                self.watching[cam] = (shown["frames_presented"], self.ports.monotonic())
            else:
                stand_ins.append(cam)
        return {"E2E_LOAD_DISPLAY_CAMS": " ".join(stand_ins) or "none", "E2E_LOAD_PHONES": str(len(cams) - len(monitors))}

    def _phones(self) -> dict:
        """The lib's knob for how the phones watch: from version 2 on the strih's hub gives the picture in the call and
        has no MJPEG (it stands beside vswitcher), so they are intercom-phone. A hub that does not answer leaves the
        MJPEG's viewers, whose own first look says that there is no picture."""
        url = f"http://{self.boxes['strih']}:{HUB_PORT}/api/state"
        try:
            major = int(str(self.ports.http_json(url, READ_TIMEOUT_S).get("version")).split(".")[0])
        except (OSError, http.client.HTTPException, ValueError, AttributeError) as exc:
            print(f"rig-test: the intercom hub's version was not read ({url}): {type(exc).__name__}: {exc}", file=sys.stderr)
            return {}
        return {"E2E_LOAD_PHONE_BIN": str(self.phone)} if major >= 2 else {}

    def _watched(self) -> tuple:
        """-> (fails, notes): what the monitors that were their own load showed since its start."""
        fails, notes = [], []
        for cam, (before, since) in self.watching.items():
            who, shown = f"{cam} monitor (the cameraman's own)", self._screen(cam)
            if shown is None:
                fails.append(f"{who} was not read at the end of the load")
            elif shown.get("state") not in INTERCOM_SHOWN:
                fails.append(f"{who}: {shown.get('state')} at the end of the load")
            elif shown["frames_presented"] < before:
                fails.append(f"{who}: its counter fell from {before} to {shown['frames_presented']}, vcapture restarted")
            elif shown["frames_presented"] == before:
                fails.append(f"{who} got no picture under load")
            else:
                secs = max(self.ports.monotonic() - since, 1.0)
                notes.append(f"{who}: {(shown['frames_presented'] - before) / secs:.1f} fps")
        return fails, notes

    def _load_env(self) -> dict:
        b = self.boxes
        return dict(os.environ, **self._viewers(), **self._phones(), RIG_MEDIABOX_SCRIPTS=str(self.scripts), CAMERA_ACTIVE_SET=" ".join(b["cameras"]),
                    PREFLIGHT_EXCLUDED_CAMS=" ".join(self._without_load()), E2E_LOAD_INTERKOM_SOURCE=f"{b['ndi_prefix']} (interkom)",
                    RIG_TEST_CAMERA_NET=b["camera_net"])

    def _with_logins(self, cmd: list) -> list:
        """CMD under `airuleset.py secret exec` twice: the logins reach it only as CAM_PW and STREAM_PW."""
        return self._login(self.facts["cam_login"], "CAM_PW") + self._login(self.facts["stream_login"], "STREAM_PW") + cmd

    def _load_s(self) -> int:
        return self.minutes * 60 + LOAD_EXTRA_S

    def _in_use_before_load(self) -> Step | None:
        return self._stream_pc_free("load")[0]

    def load(self) -> tuple:
        """-> (Step, error): error = an event may be live, or the load's wrapper refused (rc 2: an input or a login
        missing)."""
        step = self._in_use_before_load()
        if step is not None:
            return step, True
        self.dark = [c for c in self._cameras_not_ready() if self._sends_black(c)]
        b = self.boxes
        secs = self._load_s()
        cmd = self._with_logins(["bash", str(LOAD_SH), "start", self.work, b["strih_lan"], b["stream"],
                                 str(self.probe), str(secs)])
        self.load_tried = True
        try:
            r = self.ports.run(cmd, self._load_env(), LOAD_TIMEOUT_S, abort=self.abort)
        except subprocess.TimeoutExpired:
            return Step("load", False, [f"the load's start did not end in {LOAD_TIMEOUT_S} s"]), False
        if r.rc == 0:
            self.load_started, self.load_since = r.out, self.ports.monotonic()
            return Step("load", True, self._left_out() + _tail(r.out, 40)), False
        if r.rc == 2:
            return Step("load", False, _tail(r.out + r.err) + ["the load could not be started (rc 2: an input or a "
                                                              "login is missing)"]), True
        if NO_CAMERA in r.err:
            return Step("load", False, self._left_out() + ["no camera is ready for the load: the links are graded without it"],
                        unready=("the load",)), False
        return Step("load", False, self._left_out() + _tail(r.out + r.err) + ["the event load is not running"]), False

    @property
    def obs_name(self) -> str:
        return streamer.called(self.stream_app)

    def _obs_run(self, flag: str | None, abort: threading.Event | None = None) -> Result:
        """obs_outputs.py: FLAG None reads once, whichever program is there; STOP stops what is on, READ reads until off,
        both of the program the test drives."""
        cmd = [sys.executable, str(OBS_OUTPUTS), "--venue", self.venue] + (["--of", self.stream_app, flag] if flag else [])
        return self.ports.run(cmd, dict(os.environ, RIG_MEDIABOX_SCRIPTS=str(self.scripts)), OBS_TIMEOUT_S, abort=abort)

    def _event_live(self) -> tuple:
        """Restreamer on the stream PC: -> (is an event live: True, False or None = it does not say, why None)."""
        return rig_http.event_live(lambda: self.ports.http_json(self._restreamer_url(), READ_TIMEOUT_S))

    def _restreamer_url(self) -> str:
        return f"http://{self.boxes['stream']}:{RESTREAMER_PORT}/api/status"

    NO_ANSWER = f"no answer in {OBS_TIMEOUT_S} s"

    def _outputs_on(self) -> tuple:
        """-> (the stream PC's outputs that are on, [], the program they were read of), or (None = not read, why in lines,
        the program)."""
        try:
            r = self._obs_run(None, abort=self.abort)
        except subprocess.TimeoutExpired:
            return None, [self.NO_ANSWER], self.obs_name
        found = obs_outputs.parse(r.out) if r.rc in (0, 1) else None
        if found is None or found["after"] is None:
            return None, [f"rc {r.rc}"] + _tail(r.out + r.err), self.obs_name
        app = found.get("app", "obs")
        if not self.scene_state:
            self.stream_app = app
        return _on(found["before"]), [], streamer.called(app)

    def _stream_pc_busy(self) -> list:
        """Everything that says the stream PC may serve an event, in words: an output of its OBS on, an event live, any
        of it not read. [] = free."""
        on, why, who = self._outputs_on()
        busy = [f"{who}: not read ({' / '.join(why[:1] + why[-1:] if len(why) > 1 else why)})"] if on is None else \
            [f"{who}: {obs_scene.are_on(on)}"] if on else []
        return busy + rig_http.event_busy(*self._event_live())

    def _stream_pc_free(self, step: str, what: str = "") -> tuple:
        """Before the load and again before the grade (STEP, in the report's words WHAT): -> (None, notes) when nobody uses the stream PC, else
        (STEP's Step, an error, []). Its OBS reads both outputs off: the drive's own refusal comes only after its
        first reads, so a grade that dies or is stopped before it was never refused, and the read before the grade is
        what lets the clean-up stop an output. And restreamer has no event live: it sends what OBS streams to the
        event's viewers as soon as it comes. A restreamer that does not say so stops only a test whose scene carries
        the program's sound."""
        what = what or step
        no = f"the {what} did not start"
        on, unread, who = self._outputs_on()
        if on is None:
            said = f"did not answer before the {what} in {OBS_TIMEOUT_S} s" if unread == [self.NO_ANSWER] else \
                f"could not be read before the {what} ({unread[0]})"
            return Step(step, False, [f"{who} {said}: {no}"] + unread[1:]), []
        if on:
            return Step(step, False, [f"{who}: {' and '.join(on)} {'is' if len(on) == 1 else 'are'} already on: "
                                      f"{no} and nothing is stopped (an event may be live)"]), []
        live, why = self._event_live()
        if live is True:
            return Step(step, False, [EVENT_IS_LIVE + no]), []
        if live is False:
            return None, []
        unsaid = f"{RESTREAMER} does not say whether an event is live ({why})"
        # streamer's TEST may be the strih's program, whatever the box facts say of OBS's scene
        if self.boxes["dev_scene"] != "clip" or self.stream_app == streamer.APP:
            return Step(step, False, [f"{unsaid} and the test scene carries the program's sound: {no}"]), []
        return None, [f"note: {unsaid}; the test scene carries no sound of the program"]

    def _scene_run(self, do: str, abort: threading.Event | None = None) -> Result:
        """obs_scene.py: DO `take` (the test scene on program, the one found kept in its file) or `restore`."""
        cmd = [sys.executable, str(OBS_SCENE), do, "--venue", self.venue, "--state", self.scene_state, "--of", self.stream_app]
        return self.ports.run(cmd, dict(os.environ, RIG_MEDIABOX_SCRIPTS=str(self.scripts)), SCENE_TIMEOUT_S, abort=abort)

    def _take_scene(self, step: str = "grade") -> tuple:
        """-> (lines for STEP, None), or ([], its Step, an error): the test's stream never carries the scene an operator
        left on program."""
        no = f"the {step} did not start"
        self.scene_state = os.path.join(self.work, "obs-scene.json")
        try:
            r = self._scene_run("take", abort=self.abort)
        except subprocess.TimeoutExpired:
            return [], Step(step, False, [f"{self.obs_name}: the test scene was not on program in {SCENE_TIMEOUT_S} s: {no}"])
        if r.rc != 0:
            return [], Step(step, False, [f"{self.obs_name}: the test scene is not on program (rc {r.rc}): {no}"]
                            + _tail(r.out + r.err))
        said = [f"{self.obs_name}: {ln}" for ln in _tail(r.out)]
        if not os.path.exists(self.scene_state):  # the test scene was on already
            self.scene_left = said
            return [], None
        return said, None

    def _restore_scene(self) -> tuple:
        """The program and the preview found before the test go back, after OBS's outputs were checked and while the
        lease is held. obs_scene.py leaves what somebody else did meanwhile; with the lease lost OBS is the new
        holder's (camera-box's E2E uses the same test scene): only named."""
        was = obs_scene.load_state(self.scene_state)
        if was is None:  # the take refused, found the test scene on already or never ran: nothing was changed
            return True, self.scene_left
        before = f"'{was['program']}' was on program before the test"
        if self.abort.is_set():
            return False, [f"FAIL: {self.obs_name}: the scene is not put back: the lease is no longer this run's; {before}"]
        try:
            r = self._scene_run("restore", abort=self.abort)
        except LeaseLost:
            return False, [f"FAIL: {self.obs_name}: the lease was lost while the scene was put back: check it; {before}"]
        except subprocess.TimeoutExpired:
            return False, [f"FAIL: {self.obs_name}: the scene was not put back in {SCENE_TIMEOUT_S} s: {before}"]
        if r.rc == 0:
            return True, [f"{self.obs_name}: {ln}" for ln in _tail(r.out)]
        if r.rc == 1 and r.out.strip():
            return False, [f"FAIL: {self.obs_name}: {ln}" for ln in _tail(r.out)]
        return False, [f"FAIL: {self.obs_name}: the scene could not be put back (rc {r.rc}): {before}"] + _tail(r.out + r.err)

    def grade(self) -> tuple:
        """-> (Step, error): error = the stream PC in use before it, the test scene not on program, the grade refused
        or gave no result."""
        step, notes = self._stream_pc_free("grade")
        if step is not None:
            return step, True
        scene, step = self._take_scene()
        if step is not None:
            return step, True
        if self._event_live()[0] is True:  # the take may wait for a transition: asked once more before the stream
            return Step("grade", False, [EVENT_IS_LIVE + "the grade did not start"]), True
        self.obs_was_off = True  # from here on the clean-up checks OBS; grade_left_on until the grade ends by itself
        result = os.path.join(self.work, "links-check.json")
        cmd = [sys.executable, str(LINKS_CHECK), "--venue", self.venue, "--minutes", str(self.minutes), "--drive",
               "--out", result, "--of", self.stream_app] + (["--intercom-off", self.test_camera] if self.test_camera else [])
        limit = self.minutes * 60 + GRADE_EXTRA_S
        watch = GradeWatch(self.abort, self._event_live, self.event_every)
        try:
            r = self.ports.run(cmd, dict(os.environ, RIG_MEDIABOX_SCRIPTS=str(self.scripts)), limit, abort=watch)
        except LeaseLost:
            if not watch.live:
                raise
            return Step("grade", False, [f"{RESTREAMER}: an event went live during the grade: the grade was stopped"]), True
        except subprocess.TimeoutExpired:
            return Step("grade", False, [f"the grade did not end in {limit} s"]), True
        try:
            with open(result, encoding="utf-8") as f:
                data = json.load(f)
        except (OSError, ValueError):
            data = None
        stops = [f"FAIL: {x}" for x in _STOP_FAILED.findall(r.err)]
        rest = _tail(_STOP_FAILED.sub("", r.out + r.err))
        if r.rc == 2:  # refused (OBS came on since the read above) or a usage error: it started nothing
            self.grade_refused = True
            return Step("grade", False, ["the grade refused to run:"] + rest), True
        # With a result it ended by itself, so its `finally` ran and stopped what it started, unless a stop there
        # failed or a signal killed it (a negative rc: no `finally`). Without a result it may have died after OBS
        # acted on a Start whose answer never came (the output on, not in its `started`): the check runs right
        # after the grade, so an output on then is the run's own (review 3 of PR #296).
        no_result = r.rc not in (0, 1) or not isinstance(data, dict) or not isinstance(data.get("fails"), list)
        self.grade_left_on = bool(stops) or r.rc < 0 or no_result
        if no_result:
            return Step("grade", False, [f"the grade ended without a result (rc {r.rc}):"] + stops + rest), True
        summary = [ln for ln in r.out.splitlines() if ln.startswith("RIG CHECK")]
        lines = (summary + stops + [f"FAIL: {x}" for x in data["fails"]] + scene + notes
                 + [f"note: {x}" for x in data.get("notes") or []])
        return Step("grade", r.rc == 0 and not data["fails"] and not stops, lines), False

    def _stop_load(self) -> tuple:
        try:
            r = self.ports.run(self._with_logins(["bash", str(LOAD_SH), "stop", self.work]), self._load_env(),
                               STOP_TIMEOUT_S)
        except subprocess.TimeoutExpired:
            return False, [f"the load's stop did not end in {STOP_TIMEOUT_S} s"]
        if r.rc != 0:
            return False, _tail(r.out, 40) + [f"the load's stop failed (rc {r.rc})"] + _tail(r.err)
        return True, _tail(r.out, 40)

    def _obs(self) -> tuple:
        """The stream PC's stream and recording right after a grade that started on OBS read off, before the load's
        stop (it may take minutes: time enough for an operator to start the event's stream), under the lease. A grade
        that refused (exit 2) started nothing, so OBS is left alone. With the lease lost OBS is only read (an output
        on may be the new holder's). An output is stopped only when the grade may have left it on (grade_left_on);
        after a grade that ended by itself OBS is only read, until both are off (a recording closes its file first):
        an output still on is somebody else's, a FAIL line, never stopped."""
        if self.grade_refused:
            return True, [f"{self.obs_name}: not touched: the grade refused (exit 2), so it started nothing"]
        how = LEASE_LOST if self.abort.is_set() else STOP if self.grade_left_on else READ
        try:
            r = self._obs_run(STOP if how == STOP else READ)
        except subprocess.TimeoutExpired:
            return False, [f"FAIL: {self.obs_name} did not answer in {OBS_TIMEOUT_S} s: the stream and the recording "
                           "may still be on"]
        found = obs_outputs.parse(r.out) if r.rc in (0, 1) else None
        if found is None:
            return False, ([f"FAIL: {self.obs_name} could not be read (rc {r.rc}): the stream and the recording may "
                            "still be on"] + _tail(r.out + r.err))
        return obs_lines(found, how)

    def _release(self) -> tuple:
        how = "" if self.lease_held else " (its acquire was interrupted)"
        try:
            r = self.lease.release()
        except subprocess.TimeoutExpired:
            return False, [f"the lease's release did not end in {LEASE_TIMEOUT_S} s"]
        if r.rc != 0:
            return False, [f"the lease of {self.lease.group} was not released (rc {r.rc})"] + _tail(r.out + r.err)
        return True, [f"the lease of {self.lease.group} released{how}"]

    def _clean_parts(self) -> list:
        parts = []
        if self.obs_was_off:  # right after the grade, before the load's stop, while the lease is held and beaten
            parts.append((f"{self.obs_name} check", self._obs))
        if self.scene_state:
            parts.append((f"{self.obs_name} scene", self._restore_scene))
        if self.load_tried:
            parts.append(("the load's stop", self._stop_load))
        if self.beater is not None:
            parts.append(("the lease's beat", lambda: (self.beater.stop(), (True, []))[1]))
        if self.lease is not None:
            parts.append(("the lease's release", self._release))
        return parts

    def clean_up(self) -> Step | None:
        """Every part runs even when another fails; a part's own failure is a named line."""
        lines, ok = [], True
        for what, part in self._clean_parts():
            try:
                good, said = part()
            except Exception as exc:  # noqa: BLE001 - one part's failure never skips the next (the lease)
                traceback.print_exc()
                good, said = False, [f"{what} failed: {type(exc).__name__}: {exc}"]
            ok = ok and good
            lines += said
        if self.beater is not None and self.beater.lost:
            ok = False
            lines.append(self.beater.lost)
        return Step("clean-up", ok, lines or ["nothing was started: no lease, no load"])

    # -- the run -------------------------------------------------------------------------------------------
    def steps(self) -> None:
        """Every step in order; a failing one raises Failed."""
        self.need(self.prepare(), error=True)
        mode = self.mode()
        if mode is not None and not mode.ok:
            raise Failed(mode, error=False)
        self._take_lease(Lease(self.ports, self.id, self.venue, self.facts["lease"], self.minutes * 60 + HOLD_EXTRA_S,
                               f"dcontroller rig test of {self.venue}, {self.minutes} min under the event's load (#259)"))
        self._ready()
        self._loaded()
        step, error = self.grade()
        self.need(step, error=error)

    def _ready(self) -> Step:
        """The step `readiness`: an item not ready fails the test, which goes on."""
        ready = self._judged_ready(readiness(self.ports, self.url, self.abort, self.address, self.test_camera, self._far()))
        self.screens = ready.screens
        if ready.unready:
            self.unready = ready.unready
            return self.add(ready)
        self.need(ready)
        return ready

    def _judged_ready(self, ready: Step) -> Step:
        """What this kind of run makes of a readiness that was read: here every item has to be ready."""
        return ready

    def _unshaded_ok(self) -> tuple:
        """The cameras on which no shading step is no fault when the camera itself is the reason."""
        return tuple(self.dark)

    def _loaded(self) -> None:
        """The step `load`: no camera ready for it fails the test, which goes on."""
        step, error = self.load()
        self.unready += step.unready
        self.add(step) if step.unready else self.need(step, error=error)

    def _take_lease(self, lease: Lease) -> None:
        self.lease = lease
        step = lease.acquire()
        if self.lease.refused:
            self.lease = None  # held by another holder: nothing to release (a timed-out join may have written ours)
        self.lease_held = step.ok
        self.need(step, error=True)
        self.beater = Beater(self.lease, self.abort, self.beat_every)
        self.beater.start()

    def run(self) -> dict:
        global _CLEANING
        _reset_stop()
        failed = error = False
        try:
            try:
                self.work = tempfile.mkdtemp(prefix=f"rig-test-{self.id}-")
                self.steps()
            except Failed as f:
                failed, error = True, f.error
            except LeaseLost:
                failed = error = True
                self.add(Step("lease lost", False, [self.beater.lost if self.beater and self.beater.lost
                                                    else "the lease was lost", "the step running was stopped"]))
            except Stopped:
                failed = error = True
                self.add(Step("stopped", False, [f"the runner was stopped at {store.utc(self.ports.now())}"]))
            except Exception as exc:  # noqa: BLE001 - a bug is a named line of the report, its traceback on stderr
                traceback.print_exc()
                failed = error = True
                self.add(Step("internal", False, [f"{type(exc).__name__}: {exc}"]))
        except Stopped:  # the first stop, landed inside one of the handlers above: a second one is only a line
            failed = error = True
            self.add(Step("stopped", False, [f"the runner was stopped at {store.utc(self.ports.now())}"]))
        finally:
            _CLEANING = True  # before the call: no stop may land between here and the clean-up
            cleaned = self.finish()
        failed = failed or bool(self.unready) or not cleaned
        error = error or bool(self.beater is not None and self.beater.lost)
        self.report["verdict"] = "error" if error else "fail" if failed else "pass"
        self.report["ended"] = store.utc(self.ports.now())
        self.keep()
        return self.report

    def finish(self) -> bool:
        """The end of every run: the rig put back, when it is not yet. A stop no longer interrupts from here."""
        global _CLEANING
        _CLEANING = True
        return self.put_back()

    def put_back(self) -> bool:
        """The clean-up and the load totals, once a run; True when both are fine. Nothing here raises: a bug is a named
        line."""
        if self.is_back is None:
            self.is_back = False  # a part of it that a stop ended is never run again
            self.is_back = self._way_back()
        return self.is_back

    def _way_back(self) -> bool:
        try:
            watched = self._watched() if self.load_started else ([], [])  # before the clean-up stops the load
            ran = self.ports.monotonic() - self.load_since if self.load_started else 0
            cleaned = self.clean_up()
            ok = cleaned is None or self.add(cleaned).ok
            if self.load_started:
                monitors, phones = planned_load(self.load_started)
                try:
                    text = Path(self.work, "e2e-load.txt").read_text(encoding="utf-8")
                except OSError as exc:
                    text = ""
                    print(f"rig-test: no load totals: {exc}", file=sys.stderr)
                ok = self.add(load_totals(text, monitors, phones, watched, ran, self._unshaded_ok())).ok and ok
            return ok
        except Exception as exc:  # noqa: BLE001 - the report still gets its verdict
            traceback.print_exc()
            self.add(Step("internal", False, [f"the clean-up: {type(exc).__name__}: {exc}"]))
            return False
        finally:
            if self.work:
                shutil.rmtree(self.work, ignore_errors=True)


class RigCheck(RigTest):
    """The test's sibling without load (#259 step 4): it reads the venue and changes nothing, so it takes no lease and
    has no clean-up. Every step runs, so one report names every fault."""

    kind = "check"

    def prepare(self) -> Step:
        try:
            self.scripts = self.ports.artifact("mediabox-helpers") / "scripts"
            self.boxes = box_facts(self.scripts, self.venue)
            self.declared = rig_check.declared(self.scripts, self.boxes)
        except (rig_artifacts.ArtifactError, KeyError) as exc:
            return Step("prepare", False, [f"a pinned input is missing: {exc}"])
        except (OSError, ValueError) as exc:
            return Step("prepare", False, [str(exc)])
        b, no_websocket = self.boxes, self._websocket_missing()
        return Step("prepare", not no_websocket, no_websocket + [
            TOOLS_ARE,
            f"mediabox helpers: {self.scripts}",
            f"{self.venue}: cameras {' '.join(b['cameras'])}, strih {b['strih']}, stream {b['stream']}"])

    def _obs_boxes(self, sides: tuple = obs_inputs.SIDES) -> dict:
        """obs_inputs.py's answer for SIDES; one that gave none is the error of each."""
        cmd = [sys.executable, str(OBS_INPUTS), "--venue", self.venue]
        if sides != obs_inputs.SIDES:
            cmd += [x for side in sides for x in ("--side", side)]
        try:
            r = self.ports.run(cmd, dict(os.environ, RIG_MEDIABOX_SCRIPTS=str(self.scripts)), INPUTS_TIMEOUT_S)
        except subprocess.TimeoutExpired:
            why = f"no answer in {INPUTS_TIMEOUT_S} s"
        else:
            found = obs_inputs.parse(r.out, sides) if r.rc == 0 else None
            if found is not None:
                return found
            why = " / ".join([f"rc {r.rc}"] + _tail(r.err, 1))
        return {side: {"error": why} for side in sides}

    def _boxes(self, strih: dict) -> dict:
        """What cuts on both boxes: OBS, or on the strih vswitcher in its place, by STRIH, its side of the newest read
        (dcontroller#329)."""
        if strih.get("app") != vswitcher.APP:
            return self._obs_boxes()
        try:
            of = vswitcher.inputs(rig_links_check._get, self.boxes["strih"])
        except (ValueError, TypeError, AttributeError) as exc:
            of = {"app": vswitcher.APP, "error": f"{type(exc).__name__}: {exc}"}
        return {"strih": of, **self._obs_boxes(("stream",))}

    def _shading(self) -> tuple:
        url = f"http://{self.boxes['strih']}:{rig_check.SHADING_PORT}/api/status"
        try:
            return self.ports.http_json(url, READ_TIMEOUT_S), ""
        except (OSError, http.client.HTTPException, ValueError) as exc:
            return None, f"{type(exc).__name__}: {exc}"

    def _two_reads(self) -> tuple:
        first = rig_links_check.snapshot(self.boxes, None)
        self.ports.sleep(CHECK_WINDOW_S)
        last = rig_links_check.snapshot(self.boxes, None)
        return first, last, self._boxes(last["strih"])

    def _strih_inputs(self, first: dict, last: dict, obs: dict) -> tuple:
        of = obs, self.boxes["cameras"], self.declared
        wrong = rig_check.wrong_inputs(*of)
        if wrong is not None:
            self.report["wrong_inputs"] = wrong
        return rig_check.strih_inputs(first, last, *of)

    def _judged(self):
        """(step, its judgement) in order; a judgement that raises is that step's own fault, the rest still run."""
        cams = self.boxes["cameras"]
        first, last, obs = self._two_reads()
        yield "versions", lambda: rig_check.versions(last, cams, *rig_links_check.pins())
        yield "cameras", lambda: rig_check.cameras(first, last, cams, self.facts["camera_input"], self._filmed())
        yield "strih inputs", lambda: self._strih_inputs(first, last, obs["strih"])
        yield "OBS", lambda: rig_check.outputs(obs, *self._event_live(), test=self.test_camera is not None)
        yield "intercom", lambda: rig_check.intercom(last, self.declared["intercom"], self.test_camera)
        yield "shading relays", lambda: rig_check.relays(*self._shading(), cams, self.test_camera)

    def steps(self) -> None:
        self.need(self.prepare(), error=True)
        done = [s for s in [self.mode()] if s]
        done.append(self.add(readiness(self.ports, self.url, address=self.address, test_camera=self.test_camera, far=self._far())))
        for name, judge in self._judged():
            try:
                ok, lines = judge()
            except Exception as exc:  # noqa: BLE001 - a box's answer of an unknown shape hides no other step
                traceback.print_exc()
                ok, lines = False, [f"FAIL: not read: {type(exc).__name__}: {exc}"]
            done.append(self.add(Step(name, ok, lines)))
        failed = [s for s in done if not s.ok]
        if failed:
            raise Failed(failed[0], error=False)

    def clean_up(self) -> Step | None:
        return None


class RigCameras(RigCheck):
    """The strih's JPEG XS inputs back on their declared cameras (#259 step 4, slice 2): the one run beside the test that
    changes something, so it holds the strih's lease while it does."""

    kind = "cameras"
    asked = ()      # what the operator confirmed: a report's `wrong_inputs` (store.asked_inputs)
    unsure = False  # the writes began and did not say where each input is

    def prepare(self) -> Step:
        step = super().prepare()
        if step.ok:
            try:
                self.targets = rig_check.to_put_back(self.boxes, self.declared)
            except ValueError as exc:
                return Step("prepare", False, [str(exc)])
        return step

    def _free(self) -> Step:
        busy = self._stream_pc_busy()
        return Step("stream PC", not busy, [f"{x}: nothing is changed" for x in busy] or [
            "stream off, recording off, no event is live"])

    def _put_back(self) -> tuple:
        """-> (Step, error): error = nothing was changed."""
        asked = rig_check.as_asked(self.asked, self.targets, self.declared["addresses"])
        cmd = [sys.executable, str(OBS_CAMERAS), "--venue", self.venue, "--declared", json.dumps(self.targets), "--asked",
               json.dumps(asked), "--restreamer", self._restreamer_url()]
        self.unsure = True
        try:
            r = self.ports.run(cmd, dict(os.environ, RIG_MEDIABOX_SCRIPTS=str(self.scripts)), PUT_TIMEOUT_S, abort=self.abort)
        except subprocess.TimeoutExpired:
            return Step("put back", False, [f"{rig_check.STRIH}: no answer in {PUT_TIMEOUT_S} s"]), False
        if r.rc == 2:
            self.unsure = False
            return Step("put back", False, _tail(r.err, 1)), True
        found = obs_cameras.parse(r.out) if r.rc in (0, 1) else None
        if found is None or set(found["inputs"]) != set(self.targets):
            return Step("put back", False, [f"the writes ended without a result (rc {r.rc})"] + _tail(r.err)), False
        ok, lines, self.report["wrong_inputs"] = rig_check.put_back(
            found["inputs"], self.targets, self.declared["addresses"], found["error"])
        self.unsure = False
        return Step("put back", ok, lines), False

    def _where(self) -> tuple:
        """Which camera each input is on now, after writes that did not say it. Only reads."""
        obs = self._obs_boxes()["strih"]
        if "error" in obs:
            return False, [f"FAIL: {rig_check.STRIH}: which camera each input is on: not read ({obs['error']})"]
        now = {name: {"before": on, "after": on, "problem": None} for name in self.targets
               for on in [obs["jxs"].get(name)]}
        ok, lines, self.report["wrong_inputs"] = rig_check.put_back(now, self.targets, self.declared["addresses"])
        return ok, lines

    def _clean_parts(self) -> list:
        return ([("the strih's inputs", self._where)] if self.unsure else []) + super()._clean_parts()

    def steps(self) -> None:
        self.need(self.prepare(), error=True)
        strih = self.boxes["strih_name"]
        self._take_lease(Lease(self.ports, self.id, self.venue, strih, CAMERAS_HOLD_S,
                               f"dcontroller puts the cameras of {strih} back on their inputs (#259)", "rig-cameras"))
        self.need(self._free(), error=True)
        step, error = self._put_back()
        self.need(step, error=error)
        self.ports.sleep(SETTLE_S)
        first, last, obs = self._two_reads()
        ok, lines = self._strih_inputs(first, last, obs["strih"])
        self.need(Step("strih inputs", ok, lines))

    def clean_up(self) -> Step | None:
        return RigTest.clean_up(self)


RUNS = {run.kind: run for run in (RigTest, RigCheck, RigCameras)}


def run_of(kind: str) -> type:
    if kind == "release":
        import rig_release  # it stands on this module
        return rig_release.RigRelease
    return RUNS[kind]


def summary(report: dict, out: str) -> str:
    how_long = f"{report['minutes']} min" if report["kind"] == "test" else report["kind"]
    rows = [f"RIG {report['kind'].upper()} {report['id']}: {str(report.get('verdict')).upper()} ({report['venue']}, "
            f"{how_long})"]
    for s in report["steps"]:
        rows.append(f"  {s['step']:<12} {'ok' if s['ok'] else 'FAIL'}")
        rows += [f"      {ln}" for ln in s["lines"] if not s["ok"] or str(ln).startswith(NOT_JUDGED)]
    rows.append(f"report: {out}")
    return "\n".join(rows)


def _refused(a, now: datetime, why: str, write: bool = True) -> int:
    """A refusal before any step: one stderr line; when the rig server named the run (--id and --out), also its
    report, so the page shows why instead of a runner that never finished. WRITE False: the report is another
    runner's (it holds its lock), never touched."""
    print(f"rig-test: refused: {why}", file=sys.stderr)
    if write and a.out and a.id and store.ID.fullmatch(a.id):
        report = {"id": a.id, "venue": a.venue, "kind": a.kind, "minutes": a.minutes, "started": store.utc(now),
                  "ended": store.utc(now), "verdict": "error",
                  "steps": [{"step": "refused", "ok": False, "lines": [why]}]}
        try:
            store.rlsc.write_json(a.out, report)
        except OSError as exc:
            print(f"rig-test: the report {a.out} could not be written: {exc}", file=sys.stderr)
    return 2


def main(argv=None, ports: Ports | None = None) -> int:
    p = argparse.ArgumentParser(description="dcontroller#259: the on-demand rig test of a venue")
    p.add_argument("--venue", required=True)
    p.add_argument("--kind", choices=list(store.KINDS), default="test")
    p.add_argument("--minutes", type=int, default=10, help="how long a test grades under load; no other kind has any")
    p.add_argument("--inputs", help="what `cameras` puts back: a report's wrong_inputs (JSON)")
    p.add_argument("--youtube", action="store_true", help="a release test that goes to YouTube's test stream too")
    p.add_argument("--readiness-url")
    p.add_argument("--out", help="the report file (default <$RIG_TEST_DIR or /var/lib/rig-test>/<id>.json)")
    p.add_argument("--id", help="the run's id (the rig server names it; default: a new one)")
    a = p.parse_args(argv)
    if a.kind != "test":
        a.minutes = 0
    _reset_stop()
    ports = ports or Ports()
    now = ports.now()
    try:
        venues = store.load_venues()
    except store.StoreError as exc:
        return _refused(a, now, str(exc))
    if a.venue not in venues:
        return _refused(a, now, f"unknown venue '{a.venue}' (known: {', '.join(venues) or 'none'})")
    if a.kind == "release" and (why := store.no_release(a.venue, venues[a.venue])):
        return _refused(a, now, why)
    if a.youtube and a.kind != "release":
        return _refused(a, now, "only a release test goes to YouTube")
    if a.kind == "test" and a.minutes not in MINUTES:
        return _refused(a, now, f"--minutes must be {MINUTES.start}..{MINUTES.stop - 1}")
    asked = None
    if a.kind == "cameras":
        try:
            asked = store.asked_inputs(json.loads(a.inputs or "null"))
        except ValueError:
            pass  # airuleset:script-ok said right below: no list
        if asked is None:
            return _refused(a, now, "--inputs must list the inputs to put back (a check's wrong_inputs)")
    run_id = a.id or store.new_id(a.venue, now)
    if not store.ID.fullmatch(run_id):
        return _refused(a, now, f"bad id '{run_id}'")
    try:
        if not a.out:
            store.ensure_dir(store.report_dir())
        out = a.out or store.report_path(store.report_dir(), run_id)
    except store.StoreError as exc:
        return _refused(a, now, str(exc))
    test = run_of(a.kind)(ports, run_id, a.venue, a.minutes, venues[a.venue], out, a.readiness_url)
    if asked is not None:
        test.asked = asked
    if a.youtube:
        test.youtube = test.report["youtube"] = True
    with contextlib.ExitStack() as held:
        try:
            held.enter_context(store.runner_lock(out))
            test.save()
        except store.StoreError as exc:  # only the lock refuses so: another runner writes that report
            return _refused(a, now, str(exc), write=False)
        except OSError as exc:
            return _refused(a, now, f"the report {out} cannot be written: {exc}")
        except Stopped:
            return _refused(a, now, "stopped before the test began")
        try:
            report = test.run()
        except Stopped:  # landed before run() took over (nothing started yet): the report still says so
            return _refused(a, now, "stopped before the test began")
    print(summary(report, out))
    return EXIT[report["verdict"]]


def cli() -> int:
    install_stop_handlers()
    try:
        return main()
    except Stopped:
        print("rig-test: stopped before the test began", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(cli())
