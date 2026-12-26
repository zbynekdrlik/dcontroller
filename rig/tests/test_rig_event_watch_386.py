"""dcontroller#386 -- the event watch: every project of the rig is told once of a changed plan, of the stop that comes
and of the event's end, whatever its session does meanwhile.

The decision is pure and is tested over plans as `GET /api/events` gives them; the script runs as its unit runs it (a
process of its own) against a stand-in of a venue's dcontroller and airuleset's command (watch_stands.py). Nothing here
reads a venue, sends a message or writes the account's state (conftest.py)."""
from __future__ import annotations

import configparser
import json
import os
import pathlib
import re
import subprocess
import sys
import threading
import tomllib
from datetime import date, datetime, timedelta
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from zoneinfo import ZoneInfo

import pytest

from watch_stands import PEER_STUB

ROOT = pathlib.Path(__file__).resolve().parents[2]
WATCH = ROOT / "rig" / "watch"
sys.path.insert(0, str(WATCH))
import rig_event_watch_decision as decision  # noqa: E402

TZ = ZoneInfo("Europe/Bratislava")
SUNDAY = "2026-12-27"
ALL = ["dstack", "obs"]


def at(day: str, clock: str) -> int:
    return int(datetime.fromisoformat(f"{day}T{clock}").replace(tzinfo=TZ).timestamp())


def plan(now: int, own: dict | None = None, weekly=("08:00", "13:00"), production: bool = False) -> dict:
    """The plan at NOW as the server gives it: every Sunday at WEEKLY, and OWN {day: (from, to) or None}."""
    today, days = datetime.fromtimestamp(now, TZ).date(), []
    for n in range(56):
        day = (today + timedelta(days=n)).isoformat()
        mine = (own or {}).get(day, ())
        times = [mine] if mine else [] if mine is None or date.fromisoformat(day).weekday() != 6 else [weekly]
        if times or mine is None:
            events = [{"day": day, "from": f, "to": t, "name": "Service", "start": at(day, f), "end": at(day, t)}
                      for f, t in times]
            days.append({"day": day, "weekday": "x", "events": events, "own": mine != ()})
    running = next((e for d in days for e in d["events"] if e["start"] <= now < e["end"]), None)
    return {"now": now, "stop": bool(running or production), "running": running, "next": None, "upcoming": days,
            "plan": []}


def lines(s: decision.State, now: int, project: str = "obs") -> list:
    """What PROJECT is told at NOW; it takes it."""
    things = decision.due(s, ALL, now).get(project, [])
    decision.taken(s, project, things)
    return [t.line for t in things]


def test_an_event_is_told_twelve_hours_before_and_its_end_once_each():
    s, looks = decision.State(), []
    start, end = at(SUNDAY, "08:00"), at(SUNDAY, "13:00")
    for now in range(at("2026-12-26", "15:00"), at(SUNDAY, "18:00"), 60):
        decision.look("snv", s, plan(now), now)
        looks += [(now, line) for line in lines(s, now)]
        assert decision.forget(s, ["obs"], now) == []
    assert [now for now, _ in looks] == [start - 12 * 3600, end]
    assert looks[0][1] == ("SNV, Sun 27.12.2026 08:00–13:00 Service: from its start to its end no development on the rig "
                           "and no new version. Finish and check before it, or go on after it.")
    assert looks[1][1] == ("SNV: the event is over (Sun 27.12.2026 08:00–13:00 Service). Work on the rig may go on.")


def test_a_production_past_its_event_keeps_the_end_back():
    s, end = decision.State(), at(SUNDAY, "13:00")
    decision.look("snv", s, plan(end - 60), end - 60)
    lines(s, end - 60)
    decision.look("snv", s, plan(end, production=True), end)
    assert lines(s, end) == []
    decision.look("snv", s, plan(end + 1800), end + 1800)
    assert [line[:26] for line in lines(s, end + 1800)] == ["SNV: the event is over (Su"]


@pytest.mark.parametrize(("own", "said"), [
    ({"2026-12-27": ("10:00", "15:00")}, "Sun 27.12.2026: the plan changed to 10:00–15:00 Service, it was 08:00–13:00 Service."),
    ({"2026-12-27": None}, "Sun 27.12.2026: the plan changed to no event, it was 08:00–13:00 Service."),
    ({"2026-12-31": ("20:00", "23:00")}, "Thu 31.12.2026: the plan changed to 20:00–23:00 Service."),
])
def test_a_changed_plan_is_told_once_after_it_has_stood_two_minutes(own, said):
    s, now = decision.State(), at("2026-12-25", "12:00")
    decision.look("snv", s, plan(now), now)
    assert lines(s, now) == []
    told = []
    for t in range(now + 60, now + 1800, 60):
        decision.look("snv", s, plan(t, own), t)
        told += [(t, line) for line in lines(s, t)]
    assert len(told) == 1 and said in told[0][1] and told[0][0] == now + 60 + 120


