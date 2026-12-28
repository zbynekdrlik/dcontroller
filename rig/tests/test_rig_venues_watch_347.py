"""dcontroller#347 -- the daily look whether PP runs older versions than SNV, as its unit runs it (a process of its own)
against a stand-in of both venues' dcontrollers and airuleset's command (watch_stands.py). Nothing here reads a venue,
sends a message or writes the account's state (conftest.py)."""
from __future__ import annotations

import configparser
import json
import os
import pathlib
import subprocess
import sys
import threading
import tomllib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import pytest

from watch_stands import PEER_STUB

ROOT = pathlib.Path(__file__).resolve().parents[2]
WATCH = ROOT / "rig" / "watch" / "rig_venues_watch.py"
sys.path.insert(0, str(WATCH.parent))
import rig_venues_watch as watch  # noqa: E402

DAY = 24 * 3600


def service(app: str, version, where: str = "a", **more) -> dict:
    return {"app": app, "id": f"{where}:1", "version": version, "machine": {"name": where}, **more}


SNV = [service("vcapture", "2.4.2+g3b0fea3d99", "cam2"), service("vcapture", "2.3.0", "cam3"), service("obs", "v1.0.3"),
       service("intercom-hub", "2.0.10", "strih-snv"), service("dsync", "2.0.1"), service("wall-songs", "1.4.0", "songs-snv")]
PP = [service("vcapture", "2.0.4+g08b735e147", "cam1"), service("vcapture", "2.0.4+g08b735e147", "cam4"), service("vcapture", "2.4.2", "cam6"),
      service("obs", "v1.0.3"), service("intercom-hub", "2.0.9", "strih-pp"), service("dsync", "1.35.26", "resolume-pp")]


@pytest.fixture
def rig(tmp_path):
    """look(now) = one look, what it told: [(project, text)]; `rig.at` = what each venue answers, None = HTTP 500."""
    at = {"snv": SNV, "pp": PP}

    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):  # noqa: N802
            venue, _, path = self.path.lstrip("/").partition("/")
            body = json.dumps(at[venue]).encode() if at[venue] is not None and path == "api/services" else b""
            self.send_response(200 if body else 500)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *a):
            pass
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    base = f"http://127.0.0.1:{server.server_address[1]}"
    (tmp_path / "venues.toml").write_text("".join(
        f'[{v}]\nlease = "{v}"\nreadiness_url = "{base}/{v}/api/readiness"\ncam_login = "x"\nstream_login = "x"\ncamera_input = "1920x1080@60"\n{more}'
        for v, more in (("pp", 'follows = "snv"\n'), ("snv", ""))))
    (tmp_path / "projects.toml").write_text(
        'rig = ["vstack", "intercom"]\n[apps]\nvcapture = "vstack"\nintercom-hub = "intercom"\n')
    (tmp_path / "peer_channel.py").write_text(PEER_STUB)
    (tmp_path / "sessions").write_text(json.dumps({"vstack": "live", "intercom": "live"}))
    # the clock is the test's own
    (tmp_path / "run.py").write_text(f"import sys; sys.path.insert(0, {str(WATCH.parent)!r})\nimport rig_venues_watch as w\n"
                                     "w.common.clock = lambda: int(sys.argv[1])\nsys.exit(w.main())\n")
    env = dict(os.environ, RIG_ALARM_WATCH_VENUES=str(tmp_path / "venues.toml"), RIG_EVENT_WATCH_PROJECTS=str(tmp_path / "projects.toml"),
               RIG_VENUES_WATCH_STATE=str(tmp_path / "state.json"), RIG_WATCH_PACE=str(tmp_path / "pace.json"),
               RIG_PEER_CHANNEL=str(tmp_path / "peer_channel.py"))

    class Rig:
        sessions = tmp_path / "sessions"
        rc, out, err = None, "", ""

        def look(self, now: int) -> list:
            calls = tmp_path / "peer-calls"
            calls.unlink(missing_ok=True)
            r = subprocess.run([sys.executable, str(tmp_path / "run.py"), str(now)], env=env, capture_output=True, text=True, timeout=60)
            self.rc, self.out, self.err = r.returncode, r.stdout, r.stderr
            told = [json.loads(ln) for ln in calls.read_text().splitlines()] if calls.exists() else []
            return [(c["args"][-1], c["text"]) for c in told]
    r = Rig()
    r.at = at
    yield r
    server.shutdown()
    server.server_close()


