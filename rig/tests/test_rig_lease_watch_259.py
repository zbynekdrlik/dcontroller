"""dcontroller#259 -- the lease watch: a hold past its declared time and a new ask each go to one session that can
act, over airuleset's peer channel; the owner gets a line only for a hold no session took for 30 minutes
(airuleset#1498), and every decision is in the journal.

The script runs as its unit runs it (a process of its own) against the REAL rig-lease-server on a temp lease dir,
whose holders and asks are the lease client's and the booking module's own. Only airuleset's two commands are
stand-ins, with the real ones' answers (read and run 20.12.2026): `peer_channel.py send` says on stderr whether a
live session took the text and ends with 0 only then; `airuleset.py notify` prints its word last. Nothing here reads
dev1's lease, sends a message or writes the account's state (conftest.py). Time passes by moving the times in the
state back (`Rig.later`)."""
from __future__ import annotations

import configparser
import importlib.util
import json
import os
import pathlib
import shutil
import subprocess
import sys
import threading
import time
from zoneinfo import ZoneInfo
from datetime import datetime, timedelta, timezone
from http.server import BaseHTTPRequestHandler, HTTPServer

import pytest

from watch_stands import NOTIFY_STUB, PEER_STUB

ROOT = pathlib.Path(__file__).resolve().parents[2]
WATCH = ROOT / "rig" / "watch"
LIB = ROOT / "rig" / "lib" / "rig-lease.sh"
sys.path.insert(0, str(WATCH))
import rig_lease_watch as watch  # noqa: E402
import rig_lease_watch_decision as decision  # noqa: E402
import rig_watch_common as common  # noqa: E402
import rig_lease_booking as rlb  # noqa: E402
import rig_lease_state as rls  # noqa: E402

NOW = datetime(2026, 12, 20, 16, 0, tzinfo=timezone.utc)  # 17:00 in Bratislava
PAST, AHEAD = "2026-01-05T10:00:00Z", "2099-01-01T00:00:00Z"
CLEAR = ["notify", "--clear-owner-notice", "rig-lease-overdue"]


