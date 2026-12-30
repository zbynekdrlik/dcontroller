"""issue 1580 (owner 7.12.2026): a declared hold + reason, a per-repo ceiling, granted bookings, no sliding
release, an extend that needs consent. dcontroller#445 (owner 30.12.2026): dcontroller alone grants, and a booking says
from when and for which part of the rig, so the bookings are the plan.

Owner, 7.12.2026: "restreamer zablokuje rig na 10siatky hodin bez tvojho suhlasu a ty co si nadradeny
ani nevies preco a ani na ako dlho". restreamer held the rig 65 min that evening with an
`expected_release_at` that slid forward on every heartbeat. These tests run the real write logic
(scripts/rig_lease_write.py) with the real bash lock (scripts/lib/rig-lease.sh) on a temp lease dir.
"""
from __future__ import annotations

import http.client
import importlib.util
import json
import os
import pathlib
import subprocess
import sys
import threading
from datetime import datetime, timedelta, timezone
from zoneinfo import ZoneInfo

import pytest

ROOT = pathlib.Path(__file__).resolve().parents[2]
SCRIPTS = ROOT / "rig" / "lease"
if str(SCRIPTS) not in sys.path:
    sys.path.insert(0, str(SCRIPTS))

import rig_lease_booking as rlb  # noqa: E402
import rig_lease_queue as rlq  # noqa: E402
import rig_lease_resources as rlr  # noqa: E402
import rig_lease_state as rls  # noqa: E402
import rig_lease_write as rlw  # noqa: E402

RESTREAMER = "zbynekdrlik/restreamer"
SONGPLAYER = "zbynekdrlik/songplayer"
ALL = list(rlr.load_table().atoms)


OURS = dict(os.environ, RIG_LIVE_ROOT=str(ROOT))   # the CLI allots only for the account the rig tools belong to


def _grant(lease, **kw):
    return rlb.grant(str(lease), **{"atoms": ALL, "valid_for_s": 3600, "now": _now(), **kw})


def _admit(lease, repo, run_id, hold_s, now, atoms=ALL):
    return rlb.admit(str(lease), repo, run_id, hold_s, now, atoms=atoms)


def _now():
    return datetime.now(timezone.utc).replace(microsecond=0)


def _body(**over):
    body = {"repo": RESTREAMER, "run_id": "47863950221",
            "run_url": "https://github.com/zbynekdrlik/restreamer/actions/runs/47863950221",
            "job": "e2e-obs-youtube-test", "max_hold_s": 3900,
            "reason": "e2e-obs-youtube-test of PR 451 (security release 0.29.68)"}
    body.update(over)
    return {k: v for k, v in body.items() if v is not None}


def _holder(lease):
    return json.loads((lease / "holder.json").read_text())


def _span_s(h):
    return (rls.parse_ts(h["expected_release_at"]) - rls.parse_ts(h["acquired_at"])).total_seconds()


# --- the ceiling table ----------------------------------------------------------------------------

def test_the_ceilings_are_the_standing_consent_per_repo():
    assert rlb.ceiling_s(RESTREAMER) == 4500  # 75 min, recorded on the ticket 7.12.2026
    assert rlb.ceiling_s(SONGPLAYER) == 1800  # e2e-resolume held 17-18 min on 7.12.2026
    assert rlb.ceiling_s("someone/else") == rlb.DEFAULT_CEILING_S == 900


def test_a_hold_inside_the_ceiling_is_admitted_without_a_booking(tmp_path):
    lease = str(tmp_path / "rig-lease")
    adm = _admit(lease, RESTREAMER, "1", 4500, _now())
    assert adm.ok and adm.booking is None and adm.ceiling_s == 4500
    assert not _admit(lease, RESTREAMER, "1", 4501, _now()).ok
    assert not os.path.exists(rlb.bookings_path(lease)), "a read never creates the bookings file"


def test_a_booking_admits_a_longer_hold_for_its_repo_only(tmp_path):
    lease = str(tmp_path / "rig-lease")
    now = _now()
    _grant(lease, repo=RESTREAMER, max_hold_s=6000, reason="PR 451 release", valid_for_s=3600, now=now)
    assert _admit(lease, RESTREAMER, "1", 6000, now).ok
    assert not _admit(lease, RESTREAMER, "1", 6001, now).ok
    assert not _admit(lease, SONGPLAYER, "1", 6000, now).ok
    assert not _admit(lease, RESTREAMER, "1", 6000, now + timedelta(seconds=3601)).ok, "expired"
    assert not os.path.exists(lease), "the bookings live beside the lease dir, never inside it"
    assert rlb.bookings_path(lease) == str(tmp_path / "rig-lease-bookings.json")


def test_a_booking_bound_to_a_run_admits_only_that_run(tmp_path):
    lease = str(tmp_path / "rig-lease")
    now = _now()
    _grant(lease, repo=RESTREAMER, max_hold_s=6000, reason="extend run 7", valid_for_s=3600,
              run_id="7", now=now)
    assert _admit(lease, RESTREAMER, "7", 6000, now).ok
    assert not _admit(lease, RESTREAMER, "8", 6000, now).ok


def test_a_used_booking_serves_its_own_run_and_nobody_else(tmp_path):
    lease = str(tmp_path / "rig-lease")
    now = _now()
    _grant(lease, repo=RESTREAMER, max_hold_s=6000, reason="one long run", valid_for_s=3600, now=now)
    assert rlb.bind(lease, RESTREAMER, "7", 6000, now, ALL)
    assert _admit(lease, RESTREAMER, "7", 5900, now).ok, "its own extends stay admitted"
    assert not _admit(lease, RESTREAMER, "8", 5000, now).ok, "a booking is used by one run"


