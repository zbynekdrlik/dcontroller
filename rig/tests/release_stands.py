"""dcontroller#259 -- the stand-ins of the release test's tests: PP with a test camera (cam4), as its machines answer.

What the runner sends runs for real as far as it goes: the box-side scripts in a bash with this file's systemctl,
journalctl, date and sleep; stream_obs.py against an OBS whose state is a JSON file, or against a streamer
(`ReleasePorts.has_streamer`); the decode commands with a
recording-verdict that answers in the shape of a real run's verdict (release_verdict.json, trimmed); the judge of the
tones on a real sound of 6 s, whose length alone is told as the recording's (`heard_s`). ssh and scp themselves, vswitcher's
HTTP and ffmpeg are played here. `at` breaks things: a function called before every step of the clock, every command and
every request."""
from __future__ import annotations

import json
import os
import shutil
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from streamer_stand import BESIDE  # noqa: E402
from test_program_audio_tones_1659 import track, write_raw  # noqa: E402
from test_rig_test_259 import STARTED, TOTALS, FakePorts, rt  # noqa: E402

import rig_release as rr  # noqa: E402  (rig/bin, put on the path by test_rig_test_259)
from release import painter  # noqa: E402

VERDICT = Path(__file__).resolve().parent / "release_verdict.json"
STRIH, STREAM, CAMERA = "strih-pp.remote.lan", "stream-pp.remote.lan", "10.76.9.64"
CAMS = ["cam1", "cam4", "cam6", "cam7"]
STEPS = ["mode", "prepare", "lease", "locks", "readiness", "versions", "painter", "set-up", "load", "tones", "cuts", "clean-up",
         "load totals", "vswitcher", "Dante loss", "decode", "picture", "sound", "recording"]
T0_NS = 1_798_300_000_000_000_000  # the machines' clock at the runner's 0
RELEASE = {"strih_login": "rig-strih-login", "box_user": "op", "loss_devices": ["mbc-pp", "foh-pp"], "locks": ["master-live"],
           "av_expected_ms": -46}
FILE = "2026-12-27 09-00-00.mkv"
PHONES = "".join(f"phone={k} pictures=99999 skipped=0 longest_pause_ms=80 reconnects=0\n" for k in range(1, 5))
# what the painter says at a start about its way to the screen (cam2's journal, 28.12.2026)
PAGE_FLIP = "2026-12-28T16:31:27Z  INFO camera_box::probe::presenter: presenter: using DRM/KMS page-flip (/dev/dri/card0)\n"
TORN = ("2026-12-28T22:49:16Z  WARN camera_box::probe::presenter: presenter: DRM/KMS unavailable (open DRM device /dev/dri/card1: "
        "No such file or directory (os error 2)), falling back to fbdev (/dev/fb0)\n")