def _server_module():
    spec = importlib.util.spec_from_file_location("rig_lease_server_watch_test",
                                                  ROOT / "rig" / "lease" / "rig-lease-server.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


srv_mod = _server_module()


class Rig:
    """The lease server on a temp lockdir, the two stand-ins and the watch's state."""

    def __init__(self, tmp):
        self.lease, self.state, self.air = str(tmp / "lock"), tmp / "state" / "watch" / "reported.json", tmp / "air"
        self.pace = tmp / "state" / "pace" / "pace.json"
        self.air.mkdir()
        (self.air / "peer_channel.py").write_text(PEER_STUB)
        (self.air / "airuleset.py").write_text(NOTIFY_STUB)
        self.answers("suppressed 0")
        self.sessions()
        self.server = srv_mod.make_server("127.0.0.1", 0, self.lease, 5400)
        self.url = f"http://127.0.0.1:{self.server.server_address[1]}/rig-lease.json"
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def close(self):
        self.server.shutdown()
        self.server.server_close()

    def sessions(self, *live, **how):
        """The projects with a live session, and how the named others answer (`kill` ends the check itself)."""
        (self.air / "sessions").write_text(json.dumps({**{p.replace("_", "-"): h for p, h in how.items()},
                                                       **dict.fromkeys(live, "live")}))

    def answers(self, word):
        (self.air / "word").write_text(word)

    def hold(self, repo, run_id, until, resources="", reason="", declared="1800"):
        env = dict(os.environ, RIG_LEASE_DIR=self.lease, RIG_LEASE_RESOURCES=resources, RIG_LEASE_HOLDER_REASON=reason,
                   RIG_LEASE_HOLDER_DECLARED_HOLD_SECS=declared)
        r = subprocess.run(["bash", "-c", '. "$0"; rig_lease_acquire "$@"', str(LIB), repo, run_id, "", "e2e", until],
                           env=env, capture_output=True, text=True, timeout=60)
        assert r.returncode == 0, r.stdout + r.stderr

    def extend(self, until):
        holder = pathlib.Path(self.lease, "holder.json")
        holder.write_text(json.dumps(dict(json.loads(holder.read_text()), expected_release_at=until)))

    def free(self):
        shutil.rmtree(self.lease)

    def ask(self, run_id="77", hold=5400, at=None):
        rlb.record_ask(self.lease, repo="o/asker", run_id=run_id, job="e2e", kind="acquire", max_hold_s=hold,
                       reason="a longer soak", atoms=["stream-snv", "strih-snv"], now=at)

    def env(self):
        return dict(RIG_LEASE_WATCH_URL=self.url, RIG_LEASE_WATCH_STATE=str(self.state), RIG_WATCH_PACE=str(self.pace),
                    RIG_PEER_CHANNEL=str(self.air / "peer_channel.py"), RIG_AIRULESET=str(self.air / "airuleset.py"),
                    RIG_DCONTROLLER_CHECKOUT="/a/checkout")

    def check(self, url=None):
        env = dict(os.environ, **self.env())
        return subprocess.run([sys.executable, str(WATCH / "rig_lease_watch.py")], capture_output=True, text=True,
                              timeout=60, env=dict(env, RIG_LEASE_WATCH_URL=url or self.url))

    def later(self, minutes):
        """MINUTES pass: every time in the state and in the pace lies that much further back."""
        def back(v):
            if isinstance(v, dict):
                return {k: back(x) for k, x in v.items()}
            if isinstance(v, list):
                return [back(x) for x in v]
            return v - 60 * minutes if isinstance(v, int) else v
        for f in (self.state, self.pace):
            if f.exists():
                f.write_text(json.dumps(back(json.loads(f.read_text()))))

    def _calls(self, name):
        calls = self.air / name
        return [json.loads(ln) for ln in calls.read_text().splitlines()] if calls.exists() else []

    def told(self):
        """[(receiver, text)] of every message tried; each is exactly the call airuleset documents."""
        calls = self._calls("peer-calls")
        for c in calls:
            assert c["args"][:4] == ["send", "--project", "dcontroller", "--to"] and len(c["args"]) == 5, c
            assert c["isolated"] == 1, "python3 -I"
        return [(c["args"][4], c["text"]) for c in calls]

    def receivers(self):
        return [to for to, _ in self.told()]

    def owner(self):
        """Every call for the owner's line: its text, or None for a clearing."""
        out = []
        for c in self._calls("notify-calls"):
            assert c[-2:] == ["--cwd", "/a/checkout"], c
            if c[:-2] == CLEAR:
                out.append(None)
            else:
                assert c[:2] == ["notify", "--body"] and c[3:-2] == ["--owner-notice", "rig-lease-overdue"], c
                out.append(c[2])
        return out


@pytest.fixture
def rig(tmp_path):
    r = Rig(tmp_path)
    yield r
    r.close()


@pytest.fixture
def known(rig):
    """A rig whose watch ran before: the first check of all clears the owner's line once."""
    assert rig.check().returncode == 0 and rig.owner() == [None]
    (rig.air / "notify-calls").unlink()
    return rig


def errors(r):
    return [ln for ln in r.stderr.splitlines() if ln.startswith("ERROR: ")]


# --- what is reported -------------------------------------------------------------------------------------

def test_a_free_rig_and_a_hold_in_time_are_one_journal_line_and_no_message(known):
    r = known.check()
    assert (r.returncode, r.stdout, r.stderr) == (0, "the rig is free, nobody asks: nothing to report\n", "")
    known.hold("o/intime", "1", AHEAD)
    r = known.check()
    assert r.returncode == 0 and r.stderr == ""
    assert r.stdout.startswith("hold o/intime#1 of the whole rig since ") and r.stdout.endswith(f"until {AHEAD}: in time\n")
    pathlib.Path(known.lease, "holder.json").write_text("{torn")
    r = known.check()
    assert r.returncode == 0 and r.stdout.endswith(": its end is not known\n"), r.stdout
    assert known.told() == [] and known.owner() == []


def test_each_overdue_holder_is_told_once_and_the_one_in_time_is_not(known):
    """Two holders on disjoint machines: only the one past ITS time is told, once, however often the check runs;
    the top record alone (one of the two) would miss or blur it."""
    known.sessions("late", "intime", "dcontroller")
    known.hold("o/intime", "1", AHEAD, "resolume-snv")
    known.hold("o/late", "2", PAST, "strih-snv,stream-snv", "the long soak")
    first, again = known.check(), known.check()
    assert (first.returncode, again.returncode) == (0, 0), first.stderr + again.stderr
    [(to, text)] = known.told()
    assert to == "late"
    assert text.startswith("Rig lease overdue: late (run 2) holds strih-snv, stream-snv since ")
    assert 'min past the end it declared (5.1. 11:00). Its reason: "the long soak". Please release it now, or ' in text
    assert "hold o/late#2 of strih-snv, stream-snv since " in first.stdout and ": taken by late\n" in first.stdout
    assert "hold o/intime#1 of resolume-snv since " in first.stdout and ": in time" in first.stdout
    assert "past its time, reported before" in again.stdout and "taken by" not in again.stdout
    assert known.owner() == []


def test_a_next_hold_of_the_same_run_is_a_new_report(known):
    known.sessions("late", "dcontroller")
    known.hold("o/late", "2", PAST)
    assert known.check().returncode == 0
    holder = pathlib.Path(known.lease, "holder.json")
    holder.write_text(json.dumps(dict(json.loads(holder.read_text()), acquired_at="2026-01-05T09:30:00Z")))
    assert known.check().returncode == 0
    (_, one), (_, two) = [t for t in known.told() if "overdue" in t[1]]   # the second is longer than given, too
    assert one.startswith("Rig lease overdue: late (run 2) holds the whole rig since ") and "It gave no reason." in one
    assert "since 5.1. 10:30 " in two


def test_a_run_that_keeps_asking_is_told_once_and_a_longer_ask_again(known):
    known.sessions("dcontroller")
    now = datetime.now(timezone.utc).replace(microsecond=0)
    for minutes in (3, 2, 1):  # a waiting client asks again and again: the ask's `at` moves
        known.ask(at=now - timedelta(minutes=minutes))
        assert known.check().returncode == 0
    [(to, text)] = known.told()
    assert to == "dcontroller" and text.startswith("Rig lease ask: asker (run 77) wants to hold stream-snv, strih-snv for 90 min ")
    assert "without a booking it may hold it for 15 min" in text and 'Its reason: "a longer soak".' in text
    known.ask(hold=7200)
    assert known.check().returncode == 0
    assert [t.split(" for ")[1].split(" min")[0] for _, t in known.told()] == ["90", "120"]


def test_an_answered_ask_is_forgotten_so_the_runs_next_one_is_told(known):
    known.sessions("dcontroller")
    known.ask()
    known.check()
    rlb.grant(known.lease, repo="o/asker", max_hold_s=5400, reason="ok", atoms=["stream-snv", "strih-snv"])  # the grant takes the ask away
    assert known.check().returncode == 0
    known.ask(at=datetime.now(timezone.utc) + timedelta(seconds=30))
    known.check()
    assert known.receivers() == ["dcontroller", "dcontroller"]


# --- who is told ------------------------------------------------------------------------------------------

@pytest.mark.parametrize("repo, live, tried", [
    ("o/late", ["late", "dcontroller"], ["late"]),
    ("o/late", ["dcontroller"], ["late", "dcontroller"]),
    ("o/late", [], ["late", "dcontroller"]),
    ("zbynekdrlik/camera-box", ["mediabox", "dcontroller"], ["mediabox"]),  # its name until 29.12.2026 (#427)
    ("zbynekdrlik/dcontroller", ["dcontroller"], ["dcontroller"]),
    ("zbynekdrlik/dcontroller", [], ["dcontroller"]),
    ("", ["dcontroller"], ["dcontroller"]),
])
def test_an_overdue_hold_goes_to_its_project_then_to_dcontroller(known, repo, live, tried):
    known.sessions(*live, "mediabox")
    known.hold(repo, "2", PAST)
    r = known.check()
    assert known.receivers() == tried
    if live:
        assert (r.returncode, r.stderr) == (0, "") and f": taken by {tried[-1]}" in r.stdout
        assert known.check().returncode == 0 and known.receivers() == tried, "taken is never sent again"
    else:
        assert r.returncode == 1 and len(errors(r)) == 1 and "nobody took it" in r.stderr
        assert all(f"{to}: {to} has no live session" in r.stderr for to in tried)


@pytest.mark.parametrize("live, told", [(["mediabox", "dcontroller", "asker"], True), (["mediabox", "asker"], False)])
def test_an_ask_goes_to_dcontroller_alone(known, live, told):
    """dcontroller allots the rig (owner 30.12.2026, #445); until then mediabox was asked first."""
    known.sessions(*live)
    known.ask()
    r = known.check()
    assert known.receivers() == ["dcontroller"]
    assert r.returncode == (0 if told else 1) and len(errors(r)) == r.returncode


def test_a_holder_whose_project_has_no_link_is_dcontrollers(known):
    known.sessions("dcontroller", late="no link")
    known.hold("o/late", "2", PAST)
    r = known.check()
    assert r.returncode == 0 and known.receivers() == ["late", "dcontroller"]
    assert ": taken by dcontroller (late: late is not linked with dcontroller (peer-links.json))" in r.stdout
    [(_, first), (_, second)] = known.told()
    assert "Please release it now" in first and "it reached no session of the holder" in second


# --- the owner, 30 minutes later --------------------------------------------------------------------------

def test_a_hold_nobody_took_is_tried_on_within_the_limit_and_the_owners_after_30_minutes(known):
    known.hold("o/late", "2", PAST)
    tries, notices, codes = [], [], []
    for minute in range(43):
        before, shown = len(known.told()), len(known.owner())
        r = known.check()
        tries += [(minute, to) for to in known.receivers()[before:]]
        notices += [(minute, text) for text in known.owner()[shown:]]
        codes.append((r.returncode, len(errors(r))))
        known.later(1)
    for to in ("late", "dcontroller"):
        minutes = [m for m, t in tries if t == to]
        assert minutes[:4] == [0, 1, 2, 10] and minutes[-1] >= 40, "tried on, also once the owner has it"
        assert all(sum(m <= x < m + 10 for x in minutes) <= 3 for m in minutes), "half of the receiver's 6 per 10 min"
    [(minute, text)] = notices
    assert minute == 30 and text.startswith("Rig je obsadený dlhšie, než bolo povedané, ")
    assert "late drží celý rig od " in text and "koniec mal byť 5.1. 11:00" in text
    assert codes == [(1, 1)] * 30 + [(0, 0)] * 13, "undelivered is an ERROR and exit 1 until somebody has it"


def _with_the_owner(rig):
    rig.hold("o/late", "2", PAST)
    assert rig.check().returncode == 1
    rig.later(30)
    r = rig.check()
    assert r.returncode == 0 and "the owner has it" in r.stdout
    [text] = rig.owner()
    assert text
    rig.later(10)


@pytest.mark.parametrize("how", ["released", "extended", "taken"])
def test_the_owners_line_is_cleared_as_soon_as_nothing_is_his(known, how):
    _with_the_owner(known)
    if how == "released":
        known.free()
    elif how == "extended":
        known.extend(AHEAD)
    else:
        known.sessions("late")
    r = known.check()
    assert r.returncode == 0 and known.owner()[1:] == [None], r.stdout + r.stderr
    assert known.check().returncode == 0 and len(known.owner()) == 2, "cleared once"


def test_the_owners_line_names_the_holds_still_his(known):
    known.hold("o/late", "2", PAST, "strih-snv")
    known.hold("o/slow", "3", PAST, "resolume-snv")
    known.check()
    known.later(30)
    assert known.check().returncode == 0
    known.sessions("late")
    known.later(10)
    assert known.check().returncode == 0
    both, one = known.owner()
    assert "late drží strih-snv" in both and "slow drží resolume-snv" in both
    assert "late drží" not in one and "slow drží resolume-snv" in one


def test_a_clearing_that_failed_is_said_and_tried_again(known):
    _with_the_owner(known)
    known.free()
    known.answers("x 1")
    r = known.check()
    assert r.returncode == 1 and len(errors(r)) == 1 and "the owner's line was not cleared" in r.stderr
    known.answers("suppressed 0")
    assert known.check().returncode == 0 and known.owner()[1:] == [None, None]


@pytest.mark.parametrize("word", ["error 0", "no-config 0", "x 1"])
def test_an_owners_line_that_did_not_go_up_is_said_and_tried_again_within_the_pace(known, word):
    known.hold("o/late", "2", PAST)
    known.check()
    known.later(30)
    known.answers(word)
    for _ in range(5):
        r = known.check()
        assert r.returncode == 1 and "the owner's line was not put up" in r.stderr
    assert len(known.owner()) == 3
    known.answers("suppressed 0")
    known.later(10)
    assert known.check().returncode == 0 and len(known.owner()) == 4


def test_an_ask_never_reaches_the_owner(known):
    known.ask()
    known.check()
    known.later(45)
    r = known.check()
    assert r.returncode == 1 and len(errors(r)) == 1 and known.owner() == []
    assert known.receivers() == ["dcontroller"] * 2


# --- the receiver's limit ---------------------------------------------------------------------------------

def test_many_asks_at_once_leave_half_of_the_receivers_limit(known):
    known.sessions("dcontroller")
    for run in range(5):
        known.ask(run_id=str(run))
    r = known.check()
    assert known.receivers() == ["dcontroller"] * 3
    assert r.returncode == 1 and len(errors(r)) == 2
    known.later(10)
    assert known.check().returncode == 0 and known.receivers()[3:] == ["dcontroller"] * 2
    assert len(set(known.told())) == 5, "each ask once"


def test_the_pace_is_one_for_every_watch_of_the_rig(known):
    """The alarm watch sends to the same sessions: two paces of half the limit each would take all of it."""
    now = int(time.time())
    known.pace.parent.mkdir(parents=True, exist_ok=True)
    known.pace.write_text(json.dumps({"late": [now - 60] * 3, "dcontroller": [now - 60]}))
    known.sessions("late", "dcontroller")
    known.hold("o/late", "2", PAST)
    r = known.check()
    assert r.returncode == 0 and known.receivers() == ["dcontroller"]
    assert ": taken by dcontroller (late: tried 3 times in the last 10 minutes)" in r.stdout
    left = json.loads(known.pace.read_text())
    assert [len(left[to]) for to in ("late", "dcontroller")] == [3, 2], "its own try counts for the others"


def test_a_session_that_did_not_take_one_report_is_not_asked_for_the_next_in_the_same_check(known):
    known.ask(run_id="1")
    known.ask(run_id="2")
    r = known.check()
    assert known.receivers() == ["dcontroller"] and len(errors(r)) == 2


# --- an extended hold -------------------------------------------------------------------------------------

def test_a_hold_extended_while_nobody_took_it_is_told_when_it_is_late_again(known):
    known.hold("o/late", "2", PAST)
    for _ in range(2):
        assert known.check().returncode == 1
    known.extend(AHEAD)
    r = known.check()
    assert r.returncode == 0 and r.stderr == "" and r.stdout.endswith(": in time\n")
    known.later(60)
    known.extend(PAST)
    assert known.check().returncode == 1 and known.owner() == [], "late again: the 30 minutes start again"
    known.sessions("late")
    r = known.check()
    assert r.returncode == 0 and ": taken by late\n" in r.stdout and known.owner() == []


# --- a command that fails, a check that is killed ---------------------------------------------------------

def test_a_hung_peer_channel_is_ended_and_the_next_receiver_asked(known, monkeypatch, capsys):
    assert common.PEER_TIMEOUT_S >= 20, "a hung session can hold the real one for 12 s"
    monkeypatch.setattr(common, "PEER_TIMEOUT_S", 1)
    for name, value in known.env().items():
        monkeypatch.setenv(name, value)
    known.sessions("dcontroller", late="hang")
    known.hold("o/late", "2", PAST)
    start = time.monotonic()
    assert watch.main() == 0 and time.monotonic() - start < 20
    assert known.receivers() == ["late", "dcontroller"]
    assert ": taken by dcontroller (late: no answer within 1 s)" in capsys.readouterr().out


def test_a_hung_notify_is_ended_and_said(known, monkeypatch, capsys):
    monkeypatch.setattr(common, "NOTIFY_TIMEOUT_S", 1)
    for name, value in known.env().items():
        monkeypatch.setenv(name, value)
    known.hold("o/late", "2", PAST)
    known.check()
    known.later(30)
    known.answers("hang 0")
    start = time.monotonic()
    assert watch.main() == 1 and time.monotonic() - start < 20
    assert "the owner's line was not put up, the next check tries again: no answer within 1 s" in capsys.readouterr().err


def test_a_check_killed_in_its_send_loses_nothing_and_repeats_within_the_pace(known):
    """The unit's own limit or a reboot ends a check while the text is on its way: nobody saw whether it arrived."""
    known.sessions(late="kill")
    known.hold("o/late", "2", PAST)
    assert [known.check().returncode for _ in range(5)] == [-9, -9, -9, 1, 1]
    assert known.receivers() == ["late"] * 3 + ["dcontroller"] * 2
    known.sessions("late")
    known.later(10)
    assert known.check().returncode == 0 and known.receivers()[-1] == "late"


@pytest.mark.parametrize("how", ["released", "extended", "taken"])
def test_a_check_killed_while_the_owners_line_goes_up_never_leaves_it_there(known, how):
    """notify has recorded the line, and the check ends before it can note that."""
    known.hold("o/late", "2", PAST)
    known.check()
    known.later(30)
    known.answers("kill 0")
    assert known.check().returncode == -9 and len(known.owner()) == 1
    known.answers("suppressed 0")
    known.later(10)
    if how == "released":
        known.free()
    elif how == "extended":
        known.extend(AHEAD)
    else:
        known.sessions("late")
    assert known.check().returncode == 0 and known.owner()[1:] == [None]
    assert known.check().returncode == 0 and len(known.owner()) == 2, "cleared once"


def test_a_clock_set_back_neither_stops_the_tries_nor_puts_the_owner_off(known):
    known.hold("o/late", "2", PAST)
    for _ in range(3):
        known.check()
    known.later(-120)  # the state's times are two hours ahead now
    assert known.check().returncode == 1 and known.receivers().count("late") == 4, "a try ahead of now does not count"
    known.later(30)
    assert known.check().returncode == 0 and len(known.owner()) == 1, "30 minutes from now, not from then"


def test_missing_commands_are_said(known):
    known.hold("o/late", "2", PAST)
    for name in ("peer_channel.py", "airuleset.py"):
        (known.air / name).unlink()
    assert known.check().returncode == 1
    known.later(30)
    r = known.check()
    assert r.returncode == 1 and len(errors(r)) == 2 and "No such file" in r.stderr


# --- a lease that is not read, a state that is lost -------------------------------------------------------

def test_a_lease_server_that_does_not_answer_is_said_and_fails(rig):
    rig.hold("o/late", "2", PAST)
    r = rig.check("http://127.0.0.1:9/rig-lease.json")
    assert r.returncode == 1 and r.stdout == "" and rig.told() == []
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


@pytest.mark.parametrize("lost", ["gone", "torn", "other", "old"])
def test_a_lost_state_tells_once_more_and_never_crashes(known, lost):
    known.sessions("late")
    known.hold("o/late", "2", PAST)
    known.check()
    if lost == "gone":
        known.state.unlink()
    else:
        known.state.write_text({"torn": '{"taken": [', "other": '{"taken": 5}',
                                "old": '{"reported": ["x"], "tries": {"y": 2}}'}[lost])
    assert [known.check().returncode for _ in range(3)] == [0, 0, 0]
    assert known.receivers() == ["late", "late"]
    assert os.listdir(known.state.parent) == ["reported.json"], "written atomically: no temp file left"


def test_a_state_lost_while_the_owner_has_the_line_never_leaves_it_there(known):
    _with_the_owner(known)
    known.state.unlink()
    known.free()
    assert known.check().returncode == 0 and known.check().returncode == 0
    assert known.owner()[1:] == [None]


@pytest.mark.parametrize("which", ["state", "pace"])
def test_a_state_or_a_pace_that_cannot_be_written_sends_nothing_and_says_so(rig, which):
    """Else the same report would go out every minute."""
    rig.sessions("dcontroller")
    rig.ask()
    parent = getattr(rig, which).parent
    parent.parent.mkdir(exist_ok=True)
    parent.write_text("a file where the dir should be")
    r = rig.check()
    assert r.returncode == 1 and f"the state {rig.state} or the pace cannot be written" in r.stderr and rig.told() == []


# --- the decision -----------------------------------------------------------------------------------------

def _doc(**keys):
    return {"schema": 1, "held": True, "asks": [], **keys}


def _holder(**keys):
    return {"repo": "o/late", "run_id": "2", "acquired_at": "2026-12-20T13:02:00Z", "overdue": True, "ttl_s": -2610,
            "expected_release_at": "2026-12-20T14:17:00Z", "resources": ["strih-pp"], "stale": False,
            "heartbeat_age_s": 1500, "reason": "x", "declared_hold_s": 4500, **keys}


LOOK = " Look at `holders` in http://dev1:8890/rig-lease.json (the rig server)."


def test_the_text_is_the_ask_for_each_receiver():
    [r] = decision.decide(_doc(holders=[_holder(stale=True)]), set()).reports
    facts = ("Rig lease overdue: late (run 2) holds strih-pp since 20.12. 14:02 (local time), 43 min past the end it "
             'declared (20.12. 15:17). It no longer beats. Its reason: "x".')
    assert r.messages == (
        ("late", facts + " Please release it now, or extend it if that run still needs the rig: it keeps every other "
                         "job off these machines." + LOOK),
        ("dcontroller", facts + " You get this because it reached no session of the holder: please find out whether that "
                                "run still works, and have the lease released or extended." + LOOK))
    assert r.owner == "late drží strih-pp od 20.12. 14:02, koniec mal byť 20.12. 15:17"


@pytest.mark.parametrize("stale", [False, True])
def test_a_holder_that_declared_no_hold_is_never_said_to_be_past_one(stale):
    """Its release rolls forward with every beat, so it is past it only because the beats stopped."""
    [r] = decision.decide(_doc(holders=[_holder(declared_hold_s=None, stale=stale)]), set()).reports
    assert r.messages[0][1].startswith(
        "Rig lease overdue: late (run 2) holds strih-pp since 20.12. 14:02 (local time). It declared no end and no "
        'longer beats (last 25 min ago). Its reason: "x". Please release it now')
    assert r.owner == "late drží strih-pp od 20.12. 14:02, koniec neudal a už sa neozýva"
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
           "window": "00:00-07:00 Europe/Bratislava", "at": "2026-12-20T03:30:00Z", "resources": ["stream-snv"]}
    [r] = decision.decide({"schema": 1, "held": False, "asks": [ask]}, set()).reports
    facts = ("Rig lease ask: asker (run 7) wants to extend its hold of stream-snv to 120 min (refused 20.12. 04:30 local "
             "time; without a booking it may hold it for 75 min, only 00:00-07:00). Its reason: \"r\".")
    look = LOOK.replace("holders", "asks")
    assert r.messages == (("dcontroller", facts + " You allot the rig: answer that project with its hours (rig_lease_booking.py "
                                                  "grant --repo o/asker --run-id 7 --resources stream-snv --max-hold-s "
                                                  "7200 on dev1) or say why not now and when." + look),)
    assert r.owner is None


