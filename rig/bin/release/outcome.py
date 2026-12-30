"""dcontroller#436 -- how a command to the stream PC's program ends, the same for its OBS (stream_obs.py) and for streamer
(stream_streamer.py), and whose a recording or a broadcast is that runs there."""
from __future__ import annotations

OURS_S = 20.0  # how far its own time may be from this test's: two starts of the command on a busy machine


class Refused(Exception):
    """Nothing was changed: the reason in plain words."""


class NotDone(Exception):
    """The program is not as asked for: the reason in plain words."""


def ours(does: str, took: float, ran: float) -> None:
    """Raised about what somebody else began: DOES ("OBS records") for TOOK seconds, this test asked for it RAN seconds ago."""
    if abs(took - ran) > OURS_S:
        raise NotDone(f"{does} for {took:.0f} s, not since this test asked for it {ran:.0f} s ago: left on, check who started it")
