#!/usr/bin/env python3
"""dcontroller#259 step 3 -- the rig test's routes on the rig server (rig-lease-server.py, :8890). dcontroller's
page starts a venue's rig test and reads its reports through these (design: #259 comment "Design: the on-demand
rig test"):

  POST /rig-test/start  {venue, minutes}, {venue, kind: "check"}, {venue, kind: "release"[, youtube: true]} or
                        {venue, kind: "cameras", inputs}  with `Authorization: Bearer <token>`
       202 {id}       the runner (bin/rig-test of the server's own release) runs as the transient user unit
                      `rig-test-<id>` (`systemd-run --user --collect`); its report is `<report dir>/<id>.json`
       400 {error}    no JSON object, a venue rig/facts/venues.toml does not name, a kind other than "test" (the
                      default), "check", "cameras" and "release", a test's minutes not a whole 1..30, another kind with
                      minutes: a rig server from before the checks reads a start with minutes as a test, so they never
                      carry them (a release test's length follows from its cuts); "release" at a venue that has none;
                      `youtube` (it goes to YouTube's test stream too) no true or false, or with another kind than "release";
                      "cameras" without `inputs`, the `wrong_inputs` of a report as the operator confirmed them
       401 {error}    no or a wrong bearer token, or no usable token file (every start is refused then)
       409 {error}    a run of that venue, whatever its kind, goes on; a release test that has put the rig back and only
                      decodes is in the way of another release test alone
       503 {error}    the report dir cannot be used, or the unit could not be started
  GET /rig-test.json  {running: [{id, venue, kind, minutes, started}], runs: [report, ...],
                       leases: {venue: {holders: [holder, ...], next: [plan, ...]}}}
       `kind` = "test", "check", "cameras" or "release" (a report without it is a test); `minutes` of all but a test is 0, a check's `pass` says
       nothing about the rig under load.
       `runs` = the last RUNS reports of each kind, newest first, a running test's partial one included; a report whose
       runner ended without finishing it is finished by the server: `verdict: "error"`, `ended`, and a step
       `runner` naming that (and, when it held the lease, that its clean-up did not run or did not finish).
       `leases` = who holds each venue of rig/facts/venues.toml now (its `lease` there), the earliest first, no
       holder = the venue is free. A holder is {repo, run_id, job, reason, acquired_at, expected_release_at,
       declared_hold_s, overdue, stale, resources}: text or null; `declared_hold_s` a whole number, null = it gave no
       end (its `expected_release_at` moves on with every beat); `overdue` (past that time) and `stale` (it no longer
       beats, anybody may take the lease) the lease's own words; `resources` the venue's resources it holds (a
       holder of the whole rig holds them all). `next` = who comes next there, the earliest first: the bookings that say
       their hours and are not in use (rig_lease_booking.plan), {repo, reason, from, until, resources}. When the lease
       cannot be read,
       `leases_error` (words) stands in place of `leases`: never an empty list, which would read as free.

The token file is `--rig-test-token-file` of the server (default $RIG_TEST_TOKEN_FILE or
~/.secrets/rig-test-token): a regular file of this account with no group/other bits, read per request
(rig_lease_write.read_token), never printed. A test runs while its report has no `ended` and its runner holds the
report's lock (rig_test_store.runner_lock; a run by hand too) or its unit is active; the server writes the report's
first version BEFORE it starts the unit, under the routes' lock, so a second start sees it at once.
"""
from __future__ import annotations

import json
import os
import subprocess
import sys
import threading
from dataclasses import dataclass, field
from datetime import datetime, timezone
from pathlib import Path
from typing import Callable

HERE = Path(os.path.realpath(__file__)).parent
RELEASE = HERE.parent
sys.path.insert(0, str(RELEASE / "bin"))
import rig_lease_booking as rlb  # noqa: E402
import rig_lease_resources as rlr  # noqa: E402
import rig_lease_state as rls  # noqa: E402
import rig_lease_write as rlw  # noqa: E402
import rig_serve_files as rsf  # noqa: E402
import rig_test_store as store  # noqa: E402
from release import decode, live_lock  # noqa: E402