def test_a_change_taken_back_within_two_minutes_and_a_day_that_comes_nearer_are_told_to_nobody():
    s, now = decision.State(), at("2026-12-28", "09:00")
    decision.look("snv", s, plan(now), now)
    decision.look("snv", s, plan(now + 60, {"2027-01-03": None}), now + 60)
    for t in range(now + 120, now + 5 * 86400, 3600):  # another Sunday comes into the two weeks
        decision.look("snv", s, plan(t), t)
        assert lines(s, t) == []


def test_another_weekly_time_is_told_for_the_days_of_two_weeks_and_a_far_day_when_it_comes_near():
    s, now = decision.State(), at("2026-12-28", "09:00")
    far = {"2027-02-01": ("09:00", "12:00")}
    decision.look("snv", s, plan(now, far), now)
    for t in (now + 60, now + 180):
        decision.look("snv", s, plan(t, far, weekly=("09:00", "13:00")), t)
    got = lines(s, now + 180)
    assert [line.split(":")[0] for line in got] == ["SNV, Sun 3.1.2027", "SNV, Sun 10.1.2027"]
    for t in (at("2027-01-19", "00:01"), at("2027-01-19", "00:04")):
        decision.look("snv", s, plan(t, far, weekly=("09:00", "13:00")), t)
    assert any("Mon 1.2.2027" in line for line in lines(s, at("2027-01-19", "00:04")))


def test_a_change_within_the_last_twelve_hours_is_the_stop_itself_and_an_event_moved_away_is_no_stop():
    s, now = decision.State(), at("2026-12-26", "21:00")
    decision.look("snv", s, plan(now), now)
    assert [line[-9:] for line in lines(s, now)] == ["after it."]
    moved = {SUNDAY: ("07:00", "12:00")}
    for t in (now + 60, now + 180, now + 240):
        decision.look("snv", s, plan(t, moved), t)
    got = lines(s, now + 240)
    assert len(got) == 1 and "changed to 07:00–12:00" in got[0] and "no new version" in got[0]
    # dstack was off all the time: it learns the plan as it is, not the old time.
    late = lines(s, now + 240, "dstack")
    assert len(late) == 1 and "07:00–12:00" in late[0]


def test_a_project_that_did_not_take_it_is_asked_again_after_ten_minutes_until_it_is_over():
    s, now = decision.State(), at("2026-12-26", "20:00")
    decision.look("snv", s, plan(now), now)
    s.tried["obs"] = now
    assert list(decision.due(s, ALL, now + 599)) == ["dstack"]
    assert list(decision.due(s, ALL, now + 600)) == ["dstack", "obs"]
    decision.taken(s, "obs", decision.due(s, ALL, now + 600)["obs"])
    end = at(SUNDAY, "13:00")
    assert decision.due(s, ALL, end) == {}
    assert decision.forget(s, ALL, end) == [f"stop snv {at(SUNDAY, '08:00')} was never taken by dstack"]
    assert s.things == []