BOX = {
    "systemctl": '[ "$1 $2" = "is-active cam2-painter" ] || exit 9; cat "$BOX/painter"',
    # the painter's journal, an earlier start first; asked for a pattern (-g) as the real one is
    "journalctl": '''while [ $# -gt 0 ] && [ "$1" != -g ]; do shift; done; [ -n "$2" ] || { echo "no pattern" >&2; exit 9; }
{ cat "$BOX/before"; echo "2026-12-27 frame-probe start: mode=paint run_id=$(cat "$BOX/run_id") fps=60"; cat "$BOX/presenter"; } |
/usr/bin/grep -iP -- "$2"''',
    "date": 'if [ "$1" = +%s%N ]; then echo $(($(cat "$BOX/now_ns") + OFF_NS)); else exec /bin/date "$@"; fi',
    # the time goes on, and so does the painter while a script sleeps: two markers, and its word about the tones
    "sleep": '''ms=$(/usr/bin/awk -v s="$1" 'BEGIN {printf "%d", s * 1000}'); "$BOX/later" $((ms * 1000000))
[ -e "$BOX/silent" ] || printf '9,9,9\\n8,8,8\\n' >> "$BOX/run/rig-qpsk-markers.csv"
q="$BOX/run/rig-pilot-tones"; l="$q.csv"
if [ -e "$q" ]; then grep -q "^on," "$l" || { [ -e "$BOX/no-tones" ] || echo "on,1,0,for $(cat "$q") s" >> "$l"; }
elif grep -q "^on," "$l"; then printf 'underrun,2,48,\\noff,3,0,\\n' >> "$l"; fi''',
    # restreamer's session on the stream PC: the token comes on stdin alone, `session` is what it answers, one line a request
    "curl": '''read -r head; [ "$head" = 'header = "Authorization: Bearer s3cr3t-token"' ] || { echo "no token" >&2; exit 9; }
case "$*" in *s3cr3t*) echo "the token is in the arguments" >&2; exit 9;; esac
echo "$*" >> "$BOX/asked"; n=$(wc -l < "$BOX/asked"); line=$(sed -n "${n}p" "$BOX/session"); [ -n "$line" ] || line=$(tail -n 1 "$BOX/session")
[ "$line" != lost ] || exit 28
echo "${line#* }"; echo "${line%% *}"''',
}
SESSION = ('201 {"session_id": "s-1", "broadcast_id": "b-1"}', '200 {"state": "starting"}', '200 {"state": "ready"}', '202 {}',
           '200 {"state": "processing"}', '200 {"state": "done", "vod_id": "-video1"}')

# this machine beside a box of the venue: its clock, and the ssh that takes its time to log in and for each way
HERE = {
    "date": '[ "$1" = +%s%N ] || exit 9; cat "$BOX/now_ns"',
    "sshpass": '''"$BOX/later" "$LOGIN_NS"; script=${*: -1}
while read -r ask; do "$BOX/later" "$WAY_NS"; echo "$ask" | PATH="$BOX/bin:/usr/bin:/bin" bash -c "$script" || exit; "$BOX/later" "$WAY_NS"; done''',
}
LATER = 'n=$(cat "$BOX/now_ns"); echo $((n + $1)) > "$BOX/now_ns.$$"; mv "$BOX/now_ns.$$" "$BOX/now_ns"'

OBS = '''"""A stand-in for mediabox's obs_phase2.py: the stream PC's OBS in $FAKE_STREAM (JSON)."""
import json
import os

PATH = os.environ["FAKE_STREAM"]
NEVER_PROGRAM_SCENES = frozenset({"PRO"})


def _conn(host, password="", port=None):
    if json.load(open(PATH))["down"]:
        raise ConnectionRefusedError(111, "Connection refused")
    return host


def _rpc(ws, rtype, rdata=None, ignore_err=False, timeout_s=None):
    s = json.load(open(PATH))
    if not rtype.startswith("Get"):
        s["asked"].append([rtype, rdata])
    answer = {}
    if rtype == "GetInputList":
        answer = {"inputs": [{"inputName": n, "inputKind": "camera_box_jxs_source"} for n in s["inputs"]]}
    elif rtype == "GetSourceFilterList":
        drawn = {"filterName": "DistroAV QR Burn (latency probe)", "filterEnabled": s["filter"]}
        answer = {"filters": [drawn] if s["filter"] is not None else []}
    elif rtype == "GetInputSettings":
        answer = {"inputSettings": {"jxs_port": 7100, "genlock_burn": s["burn"]}}
    elif rtype == "SetSourceFilterEnabled":
        s["filter"] = rdata["filterEnabled"]
    elif rtype == "SetInputSettings":
        assert rdata["overlay"] is True, rdata
        s["burn"] = rdata["inputSettings"]["genlock_burn"]
    elif rtype == "GetRecordStatus":
        s["bytes"] += s["grows"] if s["recording"] else 0
        answer = {"outputActive": s["recording"], "outputBytes": s["bytes"], "outputDuration": s["duration_ms"]}
    elif rtype == "GetStreamStatus":
        answer = {"outputActive": s["streaming"], "outputDuration": s["stream_ms"]}
    elif rtype == "GetStreamServiceSettings":
        answer = {"streamServiceType": "rtmp_custom", "streamServiceSettings": {"server": s["server"], "key": "k3y"}}
    elif rtype in ("StartStream", "StopStream"):
        s["streaming"] = rtype == "StartStream"
    elif rtype == "StartRecord":
        s["recording"] = True
    elif rtype == "StopRecord":
        s["recording"] = False
        answer = {"outputPath": s["path"]}
    else:
        raise AssertionError("the release test sent " + rtype)
    json.dump(s, open(PATH, "w"))
    return answer
'''