def test_an_ask_under_a_projects_old_name_says_the_repository_a_booking_has_to_name():
    """A booking serves the repository as the run says it, so a grant for the project's name of today opens nothing."""
    ask = {"repo": "zbynekdrlik/camera-box", "run_id": "7", "kind": "acquire", "max_hold_s": 7200, "ceiling_s": 4500,
           "reason": "r", "at": "2026-12-20T03:30:00Z"}
    [r] = decision.decide({"schema": 1, "held": False, "asks": [ask]}, set()).reports
    to, text = r.messages[0]
    assert to == "dcontroller" and text.startswith("Rig lease ask: mediabox (run 7) ")
    assert " grant --repo zbynekdrlik/camera-box --resources all --max-hold-s 7200 on dev1" in text, "no run: it is no longer hold"
    assert "wants to hold the whole rig for 120 min" in text


def test_a_holders_words_cannot_break_a_command_or_the_journal():
    """A NUL in an argument is a ValueError, a lone surrogate on stdin too, a line break a second journal line."""
    odd = _holder(repo="o/la\x00te\n", run_id="2\nERROR: x", reason="a\x00b\ud800c\nd" + "e" * 5000)
    [r] = decision.decide(_doc(holders=[odd]), set()).reports
    for text in (r.line, r.id, r.owner, *(t for m in r.messages for t in m)):
        assert text.isprintable() and len(text) < 1200, text


