"""dcontroller#259 -- a JSON answer of a venue's box, read by its name or dialled at its address: the runner
(rig_test.py) and the alarm watch (watch/rig_alarm_watch.py) read the same boxes the same way."""
from __future__ import annotations

import contextlib
import http.client
import json
import socket
import ssl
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