START_PATH = "/rig-test/start"
LIST_PATH = "/rig-test.json"
MAX_BODY = 8192  # a camera put-back lists its inputs
MINUTES = range(1, 31)
RUNS = 20
UNIT_PREFIX = "rig-test-"
# what a runner that died with the rig held may have left there
LEFT = {"test": "the event load may still run, the stream PC's OBS may still stream and record and show the test scene",
        "cameras": "which camera each strih input is on is not known",
        "release": "the event load may still run, the strih and the stream PC may still record, with the test's codes over the "
                   "picture, neither may stand where it stood before, and after a test with YouTube the stream PC's OBS may "
                   "still stream to YouTube with the broadcast open"}
HOLDER_WORDS = ("repo", "run_id", "job", "reason", "acquired_at", "expected_release_at")
SYSTEMCTL_TIMEOUT_S = 10
CHECK_MAX_S = 600  # a check's reads, a camera put-back's steps, each at their limit
# a release test: the rig's part, then both recordings copied, decoded and judged on dev1, and YouTube's video waited for
# and judged, each step past its own limit:
# rig_release.MAX_S (test_rig_release_259 checks it)
RELEASE_MAX_S = 7 * 3600
SETS_EVERY_S = 60
RUNNING_STATES = ("active", "activating", "deactivating", "reloading")
# the unit's stop timeout: the runner's clean-up after a stop (the running child's interruption, the load's stop,
# OBS's check, the lease), each part past its own limit: rig_test.STOP_S (test_rig_test_obs_259 checks it)
STOP_GRACE_S = 840
RELEASE_STOP_GRACE_S = 2400  # the same for a release test, which puts more back: rig_release.STOP_S


def default_token_file() -> str:
    return os.environ.get("RIG_TEST_TOKEN_FILE") or os.path.join(os.path.expanduser("~"), ".secrets",
                                                                 "rig-test-token")


def unit_name(run_id: str) -> str:
    return f"{UNIT_PREFIX}{run_id}"


def runner_command(run_id: str, venue: str, kind: str, minutes: int, out: str, env: dict,
                   inputs: list | None = None, youtube: bool = False) -> list:
    """The systemd-run line of one test: the runner of THIS release (realpath, never through `current`), the
    lease dir and the report dir the server uses passed on (a transient unit gets the user manager's
    environment, not the server's)."""
    lasts = {"test": minutes * 60 + 3600, "release": RELEASE_MAX_S}.get(kind, CHECK_MAX_S)
    grace = RELEASE_STOP_GRACE_S if kind == "release" else STOP_GRACE_S
    cmd = ["systemd-run", "--user", "--unit", unit_name(run_id), "--collect", "--quiet",
           "--property=KillMode=mixed", f"--property=TimeoutStopSec={grace}", f"--property=RuntimeMaxSec={lasts}",
           f"--description=dcontroller rig {kind} {run_id} ({venue}{f', {minutes} min' if kind == 'test' else ''}, #259)"]
    cmd += [f"--setenv={k}={v}" for k, v in sorted(env.items()) if v]
    return cmd + ["--", sys.executable, str(RELEASE / "bin" / "rig-test"), "--venue", venue,
                  *(["--minutes", str(minutes)] if kind == "test" else ["--kind", kind]),
                  *(["--inputs", json.dumps(inputs)] if inputs else []), *(["--youtube"] if youtube else []), "--id", run_id, "--out", out]


def spawn(cmd: list) -> None:
    """Start the unit; raises OSError with systemd-run's own words when it refuses."""
    try:
        r = subprocess.run(cmd, capture_output=True, text=True, timeout=SYSTEMCTL_TIMEOUT_S * 3)
    except subprocess.TimeoutExpired as exc:
        raise OSError(f"systemd-run did not answer in {exc.timeout} s") from exc
    if r.returncode != 0:
        raise OSError(f"systemd-run rc {r.returncode}: {(r.stderr or r.stdout).strip()[:300]}")


