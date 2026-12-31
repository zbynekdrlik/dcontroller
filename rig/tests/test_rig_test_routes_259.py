"""dcontroller#259 step 3 -- the rig test's routes on the rig server: POST /rig-test/start and GET /rig-test.json,
through the REAL rig-lease-server ThreadingHTTPServer on an ephemeral port (http.client, never a mock of the
server). Only systemd is a stand-in: the spawn records the systemd-run line, the unit's state is a set."""
from __future__ import annotations

import http.client
import importlib.util
import json
import os
import pathlib
import secrets
import subprocess
import sys
import threading
import time
from datetime import datetime, timedelta, timezone

import pytest

ROOT = pathlib.Path(__file__).resolve().parents[2]
LEASE = ROOT / "rig" / "lease"
sys.path.insert(0, str(LEASE))
import rig_lease_booking as rlb  # noqa: E402
import rig_test_routes as rtr  # noqa: E402
import rig_test_store as store  # noqa: E402


def _server_module():
    spec = importlib.util.spec_from_file_location("rig_lease_server_259_test", LEASE / "rig-lease-server.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


srv_mod = _server_module()
TOKEN = secrets.token_hex(16)


class Systemd:
    """The units: `spawn` records each systemd-run line and marks its unit running; `running` is the set."""

    def __init__(self, fail=None):
        self.lines, self.running, self.fail = [], set(), fail

    def spawn(self, cmd):
        if self.fail:
            raise OSError(self.fail)
        self.lines.append(cmd)
        self.running.add(cmd[cmd.index("--unit") + 1])

    def unit_running(self, name):
        return name in self.running


class Server:
    def __init__(self, tmp, routes=True, token=TOKEN, mode=0o600, systemd=None, clock=None):
        self.report_dir, self.lease_dir = str(tmp / "reports"), str(tmp / "lock")
        token_file = tmp / "rig-test-token"
        token_file.write_text(token + "\n")
        token_file.chmod(mode)
        self.systemd = systemd or Systemd()
        self.clock = clock or [datetime(2026, 12, 19, 18, 0, tzinfo=timezone.utc)]
        self.routes = rtr.Routes(report_dir=self.report_dir, token_file=str(token_file), lease_dir=self.lease_dir,
                                 spawn=self.systemd.spawn, unit_running=self.systemd.unit_running,
                                 now=self._now) if routes else None
        self.server = srv_mod.make_server("127.0.0.1", 0, self.lease_dir, 5400, rig_test=self.routes)
        self.host, self.port = self.server.server_address
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)

    def _now(self):
        self.clock[0] += timedelta(seconds=1)
        return self.clock[0]

    def __enter__(self):
        self.thread.start()
        return self

    def __exit__(self, *exc):
        self.server.shutdown()
        self.server.server_close()
        self.thread.join(timeout=5)

    def request(self, method, path, body=None, token=TOKEN, raw=None):
        conn = http.client.HTTPConnection(self.host, self.port, timeout=10)
        headers = {"Content-Type": "application/json"}
        if token is not None:
            headers["Authorization"] = f"Bearer {token}"
        data = raw if raw is not None else (json.dumps(body).encode() if body is not None else None)
        try:
            conn.request(method, path, body=data, headers=headers)
            r = conn.getresponse()
            payload = r.read()
            return r.status, json.loads(payload) if payload else None
        finally:
            conn.close()

    def start(self, venue="pp", minutes=10, **kw):
        return self.request("POST", rtr.START_PATH, {"venue": venue, "minutes": minutes}, **kw)

    def listing(self):
        status, body = self.request("GET", rtr.LIST_PATH, token=None)
        assert status == 200, body
        return body

    def reports(self):
        return sorted(os.listdir(self.report_dir)) if os.path.isdir(self.report_dir) else []


WRONG = {"input": "JXS cam4 src", "was": {"camera": 7, "port": 7007, "sender": "10.77.9.64"},
         "from": "cam7, port 7007, cam4's sender", "to": "cam4, port 7004, cam4's sender"}


# --- the start -------------------------------------------------------------------------------------------

