#!/usr/bin/env python3
"""dcontroller#259 -- the release test of a venue (`rig-test --kind release`): the painter's test picture and its marker go
through every camera, the strih and the stream PC, both of them record, and every picture and every sample of the sound is
judged from the recordings. It stands on the rig test (rig_test.py: the lease, readiness, TEST or EVENT, the event's load,
the scene on the stream PC, the clean-up, the report) and adds the parts of release/. With `--youtube` it goes to
YouTube's test stream as well, and what a viewer gets there is judged too (release/broadcast.py).

Its steps, each one entry of the report; `*` = the run goes on after a fault, which fails it all the same:
  mode          as the test reads it, and TEST it has to be: only then does the test camera paint. EVENT, or not read = error
  prepare       as the test, and what decodes here: vstack's recording-verdict, ffmpeg, numpy, room on the disk
  lease         the venue's, until everything is put back: the decoding needs no rig
  locks         where the venue has them (`locks`): the sets the tones go through, taken at the venue's dcontroller for as long
                as the lease (docs/work-locks.md), for work in one breaks the sound. Somebody's already = error at once, the rig
                goes back. From the set-up on they are read every 5 s: taken by a person or an event ends the test
  readiness *   as the test, but what is not ready is only said (between events the stage TVs are off, the test camera has no
                control); reads that did not agree are the fault here. A camera that is not ready ends the run, its pictures
                would prove nothing
  versions *    of every service, as the machines say them, for the caller to compare; vswitcher has to cut on the strih
  painter       the painter runs, plays its marker, says its run id, and its clock is this machine's
  set-up        the stream PC free (as before the test's load), its test scene on; its OBS puts its marker over the program
                (where streamer has the PC, its TEST has the marker, dcontroller#436),
                vswitcher its code for measuring, the crew's NDI output is on, the first camera is on program; 45 s
  load          the event's, with 4 phones at least
  YouTube       with --youtube: nothing but this test's sound is in the program, restreamer's session, OBS streams, the
                broadcast is live, and 10 minutes of it before anything is recorded. Another sound ends the test at once.
                After the load, whose start is one command of minutes: nothing would ask for the sound meanwhile
  tones *       two quiet tones under the marker, only while the test records (owner, 23.12.2026)
  cuts          the stream PC free again; both record; every camera is cut to for 60 s, in 2 rounds or
                more and 300 s at least. An event that goes live, or somebody else's cut, ends it
  clean-up      always, also after a stop, a lost lease or a dead step: the code, the stream to YouTube, the marker, the recordings and the tones off,
                the sets, the scene, the load, the crew's output, the strih's program and preview as found, the lease. A program that
                somebody else cut to stays, and is said
  load totals   as the test
  vswitcher *   no count of a damaged, lost or late picture or of lost sound rose while it recorded
  Dante loss *  nor a count of lost sound of the venue's Dante devices (`loss_devices`), read from its dcontroller
  decode        both recordings copied here, paced, and decoded at the lowest priority; no room = error
  picture *     vstack's gates (release/judge.py)
  sound *       the tones in the stream PC's recording: no sample lost
  video *       with --youtube: YouTube's video against the stream PC's recording, picture by picture and its sound

The verdict is the test's: pass; fail = the rig; error = it could not be judged. What was decoded goes with a passed run,
of the others the newest 3 stay (release/decode.py), each named in its report (`evidence`)."""
from __future__ import annotations

import contextlib
import hashlib
import json
import math
import os
import subprocess
import sys
import threading
import urllib.parse
from concurrent.futures import ThreadPoolExecutor, as_completed
from pathlib import Path

HERE = Path(os.path.realpath(__file__)).parent
sys.path.insert(0, str(HERE))
import rig_links_check  # noqa: E402
import rig_test as rt  # noqa: E402
import rig_test_store as store  # noqa: E402
import streamer  # noqa: E402
import vswitcher  # noqa: E402
from release import box, broadcast, cuts, decode, judge, live_lock, painter, stream_obs, tones  # noqa: E402

STREAM_OBS = HERE / "release" / "stream_obs.py"
TONES_JUDGE = HERE / "release" / "program_audio_tones.py"
STRIH = "the strih's vswitcher"
PHONES = 4                # as the release test at camera-box had them
SSH_S = 40                # one command on a machine
START_S = 20              # stream_obs.py's own start and end beside its deadline
AGAIN_S = 3               # before what the clean-up could not do is tried again
LOSSES_WAIT_S = 45        # until the Dante devices' counts hold all of the recording
FACTS_S, COPY_S = 300, 900      # a recording's hash read on its machine; its copy (1.3 GB at 200 Mb/s: a minute)
AWAY_S = 60               # the recording taken off the stream PC: a login and one file
DECODE_S, SOUND_S, MERGE_S = 3600, 600, 900  # both recordings at once: 28 minutes on this busy machine (26.12.2026)
# what this test puts back beside rig_test's own, each part past its limit: vswitcher's four parts of at most 3, 2, 2 and 5
# calls, three times each; the tones, the stream PC's recording and its marker, twice each
OWN_CLEANUP_S = (3 * 12 * cuts.TIMEOUT_S + 8 * AGAIN_S + 4 * (SSH_S + rt.KILL_S) + 5 * AGAIN_S
                 + sum(2 * (stream_obs.DEADLINE_S[do] + START_S + rt.KILL_S) for do in ("stop", "unburn", "quiet"))
                 + 3 * rt.READ_TIMEOUT_S + 2 * (SSH_S + rt.KILL_S)  # is an event live; whose session restreamer holds
                 + 2 * live_lock.WRITE_S + AGAIN_S)  # the sets
