"""dcontroller#259 step 4 -- `rig-test-ask`: a release of another project asks for the release test, waits for the rig and
ends by the test's verdict. Through the REAL rig server on an ephemeral port and the real lease library's holders; only
systemd is a stand-in, and the wait between two reads, where each test plays what happens meanwhile."""
from __future__ import annotations

import http.server
import json
import os
import pathlib
import re
import socket
import subprocess
import sys
import threading

import pytest
import yaml

ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path[:0] = [str(ROOT / "rig" / "bin"), str(ROOT / "rig" / "lease"), str(ROOT / "rig" / "tests")]
import rig_release  # noqa: E402
import rig_test_ask as ask  # noqa: E402
import rig_test_store as store  # noqa: E402
from test_rig_test_routes_259 import Server, Systemd  # noqa: E402

WORKFLOW = ROOT / ".github" / "workflows" / "release-test.yml"
OK = [{"step": "mode", "ok": True, "lines": ["mode: TEST"]}, {"step": "lease", "ok": True, "lines": ["taken"]},
      {"step": "clean-up", "ok": True, "lines": ["the lease of snv released"]}]
TAKEN = [{"step": "mode", "ok": True, "lines": ["mode: TEST"]},
         {"step": "lease", "ok": False, "lines": ["the rig (snv) is held by zbynekdrlik/songplayer"]},
         {"step": "clean-up", "ok": True, "lines": ["nothing was started: no lease, no load"]}]


SET_HELD = {"id": "master-live", "name": "Master Ableton", "machine": "foh-snv", "state": "program", "leaving": None,
            "holder": {"who": "zbynekdrlik/dasio", "reason": "driver 1.0.23", "since": 1798570000, "until": 1798576200}}
SET_TAKEN = [*OK[:2], {"step": "locks", "ok": False, "lines": ["not free: Master Ableton is held by zbynekdrlik/dasio: driver 1.0.23"]}, OK[2]]


class World:
    """The clock of the client and what happens in each of its waits (one entry a wait, then nothing more)."""

    def __init__(self, server, *happens):
        self.server, self.happens, self.t, self.said = server, list(happens), 0.0, []

    def now(self):
        return self.t

    def sleep(self, seconds):
        self.t += seconds
        if self.happens:
            self.happens.pop(0)()

    def end(self, verdict, steps):
        """The newest started run ends as VERDICT."""
        def run():
            run_id = self.server.systemd.lines[-1][3].removeprefix("rig-test-")
            path = store.report_path(self.server.report_dir, run_id)
            store.write_report(self.server.report_dir, dict(store.read_report(path), ended="2026-12-28T09:15:29Z",
                                                            verdict=verdict, steps=steps))
            self.server.systemd.running.clear()
        return run


@pytest.fixture
def token(tmp_path):
    return str(tmp_path / "rig-test-token")


def plan(now=1_000_000, stop=False, starts=None):
    """The venue's `GET /api/events` with its next event at STARTS."""
    return {"now": now, "stop": stop, "running": None, "next": None if starts is None else
            {"day": "2026-12-31", "from": "17:00", "to": "00:00", "name": "New Year service", "start": starts, "end": starts + 7}}


def run(world, token, *, venue="snv", youtube=True, wait_s=7200, url=None, events=plan, sets=list,
        tell=lambda held, left_s: []):
    url = url or f"http://{world.server.host}:{world.server.port}"
    return ask.ask(ask.RigServer(url, token), events, venue, youtube, wait_s, sets=sets, tell=tell, now=world.now,
                   sleep=world.sleep, say=world.said.append)


def hold(server, repo="zbynekdrlik/songplayer", resource="resolume-snv", stale=False):
    """What the server answers while REPO holds one resource of the venue; `.free()` ends it."""
    class Hold:
        real = server.routes._leases

        def __init__(self):
            server.routes._leases = lambda: {"leases": {"snv": {"holders": [
                {"repo": repo, "job": "e2e", "expected_release_at": "2026-12-28T08:30:27Z", "stale": stale,
                 "resources": [resource]}]}}}

        def free(self):
            server.routes._leases = self.real
    return Hold()