def test_a_start_writes_the_first_report_and_runs_the_runner_of_this_release(tmp_path):
    with Server(tmp_path) as s:
        status, body = s.start(minutes=12)
    assert status == 202 and set(body) == {"id"}
    run_id = body["id"]
    assert run_id.startswith("pp-20261219-1800") and store.ID.fullmatch(run_id)
    report = json.loads(pathlib.Path(s.report_dir, f"{run_id}.json").read_text())
    assert report == {"id": run_id, "venue": "pp", "kind": "test", "minutes": 12, "started": report["started"], "ended": None,
                      "verdict": None, "steps": []}
    [line] = s.systemd.lines
    assert line[:6] == ["systemd-run", "--user", "--unit", f"rig-test-{run_id}", "--collect", "--quiet"]
    assert "--property=KillMode=mixed" in line and f"--property=TimeoutStopSec={rtr.STOP_GRACE_S}" in line
    assert f"--setenv=RIG_LEASE_DIR={s.lease_dir}" in line and f"--setenv=RIG_TEST_DIR={s.report_dir}" in line
    runner = line[line.index("--") + 1:]
    assert runner == [sys.executable, str((ROOT / "rig" / "bin" / "rig-test").resolve()), "--venue", "pp",
                      "--minutes", "12", "--id", run_id, "--out", os.path.join(s.report_dir, f"{run_id}.json")]


def test_a_second_start_of_the_venue_is_refused_while_its_test_runs(tmp_path):
    with Server(tmp_path) as s:
        first = s.start()[1]["id"]
        status, body = s.start()
        assert status == 409 and body["error"].startswith(f"a rig test of pp runs: {first} since ")
        assert len(s.systemd.lines) == 1 and len(s.reports()) == 1
        # the runner wrote its end: the venue is free again
        path = pathlib.Path(s.report_dir, f"{first}.json")
        report = json.loads(path.read_text())
        report.update(ended="2026-12-19T18:15:00Z", verdict="pass")
        store.write_report(s.report_dir, report)
        s.systemd.running.clear()
        status, body = s.start()
        assert status == 202 and body["id"] != first


def test_a_runner_that_died_frees_the_venue_and_its_report_is_finished_once_as_an_error(tmp_path):
    with Server(tmp_path) as s:
        dead = s.start()[1]["id"]
        s.systemd.running.clear()  # the unit ended (killed, a reboot) and never finished its report
        listing = s.listing()
        assert listing["running"] == []
        [run] = listing["runs"]
        assert run["id"] == dead and run["verdict"] == "error" and run["ended"] is not None
        assert run["steps"][-1] == {"step": "runner", "ok": False, "lines": [
            f"the runner ended without finishing its report (no lock, unit rig-test-{dead} not running)"]}
        assert json.loads(pathlib.Path(s.report_dir, f"{dead}.json").read_text()) == run, "written back once"
        asked = []
        s.routes.unit_running = lambda name: asked.append(name) or False
        assert s.listing()["runs"] == [run] and asked == [], "a finished report never asks systemd again"
        assert s.start()[0] == 202


def test_a_runner_that_died_after_its_lease_names_the_clean_up_that_did_not_run(tmp_path):
    """dev1 rebooted or the runner was killed past its stop timeout: the load, OBS's stream and recording and the
    lease may be left on, and the report says so (#259 review: a killed grade stops nothing)."""
    with Server(tmp_path) as s:
        dead = s.start()[1]["id"]
        report = store.read_report(store.report_path(s.report_dir, dead))
        report["steps"] = [{"step": "prepare", "ok": True, "lines": []}, {"step": "lease", "ok": True, "lines": []},
                           {"step": "readiness", "ok": True, "lines": []}, {"step": "load", "ok": True, "lines": []}]
        store.write_report(s.report_dir, report)
        s.systemd.running.clear()
        [run] = s.listing()["runs"]
        assert run["steps"][-1] == {"step": "runner", "ok": False, "lines": [
            f"the runner ended without finishing its report (no lock, unit rig-test-{dead} not running)",
            "its clean-up did not run or did not finish: the event load may still run, the stream PC's OBS may "
            "still stream and record and show the test scene, and the lease stays held until its beat is stale"]}


def test_a_runner_that_ends_between_the_read_and_the_check_keeps_its_verdict(tmp_path):
    """The listing reads every report, then asks whether each unfinished one runs. A runner that writes its last
    version and lets its lock go in between must keep its verdict."""
    with Server(tmp_path) as s:
        run_id = s.start()[1]["id"]
        path = store.report_path(s.report_dir, run_id)

        def ended_meanwhile(name):
            report = json.loads(pathlib.Path(path).read_text())
            store.write_report(s.report_dir, dict(report, ended="2026-12-19T18:20:00Z", verdict="pass"))
            return False

        s.routes.unit_running = ended_meanwhile
        [run] = s.listing()["runs"]
    assert run["verdict"] == "pass" and run["ended"] == "2026-12-19T18:20:00Z"
    assert json.loads(pathlib.Path(path).read_text())["verdict"] == "pass"


def test_a_lock_left_by_a_killed_runner_goes_with_its_report(tmp_path):
    with Server(tmp_path) as s:
        run_id = s.start()[1]["id"]
        path = store.report_path(s.report_dir, run_id)
        pathlib.Path(path + ".lock").write_text("")  # a runner killed with SIGKILL leaves its lock file
        s.systemd.running.clear()
        [run] = s.listing()["runs"]
    assert run["verdict"] == "error" and not os.path.exists(path + ".lock")


