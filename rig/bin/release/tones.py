"""dcontroller#259 -- the two quiet, very high tones that the test camera's painter plays under its marker while the
test records (vstack's pilot_tones.rs; the owner allowed them only for that, 23.12.2026), and what they say of the sound
in the stream PC's recording: a sample lost on any machine of the way breaks them (program_audio_tones.py), also where
no counter saw it. They end by themselves after the seconds asked for."""
from __future__ import annotations

import json
import re

from . import box

REQUEST, LOG = "/run/rig-pilot-tones", "/run/rig-pilot-tones.csv"
CHANNELS = 2
SHOWN = 5  # events of a channel named in the report
WAY_S = 3  # from the painter's word to the recording: through FOH, the mixer and OBS's delay a tone takes about 1 s
COVERAGE_MIN = 0.7  # program_audio_tones.MIN_COVERAGE (it needs numpy, the runner does not)


def on_script(secs: int) -> str:
    """Asks for the tones and waits up to 10 s for the painter's word. `rows` = the log's length before."""
    return (f"n=$(wc -l < {LOG} 2>/dev/null || echo 0); echo {secs} > {REQUEST}; r=; for _ in $(seq 50); do "
            f"r=$(tail -n +$((n + 1)) {LOG} 2>/dev/null | grep -m 1 -E '^(on|refused),') && break; sleep 0.2; done; "
            'echo "rows=$n"; echo "row=$r"')


def off_script(rows: int) -> str:
    """Ends them; prints what the painter wrote after the first ROWS lines of its log, and `asked=` when the request is
    still there."""
    return (f"rm -f {REQUEST}; sleep 1; tail -n +{rows + 1} {LOG} 2>/dev/null; [ ! -e {REQUEST} ] || echo asked=yes")


def started(out: str) -> tuple:
    """on_script's answer -> (the log's length before, why they are not on or None)."""
    got = box.said(out)
    rows = int(got["rows"]) if re.fullmatch(r"\d+", got.get("rows", ""), re.ASCII) else 0
    row = got.get("row", "")
    return rows, None if row.startswith("on,") else row or "no word of the painter in 10 s"


def ran_dry(rows: str) -> int:
    """How often the test camera's own sound card stood still: such a hole is not the way's."""
    return sum(ln.startswith("underrun,") for ln in rows.splitlines())


def judged(out: str, secs: float) -> tuple:
    """program_audio_tones.py's answer for a recording of SECS and more -> (ok, lines). Not measured is a fault, never a
    pass."""
    if not out.strip():
        return False, ["FAIL: the recorded sound: not measured: its judge gave no answer"]
    try:
        doc = json.loads(out)
        channels = doc["channels"]
        lines, ok = [], doc["verdict"] == "PASS" and len(channels) == CHANNELS
        for k, c in enumerate(channels, 1):
            who = f"channel {k} of the stream PC's recording"
            if c["verdict"] == "UNKNOWN":
                lines.append(f"FAIL: {who}: not measured: {c['reason']}")
                continue
            if c["seconds"] < secs:
                lines.append(f"FAIL: {who}: only {c['seconds']:.0f} s of sound, {secs:.0f} s were recorded")
                ok = False
            lines.append(f"{'' if c['verdict'] == 'PASS' else 'FAIL: '}{who}: {c['event_count']} clicks, steps or gaps in "
                         f"{c['seconds']:.0f} s (limit 0), {c['coverage']:.0%} of it measured (limit {COVERAGE_MIN:.0%}), tones at "
                         f"{', '.join(f'{x:g}' for x in c['tone_dbfs'])} dBFS")
            lines += [f"FAIL: {who}: {'+'.join(e['kinds'])} at {e['at_s']:.3f} s" for e in c["events"][:SHOWN]]
    except (ValueError, KeyError, TypeError) as exc:
        return False, [f"FAIL: the recorded sound: not measured ({type(exc).__name__}: {exc})"]
    if not ok and not any(ln.startswith("FAIL") for ln in lines):
        lines.append("FAIL: the recorded sound: not measured")
    return ok, lines