def test_a_free_rig_is_tested_and_a_pass_ends_with_0(tmp_path, token):
    with Server(tmp_path) as s:
        w = World(s)
        w.happens = [w.end("pass", OK)]
        code, report = run(w, token)
    assert code == 0 and report["verdict"] == "pass" and report["kind"] == "release" and report["youtube"] is True
    [line] = s.systemd.lines
    assert line[line.index("--venue"):line.index("--id")] == ["--venue", "snv", "--kind", "release", "--youtube"]


def test_without_youtube_the_test_is_asked_for_without_it(tmp_path, token):
    with Server(tmp_path) as s:
        w = World(s)
        w.happens = [w.end("pass", OK)]
        assert run(w, token, youtube=False)[0] == 0
    assert "--youtube" not in s.systemd.lines[0]


def test_a_measured_fault_ends_with_1_and_gives_its_report(tmp_path, token):
    steps = [*OK, {"step": "picture", "ok": False, "lines": ["lost pictures: 3 in 371 s"]}]
    with Server(tmp_path) as s:
        w = World(s)
        w.happens = [w.end("fail", steps)]
        code, report = run(w, token)
    assert code == 1 and report["steps"][-1]["step"] == "picture"
    assert len(s.systemd.lines) == 1, "a fault is not measured again"


def test_a_test_that_ended_as_an_error_measured_nothing_and_ends_with_2(tmp_path, token):
    with Server(tmp_path) as s:
        w = World(s)
        w.happens = [w.end("error", [{"step": "mode", "ok": False, "lines": ["mode: EVENT"]}])]
        code, report = run(w, token)
    assert code == 2 and report["verdict"] == "error" and len(s.systemd.lines) == 1


def test_a_held_rig_is_waited_for_and_its_holder_is_named_once(tmp_path, token):
    with Server(tmp_path) as s:
        w = World(s)
        held = hold(s)
        started = []
        w.happens = [lambda: started.append(len(s.systemd.lines)), lambda: started.append(len(s.systemd.lines)), held.free,
                     w.end("pass", OK)]
        assert run(w, token)[0] == 0
    assert started == [0, 0], "nothing is started while somebody holds a part of the venue"
    named = [line for line in w.said if "songplayer" in line]
    assert len(named) == 1 and "resolume-snv" in named[0] and "2026-12-28T08:30:27Z" in named[0]


def test_a_rig_that_stays_held_ends_with_2_when_the_wait_is_over(tmp_path, token):
    with Server(tmp_path) as s:
        w = World(s)
        hold(s)
        code, report = run(w, token, wait_s=600)
    assert (code, report) == (2, None) and s.systemd.lines == [] and 600 <= w.t < 700
    assert "songplayer" in w.said[-1]


def test_a_dead_holder_is_not_waited_for(tmp_path, token):
    """Nobody clears a dead lease but the next acquire, which is the test's own."""
    with Server(tmp_path) as s:
        w = World(s)
        hold(s, stale=True)
        w.happens = [w.end("pass", OK)]
        assert run(w, token)[0] == 0
    assert w.t == ask.POLL_S and len(s.systemd.lines) == 1


def test_a_lease_that_cannot_be_read_is_not_a_free_rig(tmp_path, token):
    with Server(tmp_path) as s:
        w = World(s)
        s.routes._leases = lambda: {"leases_error": "the rig server could not read the lease"}
        assert run(w, token, wait_s=120) == (2, None)
    assert s.systemd.lines == [] and "could not read the lease" in w.said[-1]


def test_a_rig_taken_between_the_look_and_the_start_is_waited_for_again(tmp_path, token):
    """28.12.2026 09:02: songplayer took resolume-snv a minute before the test, which ended after one second."""
    with Server(tmp_path) as s:
        w = World(s)
        w.happens = [w.end("error", TAKEN), lambda: None, w.end("pass", OK)]
        code, report = run(w, token)
    assert code == 0 and report["verdict"] == "pass" and len(s.systemd.lines) == 2


@pytest.mark.parametrize(("doc", "starts"), [
    (plan(stop=True), 0), (plan(starts=1_000_000 + ask.ROOM_S - 1), 0), (plan(starts=1_000_000 + ask.ROOM_S), 1),
    (plan(starts=1_000_000 + 86400), 1), (plan(), 1)])