def test_a_run_by_hand_holds_its_lock_and_counts_as_running(tmp_path):
    """A runner started from the command line has no unit: its report's lock says it runs (the 409 and the
    listing), and once it let go, its report is its own."""
    with Server(tmp_path) as s:
        store.ensure_dir(s.report_dir)
        path = store.report_path(s.report_dir, "pp-by-hand")
        report = {"id": "pp-by-hand", "venue": "pp", "minutes": 5, "started": "2026-12-19T17:00:00Z", "ended": None,
                  "verdict": None, "steps": []}
        with store.runner_lock(path):
            store.write_report(s.report_dir, report)
            status, body = s.start()
            assert status == 409 and "pp-by-hand" in body["error"]
            assert s.listing()["running"] == [{"id": "pp-by-hand", "venue": "pp", "kind": "test", "minutes": 5,
                                               "started": "2026-12-19T17:00:00Z"}]
            store.write_report(s.report_dir, dict(report, ended="2026-12-19T17:08:00Z", verdict="pass"))
        assert not os.path.exists(path + ".lock")
        assert s.listing()["running"] == []
        assert s.start()[0] == 202


@pytest.mark.parametrize("kw", [{"token": None}, {"token": "wrong"}])
def test_a_start_without_the_token_is_401_and_starts_nothing(tmp_path, kw):
    with Server(tmp_path) as s:
        status, body = s.start(**kw)
    assert status == 401 and body == {"error": "unauthorized"}
    assert s.systemd.lines == [] and s.reports() == []


def test_a_token_file_others_can_read_refuses_every_start(tmp_path):
    with Server(tmp_path, mode=0o644) as s:
        assert s.start()[0] == 401
    assert s.systemd.lines == []


@pytest.mark.parametrize("body, error", [
    ({"venue": "xyz", "minutes": 10}, "venue must be one of: pp, snv"),
    ({"minutes": 10}, "venue must be one of: pp, snv"),
    ({"venue": "pp", "minutes": 0}, "minutes must be a whole number from 1 to 30"),
    ({"venue": "pp", "minutes": 31}, "minutes must be a whole number from 1 to 30"),
    ({"venue": "pp", "minutes": "10"}, "minutes must be a whole number from 1 to 30"),
    ({"venue": "pp", "minutes": True}, "minutes must be a whole number from 1 to 30"),
    ({"venue": "pp", "minutes": 10.5}, "minutes must be a whole number from 1 to 30"),
    ([1, 2], "the body is no JSON object"),
    ({"venue": "pp", "kind": "soak"}, "kind must be one of: test, check, cameras, release"),
    ({"venue": "pp", "kind": None, "minutes": 5}, "kind must be one of: test, check, cameras, release"),
    # a rig server from before the checks would run it as a test: a check that carries minutes is refused here too
    ({"venue": "pp", "kind": "check", "minutes": 5}, "a check takes no minutes"),
    ({"venue": "pp", "kind": "cameras", "minutes": 5}, "putting the cameras back takes no minutes"),
    ({"venue": "snv", "kind": "release", "minutes": 6}, "a release test takes no minutes"),
    ({"venue": "pp", "kind": "release"}, "venue pp has no test camera to paint the test picture, so it has no release test"),
    ({"venue": "pp", "kind": "cameras"}, "inputs must list the inputs to put back"),
    ({"venue": "pp", "kind": "cameras", "inputs": []}, "inputs must list the inputs to put back"),
    ({"venue": "pp", "kind": "cameras", "inputs": [dict(WRONG, to="$HOME")]}, "inputs must list the inputs to put back"),
])
def test_a_bad_body_is_400_and_starts_nothing(tmp_path, body, error):
    with Server(tmp_path) as s:
        status, got = s.request("POST", rtr.START_PATH, body)
    assert status == 400 and got == {"error": error}
    assert s.systemd.lines == [] and s.reports() == []


def test_a_check_runs_the_runner_without_minutes_and_is_listed_by_its_kind(tmp_path):
    with Server(tmp_path) as s:
        status, body = s.request("POST", rtr.START_PATH, {"venue": "pp", "kind": "check"})
        assert status == 202, body
        run_id = body["id"]
        report = json.loads(pathlib.Path(s.report_dir, f"{run_id}.json").read_text())
        assert (report["kind"], report["minutes"], report["steps"]) == ("check", 0, [])
        [line] = s.systemd.lines
        assert line[line.index("--") + 3:] == ["--venue", "pp", "--kind", "check", "--id", run_id, "--out",
                                               os.path.join(s.report_dir, f"{run_id}.json")]
        assert "--property=RuntimeMaxSec=600" in line
        assert s.listing()["running"] == [{"id": run_id, "venue": "pp", "kind": "check", "minutes": 0,
                                           "started": report["started"]}]
        status, body = s.start()
        assert status == 409 and body["error"].startswith(f"a rig check of pp runs: {run_id} since ")


