#!/usr/bin/env python3
"""dcontroller#259 step 3 -- the rig test's reports and venues, shared by the runner (bin/rig-test) and the rig
server's routes (lease/rig_test_routes.py).

A report is one JSON file `<dir>/<id>.json`:
  {id, venue, minutes, started, ended, verdict, steps: [{step, ok, lines: [str]}]}
`started` / `ended` are UTC `YYYY-MM-DDTHH:MM:SSZ`; `verdict` is "pass" | "fail" | "error". While the test
runs, `ended` and `verdict` are null and `steps` holds the steps done so far: the server writes the first
version before it starts the runner, and the runner rewrites it after every step.

The dir is `$RIG_TEST_DIR`, else `/var/lib/rig-test` (a shared parent like the lease's `/var/lib/rig-lease`:
root-owned with a per-uid ACL, made by airuleset). Files are written the lease's way
(`rig_lease_sidecar.write_json`: an O_EXCL temp created 0660, then a rename), so under a default ACL the other
rig account can read them, and read only when `rig_lease_trust` trusts them.

The venues are rig/facts/venues.toml (`load_venues`).
"""
from __future__ import annotations

import os
import re
import secrets
import sys
import tomllib
from datetime import datetime, timezone
from pathlib import Path

HERE = Path(os.path.realpath(__file__)).parent
sys.path.insert(0, str(HERE.parent / "lease"))
import rig_lease_sidecar as rlsc  # noqa: E402
import rig_lease_trust as rlt  # noqa: E402

DEFAULT_DIR = "/var/lib/rig-test"
VENUES = HERE.parent / "facts" / "venues.toml"
DIR_MODE_SHARED = 0o770
DIR_MODE_PRIVATE = 0o700
ID = re.compile(r"[a-z0-9][a-z0-9-]{0,63}", re.ASCII)
VENUE = re.compile(r"[a-z][a-z0-9-]{0,15}", re.ASCII)
VERDICTS = ("pass", "fail", "error")
VENUE_KEYS = ("lease", "readiness_url", "cam_login", "stream_login")


class StoreError(Exception):
    """The report dir or the venues file cannot be used: the reason in plain words."""


def report_dir() -> str:
    return os.environ.get("RIG_TEST_DIR") or DEFAULT_DIR


def utc(ts: datetime) -> str:
    return ts.astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def new_id(venue: str, now: datetime) -> str:
    """`<venue>-<UTC date>-<time>-<4 hex>`: sorts by time, one name for the report file and the unit."""
    return f"{venue}-{now.astimezone(timezone.utc):%Y%m%d-%H%M%S}-{secrets.token_hex(2)}"


def load_venues(path: Path = VENUES) -> dict[str, dict]:
    """{venue: {lease, readiness_url, cam_login, stream_login}}; every key a non-empty string."""
    try:
        data = tomllib.loads(Path(path).read_text(encoding="utf-8"))
    except (OSError, tomllib.TOMLDecodeError) as exc:
        raise StoreError(f"{path}: unreadable ({exc})") from exc
    venues = {}
    for name, entry in data.items():
        if not VENUE.fullmatch(name) or not isinstance(entry, dict):
            raise StoreError(f"{path}: [{name}] is no venue table")
        missing = [k for k in VENUE_KEYS if not isinstance(entry.get(k), str) or not entry[k].strip()]
        if missing:
            raise StoreError(f"{path}: [{name}] has no {', '.join(missing)}")
        venues[name] = {k: entry[k].strip() for k in VENUE_KEYS}
    return venues


def ensure_dir(path: str) -> None:
    """Create the report dir if missing (0770 under a parent with a default ACL, else 0700) and refuse one an
    outsider could write. Raises StoreError with the reason."""
    try:
        if not os.path.isdir(path):
            parent = os.path.dirname(os.path.abspath(path))
            shared = os.path.isdir(parent) and rlt.has_acl(parent, rlt.DEFAULT_ACL)
            os.makedirs(path, mode=DIR_MODE_SHARED if shared else DIR_MODE_PRIVATE, exist_ok=True)
    except OSError as exc:
        raise StoreError(f"the report dir {path} cannot be made: {exc.strerror or exc}") from exc
    problem = rlt.path_dir_problem(path)
    if problem:
        raise StoreError(f"the report dir {path} {problem}")


def report_path(directory: str, report_id: str) -> str:
    if not ID.fullmatch(report_id):
        raise StoreError(f"bad report id {report_id!r}")
    return os.path.join(directory, f"{report_id}.json")


def write_report(directory: str, report: dict) -> str:
    """Replace `<dir>/<id>.json` atomically. Raises StoreError."""
    path = report_path(directory, str(report.get("id", "")))
    try:
        rlsc.write_json(path, report)
    except OSError as exc:
        raise StoreError(f"the report {path} cannot be written: {exc.strerror or exc}") from exc
    return path


def read_report(path: str) -> dict | None:
    """A report file, or None when it is absent, untrusted, unreadable or not a report (one stderr line)."""
    data = rlsc.read_json(path, "rig test report")
    if data is None or not isinstance(data.get("id"), str) or not isinstance(data.get("steps"), list):
        return None
    return data


def read_reports(directory: str) -> list[dict]:
    """Every report of the dir, newest first (by `started`, then id). An unreadable dir is no report."""
    try:
        names = [n for n in os.listdir(directory) if n.endswith(".json") and ID.fullmatch(n[:-5])]
    except OSError:
        return []
    reports = [r for r in (read_report(os.path.join(directory, n)) for n in names) if r is not None]
    reports.sort(key=lambda r: (str(r.get("started") or ""), str(r.get("id"))), reverse=True)
    return reports
