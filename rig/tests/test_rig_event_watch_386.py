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


def plan(now: int, own: dict | None = None, weekly: dict | None = None, production: bool = False, name="Service",
         ahead_s: int = 0) -> dict:
    """The plan at NOW as the server gives it: WEEKLY {weekday: times}, every Sunday 08:00 to 13:00 when none is given,
    and OWN {day: times}, times being [(from, to), ...]. The venue's clock is AHEAD_S ahead."""
    weekly, own, now = {"sunday": [("08:00", "13:00")]} if weekly is None else weekly, own or {}, now + ahead_s
    today, days = datetime.fromtimestamp(now, TZ).date(), []

    def event(day: str, f: str, t: str) -> dict:
        until = date.fromisoformat(day) + timedelta(days=t <= f)
        return {"day": day, "from": f, "to": t, "name": name, "start": at(day, f), "end": at(until.isoformat(), t)}
    for n in range(-1, 56):
        d = today + timedelta(days=n)
        times = own.get(d.isoformat(), weekly.get(f"{d:%A}".lower(), []))
        if times or d.isoformat() in own:
            days.append({"day": d.isoformat(), "weekday": f"{d:%A}".lower(), "own": d.isoformat() in own,
                         "events": [event(d.isoformat(), *x) for x in sorted(times)]})
    running = next((e for d in days for e in d["events"] if e["start"] <= now < e["end"]), None)
    slots = [{"slot": s, "events": [{"from": f, "to": t, "name": name} for f, t in x]} for s, x in {**weekly, **own}.items()]
    return {"now": now, "stop": bool(running or production), "running": running, "next": None, "plan": slots,
            "upcoming": [d for d in days if d["day"] >= today.isoformat()]}


class Told:
    """The watch over a time: one look a minute, every message `obs` takes."""

    def __init__(self, start: int):
        self.s, self.now, self.all = decision.State(), start, []

    def until(self, end: int, *venues, **plan_of):
        """Looks until END; VENUES {name: plan's arguments, None = silent}, one `snv` with PLAN_OF when none is given."""
        venues = venues[0] if venues else {"snv": plan_of}
        while self.now < end:
            for name, args in venues.items():
                if args is not None:
                    decision.look(name, self.s, plan(self.now, **args), self.now)
            decision.tell(self.s, list(venues), self.now)
            decision.forget(self.s, ["obs"], self.now)
            if things := decision.due(self.s, ["obs"], self.now).get("obs"):
                self.all.append((self.now, [t.line for t in things]))
                decision.taken("obs", things)
            assert decision.restore(json.loads(json.dumps(decision.stored(self.s)))) == self.s
            self.now += 60
        return self

    def new(self) -> list:
        """What was told since the last ask: [(local time, line), ...]."""
        out = [(f"{datetime.fromtimestamp(t, TZ):%d.%m. %H:%M}", line) for t, lines in self.all for line in lines]
        self.all = []
        return out


STOP = ("in that time all development and every new version stop. Finish and check before it, or go on after it.")


def test_an_event_is_told_twelve_hours_before_and_its_end_once_each():
    told = Told(at("2026-12-25", "12:00")).until(at("2026-12-29", "12:00"))
    assert told.new() == [
        ("26.12. 20:00", f"SNV, Sun 27.12.2026 08:00–13:00 Service: {STOP}"),
        ("27.12. 13:02", "SNV: the event is over (Sun 27.12.2026 08:00–13:00 Service). Work may go on.")]


def test_a_production_past_its_event_keeps_the_end_back_and_one_outside_any_event_is_told_to_nobody():
    told = Told(at("2026-12-27", "07:00")).until(at("2026-12-27", "13:00"))
    told.new()
    assert told.until(at("2026-12-27", "15:30"), production=True).new() == []
    assert [t for t, _ in told.until(at("2026-12-27", "18:00")).new()] == ["27.12. 15:32"]
    told.until(at("2026-12-30", "10:00")).until(at("2026-12-30", "10:20"), production=True)
    assert told.until(at("2026-12-30", "18:00")).new() == []