def test_putting_the_cameras_back_runs_by_its_kind_and_a_dead_one_says_what_is_not_known(tmp_path):
    with Server(tmp_path) as s:
        status, body = s.request("POST", rtr.START_PATH, {"venue": "pp", "kind": "cameras", "inputs": [WRONG] * 7})
        assert status == 202, body
        run_id = body["id"]
        [line] = s.systemd.lines
        assert line[line.index("--") + 3:line.index("--id")] == ["--venue", "pp", "--kind", "cameras", "--inputs",
                                                                     json.dumps([WRONG] * 7)]
        assert s.listing()["running"][0]["kind"] == "cameras"
        assert s.start()[1]["error"].startswith(f"a camera put-back of pp runs: {run_id} since ")
        report = store.read_report(store.report_path(s.report_dir, run_id))
        report["steps"] = [{"step": "lease", "ok": True, "lines": []}]
        store.write_report(s.report_dir, report)
        s.systemd.running.clear()
        [run] = s.listing()["runs"]
        assert run["kind"] == "cameras" and run["steps"][-1]["lines"][1] == (
            "its clean-up did not run or did not finish: which camera each strih input is on is not known, and the lease "
            "stays held until its beat is stale")


def test_a_release_test_runs_by_its_kind_and_a_dead_one_says_what_it_may_have_left(tmp_path):
    with Server(tmp_path) as s:
        status, body = s.request("POST", rtr.START_PATH, {"venue": "snv", "kind": "release"})
        assert status == 202, body
        run_id = body["id"]
        [line] = s.systemd.lines
        assert line[line.index("--") + 3:line.index("--id")] == ["--venue", "snv", "--kind", "release"]
        assert {f"--property=RuntimeMaxSec={rtr.RELEASE_MAX_S}", f"--property=TimeoutStopSec={rtr.RELEASE_STOP_GRACE_S}"} <= set(line)
        assert s.listing()["running"][0]["kind"] == "release"
        report = store.read_report(store.report_path(s.report_dir, run_id))
        report["steps"] = [{"step": "lease", "ok": True, "lines": []}]
        store.write_report(s.report_dir, report)
        s.systemd.running.clear()
        [run] = s.listing()["runs"]
        assert "the strih and the stream PC may still record" in run["steps"][-1]["lines"][1]
        assert "OBS may still stream to YouTube" in run["steps"][-1]["lines"][1]


@pytest.mark.parametrize("steps", [("lease", "locks"), ("lease", "locks", "clean-up")], ids=["in-the-test", "while-it-decodes"])
def test_the_sets_a_killed_release_test_still_held_are_given_back_until_it_is_done(tmp_path, monkeypatch, steps):
    """#437: their lease is in its folder alone, and the next test would wait for a hold of nobody. After a reboot the first
    question may come before the network is up."""
    told, away, clock = [], [True], [datetime(2026, 12, 29, 21, 0, tzinfo=timezone.utc)]

    def post(url, body, timeout, client, address=None):
        told.append((url, body, address))
        if away[0]:
            raise OSError("timed out")
        return {"given": True}
    monkeypatch.setattr(rtr.live_lock.rig_http, "post_json", post)
    with Server(tmp_path) as s:
        s.routes.now = lambda: clock[0]
        run_id = s.request("POST", rtr.START_PATH, {"venue": "snv", "kind": "release"})[1]["id"]
        folder = rtr.decode.root() / run_id
        folder.mkdir(parents=True)
        kept = folder / "lock-lease"
        kept.write_text(json.dumps({"lease": "l-7", "until": int(time.time()) + 3600, "locks": ["master-live"], "address": None,
                                    "url": "https://dc.example/api/readiness"}))
        report = store.read_report(store.report_path(s.report_dir, run_id))
        store.write_report(s.report_dir, dict(report, steps=[{"step": x, "ok": True, "lines": []} for x in steps]))
        with store.runner_lock(str(folder)):
            clock[0] += timedelta(seconds=90)
            assert s.listing()["running"] and told == [], "one that runs keeps them"
        s.systemd.running.clear()
        [run] = s.listing()["runs"]
        assert run["steps"][-1]["lines"][-1].startswith("master-live may be held until 20") and len(told) == 1
        s.listing()
        assert len(told) == 1, "not at every look"
        clock[0] += timedelta(seconds=61)
        away[0] = False
        s.listing()
        clock[0] += timedelta(seconds=61)
        s.listing()
    assert told == [("https://dc.example/api/locks/give", {"lease": "l-7"}, None)] * 2 and not kept.exists()