def test_nothing_is_started_in_an_event_nor_when_one_begins_before_the_rig_would_be_back(tmp_path, token, doc, starts):
    with Server(tmp_path) as s:
        w = World(s)
        if starts:
            w.happens = [w.end("pass", OK)]
        code, _ = run(w, token, wait_s=600, events=lambda: doc)
    assert code == (0 if starts else 2) and len(s.systemd.lines) == starts
    assert starts or "event" in w.said[-1]


@pytest.mark.parametrize("doc", [{}, {"now": 5}, {"now": 5, "stop": False}, {"now": 5, "stop": 0, "next": None},
                                 {"now": 5, "stop": False, "next": {}}, {"now": None, "stop": False, "next": None}, []])
def test_a_plan_that_says_nothing_clear_is_no_free_rig(tmp_path, token, doc):
    with Server(tmp_path) as s:
        w = World(s)
        assert run(w, token, wait_s=60, events=lambda: doc) == (2, None)
    assert s.systemd.lines == [] and "plan of events" in w.said[-1]


def test_a_box_that_does_not_answer_with_its_plan_is_no_free_rig(tmp_path, token):
    def silent():
        raise ask.Away("no answer with the plan of events: timed out")
    with Server(tmp_path) as s:
        w = World(s)
        assert run(w, token, wait_s=60, events=silent) == (2, None)
    assert s.systemd.lines == [] and "timed out" in w.said[-1]


def test_a_rig_found_taken_again_and_again_ends_with_its_report(tmp_path, token):
    with Server(tmp_path) as s:
        w = World(s)
        w.happens = [w.end("error", TAKEN), lambda: None, w.end("error", TAKEN), lambda: None, w.end("error", TAKEN)]
        code, report = run(w, token)
    assert code == 2 and store.rig_was_held(report) and len(s.systemd.lines) == ask.RACES == 3


def test_a_set_somebody_works_in_is_waited_for_like_a_held_rig(tmp_path, token):
    whose = [SET_HELD]
    with Server(tmp_path) as s:
        w = World(s)
        started = []
        w.happens = [lambda: started.append(len(s.systemd.lines)), lambda: whose.clear(), w.end("pass", OK)]
        assert run(w, token, sets=lambda: list(whose))[0] == 0
    assert started == [0] and len(s.systemd.lines) == 1
    assert len([line for line in w.said if "zbynekdrlik/dasio" in line]) == 1


def test_the_holder_is_told_only_while_its_set_alone_is_in_the_way(tmp_path, token):
    whose, told = [SET_HELD], []

    def tell(held, left_s):
        told.append((held[0]["id"], left_s))
        return ["dasio was told"]

    with Server(tmp_path) as s:
        w, other = World(s), hold(s)
        w.happens = [lambda: told.append("the rig is free") or other.free(), lambda: whose.clear(), w.end("pass", OK)]
        assert run(w, token, sets=lambda: list(whose), tell=tell)[0] == 0
    assert told == ["the rig is free", ("master-live", 7200 - ask.POLL_S)]
    assert "dasio was told" in w.said


def test_a_set_taken_between_the_look_and_the_start_is_waited_for_again(tmp_path, token):
    with Server(tmp_path) as s:
        w = World(s)
        w.happens = [w.end("error", SET_TAKEN), lambda: None, w.end("pass", OK)]
        assert run(w, token)[0] == 0
    assert len(s.systemd.lines) == 2


@pytest.mark.parametrize("line", ["master-live: not taken for this test: OSError: timed out", None])
def test_a_set_that_was_not_given_for_another_reason_is_a_fault(tmp_path, token, line):
    locks = {"step": "locks", "ok": False, "lines": [line] if line else []}
    with Server(tmp_path) as s:
        w = World(s)
        w.happens = [w.end("error", [*OK[:2], locks, OK[2]])]
        assert run(w, token)[0] == 2
    assert len(s.systemd.lines) == 1


