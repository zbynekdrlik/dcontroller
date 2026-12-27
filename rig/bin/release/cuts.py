"""dcontroller#259 -- vswitcher on the strih as the release test drives it, over its own API (its docs/API.md; it asks
for no login on the rig's network, and its log keeps who sent a command): the code for measuring over the program, the
crew's NDI output the event load watches, the cuts from camera to camera, the recording, and all of it back as found.

A cut of vswitcher moves the program it leaves into the preview (its switcher.rs, `change_to`), so the preview goes back
too. What somebody else cut meanwhile is never cut away: `expects` says what our own cuts left."""
from __future__ import annotations

import http.client
import math

SEGMENT_S = 60
ROUNDS_MIN = 2         # every camera is cut to again after the others: a cold cut each time
RECORDED_MIN_S = 300   # vstack's own shortest recording for a pass (`--min-secs`)
SETTLE_S = 45          # after the first cut: the picture's way to the stream PC settles
LEAD_S = 6             # recorded before the first cut
TAIL_S = 3             # and after the last window
TIMEOUT_S = 5
NOT_READ = (OSError, http.client.HTTPException, ValueError, KeyError, TypeError)


class NotDone(ValueError):
    """vswitcher is not as asked for: why, in plain words."""


def plan(cameras: list) -> list:
    """The cameras in the order they are cut to: rounds over all of them, for RECORDED_MIN_S at least."""
    rounds = max(ROUNDS_MIN, math.ceil(RECORDED_MIN_S / (SEGMENT_S * len(cameras))))
    return list(cameras) * rounds


def windows(cuts: list, end_ns: int) -> list:
    """vstack's `--switch-schedule` from the cuts that were made, [(camera, when)] in their order, and when the last one
    ended: each window has the name of the camera that was cut to, never one of a plan. Raises ValueError for times
    that do not grow."""
    ends = [at for _, at in cuts[1:]] + [end_ns]
    if not cuts or any(end <= at for (_, at), end in zip(cuts, ends)):
        raise ValueError(f"the cuts have no times that grow: {cuts}, {end_ns}")
    return [{"cambox": cam.upper(), "start_ns": at, "end_ns": end} for (cam, at), end in zip(cuts, ends)]