def test_a_release_test_that_only_decodes_leaves_the_venue_to_every_other_run(tmp_path):
    with Server(tmp_path) as s:
        run_id = s.request("POST", rtr.START_PATH, {"venue": "snv", "kind": "release"})[1]["id"]
        report = store.read_report(store.report_path(s.report_dir, run_id))
        for steps, status in ((["lease", "cuts"], 409), (["lease", "cuts", "clean-up"], 202)):
            report["steps"] = [{"step": x, "ok": True, "lines": []} for x in steps]
            store.write_report(s.report_dir, report)
            got, body = s.request("POST", rtr.START_PATH, {"venue": "snv", "kind": "check"})
            assert got == status, body
        s.systemd.running.discard(rtr.unit_name(body["id"]))  # the check is done, the release test decodes on
        status, body = s.request("POST", rtr.START_PATH, {"venue": "snv", "kind": "release"})
        assert status == 409 and body["error"].startswith(f"a release test of snv runs: {run_id} since "), "one decodes at a time"


def test_many_checks_never_push_a_test_out_of_the_listing(tmp_path):
    with Server(tmp_path) as s:
        store.ensure_dir(s.report_dir)
        old = {"venue": "pp", "ended": "2026-12-01T09:00:00Z", "verdict": "pass", "steps": []}
        # written before there were checks: no kind
        store.write_report(s.report_dir, dict(old, id="pp-test", minutes=10, started="2026-12-01T00:00:00Z"))
        for i in range(rtr.RUNS + 5):
            store.write_report(s.report_dir, dict(old, id=f"pp-check-{i:02d}", kind="check", minutes=0,
                                                  started=f"2026-12-02T00:{i:02d}:00Z"))
        ids = [r["id"] for r in s.listing()["runs"]]
    assert len(ids) == rtr.RUNS + 1 and ids[0] == "pp-check-24" and ids[-1] == "pp-test"


def test_a_body_that_is_no_json_or_too_long_is_400(tmp_path):
    with Server(tmp_path) as s:
        assert s.request("POST", rtr.START_PATH, raw=b"{nope")[0] == 400
        status, got = s.request("POST", rtr.START_PATH, raw=b"x" * (rtr.MAX_BODY + 1))
    assert status == 400 and "at most" in got["error"]
    assert s.systemd.lines == []


def test_a_runner_that_cannot_start_is_503_and_its_report_says_why(tmp_path):
    with Server(tmp_path, systemd=Systemd(fail="systemd-run rc 1: Failed to connect to bus")) as s:
        status, body = s.start()
        [run] = s.listing()["runs"]
    assert status == 503 and body["error"] == "the runner could not start: systemd-run rc 1: Failed to connect to bus"
    assert run["verdict"] == "error" and run["ended"] is not None
    assert run["steps"] == [{"step": "start", "ok": False, "lines": [body["error"]]}]


def test_a_report_dir_an_outsider_could_write_is_503(tmp_path):
    with Server(tmp_path) as s:
        os.makedirs(s.report_dir)
        os.chmod(s.report_dir, 0o777)
        status, body = s.start()
    assert status == 503 and "is writable by every account" in body["error"]
    assert s.systemd.lines == []


# --- the listing -----------------------------------------------------------------------------------------

def test_the_listing_names_the_running_test_and_the_last_20_reports_newest_first(tmp_path):
    with Server(tmp_path) as s:
        base = datetime(2026, 12, 1, tzinfo=timezone.utc)
        store.ensure_dir(s.report_dir)
        for i in range(25):
            store.write_report(s.report_dir, {"id": f"pp-old-{i:02d}", "venue": "pp", "minutes": 5,
                                              "started": store.utc(base + timedelta(hours=i)),
                                              "ended": store.utc(base + timedelta(hours=i, minutes=7)),
                                              "verdict": "pass", "steps": []})
        run_id = s.start()[1]["id"]
        listing = s.listing()
    assert listing["running"] == [{"id": run_id, "venue": "pp", "kind": "test", "minutes": 10,
                                   "started": listing["runs"][0]["started"]}]
    runs = listing["runs"]
    assert len(runs) == rtr.RUNS
    assert [r["id"] for r in runs] == [run_id] + [f"pp-old-{i:02d}" for i in range(24, 5, -1)]
    assert runs[0]["ended"] is None and runs[0]["steps"] == []


def test_the_listing_of_an_empty_or_missing_dir_is_empty(tmp_path):
    with Server(tmp_path) as s:
        assert s.listing() == {"running": [], "runs": [], "leases": FREE}