# vstack's decoder: its two extracts write a part, the merge the verdict of the windows it was given
DECODER = '''#!/usr/bin/env python3
import json, sys
a = sys.argv[1:]
def of(name):
    return a[a.index(name) + 1]
plan = json.load(open(%(plan)r))
open(%(plan)r + ".calls", "a").write(json.dumps(a) + "\\n")
if "--extract-partial" in a:
    side = of("--extract-partial")
    if side in plan["fails"]:
        sys.exit("ffmpeg: moov atom not found")
    json.dump({"box": side, "bytes": len(open(of("--" + side), "rb").read())}, open(of("--out"), "w"))
    sys.exit()
v, windows = json.load(open(%(verdict)r)), json.load(open(of("--switch-schedule")))
v["nodes"]["strih"]["analyzed_secs"] = (windows[-1]["end_ns"] - windows[0]["start_ns"]) / 1e9 + 9
c = v["all_cambox_continuity"]
for key in ("segments", "tear"):
    rows = c[key] if key == "segments" else c[key]["windows"]
    rows[:] = [dict(rows[0], cambox=w["cambox"], **({"start_ns": w["start_ns"], "end_ns": w["end_ns"]} if key == "segments" else {}))
               for w in windows]
av = v["all_cambox_av_sync"]
for w in windows:
    av[w["cambox"].lower()] = dict(av["cam3"])
for path, value in plan["verdict"]:
    at = v
    for key in path[:-1]:
        at = at[key]
    at[path[-1]] = value
json.dump(v, open(of("--json"), "w"))
sys.exit(0 if v["overall_pass"] else 1)
'''


class Vsw:
    """vswitcher's API: its state, and the counters that go on with the clock."""

    def __init__(self, ports):
        self.ports, self.told, self.down = ports, [], False
        self.state = {"program": "moderatori", "preview": "bible", "measurementCode": False, "health": {"missed": 3},
                      "ndi": {"crew": {"name": "interkom", "on": False}}, "recording": {"active": False},
                      "cg": {"presenter": {"state": "off", "fadeMs": 500}, "sp-program": {"state": "off", "fadeMs": 500}}}
        self.faults = {}   # (camera or "sound", counter) -> its count from now on

    def get(self, what):
        if self.down:
            raise OSError("timed out")
        n = int(self.ports.clock * 30)
        if what == "state":
            return json.loads(json.dumps(self.state))
        if what == "cameras":
            return [dict({"camera": c, "way": "jpeg-xs", "received": n, "damaged": 0, "lost": 2, "shown": n, "repeated": 3, "dropped": 1,
                          "surplus": 9, "offClock": 0, "tooLate": 1}, **{k: v for (who, k), v in self.faults.items() if who == c})
                    for c in CAMS]
        assert what == "sound", what
        return dict({"signal": "ok", "packets": n, "lost": 32, "gaps": 2, "underruns": 0},
                    **{k: v for (who, k), v in self.faults.items() if who == "sound"})

    def cut(self, to):
        """What anybody's cut does: the former program goes to the preview."""
        if to != self.state["program"]:
            self.state.update(preview=self.state["program"], program=to)

    def post(self, what, body):
        if self.down:
            raise OSError("timed out")
        self.told.append((what, body))
        if what == "program":
            assert body["kind"] == "cut"
            self.cut(body["source"])
        elif what == "preview":
            self.state["preview"] = body["source"]
        elif what == "measurement-code":
            self.state["measurementCode"] = body["active"]
        elif what == "ndi/crew":
            self.state["ndi"]["crew"]["on"] = body["on"]
        elif what.startswith("cg/"):
            self.state["cg"][what.removeprefix("cg/")]["state"] = "on" if body["on"] else "off"
        elif what == "recording":
            self.state["recording"] = {"active": True, "file": FILE} if body["active"] else {"active": False}
        else:
            raise AssertionError(what)
        return {"ok": True, "rev": 7}


