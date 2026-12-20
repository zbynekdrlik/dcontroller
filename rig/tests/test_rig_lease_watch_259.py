"""dcontroller#259 -- the lease watch: a hold past its declared time and a new ask are reported, once each, through
airuleset's notify, and every decision is in the journal.

The script runs as its unit runs it (a process of its own) against the REAL rig-lease-server on a temp lease dir,
whose holders and asks are the lease client's and the booking module's own. Only airuleset.py is a stand-in: it
records its arguments and answers the word the test set, with the real `send()`'s claims (checked 20.12.2026 against
the real one with a POST that fails): a key is claimed before the send and keeps its claim after `error` or a crash,
so a key seen before is `dedup`; only `no-config` gives it back. Nothing here reads dev1's lease, sends a notification or
writes the account's state (conftest.py)."""
from __future__ import annotations

import configparser
import importlib.util
import json
import os
import pathlib
import subprocess
import sys
import threading
from datetime import datetime, timedelta, timezone
from http.server import BaseHTTPRequestHandler, HTTPServer

import pytest

ROOT = pathlib.Path(__file__).resolve().parents[2]
WATCH = ROOT / "rig" / "watch"
LIB = ROOT / "rig" / "lib" / "rig-lease.sh"
sys.path.insert(0, str(WATCH))
import rig_lease_watch_decision as decision  # noqa: E402
import rig_lease_booking as rlb  # noqa: E402
import rig_lease_state as rls  # noqa: E402

NOW = datetime(2026, 12, 20, 16, 0, tzinfo=timezone.utc)  # 17:00 in Bratislava
PAST, AHEAD = "2026-01-05T10:00:00Z", "2099-01-01T00:00:00Z"


