"""dcontroller#442 -- the program that holds a set a release test waits for is told of it, once per hold."""
from __future__ import annotations

import json
import pathlib
import sys
import time

import pytest

ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path[:0] = [str(ROOT / "rig" / "bin")]
import rig_test_ask as ask  # noqa: E402
from release import ask_holder  # noqa: E402

NOW = 1798606245  # 30.12.2026 05:50:45 CET, when restreamer's test began to wait


def lock(state="program", who="fohmixer/fohmixer", since=1798597803, left=5400, now=NOW, **of):
    return {"id": "master-live", "name": "Master Ableton", "machine": "foh-snv", "state": state, "leaving": None,
            "holder": {"who": who, "reason": "night trial (#359)", "since": since, "until": now + left, **of}}


class Told:
    """Holders with a clock of the test's and a peer channel that answers with ANSWERS, then always takes the message."""

    def __init__(self, *answers):
        self.t, self.sent, self.answers = NOW, [], list(answers)
        self.holders = ask_holder.Holders("snv", "restreamer@1.1.0", self.send, lambda: self.t)

    def send(self, to, text, over=False):
        assert over is True, "the last try of the pace is an alarm's"
        self.sent.append((to, text))
        answer = self.answers.pop(0) if self.answers else ""
        if isinstance(answer, Exception):
            raise answer
        return answer

    def tell(self, *held, left_s=7200.0):
        return self.holders.tell(list(held), left_s)


def test_the_holder_reads_who_waits_until_when_and_what_to_do():
    w = Told()
    w.t += 4600
    assert w.tell(lock(now=w.t), left_s=2600) == ["fohmixer was told that the test waits for Master Ableton"]
    [(to, text)] = w.sent
    assert to == "fohmixer"
    assert not text.startswith("Automatic"), "peer_channel.py puts that sentence before each report of a program"
    for words in ("SNV", "restreamer@1.1.0", "asked for at 30.12. 05:50", "Times are local", "Master Ableton (`master-live`)", "until 30.12. 08:37",
                  "night trial (#359)", "before 30.12. 07:50"):
        assert words in text, words


def test_one_hold_is_told_once_and_the_next_one_again():
    w = Told()
    for _ in range(5):
        w.tell(lock())
        w.t += ask.POLL_S
    assert len(w.sent) == 1
    w.tell(lock(since=w.t, now=w.t))
    assert len(w.sent) == 2, "given back and taken again: the holder did not see that somebody waits"


@pytest.mark.parametrize("held", [
    lock(state="person", who="sound engineer", until=None), lock(state="event", who="Thursday service"),
    lock(state="event", who="Thursday service", until=None), lock(left=ask_holder.WORTH_S - 1),
    lock(until=None), lock(who=["fohmixer"]), dict(lock(), holder=None)],
    ids=["a person", "an event", "a production past its event", "nearly over", "no end", "no name", "no holder"])
def test_whom_a_message_would_not_help_gets_none(held):
    w = Told()
    assert w.tell(held) == [] and w.sent == []


def test_nobody_is_asked_to_stop_for_a_wait_that_ends():
    w = Told()
    assert w.tell(lock(), left_s=ask_holder.STOP_S - 1) == [] and w.sent == []
    w.tell(lock(), left_s=ask_holder.STOP_S)
    assert len(w.sent) == 1


@pytest.mark.parametrize("fault", ["no live session", OSError(28, "No space left on device")], ids=["no session", "no pace"])
def test_a_message_nobody_took_is_a_line_and_is_tried_again_later(fault):
    w = Told(fault)
    [line] = w.tell(lock())
    assert line.startswith("fohmixer was not told") and str(getattr(fault, "strerror", fault)) in line
    w.t += ask_holder.AGAIN_S - 1
    assert w.tell(lock()) == [] and len(w.sent) == 1
    w.t += 1
    assert w.tell(lock()) == ["fohmixer was told that the test waits for Master Ableton"]
    w.t += ask_holder.AGAIN_S
    assert w.tell(lock()) == [] and len(w.sent) == 2


def test_the_holders_words_go_in_as_one_short_line():
    w = Told()
    w.tell(lock(reason="a\nb\x1b[31m" + "x" * 900))
    assert "a b [31m" in w.sent[0][1] and len(w.sent[0][1]) < 1600


def test_a_project_is_asked_by_the_name_it_has_now():
    w = Told()
    w.tell(lock(who="zbynekdrlik/camera-box"))
    assert w.sent[0][0] == "mediabox"


def test_the_command_reaches_the_holders_session(tmp_path, monkeypatch):
    """`rig-test-ask` itself: a program's hold as the venue's dcontroller says it, to what peer_channel.py is given."""
    sent = tmp_path / "sent.json"
    peer = tmp_path / "peer_channel.py"
    peer.write_text(f"import json, sys\njson.dump([sys.argv[1:], sys.stdin.read()], open({str(sent)!r}, 'w'))\n")
    monkeypatch.setenv("RIG_PEER_CHANNEL", str(peer))
    now = int(time.time())
    answers = {"/api/locks": {"now": now, "next_event": None, "locks": [lock(now=now)]},
               "/api/events": {"now": now, "stop": False, "running": None, "next": None}}
    monkeypatch.setattr(ask.rig_http, "get_json", lambda url, *a: answers["/api/" + url.rsplit("/", 1)[1]])
    monkeypatch.setattr(ask.RigServer, "listing", lambda self: {"runs": [], "running": [], "leases": {}})
    clock = [0.0]
    real = ask.ask
    monkeypatch.setattr(ask, "ask", lambda *a, **kw: real(*a, **kw, now=lambda: clock[0],
                                                          sleep=lambda s: clock.__setitem__(0, clock[0] + s)))
    assert ask.cli(["--venue", "snv", "--caller", "restreamer@1.1.0", "--wait-min", "10", "--out", str(tmp_path / "out"),
                    "--readiness-url", "https://dcontroller.example/api/readiness"]) == 2
    args, text = json.loads(sent.read_text())
    assert args == ["send", "--project", "dcontroller", "--to", "fohmixer"]
    assert "restreamer@1.1.0" in text and "Master Ableton (`master-live`)" in text
