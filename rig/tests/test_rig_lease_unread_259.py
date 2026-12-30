"""dcontroller#259 -- a lease that cannot be looked at never reads as free.

`GET /rig-lease.json` told "held: false" whenever `os.path.isdir(<lockdir>)` was false, also when the lockdir's
parent was missing or closed to the server's account (an ACL changed, a dir not made after a reboot): every reader
then took a rig somebody held. Such an answer is a 503 with `{"error"}` in words, for a whole read, a scoped one and
the marker file alike; only a lockdir that is really absent under a parent one can look into is a free rig.

Through the REAL server on an ephemeral port; the dirs are closed with real modes (no root in CI or on dev1)."""
from __future__ import annotations

import http.client
import importlib.util
import json
import os
import pathlib
import subprocess
import sys
import threading

import pytest

ROOT = pathlib.Path(__file__).resolve().parents[2]
LEASE = ROOT / "rig" / "lease"
sys.path.insert(0, str(LEASE))
import rig_serve_files as rsf  # noqa: E402
import rig_test_routes as rtr  # noqa: E402

PATHS = ("/rig-lease.json", "/rig-lease.json?t=1", "/rig-lease.json?resources=pp", "/rig-lease.json?resources=nope")


def _server_module():
    spec = importlib.util.spec_from_file_location("rig_lease_server_unread_test", LEASE / "rig-lease-server.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


srv_mod = _server_module()


class Server:
    """The server on `<tmp>/shared/lock` and `<tmp>/run/serve`; `lines` is its log without the request lines."""

    def __init__(self, tmp, monkeypatch):
        self.parent, self.run = tmp / "shared", tmp / "run"
        self.lock, self.serve = self.parent / "lock", self.run / "serve"
        self.parent.mkdir()
        self.serve.mkdir(parents=True, mode=0o700)
        self._log, self.closed = [], []
        monkeypatch.setattr(srv_mod, "log", self._log.append)
        self.server = srv_mod.make_server("127.0.0.1", 0, str(self.lock), 5400, serve_dir=str(self.serve),
                                          token_file=str(tmp / "no-token"))
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    @property
    def lines(self):
        return [ln for ln in self._log if '" ' not in ln]

    def close(self, path, mode=0o000):
        self.closed.append((path, path.stat().st_mode & 0o777))
        path.chmod(mode)

    def open(self):
        while self.closed:
            path, mode = self.closed.pop()
            path.chmod(mode)

    def stop(self):
        self.open()
        self.server.shutdown()
        self.server.server_close()

    def get(self, path, method="GET"):
        conn = http.client.HTTPConnection(*self.server.server_address, timeout=5)
        try:
            conn.request(method, path)
            r = conn.getresponse()
            return r.status, r.getheader("Content-Type"), r.read()
        finally:
            conn.close()

    @property
    def url(self):
        return "http://127.0.0.1:%d/rig-lease.json" % self.server.server_address[1]


@pytest.fixture
def srv(tmp_path, monkeypatch):
    s = Server(tmp_path, monkeypatch)
    yield s
    s.stop()


def _hold(lock):
    lock.mkdir()
    (lock / "heartbeat").touch()
    (lock / "holder.json").write_text(json.dumps({"repo": "o/holder", "run_id": "1", "job": "e2e",
                                                  "acquired_at": "2026-12-20T10:00:00Z",
                                                  "expected_release_at": "2099-01-01T00:00:00Z"}))


def _break(s, how):
    """A held rig whose lease the server can no longer look at."""
    _hold(s.lock)
    if how == "parent closed":
        s.close(s.parent)
    elif how == "parent listed but not entered":
        s.close(s.parent, 0o400)
    elif how == "lockdir closed":
        s.close(s.lock)
    elif how == "parent gone":
        s.parent.rename(s.parent.with_name("elsewhere"))
    elif how == "parent a file":
        s.parent.rename(s.parent.with_name("elsewhere"))
        s.parent.write_text("")
    elif how == "lockdir a file":
        s.lock.rename(s.lock.with_name("aside"))
        s.lock.write_text("")
    else:
        s.lock.rename(s.lock.with_name("aside"))
        s.lock.symlink_to("nowhere")


HOW = ["parent closed", "parent listed but not entered", "lockdir closed", "parent gone", "parent a file",
       "lockdir a file", "lockdir a dangling link"]


@pytest.mark.parametrize("how", HOW)
def test_a_lease_that_cannot_be_looked_at_is_a_503_for_every_form_of_the_read(srv, how):
    _break(srv, how)
    for path in PATHS:
        status, kind, body = srv.get(path)
        answer = json.loads(body)
        assert (status, kind, list(answer)) == (503, "application/json", ["error"]), (path, answer)
        assert answer["error"] == "the rig lease cannot be read"
        assert srv.get(path, "HEAD") == (503, "application/json", b"")
    assert srv.get("/healthz")[0] == 200


def test_an_absent_lockdir_under_a_parent_one_can_look_into_is_a_free_rig(srv):
    for path in PATHS[:3]:
        status, _, body = srv.get(path)
        assert (status, json.loads(body)["held"]) == (200, False), path
    assert srv.lines == []


def test_an_unread_lease_is_logged_once_per_change_with_its_reason_never_per_request(srv):
    _hold(srv.lock)
    srv.close(srv.parent)
    for path in PATHS * 2:
        assert srv.get(path)[0] == 503
    [closed] = srv.lines
    assert "the rig lease" in closed and str(srv.parent) in closed and "Permission denied" in closed
    srv.open()
    for _ in range(2):
        assert json.loads(srv.get(PATHS[0])[2])["holder"]["repo"] == "o/holder"
    assert len(srv.lines) == 2 and "read again" in srv.lines[1]
    srv.parent.rename(srv.parent.with_name("elsewhere"))
    srv.get(PATHS[0])
    srv.get(PATHS[0])
    assert len(srv.lines) == 3 and srv.lines[2] != closed, "another reason is another line"


def test_a_broken_resource_table_over_a_closed_parent_is_the_same_503(srv, tmp_path, monkeypatch):
    """The table's fallback answers from the lockdir too: it must not serve a closed one as anything."""
    _hold(srv.lock)
    srv.close(srv.parent)
    monkeypatch.setenv("RIG_LEASE_RESOURCES_TABLE", str(tmp_path / "no-table"))
    for path in PATHS:
        assert srv.get(path)[0] == 503, path


# --- the marker file --------------------------------------------------------------------------------------

@pytest.mark.parametrize("how", ["dir closed", "dir gone", "file closed"])
def test_a_marker_file_that_cannot_be_looked_at_is_a_503_never_an_absent_one(srv, how):
    path, markers = "/rig-qpsk-markers.csv", srv.serve / rsf.MARKERS_NAME
    assert srv.get(path)[0] == 404, "absent in a dir one can look into: no marker file"
    markers.write_bytes(b"index,frame_id,emit_ts_ns\n")
    assert srv.get(path)[0] == 200
    if how == "dir gone":
        srv.serve.rename(srv.serve.with_name("elsewhere"))
    else:
        srv.close(srv.serve if how == "dir closed" else markers)
    for _ in range(3):
        status, kind, body = srv.get(path)
        assert (status, kind) == (503, "application/json")
        assert json.loads(body) == {"error": "the marker file cannot be read"}
    [line] = srv.lines
    assert "the marker file" in line and str(srv.serve) in line


# --- who reads it -----------------------------------------------------------------------------------------

def test_the_lease_watch_says_not_read_and_fails(srv):
    _hold(srv.lock)
    srv.close(srv.parent)
    r = subprocess.run([sys.executable, str(ROOT / "rig" / "watch" / "rig_lease_watch.py")], capture_output=True,
                       text=True, timeout=60, env=dict(os.environ, RIG_LEASE_WATCH_URL=srv.url))
    assert r.returncode == 1 and r.stdout == "" and "the rig lease was not read from" in r.stderr and "503" in r.stderr


def test_the_venues_leases_take_the_same_look_and_say_it_once(srv, tmp_path, capsys):
    """A parent one can list but not enter: the listing alone (the first check of the venues' leases) passed and
    both venues read free."""
    routes = rtr.Routes(report_dir=str(tmp_path / "reports"), token_file=str(tmp_path / "no-token"),
                        lease_dir=str(srv.lock))
    assert routes.listing()["leases"]["pp"] == {"holders": [], "next": []}
    _hold(srv.lock)
    srv.close(srv.parent, 0o400)
    for _ in range(3):
        answer = routes.listing()
        assert "leases" not in answer and answer["leases_error"] == "the rig server could not read the lease"
    srv.open()
    assert routes.listing()["leases"]["pp"]["holders"][0]["repo"] == "o/holder"
    said = capsys.readouterr().err.splitlines()
    assert len(said) == 2 and "Permission denied" in said[0] and "read again" in said[1]
