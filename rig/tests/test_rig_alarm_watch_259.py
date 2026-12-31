"""dcontroller#259 step 5 -- the alarm watch: each start and each end of a venue's alarms goes once to the session that
can act, a box that is silent in a production is an alarm itself, and the owner's phone is off until it is switched on.

The script runs as its unit runs it (a process of its own) against a stand-in of the venues' dcontroller; airuleset's
two commands are stand-ins, too (watch_stands.py). Nothing here reads a venue, sends a message, pages or writes the
account's state (conftest.py). Time passes by moving the state's own times back (`Rig.later`); the alarms' times are
the box's and stay."""
from __future__ import annotations

import configparser
import json
import os
import pathlib
import re
import ssl
import subprocess
import sys
import threading
import time
import tomllib
import urllib.error
from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import pytest

from watch_stands import NOTIFY_STUB, PEER_STUB

ROOT = pathlib.Path(__file__).resolve().parents[2]
WATCH = ROOT / "rig" / "watch"
sys.path.insert(0, str(WATCH))
import rig_alarm_watch as watch  # noqa: E402
import rig_alarm_watch_decision as decision  # noqa: E402
import rig_watch_common as common  # noqa: E402

VENUE = """[{name}]
lease = "{name}"
readiness_url = "http://127.0.0.1:{port}/{name}/api/readiness"
cam_login = "x"
stream_login = "x"
camera_input = "1920x1080@60"
"""


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        status, body = self.server.answers.get(self.path, (404, b"{}"))
        self.send_response(status)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *a):
        pass


class Rig:
    """Two venues' boxes, the two commands and the watch's files."""

    def __init__(self, tmp):
        self.state, self.pace, self.air = tmp / "state" / "a" / "state.json", tmp / "pace" / "pace.json", tmp / "air"
        self.relay = tmp / "relay" / "mdns-relay.json"
        self.relay.parent.mkdir()
        self.air.mkdir()
        (self.air / "peer_channel.py").write_text(PEER_STUB)
        (self.air / "airuleset.py").write_text(NOTIFY_STUB)
        (self.air / "word").write_text("sent 0")
        self.sessions("obs", "vstack", "dstack", "dcontroller")
        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.server.answers = {}
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.venues = tmp / "venues.toml"
        self.venues.write_text("".join(VENUE.format(name=n, port=self.server.server_address[1]) for n in ("pp", "snv")))
        self.lease()
        self.docs = {}
        for venue in ("pp", "snv"):
            self.docs[venue] = {"production": "on", "judged_s": 1, "open": [], "ended": [], "error": None}
            self.serve(venue)
            self.changes(venue)
            self.plan(venue)

    def close(self):
        self.server.shutdown()
        self.server.server_close()

    def serve(self, venue="snv", **keys):
        self.docs[venue].update(keys)
        self.server.answers[f"/{venue}/api/alarms"] = (200, json.dumps(self.docs[venue]).encode())

    def changes(self, venue="snv", *entries):
        self.server.answers[f"/{venue}/api/changes"] = (200, json.dumps(entries).encode())

    def plan(self, venue="snv", running=None, status=200, next_in=None, unread=0):
        """The venue's plan of events. RUNNING: the event that is on now; NEXT_IN: seconds to the next one; UNREAD: entries
        the box could not read and left out."""
        doc = {"now": int(time.time()), "stop": running is not None, "running": running, "unread": unread, "plan": [],
               "next": None if next_in is None else dict(SERVICE, start=int(time.time()) + next_in)}
        self.server.answers[f"/{venue}/api/events"] = (status, json.dumps(doc).encode())

    def off(self, venue="snv", host="255.255.255.255"):
        """The venue's box cannot be reached (`Network is unreachable`), as with its power off."""
        text = self.venues.read_text()
        self.venues.write_text(text.replace(f"http://127.0.0.1:{self.server.server_address[1]}/{venue}/",
                                            f"http://{host}:1/{venue}/"))

    def on(self):
        self.venues.write_text("".join(VENUE.format(name=n, port=self.server.server_address[1]) for n in ("pp", "snv")))

    def down(self, venue="snv"):
        self.server.answers[f"/{venue}/api/alarms"] = (502, b"")

    def start(self, a, venue="snv"):
        self.serve(venue, open=[a, *self.docs[venue]["open"]])

    def end(self, a, venue="snv", reason="over"):
        done = dict(a, end=a["start"] + 60, reason=reason)
        self.serve(venue, open=[o for o in self.docs[venue]["open"] if (o["key"], o["start"]) != (a["key"], a["start"])],
                   ended=[done, *self.docs[venue]["ended"]])

    def lease(self, *holders, status=200):
        """The lease server's answer: HOLDERS as `held` makes them."""
        doc = {"schema": 1, "held": bool(holders), "holders": list(holders)}
        self.server.answers["/rig-lease.json"] = (status, json.dumps(doc).encode())

    def sessions(self, *live, **how):
        (self.air / "sessions").write_text(json.dumps({**how, **dict.fromkeys(live, "live")}))

    def look(self, **env):
        env = dict(os.environ, RIG_ALARM_WATCH_VENUES=str(self.venues), RIG_ALARM_WATCH_STATE=str(self.state),
                   RIG_LEASE_WATCH_URL=f"http://127.0.0.1:{self.server.server_address[1]}/rig-lease.json",
                   RIG_WATCH_PACE=str(self.pace), RIG_ALARM_WATCH_OLD_CURSOR=str(self.relay),
                   RIG_PEER_CHANNEL=str(self.air / "peer_channel.py"), RIG_AIRULESET=str(self.air / "airuleset.py"),
                   RIG_DCONTROLLER_CHECKOUT="/a/checkout", **env)
        return subprocess.run([sys.executable, str(WATCH / "rig_alarm_watch.py")], capture_output=True, text=True,
                              timeout=60, env=env)

    def later(self, seconds):
        """SECONDS pass for the watch: its own waits and the pace lie that much further back."""
        state = json.loads(self.state.read_text())
        for v in state.values():
            for own in ("wrong", "well"):
                v[own] = {k: t - seconds for k, t in v.get(own, {}).items()}
            for w in v.get("quiet", []):
                w["seen"] -= seconds
                if v.get("service") and w["start"] == v["service"] + 1:  # a time of the watch's own: after a service
                    w["start"] -= seconds
            for at in ("service", "away", "back", "read"):
                if v.get(at):
                    v[at] -= seconds
            if v.get("plan"):
                v["plan"]["at"] -= seconds
                if v["plan"]["next"]:
                    v["plan"]["next"] -= seconds
            for at in ("at", "seen"):
                if v.get("paged"):
                    v["paged"][at] -= seconds
            for r in v["records"]:
                if r.get("gone"):
                    r["gone"] -= seconds
        self.state.write_text(json.dumps(state))
        if self.pace.exists():
            pace = json.loads(self.pace.read_text())
            self.pace.write_text(json.dumps({to: [t - seconds for t in ts] for to, ts in pace.items()}))

    def _calls(self, name):
        calls = self.air / name
        return [json.loads(ln) for ln in calls.read_text().splitlines()] if calls.exists() else []

    def told(self):
        calls = self._calls("peer-calls")
        assert all(c["args"][:4] == ["send", "--project", "dcontroller", "--to"] and c["isolated"] for c in calls), calls
        return [(c["args"][4], c["text"]) for c in calls]

    def receivers(self):
        return [to for to, _ in self.told()]

    def pages(self):
        """[(dedup key, text)]"""
        calls = self._calls("notify-calls")
        assert all(c[:2] == ["notify", "--body"] and c[3] == "--dedup-key" and c[5:] == ["--cwd", "/a/checkout"]
                   for c in calls), calls
        return [(c[4], c[2]) for c in calls]


