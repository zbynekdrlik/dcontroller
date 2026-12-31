#!/usr/bin/env python3
"""dcontroller#259 step 3 -- the rig test's reports and venues, shared by the runner (bin/rig-test) and the rig
server's routes (lease/rig_test_routes.py).

A report is one JSON file `<dir>/<id>.json`:
  {id, venue, kind, minutes, started, ended, verdict, steps: [{step, ok, lines: [str]}]}
`kind` is "test" (under the event's load), "check" (nothing changed on the rig, `minutes` 0), "cameras" (the strih's
inputs put back on their cameras, `minutes` 0) or "release" (the picture and the sound judged from the recordings of
both boxes, `minutes` 0: its length follows from its cuts); a report without it, written before there were checks, is a test
(`kind_of`). A check and a camera put-back that read the strih's OBS carry `wrong_inputs`: its inputs with
another camera, port or sender than declared, each {input, was: {camera, port, sender}, from, to} (`from` and `to` in
words), [] = none. A release test that did not pass names in `evidence` where on this machine its parts, windows and
verdict lie; the newest three stay. A check that passed says nothing about a rig under load.
`started` / `ended` are UTC `YYYY-MM-DDTHH:MM:SSZ`; `verdict` is "pass" | "fail" | "error". While the test
runs, `ended` and `verdict` are null and `steps` holds the steps done so far: the server writes the first
version before it starts the runner, and the runner rewrites it after every step.

The dir is `$RIG_TEST_DIR`, else `/var/lib/rig-test` (a shared parent like the lease's `/var/lib/rig-lease`:
root-owned with a per-uid ACL, made by airuleset). Files are written the lease's way
(`rig_lease_sidecar.write_json`: an O_EXCL temp created 0660, then a rename), so under a default ACL the other
rig account can read them, and read only when `rig_lease_trust` trusts them.

A runner holds an exclusive flock on `<report>.lock` (`runner_lock`) from before its report's first version to
after its last, so a reader tells a running test from a dead one by the lock alone (`lock_held`), whether the rig
server started it as a unit or someone ran it by hand; the kernel drops the lock with the process.

The venues are rig/facts/venues.toml (`load_venues`).
"""
from __future__ import annotations

import contextlib
import fcntl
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
# what the rig server starts, each with its name in a sentence
KINDS = {"test": "a rig test", "check": "a rig check", "cameras": "a camera put-back", "release": "a release test"}
CAMERA_INPUT = re.compile(r"([1-9]\d{2,4})x([1-9]\d{2,4})@([1-9]\d{0,2}(?:\.\d+)?)", re.ASCII)
CAMERA = re.compile(r"cam[1-9]\d?", re.ASCII)
VENUE = re.compile(r"[a-z][a-z0-9-]{0,15}", re.ASCII)
VERDICTS = ("pass", "fail", "error")
VENUE_KEYS = ("lease", "readiness_url", "cam_login", "stream_login", "camera_input")
RELEASE_WORDS = ("strih_login", "box_user")
LOCK = re.compile(r"[a-z0-9][a-z0-9-]{0,30}", re.ASCII)
DANTE_NAME = re.compile(r"[A-Za-z0-9][A-Za-z0-9-]{0,30}", re.ASCII)


class StoreError(Exception):
    """The report dir or the venues file cannot be used: the reason in plain words."""


def held_line(group: str, who: str) -> str:
    """What the `lease` step says when somebody else holds the rig, and nothing but that."""
    return f"the rig ({group}) is held by {who}"


def set_held_line(why: str) -> str:
    """What the `locks` step says when a set of the venue is somebody else's, and nothing but that."""
    return f"not free: {why}"


def rig_was_held(report: dict) -> bool:
    """The run never had its venue: somebody else held it or a set of it, and that is its only fault."""
    faults = [s for s in report.get("steps") or [] if s.get("ok") is not True]
    held = {"lease": r"the rig \([^)]*\) is held by ", "locks": "not free: "}.get(faults[0].get("step")) if len(faults) == 1 else None
    return held is not None and any(re.match(held, str(line)) for line in (faults[0].get("lines") or [])[:1])


def report_dir() -> str:
    return os.environ.get("RIG_TEST_DIR") or DEFAULT_DIR


def utc(ts: datetime) -> str:
    return ts.astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def new_id(venue: str, now: datetime) -> str:
    """`<venue>-<UTC date>-<time>-<4 hex>`: sorts by time, one name for the report file and the unit."""
    return f"{venue}-{now.astimezone(timezone.utc):%Y%m%d-%H%M%S}-{secrets.token_hex(2)}"