def test_a_set_lost_in_the_middle_is_not_measured_again(tmp_path, token):
    lost = [*OK[:2], {"step": "locks", "ok": True, "lines": ["taken"]}, {"step": "cuts", "ok": False, "lines": ["not free: x"]}, OK[2]]
    with Server(tmp_path) as s:
        w = World(s)
        w.happens = [w.end("error", lost)]
        assert run(w, token)[0] == 2
    assert len(s.systemd.lines) == 1


@pytest.mark.parametrize("line", ["the lease of snv could not be taken (rc 4)", "the lease of snv was not answered in 60 s", None])
def test_a_lease_that_could_not_be_taken_is_a_fault_not_a_taken_rig(tmp_path, token, line):
    lease = {"step": "lease", "ok": False, "lines": [line, "the rig (snv) is held by nobody we know"] if line else []}
    with Server(tmp_path) as s:
        w = World(s)
        w.happens = [w.end("error", [TAKEN[0], lease, TAKEN[2]])]
        assert run(w, token)[0] == 2
    assert len(s.systemd.lines) == 1


def test_the_report_of_a_taken_rig_is_kept_when_the_wait_is_over(tmp_path, token):
    with Server(tmp_path) as s:
        w = World(s)

        def taken():
            w.end("error", TAKEN)()
            hold(s)
        w.happens = [taken]
        code, report = run(w, token, wait_s=300)
    assert code == 2 and report["verdict"] == "error" and "songplayer" in w.said[-1]


class Unheard(ask.RigServer):
    """A rig server whose first answer to a start gets lost; TAKEN: whether it took that start."""

    def __init__(self, server, token, taken, error):
        super().__init__(f"http://{server.host}:{server.port}", token)
        self.taken, self.error, self.starts = taken, error, 0

    def start(self, body):
        self.starts += 1
        if self.starts > 1:
            return super().start(body)
        if self.taken:
            assert super().start(body)[0] == 202
        raise self.error("no answer of the rig server: timed out")


def test_a_start_whose_answer_is_lost_is_followed_not_started_again(tmp_path, token):
    with Server(tmp_path) as s:
        w = World(s)
        w.happens = [lambda: None, w.end("pass", OK)]
        code, report = ask.ask(Unheard(s, token, True, ask.Lost), plan, "snv", True, 7200, now=w.now, sleep=w.sleep, say=w.said.append)
    assert code == 0 and report["verdict"] == "pass" and len(s.systemd.lines) == 1


@pytest.mark.parametrize(("error", "youtube"), [(ask.Lost, False), (ask.Away, False), (ask.Away, True)])
def test_somebody_elses_test_is_never_taken_for_the_lost_one(tmp_path, token, error, youtube):
    """Ours never reached the server, and another release test begins meanwhile: without YouTube, or as ours."""
    with Server(tmp_path) as s:
        w = World(s)
        other = {"venue": "snv", "kind": "release", "youtube": youtube}
        w.happens = [lambda: s.request("POST", "/rig-test/start", other), w.end("pass", OK), w.end("fail", OK)]
        code, report = ask.ask(Unheard(s, token, False, error), plan, "snv", True, 7200, now=w.now, sleep=w.sleep, say=w.said.append)
    assert code == 1 and report["youtube"] is True and len(s.systemd.lines) == 2, "its own test, after the other one"


def test_only_a_refused_connection_proves_that_nothing_was_sent(tmp_path, token):
    pathlib.Path(token).write_text("any\n")
    with pytest.raises(ask.Away) as away:
        ask.RigServer("http://127.0.0.1:9", token).start({})
    assert not isinstance(away.value, ask.Lost)
    with socket.create_server(("127.0.0.1", 0)) as mute:
        threading.Thread(target=lambda: mute.accept()[0].close(), daemon=True).start()
        with pytest.raises(ask.Lost):
            ask.RigServer(f"http://127.0.0.1:{mute.getsockname()[1]}", token).start({})


def test_a_token_file_that_holds_no_token_never_shows_its_text(tmp_path, token):
    with Server(tmp_path) as s:
        w = World(s)
        broken = tmp_path / "broken"
        broken.write_text("first-half\nsecond-half\n")
        assert run(w, str(broken)) == (2, None) and w.t == 0
    assert "is no token" in w.said[-1] and "half" not in "".join(w.said)


