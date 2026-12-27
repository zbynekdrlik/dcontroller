"""dcontroller#259 -- the release test as a viewer on YouTube gets it (`--youtube`): the stream PC's OBS sends to restreamer
on the same PC, restreamer to an unlisted broadcast of YouTube's test stream, and the video that YouTube makes of it is
judged against the stream PC's own recording (release/youtube/, camera-box's judge).

restreamer owns the way to YouTube: its session (`/api/v1/av-gate`) makes the broadcast, sends, and ends it. It
answers only on its own PC to whoever has its token, so each request runs there and curl reads the token from its file: it
is in no argument, no line of a report and never on this machine.

What is sent is heard by nobody but YouTube, which listens for other people's music. So nothing but this test's own sound may
be sent: mediabox's sampler on the stream PC says what the program carries, and it is asked before the start and all the
time the stream runs (release/youtube/program_audio_guard.py)."""
from __future__ import annotations

import json
import shlex
from pathlib import Path

from . import box, decode

HERE = Path(__file__).resolve().parent
GUARD = HERE / "youtube" / "program_audio_guard.py"
JUDGE = HERE / "youtube" / "youtube_leg_verdict.py"
NEEDS = HERE / "youtube" / "requirements.txt"
API = "http://127.0.0.1:8910/api/v1/av-gate"
TOKEN = '"$HOME/.config/restreamer/av-gate/api-token"'
CURL_S, GUARD_S = 30, 20
READY_S = 420         # until the broadcast is live
STARTING_S = 60       # restreamer still puts away what a run before it left
PREROLL_S = 600       # live before the recording: YouTube shifts the sound only in the first 8 minutes (camera-box issue 1551)
POLL_S = 5
VIDEO_S = 1800        # until YouTube has made its video
JUDGE_S = 5400        # the video and the recording read picture by picture; four at once (zbynekdrlik/airuleset#1589)
WORKERS = 4
HEAD_S, TAIL_S = 3.0, 2.0  # of a window: the cut, and the end before the next one
SHOWN = 5


def ask_script(method: str, path: str = "/session", body: dict | None = None) -> str:
    """One request to restreamer's session, run on its PC: the answer's JSON, then its code on a line of its own."""
    data = f" --data-binary {shlex.quote(json.dumps(body))}" if body is not None else ""
    return (f'T={TOKEN}; [ -r "$T" ] || {{ echo "restreamer has no token for its test sessions there" >&2; exit 3; }}; '
            "{ printf 'header = \"Authorization: Bearer '; tr -d '\\r\\n' < \"$T\" | sed 's/[\\\\\"]/\\\\&/g'; printf '\"\\n'; } | "
            f"curl -sS --max-time {CURL_S} -K - -X {method} -H 'Content-Type: application/json'{data} "
            f"-w '\\n%{{http_code}}\\n' {shlex.quote(API + path)}")


def answer(out: str) -> tuple:
    """ask_script's output -> (code, the JSON object). Raises box.NoAnswer."""
    text, _, code = out.rstrip().rpartition("\n")
    if not code.isdigit():
        raise box.NoAnswer("it gave no answer that can be read")
    try:
        got = json.loads(text) if text.strip() else {}
    except ValueError:
        got = {}
    return int(code), got if isinstance(got, dict) else {}


def refusal(code: int, got: dict) -> str:
    holder = got.get("holder") if isinstance(got.get("holder"), dict) else {}
    why = [str(x) for x in (got.get("error"), got.get("detail") or got.get("reason")) if x]
    if holder:
        why.append(f"{holder.get('requester') or 'somebody'} has its session {holder.get('session_id')}")
    return f"HTTP {code}" + (f" ({', '.join(why)})" if why else "")