def test_a_project_is_told_once_what_stays_older_for_a_day_and_again_after_a_week(rig):
    t = 1_800_000_000
    assert rig.look(t) == [] and rig.rc == 0, "it may be on its way there"
    told = dict(rig.look(t + DAY))
    assert set(told) == {"vstack", "intercom"}
    assert "vcapture: 2.0.4 on cam1, cam4, at SNV 2.4.2. PP follows SNV without a question" in told["vstack"]
    assert "intercom-hub: 2.0.9 on strih-pp, at SNV 2.0.10." in told["intercom"], "10 is more than 9"
    assert [rig.look(t + n * DAY) for n in range(2, 8)] == [[]] * 6
    assert {p for p, _ in rig.look(t + 8 * DAY)} == {"vstack", "intercom"}


def test_what_was_brought_up_is_told_no_more_and_begins_anew_when_it_falls_behind_again(rig):
    t = 1_800_000_000
    rig.look(t)
    rig.at["pp"] = [service("vcapture", "2.4.2", "cam1"), service("intercom-hub", "2.0.10")]
    assert rig.look(t + DAY) == []
    rig.at["pp"] = PP
    assert rig.look(t + 2 * DAY) == [] and len(rig.look(t + 3 * DAY)) == 2


def test_what_one_venue_does_not_have_and_what_is_nobodys_is_a_line_and_no_message(rig):
    rig.look(1_800_000_000)
    assert "pp: no wall-songs there, at snv 1.4.0" in rig.out
    assert "pp: dsync is no project's of facts/projects.toml [apps]" in rig.out


def test_a_service_that_is_silent_or_says_no_version_is_no_difference(rig):
    rig.at["pp"] = [service("vcapture", "2.0.4", "cam1", error="Connection refused"), service("intercom-hub", None), service("obs", "dev")]
    t = 1_800_000_000
    assert rig.look(t) == rig.look(t + DAY) == [] and rig.rc == 0


def test_a_service_that_is_silent_at_one_look_forgets_nothing(rig):
    """PP's cameras are off on most days at 14:30."""
    t = 1_800_000_000
    rig.look(t)
    rig.at["pp"] = [dict(s, error="No route to host") for s in PP]
    assert rig.look(t + DAY) == []
    rig.at["pp"] = PP
    assert len(rig.look(t + 2 * DAY)) == 2, "older for two days"
    rig.at["snv"] = [dict(s, error="No route to host") for s in SNV]
    assert rig.look(t + 3 * DAY) == []
    rig.at["snv"] = SNV
    assert rig.look(t + 4 * DAY) == [], "told two days ago"