@pytest.mark.parametrize(("own", "said", "stop"), [
    ({"2026-12-27": [("10:00", "15:00")]}, "changed to 10:00–15:00 Service, it was 08:00–13:00 Service. In that",
     "26.12. 22:00"),
    ({"2026-12-27": []}, "changed to no event, it was 08:00–13:00 Service.", None),
    ({"2026-12-31": [("20:00", "02:00")]}, "changed to 20:00–02:00 Service, it was no event. In that", "26.12. 20:00"),
])
def test_a_changed_day_is_told_after_two_minutes_and_its_stop_still_comes(own, said, stop):
    told = Told(at("2026-12-25", "12:00")).until(at("2026-12-25", "12:05"))
    assert told.new() == []
    told.until(at("2026-12-27", "07:00"), own=own)
    got = told.new()
    assert got[0][0] == "25.12. 12:07" and said in got[0][1]
    assert [t for t, line in got[1:] if STOP in line] == ([stop] if stop else [])


def test_a_changed_weekly_time_a_new_weekday_and_their_stops():
    told = Told(at("2026-12-28", "09:00")).until(at("2026-12-28", "10:00"))
    weekly = {"sunday": [("09:00", "13:00")], "wednesday": [("18:00", "21:00")]}
    got = told.until(at("2026-12-28", "12:00"), weekly=weekly).new()
    assert {t for t, _ in got} == {"28.12. 10:02"}
    assert [line.split(":")[0] for _, line in got] == [
        "SNV, Wed 30.12.2026", "SNV, Sun 3.1.2027", "SNV, Wed 6.1.2027", "SNV, Sun 10.1.2027"]
    got = told.until(at("2027-01-04", "00:00"), weekly=weekly).new()
    assert [t for t, line in got if STOP in line] == ["30.12. 06:00", "02.01. 21:00"]


@pytest.mark.parametrize("own", [{SUNDAY: []}, {"2026-12-31": [("18:00", "20:00")]}, {SUNDAY: [("09:00", "13:00")]}])
def test_a_change_taken_back_within_two_minutes_is_told_to_nobody(own):
    for start in (at("2026-12-25", "12:00"), at("2026-12-26", "22:00"), at(SUNDAY, "10:00")):
        told = Told(start).until(start + 300)
        told.new()
        told.until(start + 420, own=own)
        assert told.until(start + 1800).new() == []


def test_a_day_added_and_taken_off_and_another_name_are_told_to_nobody():
    told = Told(at("2026-12-25", "12:00")).until(at("2026-12-25", "13:00"))
    told.until(at("2026-12-25", "13:01"), own={"2026-12-31": [("18:00", "20:00")]})
    told.until(at("2026-12-25", "15:00"), own={"2026-12-31": []})
    told.until(at("2026-12-25", "16:00"), own={"2027-01-21": []})
    assert told.until(at("2026-12-26", "12:00"), name="Christmas").new() == []


def test_a_far_day_is_told_when_it_comes_into_the_two_weeks():
    told = Told(at("2026-12-28", "12:00")).until(at("2027-01-06", "12:00"), own={"2027-01-19": [("09:00", "12:00")]})
    assert [t for t, line in told.new() if "Tue 19.1.2027" in line] == ["06.01. 00:02"]


def test_an_event_over_midnight_keeps_its_stop_and_its_end():
    own = {"2026-12-31": [("20:00", "02:00")]}
    told = Told(at("2027-01-01", "00:05"))
    told.s = Told(at("2026-12-31", "12:00")).until(at("2026-12-31", "12:05"), own=own).s
    for state in (told.s, decision.State()):  # a session that comes on after midnight, a watch that starts then
        for t in state.things:
            t.told = [who for who in t.told if who == "*"]
        told.s, told.now = state, at("2027-01-01", "00:05")
        got = told.until(at("2027-01-01", "03:00"), own=own).new()
        assert [(t, "every new version stop" in line, "is over (Thu 31.12.2026 20:00–02:00" in line) for t, line in got
                ] == [("01.01. 00:05", True, False), ("01.01. 02:02", False, True)]