def unit_running(name: str) -> bool:
    """Whether the user unit runs now. A query that fails reads as running: a start is refused rather than run
    twice."""
    try:
        r = subprocess.run(["systemctl", "--user", "show", "--property=ActiveState", "--value", name],
                           capture_output=True, text=True, timeout=SYSTEMCTL_TIMEOUT_S)
    except (OSError, subprocess.TimeoutExpired) as exc:
        print(f"rig-test routes: systemctl could not tell whether {name} runs ({exc!r}): read as running",
              file=sys.stderr)
        return True
    if r.returncode != 0:
        print(f"rig-test routes: systemctl rc {r.returncode} for {name}: read as running", file=sys.stderr)
        return True
    return r.stdout.strip() in RUNNING_STATES


def _only_decodes(report: dict) -> bool:
    """A release test whose clean-up is done: the rig is back and its lease let go."""
    return store.kind_of(report) == "release" and any(
        isinstance(s, dict) and s.get("step") == "clean-up" for s in report.get("steps") or [])


def _holders_of(atoms: list, holders: list) -> list:
    """The HOLDERS (rig_lease_state.lease_view's) that hold any of ATOMS, each with those it holds."""
    out = []
    for h in holders:
        held = [a for a in atoms if h["resources"] is None or a in h["resources"]]
        if held:
            words = {k: h[k] if isinstance(h[k], str) else None for k in HOLDER_WORDS}
            out.append(dict(words, declared_hold_s=h["declared_hold_s"], overdue=h["overdue"] is True,
                            stale=h["stale"] is True, resources=held))
    return out