def test_grant_refuses_what_it_cannot_honour(tmp_path):
    lease = str(tmp_path / "rig-lease")
    for kw in (dict(repo="no-slash", max_hold_s=600, reason="x", valid_for_s=600),
               dict(repo=RESTREAMER, max_hold_s=59, reason="x", valid_for_s=600),
               dict(repo=RESTREAMER, max_hold_s=rlb.MAX_HOLD_S + 1, reason="x", valid_for_s=600),
               dict(repo=RESTREAMER, max_hold_s=600, reason="  ", valid_for_s=600),
               dict(repo=RESTREAMER, max_hold_s=600, reason="x\nsecond line", valid_for_s=600),
               dict(repo=RESTREAMER, max_hold_s=600, reason="x", valid_for_s=rlb.MAX_VALID_S + 1),
               dict(repo=RESTREAMER, max_hold_s=600, reason="x", atoms=[]),
               dict(repo=RESTREAMER, max_hold_s=600, reason="x", begins=_now() + timedelta(days=32))):
        try:
            _grant(lease, now=_now(), **kw)
        except ValueError:
            continue
        raise AssertionError(f"grant accepted {kw}")
    assert not os.path.exists(rlb.bookings_path(lease))


def test_the_cli_grants_lists_and_revokes(tmp_path):
    lease = str(tmp_path / "rig-lease")
    cli = [sys.executable, str(SCRIPTS / "rig_lease_booking.py")]
    out = subprocess.run(cli + ["grant", "--lease-dir", lease, "--repo", RESTREAMER, "--max-hold-s", "6000",
                                "--resources", "stream-snv", "--reason", "PR 451 security release", "--valid-for-s", "7200"],
                         check=True, capture_output=True, text=True, env=OURS).stdout
    booking = json.loads(out)
    assert booking["repo"] == RESTREAMER and booking["max_hold_s"] == 6000 and booking["id"]
    assert booking["resources"] == ["stream-snv"] and booking["from"] == booking["granted_at"]
    listed = json.loads(subprocess.run(cli + ["list", "--lease-dir", lease], check=True,
                                       capture_output=True, text=True).stdout)
    assert [b["id"] for b in listed["bookings"]] == [booking["id"]]
    subprocess.run(cli + ["revoke", "--lease-dir", lease, booking["id"]], check=True, capture_output=True, env=OURS)
    assert not _admit(lease, RESTREAMER, "1", 6000, _now()).ok
    bad = subprocess.run(cli + ["grant", "--lease-dir", lease, "--repo", RESTREAMER, "--max-hold-s", "30",
                                "--resources", "stream-snv", "--reason", "x"], capture_output=True, text=True, env=OURS)
    assert bad.returncode == 2 and "max_hold_s" in bad.stderr


def _cli(lease, cmd, *args, env=None):
    return subprocess.run([sys.executable, str(SCRIPTS / "rig_lease_booking.py"), cmd, "--lease-dir", str(lease), *args],
                          capture_output=True, text=True, env=env or OURS)


def test_only_the_account_the_rig_tools_belong_to_allots_the_rig(tmp_path):
    """dcontroller#445: until 30.12.2026 mediabox granted, from its own account beside the same file."""
    lease = tmp_path / "rig-lease"
    b = _grant(lease, repo=RESTREAMER, max_hold_s=6000, reason="x")
    want = ("--repo", RESTREAMER, "--resources", "stream-snv", "--max-hold-s", "6000", "--reason", "x")
    for foreign in ("/", str(tmp_path / "none")):   # another account's, and nothing installed
        env = dict(os.environ, RIG_LIVE_ROOT=foreign)
        for r in (_cli(lease, "grant", *want, env=env), _cli(lease, "revoke", b["id"], env=env)):
            assert r.returncode == 2 and "dcontroller allots the rig" in r.stderr and r.stdout == ""
        assert [x["id"] for x in json.loads(_cli(lease, "list", env=env).stdout)["bookings"]] == [b["id"]]


def test_the_cli_reads_the_local_time_and_names_an_unknown_part(tmp_path):
    lease = tmp_path / "rig-lease"
    day = (datetime.now(ZoneInfo("Europe/Bratislava")) + timedelta(days=2)).strftime("%Y-%m-%d")
    want = ("--repo", RESTREAMER, "--max-hold-s", "6000", "--reason", "x", "--from", f"{day} 05:00")
    r = _cli(lease, "grant", *want, "--resources", "stream-snv,strih-snv")
    begins = rls.parse_ts(json.loads(r.stdout)["from"]).astimezone(ZoneInfo("Europe/Bratislava"))
    assert begins.strftime("%Y-%m-%d %H:%M") == f"{day} 05:00"
    bad = _cli(lease, "grant", *want, "--resources", "stream-snv,moon")
    assert bad.returncode == 2 and "no part of the rig: moon" in bad.stderr
    bad = _cli(lease, "grant", *want[:-1], "tomorrow", "--resources", "stream-snv")
    assert bad.returncode == 2 and "refused" in bad.stderr


# --- the plan (dcontroller#445) -------------------------------------------------------------------

def test_a_booking_holds_from_its_time_on_and_its_expiry_counts_from_there(tmp_path):
    now = _now()
    at = now + timedelta(hours=3)
    _grant(tmp_path / "l", repo=RESTREAMER, max_hold_s=6000, reason="tonight", begins=at, now=now)
    assert not _admit(tmp_path / "l", RESTREAMER, "1", 6000, at - timedelta(seconds=1)).ok
    assert _admit(tmp_path / "l", RESTREAMER, "1", 6000, at).ok
    assert _admit(tmp_path / "l", RESTREAMER, "1", 6000, at + timedelta(seconds=3599)).ok, "the one before may run late"
    assert not _admit(tmp_path / "l", RESTREAMER, "1", 6000, at + timedelta(seconds=3600)).ok


def test_a_booking_is_for_its_parts_of_the_rig_alone(tmp_path):
    now = _now()
    _grant(tmp_path / "l", repo=RESTREAMER, max_hold_s=6000, reason="x", atoms=["stream-snv", "strih-snv"], now=now)
    assert _admit(tmp_path / "l", RESTREAMER, "1", 6000, now, ["stream-snv"]).ok
    assert not _admit(tmp_path / "l", RESTREAMER, "1", 6000, now, ["stream-snv", "stream-pp"]).ok
    assert not _admit(tmp_path / "l", RESTREAMER, "1", 6000, now, ALL).ok
    assert not _admit(tmp_path / "l", RESTREAMER, "1", 6000, now, None).ok, "the whole rig, not said by its parts"