@pytest.fixture
def rig(tmp_path):
    r = Rig(tmp_path)
    yield r
    r.close()


@pytest.fixture
def known(rig):
    """A rig the watch has looked at before."""
    r = rig.look()
    assert (r.returncode, r.stderr, rig.told()) == (0, "", []), r.stderr
    return rig


def alarm(key="lost:jxs:strih:cam2", project="obs", ago=0, words="cam2 → strih: 3 pictures damaged", **keys):
    return {"key": key, "words": words, "last": words, "project": project, "start": int(time.time()) - ago, "end": None,
            "reason": None, "production": "on", **keys}


def meter(what="mdns", ok=False, ago=0, source="10.0.0.7", device="mixer", message="10.0.0.7 sends 80.0/s"):
    return {"at": int(time.time()) - ago, "kind": "status", "what": what, "ok": ok, "rx_label": source,
            "rx_device": device, "message": message, "name_before": "a", "name_after": "b"}


def held(ago=600, job="alarm-trial", repo="zbynekdrlik/dcontroller", resources=("snv-cams", "strih-snv"), stale=False):
    since = datetime.fromtimestamp(time.time() - ago, timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    return {"repo": repo, "run_id": "alarm-trial-1", "job": job, "acquired_at": since, "stale": stale,
            "resources": resources and list(resources)}


def errors(r):
    return [ln for ln in r.stderr.splitlines() if ln.startswith("ERROR: ")]


# --- the box's alarms -------------------------------------------------------------------------------------

def test_a_start_and_an_end_go_once_each_to_the_alarms_project(known):
    a = alarm()
    known.start(a)
    first, again = known.look(), known.look()
    assert (first.returncode, again.returncode, known.receivers()) == (0, 0, ["obs"]), first.stderr + again.stderr
    known.serve(open=[dict(a, last="cam2 → strih: 90 pictures damaged")])
    known.look()
    assert known.receivers() == ["obs"], "no repeat while it lasts, whatever its newest words"
    known.end(a, reason="left out of the Map")
    assert [known.look().returncode for _ in range(2)] == [0, 0]
    (_, start), (to, end) = known.told()
    assert start.startswith("Venue alarms from dcontroller (local times):\n- SNV STARTED ")
    assert "cam2 → strih: 3 pictures damaged\nPlease find the cause of what is open" in start
    assert "Look: SNV: http://127.0.0.1:" in start and "/snv/api/alarms" in start
    assert to == "obs" and "- SNV ENDED " in end and "(since " in end and "(left out of the Map)" in end
    assert "STARTED" not in end and "It is over" in end


def test_the_alarms_of_one_look_are_one_message_per_receiver(known):
    known.start(alarm("a", words="fault-a"))
    known.start(alarm("b", words="fault-b"), "pp")
    known.start(alarm("c", "vstack", words="fault-c"))
    assert known.look().returncode == 0
    told = dict(known.told())
    assert sorted(known.receivers()) == ["obs", "vstack"]
    assert "SNV STARTED" in told["obs"] and "PP STARTED" in told["obs"] and "fault-c" not in told["obs"]
    assert "fault-c" in told["vstack"] and "fault-a" not in told["vstack"]


def test_more_alarms_than_fit_are_counted(known):
    known.serve(open=[alarm(f"k{i}", words=f"fault {i}.") for i in range(20)])
    known.look()
    [(_, text)] = known.told()
    assert text.count("STARTED") == decision.MOST_LINES and "- and 8 more, see the list" in text


def test_an_alarm_over_before_it_could_be_told_is_one_line(known):
    known.sessions()
    a = alarm(ago=60)
    known.start(a)
    r = known.look()
    assert r.returncode == 1 and len(errors(r)) == 1 and "nobody took it" in r.stderr
    known.end(a)
    known.sessions("obs", "dcontroller")
    assert known.look().returncode == 0 and known.look().returncode == 0
    to, text = known.told()[-1]
    assert known.receivers() == ["obs", "dcontroller", "obs"]
    assert "- SNV OVER ALREADY, " in text and "STARTED" not in text and "ENDED" not in text


def test_an_alarm_that_came_and_went_between_two_looks_is_one_line(known):
    known.end(alarm(ago=60))
    known.look()
    known.look()
    [(to, text)] = known.told()
    assert to == "obs" and text.count("\n- ") == 1 and "OVER ALREADY" in text


def test_what_ended_long_before_the_first_look_is_not_told(rig):
    old, late = alarm("old", ago=5000), alarm("late", ago=300, words="the late one")
    rig.end(old)
    rig.end(late)
    assert rig.look().returncode == 0 and rig.look().returncode == 0
    [(_, text)] = rig.told()
    assert "the late one" in text and text.count("\n- ") == 1


def test_an_alarm_the_box_lost_is_over_after_a_while_never_at_once(known):
    known.start(alarm())
    known.look()
    known.serve(open=[])
    known.look()
    known.look()
    assert len(known.told()) == 1, "a box just restarted may not list it yet"
    known.serve(error="disk I/O error")
    known.later(decision.GONE_S)
    known.look()
    assert len(known.told()) == 1, "nor does one whose history does not read"
    known.serve(error=None)
    known.look()
    assert "the box no longer lists it" in known.told()[-1][1]


# --- who takes it -----------------------------------------------------------------------------------------

def test_what_no_session_takes_goes_to_dcontroller_in_one_message_with_its_own(known):
    known.sessions("dcontroller")
    known.start(alarm("a", words="of obs"))
    known.start(alarm("b", "vstack", words="of vstack"))
    own = alarm("network", "dcontroller", words="own")
    known.start(own)
    r = known.look()
    assert r.returncode == 0 and sorted(known.receivers()) == ["dcontroller", "obs", "vstack"]
    to, text = known.told()[-1]
    assert to == "dcontroller" and all(w in text for w in ("of obs [for obs: obs has no live", "of vstack [for vstack: ", "own\n"))
    assert "Please act on what is marked \"for\"" in text
    known.sessions("obs", "vstack", "dcontroller")
    for a in list(known.docs["snv"]["open"]):
        known.end(a)
    known.look()
    assert known.receivers()[3:] == ["dcontroller"], "the end goes to whom took the start"


def test_every_project_the_judge_names_is_one_a_message_can_reach():
    """The alarm's words come from the venue's judge, the receivers from airuleset's links (read 29.12.2026)."""
    judge = (ROOT / "crates" / "server" / "src" / "alarms" / "judge.rs").read_text()
    owners = re.findall(r'=> "([a-z][a-z-]+)",', judge.split("fn project(")[1].split("\n}")[0])
    said = dict(re.findall(r'^const ([A-Z_]+): &str = "([a-z][a-z-]+)";', judge, re.M))
    named = {*owners, *(said[who] for who in ("OURS", "OBS", "CAMERA", "CLOCK"))}
    linked = {"airuleset", "mediabox", "dasio", "dstack", "fohmixer", "iemmixer", "intercom", "mikrotik-nlm", "obs",
              "presenter", "restreamer", "shading", "songplayer", "tally", "vstack", "dcontroller"}
    assert {"vstack", "intercom", "tally", "shading", "mediabox"} <= set(owners)
    assert {decision.ROUTE.get(p, p) for p in named} <= linked


def test_the_end_of_an_alarm_told_to_an_old_name_goes_to_the_new_one():
    """#427: who took the start is kept, and that project may be renamed before the end."""
    told = decision.Record("snv", "k", 1, "w", "w", "lipsync", end=2, to="camera-box")
    assert decision.receiver(told) == "mediabox"


def test_a_venue_that_says_a_projects_old_name_reaches_it(known):
    """#427: camera-box is mediabox since 29.12.2026, and a server not updated yet says the old name."""
    known.sessions("mediabox")
    a = alarm("machine:10.0.0.60:8900", "camera-box", ago=5)
    known.start(a)
    known.look()
    known.end(a)
    known.look()
    assert known.receivers() == ["mediabox", "mediabox"]


def test_nothing_here_is_addressed_to_an_old_name():
    facts = tomllib.loads((ROOT / "rig" / "facts" / "projects.toml").read_text())
    assert not {*facts["rig"], *facts["apps"].values()} & set(common.RENAMED)
    assert "mediabox" in facts["rig"] and common.RENAMED["camera-box"] == "mediabox"


def test_hung_sessions_leave_the_rest_for_the_next_look(known, monkeypatch, capsys):
    known.sessions(obs="hang", vstack="hang", dcontroller="live")
    known.start(alarm("b", "vstack", ago=5))
    known.start(alarm("a", "obs", ago=60))
    monkeypatch.setattr(common, "PEER_TIMEOUT_S", 1)
    monkeypatch.setattr(watch, "SEND_BUDGET_S", 0.5)
    for name, value in dict(RIG_ALARM_WATCH_VENUES=known.venues, RIG_ALARM_WATCH_STATE=known.state,
                            RIG_WATCH_PACE=known.pace, RIG_PEER_CHANNEL=known.air / "peer_channel.py").items():
        monkeypatch.setenv(name, str(value))
    start = time.monotonic()
    assert watch.main() == 0 and time.monotonic() - start < 10
    assert known.receivers() == ["obs", "dcontroller"], "the second hung one was not asked any more"
    assert "[for vstack: no time left in this look]" in known.told()[1][1]


def test_two_watches_never_ask_one_receiver_more_than_the_share(known, monkeypatch):
    """A long look must not forget the tries the other watch made while it ran."""
    monkeypatch.setenv("RIG_WATCH_PACE", str(known.pace))
    now = [1000]
    monkeypatch.setattr(common, "clock", lambda: now[0])
    asked = []
    for at in (1000, 1060, 1005, 1120, 1010, 1130):  # the clock of a look that began long ago is not asked
        now[0] = max(now[0], at)
        asked.append(common.take_try("obs"))
    assert asked == [True, True, True, False, False, False]


def test_an_end_its_receiver_does_not_take_goes_to_dcontroller(known):
    a = alarm()
    known.start(a)
    known.look()
    known.sessions("dcontroller")
    known.end(a)
    assert known.look().returncode == 0 and known.look().returncode == 0
    assert known.receivers() == ["obs", "obs", "dcontroller"] and "[for obs: " in known.told()[-1][1]


def test_the_pace_is_shared_with_the_lease_watch_and_only_what_is_open_goes_round_it(known):
    a = alarm("a", words="the first")
    known.start(a)
    known.look()
    known.pace.write_text(json.dumps({"obs": [int(time.time()) - 5] * 3}))  # the lease watch's tries, too
    known.end(a)
    known.start(alarm("b", words="the second"))
    r = known.look()
    assert r.returncode == 0 and known.receivers() == ["obs", "dcontroller"]
    assert "the second" in known.told()[1][1] and "the first" not in known.told()[1][1]
    assert "waits for obs (tried 3 times in the last 10 minutes): snv a ended" in r.stdout
    known.later(600)
    known.look()
    assert known.receivers()[2:] == ["obs"] and "ENDED" in known.told()[2][1] and "the first" in known.told()[2][1]


def test_what_is_over_leaves_the_last_message_to_a_start(known):
    """25.12.2026: ends had obs's last messages, stream-snv's start of 07:52:07 reached it at 07:56:30."""
    a, b = alarm("a", words="the first"), alarm("b", words="the second")
    known.start(a)
    known.start(b)
    known.look()
    known.end(a)
    known.look()
    assert known.receivers() == ["obs", "obs"]
    known.end(b)
    r = known.look()
    assert (r.returncode, r.stderr) == (0, "") and known.receivers() == ["obs", "obs"]
    assert "waits for obs (the last message in 10 minutes is a start's): snv b ended" in r.stdout
    known.start(alarm("c", words="the third"))
    known.look()
    assert known.receivers() == ["obs"] * 3
    assert "STARTED" in known.told()[2][1] and "the third" in known.told()[2][1] and "the second" in known.told()[2][1]


def test_what_is_over_goes_by_itself_once_the_share_is_free_again(known):
    a = alarm(words="the first")
    known.start(a)
    known.look()
    known.pace.write_text(json.dumps({"obs": [int(time.time()) - 5] * 2}))
    known.end(a)
    known.look()
    assert known.receivers() == ["obs"]
    known.later(600)
    known.look()
    assert known.receivers() == ["obs", "obs"] and "ENDED" in known.told()[1][1]


def test_dcontrollers_own_ends_wait_too_and_that_is_no_error(known):
    a = alarm("reader:history", project="dcontroller", words="reads not stored")
    known.start(a)
    known.look()
    known.pace.write_text(json.dumps({"dcontroller": [int(time.time()) - 5] * 2}))
    known.end(a)
    r = known.look()
    assert (r.returncode, r.stderr) == (0, "") and known.receivers() == ["dcontroller"]
    assert "waits for dcontroller (the last message in 10 minutes is a start's): snv reader:history ended" in r.stdout


def test_a_receiver_is_never_asked_more_than_its_share(known):
    known.sessions()
    known.start(alarm())
    for _ in range(6):
        r = known.look()
        assert r.returncode == 1 and len(errors(r)) == 1
    assert known.receivers().count("obs") == known.receivers().count("dcontroller") == common.TRIES == 3


def test_a_look_killed_in_its_send_tells_it_again(known):
    known.sessions(obs="kill")
    known.start(alarm())
    assert known.look().returncode == -9
    known.sessions("obs")
    assert known.look().returncode == 0 and known.receivers() == ["obs", "obs"]


# --- a box that does not answer, a judge that is blind ------------------------------------------------------

def test_a_box_silent_in_a_production_is_dcontrollers_alarm_and_so_is_its_end(known):
    known.down()
    r = known.look()
    assert r.returncode == 1 and len(errors(r)) == 1 and known.told() == [], "one missed read is a deploy"
    known.later(decision.CONFIRM_S)
    known.look()
    known.look()
    [(to, text)] = known.told()
    assert to == "dcontroller" and "SNV's dcontroller box does not answer, nobody judges that venue: HTTPError" in text
    known.serve()
    known.look()
    assert len(known.told()) == 1, "one answer is not its end yet: it may be starting again and again"
    known.later(decision.WELL_S)
    assert known.look().returncode == 0
    assert known.receivers() == ["dcontroller"] * 2 and "- SNV ENDED " in known.told()[1][1]


@pytest.mark.parametrize("production", ["off", "unknown"])
def test_a_box_silent_with_no_production_is_a_rig_that_is_off(known, production):
    known.serve(production=production)
    known.look()
    known.off()
    for _ in range(3):
        r = known.look()
        assert (r.returncode, r.stderr) == (0, "") and "a rig that is off" in r.stdout
        known.later(decision.CONFIRM_S)
    assert known.told() == []


@pytest.mark.parametrize("bad", [(502, b""), (200, b"{}"), None])
def test_a_box_that_answers_badly_is_never_a_rig_that_is_off(known, bad):
    """Its proxy without its server, another shape, a port nobody listens on: the box runs, its dcontroller does not."""
    known.serve(production="off")
    known.look()
    if bad is None:
        known.off(host="127.0.0.1")
    else:
        known.server.answers["/snv/api/alarms"] = bad
    assert known.look().returncode == 1
    known.later(decision.CONFIRM_S)
    known.look()
    [(to, text)] = known.told()
    assert to == "dcontroller" and "SNV's dcontroller box does not answer" in text


def test_a_box_that_restarted_in_a_production_and_then_went_is_an_alarm(known):
    known.look()
    known.serve(production=None, judged_s=2)  # up to two minutes after its start it does not know
    known.look()
    known.off()
    assert known.look().returncode == 1
    known.later(decision.CONFIRM_S)
    known.look()
    assert known.receivers() == ["dcontroller"]


def test_a_box_that_starts_again_and_again_is_an_alarm(known):
    for _ in range(3):
        known.down()
        known.look()
        known.later(40)
        known.serve()
        known.look()
        known.later(5)
    known.down()
    known.look()
    assert known.receivers() == ["dcontroller"] and "does not answer" in known.told()[0][1]


@pytest.mark.parametrize("exc, off", [
    (TimeoutError("timed out"), True), (OSError(113, "No route to host"), True), (OSError(101, "unreachable"), True),
    (urllib.error.URLError(TimeoutError("timed out")), True), (ConnectionRefusedError(111, "refused"), False),
    (ConnectionResetError(104, "reset"), False), (ssl.SSLError("certificate"), False),
    (urllib.error.HTTPError("u", 502, "x", None, None), False), (ValueError("no list of alarms"), False)])
def test_only_a_box_that_cannot_be_reached_may_be_off(exc, off):
    assert watch.unreachable(exc) is off


def test_a_box_silent_after_its_judge_said_an_error_is_an_alarm_without_a_production(known):
    known.serve(production="off", error="disk I/O error")
    known.look()
    known.down()
    known.look()
    known.later(decision.CONFIRM_S)
    known.look()
    assert "does not answer" in "".join(t for _, t in known.told())


def test_a_box_never_heard_is_no_alarm(rig):
    rig.off()
    rig.look()
    if rig.state.exists():
        rig.later(decision.CONFIRM_S)
    r = rig.look()
    assert r.returncode == 0 and rig.told() == []


@pytest.mark.parametrize("keys, said", [({"judged_s": 125}, "its judge last looked 2 min ago"),
                                        ({"error": "disk I/O error"}, "its history does not read: disk I/O error")])
def test_a_blind_judge_is_an_alarm_and_so_is_its_end(known, keys, said):
    known.serve(production="off", **keys)
    known.look()
    assert known.told() == []
    known.later(decision.CONFIRM_S)
    known.look()
    [(to, text)] = known.told()
    assert to == "dcontroller" and f"SNV's dcontroller does not judge its alarms: {said}" in text
    known.serve(judged_s=1, error=None)
    known.look()
    known.later(decision.WELL_S)
    known.look()
    assert len(known.told()) == 2 and "ENDED" in known.told()[1][1]


def test_a_box_with_no_judge_configured_is_no_alarm(known):
    known.serve("pp", production=None, judged_s=None)
    r = known.look()
    known.later(decision.CONFIRM_S)
    assert known.look().returncode == 0 and known.told() == [] and "pp: answers, judges nothing" in r.stdout


@pytest.mark.parametrize("body", [b"<html>", b"[]", b"{}", b"\xff", b'{"open": [], "ended": [{}], "judged_s": 1}',
                                  b'{"open": [], "ended": [], "judged_s": "1"}'])
def test_an_answer_that_is_no_list_of_alarms_is_a_box_not_read_never_no_alarm(known, body):
    known.start(alarm())
    known.look()
    known.server.answers["/snv/api/alarms"] = (200, body)
    r = known.look()
    assert r.returncode == 1 and len(errors(r)) == 1 and "Traceback" not in r.stderr
    known.later(decision.GONE_S)
    known.look()
    assert "ENDED" not in "".join(t for _, t in known.told())


# --- the mDNS meter (the relay's job) -----------------------------------------------------------------------

def test_the_meters_alarms_go_to_dstack_each_start_and_end_once(known):
    start = meter(ago=20)
    known.changes("snv", meter("rx"), start)
    known.look()
    known.look()
    end = meter(ok=True, ago=5, message="10.0.0.7 is back under the cap", device="another")
    known.changes("snv", end, start)
    known.look()
    known.look()
    (a, one), (b, two) = known.told()
    assert a == b == "dstack" and "STARTED" in one and "ENDED" in two
    assert "10.0.0.7 sends 80.0/s; Dante devices at that address: mixer (dstack#286)" in one
    assert json.loads(known.state.read_text())["snv"]["records"] == []


def test_the_browser_and_the_floor_alarms_of_one_second_go_too(known):
    known.changes("snv", meter("mdns-browser", message="browses."), meter("network-floor", message="below."), meter())
    known.look()
    [(to, text)] = known.told()
    assert to == "dstack" and text.count("STARTED") == 3 and "dstack#319" in text and "dstack#321" in text


def test_a_start_with_no_end_before_it_is_told_again(known):
    known.changes("snv", meter(ago=30))
    known.look()
    known.changes("snv", meter(ago=3), meter(ago=30))  # the server was restarted, its end is nowhere
    known.look()
    assert known.receivers() == ["dstack", "dstack"]


def test_the_relays_cursor_is_taken_over_so_nothing_is_told_twice(rig):
    told, second, new = meter(ago=9000), meter(ago=5000, source="10.0.0.8"), meter(ago=5000, source="10.0.0.9")
    rig.relay.write_text(json.dumps({"at": second["at"], "sent": [f"{second['at']}|10.0.0.8|False"]}))
    end = meter(ok=True, ago=4000, source="10.0.0.8", message="back under")
    rig.changes("snv", end, new, second, told)
    assert rig.look().returncode == 0
    [(_, text)] = rig.told()
    assert text.count("\n- ") == 2 and "ENDED" in text and "back under" in text and text.count("STARTED") == 1
    assert not rig.relay.exists() and rig.relay.with_name("mdns-relay.json.taken").exists()


def test_changes_not_read_are_said_and_wait(known):
    known.server.answers["/snv/api/changes"] = (500, b"")
    known.start(alarm())
    r = known.look()
    assert r.returncode == 1 and len(errors(r)) == 1 and "its changes were not read" in r.stderr
    assert known.receivers() == ["obs"], "the alarms go on"
    known.changes("snv", meter(ago=20))
    known.look()
    assert known.receivers() == ["obs", "dstack"]


# --- dcontroller's own trial of the alarms (#362) -----------------------------------------------------------

def test_the_alarms_of_our_own_trial_wake_nobody_and_page_nobody(known):
    """25.12.2026 10:35-10:42: presenter and dstack looked for faults that dcontroller's own trial had made."""
    known.lease(held())
    a, tv = alarm(ago=60), alarm("event:stage TV", "presenter", ago=60, words="stage TV not working")
    box = alarm("silent:stream-snv", ago=60, words="OBS on stream-snv does not answer")
    for x in (a, tv, box):
        known.start(x)
    r = known.look(RIG_ALARM_WATCH_PAGES="stream-box")
    assert (r.returncode, known.told(), known.pages()) == (0, [], []), r.stderr
    assert "kept: a trial of the alarms made it: snv silent:stream-snv started" in r.stdout
    known.end(a)
    r = known.look(RIG_ALARM_WATCH_PAGES="stream-box")
    assert (r.returncode, known.told(), known.pages()) == (0, [], []), r.stderr
    # The trial gives the rig back. What ended meanwhile was its own too; what is open now nobody made.
    known.end(tv)
    known.lease()
    r = known.look(RIG_ALARM_WATCH_PAGES="stream-box")
    assert r.returncode == 0 and known.receivers() == ["obs"] and len(known.pages()) == 1, r.stderr
    assert "- SNV STARTED " in known.told()[0][1] and "stream-snv does not answer" in known.told()[0][1]
    known.end(box)
    known.look()
    assert known.receivers() == ["obs", "obs"] and "ENDED" in known.told()[1][1]
    known.look()
    assert len(known.told()) == 2


def test_an_alarm_of_a_trial_no_look_saw_before_the_rig_was_given_back_wakes_nobody(known):
    """It began and ended between two looks, 30 s apart, and the lease was free at the second one."""
    known.lease(held(ago=600))
    known.look()
    known.lease()
    a = alarm(ago=70)
    known.serve(ended=[dict(a, end=a["start"] + 15, reason="over")])
    r = known.look()
    assert (r.returncode, known.told()) == (0, []), r.stderr
    # What begins once the rig is given back is an alarm like any other, also a short one.
    b = alarm("clock:mixer", "dstack", ago=0)
    known.serve(ended=[dict(b, end=b["start"] + 15, reason="over"), *known.docs["snv"]["ended"]])
    known.look()
    assert known.receivers() == ["dstack"]


def test_a_trial_keeps_back_nothing_but_what_began_in_it_at_its_venue(known):
    told = alarm("clock:mixer", "dstack", ago=1200, words="mixer has no clock")
    known.start(told)
    known.look()
    known.lease(held(ago=600))
    known.end(told)
    known.start(alarm("event:before", "vstack", ago=700, words="a camera not working"))
    known.start(alarm(words="cam2 → strih of pp"), venue="pp")
    known.changes("snv", meter())
    known.look()
    assert sorted(known.receivers()) == ["dstack", "dstack", "obs", "vstack"], known.told()
    assert any("mixer has no clock" in text and "ENDED" in text for _, text in known.told())


def test_a_box_that_dies_in_a_trial_is_told(known):
    known.lease(held(resources=None))
    known.down()
    known.look()
    known.later(120)
    known.look()
    assert known.receivers() == ["dcontroller"]


@pytest.mark.parametrize("lease", [
    [held(job="rig-test")],
    [held(repo="zbynekdrlik/camera-box")],
    [held(resources=["pp-cams", "strih-pp"])],
    [held(stale=True)],
    [dict(held(), acquired_at=None)],
    None,
], ids=["another job", "another project", "another venue", "a dead trial", "no start", "not read"])
def test_only_a_living_trial_of_ours_at_that_venue_keeps_an_alarm(known, lease):
    known.lease(*lease or [], status=503 if lease is None else 200)
    known.start(alarm())
    r = known.look()
    assert (r.returncode, r.stderr, known.receivers()) == (0, "", ["obs"])
    assert ("the rig lease was not read" in r.stdout) == (lease is None)


# --- a test on a leased stream PC (#432) ---------------------------------------------------------------------

SERVICE = {"day": "2026-12-31", "from": "17:00", "to": "21:00", "name": "Thursday service", "start": 1, "end": 2}
PAGES_ON = {"RIG_ALARM_WATCH_PAGES": "stream-box strih-box lost network"}


def borrowed(ago=600, run="bucket-test-1", **keys):
    """restreamer has the stream PC for a test broadcast."""
    return dict(held(ago, **{"job": "bucket-test", "repo": "zbynekdrlik/restreamer", "resources": ["stream-snv"], **keys}), run_id=run)


@pytest.fixture
def idle(known):
    """No production ran for two hours; now one does."""
    for venue in ("pp", "snv"):
        known.serve(venue, production="off")
    assert quiet(known.look(), known)
    known.later(7200)
    for venue in ("pp", "snv"):
        known.serve(venue, production="on")
    return known


def quiet(r, rig):
    return (r.returncode, r.stderr, rig.told(), rig.pages()) == (0, "", [], [])


@pytest.mark.parametrize("holder", [
    borrowed(), borrowed(resources=None), borrowed(repo="zbynekdrlik/dcontroller", job="rig-test", resources=["snv-cams", "stream-snv"]),
], ids=["the stream PC", "the whole rig", "our release test"])
def test_a_test_broadcast_on_a_leased_stream_pc_wakes_nobody_and_pages_nobody(idle, holder):
    """29.12.2026 01:43-01:51: a check of restreamer made seven alarms at SNV."""
    idle.lease(holder)
    a, b = alarm(ago=60), alarm("silent:strih-snv", "vswitcher", ago=60, words="strih-snv does not answer")
    idle.start(a)
    idle.start(b)
    r = idle.look(**PAGES_ON)
    assert quiet(r, idle), r.stderr
    assert "kept: a test on the held stream PC made it: snv " in r.stdout
    idle.end(a)
    assert quiet(idle.look(**PAGES_ON), idle)
    # The tester gives the PC back at once; the production goes off a minute after the last picture.
    idle.lease()
    assert quiet(idle.look(**PAGES_ON), idle)
    idle.later(90)
    idle.end(b, reason="the production ended")
    assert quiet(idle.look(**PAGES_ON), idle)
    idle.later(180)
    assert quiet(idle.look(**PAGES_ON), idle)
    c = alarm(ago=0, words="cam3 → strih: 4 pictures damaged")
    idle.start(c)
    idle.look(**PAGES_ON)
    assert idle.receivers() == ["obs"] and idle.pages() == [], "after the test an alarm is an alarm, and no event runs"


def test_what_a_test_leaves_broken_is_told_three_minutes_after_it(idle):
    idle.lease(borrowed())
    idle.start(alarm("silent:stream-snv", ago=60, words="OBS on stream-snv does not answer"))
    idle.look(**PAGES_ON)
    idle.lease()
    idle.look(**PAGES_ON)
    idle.later(170)
    assert quiet(idle.look(**PAGES_ON), idle)
    idle.later(20)
    idle.look(**PAGES_ON)
    assert idle.receivers() == ["obs"] and idle.pages() == [], "no event runs"
    assert "stream-snv does not answer" in idle.told()[0][1]


def test_an_event_of_the_plan_ends_the_quiet_of_a_test_at_once(idle):
    """A hold somebody forgot must not hide a service's alarms, nor may the three minutes after one."""
    idle.lease(borrowed())
    idle.start(alarm(ago=60))
    assert quiet(idle.look(**PAGES_ON), idle)
    idle.plan(running=SERVICE)
    idle.look(**PAGES_ON)
    assert idle.receivers() == ["obs"] and len(idle.pages()) == 1
    idle.start(alarm("clocks", "dstack", ago=0, words="3 clocks lost their lock: a, b, c"))
    idle.lease()
    idle.look(**PAGES_ON)
    assert idle.receivers() == ["obs", "dstack"]


def test_the_plan_of_a_service_ends_the_minutes_after_a_test(idle):
    idle.lease(borrowed())
    idle.look()
    idle.lease()
    idle.plan(running=SERVICE)
    idle.start(alarm(ago=0))
    idle.look()
    assert idle.receivers() == ["obs"]


@pytest.mark.parametrize("holder", [
    borrowed(resources=["strih-snv", "songs-snv"]), borrowed(resources=["stream-pp"]), borrowed(stale=True),
], ids=["another machine", "another venue", "a dead hold"])
def test_only_a_living_hold_of_that_stream_pc_keeps_an_alarm(idle, holder):
    idle.lease(holder)
    idle.start(alarm(ago=60))
    r = idle.look()
    assert (r.returncode, r.stderr, idle.receivers()) == (0, "", ["obs"])


@pytest.mark.parametrize("plan", [dict(status=503), dict(unread=1)], ids=["it does not read", "an entry of it does not"])
def test_a_plan_nobody_could_read_keeps_nothing_back(rig, plan):
    rig.plan(**plan)
    rig.serve(production="off")
    rig.look()
    rig.serve(production="on")
    rig.lease(borrowed())
    rig.start(alarm(ago=60))
    r = rig.look()
    assert (r.returncode, r.stderr, rig.receivers()) == (0, "", ["obs"])
    assert ("snv: its plan of events was not read" in r.stdout) == ("status" in plan)


def test_a_plan_that_does_not_read_for_a_moment_stands_as_it_was(idle):
    """A look's read that fails, or the box started anew in a test, must not ring the phone."""
    idle.plan(next_in=7200)
    idle.lease(borrowed())
    idle.start(alarm("silent:stream-snv", ago=60, words="OBS on stream-snv does not answer"))
    assert quiet(idle.look(**PAGES_ON), idle)
    idle.plan(status=503)
    assert quiet(idle.look(**PAGES_ON), idle)
    idle.later(800)
    assert quiet(idle.look(**PAGES_ON), idle)
    idle.later(120)
    idle.look(**PAGES_ON)
    assert idle.receivers() == ["obs"] and len(idle.pages()) == 1, "after 15 minutes nobody knows the plan"


def test_a_test_is_quiet_again_once_the_plan_reads_again(idle):
    idle.plan(next_in=86400)
    idle.lease(borrowed())
    idle.look()
    idle.plan(status=503)
    idle.later(960)
    assert quiet(idle.look(**PAGES_ON), idle)
    idle.plan(next_in=86400)
    idle.look()
    idle.start(alarm("silent:stream-snv", ago=0, words="OBS on stream-snv does not answer"))
    assert quiet(idle.look(**PAGES_ON), idle)


def test_an_alarm_told_while_nobody_knew_the_plan_pages_no_more_once_it_reads(idle):
    idle.plan(next_in=86400)
    idle.lease(borrowed())
    a = alarm(ago=60)
    idle.start(a)
    assert quiet(idle.look(**PAGES_ON), idle)
    idle.plan(status=503)
    idle.later(960)
    idle.look(**PAGES_ON)
    assert idle.receivers() == ["obs"] and len(idle.pages()) == 1
    idle.plan(next_in=86400)
    for _ in range(3):
        idle.later(620)
        idle.look(**PAGES_ON)
    assert idle.receivers() == ["obs"] and len(idle.pages()) == 1
    idle.end(a)
    idle.look(**PAGES_ON)
    assert idle.receivers() == ["obs", "obs"], "who has its start gets its end"


def test_a_plan_that_does_not_read_ends_with_the_start_of_its_next_event(idle):
    idle.plan(next_in=600)
    idle.lease(borrowed())
    idle.start(alarm(ago=60))
    assert quiet(idle.look(), idle)
    idle.plan(status=503)
    idle.later(700)
    idle.look()
    assert idle.receivers() == ["obs"]


def test_a_lease_that_does_not_read_for_a_moment_ends_no_test(idle):
    idle.lease(borrowed())
    idle.start(alarm(ago=60))
    assert quiet(idle.look(), idle)
    idle.lease(status=503)
    r = idle.look()
    assert quiet(r, idle) and "the rig lease was not read, no hold is seen" in r.stdout
    idle.later(190)
    idle.look()
    assert idle.receivers() == ["obs"]


def test_the_alarms_of_a_service_stay_its_own_when_it_ends_under_a_hold(idle):
    """The hold is older than the service. No session took them while it ran."""
    idle.lease(borrowed(ago=7200))
    idle.plan(running=SERVICE)
    idle.sessions()
    over, open_ = alarm(ago=300), alarm("silent:strih-snv", "vswitcher", ago=60, words="strih-snv does not answer")
    idle.start(over)
    idle.start(open_)
    assert idle.look().returncode == 1
    idle.end(over)
    idle.serve(production="off")
    idle.plan()
    idle.sessions("obs", "vswitcher", "dcontroller")
    idle.look()
    told = dict(idle.told()[-2:])
    assert "OVER ALREADY" in told["obs"] and "STARTED" in told["vswitcher"]


def test_a_service_that_runs_over_its_plan_is_no_test(idle):
    idle.lease(borrowed(ago=7200))
    idle.plan(running=SERVICE)
    idle.look()
    idle.plan()
    idle.later(600)
    idle.look()
    dead = alarm("silent:stream-snv", ago=5, words="OBS on stream-snv does not answer")
    idle.start(dead)
    idle.look(**PAGES_ON)
    assert idle.receivers() == ["obs"] and len(idle.pages()) == 1
    # The production of the service ends; the next one is the holder's test.
    idle.end(dead, reason="the production ended")
    idle.serve(production="off")
    idle.look()
    assert idle.receivers() == ["obs", "obs"]
    idle.later(300)
    idle.serve(production="on")
    idle.start(alarm("silent:strih-snv", "vswitcher", ago=0))
    r = idle.look(**PAGES_ON)
    assert "kept: a test on the held stream PC made it: snv silent:strih-snv started" in r.stdout
    assert idle.receivers() == ["obs", "obs"] and len(idle.pages()) == 1


def test_what_one_test_leaves_broken_is_told_under_the_next_hold_too(idle):
    idle.lease(borrowed(ago=600))
    idle.start(alarm("clock:mixer", "dstack", ago=300, words="mixer has no clock"))
    assert quiet(idle.look(), idle)
    idle.lease(borrowed(ago=60, repo="zbynekdrlik/mediabox"))
    idle.start(alarm(ago=30))
    assert quiet(idle.look(), idle)
    idle.later(190)
    idle.look()
    assert idle.receivers() == ["dstack"], "the second hold keeps back what began in it, no more"


def test_a_run_that_takes_the_pc_anew_is_the_same_test(idle):
    idle.lease(borrowed(ago=600))
    idle.start(alarm(ago=300))
    assert quiet(idle.look(**PAGES_ON), idle)
    idle.lease(borrowed(ago=10))
    assert quiet(idle.look(**PAGES_ON), idle)
    idle.later(190)
    assert quiet(idle.look(**PAGES_ON), idle)


def test_a_production_the_first_look_finds_running_is_a_service(rig):
    """The state was lost in a service that runs over its plan; the hold is older than the service."""
    rig.lease(borrowed(ago=7200))
    rig.start(alarm(ago=60))
    rig.look()
    assert rig.receivers() == ["obs"]


def test_an_alarm_that_came_and_went_long_after_a_test_while_the_box_was_silent_is_told(idle):
    idle.lease(borrowed(ago=600))
    idle.look()
    idle.lease()
    idle.later(3600)
    a = alarm(ago=600)
    idle.serve(ended=[dict(a, end=a["start"] + 300, reason="over")])
    idle.look()
    [(to, text)] = idle.told()
    assert to == "obs" and "OVER ALREADY" in text


def test_our_own_trial_on_the_stream_pc_has_no_minutes_after_it(idle):
    idle.lease(held(resources=["stream-snv", "strih-snv"]))
    idle.start(alarm(ago=60))
    r = idle.look()
    assert quiet(r, idle) and "kept: a trial of the alarms made it: snv " in r.stdout
    idle.lease()
    idle.look()
    assert idle.receivers() == ["obs"]


def test_a_state_of_another_version_is_read(idle):
    """The one before has no word of a test, a later one may have words of its own."""
    idle.start(alarm(ago=60))
    idle.look()
    state = json.loads(idle.state.read_text())
    for v in state.values():
        for k in ("plan", "service", "serving", "quiet", "away", "back", "read"):
            v.pop(k, None)
        v["trial"], v["of a later version"] = None, 1
        for r in v["records"]:
            r["of a later version"] = 1
    idle.state.write_text(json.dumps(state))
    idle.lease(borrowed())
    idle.start(alarm("clocks", "dstack", ago=5, words="3 clocks lost their lock: a, b, c"))
    r = idle.look()
    assert (r.returncode, r.stderr, idle.receivers()) == (0, "", ["obs"]), "a production found running then is no service"


def test_an_alarm_of_a_test_that_is_over_as_a_service_begins_is_finished(idle):
    a = alarm(ago=60)
    idle.lease(borrowed())
    idle.start(a)
    assert quiet(idle.look(), idle)
    idle.end(a)
    idle.plan(running=SERVICE)
    idle.look()
    [(to, text)] = idle.told()
    assert to == "obs" and "OVER ALREADY" in text
    assert all(r["done"] and not r["trial"] for r in json.loads(idle.state.read_text())["snv"]["records"])


def test_what_began_before_the_test_is_told(idle):
    idle.lease(borrowed(ago=60))
    idle.start(alarm(ago=300))
    idle.look()
    assert idle.receivers() == ["obs"]


# --- the owner's phone: one page a venue, `lost-<venue>` (#466) ----------------------------------------------

def loses(line, ago=0, words=None):
    return alarm(f"lost:{line}", ago=ago, words=words or f"{line} → strih: never arrived 12 · late 0 · damaged 1 in 5 min")


def keys(rig):
    return [key.rpartition(":")[0] for key, _ in rig.pages()]


@pytest.fixture
def event(known):
    """An event of SNV's plan runs, and its production."""
    known.plan(running=SERVICE)
    return known


def test_what_is_lost_in_an_event_is_one_page_that_says_all_of_it_the_gravest_first(event):
    event.serve(open=[loses("cam2"), alarm("silent:strih-snv"), loses("cam5"), alarm("silent:cam2"),
                      dict(alarm("clock:cam2"), last="cam2 clock: follower not locked")])
    assert event.look(**PAGES_ON).returncode == 0 and event.look(**PAGES_ON).returncode == 0
    assert keys(event) == ["page:lost-snv"]
    text = event.pages()[0][1]
    assert text.startswith("Rig SNV, od ") and "pictures" not in text and "never arrived" not in text
    assert text.index("strih neodpovedá") < text.index("stráca sa obraz alebo zvuk (cam2 → strih, cam5 → strih)") < text.index("bez spoločných hodín: cam2")
    assert event.receivers() == ["obs"], "the session is told all the same"


def test_it_comes_once_however_long_it_lasts(event):
    event.start(loses("cam2"))
    for _ in range(12):
        event.look(**PAGES_ON)
        event.later(601)
    assert len(event.pages()) == 1


def test_a_line_that_comes_and_goes_is_still_the_same_trouble(event):
    for n in range(5):
        a = loses("cam2", ago=5 - n)
        event.start(a)
        event.look(**PAGES_ON)
        event.end(a)
        event.look(**PAGES_ON)
        event.later(1500)
    assert len(event.pages()) == 1


def test_what_begins_half_an_hour_after_the_last_one_ended_is_a_new_page(event):
    a = loses("cam2", ago=9)
    event.start(a)
    event.look(**PAGES_ON)
    event.end(a)
    event.look(**PAGES_ON)
    event.later(1801)
    event.start(loses("cam5"))
    event.look(**PAGES_ON)
    assert len(event.pages()) == 2


def test_a_second_page_only_when_it_gets_worse(event):
    """A computer after lost pictures, the network after a computer; and more than twice the lines, at least three."""
    def then(*more):
        for a in more:
            event.start(a)
        event.look(**PAGES_ON)
        event.later(601)
        event.look(**PAGES_ON)
        event.later(601)
        return len(event.pages())

    assert then(loses("cam2")) == 1
    assert then(loses("cam5")) == 1, "two lines are no more than twice one"
    assert then(loses("cam3")) == 2, "three are"
    assert then(loses("a"), loses("b"), loses("c")) == 2
    assert then(alarm("silent:strih-snv")) == 3
    assert then(alarm("silent:stream-snv")) == 3, "the one behind it is no graver"
    assert then(alarm("network")) == 4


def test_the_lines_a_dead_strih_loses_are_no_second_page(event):
    event.start(alarm("silent:strih-snv"))
    event.look(**PAGES_ON)
    for n in range(8):
        event.start(loses(f"cam{n}"))
    for _ in range(3):
        event.later(601)
        event.look(**PAGES_ON)
    assert len(event.pages()) == 1


def test_a_worse_one_waits_its_ten_minutes(event):
    # airuleset lets one page of a name out in ten minutes.
    event.start(loses("cam2"))
    event.look(**PAGES_ON)
    event.start(alarm("silent:strih-snv"))
    for _ in range(3):
        event.look(**PAGES_ON)
    assert len(event.pages()) == 1
    event.later(601)
    event.look(**PAGES_ON)
    assert len(event.pages()) == 2


def test_lost_clocks_alone_page_nobody(event):
    event.serve(open=[alarm("clocks"), alarm("clock:cam2"), alarm("clock-service:10.0.0.5:8898")])
    r = event.look(**PAGES_ON)
    assert r.returncode == 0 and event.pages() == [] and event.receivers() == ["obs"], "its session is told"
    r = event.look(RIG_ALARM_WATCH_PAGES="lost clocks")
    assert r.returncode == 1 and "no such page: clocks" in r.stderr and event.pages() == []


def test_a_broadcast_with_no_event_in_the_plan_pages_nobody_until_one_begins(idle):
    idle.start(alarm("silent:stream-snv", ago=5))
    for _ in range(2):
        idle.look(**PAGES_ON)
        idle.later(601)
    assert idle.pages() == [] and idle.receivers() == ["obs"], "its session is told"
    idle.plan(running=SERVICE)
    idle.look(**PAGES_ON)
    assert len(idle.pages()) == 1


def test_a_service_that_goes_on_past_its_planned_end_still_pages(event):
    """SNV, 31.12.2026: planned until midnight, on the air until 00:04."""
    event.look(**PAGES_ON)
    event.plan(next_in=86400)
    event.start(alarm("silent:stream-snv"))
    event.look(**PAGES_ON)
    assert len(event.pages()) == 1


def test_the_next_event_pages_what_the_last_one_was_told_of(event):
    event.start(loses("cam2", ago=30))
    event.look(**PAGES_ON)
    event.plan(next_in=86400)
    event.serve(production="off")
    event.look(**PAGES_ON)
    event.plan(running=SERVICE)
    event.serve(production="on")
    event.look(**PAGES_ON)
    assert len(event.pages()) == 2


@pytest.mark.parametrize("production", ["off", "unknown"])
def test_nothing_pages_without_a_production(event, production):
    event.serve(production=production)
    event.start(loses("cam2"))
    event.look(**PAGES_ON)
    assert event.pages() == []


def test_a_box_that_was_switched_off_pages_nobody_again(event):
    """The rig went off a minute after the last picture: nobody knows any more whether something is lost."""
    event.start(loses("cam2", ago=60))
    event.look(**PAGES_ON)
    event.off()
    for _ in range(3):
        event.later(620)
        event.look(**PAGES_ON)
    assert len(event.pages()) == 1
    # Switched on again its server says "on" until it knows better: not a word of it before that.
    event.on()
    event.look(**PAGES_ON)
    event.later(100)
    event.look(**PAGES_ON)
    assert len(event.pages()) == 1
    event.later(520)
    event.look(**PAGES_ON)
    assert len(event.pages()) == 2, "a production runs and the pictures are still lost"


@pytest.mark.parametrize("answers", [True, False], ids=["restreamer answers late", "it never does"])
def test_a_box_back_after_a_long_time_is_not_believed_before_it_read_restreamer(event, answers):
    """It says "a production runs" of the alarm it left open, for as long as nothing tells it better."""
    event.start(loses("cam2", ago=60))
    event.look(**PAGES_ON)
    event.off()
    event.look(**PAGES_ON)
    event.later(3600)
    event.on()
    event.serve(unread_s=5)
    for _ in range(2):
        event.look(**PAGES_ON)
        event.later(300)
    assert len(event.pages()) == 1
    if answers:
        event.serve(unread_s=None)
        event.look(**PAGES_ON)
        event.later(100)
        event.look(**PAGES_ON)
        assert len(event.pages()) == 1, "its no takes a minute to end the production"
        event.later(100)
    else:
        event.later(320)
    event.look(**PAGES_ON)
    assert len(event.pages()) == 2, "a production runs, or nobody can tell for a quarter of an hour"


def test_a_box_that_did_not_answer_for_a_moment_pages_at_once(event):
    event.start(loses("cam2", ago=60))
    event.down()
    event.look(**PAGES_ON)
    event.later(300)
    event.serve()
    event.look(**PAGES_ON)
    assert len(event.pages()) == 1


def test_no_alarm_pages_while_no_page_is_switched_on(event):
    event.serve(open=[loses("cam2"), alarm("silent:stream-snv"), alarm("network")])
    event.look()
    assert event.pages() == []


def test_only_the_causes_switched_on_page(event):
    event.serve(open=[loses("cam2"), alarm("network"), alarm("production:10.0.0.1:8910")])
    event.look(RIG_ALARM_WATCH_PAGES="stream-box")
    assert event.pages() == []
    event.start(alarm("silent:stream-snv"))
    event.look(RIG_ALARM_WATCH_PAGES="stream-box")
    assert keys(event) == ["page:lost-snv"]
    assert "streamovací počítač neodpovedá" in event.pages()[0][1] and "stráca sa" not in event.pages()[0][1]


def test_an_ended_alarm_never_pages(event):
    event.end(loses("cam2", ago=60))
    event.look(**PAGES_ON)
    assert event.pages() == []


@pytest.mark.parametrize("word, code, pages, said", [("error 0", 1, 3, "notify said error"), ("x 1", 1, 3, "did not go out"),
                                                      ("suppressed 0", 1, 1, "was suppressed"), ("dedup 0", 0, 3, "")])
def test_a_page_that_did_not_go_out_is_said_and_tried_again_within_the_pace(event, word, code, pages, said):
    (event.air / "word").write_text(word)
    event.start(loses("cam2"))
    r = event.look(**PAGES_ON)
    assert r.returncode == code and len(errors(r)) == code and said in r.stderr
    for _ in range(4):
        event.look(**PAGES_ON)
    assert len(event.pages()) == pages


def test_a_page_nobody_knows_is_said_and_the_sessions_are_told(event):
    event.start(loses("cam2"))
    r = event.look(RIG_ALARM_WATCH_PAGES="clock")
    assert r.returncode == 1 and "no such page: clock" in r.stderr and event.pages() == [] and event.receivers() == ["obs"]


# --- the state --------------------------------------------------------------------------------------------

@pytest.mark.parametrize("lost", ["", "{torn", "[]", '{"snv": 5}', '{"snv": {"since": 1}}', "type"])
def test_a_lost_state_tells_once_more_and_never_crashes(known, lost):
    known.start(alarm())
    known.look()
    if lost == "type":
        state = json.loads(known.state.read_text())
        state["snv"]["records"][0]["start"] = "soon"
        lost = json.dumps(state)
    if lost:
        known.state.write_text(lost)
    else:
        known.state.unlink()
    for _ in range(2):
        r = known.look()
        assert r.returncode == 0 and "Traceback" not in r.stderr, r.stderr
    assert known.receivers() == ["obs", "obs"] and os.listdir(known.state.parent) == ["state.json"]


def test_a_state_that_cannot_be_written_sends_nothing_and_says_so(rig):
    rig.start(alarm())
    rig.state.parent.parent.write_text("a file where the dir should be")
    r = rig.look(**PAGES_ON)
    assert r.returncode == 1 and len(errors(r)) == 1 and "cannot be written" in r.stderr and rig.told() == []


def test_words_of_a_box_cannot_break_a_command_or_the_journal(known):
    known.start(alarm("k\nERROR: x", "ob\x00s\n", words="a\x00b\nc" + "d" * 5000, reason="x"))
    known.sessions("dcontroller")
    r = known.look()
    assert r.returncode == 0 and errors(r) == []
    assert all(c.isprintable() or c == "\n" for c in known.told()[-1][1]) and len(known.told()[-1][1]) < 1500


# --- the venues and the units -----------------------------------------------------------------------------

def test_the_repos_venues_are_read_from_their_own_boxes(monkeypatch):
    monkeypatch.delenv("RIG_ALARM_WATCH_VENUES")
    rig, asked = watch.boxes(), []
    monkeypatch.setattr(watch.rig_http, "get_json", lambda *a: asked.append(a))
    for box in rig.values():
        box.get("/api/alarms")
    url = "https://dcontroller.newlevel.media/api/alarms"
    assert sorted(rig) == ["pp", "snv"] and asked == [(url, 10, "10.76.8.205"), (url, 10, None)]
    assert f"curl --resolve dcontroller.newlevel.media:443:10.76.8.205 {url}" in rig["pp"].link()
    assert "(len zo siete v PP)" in rig["pp"].page("pp") and "siete" not in rig["snv"].page("snv")


def test_venues_that_do_not_read_are_said(rig):
    rig.venues.write_text("[snv]\n")
    r = rig.look()
    assert r.returncode == 1 and len(errors(r)) == 1 and "the venues were not read" in r.stderr


def test_the_timer_runs_the_one_look_and_only_it_is_enabled_and_no_page_is_on():
    units = {}
    for kind in ("service", "timer"):
        units[kind] = configparser.ConfigParser(interpolation=None, strict=False)
        units[kind].optionxform = str
        units[kind].read(ROOT / "rig" / "units" / f"rig-alarm-watch.{kind}")
    service, timer = units["service"], units["timer"]
    assert timer["Timer"]["OnCalendar"] == "*:*:00/30" and timer["Install"]["WantedBy"] == "timers.target"
    assert service["Service"]["Type"] == "oneshot" and "Install" not in service
    assert "Environment" not in service["Service"]
    # two venues hung on both reads, the lease, the budget used up, then one last page and one last message
    worst = 4 * watch.READ_TIMEOUT_S + common.READ_TIMEOUT_S + watch.SEND_BUDGET_S + common.NOTIFY_TIMEOUT_S + common.PEER_TIMEOUT_S
    assert int(service["Service"]["TimeoutStartSec"]) > worst
    assert service["Service"]["ExecStart"].endswith("/opt/rig-live/current/watch/rig_alarm_watch.py")
