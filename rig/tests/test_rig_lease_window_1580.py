"""camera-box#1580, owner 15.12.2026: restreamer holds the rig only 00:00-07:00 local time.

ROZHODNUTÉ on camera-box#1580 (owner, 15.12.2026): "stale ked sme pri rigu a chceme nieco robit tak
napises ze nemozme lebo restreamer prave nieco dlhe hodiny musi riesit". The lease refuses a
restreamer hold that starts outside 00:00-07:00 Europe/Bratislava or would end after 07:00, unless
it has a booking; the 403 names the window. conftest.py opens every hour for the other
tests (RIG_LEASE_WINDOWS={}); these tests take the built-in table back.
"""
from __future__ import annotations

import json
import pathlib
import sys
from datetime import datetime, timedelta, timezone
from zoneinfo import ZoneInfo

import pytest

ROOT = pathlib.Path(__file__).resolve().parents[2]
SCRIPTS = ROOT / "rig" / "lease"
if str(SCRIPTS) not in sys.path:
    sys.path.insert(0, str(SCRIPTS))

import rig_lease_booking as rlb  # noqa: E402
import rig_lease_write as rlw  # noqa: E402

RESTREAMER = "zbynekdrlik/restreamer"
SONGPLAYER = "zbynekdrlik/songplayer"
ZONE = ZoneInfo("Europe/Bratislava")
WINDOW = "00:00-07:00 Europe/Bratislava"


@pytest.fixture(autouse=True)
def _the_owner_s_window(monkeypatch):
    monkeypatch.delenv("RIG_LEASE_WINDOWS", raising=False)


def _at(hour: int, minute: int = 0, day: int = 16) -> datetime:
    """A local time on a winter day (CET), as UTC."""
    return datetime(2026, 12, day, hour, minute, tzinfo=ZONE).astimezone(timezone.utc)


def _body(**over):
    body = {"repo": RESTREAMER, "run_id": "49999999999",
            "run_url": "https://github.com/zbynekdrlik/restreamer/actions/runs/49999999999",
            "job": "e2e-obs-youtube-test", "max_hold_s": 3600, "reason": "main run of PR 470"}
    body.update(over)
    return body


def test_the_window_is_the_owner_s_00_to_07_for_restreamer_only():
    assert rlb.windows() == {RESTREAMER: (0, 7)}
    assert rlb.window_text(RESTREAMER) == WINDOW
    assert rlb.window_text(SONGPLAYER) is None


def test_a_restreamer_hold_inside_the_night_is_admitted(tmp_path):
    lease = str(tmp_path / "rig-lease")
    for start in (_at(0, 0), _at(3), _at(5, 59)):
        assert rlb.admit(lease, RESTREAMER, "1", 3600, start).ok, start
    assert rlb.admit(lease, RESTREAMER, "1", 4500, _at(5, 45)).ok, "ends 07:00 exactly"


@pytest.mark.parametrize("start, hold", [
    (_at(6, 30), 3600),      # would end 07:30
    (_at(7, 0), 60),         # the window closed
    (_at(18, 30), 600),      # daytime, the owner at the rig
    (_at(23, 59), 120),      # starts the evening before, ends after midnight: no hold spans two nights
])
def test_a_restreamer_hold_outside_or_past_the_window_needs_a_booking(tmp_path, start, hold):
    adm = rlb.admit(str(tmp_path / "rig-lease"), RESTREAMER, "1", hold, start)
    assert not adm.ok and adm.booking is None


def test_other_repos_have_no_window(tmp_path):
    assert rlb.admit(str(tmp_path / "rig-lease"), SONGPLAYER, "1", 1800, _at(14)).ok


def test_a_booking_lets_restreamer_in_by_day(tmp_path):
    lease = str(tmp_path / "rig-lease")
    now = _at(14)
    rlb.grant(lease, repo=RESTREAMER, max_hold_s=3600, reason="release 0.29.80 by day, owner OK",
              atoms=["stream-snv"], valid_for_s=7200, now=now)
    adm = rlb.admit(lease, RESTREAMER, "1", 3600, now, atoms=["stream-snv"])
    assert adm.ok and adm.booking is not None


def test_an_extend_is_measured_from_its_acquire(tmp_path):
    lease = str(tmp_path / "rig-lease")
    acquired = _at(6)   # holds inside the 4500 s ceiling, so only the window decides
    assert rlb.admit(lease, RESTREAMER, "1", 3600, _at(6, 30), start=acquired).ok, "06:00 + 1 h = 07:00"
    assert not rlb.admit(lease, RESTREAMER, "1", 3660, _at(6, 30), start=acquired).ok, "past 07:00"
    assert not rlb.admit(lease, RESTREAMER, "1", 3600, _at(7, 10), start=_at(6, 30)).ok, "asked after 07:00"


def test_a_daytime_acquire_answers_403_with_the_window_and_records_the_ask(tmp_path):
    lease = tmp_path / "rig-lease"
    reply = rlw.acquire(str(lease), _body(), 5400, now=_at(18, 30))
    assert reply.status == 403
    assert reply.payload == {"acquired": False, "error": "booking_required", "ask": "dcontroller", "resources": None, "from": None,
                             "ceiling_s": 4500,
                             "window": WINDOW, "max_hold_s": 3600}
    assert not (lease / "holder.json").exists(), "nothing held"
    asks = json.loads(pathlib.Path(rlb.bookings_path(str(lease))).read_text())["asks"]
    assert [(a["kind"], a["window"]) for a in asks] == [("acquire", WINDOW)]


def test_an_extend_by_day_answers_403_with_the_window(tmp_path, monkeypatch):
    lease = tmp_path / "rig-lease"
    monkeypatch.setenv("RIG_LEASE_WINDOWS", "{}")   # the hold is taken now, whatever the hour
    acq = rlw.acquire(str(lease), _body(max_hold_s=600), 5400).payload
    assert acq["acquired"] is True
    monkeypatch.delenv("RIG_LEASE_WINDOWS")
    held = json.loads((lease / "holder.json").read_text())
    started = datetime.fromisoformat(held["acquired_at"].replace("Z", "+00:00")).astimezone(ZONE)
    noon = started.replace(hour=12, minute=0, second=0, microsecond=0).astimezone(timezone.utc)
    reply = rlw.extend(str(lease), {"lease_id": acq["lease_id"], "max_hold_s": 1200, "reason": "one more pass"},
                       now=max(noon, started.astimezone(timezone.utc) + timedelta(seconds=1)))
    assert reply.status == 403
    assert reply.payload["error"] == "extend_not_granted" and reply.payload["window"] == WINDOW


@pytest.mark.parametrize("raw", ["not json", "[]", '{"zbynekdrlik/restreamer": [7, 0]}',
                                 '{"zbynekdrlik/restreamer": [0, 25]}', '{"zbynekdrlik/restreamer": [true, 7]}'])
def test_an_unreadable_override_keeps_the_owner_s_window(monkeypatch, capsys, raw):
    monkeypatch.setenv("RIG_LEASE_WINDOWS", raw)
    assert rlb.windows() == {RESTREAMER: (0, 7)}
    assert "RIG_LEASE_WINDOWS unreadable" in capsys.readouterr().err


def test_the_tests_override_opens_every_hour(monkeypatch, tmp_path):
    monkeypatch.setenv("RIG_LEASE_WINDOWS", "{}")
    assert rlb.windows() == {}
    assert rlb.admit(str(tmp_path / "rig-lease"), RESTREAMER, "1", 600, _at(18, 30)).ok