def load_venues(path: Path = VENUES) -> dict[str, dict]:
    """{venue: {lease, readiness_url, readiness_address, cam_login, stream_login, camera_input, test_camera, no_test_picture,
    release}}; every key a non-empty string, `release` what the release test needs of the venue (`_release_facts`), None where
    there is none, `test_camera` (`cam2`) None at a venue without one, `no_test_picture` the cameras its picture does not
    reach (none named: []), `camera_input` (`1920x1080@60`) read as (width, height, pictures a second),
    `readiness_address` None when not named (the URL is then dialled by its own host) and only with an https URL
    (the certificate proves one of our boxes answers there; every venue's box has the same name, so WHICH venue
    answers is this file's word alone)."""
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
        address = entry.get("readiness_address")
        if address is not None and (not isinstance(address, str) or not address.strip()
                                    or not entry["readiness_url"].strip().startswith("https://")):
            raise StoreError(f"{path}: [{name}] readiness_address must be an address, with an https readiness_url")
        venues[name] = {k: entry[k].strip() for k in VENUE_KEYS}
        size = CAMERA_INPUT.fullmatch(venues[name]["camera_input"])
        if size is None:
            raise StoreError(f"{path}: [{name}] camera_input must be like 1920x1080@60")
        venues[name]["camera_input"] = (int(size[1]), int(size[2]), float(size[3]))
        venues[name]["readiness_address"] = address.strip() if address else None
        venues[name]["test_camera"] = test_camera = entry.get("test_camera")
        if test_camera is not None and not (isinstance(test_camera, str) and CAMERA.fullmatch(test_camera)):
            raise StoreError(f"{path}: [{name}] test_camera must be like cam2")
        venues[name]["no_test_picture"] = far = entry.get("no_test_picture", [])
        if not isinstance(far, list) or not all(isinstance(c, str) and CAMERA.fullmatch(c) for c in far):
            raise StoreError(f"{path}: [{name}] no_test_picture must name cameras like cam3")
        if far and test_camera is None:
            raise StoreError(f"{path}: [{name}] no_test_picture without a test_camera")
        if test_camera in far:
            raise StoreError(f"{path}: [{name}] no_test_picture names the test_camera")
        venues[name]["release"] = _release_facts(entry.get("release"), f"{path}: [{name}.release]")
        if venues[name]["release"] and test_camera is None:
            raise StoreError(f"{path}: [{name}] a venue without a test_camera has no release test")
    return venues


def _release_facts(entry, where: str) -> dict | None:
    """{strih_login, box_user, loss_devices: [name, ...], locks: [id, ...], av_expected_ms} of a venue's `release` table."""
    if entry is None:
        return None
    entry = entry if isinstance(entry, dict) else {}
    missing = [k for k in RELEASE_WORDS if not isinstance(entry.get(k), str) or not entry[k].strip()]
    if missing:
        raise StoreError(f"{where} has no {', '.join(missing)}")
    devices, av = entry.get("loss_devices"), entry.get("av_expected_ms")
    if not isinstance(devices, list) or not devices or not all(isinstance(d, str) and DANTE_NAME.fullmatch(d) for d in devices):
        raise StoreError(f"{where} loss_devices must name the Dante devices whose lost sound counts")
    locks = entry.get("locks", [])
    if not isinstance(locks, list) or not all(isinstance(k, str) and LOCK.fullmatch(k) for k in locks):
        raise StoreError(f"{where} locks must name locks of the venue's dcontroller, like master-live")
    if isinstance(av, bool) or not isinstance(av, (int, float)):
        raise StoreError(f"{where} av_expected_ms must be a number of milliseconds")
    return {**{k: entry[k].strip() for k in RELEASE_WORDS}, "loss_devices": list(devices), "locks": list(locks),
            "av_expected_ms": av}


def no_release(name: str, facts: dict) -> str | None:
    """Why the venue NAME has no release test, None when it has one: the painter's test picture that it films and
    records stands on a test camera (`_release_facts`)."""
    if facts["test_camera"] is None:
        return f"venue {name} has no test camera to paint the test picture, so it has no release test"
    if facts["release"] is None:
        return f"venue {name} has no facts for a release test (rig/facts/venues.toml)"
    return None


WRONG_INPUT = re.compile(r"JXS cam[1-9]\d? src", re.ASCII)
WRONG_WORDS = re.compile(r"[\w ,.':-]{1,200}", re.ASCII)
MAX_WRONG = 16


def asked_inputs(value) -> list | None:
    """VALUE as the inputs to put back, a list of a report's `wrong_inputs` entries sent back ({input, was: {camera,
    port, sender}, from, to}); None when it is not that. Its words go into a command line: nothing but plain ones."""
    def number(x) -> bool:
        return x is None or (isinstance(x, int) and not isinstance(x, bool) and 0 <= x <= 65535)

    def entry(w) -> bool:
        if not isinstance(w, dict) or set(w) != {"input", "was", "from", "to"}:
            return False
        was = w["was"]
        return (isinstance(was, dict) and set(was) == {"camera", "port", "sender"} and number(was["camera"])
                and number(was["port"]) and (was["sender"] in (None, "") or _plain(was["sender"]))
                and _plain(w["from"]) and _plain(w["to"])
                and isinstance(w["input"], str) and WRONG_INPUT.fullmatch(w["input"]) is not None)

    return value if isinstance(value, list) and 0 < len(value) <= MAX_WRONG and all(map(entry, value)) else None