def test_an_event_changed_or_taken_off_while_it_runs():
    told = Told(at(SUNDAY, "07:00")).until(at(SUNDAY, "12:00"))
    told.new()
    longer = told.until(at(SUNDAY, "16:00"), own={SUNDAY: [("08:00", "14:00")]}).new()
    assert [t for t, _ in longer] == ["27.12. 12:02", "27.12. 14:02"]
    assert "changed to 08:00–14:00" in longer[0][1] and "(Sun 27.12.2026 08:00–14:00 Service)" in longer[1][1]
    told = Told(at(SUNDAY, "07:00")).until(at(SUNDAY, "10:00"))
    told.new()
    off = told.until(at(SUNDAY, "18:00"), own={SUNDAY: []}).new()
    assert [(t, line.split(" (")[0]) for t, line in off] == [
        ("27.12. 10:02", "SNV, Sun 27.12.2026: the plan changed to no event, it was 08:00–13:00 Service."),
        ("27.12. 10:02", "SNV: the event is over")]
    # The weekly plan changed after the event: today is done.
    told = Told(at(SUNDAY, "07:00")).until(at(SUNDAY, "14:00"))
    told.new()
    late = told.until(at(SUNDAY, "15:00"), weekly={"sunday": [("09:00", "12:00")]}).new()
    assert [line.split(":")[0] for _, line in late] == ["SNV, Sun 3.1.2027"]


def test_a_silent_venue_still_has_its_stop_told_and_no_end_days_later():
    told = Told(at("2026-12-26", "12:00")).until(at("2026-12-26", "18:00"))
    assert [t for t, _ in told.until(at(SUNDAY, "07:00"), {"snv": None}).new()] == ["26.12. 20:00"]
    assert told.until(at(SUNDAY, "12:50")).new() == []
    assert told.until(at("2026-12-30", "10:00"), {"snv": None}).new() == []
    assert told.until(at("2026-12-30", "12:00")).new() == []
    # Silent all the week, or in the event with a production after it: no end is made up from the times.
    told = Told(at("2026-12-26", "12:00")).until(at("2026-12-26", "18:00"))
    assert [t for t, _ in told.until(at("2027-01-05", "12:00"), {"snv": None}).new()] == ["26.12. 20:00", "02.01. 20:00"]
    told = Told(at(SUNDAY, "07:00")).until(at(SUNDAY, "07:50"))
    told.new()
    told.until(at(SUNDAY, "14:00"), {"snv": None}).until(at(SUNDAY, "14:30"), production=True)
    assert told.until(at(SUNDAY, "18:00")).new() == []
    # Silent only over the end: told when it answers again.
    told = Told(at(SUNDAY, "07:00")).until(at(SUNDAY, "12:50"))
    told.new()
    told.until(at(SUNDAY, "13:30"), {"snv": None})
    assert [t for t, _ in told.until(at(SUNDAY, "15:00")).new()] == ["27.12. 13:32"]


def test_two_venues_with_one_event_are_one_message_and_the_end_says_what_still_runs():
    both = {"snv": {}, "pp": {}}
    told = Told(at("2026-12-26", "12:00")).until(at(SUNDAY, "18:00"), both)
    assert [(t, len(lines)) for t, lines in told.all] == [(at("2026-12-26", "20:00"), 2), (at(SUNDAY, "13:02"), 2)]
    told = Told(at(SUNDAY, "07:00")).until(at(SUNDAY, "13:00"), both)
    told.new()
    told.until(at(SUNDAY, "14:00"), {"snv": {}, "pp": {"production": True}})
    told.until(at(SUNDAY, "16:00"), both)
    assert [(t, line.split("). ")[1]) for t, line in told.new()] == [
        ("27.12. 13:02", "PP's production still runs: the stop holds."), ("27.12. 14:02", "Work may go on.")]


@pytest.mark.parametrize(("pp", "pp_silent_from", "said"), [
    ({}, "12:50", "Work may go on."),
    ({"weekly": {"sunday": [("08:00", "14:00")]}}, "12:50", "PP's event runs until 14:00: the stop holds."),
    ({"weekly": {}, "production": True}, None, "Work may go on, but not at PP, where a production runs."),
])
def test_an_end_says_how_the_other_venue_stands(pp, pp_silent_from, said):
    told = Told(at(SUNDAY, "07:00")).until(at(SUNDAY, pp_silent_from or "12:50"), {"snv": {}, "pp": pp})
    told.new()
    told.until(at(SUNDAY, "13:30"), {"snv": {}, "pp": None if pp_silent_from else pp})
    assert [(t, line.split("). ")[1]) for t, line in told.new()] == [("27.12. 13:02", said)]