def test_an_answer_without_its_holders_is_told_by_its_top(tmp_path):
    """The server's answer when it cannot read its resource table: the v1 keys and the holder's own, no list."""
    lease = tmp_path / "lock"
    lease.mkdir()
    (lease / "holder.json").write_text(json.dumps({"repo": "o/late", "run_id": "2", "acquired_at": PAST,
                                                   "expected_release_at": "2026-12-20T15:30:00Z", "reason": "x",
                                                   "declared_hold_s": 60}))
    (lease / "heartbeat").touch()
    doc = rls.degraded_view(str(lease), NOW, 5400, None)
    assert "holders" not in doc
    [r] = decision.decide(doc, set()).reports
    assert r.messages[0][0] == "late" and "holds the whole rig since 5.1. 11:00 (local time), 30 min past" in r.messages[0][1]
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
    # Every receiver there is today (the rig's three holders and dcontroller) hung, and notify as well.
    worst = common.READ_TIMEOUT_S + 4 * common.PEER_TIMEOUT_S + common.NOTIFY_TIMEOUT_S
    assert int(service["Service"]["TimeoutStartSec"]) > worst
    assert service["Service"]["ExecStart"].endswith("/opt/rig-live/current/watch/rig_lease_watch.py")


# --- a hold that goes on longer than given (#447) ---------------------------------------------------------