def _server_module():
    spec = importlib.util.spec_from_file_location("rig_lease_server_watch_test",
                                                  ROOT / "rig" / "lease" / "rig-lease-server.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


srv_mod = _server_module()


class Rig:
    """The lease server on a temp lockdir, the notify stand-in and the watch's state."""

    def __init__(self, tmp):
        self.lease, self.state, self.sent_file = str(tmp / "lock"), tmp / "state" / "watch" / "reported.json", tmp / "sent"
        self.word, self.stub = tmp / "word", tmp / "airuleset.py"
        self.word.write_text("sent 0")
        self.stub.write_text("import json, pathlib, sys\n"
                             f"word, code = pathlib.Path({str(self.word)!r}).read_text().split()\n"
                             f"calls = pathlib.Path({str(self.sent_file)!r})\n"
                             "seen = [json.loads(ln) for ln in calls.read_text().splitlines()] if calls.exists() else []\n"
                             "if any(c['args'][-1] == sys.argv[-1] and c['word'] != 'no-config' for c in seen):\n"
                             "    word, code = 'dedup', 0\n"
                             "calls.open('a').write(json.dumps({'args': sys.argv[1:], 'word': word}) + '\\n')\n"
                             "print(word); sys.exit(int(code))\n")
        self.server = srv_mod.make_server("127.0.0.1", 0, self.lease, 5400)
        self.url = f"http://127.0.0.1:{self.server.server_address[1]}/rig-lease.json"
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def close(self):
        self.server.shutdown()
        self.server.server_close()

    def hold(self, repo, run_id, until, resources="", reason="", declared="1800"):
        env = dict(os.environ, RIG_LEASE_DIR=self.lease, RIG_LEASE_RESOURCES=resources, RIG_LEASE_HOLDER_REASON=reason,
                   RIG_LEASE_HOLDER_DECLARED_HOLD_SECS=declared)
        r = subprocess.run(["bash", "-c", '. "$0"; rig_lease_acquire "$@"', str(LIB), repo, run_id, "", "e2e", until],
                           env=env, capture_output=True, text=True, timeout=60)
        assert r.returncode == 0, r.stdout + r.stderr

    def ask(self, run_id="77", hold=5400, at=None):
        rlb.record_ask(self.lease, repo="o/asker", run_id=run_id, job="e2e", kind="acquire", max_hold_s=hold,
                       reason="a longer soak", now=at)

    def check(self, url=None):
        env = dict(os.environ, RIG_LEASE_WATCH_URL=url or self.url, RIG_AIRULESET=str(self.stub),
                   RIG_LEASE_WATCH_STATE=str(self.state))
        return subprocess.run([sys.executable, str(WATCH / "rig_lease_watch.py")], capture_output=True, text=True,
                              timeout=60, env=env)

    def calls(self):
        """[(text, dedup key, answer)] of every call; each is exactly the notify form airuleset documents."""
        calls = [json.loads(ln) for ln in self.sent_file.read_text().splitlines()] if self.sent_file.exists() else []
        for c in (c["args"] for c in calls):
            assert c[:2] == ["notify", "--body"] and c[3] == "--dedup-key" and len(c) == 5, c
        return [(c["args"][2], c["args"][4], c["word"]) for c in calls]

    def sent(self):
        """[(text, dedup key)] of every call airuleset took (sent, or suppressed by its policy)."""
        return [(text, key) for text, key, word in self.calls() if word in ("sent", "suppressed")]


@pytest.fixture
def rig(tmp_path):
    r = Rig(tmp_path)
    yield r
    r.close()


# --- the whole check --------------------------------------------------------------------------------------

def test_a_free_rig_and_a_hold_in_time_are_one_journal_line_and_no_message(rig):
    r = rig.check()
    assert (r.returncode, r.stdout, r.stderr) == (0, "the rig is free, nobody asks: nothing to report\n", "")
    rig.hold("o/intime", "1", AHEAD)
    r = rig.check()
    assert r.returncode == 0 and r.stderr == ""
    assert r.stdout.startswith("hold o/intime#1 of the whole rig since ") and r.stdout.endswith(f"until {AHEAD}: in time\n")
    pathlib.Path(rig.lease, "holder.json").write_text("{torn")
    r = rig.check()
    assert r.returncode == 0 and r.stdout.endswith(": its end is not known\n"), r.stdout
    assert rig.sent() == [] and not rig.state.exists()


def test_each_overdue_holder_is_reported_once_and_the_one_in_time_is_not(rig):
    """Two holders on disjoint machines: only the one past ITS time is reported, once, however often the check
    runs; the top record alone (one of the two) would miss or blur it."""
    rig.hold("o/intime", "1", AHEAD, "resolume-snv")
    rig.hold("o/late", "2", PAST, "strih-snv,stream-snv", "the long soak")
    first, again = rig.check(), rig.check()
    assert (first.returncode, again.returncode) == (0, 0), first.stderr + again.stderr
    [(text, key)] = rig.sent()
    assert key.startswith("rig-lease-overdue:o/late#2:")
    assert text.startswith("Rig: late drží strih-snv, stream-snv dlhšie, než povedal: od ")
    assert text.endswith("mal skončiť 5.1. 11:00. Dôvod: the long soak")
    assert "hold o/late#2 of strih-snv, stream-snv since " in first.stdout and "reported (sent)" in first.stdout
    assert "hold o/intime#1 of resolume-snv since " in first.stdout and ": in time" in first.stdout
    assert "past its time, reported before" in again.stdout and "reported (" not in again.stdout


def test_the_whole_rigs_holder_past_its_time_is_reported_and_a_next_hold_of_the_same_run_is_a_new_one(rig):
    rig.hold("o/late", "2", PAST)
    assert rig.check().returncode == 0
    holder = pathlib.Path(rig.lease, "holder.json")
    record = json.loads(holder.read_text())
    holder.write_text(json.dumps(dict(record, acquired_at="2026-01-05T09:30:00Z")))
    assert rig.check().returncode == 0
    (one, key1), (two, key2) = rig.sent()
    assert one.startswith("Rig: late drží celý rig dlhšie, než povedal: od ") and one.endswith("Dôvod nepovedal.")
    assert key1 != key2 and key2 == "rig-lease-overdue:o/late#2:2026-01-05T09:30:00Z"


def test_a_run_that_keeps_asking_is_reported_once_and_a_longer_ask_again(rig):
    now = datetime.now(timezone.utc).replace(microsecond=0)
    for minutes in (3, 2, 1):  # a waiting client asks again and again: the ask's `at` moves
        rig.ask(at=now - timedelta(minutes=minutes))
        assert rig.check().returncode == 0
    [(text, key)] = rig.sent()
    assert text.startswith("Žiadosť o rig (") and "asker chce držať rig 90 min, bez súhlasu smie 15 min. " in text
    assert text.endswith("Dôvod: a longer soak")
    assert key == f"rig-lease-ask:o/asker#77:acquire:5400:{rls.format_ts(now - timedelta(minutes=3))}"
    rig.ask(hold=7200)
    assert rig.check().returncode == 0
    assert [k.split(":")[3] for _, k in rig.sent()] == ["5400", "7200"]


def test_an_answered_ask_is_forgotten_so_the_runs_next_one_is_reported(rig):
    rig.ask()
    rig.check()
    rlb.grant(rig.lease, repo="o/asker", max_hold_s=5400, reason="ok")  # the grant takes the ask away
    assert rig.check().returncode == 0
    assert json.loads(rig.state.read_text()) == {"reported": [], "tries": {}}
    rig.ask(at=datetime.now(timezone.utc) + timedelta(seconds=30))
    rig.check()
    assert len(rig.sent()) == 2


def test_a_policy_that_sends_nothing_counts_as_handed_over(rig):
    """airuleset answers `suppressed` for an owner who gets no such ping: its policy, not a failure to repeat."""
    rig.word.write_text("suppressed 0")
    rig.ask()
    first, again = rig.check(), rig.check()
    assert (first.returncode, again.returncode, len(rig.sent())) == (0, 0, 1)
    assert "reported (suppressed)" in first.stdout


@pytest.mark.parametrize("word", ["error 0", "no-config 0", "error 1"])
def test_a_report_not_handed_over_fails_the_check_and_is_tried_again_until_it_is(rig, word):
    """airuleset claims the dedup key before its POST and keeps the claim when that fails: the same key again
    answers `dedup` and nothing goes out, so each try has a key of its own."""
    rig.word.write_text(word)
    rig.hold("o/late", "2", PAST)
    for _ in range(2):
        r = rig.check()
        assert r.returncode == 1 and "NOT reported, the next check tries again: notify rc " in r.stderr
    assert rig.sent() == [] and len(rig.calls()) == 2
    rig.word.write_text("sent 0")
    r = rig.check()
    assert r.returncode == 0 and "reported (sent)" in r.stdout
    [(text, key)] = rig.sent()
    assert text.startswith("Rig: late drží ") and key.startswith("rig-lease-overdue:o/late#2:") and key.endswith(":3")
    assert "reported before" in rig.check().stdout and len(rig.calls()) == 3


def test_a_check_killed_in_its_send_is_no_report_handed_over(rig):
    """The unit's own time limit ends a check while notify hangs: nobody saw how that send ended. Its key is
    claimed, so the next check must not take `dedup` for an answer."""
    rig.hold("o/late", "2", PAST)
    claim = rig.stub.read_text()
    rig.stub.write_text(claim.replace("print(word)", "import os, signal, time; os.kill(os.getppid(), signal.SIGKILL); "
                                                     "time.sleep(1); print(word)").replace("'word': word", "'word': 'error'"))
    assert rig.check().returncode == -9
    rig.stub.write_text(claim)
    r = rig.check()
    assert r.returncode == 0 and "reported (sent)" in r.stdout and len(rig.sent()) == 1


def test_a_state_lost_after_a_failed_send_swallows_nothing(rig):
    rig.word.write_text("error 0")
    rig.hold("o/late", "2", PAST)
    assert rig.check().returncode == 1
    rig.state.unlink()
    rig.word.write_text("sent 0")
    assert rig.check().returncode == 1, "`dedup` for a key this check knows nothing of is no proof"
    assert rig.check().returncode == 0
    assert len(rig.sent()) == 1


def test_a_missing_airuleset_is_said(rig):
    rig.ask()
    rig.stub.unlink()
    r = rig.check()
    assert r.returncode == 1 and "NOT reported" in r.stderr and not rig.sent()


# --- a lease that is not read, a state that is lost -------------------------------------------------------

def test_a_lease_server_that_does_not_answer_is_said_and_fails(rig):
    rig.hold("o/late", "2", PAST)
    r = rig.check("http://127.0.0.1:9/rig-lease.json")
    assert r.returncode == 1 and r.stdout == "" and rig.sent() == []
    assert r.stderr.startswith("ERROR: the rig lease was not read from http://127.0.0.1:9/rig-lease.json: ")


@pytest.mark.parametrize("status, body", [(200, b"<html>"), (200, b"[]"), (200, b"{}"), (200, b"\xff\xfe"),
                                          (200, b'{"schema": 2, "held": false}'), (500, b"{}")])
def test_an_answer_that_is_no_lease_is_said_never_read_as_free(rig, status, body):
    class Odd(BaseHTTPRequestHandler):
        def do_GET(self):
            self.send_response(status)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *a):
            pass

    odd = HTTPServer(("127.0.0.1", 0), Odd)
    threading.Thread(target=odd.serve_forever, daemon=True).start()
    try:
        r = rig.check(f"http://127.0.0.1:{odd.server_address[1]}/rig-lease.json")
    finally:
        odd.shutdown()
        odd.server_close()
    assert r.returncode == 1 and r.stdout == "" and "the rig lease was not read" in r.stderr