def test_a_state_comes_back_as_it_was_and_an_answer_that_is_no_plan_changes_nothing():
    s, now = decision.State(), at("2026-12-26", "20:00")
    decision.look("snv", s, plan(now, {"2026-12-31": ("20:00", "23:00")}), now)
    s.tried["obs"] = now
    raw = json.loads(json.dumps(decision.stored(s)))
    assert decision.restore(raw) == s
    for bad in ({}, {"upcoming": [{"day": "x"}]}, {"upcoming": [], "stop": False}, []):
        with pytest.raises((KeyError, TypeError, ValueError, AttributeError)):
            decision.look("snv", s, bad, now)
    assert decision.stored(s) == raw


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
    def __init__(self, tmp):
        self.air, self.state = tmp / "air", tmp / "state" / "state.json"
        self.air.mkdir()
        (self.air / "peer_channel.py").write_text(PEER_STUB)
        self.sessions(obs="live", dstack="offline")
        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.server.answers = {}
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        port = self.server.server_address[1]
        venue = ('[{0}]\nlease = "{0}"\nreadiness_url = "http://127.0.0.1:{1}/{0}/api/readiness"\ncam_login = "x"\n'
                 'stream_login = "x"\ncamera_input = "1920x1080@60"\n')
        (tmp / "venues.toml").write_text(venue.format("pp", port) + venue.format("snv", port))
        (tmp / "projects.toml").write_text('rig = ["dstack", "obs"]\n')
        self.env = {**os.environ, "RIG_ALARM_WATCH_VENUES": str(tmp / "venues.toml"),
                    "RIG_EVENT_WATCH_PROJECTS": str(tmp / "projects.toml"), "RIG_EVENT_WATCH_STATE": str(self.state),
                    "RIG_WATCH_PACE": str(tmp / "pace.json"), "RIG_PEER_CHANNEL": str(self.air / "peer_channel.py")}

    def sessions(self, **how):
        (self.air / "sessions").write_text(json.dumps(how))

    def says(self, venue: str, doc, status: int = 200):
        self.server.answers[f"/{venue}/api/events"] = (status, json.dumps(doc).encode())

    def look(self):
        return subprocess.run([sys.executable, str(WATCH / "rig_event_watch.py")], env=self.env, capture_output=True,
                              encoding="utf-8", timeout=60)

    def sent(self) -> list:
        path = self.air / "peer-calls"
        calls = [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []
        return [(c["args"][-1], c["text"]) for c in calls]


@pytest.fixture
def rig(tmp_path):
    r = Rig(tmp_path)
    yield r
    r.server.shutdown()


def running_now() -> dict:
    """An event that began an hour ago, whatever the time is."""
    now = int(datetime.now(TZ).timestamp())
    day = datetime.fromtimestamp(now - 3600, TZ)
    event = {"day": day.date().isoformat(), "from": f"{day:%H:%M}", "to": "23:59", "name": "Now", "start": now - 3600,
             "end": now + 3600}
    upcoming = [{"day": event["day"], "weekday": "x", "events": [event], "own": False}]
    return {"now": now, "stop": True, "running": event, "next": None, "upcoming": upcoming, "plan": []}


def test_the_script_tells_every_project_once_and_a_venue_with_no_plan_is_no_failure(rig):
    rig.says("snv", running_now())
    first = rig.look()
    assert first.returncode == 0, first.stderr
    assert "pp: no plan of events there: HTTP 404" in first.stdout
    assert [to for to, _ in rig.sent()] == ["dstack", "obs"]
    text = rig.sent()[1][1]
    assert "- SNV, " in text and "Now: from its start to its end no development on the rig and no new version" in text
    assert "/snv/api/events" in text and "/pp/api/events" in text
    assert "dstack did not take stop snv" in first.stdout and "taken by obs: stop snv" in first.stdout
    # Nothing new: nobody is asked again, the one that was off not before its time.
    assert rig.look().returncode == 0
    assert len(rig.sent()) == 2
    state = json.loads(rig.state.read_text())
    state["tried"]["dstack"] -= 601
    rig.state.write_text(json.dumps(state))
    rig.sessions(obs="live", dstack="live")
    assert "taken by dstack: stop snv" in rig.look().stdout
    # The event ends: both hear it.
    over = running_now() | {"stop": False, "running": None, "upcoming": []}
    rig.says("snv", over)
    assert rig.look().returncode == 0
    assert [(to, "the event is over (" in text) for to, text in rig.sent()[3:]] == [("dstack", True), ("obs", True)]


def test_an_answer_that_is_no_plan_a_lost_state_and_a_missing_projects_file_are_said(rig, tmp_path):
    rig.says("snv", {"stop": "no"})
    bad = rig.look()
    assert bad.returncode == 1 and "ERROR: snv: its /api/events is no plan" in bad.stderr
    rig.says("snv", running_now())
    rig.state.write_text("{")
    assert rig.look().returncode == 0
    (tmp_path / "projects.toml").write_text("rig = []\n")
    none = rig.look()
    assert none.returncode == 1 and "ERROR: the venues or the projects were not read" in none.stderr


def test_the_projects_are_named_once_and_the_unit_runs_the_installed_release():
    names = tomllib.loads((ROOT / "rig" / "facts" / "projects.toml").read_text())["rig"]
    assert len(names) == len(set(names)) and names == sorted(names)
    assert all(re.fullmatch(r"[a-z][a-z-]*", n) for n in names) and "dcontroller" in names
    unit = configparser.ConfigParser(strict=False, interpolation=None)
    unit.optionxform = str
    unit.read(ROOT / "rig" / "units" / "rig-event-watch.service")
    assert unit["Service"]["ExecStart"].endswith("/opt/rig-live/current/watch/rig_event_watch.py")