class Sets:
    """The locks of the venue's dcontroller, by docs/work-locks.md."""

    def __init__(self, ports):
        self.ports, self.told, self.down, self.lose_give = ports, [], False, False
        self.sounding = []  # whether the tones were on at each give
        self.program, self.person, self.event_in = {}, {}, None  # by the lock's id; seconds until the next event

    def now(self):
        return self.ports.time_ns() // 10**9

    def press(self, who="sound engineer", lock="master-live"):
        """A person takes the lock at once, whoever has it."""
        self.person[lock] = {"who": who, "reason": "fohmixer tablet", "since": self.now(), "until": None}

    def work(self, who, minutes=30, lock="master-live"):
        self.program[lock] = {"who": who, "reason": "driver 1.0.23", "since": self.now(), "until": self.now() + minutes * 60, "lease": who}

    def get(self):
        if self.down:
            raise OSError("timed out")
        out = []
        for lock, name in (("band-live", "Band Ableton"), ("master-live", "Master Ableton")):
            has = self.program.get(lock)
            has = {k: v for k, v in has.items() if k != "lease"} if has and has["until"] > self.now() else None
            person = self.person.get(lock)
            out.append({"id": lock, "name": name, "machine": "foh", "state": "person" if person else "program" if has else "free",
                        "holder": person or has, "leaving": has if person else None})
        return {"now": self.now(), "next_event": None, "locks": out}

    def post(self, what, body):
        if self.down or (what == "give" and self.lose_give):
            raise OSError("timed out")
        self.told.append((what, body))
        if what == "give":
            self.sounding.append((self.ports.box / "run" / "rig-pilot-tones").exists())
            had = [k for k, v in self.program.items() if v["lease"] == body["lease"]]
            for k in had:
                del self.program[k]
            return {"given": bool(had)}
        assert what == "take" and set(body) == {"locks", "who", "reason", "minutes"} and 1 <= body["minutes"] <= 240, body
        for lock in self.get()["locks"]:
            if lock["id"] in body["locks"] and lock["holder"]:
                raise rt.rig_http.Refusal(409, f"{lock['name']} is held by {lock['holder']['who']}: {lock['holder']['reason']}")
        if self.event_in is not None and self.event_in < body["minutes"] * 60:
            raise rt.rig_http.Refusal(409, f"an event begins in {self.event_in // 60} min")
        until = self.now() + body["minutes"] * 60
        for lock in body["locks"]:
            self.program[lock] = {"who": body["who"], "reason": body["reason"], "since": self.now(), "until": until, "lease": "l-1"}
        return {"lease": "l-1", "until": until}