class Vswitcher:
    """One vswitcher through PORTS (rig_test.Ports): what it says, what it is told. Every method raises one of NOT_READ
    when it does not answer, refuses, or answers something else."""

    def __init__(self, ports, url: str, client: str):
        self.ports, self.url, self.client = ports, url, client
        self.found = None        # {"program", "preview", "crew", "code", "over"} before the test
        self.sent = ()           # the program before and after our last cut: one of them is on when nobody else cut
        self.moved = ()          # what our cuts may have moved into the preview; () = nothing
        self.theirs = None       # the preview somebody chose meanwhile, seen before our own cut back moved it
        self.file = None         # the recording's file, once vswitcher named it
        self.lit = []            # what this test has on: "code", "crew"
        self.taken_off = []      # the graphics that lay over the program and are off for this test
        self.asked_record = self.asked_stop = False

    def read(self, what: str):
        return self.ports.http_json(f"{self.url}/{what}", TIMEOUT_S)

    def tell(self, what: str, body: dict) -> None:
        got = self.ports.http_post(f"{self.url}/{what}", body, TIMEOUT_S, self.client)
        if got["ok"] is not True:
            raise NotDone(f"vswitcher refused {what}: {got}")

    def state(self) -> dict:
        """{"program", "preview", "crew" (None: it has no such output), "code", "over" (the graphics that lie over the
        program, one that fades too), "recording", "file", "missed" (pictures of the program not made in time since it
        started)}."""
        s = self.read("state")
        on = s["recording"]
        crew = (s.get("ndi") or {}).get("crew")
        return {"program": s["program"], "preview": s["preview"], "crew": None if crew is None else crew["on"] is True,
                "code": s["measurementCode"] is True,
                "over": sorted(name for name, of in (s.get("cg") or {}).items() if of["state"] != "off"), "recording": on["active"] is True, "file": on.get("file"),
                "missed": (s.get("health") or {}).get("missed")}

    def expects(self, program: str) -> bool:
        return program in self.sent if self.sent else program == self.found["program"]

    def light(self, what: str) -> None:
        """The code for measuring ("code") or the crew's NDI output ("crew") on, when it is not. The code goes off with
        the test also when it was on: only a test that died leaves it there."""
        if self.found[what] is not True or what == "code":
            self.lit.append(what)  # before it is asked for: a stop may land in between
        if self.found[what] is not True:
            self.tell(*_SWITCH[what](True))

    def clear(self) -> None:
        """Every graphic over the program off at once: it covers the test picture."""
        for name in self.found["over"]:
            self.taken_off.append(name)  # before it is asked for: a stop may land in between
            self.tell(f"cg/{name}", {"on": False, "fadeMs": 0})

    def cover(self, name: str) -> None:
        """The graphic NAME over the program again, when nobody put it there meanwhile."""
        if name not in self.state()["over"]:
            self.tell(f"cg/{name}", {"on": True})
            if name not in self.state()["over"]:
                raise NotDone(f"{graphic(name)} is still off")
        self.taken_off.remove(name)

    def cut(self, to: str) -> None:
        """To the source TO. Raises Moved when the program is not what our last cut left."""
        now = self.state()
        if not self.expects(now["program"]):
            raise Moved(now["program"])
        self.sent = (now["program"], to)
        moved = (now["program"],) if to != now["program"] else ()
        self.moved = self.moved + moved  # both, until it says that it cut
        self.tell("program", {"source": to, "kind": "cut"})
        self.sent, self.moved = (to,), moved or self.moved

    def record(self) -> None:
        """Raises NotDone when it records already: that is somebody else's, and it stays."""
        if (now := self.state())["recording"]:
            raise NotDone(f"it records already ({now['file']})")
        self.asked_record = True
        self.tell("recording", {"active": True})

    def records(self, now: dict) -> str | None:
        """Why the recording of this test does not run in the state NOW, None when it does."""
        if not now["recording"]:
            return "it does not record any more"
        if self.file and now["file"] not in (None, self.file):
            return f"it records {now['file']}, not {self.file} of the release test: left on, check who started it"
        return None

    def stop_recording(self) -> str | None:
        """Stops the recording of this test -> why there was none to stop. Another file's is somebody else's."""
        gone = self.records(self.state())
        if gone is None:
            self.asked_stop = True
            self.tell("recording", {"active": False})
            if self.state()["recording"]:
                raise NotDone("it still records")
        self.asked_record = False
        return None if self.asked_stop else gone  # its answer to the first try may have been lost

    def put_back(self, what: str) -> None:
        """What light() turned on, off again."""
        self.tell(*_SWITCH[what](False))
        if self.state()[what]:
            raise NotDone(f"{WORDS[what]} is still on")
        self.lit.remove(what)

    def program_back(self) -> str:
        """The program and the preview as found, in words; somebody else's stay."""
        was, now = self.found, self.state()

        def stays(program: str) -> str:
            return f"somebody cut to '{program}' meanwhile: left there, it stood on '{was['program']}' before the test"
        if not self.expects(now["program"]):
            return stays(now["program"])
        if self.moved and now["preview"] not in (*self.moved, was["preview"]):
            self.theirs = now["preview"]
        if now["program"] != was["program"]:
            try:
                self.cut(was["program"])
            except Moved as exc:  # since the read above
                return stays(exc.args[0])
        if self.moved:
            self.tell("preview", {"source": self.theirs or was["preview"]})
        after = self.state()
        if after["program"] != was["program"]:
            raise NotDone(f"it stands on '{after['program']}'")
        self.sent, self.moved = (), ()
        return f"on '{after['program']}' (preview '{after['preview']}')" + (
            " as before the test" if self.theirs is None else ", the preview somebody chose meanwhile")


class Moved(Exception):
    """Somebody else changed the program: args[0] is where it stands."""


def graphic(*names: str) -> str:
    return " and ".join(f"the graphic '{name}'" for name in names)


WORDS = {"code": "the code for measuring", "crew": "the crew's NDI output"}
_SWITCH = {"code": lambda on: ("measurement-code", {"active": on}), "crew": lambda on: ("ndi/crew", {"on": on})}