def _plain(text) -> bool:
    return isinstance(text, str) and WRONG_WORDS.fullmatch(text) is not None


def kind_of(report: dict) -> str:
    kind = report.get("kind")
    return kind if isinstance(kind, str) and kind in KINDS else "test"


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
    """A report file, or None when it is absent, untrusted, unreadable or not a report: its `id` must be its
    file's name (a unit and a lock are named from it) and its `steps` a list (one stderr line otherwise)."""
    data = rlsc.read_json(path, "rig test report")
    if data is None:
        return None
    stem = os.path.basename(path)[:-len(".json")] if path.endswith(".json") else None
    if data.get("id") != stem or not ID.fullmatch(stem or "") or not isinstance(data.get("steps"), list):
        print(f"[rig-test] {path} is no report of its own name -- skipped", file=sys.stderr)
        return None
    return data


def lock_path(report: str) -> str:
    return report + ".lock"


@contextlib.contextmanager
def runner_lock(report: str):
    """Held by the runner for its whole run: an exclusive flock on `<report>.lock` (created 0660 like the report),
    taken at once or refused (StoreError: another runner writes that report). Removed after the run, once the
    report's last version is written."""
    path = lock_path(report)
    for _ in range(3):
        fd = os.open(path, os.O_RDWR | os.O_CREAT | os.O_CLOEXEC | getattr(os, "O_NOFOLLOW", 0), rlsc.SHARED_FILE_MODE)
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            same = _same_file(fd, path)
        except BlockingIOError as exc:
            os.close(fd)
            raise StoreError(f"another runner holds {path}") from exc
        except BaseException:
            os.close(fd)
            raise
        if same:
            break
        os.close(fd)  # unlinked between the open and the flock (a dead lock dropped, a runner's end): again
    else:
        raise StoreError(f"{path} kept being replaced while it was locked")
    try:
        try:
            yield
        finally:
            try:
                os.unlink(path)
            except OSError as exc:
                print(f"[rig-test] {path} not removed: {exc}", file=sys.stderr)
    finally:
        os.close(fd)


def _same_file(fd: int, path: str) -> bool:
    """Whether the file open on FD is still the one at PATH (a lock on an unlinked file locks nothing)."""
    try:
        st = os.stat(path, follow_symlinks=False)
    except FileNotFoundError:
        return False
    fst = os.fstat(fd)
    return (st.st_dev, st.st_ino) == (fst.st_dev, fst.st_ino)


def drop_dead_lock(report: str) -> None:
    """Remove `<report>.lock` when no runner holds it (a runner killed with SIGKILL leaves the file)."""
    path = lock_path(report)
    try:
        fd = os.open(path, os.O_RDONLY | os.O_CLOEXEC | os.O_NONBLOCK | getattr(os, "O_NOFOLLOW", 0))
    except FileNotFoundError:
        return
    except OSError as exc:
        print(f"[rig-test] {path} cannot be opened ({exc}): left", file=sys.stderr)
        return
    try:
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        os.unlink(path)
    except OSError as exc:
        print(f"[rig-test] {path} left ({exc})", file=sys.stderr)
    finally:
        os.close(fd)


def lock_held(report: str) -> bool:
    """Whether a runner holds `<report>.lock` now. No lock file = none; a lock this account cannot open reads as
    held (a start is refused rather than run twice)."""
    try:
        fd = os.open(lock_path(report), os.O_RDONLY | os.O_CLOEXEC | os.O_NONBLOCK | getattr(os, "O_NOFOLLOW", 0))
    except FileNotFoundError:
        return False
    except OSError as exc:
        print(f"[rig-test] {lock_path(report)} cannot be opened ({exc}): read as a running test", file=sys.stderr)
        return True
    try:
        fcntl.flock(fd, fcntl.LOCK_SH | fcntl.LOCK_NB)
    except BlockingIOError:
        return True
    finally:
        os.close(fd)
    return False


def read_reports(directory: str) -> list[dict]:
    """Every report of the dir, newest first (by `started`, then id). An unreadable dir is no report."""
    try:
        names = [n for n in os.listdir(directory) if n.endswith(".json") and ID.fullmatch(n[:-5])]
    except OSError:
        return []
    reports = [r for r in (read_report(os.path.join(directory, n)) for n in names) if r is not None]
    reports.sort(key=lambda r: (str(r.get("started") or ""), str(r.get("id"))), reverse=True)
    return reports