# --- who holds a venue ------------------------------------------------------------------------------------

FREE = {"pp": {"holders": [], "next": []}, "snv": {"holders": [], "next": []}}
PP = ["pp-cams", "strih-pp", "stream-pp", "resolume-pp"]
SNV = ["snv-cams", "strih-snv", "stream-snv", "imag", "songs-snv"]


def _hold(s, repo, run_id, until, resources="", reason="", declared=""):
    """A real holder: the lease client's own acquire on the server's lockdir."""
    env = dict(os.environ, RIG_LEASE_DIR=s.lease_dir, RIG_LEASE_RESOURCES=resources, RIG_LEASE_HOLDER_REASON=reason,
               RIG_LEASE_HOLDER_DECLARED_HOLD_SECS=declared)
    r = subprocess.run(["bash", "-c", '. "$0"; rig_lease_acquire "$@"', str(ROOT / "rig" / "lib" / "rig-lease.sh"),
                        repo, run_id, "", "e2e", until], env=env, capture_output=True, text=True, timeout=60)
    assert r.returncode == 0, r.stdout + r.stderr


def test_each_venue_names_its_holders_with_their_reason_and_end_and_the_part_they_hold(tmp_path):
    """Two holders on disjoint resources: one over both venues and past its time (the clock of the test is
    18:00), one on a single SNV machine still in time."""
    with Server(tmp_path) as s:
        _hold(s, "o/first", "11", "2026-12-19T17:30:00Z", "stream-pp,strih-snv", "two venues at once", "1800")
        _hold(s, "o/second", "22", "2026-12-19T19:00:00Z", "songs-snv")
        for beat in pathlib.Path(s.lease_dir).rglob("*heartbeat"):
            os.utime(beat, (s.clock[0].timestamp(),) * 2)  # they beat by the test's clock, not by today's
        leases = s.listing()["leases"]
    [pp] = leases["pp"]["holders"]
    assert pp.pop("acquired_at").endswith("Z")
    assert pp == {"repo": "o/first", "run_id": "11", "job": "e2e", "reason": "two venues at once",
                  "expected_release_at": "2026-12-19T17:30:00Z", "declared_hold_s": 1800, "overdue": True,
                  "stale": False, "resources": ["stream-pp"]}
    assert [(h["repo"], h["reason"], h["declared_hold_s"], h["overdue"], h["resources"])
            for h in leases["snv"]["holders"]] == [("o/first", "two venues at once", 1800, True, ["strih-snv"]),
                                                   ("o/second", None, None, False, ["songs-snv"])]


def test_a_holder_of_the_whole_rig_holds_every_venue_whole(tmp_path):
    with Server(tmp_path) as s:
        _hold(s, "o/whole", "33", "2026-12-19T19:00:00Z")
        leases = s.listing()["leases"]
    assert [(v, h["repo"], h["resources"]) for v, e in leases.items() for h in e["holders"]] == [
        ("pp", "o/whole", PP), ("snv", "o/whole", SNV)]


def test_each_venue_names_who_comes_next_on_its_parts(tmp_path):
    """The bookings are the plan of the rig (dcontroller#445); the clock of the test is 18:00."""
    with Server(tmp_path) as s:
        rlb.grant(s.lease_dir, repo="o/night", max_hold_s=7200, reason="its release", atoms=["stream-pp", "stream-snv"],
                  begins=datetime(2026, 12, 19, 22, 0, tzinfo=timezone.utc), now=s.clock[0])
        leases = s.listing()["leases"]
        s.clock[0] += timedelta(days=2)
        assert s.listing()["leases"] == FREE, "a booking that expired is no plan"
    night = {"repo": "o/night", "reason": "its release", "from": "2026-12-19T22:00:00Z", "until": "2026-12-20T00:00:00Z"}
    assert leases == {"pp": {"holders": [], "next": [dict(night, resources=["stream-pp"])]},
                      "snv": {"holders": [], "next": [dict(night, resources=["stream-snv"])]}}


def test_a_holder_whose_run_died_is_stale_long_before_its_end(tmp_path):
    """Its declared hold still runs, but nobody beats: anybody may take the lease."""
    with Server(tmp_path, clock=[datetime.now(timezone.utc)]) as s:
        _hold(s, "o/dead", "44", "2099-01-01T00:00:00Z", declared="4500")
        beat = pathlib.Path(s.lease_dir, "heartbeat")
        seen = []
        for age in (0, 6000):  # past the 5400 s a holder without its own threshold has
            os.utime(beat, (beat.stat().st_atime, beat.stat().st_mtime - age))
            [pp] = s.listing()["leases"]["pp"]["holders"]
            seen.append((pp["stale"], pp["overdue"]))
    assert seen == [(False, False), (True, False)]