@pytest.mark.parametrize("lost", ["gone", "torn", "other"])
def test_a_lost_state_reports_once_more_and_never_crashes(rig, lost):
    rig.hold("o/late", "2", PAST)
    rig.check()
    if lost == "gone":
        rig.state.unlink()
    else:
        rig.state.write_text({"torn": '{"reported": [', "other": '{"reported": 5}'}[lost])
    codes = [rig.check().returncode for _ in range(3)]
    assert (codes, len(rig.sent())) == ([1, 0, 0], 2), "its first key is taken, its second goes out, then it is known"
    assert os.listdir(rig.state.parent) == ["reported.json"], "written atomically: no temp file left"


def test_a_state_that_cannot_be_written_sends_nothing_and_says_so(rig):
    """Else an ask whose `at` moves would go out every minute."""
    rig.ask()
    rig.state.parent.parent.write_text("a file where the dir should be")
    r = rig.check()
    assert r.returncode == 1 and f"the state {rig.state} cannot be written" in r.stderr and rig.sent() == []


# --- the decision -----------------------------------------------------------------------------------------

def _doc(**keys):
    return {"schema": 1, "held": True, "asks": [], **keys}


def _holder(**keys):
    return {"repo": "o/late", "run_id": "2", "acquired_at": "2026-12-20T13:02:00Z", "overdue": True,
            "expected_release_at": "2026-12-20T14:17:00Z", "resources": ["strih-pp"], "stale": False,
            "reason": "x", "declared_hold_s": 4500, **keys}