def test_a_lost_lease_after_the_start_is_not_measured_again(tmp_path, token):
    lost = [*OK[:2], {"step": "load", "ok": False, "lines": ["the lease of snv was lost"]}, OK[2]]
    with Server(tmp_path) as s:
        w = World(s)
        w.happens = [w.end("error", lost)]
        assert run(w, token)[0] == 2
    assert len(s.systemd.lines) == 1


def test_another_test_of_the_venue_is_waited_for(tmp_path, token):
    with Server(tmp_path) as s:
        assert s.request("POST", "/rig-test/start", {"venue": "snv", "kind": "release"})[0] == 202
        w = World(s)
        w.happens = [lambda: None, w.end("pass", OK), w.end("fail", OK)]
        code, report = run(w, token)
    assert code == 1 and len(s.systemd.lines) == 2 and report["youtube"] is True, "its own report, not the other test's"
    assert any("a release test of snv runs" in line for line in w.said)


def test_a_refused_start_ends_at_once_with_the_servers_words(tmp_path, token):
    with Server(tmp_path) as s:
        w = World(s)
        assert run(w, token, venue="pp") == (2, None)
        assert w.t == 0 and "pp" in w.said[-1] and s.systemd.lines == []
        other = tmp_path / "other-token"
        other.write_text("another\n")
        assert run(w, str(other)) == (2, None)
        assert run(w, str(tmp_path / "none")) == (2, None) and "not readable" in w.said[-1] and w.t == 0
        w.said.pop()
    assert "401" in w.said[-1] and "unauthorized" in w.said[-1] and "another" not in "".join(w.said)


def test_a_runner_that_could_not_start_ends_with_2(tmp_path, token):
    with Server(tmp_path, systemd=Systemd(fail="systemd-run rc 1: no bus")) as s:
        w = World(s)
        assert run(w, token) == (2, None)
    assert "503" in w.said[-1] and "no bus" in w.said[-1]


def test_a_server_that_restarts_during_the_test_is_asked_again(tmp_path, token):
    with Server(tmp_path) as s:
        w = World(s)
        real = s.routes.listing

        def away():
            s.routes.listing = lambda: 1 / 0
        w.happens = [away, lambda: setattr(s.routes, "listing", real), w.end("pass", OK)]
        assert run(w, token)[0] == 0
    assert len(s.systemd.lines) == 1


def test_a_server_that_stays_away_ends_with_2_and_says_that_the_test_goes_on(tmp_path, token):
    with Server(tmp_path) as s:
        w = World(s)
        w.happens = [lambda: setattr(s.routes, "listing", lambda: 1 / 0)]
        assert run(w, token) == (2, None)
    assert ask.AWAY_S <= w.t < ask.AWAY_S + 120 and "goes on" in w.said[-1]


def test_a_server_that_never_answers_ends_with_2(tmp_path, token):
    with Server(tmp_path) as s:
        w = World(s)
        assert run(w, token, wait_s=300, url="http://127.0.0.1:9") == (2, None)
    assert s.systemd.lines == [] and "no answer" in w.said[-1]


def test_a_report_that_never_ends_is_given_up(tmp_path, token, monkeypatch):
    monkeypatch.setattr(ask, "POLL_S", 900)
    with Server(tmp_path) as s:
        w = World(s)
        code, report = run(w, token)
    assert code == 2 and report["ended"] is None and w.t >= ask.TEST_MAX_S


def test_each_step_is_said_as_it_ends(tmp_path, token):
    with Server(tmp_path) as s:
        w = World(s)

        def one_more():
            run_id = s.systemd.lines[-1][3].removeprefix("rig-test-")
            store.write_report(s.report_dir, dict(store.read_report(store.report_path(s.report_dir, run_id)), steps=OK[:2]))
        w.happens = [one_more, lambda: None, w.end("pass", OK)]
        assert run(w, token)[0] == 0
    assert [line for line in w.said if line.startswith(("ok ", "FAIL"))] == ["ok   mode", "ok   lease", "ok   clean-up"]


# --- the command -----------------------------------------------------------------------------------------

