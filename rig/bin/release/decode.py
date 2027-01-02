"""dcontroller#259 -- both recordings of the release test copied to this machine, decoded and judged here by vstack's
recording-verdict, never on a machine of the rig, and what is kept of it. The rig is free by then.

Each run has its directory `$RIG_RELEASE_DIR/<id>/` (default ~/.cache/rig/release), locked like a report while it runs:
the marker log, the windows, the two partials, the verdict, pictures of what is wrong and the decoder's own words. The
copies of the recordings lie in `copies/` of it and go as soon as they are decoded; the rest goes with a passed run, and
of the others the newest KEEP stay. Nothing of this test is put on a machine but what the event load and the tones
take away again themselves. The strih's recording stays where vswitcher keeps its own and makes room for them; the
stream computer has nobody who does, so a test that passed takes its own off it (#482)."""
from __future__ import annotations

import os
import re
import shlex
import shutil
import sys
from pathlib import Path

from . import box

KEEP = 3
COPY_MBIT = 200          # of the 2500 and more that the rig's machines have (camera-box's measure of 26.11.2026)
FPS = 30                 # the program's, in both recordings
EXPECTED_B = 1_300_000_000   # a recording of the strih or the stream PC (20 Mb/s, 6 to 8 minutes)
LEFT_FREE_B = 10_000_000_000  # what the disk keeps beside the copies: this machine is every project's
SOUND_B = 48000 * 4 * 2  # the raw sound, a second
# before this machine's builds, after what people do on it (zbynekdrlik/airuleset#1589: a measurement is no build). A picture
# takes half a second of a processor, both recordings some three hours of one: at the lowest priority they did not end in time
NICE = ["nice", "-n", "5"]
# vswitcher's own configuration says where it records (its systemd/vswitcher-media.service)
STRIH_FOLDER = "$(sed -n 's/^FOLDER=//p' ~/.config/vswitcher/media.env | tail -n 1 | tr -d '\"')"


def root() -> Path:
    return Path(os.environ.get("RIG_RELEASE_DIR") or Path.home() / ".cache" / "rig" / "release")


def on_strih(name: str) -> str:
    """The shell word for the recording NAME of the strih; vswitcher says the name alone."""
    return f'"{STRIH_FOLDER}"/{shlex.quote(name)}'


def facts_script(word: str) -> str:
    """Prints a recording's path, size, time of change and hash; read at the lowest priority."""
    return (f'F={word}; echo "path=$F"; echo "size=$(stat -c %s -- "$F")"; echo "changed=$(stat -c %Y -- "$F")"; '
            f'echo "sha256=$({box.QUIET} sha256sum -- "$F" | cut -d" " -f1)"')


def facts(out: str) -> dict:
    """facts_script's answer: {"path", "size", "changed", "sha256"}. Raises box.NoAnswer when it is not whole."""
    got = box.said(out)
    if not (all(re.fullmatch(r"\d+", got.get(k, ""), re.ASCII) for k in ("size", "changed"))
            and re.fullmatch(r"[0-9a-f]{64}", got.get("sha256", ""))):
        raise box.NoAnswer(f"the recording {got.get('path') or ''} is not there or was not read")
    return {"path": got["path"], "size": int(got["size"]), "changed": int(got["changed"]), "sha256": got["sha256"]}


def away_script(of: dict) -> str:
    """Takes the recording OF (facts) away and nothing else: only while it is the plain file that was judged, by its size
    and its time of change."""
    return (f'F={shlex.quote(of["path"])}; if [ ! -e "$F" ] && [ ! -L "$F" ]; then echo is=gone; '
            f'elif [ -L "$F" ] || [ ! -f "$F" ] || [ "$(stat -c "%s %Y" -- "$F")" != "{of["size"]} {of["changed"]}" ]; then echo is=other; '
            'else rm -- "$F" && echo is=away; fi')


