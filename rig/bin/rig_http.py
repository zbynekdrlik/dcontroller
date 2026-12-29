"""dcontroller#259 -- a JSON answer of a venue's box, read by its name or dialled at its address: the runner
(rig_test.py) and the alarm watch (watch/rig_alarm_watch.py) read the same boxes the same way. And a command to one that
takes commands over HTTP (post_json)."""
from __future__ import annotations

import contextlib
import http.client
import json
import socket
import ssl
import urllib.error
import urllib.parse
import urllib.request

MAX_ANSWER = 4 * 1024 * 1024


class _At(http.client.HTTPSConnection):
    """HTTPS to ADDRESS for the URL's host: the SNI, the certificate's check and the Host header stay the name's
    (dev1 resolves a venue box's name to the other venue's box, rig/facts/venues.toml)."""

    def __init__(self, host: str, port: int | None, address: str, timeout: float):
        self._tls = ssl.create_default_context()
        super().__init__(host, port, timeout=timeout, context=self._tls)
        self._address = address

    def connect(self) -> None:
        sock = socket.create_connection((self._address, self.port), self.timeout)
        try:
            self.sock = self._tls.wrap_socket(sock, server_hostname=self.host)
        except BaseException:
            sock.close()
            raise


def get_json(url: str, timeout: float, address: str | None = None):
    """A GET's JSON; with ADDRESS (https only) dialled there, checked as the URL's host."""
    if address is None:
        with urllib.request.urlopen(url, timeout=timeout) as r:
            return json.loads(r.read(MAX_ANSWER))
    u = urllib.parse.urlsplit(url)
    with contextlib.closing(_At(u.hostname, u.port, address, timeout)) as c:
        c.request("GET", (u.path or "/") + (f"?{u.query}" if u.query else ""))
        r = c.getresponse()
        if r.status != 200:
            raise OSError(f"HTTP {r.status}")
        return json.loads(r.read(MAX_ANSWER))


class Answered(OSError):
    """The box answered the command with an error, in its own words."""

    def __init__(self, code: int, words: str):
        super().__init__(f"HTTP {code}: {words}")
        self.code, self.words = code, words


class Refusal(Answered):
    """The box refused the command (4xx): it will not be done. A 5xx says nothing of that: it may still be."""


class _To(urllib.request.HTTPSHandler):
    """HTTPS to ADDRESS for the URL's host, as `_At` does it."""

    def __init__(self, address: str):
        super().__init__()
        self._address = address

    def https_open(self, req):
        return self.do_open(lambda host, timeout, **_: _At(host, None, self._address, timeout), req)


def post_json(url: str, body: dict, timeout: float, client: str, address: str | None = None):
    """A command's JSON answer; CLIENT is who sends it (`x-client`, what vswitcher's log keeps). With ADDRESS (https only)
    dialled there, checked as the URL's host. A refusal is an OSError (`Refusal`) with the box's own words."""
    ask = urllib.request.Request(url, json.dumps(body).encode(), {"Content-Type": "application/json", "x-client": client})
    opener = urllib.request.build_opener(*([_To(address)] if address else []))
    try:
        with opener.open(ask, timeout=timeout) as r:
            return json.loads(r.read(MAX_ANSWER))
    except urllib.error.HTTPError as exc:
        with exc:
            said = exc.read(4096).decode("utf-8", "replace")
        try:
            got = json.loads(said)
            said = got["why"] if "why" in got else got["error"]["message"]
        except (ValueError, KeyError, TypeError):
            pass  # airuleset:script-ok no words of its own: its answer as it is
        raise (Refusal if exc.code < 500 else Answered)(exc.code, str(said).strip()[:200]) from exc


def event_live(read) -> tuple:
    """Restreamer's own status, READ() getting its JSON: -> (is an event live: True, False or None = it does not say,
    why None)."""
    try:
        answer = read()
    except (OSError, http.client.HTTPException, ValueError) as exc:
        return None, f"{type(exc).__name__}: {exc}"
    live = answer.get("event_live") if isinstance(answer, dict) else None
    return (live, "") if isinstance(live, bool) else (None, "its status has no event_live")


def event_busy(live: bool | None, why: str) -> list:
    """What event_live()'s answer has against using the stream PC, in words."""
    if live is False:
        return []
    return ["restreamer on the stream PC: " + ("an event is live" if live else f"whether an event is live: not read ({why})")]