HELD = {"who": "sound engineer", "reason": "fohmixer tablet", "since": 5, "until": None}
LOCKS = {"now": 9, "next_event": None, "locks": [
    {"id": "band-live", "name": "Band Ableton", "state": "person", "holder": HELD, "leaving": None},
    {"id": "master-live", "name": "Master Ableton", "state": "free", "holder": None, "leaving": None}]}


@pytest.fixture
def box():
    """The venue's box with its plan of events and its locks, over plain HTTP."""
    class Answer(http.server.BaseHTTPRequestHandler):
        def do_GET(self):  # noqa: N802
            answer = {"/api/events": plan(), "/api/locks": LOCKS}.get(self.path)
            self.send_response(200 if answer else 404)
            self.end_headers()
            self.wfile.write(json.dumps(answer).encode())

        def log_message(self, *args):
            pass
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Answer) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        yield f"http://127.0.0.1:{server.server_port}/api/readiness"
        server.shutdown()


def command(server, token, out, *args, summary=None, readiness="http://127.0.0.1:9/api/readiness"):
    env = dict(os.environ, RIG_TEST_TOKEN_FILE=token)
    env.pop("GITHUB_STEP_SUMMARY", None)
    if summary:
        env["GITHUB_STEP_SUMMARY"] = str(summary)
    return subprocess.run([str(ROOT / "rig" / "bin" / "rig-test-ask"), "--server", f"http://{server.host}:{server.port}",
                           "--readiness-url", readiness, "--out", str(out), *args], env=env, capture_output=True, text=True, timeout=60)


def test_the_command_leaves_the_report_and_the_summary(tmp_path, token, box):
    class Ends(Systemd):
        """A runner that is done as soon as it is started."""
        def spawn(self, cmd):
            super().spawn(cmd)
            path = cmd[cmd.index("--out") + 1]
            store.write_report(os.path.dirname(path), dict(store.read_report(path), ended="2026-12-28T09:15:29Z",
                               verdict="fail", steps=[*OK, {"step": "video", "ok": False, "lines": ["3 pictures | missing"]}]))
            self.running.clear()
    out, summary = tmp_path / "new" / "out", tmp_path / "summary.md"
    with Server(tmp_path, systemd=Ends()) as s:
        r = command(s, token, out, "--venue", "snv", "--youtube", "--caller", "restreamer@1.4.2", summary=summary, readiness=box)
    assert r.returncode == 1, r.stderr
    report = json.loads((out / "report.json").read_text())
    assert report["verdict"] == "fail" and report["steps"][-1]["step"] == "video"
    assert "restreamer@1.4.2" in r.stdout and "FAIL video" in r.stdout and "3 pictures | missing" in r.stdout
    text = summary.read_text()
    assert "fail" in text and "restreamer@1.4.2" in text and "3 pictures | missing" in text


@pytest.mark.parametrize("args", [["--caller", "x; id"], ["--caller", ""], ["--caller", "a" * 81], ["--wait-min", "0"],
                                  ["--wait-min", "601"], ["--wait-min", "soon"], ["--venue", "../snv"]])
def test_the_command_refuses_what_is_no_input(tmp_path, token, args):
    base = {"--venue": "snv", "--caller": "me@1"}
    base.update({args[0]: args[1]})
    with Server(tmp_path) as s:
        r = command(s, token, tmp_path / "out", *[w for pair in base.items() for w in pair])
    assert r.returncode == 2 and s.systemd.lines == [] and not (tmp_path / "out").exists()


def test_every_venue_with_a_release_test_has_its_plan_and_its_locks_beside_its_readiness():
    for name, facts in store.load_venues().items():
        if store.no_release(name, facts) is None:
            assert ask.venue_url(facts["readiness_url"], ask.EVENTS).endswith("/api/events"), name
    with pytest.raises(store.StoreError):
        ask.venue_url("https://dcontroller.example/readiness", ask.EVENTS)