@pytest.mark.parametrize("parts, status", [(["stream-snv"], 200), (["stream-pp"], 403), (None, 403)])
def test_an_acquire_past_the_ceiling_is_let_in_for_the_booked_parts_alone(tmp_path, parts, status):
    lease = tmp_path / "rig-lease"
    _grant(lease, repo=RESTREAMER, max_hold_s=6000, reason="x", atoms=["stream-snv"])
    reply = rlw.acquire(str(lease), _body(max_hold_s=6000, resources=parts), 5400)
    assert reply.status == status, reply.payload
    [b] = rlb.view(str(lease), _now())["bookings"]
    assert b["used_by"] == ("47863950221" if status == 200 else None)
    assert status == 200 or reply.payload["ask"] == "dcontroller", "it says whom to ask"


def test_an_extend_is_judged_by_the_parts_it_holds(tmp_path):
    lease = tmp_path / "rig-lease"
    acq = rlw.acquire(str(lease), _body(max_hold_s=600, resources=["stream-snv"]), 5400).payload
    longer = {"lease_id": acq["lease_id"], "max_hold_s": 6000, "reason": "longer"}
    other = _grant(lease, repo=RESTREAMER, max_hold_s=6000, reason="x", atoms=["stream-pp"])
    refused = rlw.extend(str(lease), longer)
    assert refused.status == 403 and refused.payload["ask"] == "dcontroller"
    assert rlb.revoke(str(lease), other["id"])
    _grant(lease, repo=RESTREAMER, max_hold_s=6000, reason="x", atoms=["stream-snv"])
    assert rlw.extend(str(lease), longer).status == 200


def test_two_projects_are_never_planned_on_one_part_at_the_same_time(tmp_path):
    now = _now()
    at = now + timedelta(hours=2)
    lease = tmp_path / "l"
    first = _grant(lease, repo=RESTREAMER, max_hold_s=3600, reason="the release", atoms=["stream-snv"], begins=at, now=now)
    ask = dict(repo=SONGPLAYER, max_hold_s=3600, reason="x", now=now)
    for begins in (at - timedelta(seconds=3599), at, at + timedelta(seconds=3599)):
        with pytest.raises(ValueError, match=f"{RESTREAMER} has it from .* for 60 min .*{first['id']}: the release"):
            _grant(lease, atoms=["stream-snv", "stream-pp"], begins=begins, **ask)
    _grant(lease, atoms=["stream-pp"], begins=at, **ask)
    _grant(lease, atoms=["stream-snv"], begins=at - timedelta(seconds=3600), **ask)
    _grant(lease, atoms=["stream-snv"], begins=at + timedelta(seconds=3600), **ask)
    _grant(lease, repo=RESTREAMER, max_hold_s=3600, reason="its second run", atoms=["stream-snv"], begins=at, now=now)
    assert len(rlb.view(str(lease), now)["bookings"]) == 5


def test_a_booking_without_its_hours_or_its_parts_is_no_consent(tmp_path):
    """The booking CLI of a release before v1.25.0 stands beside the installed one and asks for neither."""
    now = _now()
    lease = tmp_path / "l"
    whole = {"id": "a", "repo": RESTREAMER, "run_id": None, "max_hold_s": 9000, "reason": "x", "used_by": None,
             "from": rls.format_ts(now), "resources": ALL, "granted_at": rls.format_ts(now),
             "expires_at": rls.format_ts(now + timedelta(hours=9))}
    rlb._save(str(lease), {"bookings": [whole], "asks": []})
    assert _admit(lease, RESTREAMER, "1", 9000, now).ok
    for missing in ("from", "resources"):
        rlb._save(str(lease), {"bookings": [{k: v for k, v in whole.items() if k != missing}], "asks": []})
        assert not _admit(lease, RESTREAMER, "1", 9000, now, ["stream-pp"]).ok
        assert rlb.view(str(lease), now)["bookings"] == []


def _held_by(repo, run_id="7", parts=None):
    return {"repo": repo, "run_id": run_id, "resources": parts}


def test_the_plan_lists_who_comes_next_on_a_venues_parts(tmp_path):
    now = _now()
    lease = tmp_path / "l"
    snv = ["stream-snv", "strih-snv"]
    late, soon = now + timedelta(hours=5), now + timedelta(hours=1)
    _grant(lease, repo=SONGPLAYER, max_hold_s=1800, reason="its test", atoms=["strih-snv"], begins=late, now=now)
    _grant(lease, repo=RESTREAMER, max_hold_s=6000, reason="the release", atoms=["stream-snv", "stream-pp"], begins=soon,
           valid_for_s=86400, now=now)
    _grant(lease, repo=RESTREAMER, max_hold_s=6000, reason="Poprad alone", atoms=["stream-pp"], begins=late, now=now)
    release = {"repo": RESTREAMER, "reason": "the release", "from": rls.format_ts(soon), "resources": ["stream-snv"],
               "until": rls.format_ts(soon + timedelta(seconds=6000))}
    test = {"repo": SONGPLAYER, "reason": "its test", "from": rls.format_ts(late), "resources": ["strih-snv"],
            "until": rls.format_ts(late + timedelta(seconds=1800))}

    def plan(at, *holders):
        return rlb.plan(str(lease), snv, list(holders), at)
    assert plan(now) == [release, test]
    assert plan(soon) == [release, test], "its hours have begun, nobody is there yet"
    # Who takes the lease through lib/rig-lease.sh binds no booking: there is no next of who is there already.
    for holder in (_held_by(RESTREAMER), _held_by(RESTREAMER, parts=["stream-snv"])):
        assert plan(soon, holder) == [test]
    assert plan(soon, _held_by(RESTREAMER, parts=["stream-pp"]), _held_by("o/other")) == [release, test]
    assert plan(now, _held_by(RESTREAMER)) == [release, test], "a hold before its hours is another one"
    over = soon + timedelta(seconds=6000)
    assert [plan(over - timedelta(seconds=1)), plan(over)] == [[release, test], [test]], "its hours are over"
    assert _admit(lease, RESTREAMER, "7", 6000, over, ["stream-snv"]).ok, "it may still come"
    assert rlb.bind(str(lease), RESTREAMER, "7", 6000, soon, ["stream-snv"])
    assert plan(soon) == [test], "in use: it is a holder"


