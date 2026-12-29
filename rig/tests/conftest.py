"""dcontroller#259 step 2: no rig test ever reaches dev1's live lease.

The old live lease (/var/tmp/rig-lease, newlevel's 775) was not writable by this account, so a test
that forgot RIG_LEASE_DIR failed instead of touching it. The shared /var/lib/rig-lease is rwx for this
account (airuleset#1485), and the write routes' token sits in this account's home. So every test runs
with the three lease variables on a temp dir; a test of a default deletes the variable itself.
"""
from __future__ import annotations

import pytest


@pytest.fixture(autouse=True)
def _never_the_live_lease(tmp_path_factory, monkeypatch):
    base = tmp_path_factory.mktemp("lease-env")
    monkeypatch.setenv("RIG_LEASE_DIR", str(base / "lock"))
    monkeypatch.setenv("RIG_LEASE_SERVE_DIR", str(base / "serve"))
    monkeypatch.setenv("RIG_LEASE_TOKEN_FILE", str(base / "no-token"))


@pytest.fixture(autouse=True)
def _never_the_live_rig_test(tmp_path_factory, monkeypatch):
    """#259 step 3: no test writes a report into dev1's /var/lib/rig-test, reads the account's rig-test token,
    fetches a pinned input or keeps a release test's evidence in ~/.cache/rig, runs the account's airuleset.py or looks at its secret store: a test of
    a default deletes the variable itself."""
    base = tmp_path_factory.mktemp("rig-test-env")
    monkeypatch.setenv("RIG_TEST_DIR", str(base / "reports"))
    monkeypatch.setenv("RIG_TEST_TOKEN_FILE", str(base / "no-token"))
    monkeypatch.setenv("RIG_ARTIFACTS_DIR", str(base / "artifacts"))
    monkeypatch.setenv("RIG_RELEASE_DIR", str(base / "release"))
    monkeypatch.setenv("RIG_AIRULESET", str(base / "no-airuleset.py"))
    monkeypatch.setenv("RIG_SECRETS_DIR", str(base / "no-secrets"))
    # step 4: the pins are never read live from mediabox main
    monkeypatch.setenv("RIG_PINS_URL", "http://127.0.0.1:9")
    # #293: rig/install.sh's default root is the shared /opt/rig-live, which this account can write
    monkeypatch.setenv("RIG_LIVE_ROOT", str(base / "rig-live"))


@pytest.fixture(autouse=True)
def _never_the_live_lease_watch(tmp_path_factory, monkeypatch):
    """#259: no test's lease watch reads dev1's lease server, writes the account's state or sends a message to a
    project's live session (`RIG_AIRULESET` above keeps it from the owner's footer)."""
    base = tmp_path_factory.mktemp("lease-watch")
    monkeypatch.setenv("RIG_LEASE_WATCH_URL", "http://127.0.0.1:9/rig-lease.json")
    monkeypatch.setenv("RIG_LEASE_WATCH_STATE", str(base / "reported.json"))
    monkeypatch.setenv("RIG_WATCH_PACE", str(base / "pace.json"))
    monkeypatch.setenv("RIG_PEER_CHANNEL", str(base / "no-peer-channel.py"))
    monkeypatch.setenv("RIG_DCONTROLLER_CHECKOUT", str(base / "no-checkout"))


@pytest.fixture(autouse=True)
def _never_the_live_alarm_watch(tmp_path_factory, monkeypatch):
    """#259 step 5: nor does a test's alarm watch read a venue's box, take the account's relay cursor over or page."""
    base = tmp_path_factory.mktemp("alarm-watch")
    (base / "venues.toml").write_text("")
    monkeypatch.setenv("RIG_ALARM_WATCH_VENUES", str(base / "venues.toml"))
    monkeypatch.setenv("RIG_ALARM_WATCH_STATE", str(base / "state.json"))
    monkeypatch.setenv("RIG_ALARM_WATCH_OLD_CURSOR", str(base / "mdns-relay.json"))
    monkeypatch.setenv("RIG_ALARM_WATCH_PAGES", "")


@pytest.fixture(autouse=True)
def _never_the_live_stream_pc(monkeypatch):
    """dcontroller#434: a test's script asks no real stream PC whether streamer has it, and so never drives one."""
    for port in (8785, 8899):
        monkeypatch.setenv(f"RIG_STREAM_AT_{port}", "127.0.0.1:9")


@pytest.fixture(autouse=True)
def _every_hour_open(monkeypatch):
    """The owner's restreamer window (00:00-07:00 local, camera-box#1580) would make every test that
    holds the rig as restreamer pass or fail by the clock, in this process and in every server or CLI a
    test starts. So every test runs with no window; test_rig_lease_window_1580.py sets its own."""
    monkeypatch.setenv("RIG_LEASE_WINDOWS", "{}")
