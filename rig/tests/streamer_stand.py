"""dcontroller#434 -- a stand-in for streamer on the stream PC: its API's state, commands and what it refuses a tool, as
its simulator 0.3.0 answers (zbynekdrlik/streamer, docs/API.md), on a loopback port of its own; and the OBS beside it, as
far as it is asked whether it is on. `during` is called before every command and may change the state: somebody else's
hands."""
from __future__ import annotations

import copy
import http.server
import json
import threading

ON = {"broadcast": {"on": True, "state": "live"}, "recording": {"on": True, "state": "writing"}}
OFF = {"on": False, "state": "off"}
INPUTS = {"sinceMs": 1798560000000,
          "picture": {"from": "strih-pp", "way": "jpeg-xs", "signal": "ok", "received": 1000, "damaged": 0, "lost": 0,
                      "repeated": 0, "dropped": 0, "latencyMs": 180, "resendHoldMs": 163, "asked": 0, "recovered": 0,
                      "tooLate": 0},
          "sound": {"signal": "ok", "delayMs": 364, "packets": 10000, "lost": 0, "gaps": 0, "underruns": 0}}


class Refused(Exception):
    pass


class Stand:
    def __init__(self, program: str = "post", preview: str = "pro", obs: str = "off", state: str = "on", **more):
        self.state = dict({"api": 1, "version": "0.3.0", "program": program, "preview": preview,
                           "transition": {"active": False, "kind": "cut", "durationMs": 0},
                           "sources": [{"id": i, "name": i.upper(), "signal": "ok"} for i in ("pre", "pro", "post", "test")],
                           "broadcast": dict(OFF), "recording": dict(OFF)}, **more)
        self.on, self.obs = state, obs
        self.inputs, self.grows = copy.deepcopy(INPUTS), {}  # GROWS: what each read of the counts adds {part: {field: n}}
        self.starts = {"broadcast": "live", "recording": "writing"}  # what an output is once it was asked for
        self.asked, self.clients, self.during = [], set(), lambda name: None
        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), self._handler())
        self.at = f"127.0.0.1:{self.server.server_address[1]}"
        self.obs_server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), self._handler(obs=True))
        self.obs_at = f"127.0.0.1:{self.obs_server.server_address[1]}"
        for server in (self.server, self.obs_server):
            threading.Thread(target=server.serve_forever, daemon=True).start()

    def close(self) -> None:
        for server in (self.server, self.obs_server):
            server.shutdown()
            server.server_close()

    def busy(self) -> bool:
        return any(self.state[k]["state"] != "off" or self.state[k]["on"] for k in ("broadcast", "recording"))

    def _command(self, name: str, args: dict) -> None:
        """Its rules for a tool."""
        s = self.state
        if name in ("broadcast", "recording"):
            if s["program"] != "test":
                raise Refused("people_only")
            s[name] = {"on": True, "state": self.starts[name]} if args["on"] else dict(OFF)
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
            return {"app": "streamer", "version": "0.3.0", "run_id": "r1", "contract": 2, "state": self.on}
        if path == "/api/v1/state":
            return self.state
        if path == "/api/v1/inputs" and self.inputs is not None:
            said = copy.deepcopy(self.inputs)
            for part, fields in self.grows.items():
                for field, n in fields.items():
                    self.inputs[part][field] += n
            return said
        return None

    def _handler(self, obs: bool = False):
        stand = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def log_message(self, *a):
                pass

            def _answer(self, code: int, body) -> None:
                raw = json.dumps(body).encode()
                self.send_response(code)
                self.send_header("Content-Length", str(len(raw)))
                self.end_headers()
                self.wfile.write(raw)

            def do_GET(self):
                got = {"app": "obs", "state": stand.obs} if obs else stand._get(self.path)
                self._answer(200 if got is not None else 404, got if got is not None else {"error": {"code": "not_found"}})

            def do_POST(self):
                args = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
                name = self.path.rsplit("/", 1)[1]
                stand.during(name)
                stand.clients.add(self.headers["x-client"])
                stand.asked.append((name, args))
                try:
                    stand._command(name, args)
                except Refused as exc:
                    self._answer(403, {"ok": False, "error": {"code": str(exc), "message": "this client is a tool"}})
                else:
                    self._answer(200, {"ok": True, "rev": 1})

        return Handler
