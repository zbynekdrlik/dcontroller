"""dcontroller#478 -- a computer that updates itself has a short hold of the rig's ordinary lease: POST /rig-change/take
and POST /rig-change/give, asked by the venue's box with the rig test's token. Through the real server and the real lease
client on a lockdir of the test; only the clock of a hold's end is moved, by the age of its beat."""
from __future__ import annotations

import os
import pathlib
import subprocess
from datetime import datetime, timezone

import pytest

from test_rig_test_routes_259 import ROOT, Server, _hold  # it puts rig/lease on the path

import rig_lease_queue as rlq  # noqa: E402

TAKE, GIVE = "/rig-change/take", "/rig-change/give"
ASK = {"venue": "snv", "part": "stream-snv", "computer": "stream-snv", "minutes": 5, "who": "o/boxes",
       "reason": "streamer 1.1.1"}


@pytest.fixture
def server(tmp_path):
    with Server(tmp_path, clock=[datetime.now(timezone.utc)]) as s:
        yield s


def _take(s, **changed):
    return s.request("POST", TAKE, {**ASK, **changed})


def _holders(s, venue="snv"):
    return [(h["repo"], h["job"], h["reason"], h["declared_hold_s"], h["stale"], h["resources"])
            for h in s.listing()["leases"][venue]["holders"]]


def test_a_computer_holds_its_part_of_the_lease_and_gives_it_back(server):
    status, took = _take(server)
    assert status == 200 and set(took) == {"lease", "until"} and took["until"].endswith("Z")
    assert _holders(server) == [("o/boxes", "change stream-snv", "streamer 1.1.1", 300, False, ["stream-snv"])]
    # Nobody else gets that part, whoever asks by the lease itself; another part of the venue is free.
    status, other = _take(server, part="strih-snv", computer="strih-snv")
    assert status == 200
    status, refused = _take(server, who="o/other")
    assert (status, refused["error"]) == (409, "held by o/boxes: streamer 1.1.1")
    assert server.request("POST", GIVE, {"lease": took["lease"]}) == (200, {"given": True})
    assert server.request("POST", GIVE, {"lease": took["lease"]}) == (200, {"given": False})
    assert [h[1] for h in _holders(server)] == ["change strih-snv"]
    assert server.request("POST", GIVE, {"lease": other["lease"]}) == (200, {"given": True})
    assert _holders(server) == []


@pytest.mark.parametrize("beside", [False, True])
def test_a_hold_nobody_gives_back_ends_with_its_minutes(server, beside):
    """It never beats: until its end it is fresh, longer than the 3 minutes a holder that beats may be silent; after it
    anybody takes the part. Also beside another holder, in a file of its own."""
    if beside:
        _hold(server, "o/first", "11", "2099-01-01T00:00:00Z", "strih-snv")
    assert _take(server)[0] == 200
    beats = [p for p in pathlib.Path(server.lease_dir).rglob("*heartbeat")]

    def older(by):
        for p in beats:
            os.utime(p, (p.stat().st_atime, p.stat().st_mtime - by))

    older(290)
    assert [h[4] for h in _holders(server) if h[0] == "o/boxes"] == [False]
    assert _take(server, who="o/other")[0] == 409
    older(20)
    assert [h[4] for h in _holders(server) if h[0] == "o/boxes"] == [True]
    assert _take(server, who="o/other")[0] == 200


def test_who_is_refused_leaves_no_place_in_the_line(server):
    """A computer that is refused goes away and looks again later: a test that comes meanwhile does not wait behind it."""
    _hold(server, "o/test", "11", "2099-01-01T00:00:00Z", "stream-snv", "a soak")
    status, refused = _take(server)
    assert (status, refused["error"]) == (409, "held by o/test: a soak")
    assert rlq.queue(server.lease_dir) == []


def test_a_waiter_in_the_line_goes_first(server):
    rlq.beat(server.lease_dir, "o/test", "12", "", "e2e", reason="waits", max_hold_s=600, resources=["stream-snv"])
    status, refused = _take(server)
    assert (status, refused["error"]) == (409, "o/test waits for it")


def test_the_lease_client_of_a_test_respects_the_hold(server):
    assert _take(server)[0] == 200
    env = dict(os.environ, RIG_LEASE_DIR=server.lease_dir, RIG_LEASE_RESOURCES="strih-snv,stream-snv")
    r = subprocess.run(["bash", "-c", '. "$0"; rig_lease_acquire "$@"', str(ROOT / "rig" / "lib" / "rig-lease.sh"),
                        "o/test", "12", "", "e2e", "2099-01-01T00:00:00Z"], env=env, capture_output=True, text=True, timeout=60)
    assert r.returncode == 1 and "RIG_LEASE_HELD_BY=" in r.stdout


@pytest.mark.parametrize("changed, says", [
    ({"venue": "moon"}, "venue"), ({"venue": None}, "venue"),
    ({"part": "strih-pp"}, "part"), ({"part": "pp"}, "part"), ({"part": "snv"}, "part"), ({"part": ""}, "part"), ({"part": ["stream-snv"]}, "part"),
    ({"minutes": 0}, "minutes"), ({"minutes": 16}, "minutes"), ({"minutes": True}, "minutes"), ({"minutes": "5"}, "minutes"),
    ({"computer": "Stream SNV"}, "computer"), ({"computer": ""}, "computer"),
    ({"who": "boxes"}, "repo"), ({"reason": ""}, "reason"), ({"reason": "two\nlines"}, "reason"),
])
def test_a_wrong_ask_takes_nothing(server, changed, says):
    status, body = _take(server, **changed)
    assert status == 400 and says in body["error"], body
    assert _holders(server) == [] and _holders(server, "pp") == []


def test_only_a_computers_own_hold_is_given_back_here(server):
    """The venue's box asks for anybody on its network, so a test's lease never goes this way, also when its id is known."""
    _hold(server, "o/test", "11", "2099-01-01T00:00:00Z", "strih-snv")
    lease = next(pathlib.Path(server.lease_dir).glob("holders/*.json")).stem
    status, body = server.request("POST", GIVE, {"lease": lease})
    assert (status, body["error"]) == (400, "lease is not a computer's own hold")
    assert [h[0] for h in _holders(server)] == ["o/test"]


def test_without_the_token_nothing_is_taken_or_given(server):
    status, took = _take(server)
    assert server.request("POST", TAKE, {**ASK, "part": "strih-snv"}, token="wrong") == (401, {"error": "unauthorized"})
    assert server.request("POST", GIVE, {"lease": took["lease"]}, token=None) == (401, {"error": "unauthorized"})
    assert server.request("POST", GIVE, {"lease": "x"})[0] == 400
    assert len(_holders(server)) == 1


def test_without_the_routes_both_are_404(tmp_path):
    with Server(tmp_path, routes=False) as s:
        assert _take(s)[0] == 404 and s.request("POST", GIVE, {"lease": "x"})[0] == 404
