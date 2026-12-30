"""dcontroller#434 -- a stand-in for streamer on the stream PC: its API's state, commands and what it refuses a tool, as
its simulator 0.11.0 answers (zbynekdrlik/streamer, docs/API.md), on a loopback port of its own. `during` is called before
every command and may change the state: somebody else's hands. BESIDE is the OBS installed there."""
from __future__ import annotations

import copy
import http.server
import json
import threading
import time

ON = {"broadcast": {"on": True, "state": "live"}, "recording": {"on": True, "state": "writing"}}
OURS = {k: dict(v, by="dcontroller") for k, v in ON.items()}  # as a grade of ours leaves them
OFF = {"on": False, "state": "off"}
TO = "127.0.0.1:1234"  # restreamer beside it
FILE = "/recordings/2026-12-30 01-21-40.mkv"
INPUTS = {"sinceMs": 1798560000000,
          "picture": {"from": "strih-pp", "way": "jpeg-xs", "signal": "ok", "received": 1000, "damaged": 0, "lost": 0,
                      "repeated": 0, "dropped": 0, "latencyMs": 180, "resendHoldMs": 163, "asked": 0, "recovered": 0,
                      "tooLate": 0},
          "sound": {"signal": "ok", "delayMs": 364, "packets": 10000, "lost": 0, "gaps": 0, "underruns": 0}}


BESIDE = '''"""A stand-in for mediabox's obs_phase2.py: the OBS beside streamer, in $FAKE_OBS_BESIDE (JSON): `runs` yes, no or
hangs (its websocket neither answers nor refuses), its two outputs, and what it was asked to do."""
import json
import os

NEVER_PROGRAM_SCENES = frozenset({"PRO"})
OUTPUT = {"Stream": "streaming", "Record": "recording"}


def _file():
    with open(os.environ["FAKE_OBS_BESIDE"]) as f:
        return json.load(f)


def _conn(host, password="", port=None):
    runs = _file()["runs"]
    if runs != "yes":
        raise ConnectionRefusedError(111, "Connection refused") if runs == "no" else TimeoutError("timed out")
    return host


def _rpc(ws, rtype, rdata=None, ignore_err=False, timeout_s=None):
    s = _file()
    if rtype.startswith("Get"):
        return {"outputActive": s[OUTPUT[rtype[3:-6]]]}
    s["asked"].append(rtype)
    s[OUTPUT[rtype.removeprefix("Start").removeprefix("Stop")]] = rtype.startswith("Start")
    with open(os.environ["FAKE_OBS_BESIDE"], "w") as f:
        json.dump(s, f)
    return {}
'''


class Refused(Exception):
    pass