def test_an_event_taken_off_just_before_it_starts_has_no_end():
    told = Told(at(SUNDAY, "07:00")).until(at(SUNDAY, "07:59"))
    told.new()
    got = told.until(at(SUNDAY, "18:00"), own={SUNDAY: []}).new()
    assert [line.split(", it was")[0] for _, line in got] == ["SNV, Sun 27.12.2026: the plan changed to no event"]


def test_a_weekly_entry_out_of_order_is_no_change():
    weekly = {"sunday": [("18:00", "20:00"), ("08:00", "13:00")]}
    told = Told(at("2026-12-28", "09:00")).until(at("2027-01-02", "12:00"), weekly=weekly)
    assert told.new() == []


def test_two_events_of_a_day_are_one_stop_and_two_ends():
    own = {SUNDAY: [("08:00", "13:00"), ("18:00", "21:00")]}
    told = Told(at("2026-12-26", "12:00")).until(at("2026-12-26", "12:05"), own=own)
    told.new()
    got = told.until(at("2026-12-28", "00:00"), own=own).new()
    assert [t for t, _ in got] == ["26.12. 20:00", "27.12. 13:02", "27.12. 21:02"]
    assert "08:00–13:00 Service, 18:00–21:00 Service: in that time" in got[0][1]
    assert got[1][1] == ("SNV: the event is over (Sun 27.12.2026 08:00–13:00 Service). Work may go on until the next: "
                         "SNV Sun 27.12.2026 18:00–21:00 Service.")


def test_a_venue_whose_clock_is_ahead_changes_nothing():
    for own, more in (({}, []), ({"2027-01-09": [("18:00", "20:00")]}, ["26.12. 23:58"])):  # in reach by its clock
        told = Told(at("2026-12-26", "12:00")).until(at("2026-12-28", "12:00"), own=own, ahead_s=240)
        assert [t for t, _ in told.new()] == ["26.12. 20:00", *more, "27.12. 13:00"]


def test_a_change_within_the_last_twelve_hours_is_the_stop_itself():
    told = Told(at("2026-12-26", "19:00")).until(at("2026-12-26", "21:00"))
    assert len(told.new()) == 1
    got = told.until(at(SUNDAY, "11:00"), own={SUNDAY: [("07:00", "12:00")]}).new()
    assert len(got) == 1 and "changed to 07:00–12:00" in got[0][1] and "every new version stop" in got[0][1]
    # A little before the stop counts, too: nobody is told the same twice in an evening.
    told = Told(at("2026-12-26", "19:00")).until(at("2026-12-26", "19:30"))
    got = told.until(at(SUNDAY, "11:00"), own={SUNDAY: [("08:30", "13:00")]}).new()
    assert [t for t, _ in got] == ["26.12. 19:32"]


def test_who_did_not_take_it_is_asked_again_and_learns_the_plan_as_it_is():
    now, s = at("2026-12-26", "20:00"), decision.State()
    decision.look("snv", s, plan(now), now)
    decision.tell(s, ["snv"], now)
    decision.refused("obs", s.things, "obs has no live session: only the owner starts sessions", now)
    decision.refused("dstack", s.things, "not delivered: home did not confirm, outcome unknown", now)
    assert decision.due(s, ALL, now + 599) == {}
    assert list(decision.due(s, ALL, now + 600)) == ["obs"]
    assert list(decision.due(s, ALL, now + 3600)) == ALL
    decision.taken("obs", decision.due(s, ALL, now + 600)["obs"])
    for t in (now + 600, now + 720):  # what is new does not wait for the hour
        decision.look("snv", s, plan(t, {SUNDAY: [("10:00", "15:00")]}), t)
    assert [t.line.split(":", 1)[1][:33] for t in decision.due(s, ALL, t)["dstack"]] == [" the plan changed to 10:00–15:00 S"[:33]]
    end = at(SUNDAY, "15:00")
    assert decision.due(s, ALL, end) == {}
    assert decision.forget(s, ALL, end) == [f"change snv {SUNDAY} {now + 720}: not taken by dstack, obs"]
    assert s.things == []