def test_a_booking_named_for_a_run_is_next_until_that_run_is_there(tmp_path):
    now = _now()
    _grant(tmp_path / "l", repo=RESTREAMER, run_id="7", max_hold_s=6000, reason="x", now=now)
    assert [len(rlb.plan(str(tmp_path / "l"), ALL, [_held_by(RESTREAMER, run)], now)) for run in ("8", "7")] == [1, 0]


def test_a_holder_without_the_account_in_its_name_is_the_same_project(tmp_path):
    """mediabox's scripts write `mediabox` (#447)."""
    now = _now()
    _grant(tmp_path / "l", repo="zbynekdrlik/mediabox", max_hold_s=6000, reason="x", now=now)
    assert [len(rlb.plan(str(tmp_path / "l"), ALL, [_held_by(who)], now)) for who in ("mediabox", "box", "o/mediabox")] == [0, 1, 0]


def test_a_booking_is_listed_for_as_long_as_a_hold_under_it_can_last_and_is_nothing_else_by_then(tmp_path):
    """The watch reads from it how long a hold was given (#447); the client that took it binds nothing."""
    now = _now()
    lease = str(tmp_path / "l")
    b = _grant(lease, repo=RESTREAMER, max_hold_s=6000, reason="x", valid_for_s=600, now=now)
    over = now + timedelta(seconds=600)
    ends = over + timedelta(seconds=6060)
    assert [len(rlb.view(lease, t)["bookings"]) for t in (over, ends - timedelta(seconds=1), ends)] == [1, 1, 0]
    assert rlb.plan(lease, ALL, [], over) == []
    assert not _admit(lease, RESTREAMER, "7", 6000, over).ok and not rlb.bind(lease, RESTREAMER, "7", 6000, over, ALL)
    _grant(lease, repo=SONGPLAYER, max_hold_s=600, reason="the hours of one that never came", now=over)
    began = {"run_id": "7", "resources": ["stream-snv"]}
    assert [rlb.serves_hold(b, dict(began, acquired_at=rls.format_ts(t)), over) for t in (over - timedelta(seconds=1), over)] == [True, False]
    assert not rlb.serves_hold(b, dict(began, acquired_at=None), over)


def test_a_used_booking_blocks_only_the_parts_its_run_holds_now(tmp_path):
    lease = tmp_path / "rig-lease"
    _grant(lease, repo=RESTREAMER, max_hold_s=6000, reason="x", atoms=["strih-snv", "stream-snv"])
    assert rlw.acquire(str(lease), _body(max_hold_s=6000, resources=["stream-snv"]), 5400).status == 200
    _grant(lease, repo=SONGPLAYER, max_hold_s=600, reason="x", atoms=["strih-snv"])
    with pytest.raises(ValueError, match=f"{RESTREAMER} has it"):
        _grant(lease, repo=SONGPLAYER, max_hold_s=600, reason="x", atoms=["stream-snv"])


def test_a_longer_hold_of_a_client_that_leaves_the_account_out_counts_from_its_acquire(tmp_path):
    lease = tmp_path / "rig-lease"
    assert rlw.acquire(str(lease), _body(repo="zbynekdrlik/mediabox", run_id="heat", max_hold_s=600, resources=["stream-snv"]), 5400).status == 200
    holder = next((lease / "holders").glob("*.json"))
    since = rls.format_ts(_now() - timedelta(seconds=500))
    holder.write_text(json.dumps(dict(json.loads(holder.read_text()), repo="mediabox", acquired_at=since)))
    assert _grant(lease, repo="zbynekdrlik/mediabox", run_id="heat", max_hold_s=6000, reason="x", atoms=["stream-snv"])["from"] == since


def test_a_used_booking_keeps_its_hours_only_while_its_run_holds_the_lease(tmp_path):
    """Hours a project gave back early go to whoever waits."""
    lease = tmp_path / "rig-lease"
    _grant(lease, repo=RESTREAMER, max_hold_s=14400, reason="the release", atoms=["stream-snv"])
    acq = rlw.acquire(str(lease), _body(max_hold_s=6000, resources=["stream-snv"]), 5400).payload
    want = dict(repo=SONGPLAYER, max_hold_s=3600, reason="x", atoms=["stream-snv"])
    with pytest.raises(ValueError, match=f"{RESTREAMER} has it"):
        _grant(lease, **want)
    _grant(lease, **want, begins=_now() + timedelta(seconds=6060))   # past the end of that hold, though not of the booking
    assert rlw.release(str(lease), {"lease_id": acq["lease_id"]}).payload == {"released": True}
    _grant(lease, **want)


def test_a_used_booking_whose_run_no_longer_beats_keeps_nobody_out(tmp_path):
    lease = tmp_path / "rig-lease"
    _grant(lease, repo=RESTREAMER, max_hold_s=6000, reason="the release", atoms=["stream-snv"])
    assert rlw.acquire(str(lease), _body(max_hold_s=6000, resources=["stream-snv"]), 5400).status == 200
    for beat in lease.rglob("*heartbeat"):
        os.utime(beat, (0, 0))
    _grant(lease, repo=SONGPLAYER, max_hold_s=3600, reason="x", atoms=["stream-snv"])