SINCE = datetime(2026, 12, 30, 11, 56, 24, tzinfo=timezone.utc)
CLIENT = {"repo": "mediabox", "run_id": "heat", "acquired_at": "2026-12-30T11:56:24Z", "overdue": False, "ttl_s": 900,
          "expected_release_at": "2026-12-30T13:35:00Z", "resources": ["stream-snv"], "stale": False, "heartbeat_age_s": 18,
          "reason": None, "declared_hold_s": None}
BOOKED = {"id": "b", "repo": "zbynekdrlik/mediabox", "run_id": None, "resources": ["stream-snv"], "from": "2026-12-30T11:35:00Z",
          "max_hold_s": 2700, "used_by": None, "expires_at": "2026-12-30T15:35:00Z"}


def _after(minutes, holder=(), bookings=(BOOKED,), taken=(), /, **doc):
    now = (SINCE + timedelta(minutes=minutes)).strftime("%Y-%m-%dT%H:%M:%SZ")
    return decision.decide({**_doc(holders=[dict(CLIENT, **dict(holder))], bookings=list(bookings), now=now), **doc}, set(taken))


def test_a_hold_longer_than_its_booking_is_told_to_dcontroller_once():
    """mediabox on 30.12.2026: 99 minutes with a booking for 45, taken with the shared client, which asks nobody."""
    assert _after(46).reports == [], "a minute of slack"
    [r] = _after(46.1).reports
    assert r.messages == ((
        "dcontroller", "Rig lease longer than given: mediabox (run heat) holds stream-snv since 30.12. 12:56 (local time), 46 min by "
        "now. Its booking is for 45 min. It gave no reason. You allot the rig: have it given back, or give it the time it needs "
        "(rig_lease_booking.py grant --run-id heat on dev1; --max-hold-s counts from its acquire). Look at `holders` in "
        "http://dev1:8890/rig-lease.json (the rig server)."),)
    assert r.owner is None
    later = _after(90, (), [BOOKED], [r.id])
    assert later.reports == [] and later.kept == {r.id} and later.lines[-1].endswith("longer than given, reported before")
    more = _after(95, (), [BOOKED, dict(BOOKED, max_hold_s=6000)], [r.id])
    assert more.reports == [] and more.kept == set(), "given the time it needs"
    assert len(_after(102, (), [BOOKED, dict(BOOKED, max_hold_s=6000)]).reports) == 1, "and longer again"