def test_the_one_that_was_older_is_silent_and_the_others_are_not(rig):
    t = 1_800_000_000
    rig.look(t)
    rig.at["pp"] = [dict(s, error="No route to host") if s["version"].startswith("2.0.4") else s for s in PP]
    rig.look(t + DAY // 2)
    rig.at["pp"] = PP
    assert "vstack" in dict(rig.look(t + DAY))


def test_cameras_that_come_on_one_after_another_are_one_message(rig):
    t, names = 1_800_000_000, ("cam1", "cam4", "cam6", "cam7")
    rig.at["snv"] = [service("vcapture", "2.4.2")]

    def look(day, on):
        rig.at["pp"] = [service("vcapture", "2.0.4", c, **({} if c in names[:on] else {"error": "No route to host"})) for c in names]
        return [text for _, text in rig.look(t + day * DAY)]
    assert look(0, 1) == []
    [text] = look(1, 1)
    assert "vcapture: 2.0.4 on cam1, cam4 (last seen), cam6 (last seen), cam7 (last seen), at SNV 2.4.2." in text
    assert [len(look(day, on)) for day, on in ((2, 1), (3, 2), (4, 2), (5, 3), (6, 4), (7, 4), (8, 4))] == [0] * 6 + [1]


def test_a_release_that_only_a_service_that_is_off_runs_counts_and_going_back_counts_too(rig):
    t = 1_800_000_000
    off = service("vcapture", "2.4.2", "cam3", error="No route to host")
    rig.at.update(snv=[service("vcapture", "2.4.2", "cam2"), off], pp=[service("vcapture", "2.4.1")])
    assert [len(rig.look(t + n * DAY)) for n in range(2)] == [0, 1]
    rig.at["snv"] = [service("vcapture", "2.4.1", "cam2"), off]
    assert [len(rig.look(t + n * DAY)) for n in range(2, 9)] == [0] * 6 + [1], "cam3 has it"
    rig.at["snv"] = [service("vcapture", "2.4.1", "cam2")]
    assert rig.look(t + 20 * DAY) == [], "nobody has it any more"


def test_a_service_that_is_always_silent_keeps_no_other_ones_time(rig):
    """A camera that is off for good beside those that were brought up."""
    t = 1_800_000_000
    off = service("vcapture", "2.0.4", "cam9", error="No route to host")
    pp = lambda version: [service("vcapture", version, "cam1"), off]  # noqa: E731
    rig.at.update(snv=[service("vcapture", "2.4.2")], pp=pp("2.4.1"))
    assert [len(rig.look(t + n * DAY)) for n in range(3)] == [0, 1, 0]
    rig.at["pp"] = pp("2.4.2")
    assert rig.look(t + 3 * DAY) == []
    rig.at["snv"] = [service("vcapture", "2.5.0")]
    assert [len(rig.look(t + n * DAY)) for n in (4, 5)] == [0, 1], "a new release may be on its way there for a day"


def test_a_service_that_went_off_while_it_was_older_holds_back_no_message_of_the_others(rig):
    t = 1_800_000_000
    pp = lambda version, **more: [service("vcapture", version, "cam1"), service("vcapture", "2.0.4", "cam9", **more)]  # noqa: E731
    rig.at.update(snv=[service("vcapture", "2.4.2")], pp=pp("2.0.4"))
    assert [len(rig.look(t + n * DAY)) for n in range(2)] == [0, 1]
    rig.at["pp"] = pp("2.4.2", error="No route to host")
    assert [len(rig.look(t + n * DAY)) for n in (2, 3)] == [0, 0]
    rig.at["snv"] = [service("vcapture", "2.5.0")]
    assert [len(rig.look(t + n * DAY)) for n in (4, 5)] == [0, 1]


@pytest.mark.parametrize("snv, pp", [("2.5.0-dev.1", "2.4.2"), ("2.4.1", "2.4.1")])  # SNV tries a build for days, or went back
def test_what_was_brought_up_meanwhile_has_a_day_for_the_next_release(rig, snv, pp):
    t = 1_800_000_000
    rig.at.update(snv=[service("vcapture", "2.4.2")], pp=[service("vcapture", "2.0.4")])
    assert [len(rig.look(t + n * DAY)) for n in range(2)] == [0, 1]
    rig.at.update(snv=[service("vcapture", snv)], pp=[service("vcapture", pp)])
    assert [len(rig.look(t + n * DAY)) for n in (2, 3)] == [0, 0]
    rig.at["snv"] = [service("vcapture", "2.5.0")]
    assert [len(rig.look(t + n * DAY)) for n in (4, 5)] == [0, 1]


@pytest.mark.parametrize("snv", [
    [service("vcapture", "2.5.0-dev.1", "cam2")],                                                        # a trial there
    [service("vcapture", "2.4.2", "cam2", error="No route to host"), service("vcapture", "2.0.4", "cam3")],  # the newest one is off
])
def test_one_look_at_which_the_leader_shows_no_newer_release_forgets_nothing(rig, snv):
    t = 1_800_000_000
    rig.at["pp"] = [service("vcapture", "2.0.4")]
    assert [len(rig.look(t + n * DAY)) for n in range(2)] == [0, 1]
    rig.at["snv"] = snv
    assert rig.look(t + 2 * DAY) == []
    rig.at["snv"] = SNV
    assert [len(rig.look(t + n * DAY)) for n in range(3, 9)] == [0] * 5 + [1], "a week after the first"


@pytest.mark.parametrize("snv, pp, said", [
    ("1.3.0-dev.1", "1.2.0", None),              # SNV tries it: nobody has released it
    ("2.5.0", "2.5.0-rc1", "2.5.0-rc1 on a, at SNV 2.5.0"),
    ("2.5.0", "2.5.0-rc1+g3b0fea3", "2.5.0-rc1 on a, at SNV 2.5.0"),
    ("2.5.0-RC1", "2.4.0", None),
    ("2.5.0b2", "2.4.0", None),
    ("2.5.0-test.1", "2.4.0", None),
    ("0.7.0", "0.7.0.dev85", "0.7.0.dev85 on a, at SNV 0.7.0"),
    ("2.4.0", "2.4", None),
    ("1.4.0", "1.4.0-3-gabc1234", None),         # git describe: three commits after it
])
def test_a_trial_version_is_no_release(rig, snv, pp, said):
    rig.at.update(snv=[service("vcapture", snv)], pp=[service("vcapture", pp)])
    rig.look(1_800_000_000)
    told = dict(rig.look(1_800_000_000 + DAY))
    assert (said in told["vstack"]) if said else told == {}, told


def test_a_project_without_a_session_is_told_by_the_next_look(rig):
    t = 1_800_000_000
    rig.look(t)
    rig.sessions.write_text(json.dumps({"intercom": "live"}))
    assert len(rig.look(t + DAY)) == 2 and "vstack did not take it" in rig.out
    rig.sessions.write_text(json.dumps({"vstack": "live", "intercom": "live"}))
    assert [p for p, _ in rig.look(t + 2 * DAY)] == ["vstack"]


def test_a_venue_that_does_not_answer_is_an_error_and_forgets_nothing(rig):
    t = 1_800_000_000
    rig.look(t)
    rig.at["pp"] = None
    assert rig.look(t + DAY // 2) == [] and rig.rc == 1 and "pp against snv: not compared" in rig.err
    rig.at["pp"] = PP
    assert len(rig.look(t + DAY)) == 2


def test_the_installed_facts_read_and_every_app_has_a_project_of_the_rig(monkeypatch):
    monkeypatch.delenv("RIG_ALARM_WATCH_VENUES")  # conftest.py's empty one
    pairs, apps = watch.facts()
    assert pairs == [("pp", "snv")]
    names = tomllib.loads((ROOT / "rig" / "facts" / "projects.toml").read_text())["rig"]
    assert set(apps.values()) <= set(names) and apps["vcapture"] == "vstack"
    assert "dmdns" not in apps, "it comes with the apps of its PC: nobody can bring it up alone"


def test_the_unit_runs_the_installed_release_once_a_day_outside_every_event():
    unit, timer = configparser.ConfigParser(strict=False), configparser.ConfigParser()
    unit.optionxform = timer.optionxform = str
    unit.read(ROOT / "rig" / "units" / "rig-venues-watch.service")
    timer.read(ROOT / "rig" / "units" / "rig-venues-watch.timer")
    assert unit["Service"]["ExecStart"] == "/usr/bin/python3 /opt/rig-live/current/watch/rig_venues_watch.py"
    assert timer["Timer"]["OnCalendar"] == "*-*-* 14:30:00"