def test_a_longer_hold_counts_from_the_runs_own_acquire(tmp_path):
    """`max_hold_s` of an extend is the whole hold, so the next one's hours stay free of it."""
    lease = tmp_path / "rig-lease"
    acq = rlw.acquire(str(lease), _body(max_hold_s=4000, resources=["stream-snv"]), 5400).payload
    holder = next((lease / "holders").glob("*.json"))
    since = _now() - timedelta(seconds=3000)
    holder.write_text(json.dumps(dict(json.loads(holder.read_text()), acquired_at=rls.format_ts(since))))
    _grant(lease, repo=SONGPLAYER, max_hold_s=3600, reason="next", atoms=["stream-snv"], begins=since + timedelta(seconds=6000))
    want = dict(repo=RESTREAMER, max_hold_s=5400, reason="longer", atoms=["stream-snv"])
    with pytest.raises(ValueError, match=f"{SONGPLAYER} has it"):
        _grant(lease, **want)   # a new hold of that length from now on
    assert _grant(lease, **want, run_id="47863950221")["from"] == rls.format_ts(since)
    assert rlw.extend(str(lease), {"lease_id": acq["lease_id"], "max_hold_s": 5400, "reason": "longer"}).status == 200


def test_hours_in_the_past_are_a_slip_and_a_few_minutes_are_now(tmp_path):
    now = _now()
    want = dict(repo=RESTREAMER, max_hold_s=600, reason="x", now=now)
    with pytest.raises(ValueError, match="begins in the past"):
        _grant(tmp_path / "l", begins=now - timedelta(seconds=301), **want)
    assert _grant(tmp_path / "l", begins=now - timedelta(seconds=300), **want)["from"] == rls.format_ts(now)


def test_who_comes_before_its_hours_is_told_them_and_asks_for_nothing(tmp_path):
    lease = tmp_path / "rig-lease"
    at = _now() + timedelta(minutes=2)
    _grant(lease, repo=RESTREAMER, max_hold_s=6000, reason="x", atoms=["stream-snv"], begins=at + timedelta(hours=9))
    _grant(lease, repo=RESTREAMER, max_hold_s=6000, reason="x", atoms=["stream-snv"], begins=at)
    early = rlw.acquire(str(lease), _body(max_hold_s=6000, resources=["stream-snv"]), 5400)
    assert (early.status, early.payload["error"], early.payload["from"]) == (403, "booking_required", rls.format_ts(at))
    assert rlb.view(str(lease), _now())["asks"] == []
    other = rlw.acquire(str(lease), _body(max_hold_s=6000, resources=["stream-snv", "strih-snv"]), 5400)
    assert (other.payload["from"], other.payload["resources"]) == (None, ["strih-snv", "stream-snv"])
    [ask] = rlb.view(str(lease), _now())["asks"]
    assert ask["resources"] == ["strih-snv", "stream-snv"], "the ask names the parts its booking has to have"


def test_an_extend_names_the_parts_it_holds_and_before_its_hours_it_asks_for_nothing(tmp_path):
    lease = tmp_path / "rig-lease"
    acq = rlw.acquire(str(lease), _body(max_hold_s=600, resources=["stream-snv"]), 5400).payload
    longer = {"lease_id": acq["lease_id"], "max_hold_s": 6000, "reason": "longer"}
    at = _now() + timedelta(minutes=5)
    b = _grant(lease, repo=RESTREAMER, max_hold_s=6000, reason="x", atoms=["stream-snv"], begins=at)
    early = rlw.extend(str(lease), longer)
    assert (early.status, early.payload["from"]) == (403, rls.format_ts(at))
    assert rlb.view(str(lease), _now())["asks"] == []
    assert rlb.revoke(str(lease), b["id"])
    assert rlw.extend(str(lease), longer).payload["resources"] == ["stream-snv"]
    [ask] = rlb.view(str(lease), _now())["asks"]
    assert (ask["kind"], ask["resources"]) == ("extend", ["stream-snv"])


def test_a_grant_answers_the_asks_for_its_parts_alone(tmp_path):
    lease = tmp_path / "rig-lease"
    for run, parts in (("1", ["stream-snv"]), ("2", ["stream-pp"]), ("3", None)):
        assert rlw.acquire(str(lease), _body(run_id=run, max_hold_s=6000, resources=parts), 5400).status == 403
    _grant(lease, repo=RESTREAMER, max_hold_s=6000, reason="x", atoms=["stream-snv"])
    assert [a["run_id"] for a in rlb.view(str(lease), _now())["asks"]] == ["2", "3"]
    _grant(lease, repo=RESTREAMER, max_hold_s=6000, reason="x")
    assert rlb.view(str(lease), _now())["asks"] == []


def test_the_booking_for_the_fewest_parts_serves_first(tmp_path):
    now = _now()
    lease = str(tmp_path / "l")
    _grant(lease, repo=RESTREAMER, max_hold_s=5000, reason="both", atoms=["stream-snv", "strih-snv"], now=now)
    _grant(lease, repo=RESTREAMER, max_hold_s=6000, reason="one", atoms=["stream-snv"], now=now)
    assert rlb.bind(lease, RESTREAMER, "1", 5000, now, ["stream-snv"])
    assert _admit(lease, RESTREAMER, "2", 5000, now, ["stream-snv", "strih-snv"]).ok


def test_without_the_resource_table_no_booking_covers_the_whole_rig_and_the_ceiling_still_serves(tmp_path, monkeypatch, capsys):
    lease = tmp_path / "rig-lease"
    now = _now()
    _grant(lease, repo=RESTREAMER, max_hold_s=6000, reason="x", now=now)
    monkeypatch.setenv("RIG_LEASE_RESOURCES_TABLE", str(tmp_path / "none"))
    assert not _admit(lease, RESTREAMER, "1", 6000, now, None).ok
    assert "resource table unreadable" in capsys.readouterr().err
    assert _admit(lease, RESTREAMER, "1", 4500, now, None).ok


# --- the acquire ----------------------------------------------------------------------------------