@pytest.mark.parametrize("holder, bookings, minutes", [   # the minutes it may last
    ({}, [], 15),
    ({"expected_release_at": "2027-01-09T00:00:00Z", "declared_hold_s": 900}, [], 15),   # what it says of itself gives it nothing
    ({"expected_release_at": None}, [], 15),
    ({"expected_release_at": "9999-12-31T23:59:59Z", "declared_hold_s": 900}, [], 15),   # no local time to show
    ({}, [dict(BOOKED, resources=["stream-pp"])], 15),
    ({"resources": None}, [BOOKED], 15),                          # the whole rig
    ({}, [dict(BOOKED, run_id="heat")], 45),
    ({}, [dict(BOOKED, run_id="other")], 15),
    ({}, [dict(BOOKED, used_by="other")], 15),
    ({}, [dict(BOOKED, repo="zbynekdrlik/smixer")], 15),
    ({}, [dict(BOOKED, **{"from": "2026-12-30T21:00:00Z"})], 15),  # tonight's
    ({}, [dict(BOOKED, max_hold_s="long")], 15),
    ({}, [dict(BOOKED, expires_at="2026-12-30T12:10:00Z")], 45),   # over in the middle of the hold
    ({}, [dict(BOOKED, expires_at="2026-12-30T11:56:24Z")], 15),   # over before it
    ({"overdue": True}, [], 30),                                  # late: its own project's first, for 15 minutes
    ({"overdue": True}, [BOOKED], 60),
    ({"repo": "zbynekdrlik/mediabox"}, [BOOKED], 45),
    ({"repo": "zbynekdrlik/songplayer"}, [], 30),
])
def test_how_long_a_hold_may_last(holder, bookings, minutes):
    told = [[r for r in _after(m, holder, bookings).reports if r.id.startswith("longer:")] for m in (minutes + 1, minutes + 1.1)]
    assert [len(t) for t in told] == [0, 1]