class ReleasePorts(FakePorts):
    def __init__(self, tmp: Path, monkeypatch, **kw):
        kw.setdefault("start", (0, STARTED.replace("2 phone(s)", "4 phone(s)"), ""))
        kw.setdefault("totals", TOTALS[:TOTALS.index("phones:")] + PHONES + TOTALS[TOTALS.index("shading:"):])
        super().__init__(tmp, **kw)
        self.hub, self.mode, self.room = "2.0.4", "TEST", 100 * 10**9
        self.vsw, self.at, self.said = Vsw(self), lambda what: None, []
        self.sets = Sets(self)
        self.down = set()     # machines that do not answer ssh: "camera", "strih", "stream"
        self.broken_copy = None
        self.box = tmp / "box"
        for d in ("bin", "here", "run", "home/.config/vswitcher", "rec"):
            (self.box / d).mkdir(parents=True)
        for path, text in [*((f"bin/{k}", v) for k, v in BOX.items()), *((f"here/{k}", v) for k, v in HERE.items()), ("later", LATER)]:
            (self.box / path).write_text(f"#!/bin/bash\n{text}\n")
            (self.box / path).chmod(0o755)
        (self.box / "painter").write_text("active\n")
        (self.box / "run_id").write_text("4242")
        (self.box / "before").write_text("")
        (self.box / "presenter").write_text(PAGE_FLIP)
        (self.box / "run" / "rig-qpsk-markers.csv").write_text(
            "# qpsk-params hz=442\nindex,frame_id,emit_ts_ns\n" + "".join(f"{i},{i * 30},{i}\n" for i in range(2000)))
        (self.box / "run" / "rig-pilot-tones.csv").write_text("event,ts_ns,samples,detail\nstart,1,0,\n")
        (self.box / "home" / ".config" / "vswitcher" / "media.env").write_text(f'FOLDER="{self.box}/rec"\nOPTIONS=--x\n')
        (self.box / "rec" / FILE).write_bytes(b"strih" * 1000)
        self.stream_file = self.box / "rec" / "2026-12-27 08-59-58.mp4"
        self.stream_file.write_bytes(b"stream" * 1000)
        self.stream_state = tmp / "stream-obs.json"
        (self.box / "home" / ".config" / "restreamer" / "av-gate").mkdir(parents=True)
        (self.box / "home" / ".config" / "restreamer" / "av-gate" / "api-token").write_text("s3cr3t-token\n")
        self.session(*SESSION)
        self.heard = (0, "program-audio verdict=MEASUREMENT rms=-23.3")  # what the guard of the sent sound says
        self.watched = {"overall": "PASS", "reasons": [], "windows": None}  # the judge of YouTube's video; None = a good one each
        self.streamed_at = None
        self.stream(streaming=False, stream_ms=0, server="rtmp://127.0.0.1:1234/live")
        self.stream(inputs=["JXS PGM src"], filter=True, burn=False, recording=False, grows=9, bytes=0, duration_ms=0,
                    path=str(self.stream_file), down=False, asked=[])
        monkeypatch.setenv("FAKE_STREAM", str(self.stream_state))
        (tmp / "mediabox-helpers" / "scripts" / "obs_phase2.py").write_text(OBS)
        self.plan = tmp / "decoder.json"
        self.decoder()
        program = tmp / "probe-tools" / "recording-verdict"
        program.write_text(DECODER % {"plan": str(self.plan), "verdict": str(VERDICT)})
        program.chmod(0o755)
        (Path(os.environ["RIG_SECRETS_DIR"]) / "rig-strih-login").write_text("stand-in: only looked for\n")
        self.sound, self.heard_s = [track(6.0)] * 2, 489.0
        self.clock_off, self.login_s, self.way_s = 0.0, 1.5, 0.02  # the machines' clock against this one's; ssh's times
        self.losses = {}      # (device, "rx.gaps") -> its count from now on
        self.recorded_at = None
        venues = rt.store.load_venues()
        venues["pp"].update(test_camera="cam4", release=dict(RELEASE))
        monkeypatch.setattr(rt.store, "load_venues", lambda: venues)
        monkeypatch.setattr(rt.rig_links_check, "_get", self.machine)

    # -- what a test sets
    def has_streamer(self, stand):
        """STAND (streamer_stand.py) has the stream PC in its OBS's place, by this file's clock, and no OBS runs there."""
        self.stand = stand
        self.obs_pre = self.obs = self.scene = "real"
        (self.tmp / "mediabox-helpers" / "scripts" / "obs_phase2.py").write_text(BESIDE)
        self.stream_file = self.stream_file.with_suffix(".mkv")
        self.stream_file.write_bytes(b"stream" * 1000)
        stand.file, stand.now_ms = str(self.stream_file), lambda: self.time_ns() // 10**6

    def on_now(self, output):
        """Whether the stream PC's program records ("recording") or streams ("streaming")."""
        if self.stand is None:
            return self.obs_now()[output]
        return self.stand.state[{"streaming": "broadcast"}.get(output, output)]["on"]

    def stream(self, **kw):
        s = json.loads(self.stream_state.read_text()) if self.stream_state.exists() else {}
        self.stream_state.write_text(json.dumps({**s, **kw}))

    def session(self, *answers):
        (self.box / "session").write_text("".join(f"{a}\n" for a in answers))

    def asked(self):
        """What restreamer was asked: [(method, path of the session)]."""
        path = self.box / "asked"
        return [(ln.split("-X ")[1].split()[0], ln.split("/av-gate")[1].removeprefix("/session")) for ln in path.read_text().splitlines()] if path.exists() else []

    def decoder(self, fails=(), verdict=()):
        self.plan.write_text(json.dumps({"fails": list(fails), "verdict": [list(v) for v in verdict]}))

    def decoded(self):
        calls = Path(f"{self.plan}.calls")
        return [json.loads(ln) for ln in calls.read_text().splitlines()] if calls.exists() else []

    def obs_now(self):
        return json.loads(self.stream_state.read_text())

    # -- the outside world
    def machine(self, url, quiet=False):
        """The statuses that versions() reads."""
        host, rest = url.removeprefix("http://").split(":", 1)
        port, path = rest.split("/", 1)
        if self.stand is not None and f"{host}:{port}" == self.stand.at:
            return self.stand._get(f"/{path}")
        of = {"8893": {"services": [{"id": k, "version": v, "active": "active"} for k, v in self.versions(host).items()]},
              "8896": {"capture_frames": 1, "connections": []},
              "8780": {"api/status": {"app": "vswitcher", "state": "on", "version": "1.7.0", "run_id": "x"}, "api/v1/cameras": [],
                       "api/v1/sound": {}}.get(path, {}) if host == STRIH and self.cutter == "vswitcher" else {}}
        return of.get(port, {})

    cutter = "vswitcher"
    stand = None  # the streamer that has the stream PC in its OBS's place

    def versions(self, host):
        return {STRIH: {"dsync": "1.35.29", "intercom-hub": "2.0.4", **({} if self.cutter == "vswitcher" else {"obs": "0.5.1"})},
                STREAM: {"dsync": "1.35.29", **({} if self.stand else {"obs": "0.5.1"})}}.get(host, {"vcapture": "2.4.0", "dsync": "1.35.29"})

    def http_json(self, url, timeout, address=None):
        self.at(url)
        if url.startswith(f"http://{os.environ['RIG_STREAMER_AT']}/"):  # a streamer_stand.py, whoever has the stream PC
            return rt.Ports.http_json(self, url, timeout, address)
        if ":8780/api/v1/" in url:
            assert url.startswith(f"http://{STRIH}:"), url
            return self.vsw.get(url.split("/api/v1/")[1])
        if url.endswith("/api/losses"):
            assert address == "10.76.8.205", "the venue's box, by its address"
            return self.dante()
        if url.endswith("/api/locks"):
            assert address == "10.76.8.205", "the venue's box, by its address"
            return self.sets.get()
        return super().http_json(url, timeout, address)

    def dante(self):
        def node(name):
            n = {"device": name, "age_s": 3, "run_start_unix_ms": 5, "read_unix_ms": int(self.clock * 1000) - 3000,
                 "rx": {"packets": int(self.clock * 1000), "gaps": 1, "lost_frames": 48, "late_packets": 0},
                 "tx": {"packets": 1, "restarts": 0, "send_errors": 0, "silent_samples": 7}, "engine": None,
                 "app": {"missed": 0, "late": 2, "startup_missed": 4}}
            for (who, key), value in self.losses.items():
                if who == name:
                    part, _, count = key.partition(".")
                    if count:
                        n[part][count] = value
                    else:
                        n[part] = value
            return n
        return {"now": 1, "nodes": [node(n) for n in ("mbc-pp", "FOH-pp", "stage-pp") if (n, "gone") not in self.losses]}

    def http_post(self, url, body, timeout, client, address=None):
        self.at(url)
        assert client == "dcontroller rig-test pp-test-1"
        if "/api/locks/" in url:
            assert address == "10.76.8.205", "the venue's box, by its address"
            self.calls.append(("sets", url.split("/api/locks/")[1], body))
            return self.sets.post(url.split("/api/locks/")[1], body)
        self.calls.append(("vsw", url.split("/api/v1/")[1], body))
        return self.vsw.post(url.split("/api/v1/")[1], body)

    def run(self, cmd, env, timeout, abort=None):
        cmd = [str(c) for c in cmd]
        self.at(" ".join(cmd))
        if abort is not None and abort.is_set():
            raise rt.LeaseLost()
        if str(rt.MODE_READ) in cmd:
            self.calls.append(("mode", cmd))
            return rt.Result(0, self.mode + "\n", "") if self.mode else rt.Result(1, "", "no route")
        if "sshpass" in cmd:
            return self.ssh(cmd, timeout)
        if str(rr.STREAM_OBS) in cmd:
            do = cmd[cmd.index(str(rr.STREAM_OBS)) + 1]
            self.calls.append((f"obs-{do}", cmd))
            if do == "stop" and self.recorded_at is not None:  # an OBS says how long; streamer since when
                self.stream(duration_ms=(self.clock - self.recorded_at) * 1000)
            if do == "quiet" and self.streamed_at is not None:
                self.stream(stream_ms=(self.clock - self.streamed_at) * 1000)
            r = rt.Ports.run(self, cmd, env, timeout, abort)
            if do == "record" and self.on_now("recording"):
                self.recorded_at = self.clock
            if do == "send" and self.on_now("streaming"):
                self.streamed_at = self.clock
            if r.rc == 0 and json.loads(r.out)["at"] is not None:  # by this file's clock
                r = rt.Result(0, json.dumps(dict(json.loads(r.out), at=self.time_ns() / 1e9)), r.err)
            return r
        if str(rr.broadcast.GUARD) in cmd:
            assert cmd[-2:] == ["--url", f"http://{STREAM}:8891/program-audio.json"], cmd
            self.calls.append(("guard", cmd))
            return rt.Result(self.heard[0], self.heard[1] + "\n", "")
        if "uv" in cmd:
            return self.viewer(cmd)
        if "ffmpeg" in cmd:
            assert Path(cmd[cmd.index("-i") + 1]).read_bytes().startswith(b"stream")
            write_raw(cmd[-1], self.sound)
            return rt.Result(0, "", "")
        if cmd[:3] == ["nice", "-n", "5"]:
            self.calls.append(("decode", cmd))
            r = rt.Ports.run(self, cmd, env, timeout, abort)
            if str(rr.TONES_JUDGE) in cmd:
                doc = json.loads(r.out)
                assert {c["seconds"] for c in doc["channels"]} == {6.0}, "the judge says how long the sound is"
                return rt.Result(r.rc, json.dumps(dict(doc, channels=[dict(c, seconds=self.heard_s) for c in doc["channels"]])), r.err)
            return r
        return super().run(cmd, env, timeout, abort)

    def viewer(self, cmd):
        """The judge of YouTube's video, by its shape."""
        self.calls.append(("viewer", cmd))
        assert Path(cmd[cmd.index("--recording") + 1].rsplit("@", 1)[0]).read_bytes().startswith(b"stream")
        names = [cmd[i + 1].split(":")[0] for i, c in enumerate(cmd) if c == "--windows"]
        rows = [{"name": n, "dupskip": {"dup": 0, "skip": 0}, "audio": {"lag_jumps": 0, "low_corr": 0, "silent": 0},
                 "av": {"delta_ms": 12.0}} for n in names]
        out = Path(cmd[cmd.index("--out") + 1])
        out.mkdir(parents=True, exist_ok=True)
        result = dict(self.watched, windows=rows if self.watched["windows"] is None else self.watched["windows"])
        (out / "youtube-leg-verdict.json").write_text(json.dumps(result))
        return rt.Result({"PASS": 0, "FAIL": 1}.get(result["overall"], 2), "", "")

    def ssh(self, cmd, timeout):
        i, talks = cmd.index("sshpass"), painter.CLOCK_HERE in cmd
        login = os.path.basename(cmd[cmd.index("--file") + 1])
        assert cmd[cmd.index("--env"):][:3] == ["--env", "SSHPASS", "--"] and ("-n" in cmd) != (talks or cmd[i + 2] == "scp"), cmd
        tool, copy = cmd[i + 2], cmd[i + 2] == "scp"
        account = cmd[-2].split(":")[0] if copy else cmd[-2]
        who = {f"root@{CAMERA}": "camera", f"op@{STRIH}": "strih", f"op@{STREAM}": "stream"}[account]
        assert login == {"camera": "rig-cam-login", "strih": "rig-strih-login", "stream": "rig-cam-login"}[who]
        self.calls.append((f"{tool}-{who}", cmd))
        if who in self.down:
            return rt.Result(255, "", f"ssh: connect to host {account.split('@')[1]} port 22: No route to host\n")
        if copy:
            shutil.copy(cmd[-2].split(":", 1)[1], cmd[-1])
            if self.broken_copy == who:
                Path(cmd[-1]).write_bytes(b"half")
            return rt.Result(0, "", "")
        began = self.time_ns()
        (self.box / "now_ns").write_text(f"{began}\n")
        times = {"OFF_NS": self.clock_off, "LOGIN_NS": self.login_s, "WAY_NS": self.way_s}
        env = {"BOX": str(self.box), "HOME": str(self.box / "home"), "PATH": f"{self.box / ('here' if talks else 'bin')}:/usr/bin:/bin",
               **{k: str(int(v * 1e9)) for k, v in times.items()}}
        r = rt.Ports.run(self, cmd[cmd.index("--") + 1:] if talks else ["bash", "-c", cmd[-1].replace("/run/", f"{self.box}/run/")], env, 30)
        self.clock += (int((self.box / "now_ns").read_text()) - began) / 1e9
        return r

    def sleep(self, secs):
        self.at(self.clock)
        super().sleep(secs)

    def time_ns(self):
        return T0_NS + int(self.clock * 1e9)

    def free_bytes(self, path):
        assert Path(path).is_dir()
        return self.room