def test_an_acquire_declares_its_hold_and_reason_and_the_release_is_that_hold(tmp_path):
    lease = tmp_path / "rig-lease"
    reply = rlw.acquire(str(lease), _body(), 5400)
    assert reply.status == 200, reply.payload
    p = reply.payload
    assert p["acquired"] is True and p["max_hold_s"] == 3900 and "legacy" not in p
    assert p["reason"].startswith("e2e-obs-youtube-test of PR 451")
    h = _holder(lease)
    assert h["declared_hold_s"] == 3900 and h["max_hold_s"] == 3900 and h["reason"] == p["reason"]
    assert 3898 <= _span_s(h) <= 3901, "expected_release_at = acquired_at + the declared hold"
    assert p["expected_release_at"] == h["expected_release_at"]
    assert "lease_id" not in json.dumps(p["holder"])


def test_an_acquire_with_a_hold_but_no_reason_is_refused(tmp_path):
    lease = tmp_path / "rig-lease"
    for body in (_body(reason=None), _body(reason=""), _body(reason="a\x07bell"), _body(reason="x" * 201),
                 _body(max_hold_s=59), _body(max_hold_s="3900"), _body(max_hold_s=True),
                 _body(max_hold_s=rlb.MAX_HOLD_S + 1)):
        reply = rlw.acquire(str(lease), body, 5400)
        assert reply.status == 400, body
        assert reply.payload["field"] in ("reason", "max_hold_s")
    assert not lease.exists()
    assert not os.path.exists(rlq.queue_path(str(lease)))


def test_a_hold_over_the_ceiling_needs_a_booking_and_the_ask_is_recorded(tmp_path):
    lease = tmp_path / "rig-lease"
    reply = rlw.acquire(str(lease), _body(max_hold_s=6000), 5400)
    assert reply.status == 403, reply.payload
    assert reply.payload["error"] == "booking_required"
    assert reply.payload["ceiling_s"] == 4500 and reply.payload["max_hold_s"] == 6000
    assert not lease.exists()
    assert not os.path.exists(rlq.queue_path(str(lease))), "a refused booking never queues"
    asks = rlb.view(str(lease), _now())["asks"]
    assert [(a["repo"], a["run_id"], a["kind"], a["max_hold_s"]) for a in asks] == \
        [(RESTREAMER, "47863950221", "acquire", 6000)]


def test_a_granted_booking_lets_the_long_hold_in_and_binds_to_that_run(tmp_path):
    lease = tmp_path / "rig-lease"
    _grant(str(lease), repo=RESTREAMER, max_hold_s=6000, reason="PR 451", valid_for_s=3600, now=_now())
    reply = rlw.acquire(str(lease), _body(max_hold_s=6000), 5400)
    assert reply.status == 200, reply.payload
    assert 5998 <= _span_s(_holder(lease)) <= 6001
    [b] = rlb.view(str(lease), _now())["bookings"]
    assert b["used_by"] == "47863950221"
    assert rlb.view(str(lease), _now())["asks"] == [], "the grant answered nothing pending here"


@pytest.mark.parametrize("over, field", [
    ({"max_hold_s": None, "reason": None, "expected_secs": 2700}, "max_hold_s"),  # the acquire before issue 1580
    ({"max_hold_s": None}, "max_hold_s"),
    ({"reason": None}, "reason"),
])
def test_an_acquire_that_does_not_declare_its_hold_and_reason_is_refused(tmp_path, over, field):
    """The old acquire (`expected_secs` alone) was let in clamped until both peers declared: 0 of the 112 acquires
    from 15.12. to 19.12.2026 were of that kind (dcontroller#259)."""
    lease = tmp_path / "rig-lease"
    reply = rlw.acquire(str(lease), _body(**over), 5400)
    assert reply.status == 400 and reply.payload == {"error": "bad_field", "field": field}
    assert not lease.exists() and rlq.queue(str(lease), _now()) == []




# --- heartbeat: never slides ----------------------------------------------------------------------

def test_a_heartbeat_never_moves_a_declared_release(tmp_path):
    lease = tmp_path / "rig-lease"
    acq = rlw.acquire(str(lease), _body(max_hold_s=120), 5400).payload
    before = _holder(lease)["expected_release_at"]
    old = os.stat(lease / "heartbeat").st_mtime
    os.utime(lease / "heartbeat", (old - 100, old - 100))
    reply = rlw.heartbeat(str(lease), {"lease_id": acq["lease_id"]})
    assert reply.status == 200 and reply.payload["refreshed"] is True
    assert _holder(lease)["expected_release_at"] == before == reply.payload["expected_release_at"]
    assert os.stat(lease / "heartbeat").st_mtime > old - 50, "the heartbeat itself is bumped"


def test_a_heartbeat_past_the_declared_hold_is_refused(tmp_path):
    lease = tmp_path / "rig-lease"
    acq = rlw.acquire(str(lease), _body(max_hold_s=600), 5400).payload
    h = _holder(lease)
    h["acquired_at"] = rls.format_ts(_now() - timedelta(seconds=601))
    (lease / "holder.json").write_text(json.dumps(h))
    reply = rlw.heartbeat(str(lease), {"lease_id": acq["lease_id"]})
    assert reply.status == 409 and reply.payload["error"] == "over_hold"


# --- extend: the holder asks first ----------------------------------------------------------------

def test_an_extend_inside_the_ceiling_moves_the_release_once(tmp_path):
    lease = tmp_path / "rig-lease"
    acq = rlw.acquire(str(lease), _body(max_hold_s=1800), 5400).payload
    body = {"lease_id": acq["lease_id"], "max_hold_s": 3000, "reason": "the VOD wait ran long"}
    reply = rlw.extend(str(lease), body)
    assert reply.status == 200, reply.payload
    assert reply.payload["extended"] is True and reply.payload["max_hold_s"] == 3000
    h = _holder(lease)
    assert h["declared_hold_s"] == 3000 and h["max_hold_s"] == 3000
    assert 2998 <= _span_s(h) <= 3001 and reply.payload["expected_release_at"] == h["expected_release_at"]
    again = rlw.extend(str(lease), body)
    assert again.status == 200 and again.payload["extended"] is False
    assert _holder(lease)["expected_release_at"] == h["expected_release_at"], "the same total is idempotent"