@pytest.mark.parametrize("hour, minutes", [("00", 75), ("12", 0)])
def test_restreamer_may_only_at_night(monkeypatch, hour, minutes):
    monkeypatch.delenv("RIG_LEASE_WINDOWS")
    since = datetime(2026, 12, 30, int(hour), tzinfo=ZoneInfo("Europe/Bratislava")).astimezone(timezone.utc)
    told = []
    for m in (minutes + 1, minutes + 1.1):
        now = (since + timedelta(minutes=m)).strftime("%Y-%m-%dT%H:%M:%SZ")
        told.append(_after(0, {"repo": "zbynekdrlik/restreamer", "acquired_at": f"{since:%Y-%m-%dT%H:%M:%SZ}"}, [], now=now).reports)
    assert [len(t) for t in told] == [0, 1]
    assert ("may not at that hour" in told[1][0].messages[0][1]) == (minutes == 0)


@pytest.mark.parametrize("holder, doc", [
    ({"repo": "zbynekdrlik/dcontroller"}, {}),        # its own tests
    ({"repo": None}, {}),
    ({"acquired_at": None}, {}),
    ({}, {"now": None}),
    ({}, {"bookings": None}),
])
def test_what_is_not_judged_by_its_length(holder, doc):
    reports = _after(300, holder, [], **doc).reports
    assert [r for r in reports if r.id.startswith("longer:")] == []