STOP_S = rt.STOP_S + int(OWN_CLEANUP_S)  # the unit's stop timeout (rig_test_routes.RELEASE_STOP_GRACE_S)
# versions, painter, set-up, tones and what stands around the cuts, each past its limit
WORK_S = 1300
DECODING_S = 2 * (FACTS_S + COPY_S + SOUND_S + 3 * rt.KILL_S) + DECODE_S + MERGE_S + 2 * rt.KILL_S
# until the broadcast is live and long enough so; its video made by YouTube and judged
ON_AIR_S = broadcast.STARTING_S + broadcast.READY_S + broadcast.PREROLL_S + 3 * (SSH_S + rt.KILL_S)
VIDEO_S = broadcast.VIDEO_S + SSH_S + broadcast.JUDGE_S + 2 * rt.KILL_S
NOT_DONE = (*cuts.NOT_READ, box.NoAnswer)


def recorded_s(cameras: int) -> int:
    return len(cuts.plan([None] * cameras)) * cuts.SEGMENT_S


def hold_s(cameras: int, youtube: bool = False) -> int:
    """The lease's declared hold: every step's own limit after the acquire."""
    return recorded_s(cameras) + rt.HOLD_EXTRA_S + WORK_S + int(OWN_CLEANUP_S) + (ON_AIR_S if youtube else 0)


MAX_S = hold_s(7, True) + DECODING_S + VIDEO_S  # the whole run at its longest, with every camera there is