def test_an_extend_lets_the_heartbeat_continue_under_the_new_hold(tmp_path):
    lease = tmp_path / "rig-lease"
    acq = rlw.acquire(str(lease), _body(max_hold_s=600), 5400).payload
    h = _holder(lease)
    h["acquired_at"] = rls.format_ts(_now() - timedelta(seconds=650))
    (lease / "holder.json").write_text(json.dumps(h))
    assert rlw.heartbeat(str(lease), {"lease_id": acq["lease_id"]}).status == 409
    assert rlw.extend(str(lease), {"lease_id": acq["lease_id"], "max_hold_s": 1200, "reason": "late"}).status == 200
    assert rlw.heartbeat(str(lease), {"lease_id": acq["lease_id"]}).status == 200


def test_an_extend_past_the_ceiling_is_an_ask_until_it_is_granted(tmp_path):
    lease = tmp_path / "rig-lease"
    acq = rlw.acquire(str(lease), _body(max_hold_s=4000), 5400).payload
    before = (lease / "holder.json").read_text()
    body = {"lease_id": acq["lease_id"], "max_hold_s": 5400, "reason": "fb-push needs 15 min more"}
    refused = rlw.extend(str(lease), body)
    assert refused.status == 403 and refused.payload["error"] == "extend_not_granted"
    assert refused.payload["ceiling_s"] == 4500
    assert (lease / "holder.json").read_text() == before
    [ask] = rlb.view(str(lease), _now())["asks"]
    assert ask["kind"] == "extend" and ask["max_hold_s"] == 5400 and ask["reason"] == body["reason"]
    _grant(str(lease), repo=RESTREAMER, run_id="47863950221", max_hold_s=5400, reason="granted",
              valid_for_s=3600, now=_now())
    granted = rlw.extend(str(lease), body)
    assert granted.status == 200 and granted.payload["extended"] is True
    assert 5398 <= _span_s(_holder(lease)) <= 5401


def test_an_extend_with_a_foreign_lease_id_changes_nothing(tmp_path):
    lease = tmp_path / "rig-lease"
    rlw.acquire(str(lease), _body(), 5400)
    before = (lease / "holder.json").read_text()
    reply = rlw.extend(str(lease), {"lease_id": "0" * 32, "max_hold_s": 4000, "reason": "x"})
    assert reply.status == 404 and reply.payload["error"] == "not_holder"
    assert (lease / "holder.json").read_text() == before


def test_an_extend_needs_a_reason_and_a_sane_hold(tmp_path):
    lease = tmp_path / "rig-lease"
    acq = rlw.acquire(str(lease), _body(), 5400).payload
    for body in ({"max_hold_s": 4000}, {"max_hold_s": 4000, "reason": ""},
                 {"max_hold_s": "4000", "reason": "x"}, {"max_hold_s": rlb.MAX_HOLD_S + 1, "reason": "x"}):
        body["lease_id"] = acq["lease_id"]
        assert rlw.extend(str(lease), body).status == 400, body


def test_the_extend_route_is_a_write_route():
    assert "/rig-lease/extend" in rlw.WRITE_PATHS


# --- the served view ------------------------------------------------------------------------------