def test_a_lockdir_whose_holder_does_not_read_is_held_never_free(tmp_path):
    with Server(tmp_path) as s:
        os.makedirs(s.lease_dir)
        pathlib.Path(s.lease_dir, "holder.json").write_text("{torn")
        [pp] = s.listing()["leases"]["pp"]["holders"]
    assert pp == {"repo": None, "run_id": None, "job": None, "reason": None, "acquired_at": None,
                  "expected_release_at": None, "declared_hold_s": None, "overdue": False, "stale": True,
                  "resources": PP}


@pytest.mark.parametrize("broken", ["table", "venues", "parent"])
def test_a_lease_that_cannot_be_read_is_said_and_the_reports_still_come(tmp_path, monkeypatch, broken):
    with Server(tmp_path) as s:
        run_id = s.start()[1]["id"]
        if broken == "table":
            monkeypatch.setenv("RIG_LEASE_RESOURCES_TABLE", str(tmp_path / "no-table"))
        elif broken == "venues":
            s.routes.venues = lambda: store.load_venues(tmp_path / "no-venues.toml")
        else:
            s.routes.lease_dir = str(tmp_path / "gone" / "lock")
        listing = s.listing()
    assert [r["id"] for r in listing["runs"]] == [run_id]
    assert "leases" not in listing and listing["leases_error"] == "the rig server could not read the lease"


def test_without_the_routes_both_paths_are_404(tmp_path):
    with Server(tmp_path, routes=False) as s:
        assert s.request("GET", rtr.LIST_PATH)[0] == 404
        assert s.start()[0] == 404


# --- the defaults ----------------------------------------------------------------------------------------

def test_the_token_file_and_the_report_dir_follow_the_environment(monkeypatch):
    monkeypatch.setenv("RIG_TEST_TOKEN_FILE", "/x/token")
    monkeypatch.setenv("RIG_TEST_DIR", "/x/reports")
    assert rtr.default_token_file() == "/x/token" and store.report_dir() == "/x/reports"
    monkeypatch.delenv("RIG_TEST_TOKEN_FILE")
    monkeypatch.delenv("RIG_TEST_DIR")
    assert rtr.default_token_file() == os.path.join(os.path.expanduser("~"), ".secrets", "rig-test-token")
    assert store.report_dir() == "/var/lib/rig-test"


def test_the_unit_names_the_token_file_and_the_report_dir():
    unit = (ROOT / "rig" / "units" / "rig-lease-server.service").read_text().splitlines()
    assert "Environment=RIG_TEST_TOKEN_FILE=%h/.secrets/rig-test-token" in unit
    assert "Environment=RIG_TEST_DIR=/var/lib/rig-test" in unit


def test_a_report_file_that_names_another_id_is_not_read(tmp_path):
    store.ensure_dir(str(tmp_path))
    pathlib.Path(tmp_path, "pp-a.json").write_text(json.dumps({"id": "pp-b", "steps": []}))
    pathlib.Path(tmp_path, "pp-c.json").write_text(json.dumps({"id": "pp-c", "steps": []}))
    assert [r["id"] for r in store.read_reports(str(tmp_path))] == ["pp-c"]


def test_the_venues_are_the_facts_file():
    venues = store.load_venues()
    assert set(venues) == {"pp", "snv"}
    for name, venue in venues.items():
        assert venue["lease"] == name and venue["readiness_url"].startswith("https://")
        assert venue["readiness_url"].endswith("/api/readiness")
    # the one name every venue's box has is SNV's on dev1; PP's box is dialled at its own address
    assert venues["pp"]["readiness_address"] and venues["snv"]["readiness_address"] is None


def test_the_readiness_address_is_optional_and_only_for_an_https_url(tmp_path):
    f = tmp_path / "venues.toml"
    rest = 'lease = "pp"\ncam_login = "c"\nstream_login = "s"\ncamera_input = "1920x1080@60"\n'
    f.write_text(f'[pp]\n{rest}readiness_url = "http://x/api/readiness"\n')
    assert store.load_venues(f)["pp"]["readiness_address"] is None
    f.write_text(f'[pp]\n{rest}readiness_url = "https://x/api/readiness"\nreadiness_address = "10.0.0.9"\n')
    assert store.load_venues(f)["pp"]["readiness_address"] == "10.0.0.9"
    for address, url in (('"10.0.0.9"', "http://x/r"), ('""', "https://x/r"), ("9", "https://x/r")):
        f.write_text(f'[pp]\n{rest}readiness_url = "{url}"\nreadiness_address = {address}\n')
        with pytest.raises(store.StoreError, match=r"\[pp\] readiness_address"):
            store.load_venues(f)


