"""dcontroller#400 -- a holder of the rig lease forbids background copies: `no_copies` is asked for in the acquire, stays
with that holder and is served on its boxes alone, where the remoteos gateway reads it (zbynekdrlik/remoteos-mcp#212).
The real server and the real shell library, on a lease dir of the test's own."""
from __future__ import annotations

import json
import os

import pytest

from test_rig_lease_write_1432 import _acquire_body, _bash, _Server, _token_file


@pytest.fixture
def rig(tmp_path):
    lease = tmp_path / "rig-lease"
    with _Server(lease, _token_file(tmp_path)) as s:
        s.lease = lease
        s.view = lambda q="": json.loads(s.get("/rig-lease.json" + q)[1])
        yield s


def _take(rig, run, resources, **more):
    return rig.post("/rig-lease/acquire", _acquire_body(run_id=run, resources=resources, max_hold_s=600, **more))


def _said(view) -> dict:
    return {name: e["no_copies"] for name, e in view["resources"].items() if "no_copies" in e}


def test_a_holder_that_asks_for_it_forbids_copies_on_its_own_boxes_alone(rig):
    status, answer = _take(rig, "1", "stream-snv", no_copies=True)
    assert status == 200 and answer["no_copies"] is True, answer
    assert _take(rig, "2", "strih-snv")[0] == 200
    assert _said(rig.view()) == {"stream-snv": True} == _said(rig.view("?resources=stream-snv,strih-snv"))
    assert {h["run_id"]: h.get("no_copies") for h in rig.view()["holders"]} == {"1": True, "2": None}
    assert rig.post("/rig-lease/release", {"lease_id": answer["lease_id"]})[0] == 200
    assert _said(rig.view()) == {}


@pytest.mark.parametrize("asked", [{}, {"no_copies": False}, {"no_copies": None}])
def test_without_it_copies_are_allowed_and_nothing_is_said(rig, asked):
    status, answer = _take(rig, "1", "stream-snv", **asked)
    assert status == 200 and "no_copies" not in answer and _said(rig.view()) == {}


@pytest.mark.parametrize("bad", ["true", 1, 0, ["yes"]])
def test_anything_but_a_yes_or_a_no_is_refused_and_takes_nothing(rig, bad):
    assert _take(rig, "1", "stream-snv", no_copies=bad) == (400, {"error": "bad_field", "field": "no_copies"})
    assert rig.view()["held"] is False


def test_it_stays_through_the_beats_and_an_extension(rig):
    lease_id = _take(rig, "1", "stream-snv", no_copies=True)[1]["lease_id"]
    assert rig.post("/rig-lease/heartbeat", {"lease_id": lease_id})[0] == 200
    assert rig.post("/rig-lease/extend", {"lease_id": lease_id, "max_hold_s": 900, "reason": "longer"})[1]["extended"] is True
    assert _said(rig.view()) == {"stream-snv": True}


def test_the_servers_own_environment_never_asks_for_a_remote_holder(rig, monkeypatch):
    monkeypatch.setenv("RIG_LEASE_HOLDER_NO_COPIES", "1")
    assert _take(rig, "1", "stream-snv")[0] == 200
    assert _said(rig.view()) == {}


@pytest.mark.parametrize("scope", ["stream-snv", ""])
def test_a_holder_of_the_shell_library_asks_by_its_environment(rig, scope):
    for said, want in (("1", True), ("0", False), ("true", False), ("", False)):
        r = _bash(rig.lease, f'export RIG_LEASE_HOLDER_NO_COPIES="{said}" RIG_LEASE_RESOURCES="{scope}"; '
                             'rig_lease_acquire zbynekdrlik/camera-box 7 https://x full-path 2099-01-01T00:00:00Z')
        assert "RIG_LEASE_ACQUIRED" in r.stdout, r.stderr
        view = rig.view()
        held = [name for name, e in view["resources"].items() if e["held"]]
        assert held == (["stream-snv"] if scope else list(view["resources"]))
        assert _said(view) == (dict.fromkeys(held, True) if want else {}), said
        _bash(rig.lease, "rig_lease_release 7")
        assert not os.path.exists(rig.lease)