def _load_server():
    spec = importlib.util.spec_from_file_location("rig_lease_server_1580", SCRIPTS / "rig-lease-server.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def _get(lease, path="/rig-lease.json"):
    srv = _load_server().make_server("127.0.0.1", 0, str(lease), 5400, token_file=str(lease) + ".no-token")
    t = threading.Thread(target=srv.serve_forever, daemon=True)
    t.start()
    try:
        conn = http.client.HTTPConnection(*srv.server_address, timeout=10)
        conn.request("GET", path)
        resp = conn.getresponse()
        return resp.status, json.loads(resp.read())
    finally:
        srv.shutdown()
        srv.server_close()
        t.join(timeout=5)


def test_the_view_names_the_reason_the_declared_hold_and_the_line(tmp_path):
    lease = tmp_path / "rig-lease"
    rlw.acquire(str(lease), _body(), 5400)
    rlw.acquire(str(lease), _body(repo=SONGPLAYER, run_id="99", job="deploy-resolume", max_hold_s=900,
                                  reason="deploy-resolume"), 5400)
    _grant(str(lease), repo=RESTREAMER, max_hold_s=6000, reason="PR 452", valid_for_s=3600, now=_now())
    status, v = _get(lease)
    assert status == 200
    assert v["schema"] == 1 and v["held"] is True and v["holder"]["repo"] == RESTREAMER
    assert v["reason"].startswith("e2e-obs-youtube-test of PR 451") and v["declared_hold_s"] == 3900
    assert v["overdue"] is False
    assert [(q["position"], q["repo"], q["run_id"], q["reason"], q["max_hold_s"])
            for q in v["queue"]] == [(1, SONGPLAYER, "99", "deploy-resolume", 900)]
    assert [b["max_hold_s"] for b in v["bookings"]] == [6000]
    assert v["asks"] == []
    assert list(v)[:8] == list(rls.V1_KEYS)
    assert list(v)[8:12] == ["lease_model", "reason", "declared_hold_s", "overdue"]
    assert list(v)[-3:] == ["queue", "bookings", "asks"]


def test_a_holder_past_its_declared_hold_reads_overdue(tmp_path):
    lease = tmp_path / "rig-lease"
    rlw.acquire(str(lease), _body(max_hold_s=600), 5400)
    h = _holder(lease)
    h["acquired_at"] = rls.format_ts(_now() - timedelta(seconds=700))
    h["expected_release_at"] = rls.format_ts(_now() - timedelta(seconds=100))
    (lease / "holder.json").write_text(json.dumps(h))
    _status, v = _get(lease)
    assert v["held"] is True and v["stale"] is False and v["overdue"] is True and v["ttl_s"] < 0


def test_a_free_rig_reads_no_reason_and_an_empty_line(tmp_path):
    _status, v = _get(tmp_path / "rig-lease")
    assert v["held"] is False
    assert (v["reason"], v["declared_hold_s"], v["overdue"]) == (None, None, None)
    assert (v["queue"], v["bookings"], v["asks"]) == ([], [], [])


def test_a_holder_that_declares_nothing_reads_a_null_declared_hold(tmp_path):
    lease = tmp_path / "rig-lease"
    lease.mkdir()
    (lease / "holder.json").write_text(json.dumps({
        "repo": "camera-box-av-soak", "run_id": "s1", "run_url": "", "job": "soak",
        "acquired_at": rls.format_ts(_now()), "expected_release_at": rls.format_ts(_now() + timedelta(hours=1))}))
    (lease / "heartbeat").write_text("")
    _status, v = _get(lease)
    assert v["held"] is True and v["reason"] is None and v["declared_hold_s"] is None and v["overdue"] is False


# --- review round 1 -------------------------------------------------------------------------------

def _longer_ceiling(lease):
    """A holder whose heartbeat ceiling (5400) is longer than its declared hold (4500): camera-box's own lib may write
    one, and the acquire before dcontroller v0.1.198 did."""
    acq = rlw.acquire(str(lease), _body(max_hold_s=4500), 5400).payload
    h = _holder(lease)
    h["max_hold_s"] = 5400
    (lease / "holder.json").write_text(json.dumps(h))
    return acq


def test_a_hold_past_its_declared_release_beats_until_its_own_ceiling_and_reads_overdue(tmp_path):
    lease = tmp_path / "rig-lease"
    acq = _longer_ceiling(lease)
    h = _holder(lease)
    h["acquired_at"] = rls.format_ts(_now() - timedelta(seconds=4600))
    h["expected_release_at"] = rls.format_ts(_now() - timedelta(seconds=100))
    (lease / "holder.json").write_text(json.dumps(h))
    assert rlw.heartbeat(str(lease), {"lease_id": acq["lease_id"]}).status == 200
    _status, v = _get(lease)
    assert v["overdue"] is True and v["stale"] is False and v["declared_hold_s"] == 4500


def test_an_extend_is_judged_against_the_declared_hold_and_never_lowers_the_ceiling(tmp_path):
    lease = tmp_path / "rig-lease"
    acq = _longer_ceiling(lease)
    body = {"lease_id": acq["lease_id"], "max_hold_s": 5000, "reason": "the VOD wait ran long"}
    assert rlw.extend(str(lease), body).status == 403, "past the 4500 s ceiling it needs a booking"
    _grant(str(lease), repo=RESTREAMER, run_id="47863950221", max_hold_s=5000, reason="ok",
              valid_for_s=3600, now=_now())
    reply = rlw.extend(str(lease), body)
    assert reply.status == 200 and reply.payload["extended"] is True, reply.payload
    h = _holder(lease)
    assert h["declared_hold_s"] == 5000 and 4998 <= _span_s(h) <= 5001
    assert h["max_hold_s"] == 5400, "an extend never lowers the heartbeat ceiling"


def test_a_bookings_file_anyone_may_write_is_never_consent(tmp_path):
    lease = str(tmp_path / "rig-lease")
    _grant(lease, repo=RESTREAMER, max_hold_s=6000, reason="PR 451", valid_for_s=3600, now=_now())
    assert _admit(lease, RESTREAMER, "1", 6000, _now()).ok
    os.chmod(rlb.bookings_path(lease), 0o666)
    assert not _admit(lease, RESTREAMER, "1", 6000, _now()).ok, "a group/world-writable file is refused"


def test_a_symlinked_bookings_file_is_never_consent(tmp_path):
    lease = str(tmp_path / "rig-lease")
    elsewhere = tmp_path / "planted.json"
    _grant(str(tmp_path / "other"), repo=RESTREAMER, max_hold_s=6000, reason="x", valid_for_s=3600, now=_now())
    os.rename(rlb.bookings_path(str(tmp_path / "other")), elsewhere)
    os.symlink(elsewhere, rlb.bookings_path(lease))
    assert not _admit(lease, RESTREAMER, "1", 6000, _now()).ok


def test_a_booking_longer_lived_than_any_grant_is_not_live(tmp_path):
    lease = str(tmp_path / "rig-lease")
    _grant(lease, repo=RESTREAMER, max_hold_s=6000, reason="x", valid_for_s=3600, now=_now())
    path = rlb.bookings_path(lease)
    data = json.loads(open(path).read())
    data["bookings"][0]["expires_at"] = "2099-01-01T00:00:00Z"
    with open(path, "w") as f:
        json.dump(data, f)
    os.chmod(path, 0o600)
    assert not _admit(lease, RESTREAMER, "1", 6000, _now()).ok


def test_a_refused_booking_leaves_the_line(tmp_path):
    lease = tmp_path / "rig-lease"
    lease.mkdir()
    (lease / "holder.json").write_text(json.dumps({
        "repo": "zbynekdrlik/camera-box", "run_id": "555", "run_url": "", "job": "full-path",
        "acquired_at": rls.format_ts(_now()), "expected_release_at": rls.format_ts(_now() + timedelta(hours=1))}))
    (lease / "heartbeat").write_text("")
    assert rlw.acquire(str(lease), _body(), 5400).status == 409
    assert [q["run_id"] for q in rlq.queue(str(lease), _now())] == ["47863950221"]
    assert rlw.acquire(str(lease), _body(max_hold_s=6000), 5400).status == 403
    assert rlq.queue(str(lease), _now()) == [], "a peer stops on a 403; its ticket must not block the line"


def test_the_post_log_names_the_requester_and_its_hold(tmp_path):
    reply = rlw.acquire(str(tmp_path / "rig-lease"), _body(run_id="1x"), 5400)
    assert reply.status == 200 and reply.note == "by zbynekdrlik/restreamer#1x hold=3900s"
