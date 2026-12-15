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