def away(out: str, of: dict) -> str:
    """What became of the recording OF, by away_script's answer."""
    return {"away": f"taken away, {of['size'] / 1e9:.2f} GB", "gone": "somebody has taken it away already",
            "other": "stays there, it is not the file that was judged any more"}.get(
                box.said(out).get("is", ""), "nobody knows whether it stays there: the machine gave no answer")


def no_room(sizes: list, secs: float, free: int) -> str | None:
    """Why this machine cannot take the copies of SIZES and SECS of sound, None when it can."""
    need = sum(sizes) + int(secs * SOUND_B) + LEFT_FREE_B
    if free >= need:
        return None
    return (f"no room to decode: {free / 1e9:.1f} GB free, {need / 1e9:.1f} GB needed ({sum(sizes) / 1e9:.1f} GB of recordings, "
            f"{LEFT_FREE_B / 1e9:.0f} GB stay free for everybody else)")


def _verdict(program: Path, *args) -> list:
    return [*NICE, "env", "RUST_LOG=info", str(program), *(str(a) for a in args)]


def strih_part(program: Path, recording: Path, out: Path, run_id: int) -> list:
    """RUN_ID as for the stream PC's: a picture without both codes of the painter is then read again (vstack#187)."""
    return _verdict(program, "--extract-partial", "strih", "--strih", recording, "--capture-fps", FPS, "--cam2-run-id", run_id,
                    "--out", out)


def stream_part(program: Path, recording: Path, out: Path, run_id: int, markers: Path, schedule: Path) -> list:
    return _verdict(program, "--extract-partial", "stream", "--stream", recording, "--capture-fps", FPS, "--strih-emit-fps", FPS,
                    "--stream-capture-fps", FPS, "--cam2-run-id", run_id, "--av-marker-log", markers,
                    "--switch-schedule", schedule, "--out", out)


def merge(program: Path, strih: Path, stream: Path, run_id: int, schedule: Path, pictures: Path, verdict: Path,
          min_secs: int, av_expected_ms: float) -> list:
    """A camera without a window is left out by vstack itself."""
    return _verdict(program, "--merge-partials", f"strih={strih}", "--merge-partials", f"stream={stream}", "--min-secs", min_secs,
                    "--capture-fps", FPS, "--strih-emit-fps", FPS, "--stream-capture-fps", FPS, "--cam2-run-id", run_id,
                    "--switch-schedule", schedule, "--out-dir", pictures, "--json", verdict, "--av-expected-ms", av_expected_ms)


def sound(recording: Path, to: Path) -> list:
    """The first sound track of RECORDING as program_audio_tones.py reads it: both channels as they are."""
    return [*NICE, "ffmpeg", "-v", "error", "-nostdin", "-y", "-i", str(recording), "-map", "0:a:0", "-af", "pan=stereo|c0=c0|c1=c1",
            "-f", "f32le", "-ar", "48000", str(to)]


def forget(path: Path) -> None:
    """PATH and everything in it gone; one that stays is a line in the journal, it fails no test."""
    try:
        shutil.rmtree(path)
    except FileNotFoundError:
        pass  # airuleset:script-ok there was none
    except OSError as exc:
        print(f"rig-release: {path} stays: {exc}", file=sys.stderr)


def empty(path: Path) -> bool:
    try:
        return not any(path.iterdir())
    except OSError:
        return True  # none was made


def tidy(of_runs: Path, locked) -> None:
    """Of the runs in OF_RUNS that ended, the newest KEEP stay, without their copies. LOCKED(directory) = it still runs."""
    try:
        ended = sorted((d for d in of_runs.iterdir() if d.is_dir() and not locked(d)), key=lambda d: d.stat().st_mtime, reverse=True)
    except OSError as exc:
        print(f"rig-release: {of_runs} was not tidied: {exc}", file=sys.stderr)
        return
    for d in ended[:KEEP]:
        forget(d / "copies")
    for d in ended[KEEP:]:
        forget(d)