def test_an_answer_that_is_no_plan_changes_nothing():
    s, now = decision.State(), at("2026-12-26", "20:00")
    decision.look("snv", s, plan(now, {"2026-12-31": [("20:00", "23:00")]}), now)
    raw = json.loads(json.dumps(decision.stored(s)))
    for bad in ({}, {**plan(now), "upcoming": [{"day": "x"}]}, {"upcoming": [], "stop": False}, []):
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
    return {"now": now, "stop": True, "running": event, "next": None, "upcoming": upcoming,
            "plan": [{"slot": f"{day:%A}".lower(), "events": [event]}]}


def test_the_script_tells_every_project_once_and_a_venue_with_no_plan_is_no_failure(rig, tmp_path):
    rig.says("snv", running_now())
    first = rig.look()
    assert first.returncode == 0, first.stderr
    assert "pp: no plan of events there (HTTP 404)" in first.stdout
    assert [to for to, _ in rig.sent()] == ["dstack", "obs"]
    text = rig.sent()[1][1]
    assert "- SNV, " in text and "Now: in that time all development and every new version stop" in text
    assert "/snv/api/events" in text and "/pp/api/events" in text
    assert "dstack did not take stop snv" in first.stdout and "taken by obs: stop snv" in first.stdout
    # Nothing new: nobody is asked again, the one that was off not before its time.
    assert rig.look().returncode == 0
    assert len(rig.sent()) == 2
    state = json.loads(rig.state.read_text())
    state["things"][0]["later"]["dstack"] -= 601
    rig.state.write_text(json.dumps(state))
    rig.sessions(obs="live", dstack="live")
    assert "taken by dstack: stop snv" in rig.look().stdout
    # The event ends: both hear it.
    ended = running_now()
    ended["upcoming"][0]["events"][0]["end"] = ended["now"] - 1
    rig.says("snv", ended | {"stop": False, "running": None})
    rig.look()
    state = json.loads(rig.state.read_text())
    state["venues"]["snv"]["clear"] -= 121
    for day in state["venues"]["snv"]["days"].values():  # begun before midnight, its day is not in the answer any more
        for event in day["events"]:
            event[1] = min(event[1], ended["now"] - 1)
    rig.state.write_text(json.dumps(state))
    (tmp_path / "pace.json").unlink()
    assert rig.look().returncode == 0
    assert [(to, "the event is over (" in text) for to, text in rig.sent()[3:]] == [("dstack", True), ("obs", True)]


def test_an_answer_that_is_no_plan_a_lost_state_and_a_missing_projects_file_are_said(rig, tmp_path):
    rig.says("snv", {"stop": "no"})
    bad = rig.look()
    assert bad.returncode == 1 and "ERROR: snv: its /api/events is no plan" in bad.stderr
    rig.says("snv", {}, 500)
    broken = rig.look()
    assert broken.returncode == 1 and "ERROR: snv: its /api/events answers HTTP 500" in broken.stderr
    rig.says("snv", running_now())
    rig.state.write_text("{")
    assert rig.look().returncode == 0
    (tmp_path / "projects.toml").write_text("rig = []\n")
    none = rig.look()
    assert none.returncode == 1 and "ERROR: the venues or the projects were not read" in none.stderr


def test_the_last_try_is_left_to_an_alarm_that_starts(rig, tmp_path):
    rig.says("snv", running_now())
    now = int(datetime.now(TZ).timestamp())
    (tmp_path / "pace.json").write_text(json.dumps({"obs": [now - 60, now - 30]}))
    assert "obs did not take stop snv" in rig.look().stdout
    assert [to for to, _ in rig.sent()] == ["dstack"]
    # Not asked is not refused: the next look asks as soon as the pace lets it.
    (tmp_path / "pace.json").write_text("{}")
    assert "taken by obs: stop snv" in rig.look().stdout


def test_the_projects_are_named_once_and_the_unit_runs_the_installed_release():
    names = tomllib.loads((ROOT / "rig" / "facts" / "projects.toml").read_text())["rig"]
    assert len(names) == len(set(names)) and names == sorted(names)
    assert all(re.fullmatch(r"[a-z][a-z-]*", n) for n in names) and "dcontroller" in names
    unit = configparser.ConfigParser(strict=False, interpolation=None)
    unit.optionxform = str
    unit.read(ROOT / "rig" / "units" / "rig-event-watch.service")
    assert unit["Service"]["ExecStart"].endswith("/opt/rig-live/current/watch/rig_event_watch.py")