class Session:
    """One session of restreamer; ASK(script) runs it on its PC and gives what it prints."""

    def __init__(self, ask):
        self.ask, self.id, self.who = ask, None, None
        self.unsure = False  # one was asked for, and what came of it was not heard
        self.told = False  # to end

    def start(self, who: str, title: str) -> bool:
        """False = restreamer is still starting itself: to be asked again."""
        self.who, self.unsure = who, True
        code, got = answer(self.ask(ask_script("POST", body={"requester": who, "title": title})))
        self.unsure = code == 201  # any other code is a refusal
        if code == 503 and got.get("error") == "starting_up":
            return False
        if code != 201 or not got.get("session_id"):
            raise box.NoAnswer(f"no broadcast for this test: {refusal(code, got)}")
        self.id, self.unsure = str(got["session_id"]), False
        return True

    def find(self) -> None:
        """The session of a request whose answer was lost, when restreamer holds one of this test."""
        code, got = answer(self.ask(ask_script("GET", "/status")))
        if code != 200 or "holder" not in got:
            raise box.NoAnswer(f"whose session it holds does not read: {refusal(code, got)}")
        holder = got["holder"] if isinstance(got["holder"], dict) else {}
        if holder.get("requester") == self.who:
            self.id = str(holder["session_id"])
        self.unsure = False

    def reached(self, want: str) -> dict | None:
        """The session's status when it is WANT ("ready", "done"), None when it is on its way there."""
        code, got = answer(self.ask(ask_script("GET", f"/session/{self.id}")))
        if code != 200:
            raise box.NoAnswer(f"its session does not read: {refusal(code, got)}")
        state = got.get("state")
        if state == want:
            return got
        if state == "failed" or (want == "ready" and state in ("processing", "done")):
            raise box.NoAnswer(f"the broadcast is {state}: {got.get('reason') or 'no reason given'}")
        return None

    def stop(self) -> str:
        code, got = answer(self.ask(ask_script("POST", f"/session/{self.id}/stop")))
        if code not in (200, 202):
            raise box.NoAnswer(f"the session was not stopped: {refusal(code, got)}")
        return "the broadcast is told to end"


def guard(python: str, stream: str) -> list:
    return [python, str(GUARD), "--url", f"http://{stream}:8891/program-audio.json"]


def windows(schedule: list) -> list:
    """The judge's `name:start:end` of SCHEDULE's windows (cuts.windows), each without its cut."""
    return [f"w{i:02d}-{w['cambox']}:{w['start_ns'] / 1e9 + HEAD_S:.3f}:{w['end_ns'] / 1e9 - TAIL_S:.3f}" for i, w in enumerate(schedule, 1)]


def judge(video: str, recording: Path, began: float, markers: Path, program: Path, schedule: list, sent: tuple, out: Path) -> list:
    """RECORDING began at BEGAN; SENT = when OBS began to send and when it ended. yt-dlp is the newest there is: YouTube
    changes, and an old one gets no video (zbynekdrlik/airuleset#1589)."""
    cmd = [*decode.NICE, "uv", "run", "--no-project", "--refresh-package", "yt-dlp", "--with", "yt-dlp", "--with-requirements", str(NEEDS),
           "python", str(JUDGE), f"--vod={video}", "--recording", f"{recording}@{began:.3f}", "--markers", str(markers),
           "--probe-bin", str(program), "--workers", str(WORKERS), "--out", str(out)]
    for w in windows(schedule):
        cmd += ["--windows", w]
    return [*cmd, "--publish", f"{sent[0]:.3f}", "--unpublish", f"{sent[1]:.3f}"]


def judged(result: dict, count: int) -> tuple:
    """The judge's result for COUNT windows -> (ok, lines). Not measured is a fault, never a pass."""
    try:
        rows, lines = result["windows"], []
        for w in rows:
            jumps, av = w.get("dupskip") or {}, w.get("av") or {}
            sound = w.get("audio") or {}
            said = [f"{jumps.get('dup')} pictures twice, {jumps.get('skip')} missing", f"sound {_count(sound)}",
                    "picture and sound not compared" if av.get("delta_ms") is None else
                    f"picture minus sound {av['delta_ms']:+.0f} ms against the recording"]
            lines.append(f"{w['name']}: {'; '.join(said)}")
        why = [f"FAIL: {r}" for r in result["reasons"]]
        ok = result["overall"] == "PASS" and len(rows) == count and not why
    except (KeyError, TypeError, ValueError) as exc:
        return False, [f"FAIL: YouTube's video: not measured ({type(exc).__name__}: {exc})"]
    if not ok and not why:
        why = [f"FAIL: YouTube's video: not measured: {result['overall']}, {len(rows)} of {count} windows"]
    more = [f"and {len(why) - SHOWN} more"] if len(why) > SHOWN else []
    return ok, why[:SHOWN] + more + lines


def _count(sound: dict) -> str:
    if any(sound.get(k) is None for k in ("lag_jumps", "low_corr", "silent")):
        return "not measured"
    return (f"shifted {sound['lag_jumps']} times, unlike the recording {sound['low_corr']} times, "
            f"silent {sound['silent']} times")