class Stand:
    def __init__(self, program: str = "post", preview: str = "pro", state: str = "on", **more):
        self.now_ms = lambda: int(time.time() * 1000)
        self.state = dict({"api": 1, "version": "0.11.0", "program": program, "preview": preview,
                           "transition": {"active": False, "kind": "cut", "durationMs": 0},
                           "sources": [{"id": i, "name": i.upper(), "signal": "ok"} for i in ("pre", "pro", "post", "test")],
                           "broadcast": dict(OFF, to=TO), "recording": dict(OFF, fitsHours=40)}, **more)
        self.file, self.closing = FILE, 0  # where it records to; so many reads of the state before a file is complete
        self.on = state
        self.inputs, self.grows = copy.deepcopy(INPUTS), {}  # GROWS: what each read of the counts adds {part: {field: n}}
        self.closed_in = None
        self.known, self.since = None, 0  # the state as it was read last, and since when it is so
        self.away = 0  # so many requests get no answer: it is being started anew
        self.starts = {"broadcast": "live", "recording": "writing"}  # what an output is once it was asked for
        self.slow_s = 0  # how long its status takes
        self.status = None  # (code, text) it answers for its status instead
        self.breaks = None  # a command it answers with this 5xx, though it does it
        self.asked, self.clients, self.during = [], set(), lambda name: None
        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), self._handler())
        self.at = f"127.0.0.1:{self.server.server_address[1]}"
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def close(self) -> None:
        self.server.shutdown()
        self.server.server_close()

    def busy(self) -> bool:
        return any(self.state[k]["state"] != "off" or self.state[k]["on"] for k in ("broadcast", "recording"))

    def cut(self, program: str, preview: str) -> None:
        """A person's cut: what a tool began ends when TEST leaves the air (zbynekdrlik/streamer#21)."""
        self.state.update(program=program, preview=preview)
        for name in ("broadcast", "recording"):
            if program != "test" and self.state[name]["on"] and self.state[name].get("by") == "dcontroller":
                self.switch(name, False, None)

    def switch(self, name: str, on: bool, by: str | None) -> None:
        """An output begins or ends by the hand of BY, None = by streamer's own rule."""
        kept = {k: v for k, v in self.state[name].items() if k in ("to", "fitsHours", "finished")}
        now = dict(kept, on=on, state=self.starts[name] if on else "off", **({"by": by} if by else {}))
        if on or name == "broadcast":
            now["sinceMs"] = self.now_ms()
        if name == "recording" and now["state"] == "writing":
            now["file"] = self.file.rsplit("/", 1)[1]
        if name == "recording" and not on and "file" in self.state[name]:
            self.closed_in = self.closing
        self.state[name] = now

    def _said(self) -> dict:
        """The state as a read gets it: a file is complete a moment after its recording. `atMs` is when this state began,
        never the time of the read."""
        if self.closed_in is not None:
            if self.closed_in <= 0:
                self.state["recording"]["finished"], self.closed_in = self.file, None
            else:
                self.closed_in -= 1
        if self.state != self.known:
            self.known, self.since = copy.deepcopy(self.state), self.now_ms()
        return dict(self.state, atMs=self.since)

    def _command(self, name: str, args: dict, client: str) -> None:
        """Its rules for a tool."""
        s = self.state
        if name in ("broadcast", "recording"):
            if args["on"] == s[name]["on"]:
                return  # what is so already is not refused
            if s["program"] != "test" or not args["on"] and s[name].get("by") != client:
                raise Refused("people_only")
            self.switch(name, args["on"], client)
            return
        source = args["source"]
        if source == "pro" or s["program"] == "pro" or self.busy():
            raise Refused("people_only")
        if source == s["program"]:
            return
        if name == "preview":
            s["preview"] = source
        else:
            s["program"], s["preview"] = source, s["program"]

    def _get(self, path: str):
        if path == "/api/status":
            time.sleep(self.slow_s)
            return {"app": "streamer", "version": "0.11.0", "run_id": "r1", "contract": 2, "state": self.on}
        if path == "/api/v1/state":
            return self._said()
        if path == "/api/v1/inputs" and self.inputs is not None:
            said = copy.deepcopy(self.inputs)
            for part, fields in self.grows.items():
                for field, n in fields.items():
                    self.inputs[part][field] += n
            return said
        return None

    def _handler(self):
        stand = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def log_message(self, *a):
                pass

            def _answer(self, code: int, body) -> None:
                self._raw(code, json.dumps(body).encode())

            def _is_away(self) -> bool:
                stand.away, away = max(0, stand.away - 1), stand.away > 0
                self.close_connection = away
                return away

            def _raw(self, code: int, raw: bytes) -> None:
                self.send_response(code)
                self.send_header("Content-Length", str(len(raw)))
                self.end_headers()
                self.wfile.write(raw)

            def do_GET(self):
                if self._is_away():
                    return None
                if stand.status and self.path == "/api/status":
                    return self._raw(stand.status[0], stand.status[1].encode())
                got = stand._get(self.path)
                self._answer(200 if got is not None else 404, got if got is not None else {"error": {"code": "not_found"}})

            def do_POST(self):
                args = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
                if self._is_away():
                    return None
                name = self.path.rsplit("/", 1)[1]
                stand.during(name)
                stand.clients.add(self.headers["x-client"])
                stand.asked.append((name, args))
                try:
                    stand._command(name, args, self.headers["x-client"])
                except Refused as exc:
                    self._answer(403, {"ok": False, "error": {"code": str(exc), "message": "this client is a tool"}})
                else:
                    dark = name == "program" and any(x["id"] == args["source"] and x["signal"] != "ok" for x in stand.state["sources"])
                    if stand.breaks:
                        return self._answer(stand.breaks, {"ok": False, "error": {"code": "unavailable", "message": "no answer"}})
                    self._answer(200, {"ok": True, "rev": 1, **({"warning": "no_signal"} if dark else {})})

        return Handler