class RigRelease(rt.RigTest):
    """One release test."""

    kind = "release"
    tools = (*rt.TOOLS, "ffmpeg", "ffprobe", "nice")

    def __init__(self, *args, **kw):
        super().__init__(*args, **kw)
        self.dir = decode.root() / self.id
        self.held = contextlib.ExitStack()  # the lock on `dir`
        self.painter_id = None     # the painter's run id, in its codes
        self.strih = None          # vswitcher, from the first thing changed on it on
        self.marker = self.asked = ""  # stream_obs.py's files, named before it runs: what was found; OBS asked to record
        self.tones_since = None    # the length of the painter's tones log when they were asked for; None = not asked
        self.recording_since = None  # when the stream PC's OBS was asked to record; None = not, or stopped
        self.asked_at = 0.0        # when the rig was last asked whether it is still this test's
        self.sets, self.sets_at = None, 0.0  # live_lock.Sets while they are this test's; when they were last read
        self.made = []             # the cuts that were made: (camera, when, this machine's clock in ns)
        self.ended_ns = 0          # the end of the last window
        self.window = (0.0, 0.0)   # the recording's start and end, by time_ns in seconds
        self.losses, self.counts = [], {}
        self.files = {}            # {"strih": the file's name, "stream": its path}
        self.judged_file = None    # decode.facts of the stream PC's recording, when the copies were made
        self.youtube = False       # asked for with --youtube
        self.began = 0.0           # when the stream PC's recording began
        self.session = None        # restreamer's, from the moment it is asked for until it is told to end
        self.sending, self.sent_since = "", None  # stream_obs.py's file; when OBS was asked to stream, None = not, or ended
        self.sent = [0.0, 0.0]     # when its stream began and ended

    # -- before the rig ------------------------------------------------------------------------------------
    def prepare(self) -> rt.Step:
        step = super().prepare()
        if self.boxes is None:
            return step
        wrong, login = [], self.facts["release"]["strih_login"]
        program = self.probe / "recording-verdict"
        for path, what in ((program, "recording-verdict in the probe tools"),
                           (Path(rt._secret_file(login)), f"the login {login} in this account's secret store")):
            if not self.ports.is_file(str(path)):
                wrong.append(f"missing: {what} ({path})")
        if self.youtube and not self.ports.which("uv"):
            wrong.append("missing: uv, which fetches YouTube's video and runs its judge")
        if not self.ports.python_has("numpy"):
            wrong.append("missing: the Python module numpy, which judges the recorded sound")
        try:
            self.dir.mkdir(parents=True, exist_ok=True)
            self.held.enter_context(store.runner_lock(str(self.dir)))
        except (OSError, store.StoreError) as exc:
            wrong.append(f"{self.dir} cannot be used: {exc}")
        else:
            wrong += filter(None, [self._no_room([decode.EXPECTED_B] * 2)])
        return rt.Step("prepare", step.ok and not wrong, step.lines + wrong)

    def _no_room(self, sizes: list) -> str | None:
        return decode.no_room(sizes, recorded_s(len(self._filmed())), self.ports.free_bytes(str(self.dir)))

    def _mode_faults(self) -> list:
        if self.test_camera is None:
            return ["the release test needs the painter's test picture, which the test camera paints only in TEST: nothing is done"]
        return super()._mode_faults()

    # -- one thing done on a machine -------------------------------------------------------------------------
    def _run(self, cmd: list, timeout: float, end: threading.Event | None = None) -> rt.Result:
        """CMD; a lost lease ends it, but not what the clean-up does, nor what needs no rig any more (END does)."""
        return self.ports.run(cmd, dict(os.environ, RIG_MEDIABOX_SCRIPTS=str(self.scripts)), timeout,
                              abort=self.abort if self.is_back is None else end)

    def _camera(self, script: str) -> str:
        """SCRIPT's answer on the test camera."""
        return box.ask(self._run, box.on(*self._painters_box(), script), SSH_S)

    def _painters_box(self) -> tuple:
        """-> (the login of the test camera, its account)."""
        return self._login(self.facts["cam_login"], "SSHPASS"), f"root@{self._host(self.test_camera)}"

    def _recorder(self, side: str) -> tuple:
        """-> (the login of the strih or the stream PC, its account)."""
        of = self.facts["release"]
        login = of["strih_login"] if side == "strih" else self.facts["stream_login"]
        return self._login(login, "SSHPASS"), f"{of['box_user']}@{self.boxes[side]}"

    def _stream(self, do: str, *args) -> dict:
        """stream_obs.py DO -> its answer; raises box.NoAnswer with its words when it is not done."""
        cmd = [sys.executable, str(STREAM_OBS), do, "--venue", self.venue, "--of", self.stream_app, *args]
        limit = stream_obs.DEADLINE_S[do] + START_S
        try:
            r = self._run(cmd, limit)
        except subprocess.TimeoutExpired as exc:
            raise box.NoAnswer(f"no answer in {limit:g} s") from exc
        found = stream_obs.parse(r.out) if r.rc in (0, 1) else None
        if found is None:
            raise box.NoAnswer((rt._tail(r.err) or [f"rc {r.rc}"])[-1])
        if r.rc:
            raise box.NoAnswer(found["said"])
        return found

    def _again(self, do, times: int = 3):
        """DO(), tried again when a machine did not do it."""
        for left in reversed(range(times)):
            try:
                return do()
            except NOT_DONE:
                if not left:
                    raise
                self.ports.sleep(AGAIN_S)

    @contextlib.contextmanager
    def _step(self, name: str, of: str):
        """What a machine (OF) does not do ends the step NAME, and with it the run: it could not judge."""
        try:
            yield
        except cuts.Moved as exc:
            self.need(rt.Step(name, False, [f"somebody cut the strih to '{exc.args[0]}': the test ends, that stays"]), error=True)
        except NOT_DONE as exc:
            self.need(rt.Step(name, False, [f"{of}: {_why(exc)}"]), error=True)

    # -- the steps on the rig --------------------------------------------------------------------------------
    def _take_sets(self) -> None:
        """Before anything is changed at the rig: a refusal costs nobody anything there."""
        names = self.facts["release"]["locks"]
        if not names:
            return
        self.sets = live_lock.Sets(self.ports, self.url, self.address, names, rt.REPO,
                                   f"release test {self.id}: its tones go through this set", f"dcontroller rig-test {self.id}",
                                   self.dir / live_lock.KEPT)
        minutes = math.ceil(hold_s(len(self._filmed()), self.youtube) / 60)
        try:
            with rt._shielded():  # a stop waits for the answer: without its lease nobody could give them back
                until = self.sets.take(minutes)
        except live_lock.Held as exc:
            self.need(rt.Step("locks", False, [store.set_held_line(str(exc))]), error=True)
        except live_lock.NOT_READ as exc:
            still = "" if self.sets.lease else self.sets.unanswered()
            self.need(rt.Step("locks", False, [f"{', '.join(names)}: not taken for this test: {_why(exc)}"] + (
                [f"held for it until {still} all the same: the answer that gives them back was lost"] if still else [])), error=True)
        self.add(rt.Step("locks", True, [f"{', '.join(names)} taken, held until {until}"]))

    def _sets_ours(self, step: str) -> None:
        """Somebody else's hand in a set breaks the sound for a moment: nothing is measured then, neither a pass nor a fault."""
        if self.sets is None or not self.sets.lease:
            return
        self.sets_at = self.ports.monotonic()
        while True:
            try:
                gone = self.sets.lost()
                break
            except live_lock.NOT_READ as exc:
                if self.ports.monotonic() - self.sets_at >= live_lock.SILENT_S:
                    self.need(rt.Step(step, False, [f"whose the sets are was not read for {live_lock.SILENT_S} s, so the sound is "
                                                    f"not measured: {_why(exc)}"]), error=True)
            if self.abort.is_set():
                raise rt.LeaseLost()
            self.ports.sleep(1.0)
        if gone:
            self.need(rt.Step(step, False, [f"{gone}: its sound may break, so it is not measured and the test ends"]), error=True)

    def _versions(self) -> None:
        snap = rig_links_check.snapshot(self.boxes, None)
        app = rig_links_check.cuts(snap["strih"])
        ok, lines = judge.versions(snap, self.boxes["cameras"], app, rig_links_check.cuts(snap["stream"]))
        if app != vswitcher.APP:
            no = f"FAIL: strih: {vswitcher.APP} does not say that it cuts there; this test cuts and records with it"
            self.need(rt.Step("versions", False, lines + [no]), error=True)
        self._go_on(rt.Step("versions", ok, lines))

    def _go_on(self, step: rt.Step) -> None:
        """A step whose fault fails the run at its end."""
        self.add(step)
        if not step.ok:
            self.unready += (step.step,)

    def _painter(self) -> None:
        cam = self.test_camera
        with self._step("painter", cam):
            out = self._camera(painter.PROBE)
            clock = box.ask(self._run, box.talk(*self._painters_box(), painter.CLOCK_HERE, painter.CLOCK_THERE), SSH_S)
        self.painter_id, faults, facts = painter.proved(out, painter.clock_within(clock))
        self.need(rt.Step("painter", not faults, [f"{cam}: {x}" for x in faults + facts]), error=True)

    def _set_up(self) -> None:
        self._free("set-up")
        strih = cuts.Vswitcher(self.ports, f"http://{self.boxes['strih']}:{vswitcher.PORT}/api/v1", f"dcontroller rig-test {self.id}")
        with self._step("set-up", STRIH):
            was = strih.found = strih.state()
        if was["recording"]:
            self.need(rt.Step("set-up", False, [f"{STRIH} records already ({was['file']}): nothing is changed"]), error=True)
        scene, step = self._take_scene("set-up")
        if step is None and self._event_live()[0] is True:  # the take may wait for a transition
            step = rt.Step("set-up", False, [f"{rt.RESTREAMER} has an event live: the set-up ends"])
        if step is not None:
            self.need(step, error=True)
        self.strih = strih
        self.marker = os.path.join(self.work, "stream-marker.json")
        with self._step("set-up", self.obs_name):
            said = self._stream("burn", "--state", self.marker)["said"]
        with self._step("set-up", STRIH):
            for what in cuts.WORDS:
                strih.light(what)
            strih.clear()
            strih.cut(self._filmed()[0])
        self._wait(cuts.SETTLE_S, "set-up")
        self.add(rt.Step("set-up", True, scene + [
            f"{self.obs_name}: {said}", f"{STRIH}: {' and '.join(cuts.WORDS.values())} on, '{self._filmed()[0]}' on program",
            f"found: program '{was['program']}', preview '{was['preview']}'" + "".join(
                f", {word} {'on' if was[what] else 'off'}" for what, word in cuts.WORDS.items()) + (
                f", over the program: {cuts.graphic(*was['over'])}, off for the test" if was["over"] else "")]))

    def _free(self, step: str, what: str = "") -> list:
        """The stream PC serves no event, else the step ends here -> what is to be said."""
        busy, notes = self._stream_pc_free(step, what)
        if busy is not None:
            self.need(busy, error=True)
        return notes

    # -- to YouTube --------------------------------------------------------------------------------------------
    def _restreamer(self, script: str) -> str:
        """SCRIPT's answer on the stream PC, where restreamer's session answers."""
        return box.ask(self._run, box.on(*self._recorder("stream"), script), SSH_S)

    def _on_air(self) -> None:
        """The program goes to YouTube's test stream, and has done so for a while before anything is recorded."""
        notes = self._free("YouTube", "broadcast")
        self._alone("YouTube")
        self.session = broadcast.Session(self._restreamer)
        with self._step("YouTube", rt.RESTREAMER):
            until = self.ports.monotonic() + broadcast.STARTING_S
            while not self.session.start(f"dcontroller rig-test {self.id}", f"dcontroller release test {self.id}"):
                if self.ports.monotonic() >= until:
                    raise box.NoAnswer(f"it still starts itself after {broadcast.STARTING_S} s")
                self._wait(broadcast.POLL_S, "YouTube")
        self.sending, self.sent_since = os.path.join(self.work, "stream-sent"), self.ports.monotonic()
        with self._step("YouTube", self.obs_name):
            self.sent[0] = self._stream("send", "--state", self.sending)["at"]
        until, t0 = self.ports.monotonic() + broadcast.READY_S, self.ports.monotonic()
        while not self._session_is("ready"):
            if self.ports.monotonic() >= until:
                self.need(rt.Step("YouTube", False, [f"the broadcast is not live after {broadcast.READY_S} s"]), error=True)
            self._wait(broadcast.POLL_S, "YouTube")
        live = self.ports.monotonic() - t0
        self._wait(broadcast.PREROLL_S, "YouTube")
        self.add(rt.Step("YouTube", True, [f"the broadcast was live after {live:.0f} s, and for {broadcast.PREROLL_S // 60} min "
                                           "before the recording"] + notes))

    def _session_is(self, want: str, step: str = "YouTube") -> dict | None:
        with self._step(step, rt.RESTREAMER):
            return self._again(lambda: self.session.reached(want))

    def _alone(self, step: str) -> None:
        """Nothing but this test's own sound is in the program that YouTube gets, or the test ends."""
        with self._step(step, "the sound of the program"):
            try:
                r = self._run(broadcast.guard(sys.executable, self.boxes["stream"]), broadcast.GUARD_S)
            except subprocess.TimeoutExpired as exc:
                raise box.NoAnswer(f"not known in {broadcast.GUARD_S} s, and it goes to YouTube") from exc
            if r.rc:
                raise box.NoAnswer(f"not this test's alone, and it goes to YouTube: {' '.join((r.out or r.err).split())[-300:]}")

    def _off_air(self) -> str:
        """The stream of this test ended -> what is said."""
        ran = self.ports.monotonic() - self.sent_since
        no_event = ["--no-event"] if self._event_live()[0] is False else []
        found = self._stream("quiet", "--state", self.sending, "--ran", f"{ran:.1f}", *no_event)
        self.sent_since, self.sent[1] = None, found["at"]
        return found["said"]

    def _restore_scene(self) -> tuple:
        """Not while the stream PC may still send to YouTube: the scene found before carries the hall's sound. An event's
        own stream shows what its operator wants."""
        was = rt.obs_scene.load_state(self.scene_state)
        if self.sent_since is not None and was is not None and self._event_live()[0] is not True:
            return False, [f"FAIL: {self.obs_name}: the scene is not put back while it may stream to YouTube; "
                           f"'{was['program']}' was on program before the test"]
        return super()._restore_scene()

    def _session_ended(self) -> str:
        if self.session.unsure:
            self.session.find()
        if self.session.id is None:
            return "no broadcast was made"
        said = self.session.stop()
        self.session.told = True
        return said

    def _wait(self, secs: float, step: str) -> None:
        """SECS of STEP while the rig stays this test's: a lost lease, an event live or somebody's cut on the strih end it.
        One of them that does not answer is asked again."""
        until = self.ports.monotonic() + secs
        while (left := until - self.ports.monotonic()) > 0:
            if self.abort.is_set():
                raise rt.LeaseLost()
            if self.ports.monotonic() - self.sets_at >= live_lock.EVERY_S:
                self._sets_ours(step)
            if self.ports.monotonic() - self.asked_at >= self.event_every:
                self.asked_at = self.ports.monotonic()
                self._still_ours(step)
            self.ports.sleep(min(1.0, left))

    def _still_ours(self, step: str) -> None:
        if self._event_live()[0] is True:
            self.need(rt.Step(step, False, [f"{rt.RESTREAMER}: an event went live: the test ends"]), error=True)
        if self.stream_app == streamer.APP:
            self._test_on_air(step)
        if self.sent_since is not None:
            self._alone(step)
        try:
            now = self.strih.state()
        except cuts.NOT_READ as exc:
            print(f"rig-release: {STRIH} was not read: {_why(exc)}", file=sys.stderr)
            return
        with self._step(step, STRIH):
            if not self.strih.expects(now["program"]):
                raise cuts.Moved(now["program"])
            if now["over"]:  # it covers the test picture
                raise cuts.NotDone(f"somebody put {cuts.graphic(*now['over'])} over the program")
            if self.strih.file and (gone := self.strih.records(now)):
                raise cuts.NotDone(gone)

    def _test_on_air(self, step: str) -> None:
        """When a person takes TEST off the air, streamer ends this test's recording and broadcast in that moment
        (zbynekdrlik/streamer#21): the test is over."""
        try:
            on = self.ports.http_json(f"{streamer.api(self.boxes['stream'])}/state", rt.READ_TIMEOUT_S)["program"]
        except cuts.NOT_READ as exc:
            print(f"rig-release: {self.obs_name} was not read: {_why(exc)}", file=sys.stderr)
            return
        if on != streamer.TEST:
            self.need(rt.Step(step, False, [f"{self.obs_name}: somebody put '{on}' on the air: the test ends"]), error=True)

    def _viewers(self) -> dict:
        of = super()._viewers()
        return dict(of, E2E_LOAD_PHONES=str(max(PHONES, int(of["E2E_LOAD_PHONES"]))))

    def _tones_s(self) -> int:
        return recorded_s(len(self._filmed())) + rt.LOAD_EXTRA_S

    def _load_s(self) -> int:
        return self._tones_s() + (ON_AIR_S if self.youtube else 0)

    def _tones(self) -> None:
        self._sets_ours("tones")
        cam, secs, self.tones_since = self.test_camera, self._tones_s(), 0
        try:
            self.tones_since, why = tones.started(self._camera(tones.on_script(secs)))
        except box.NoAnswer as exc:
            why = _why(exc)
        self._go_on(rt.Step("tones", why is None, [f"{cam}: the tones are not on: {why}" if why else
                                                  f"{cam} plays its two tones, for {secs} s at most"]))
        self._wait(tones.WAY_S, "tones")

    def _cuts(self) -> None:
        # its OBS streams for this test then; one that records already refuses the recording by itself
        notes = [] if self.youtube else self._free("cuts")
        self._read_losses()
        with self._step("cuts", STRIH):
            self.counts["before"] = self._counts()
        self._record()
        for cam in cuts.plan(self._filmed()):
            with self._step("cuts", STRIH):
                self.strih.cut(cam)
            self.made.append((cam, self.ports.time_ns()))
            self._wait(cuts.SEGMENT_S, "cuts")
            self._read_losses()
        self.ended_ns = self.ports.time_ns()
        with self._step("cuts", STRIH):
            last = self.strih.state()
            if not self.strih.expects(last["program"]):
                raise cuts.Moved(last["program"])
        self._wait(cuts.TAIL_S, "cuts")
        self._recorded()
        sent = [f"{self.obs_name}: {self.sent_said}"] if self.youtube else []
        self.add(rt.Step("cuts", True, [
            f"{len(self.made)} windows of {cuts.SEGMENT_S} s: {', '.join(cam for cam, _ in self.made)}",
            f"the strih recorded {self.files['strih']}, the stream PC {self.files['stream']}",
            f"{STRIH}: {last['missed']} pictures of the program not made in time since it started"] + sent + notes))

    def _record(self) -> None:
        """Both record; the stream PC first, so the strih's file lies within its own."""
        self.window = (self.ports.time_ns() / 1e9, 0.0)
        self.asked, self.recording_since = os.path.join(self.work, "stream-recording"), self.ports.monotonic()
        with self._step("cuts", self.obs_name):
            self.began = self._stream("record", "--state", self.asked)["at"]
        with self._step("cuts", STRIH):
            self.strih.record()
        self._wait(cuts.LEAD_S, "cuts")
        with self._step("cuts", STRIH):
            self.files["strih"] = self.strih.file = self.strih.state()["file"]
            if not self.strih.file:
                raise cuts.NotDone("it was asked to record and writes no file")

    def _recorded(self) -> None:
        """The recordings and the tones end, and what is judged beside the recordings is read."""
        with self._step("cuts", STRIH):
            self.counts["after"] = self._again(self._counts)
        with self._step("cuts", self.obs_name):
            stopped = self._stop_stream()
            if stopped["path"] is None:
                raise box.NoAnswer(stopped["said"])
            self.files["stream"] = stopped["path"]
        self._sets_ours("cuts")  # the sound is judged to this recording's very end
        with self._step("cuts", STRIH):
            if gone := self._again(self.strih.stop_recording):
                raise cuts.NotDone(gone)
        self.window = (self.window[0], self.ports.time_ns() / 1e9)
        if self.youtube:
            with self._step("cuts", self.obs_name):
                self.sent_said = self._again(self._off_air, 2)
                if self.sent[1] is None:
                    raise box.NoAnswer(f"{self.sent_said}: the stream to YouTube ended by itself")
            with self._step("cuts", rt.RESTREAMER):
                self._again(self._session_ended)
        with self._step("cuts", self.test_camera):
            (self.dir / "tones.csv").write_text(self._tones_off(), encoding="utf-8")
            markers = self._again(lambda: self._camera(painter.markers_script(self._secs())), 2)
            if fault := painter.markers_fault(markers, self._secs()):
                raise box.NoAnswer(fault)
            (self.dir / "markers.csv").write_text(markers, encoding="utf-8")
            (self.dir / "schedule.json").write_text(json.dumps(cuts.windows(self.made, self.ended_ns), indent=1), encoding="utf-8")
        self._last_losses()

    def _secs(self) -> float:
        return (self.ended_ns - self.made[0][1]) / 1e9

    def _counts(self) -> dict:
        return {what: self.strih.read(what) for what in ("cameras", "sound")}

    def _read_losses(self) -> None:
        """The Dante devices' own counts from the venue's dcontroller; a read that fails is one less."""
        url = urllib.parse.urljoin(self.url, "/api/losses")
        try:
            got = self.ports.http_json(url, rt.READ_TIMEOUT_S, self.address)
            self.losses.append(judge.loss_read(got, self.ports.time_ns() / 1e9))
        except judge.NOT_THERE + cuts.NOT_READ as exc:
            print(f"rig-release: {url} was not read: {_why(exc)}", file=sys.stderr)

    def _last_losses(self) -> None:
        until, end = self.ports.monotonic() + LOSSES_WAIT_S, self.window[1]
        while self.ports.monotonic() < until:
            if self.abort.is_set():
                raise rt.LeaseLost()
            if self.ports.time_ns() / 1e9 >= end + judge.SETTLED_S:
                self._read_losses()
                if self.losses and judge.settled(self.losses[-1], self.facts["release"]["loss_devices"], end):
                    return
            self.ports.sleep(2.0)

    # -- the way back ----------------------------------------------------------------------------------------
    def _stop_stream(self) -> dict:
        """The stream PC's recording of this test stopped -> stream_obs.py's answer, `path` None when there was none."""
        ran = self.ports.monotonic() - self.recording_since
        found = self._stream("stop", "--state", self.asked, "--ran", f"{ran:.1f}")
        self.recording_since = None
        return found

    def _tones_off(self) -> str:
        """The tones off -> what the painter wrote of them."""
        def off() -> str:
            out = self._camera(tones.off_script(self.tones_since))
            if "asked=yes" in out.splitlines():
                raise box.NoAnswer("the request for the tones is still there")
            return out
        rows = self._again(off, 2)
        self.tones_since = None
        return rows

    def _back(self, what: str, do, still: str, times: int = 3) -> tuple:
        """A part of the clean-up on the machine WHAT: DO() -> what to say; not done = STILL, the line somebody acts on."""
        try:
            return True, [f"{what}: {self._again(do, times)}"]
        except NOT_DONE as exc:
            return False, [f"FAIL: {what}: {still}: {_why(exc)}"]

    def _strih_stopped(self) -> str:
        return self.strih.stop_recording() or "the recording is stopped"

    def _stream_stopped(self) -> str:
        found = self._stop_stream()
        return found["said"] + (f" ({found['path']})" if found["path"] else "")

    def _tones_stopped(self) -> str:
        self._tones_off()
        return "the tones are off"

    def _sets_back(self) -> tuple:
        """No fault when it fails: they are free by themselves when their minutes are over."""
        try:
            return True, [self._again(self.sets.give, 2)]
        except NOT_DONE as exc:
            return True, [f"{', '.join(self.sets.names)}: not given back yet ({_why(exc)}), free by themselves in "
                          f"{max(0, math.ceil((self.sets.until - self.ports.time_ns() / 1e9) / 60))} min"]

    def _lit_off(self, what: str) -> str:
        self.strih.put_back(what)
        return f"{cuts.WORDS[what]} is off " + ("(it was on before the test)" if self.strih.found[what] else "as before the test")

    def _covered(self, name: str) -> str:
        self.strih.cover(name)
        return f"{cuts.graphic(name)} is on as before the test"

    def _clean_parts(self) -> list:
        """What lies over the picture first: an event may have gone live. The load ends before the crew's output does, which
        its monitors watch, and the program goes back last. Each part is made sure of by itself, so a lost lease does not
        stop them: what somebody else has done meanwhile is told by the recording's file or age and by the program."""
        first, last, vs, cam = [], [], self.strih, self.test_camera
        if vs is not None and "code" in vs.lit:
            first.append(("the code for measuring", lambda: self._back(
                STRIH, lambda: self._lit_off("code"), f"{cuts.WORDS['code']} may still be over the program")))
        if self.sent_since is not None:
            first.append(("the stream to YouTube", lambda: self._back(
                self.obs_name, self._off_air, "it may still stream to YouTube", 2)))
        if self.session is not None and not self.session.told:
            first.append(("YouTube's broadcast", lambda: self._back(
                rt.RESTREAMER, self._session_ended, "the broadcast on YouTube may still be open", 2)))
        if self.marker:
            first.append(("the stream PC's marker", lambda: self._back(
                self.obs_name, lambda: self._stream("unburn", "--state", self.marker)["said"],
                "its marker may still be over the program", 2)))
        if vs is not None and vs.asked_record:
            first.append(("the strih's recording", lambda: self._back(STRIH, self._strih_stopped, "it may still record")))
        if self.recording_since is not None:
            first.append(("the stream PC's recording", lambda: self._back(
                self.obs_name, self._stream_stopped, "it may still record", 2)))
        if self.tones_since is not None:
            first.append(("the tones", lambda: self._back(
                cam, self._tones_stopped, f"the tones may still sound, {self._tones_s()} s at most", 2)))
        if self.sets is not None and self.sets.lease:  # nothing of this test sounds in them any more
            first.append(("the sets", self._sets_back))
        if vs is not None and "crew" in vs.lit:
            last.append(("the crew's NDI output", lambda: self._back(
                STRIH, lambda: self._lit_off("crew"), f"{cuts.WORDS['crew']} may still be on")))
        if vs is not None:
            last.append(("the strih's program", lambda: self._back(
                STRIH, vs.program_back, f"the program is not put back, it was '{vs.found['program']}'")))
            last += [(cuts.graphic(name), lambda name=name: self._back(
                STRIH, lambda: self._covered(name), f"{cuts.graphic(name)} may still be off")) for name in vs.taken_off]
        parts = super()._clean_parts()
        at = next((i for i, (name, _) in enumerate(parts) if name.startswith("the lease")), len(parts))
        return first + parts[:at] + last + parts[at:]

    # -- without the rig -------------------------------------------------------------------------------------
    def _judged(self) -> None:
        """Every judgement is made, so one report names every fault."""
        release = self.facts["release"]
        self._go_on(rt.Step("vswitcher", *judge.counters(self.counts["before"], self.counts["after"], self._filmed())))
        self._go_on(rt.Step("Dante loss", *judge.dante(self.losses, release["loss_devices"], *self.window)))
        lines = []
        try:
            verdict, heard = self._decode(lines)
        except NOT_DONE as exc:
            self.need(rt.Step("decode", False, lines + [_why(exc)]), error=True)
        self.add(rt.Step("decode", True, lines + ([] if self.youtube else [judge.NO_YOUTUBE])))
        self._go_on(rt.Step("picture", *judge.picture(verdict, cuts.windows(self.made, self.ended_ns))))
        ok, said = tones.judged(heard, self._secs())
        dry = tones.ran_dry((self.dir / "tones.csv").read_text(encoding="utf-8"))
        if dry:
            said.append(f"{self.test_camera}'s own sound card stood still {dry} times: such a gap is not the way's")
        self._go_on(rt.Step("sound", ok, said))
        if self.youtube:
            self._viewed()

    def _viewed(self) -> None:
        """What a viewer of the broadcast gets: YouTube's video of it, against what was sent."""
        copies, out = self.dir / "copies", self.dir / "copies" / "youtube"
        until = self.ports.monotonic() + broadcast.VIDEO_S
        while (done := self._session_is("done", "video")) is None:
            if self.ports.monotonic() >= until:
                self.need(rt.Step("video", False, [f"YouTube made no video of it in {broadcast.VIDEO_S // 60} min"]), error=True)
            self.ports.sleep(broadcast.POLL_S)
        lines, schedule, found = [], cuts.windows(self.made, self.ended_ns), out / "youtube-leg-verdict.json"
        with self._step("video", "YouTube's video"):
            video = done.get("vod_id") or done.get("broadcast_id")
            if not video:
                raise box.NoAnswer("restreamer does not say which one it is")
            self._made("YouTube's video", broadcast.judge(
                str(video), self.sent_copy, self.began, self.dir / "markers.csv", self.probe / "recording-verdict", schedule,
                self.sent, out), broadcast.JUDGE_S, lines, found, ends=(0, 1, 2))
            result = json.loads(found.read_text(encoding="utf-8"))
        (self.dir / "youtube.json").write_text(json.dumps(result, indent=1), encoding="utf-8")
        decode.forget(copies)
        ok, said = broadcast.judged(result, len(schedule))
        self._go_on(rt.Step("video", ok, said + lines))

    def _decode(self, lines: list) -> tuple:
        """-> (vstack's verdict, what the judge of the tones says); LINES are filled as it goes."""
        copies, program = self.dir / "copies", self.probe / "recording-verdict"
        copies.mkdir(exist_ok=True)
        here = self._copied(copies, lines)
        parts = {side: self.dir / f"{side}.json" for side in here}
        markers, schedule, verdict = self.dir / "markers.csv", self.dir / "schedule.json", self.dir / "verdict.json"
        self._together([
            lambda end: self._made("the strih's recording", decode.strih_part(
                program, here["strih"], parts["strih"], self.painter_id), DECODE_S, lines, parts["strih"], end=end),
            lambda end: self._made("the stream PC's recording", decode.stream_part(
                program, here["stream"], parts["stream"], self.painter_id, markers, schedule), DECODE_S, lines, parts["stream"], end=end)])
        raw = copies / "sound.f32"
        self._made("its sound", decode.sound(here["stream"], raw), SOUND_S, lines, raw)
        try:
            heard = self._run([*decode.NICE, sys.executable, str(TONES_JUDGE), str(raw)], SOUND_S).out
        except subprocess.TimeoutExpired:  # not measured, by the step `sound`: the picture is judged all the same
            heard = ""
            lines.append(f"its sound: not judged in {SOUND_S} s")
        (self.dir / "sound.json").write_text(heard, encoding="utf-8")
        if self.youtube:  # YouTube's video is judged against it
            self.sent_copy = here["stream"]
            here["strih"].unlink()
            raw.unlink()
        else:
            decode.forget(copies)
        self._made("the verdict", decode.merge(
            program, parts["strih"], parts["stream"], self.painter_id, schedule, self.dir / "pictures", verdict, cuts.RECORDED_MIN_S,
            self.facts["release"]["av_expected_ms"]), MERGE_S, lines, verdict, ends=(0, 1))
        return json.loads(verdict.read_text(encoding="utf-8")), heard

    def _copied(self, copies: Path, lines: list) -> dict:
        """Both recordings here, each the same bytes as on its machine -> {side: its copy}."""
        words = {"strih": decode.on_strih(self.files["strih"]), "stream": decode.shlex.quote(self.files["stream"])}
        found = {side: decode.facts(box.ask(self._run, box.on(*self._recorder(side), decode.facts_script(word)), FACTS_S))
                 for side, word in words.items()}
        if full := self._no_room([f["size"] for f in found.values()]):
            raise box.NoAnswer(full)
        here = {}
        for side, of in found.items():
            there = f"{self.boxes[side]}:{of['path']}"
            here[side] = copies / f"{side}{Path(of['path']).suffix}"
            t0 = self.ports.monotonic()
            box.ask(self._run, box.copy(*self._recorder(side), of["path"], str(here[side]), decode.COPY_MBIT), COPY_S)
            with open(here[side], "rb") as f:
                same = hashlib.file_digest(f, "sha256").hexdigest() == of["sha256"]
            if not same:
                raise box.NoAnswer(f"the copy of {there} is not the recording: it changed, or the copy broke")
            lines.append(f"{there}: {of['size'] / 1e9:.2f} GB copied in {self.ports.monotonic() - t0:.0f} s")
        self.judged_file = found["stream"]
        return here

    def _tidied(self) -> rt.Step:
        """This test's own recording taken off the stream PC, where nobody makes room (#482). One that stays fails nothing."""
        of = self.judged_file
        try:
            said = decode.away(box.ask(self._run, box.on(*self._recorder("stream"), decode.away_script(of)), AWAY_S), of)
        except NOT_DONE as exc:
            said = f"stays there, {_why(exc)}"
        return rt.Step("recording", True, [f"{self.boxes['stream']}:{of['path']}: {said}"])

    def _together(self, jobs: list) -> None:
        """JOBS, each called with the event that ends it, at the same time: the first that fails ends the others, and so
        does a stop."""
        end, pool = threading.Event(), ThreadPoolExecutor(len(jobs))
        try:
            for done in as_completed([pool.submit(job, end) for job in jobs]):
                done.result()
        except BaseException:
            end.set()
            raise
        finally:
            with rt._shielded():  # their children are told to end, none is left behind
                pool.shutdown(wait=True)

    def _made(self, what: str, cmd: list, limit: float, lines: list, out: Path, ends: tuple = (0,),
              end: threading.Event | None = None) -> None:
        """CMD makes OUT, its words go beside it. ENDS: how it may end; a verdict that did not pass ends with 1 and is there
        all the same."""
        t0 = self.ports.monotonic()
        try:
            r = self._run(cmd, limit, end)
        except subprocess.TimeoutExpired as exc:
            raise box.NoAnswer(f"{what}: not decoded in {limit:g} s") from exc
        (self.dir / f"{out.stem}.log").write_text(r.out + r.err, encoding="utf-8")
        if r.rc not in ends or not out.is_file():
            raise box.NoAnswer(" / ".join([f"{what}: not decoded (rc {r.rc})"] + rt._tail(r.err or r.out, 3)))
        lines.append(f"{what}: {self.ports.monotonic() - t0:.0f} s")

    # -- the run ---------------------------------------------------------------------------------------------
    def _judged_ready(self, ready: rt.Step) -> rt.Step:
        """This test runs between events, when the stage TVs, the test camera's control and more are off: what is not
        ready is said and fails nothing, what the picture and the sound go through is measured. A camera it records that is
        not ready and reads that did not agree stay faults."""
        if not ready.unready or rt.DISAGREED in ready.unready or set(self._filmed()) & set(ready.unready):
            return ready
        said = len(ready.unready)  # these lines come first
        return rt.Step("readiness", True, [rt.NOT_JUDGED + x for x in ready.lines[:said]] + ready.lines[said:],
                       screens=ready.screens)

    def _unshaded_ok(self) -> tuple:
        """Between events no camera may have its control: readiness says so of each, and no release fails for it."""
        return tuple(self.boxes["cameras"])

    def steps(self) -> None:
        self.need(self.prepare(), error=True)
        mode = self.mode()
        if not mode.ok:
            raise rt.Failed(mode, error=self.test_camera is None)
        cams = self._filmed()
        self._take_lease(rt.Lease(self.ports, self.id, self.venue, self.facts["lease"], hold_s(len(cams), self.youtube),
                                  f"dcontroller release test of {self.venue}: {recorded_s(len(cams)) // 60} min recorded"
                                  f"{', to YouTube too' if self.youtube else ''} (#259)",
                                  "rig-release"))
        self._take_sets()
        self._ready()
        if away := [c for c in self._cameras_not_ready() if c in self._filmed()]:
            self.need(rt.Step("cameras", False, [f"not ready, so nothing is recorded: {' '.join(away)}"]))
        self._versions()
        self._painter()
        self._set_up()
        self._loaded()
        if self.youtube:
            self._on_air()
        self._tones()
        self._cuts()
        with rt._shielded():  # a stop waits until the rig is put back
            self.put_back()
        self._judged()

    def run(self) -> dict:
        try:
            report = super().run()
        finally:
            self.held.close()
        if self.sets is not None and self.sets.lease:  # dcontroller was away at the clean-up
            self.add(rt.Step("locks back", *self._sets_back()))
            self.keep()
        if report["verdict"] == "pass":
            self.add(self._tidied())
        if (report["verdict"] == "pass" and not (self.sets and self.sets.lease)) or decode.empty(self.dir):
            decode.forget(self.dir)
        else:
            report["evidence"] = str(self.dir)
            self.keep()
        decode.tidy(decode.root(), _runs)
        return report


def _why(exc: BaseException) -> str:
    return str(exc) if isinstance(exc, (box.NoAnswer, cuts.NotDone)) else f"{type(exc).__name__}: {exc}"


def _runs(directory: Path) -> bool:
    if store.lock_held(str(directory)):
        return True
    store.drop_dead_lock(str(directory))
    return False
