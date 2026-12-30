"""dcontroller#442 -- a release test that waits only for a set tells the program that holds it: the holder sees its own lock
and not who waits for it (30.12.2026: restreamer's test stood for hours behind a night's work in the master's Ableton).
The message goes to the live session of the holder's project, the way and at the pace of every watch of the rig."""
from __future__ import annotations

import sys
import time
from datetime import datetime, timezone
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "watch"))
import rig_watch_common as common  # noqa: E402

WORTH_S = 600  # a hold that ends sooner is over before a message has helped
STOP_S = 300   # what a holder needs to stop: with less of the wait left it would stop for nothing
AGAIN_S = 600  # after one that no session took


def _at(at: float) -> str:
    return common.local(datetime.fromtimestamp(at, timezone.utc))


class Holders:
    """Who was told of the wait of CALLER's release test at VENUE: once per hold. SEND is rig_watch_common's."""

    def __init__(self, venue: str, caller: str, send=common.send, clock=time.time):
        self.venue, self.caller, self.send, self.clock = venue, caller, send, clock
        self.since = clock()  # when the test was asked for
        self.told: set = set()
        self.tried: dict = {}  # {hold: when no session took the message}

    def tell(self, held: list, left_s: float) -> list:
        """The programs that hold the sets HELD, while the test waits LEFT_S seconds more -> the lines for the log. A person
        comes first and is asked by nobody, an event ends by the plan."""
        lines, now = [], self.clock()
        for lock in held if left_s >= STOP_S else []:
            of = lock["holder"] or {}
            who, until = of.get("who"), of.get("until")
            if lock["state"] != "program" or not isinstance(who, str) or not isinstance(until, int) or until - now < WORTH_S:
                continue
            hold = (lock["id"], who, str(of.get("since")))
            if hold in self.told or now - self.tried.get(hold, now - AGAIN_S) < AGAIN_S:
                continue
            to = common.project_of({"repo": who})
            try:
                why = self.send(to, self.words(lock, now + left_s), over=True)
            except OSError as exc:
                why = f"{type(exc).__name__}: {exc}"
            if why:
                self.tried[hold] = now
                lines.append(f"{to} was not told that the test waits for {lock['name']}: {why}")
            else:
                self.told.add(hold)
                lines.append(f"{to} was told that the test waits for {lock['name']}")
        return lines

    def words(self, lock: dict, end: float) -> str:
        of = lock["holder"]
        return (f"The release test of {self.venue.upper()} for {self.caller}, asked for at {_at(self.since)}, now waits only for "
                f"{lock['name']} (`{lock['id']}`), which you hold until {_at(of['until'])} (\"{common.plain(of.get('reason'))}\"). "
                "Times are local.\n"
                f"Please bring your work there to a safe point and give the lock back before {_at(end)}: then the wait ends and "
                "nothing is measured. The test starts by itself within a minute and gives the lock back once its tones are off, as a "
                "rule after 15 to 40 minutes; take it again then, not at once. If you cannot stop, go on: the test is asked for "
                "again later. No answer is needed.\n"
                "The rules: https://github.com/zbynekdrlik/dcontroller/blob/main/docs/work-locks.md")