def test_whose_a_set_is_comes_from_the_venues_own_dcontroller(box, monkeypatch):
    url = box.removesuffix("/readiness") + "/locks"
    assert ask.sets_in_the_way(url, None, ["master-live"]) == []
    [band] = ask.sets_in_the_way(url, None, ["master-live", "band-live"])
    assert ask.live_lock.holder(band) == "Band Ableton is held by sound engineer: fohmixer tablet"
    assert ask.sets_in_the_way("http://127.0.0.1:9/api/locks", None, []) == [], "a venue without sets asks nobody"
    for answer in ({"locks": []}, {"locks": [{"id": "master-live"}]}, {}, [], {"locks": [dict(LOCKS["locks"][1], state="event")]}):
        monkeypatch.setattr(ask.rig_http, "get_json", lambda *a, answer=answer: answer)
        with pytest.raises(ask.Away, match="no answer with the venue's locks"):
            ask.sets_in_the_way(url, None, ["master-live"])
    monkeypatch.undo()
    with pytest.raises(ask.Away):
        ask.sets_in_the_way("http://127.0.0.1:9/api/locks", None, ["master-live"])


def test_the_command_waits_for_the_sets_of_its_venue(tmp_path, token, box, monkeypatch):
    monkeypatch.setitem(LOCKS["locks"][1], "holder", HELD)
    monkeypatch.setitem(LOCKS["locks"][1], "state", "person")
    monkeypatch.setattr(ask, "RigServer", lambda *a: None)
    seen = []
    monkeypatch.setattr(ask, "ask", lambda *a, sets, **kw: (seen.append(sets()), (2, None))[1])
    assert ask.cli(["--venue", "snv", "--caller", "me@1", "--out", str(tmp_path / "out"), "--readiness-url", box]) == 2
    assert [ask.live_lock.holder(lock) for [lock] in seen] == ["Master Ableton is held by sound engineer: fohmixer tablet"]


def test_a_fault_of_the_program_itself_is_never_the_1_of_a_measured_one(tmp_path, token, box):
    with Server(tmp_path) as s:
        s.routes.listing = lambda: {"runs": [], "running": [], "leases": {"snv": {"holders": 5}}}
        r = command(s, token, tmp_path / "out", "--venue", "snv", "--caller", "me@1", readiness=box)
    assert r.returncode == 2 and "Traceback" in r.stderr


def test_the_room_before_an_event_is_longer_than_a_release_test_may_hold_the_rig():
    assert ask.ROOM_S >= rig_release.hold_s(7, True)


# --- the lane --------------------------------------------------------------------------------------------

HOSTED = {"ubuntu-latest", "ubuntu-24.04"}


def workflow(path):
    """A workflow as GitHub reads it: its triggers (YAML reads the key `on` as true) and its jobs."""
    doc = yaml.safe_load(path.read_text())
    on = doc[True]
    return doc, set(on if isinstance(on, (dict, list)) else [on]), doc["jobs"]


def test_a_wait_as_long_as_the_lane_allows_and_a_test_fit_into_its_limit():
    _, _, jobs = workflow(WORKFLOW)
    assert jobs["release-test"]["timeout-minutes"] * 60 >= ask.WAIT_MAX_MIN * 60 + ask.TEST_MAX_S


def test_the_lane_on_the_rigs_own_machine_runs_the_installed_program_alone():
    """The repository is public and the lane runs on dev1 as the account with the rig's logins."""
    doc, on, jobs = workflow(WORKFLOW)
    assert on == {"workflow_dispatch"} and doc["permissions"] == {} and list(jobs) == ["release-test"]
    ask_step, report_step = jobs["release-test"]["steps"]
    assert "${{" not in ask_step["run"], "an input goes in as an environment variable, never into the script's text"
    assert "/opt/rig-live/current/bin/rig-test-ask" in ask_step["run"] and "uses" not in ask_step
    assert re.fullmatch(r"actions/upload-artifact@[0-9a-f]{40}", report_step["uses"]) and "run" not in report_step
    assert "secrets." not in WORKFLOW.read_text()


def test_every_other_workflow_stays_on_githubs_machines():
    others = [p for p in sorted(WORKFLOW.parent.iterdir()) if p != WORKFLOW]
    assert {p.name for p in others} >= {"ci.yml", "rig.yml"}
    for path in others:
        for name, job in workflow(path)[2].items():
            assert job.get("runs-on") in HOSTED, f"{path.name}: {name}"