def test_the_camera_input_is_a_size_and_a_rate(tmp_path):
    assert {v["camera_input"] for v in store.load_venues().values()} == {(1920, 1080, 60.0)}
    f = tmp_path / "venues.toml"
    for bad in ("1920x1080", "1920x1080@", "1080p60", "1920x1080@0", "axb@60"):
        f.write_text('[pp]\nlease = "pp"\nreadiness_url = "http://x"\ncam_login = "c"\nstream_login = "s"\n'
                     f'camera_input = "{bad}"\n')
        with pytest.raises(store.StoreError, match=r"\[pp\] camera_input must be like 1920x1080@60"):
            store.load_venues(f)


def test_a_venue_without_its_facts_is_refused(tmp_path):
    bad = tmp_path / "venues.toml"
    bad.write_text('[pp]\nlease = "pp"\n')
    with pytest.raises(store.StoreError, match=r"\[pp\] has no readiness_url, cam_login, stream_login, camera_input"):
        store.load_venues(bad)


RELEASE = '[x]\nlease = "snv"\nreadiness_url = "http://x"\ncam_login = "c"\nstream_login = "s"\ncamera_input = "1920x1080@60"\n'
FACTS = '[x.release]\nstrih_login = "s"\nbox_user = "op"\nloss_devices = ["mbc"]\nav_expected_ms = -46\n'


def test_a_venue_has_a_release_test_by_its_test_camera_and_its_facts(tmp_path):
    f, venues = tmp_path / "venues.toml", store.load_venues()
    assert store.no_release("snv", venues["snv"]) is None and venues["snv"]["release"]["loss_devices"]
    assert venues["pp"]["release"] is None and "no test camera" in store.no_release("pp", venues["pp"])
    f.write_text(RELEASE + 'test_camera = "cam2"\n')
    assert store.no_release("x", store.load_venues(f)["x"]) == "venue x has no facts for a release test (rig/facts/venues.toml)"
    f.write_text(RELEASE + 'test_camera = "cam2"\n' + FACTS)
    assert store.load_venues(f)["x"]["release"] == {"strih_login": "s", "box_user": "op", "loss_devices": ["mbc"], "locks": [], "av_expected_ms": -46}
    f.write_text(RELEASE + 'test_camera = "cam2"\n' + FACTS + 'locks = ["master-live"]\n')
    assert store.load_venues(f)["x"]["release"]["locks"] == venues["snv"]["release"]["locks"] == ["master-live"]


def test_a_venue_names_the_cameras_its_test_picture_does_not_reach(tmp_path):
    """The owner, 1.1.2027: cam3 stands behind the stage, no HDMI of the painter gets there."""
    f, venues = tmp_path / "venues.toml", store.load_venues()
    assert venues["snv"]["no_test_picture"] == ["cam3"] and venues["pp"]["no_test_picture"] == []
    f.write_text(RELEASE + 'test_camera = "cam2"\nno_test_picture = ["cam3", "cam5"]\n')
    assert store.load_venues(f)["x"]["no_test_picture"] == ["cam3", "cam5"]


@pytest.mark.parametrize("camera, facts, error", [
    ("", FACTS, r"\[x\] a venue without a test_camera has no release test"),
    ('test_camera = "cam2"\nno_test_picture = "cam3"\n', FACTS, r"\[x\] no_test_picture must name cameras like cam3"),
    ('test_camera = "cam2"\nno_test_picture = ["cam2"]\n', FACTS, r"\[x\] no_test_picture names the test_camera"),
    ('no_test_picture = ["cam3"]\n', "", r"\[x\] no_test_picture without a test_camera"),
    ('test_camera = "cam2"\n', FACTS.replace('box_user = "op"\n', ""), r"\[x.release\] has no box_user"),
    ('test_camera = "cam2"\n', FACTS.replace('["mbc"]', "[]"), r"\[x.release\] loss_devices must name"),
    ('test_camera = "cam2"\n', FACTS.replace('["mbc"]', '["a b"]'), r"\[x.release\] loss_devices must name"),
    ('test_camera = "cam2"\n', FACTS.replace("-46", '"-46"'), r"\[x.release\] av_expected_ms must be a number"),
    ('test_camera = "cam2"\n', FACTS + 'locks = "master-live"\n', r"\[x.release\] locks must name"),
    ('test_camera = "cam2"\n', FACTS + 'locks = ["Master Ableton"]\n', r"\[x.release\] locks must name"),
])
def test_the_facts_of_a_release_test_are_checked(tmp_path, camera, facts, error):
    f = tmp_path / "venues.toml"
    f.write_text(RELEASE + camera + facts)
    with pytest.raises(store.StoreError, match=error):
        store.load_venues(f)