def release(ports, tmp, *more):
    """One run as the unit starts it -> (exit code, report)."""
    out = tmp / "report.json"
    rc = rt.main(["--venue", "pp", "--kind", "release", *more, "--out", str(out), "--id", "pp-test-1"], ports=ports)
    return rc, json.loads(out.read_text())


def lines(report, step):
    return next(s["lines"] for s in report["steps"] if s["step"] == step)


def left(ports):
    """What a run left on the rig: {} when everything stands as before it."""
    s, obs, wrong = ports.vsw.state, ports.obs_now(), {}
    found = {"program": (s["program"], "moderatori"), "preview": (s["preview"], "bible"), "code": (s["measurementCode"], False),
             "crew": (s["ndi"]["crew"]["on"], False), "strih records": (s["recording"]["active"], False),
             "stream PC records": (ports.on_now("recording"), False), "stream PC streams": (ports.on_now("streaming"), False), "marker": (obs["burn"], False), "filter": (obs["filter"], True),
             "graphics": ([k for k, c in s["cg"].items() if c["state"] != "off"], []),
             "tones": ((ports.box / "run" / "rig-pilot-tones").exists(), False),
             "sets": ([k for k, v in ports.sets.program.items() if v["lease"] == "l-1"], [])}
    for what, (now, before) in found.items():
        if now != before:
            wrong[what] = now
    return wrong


def evidence():
    root = Path(os.environ["RIG_RELEASE_DIR"])
    return {str(p.relative_to(root)) for p in root.rglob("*")} if root.exists() else set()