def test_a_dead_holder_past_its_time_says_it_no_longer_beats():
    [r] = decision.decide(_doc(holders=[_holder(stale=True)]), set()).reports
    assert r.text == ("Rig: late drží strih-pp dlhšie, než povedal: od 20.12. 14:02, mal skončiť 20.12. 15:17. "
                      "Už sa neozýva. Dôvod: x")


@pytest.mark.parametrize("stale", [False, True])
def test_a_holder_that_declared_no_hold_is_never_said_to_be_past_one(stale):
    """Its release rolls forward with every beat, so it is past it only because the beats stopped."""
    [r] = decision.decide(_doc(holders=[_holder(declared_hold_s=None, stale=stale)]), set()).reports
    assert r.text == "Rig: late drží strih-pp od 20.12. 14:02, koniec neudal a už sa neozýva. Dôvod: x"
    beating = decision.decide(_doc(holders=[_holder(declared_hold_s=None, overdue=False)]), {r.id}).lines
    assert beating[0].endswith(": no end given, reported before")


def test_a_hold_extended_after_its_report_is_not_reported_again():
    held = decision.decide(_doc(holders=[_holder()]), set())
    ids = {r.id for r in held.reports}
    extended = decision.decide(_doc(holders=[_holder(overdue=False, expected_release_at="2026-12-20T18:00:00Z")]), ids)
    assert extended.reports == [] and extended.kept == ids
    late = decision.decide(_doc(holders=[_holder(expected_release_at="2026-12-20T18:00:00Z")]), extended.kept)
    assert late.reports == [] and late.lines[0].endswith("past its time, reported before")


def test_an_extend_outside_a_repos_hours_names_both():
    ask = {"repo": "o/asker", "run_id": "7", "kind": "extend", "max_hold_s": 7200, "ceiling_s": 4500, "reason": "r",
           "window": "00:00-07:00 Europe/Bratislava", "at": "2026-12-20T03:30:00Z"}
    [r] = decision.decide({"schema": 1, "held": False, "asks": [ask]}, set()).reports
    assert r.text == ("Žiadosť o rig (20.12. 04:30): asker chce predĺžiť držanie rigu na 120 min, bez súhlasu smie "
                      "75 min, len 00:00-07:00. Dôvod: r")


def test_an_answer_without_its_holders_is_told_by_its_top(tmp_path):
    """The server's answer when it cannot read its resource table: the v1 keys and the holder's own, no list."""
    lease = tmp_path / "lock"
    lease.mkdir()
    (lease / "holder.json").write_text(json.dumps({"repo": "o/late", "run_id": "2", "acquired_at": PAST,
                                                   "expected_release_at": PAST, "reason": "x", "declared_hold_s": 60}))
    (lease / "heartbeat").touch()
    doc = rls.degraded_view(str(lease), NOW, 5400, None)
    assert "holders" not in doc
    [r] = decision.decide(doc, set()).reports
    assert r.dedup_key == f"rig-lease-overdue:o/late#2:{PAST}" and "mal skončiť" in r.text
    assert decision.decide(rls.degraded_view(str(tmp_path / "none"), NOW, 5400, None), set()).reports == []


# --- the units --------------------------------------------------------------------------------------------

def _unit(name):
    unit = configparser.ConfigParser(interpolation=None, strict=False)
    unit.optionxform = str
    unit.read(ROOT / "rig" / "units" / name)
    return unit


def test_the_timer_runs_the_one_check_every_minute_and_only_it_is_enabled():
    service, timer = _unit("rig-lease-watch.service"), _unit("rig-lease-watch.timer")
    assert timer["Timer"]["OnCalendar"] == "minutely" and timer["Install"]["WantedBy"] == "timers.target"
    assert "Unit" not in timer["Timer"], "a timer starts the service of its own name"
    assert service["Service"]["Type"] == "oneshot" and "Install" not in service
    assert int(service["Service"]["TimeoutStartSec"]) > 0
    assert service["Service"]["ExecStart"].endswith("/opt/rig-live/current/watch/rig_lease_watch.py")