def test_a_hold_that_is_late_in_between_is_told_once():
    """A beat every 20 minutes that moves its end by 15: in time and late by turns."""
    [r] = _after(17, (), []).reports
    late = _after(20, {"overdue": True}, [], [r.id])
    assert [x.id for x in late.reports if x.id == r.id] == [] and r.id in late.kept
    assert _after(21, (), [], late.kept).reports == []


def test_a_server_without_its_resource_table_forgets_nothing():
    """Its answer names the top holder alone, without the parts."""
    [r] = _after(300, (), []).reports
    held = _after(300, (), [], [r.id], holders=None, holder=dict(CLIENT), held=True)
    assert held.reports == [] and r.id in held.kept


def test_a_hold_taken_with_the_client_is_told_once(known):
    known.sessions("dcontroller", "late")
    known.hold("late", "2", AHEAD, resources="stream-snv", declared="")
    holder = next(pathlib.Path(known.lease, "holders").glob("*.json"))
    since = (datetime.now(timezone.utc) - timedelta(minutes=20)).strftime("%Y-%m-%dT%H:%M:%SZ")
    holder.write_text(json.dumps(dict(json.loads(holder.read_text()), acquired_at=since)))
    for _ in range(2):
        assert known.check().returncode == 0
    [(to, text)] = known.told()
    assert to == "dcontroller" and text.startswith("Rig lease longer than given: late (run 2) holds stream-snv ")