@dataclass
class Routes:
    """The two routes of one server. Everything outside the process (systemd, the clock) is a field, so a
    test gives its own."""

    report_dir: str
    token_file: str
    lease_dir: str  # the server's lockdir: whose venue it is, and the runner's
    stale_secs: int = rls.DEFAULT_STALE_SECS
    venues: Callable[[], dict] = store.load_venues
    spawn: Callable[[list], None] = spawn
    unit_running: Callable[[str], bool] = unit_running
    now: Callable[[], datetime] = lambda: datetime.now(timezone.utc)
    read_log: rsf.ReadLog = field(default_factory=lambda: rsf.ReadLog(
        lambda line: print(f"rig-test routes: {line}", file=sys.stderr)))
    # One start or one listing at a time: the window between a start's first report and its unit is never seen
    # as a dead runner (re-entrant: a start checks the running tests under it).
    lock: threading.RLock = field(default_factory=threading.RLock)
    sets_at: datetime | None = None  # when the sets of gone runners were last looked for

    # -- GET /rig-test.json -------------------------------------------------------------------------------
    def _view(self, report: dict) -> tuple:
        """-> (the report as listed, running?). A test runs while its report has no `ended` and its runner holds
        the report's lock (a run by hand too) or its unit is active. A report whose runner is gone is finished
        here once, as an error naming that: the next reads never ask systemd for it again."""
        if report.get("ended") is not None:
            return report, False
        run_id = str(report.get("id"))
        path = store.report_path(self.report_dir, run_id)
        if store.lock_held(path) or self.unit_running(unit_name(run_id)):
            return report, True
        # The runner writes its last version before it lets its lock go: read it again, it may have just ended.
        report = store.read_report(path) or report
        if report.get("ended") is not None:
            return report, False
        store.drop_dead_lock(path)
        steps = list(report.get("steps") or [])
        lines = [f"the runner ended without finishing its report (no lock, unit {unit_name(run_id)} not running)"]
        names = {s.get("step"): s.get("ok") for s in steps if isinstance(s, dict)}
        if names.get("lease") is True and "clean-up" not in names:  # killed with the rig held (a reboot, a SIGKILL)
            left = LEFT.get(store.kind_of(report), LEFT["test"])
            lines.append(f"its clean-up did not run or did not finish: {left}, and the lease stays held until its beat "
                         "is stale")
        lines += filter(None, [self._give_left(decode.root() / run_id)])
        dead = dict(report, ended=store.utc(self.now()), verdict="error",
                    steps=steps + [{"step": "runner", "ok": False, "lines": lines}])
        try:
            store.write_report(self.report_dir, dead)
        except store.StoreError as exc:
            print(f"rig-test routes: {exc}", file=sys.stderr)
        return dead, False

    def _give_left(self, folder: Path) -> str:
        """The sets that the release test of FOLDER, whose runner is gone, still held (docs/work-locks.md) given back: nobody
        else has their lease -> what to say, "" when it left none."""
        if not (folder / live_lock.KEPT).exists() or store.lock_held(str(folder)):
            return ""
        said = live_lock.give_left(folder / live_lock.KEPT, f"dcontroller rig server for {folder.name}")
        print(f"rig-test routes: {folder.name}: {said}", file=sys.stderr)
        return said

    def _sets_left(self) -> None:
        """What a gone runner still holds is tried again every SETS_EVERY_S: dcontroller, or this machine's network, was away."""
        now = self.now()
        if self.sets_at is None or (now - self.sets_at).total_seconds() >= SETS_EVERY_S:
            self.sets_at = now
            try:
                for kept in sorted(decode.root().glob(f"*/{live_lock.KEPT}")):
                    self._give_left(kept.parent)
            except OSError as exc:  # the reports are answered all the same
                self.read_log("the sets of gone runners", repr(exc))

    def listing(self) -> dict:
        running, runs, listed = [], [], dict.fromkeys(store.KINDS, 0)
        with self.lock:
            for report in store.read_reports(self.report_dir):
                kind = store.kind_of(report)
                shown = listed[kind] < RUNS  # each kind its own: a check is quick, many never push the tests out
                listed[kind] += 1
                if shown or report.get("ended") is None:
                    view, live = self._view(report)
                    if live:
                        running.append(dict({k: report.get(k) for k in ("id", "venue", "minutes", "started")}, kind=kind))
                    if shown:
                        runs.append(view)
            self._sets_left()
        return {"running": running, "runs": runs, **self._leases()}

    def _leases(self) -> dict:
        """`leases`, or `leases_error` when the venues, the resource table or the lockdir cannot be read: the
        reports are answered all the same, and nothing unread looks free."""
        try:
            table = rlr.load_table()
            holders = rls.lease_view(self.lease_dir, self.now(), self.stale_secs, table=table)["holders"]
            leases = {}
            for name, v in self.venues().items():
                atoms = rlr.resolve(rlr.split_names(v["lease"]), table)
                leases[name] = {"holders": _holders_of(atoms, holders), "next": rlb.plan(self.lease_dir, atoms, holders, self.now())}
        except Exception as exc:  # noqa: BLE001 - a broken lease file must not take the reports with it
            self.read_log("the venues' leases", repr(exc))
            return {"leases_error": "the rig server could not read the lease"}
        self.read_log("the venues' leases")
        return {"leases": leases}

    # -- POST /rig-test/start -----------------------------------------------------------------------------
    def start(self, auth_header: str | None, raw: bytes | None) -> rlw.Reply:
        """One start: the auth, the body, the running check, the report's first version, the unit. Never
        raises."""
        try:
            if not rlw.authorized(auth_header, self.token_file):
                return rlw.Reply(401, {"error": "unauthorized"})
            if raw is None:
                return rlw.Reply(400, {"error": f"the body must be a JSON object of at most {MAX_BODY} bytes"})
            body = rlw.parse_body(raw)
            venue, kind, minutes = self._validated(body)
            inputs = store.asked_inputs(body.get("inputs")) if kind == "cameras" else None
            if kind == "cameras" and inputs is None:
                return rlw.Reply(400, {"error": "inputs must list the inputs to put back"})
            youtube = body.get("youtube", False)
            if not isinstance(youtube, bool) or (youtube and kind != "release"):
                return rlw.Reply(400, {"error": "youtube must be true or false, and only a release test has it"})
            with self.lock:
                return self._start(venue, kind, minutes, inputs, youtube)
        except rlw.Reply as reply:
            if reply.payload.get("error") == "bad_json":
                return rlw.Reply(400, {"error": "the body is no JSON object"})
            return reply
        except Exception as exc:  # noqa: BLE001 - one route's bug is a 503 with its name, never a dropped connection
            print(f"rig-test routes: start raised {exc!r}", file=sys.stderr)
            return rlw.Reply(503, {"error": f"the start failed: {type(exc).__name__}"})

    def _validated(self, body: dict) -> tuple:
        try:
            venues = self.venues()
        except store.StoreError as exc:
            raise rlw.Reply(503, {"error": f"the venues cannot be read: {exc}"})
        venue = body.get("venue")
        if not isinstance(venue, str) or venue not in venues:
            raise rlw.Reply(400, {"error": f"venue must be one of: {', '.join(sorted(venues))}"})
        kind = body.get("kind", "test")
        if not isinstance(kind, str) or kind not in store.KINDS:
            raise rlw.Reply(400, {"error": f"kind must be one of: {', '.join(store.KINDS)}"})
        minutes = body.get("minutes")
        if kind != "test":
            if minutes is not None:
                what = {"check": "a check", "release": "a release test"}.get(kind, "putting the cameras back")
                raise rlw.Reply(400, {"error": f"{what} takes no minutes"})
            why = store.no_release(venue, venues[venue]) if kind == "release" else None
            if why:
                raise rlw.Reply(400, {"error": why})
            return venue, kind, 0
        if isinstance(minutes, bool) or not isinstance(minutes, int) or minutes not in MINUTES:
            raise rlw.Reply(400, {"error": f"minutes must be a whole number from {MINUTES.start} to "
                                           f"{MINUTES.stop - 1}"})
        return venue, kind, minutes

    def _start(self, venue: str, kind: str, minutes: int, inputs: list | None, youtube: bool = False) -> rlw.Reply:
        try:
            store.ensure_dir(self.report_dir)
        except store.StoreError as exc:
            return rlw.Reply(503, {"error": str(exc)})
        for report in store.read_reports(self.report_dir):
            in_the_way = report.get("venue") == venue and (kind == "release" or not _only_decodes(report))
            if in_the_way and self._view(report)[1]:
                return rlw.Reply(409, {"error": f"{store.KINDS[store.kind_of(report)]} of {venue} runs: {report.get('id')} since "
                                                f"{report.get('started')}"})
        now = self.now()
        run_id = store.new_id(venue, now)
        report = {"id": run_id, "venue": venue, "kind": kind, "minutes": minutes, "started": store.utc(now),
                  "ended": None, "verdict": None, "steps": [], **({"youtube": True} if youtube else {})}
        try:
            path = store.write_report(self.report_dir, report)
        except store.StoreError as exc:
            return rlw.Reply(503, {"error": str(exc)})
        env = {"RIG_LEASE_DIR": self.lease_dir, "RIG_TEST_DIR": self.report_dir}
        try:
            self.spawn(runner_command(run_id, venue, kind, minutes, path, env, inputs, youtube))
        except OSError as exc:
            report.update(ended=store.utc(self.now()), verdict="error",
                          steps=[{"step": "start", "ok": False, "lines": [f"the runner could not start: {exc}"]}])
            try:
                store.write_report(self.report_dir, report)
            except store.StoreError as exc2:
                print(f"rig-test routes: {exc2}", file=sys.stderr)
            return rlw.Reply(503, {"error": f"the runner could not start: {exc}"})
        return rlw.Reply(202, {"id": run_id}, note=f"rig {kind} {run_id} ({venue}, {minutes} min)")
