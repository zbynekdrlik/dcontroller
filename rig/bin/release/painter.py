"""dcontroller#259 -- the test camera's painter: it draws the test picture (a QR code with a number and a time for each
picture) that every camera of the venue gets, and plays the marker the sound is timed by. Proved before anything of the
rig is changed; its marker log is what the sound is judged against. Nothing is written on the test camera here.

The unit and the log are vstack's painter as mediabox installs it, the same on every test camera."""
from __future__ import annotations

import re

from . import box

UNIT = "cam2-painter"  # by this name on every test camera (the bundle's rig-mode-state.sh)
MARKERS = "/run/rig-qpsk-markers.csv"
HEADER = "index,frame_id,emit_ts_ns"
A_SECOND = 2           # the painter plays a marker about every half second
SPARE_S = 120          # the log is read that much further back than the test recorded
CLOCK_OFF_S = 0.8      # vstack leaves out 1 s on each side of a cut: a clock further off would give a picture to the wrong camera
# Both clocks, five times over one open connection: the first read is as wide as the login, the next ones as a way there and
# back. Lines of `<asked> <its clock> <got>`; an ssh that ends gives its own exit code
CLOCK_THERE = "while read -r _; do date +%s%N; done"
CLOCK_HERE = ('coproc there { exec "$@"; }; pid=$there_PID; from=${there[0]}; to=${there[1]}; trap "" PIPE; '
              'for _ in 1 2 3 4 5; do a=$(date +%s%N); '
              '{ echo ask >&"$to" && read -r n <&"$from"; } 2>/dev/null || { wait "$pid"; exit; }; '
              'echo "$a $n $(date +%s%N)"; done')

PROBE = (f"st=$(systemctl is-active {UNIT} 2>/dev/null || true); "
         f"rid=$(journalctl -b -u {UNIT} -o cat --no-pager -g 'frame-probe start' 2>/dev/null "
         r"| sed -n 's/.*frame-probe start: .*run_id=\([0-9][0-9]*\).*/\1/p' | tail -n 1); "
         # its newest word on its way to the screen: past the card's page-flip it writes into the picture that is shown
         f"way=$(journalctl -b -u {UNIT} -o cat --no-pager -g 'presenter: .*(page-flip|falling back to fbdev)' 2>/dev/null "
         "| tail -n 1); "
         "case \"$way\" in *'falling back to fbdev'*) way=fbdev;; *page-flip*) way=page-flip;; *) way=;; esac; "
         f"n1=$(wc -l < {MARKERS} 2>/dev/null || echo 0); sleep 2; n2=$(wc -l < {MARKERS} 2>/dev/null || echo 0); "
         r"""printf 'active=%s\nrun_id=%s\nway=%s\nmarkers=%s\nmarkers2=%s\n' "$st" "$rid" "$way" "$n1" "$n2" """)


def _whole(text: str | None) -> int | None:
    return int(text) if text and re.fullmatch(r"\d+", text, re.ASCII) else None


def clock_within(out: str) -> float | None:
    """CLOCK_HERE's answer -> how many seconds may lie between its clock and this machine's at most, None when it was not
    read. Each read says it only as closely as it took, the quickest one decides."""
    reads = [[int(x) for x in ln.split()] for ln in out.splitlines() if re.fullmatch(r"\d+ \d+ \d+", ln, re.ASCII)]
    if not reads:
        return None
    return max(abs(max(there - got for _, there, got in reads)), abs(min(there - asked for asked, there, _ in reads))) / 1e9


def proved(out: str, off: float | None) -> tuple:
    """PROBE's answer OUT and clock_within's OFF -> (the painter's run id, the faults, the facts). The run id is the one in
    its codes: vstack tells them by it from every other code."""
    got = box.said(out)
    active, run_id = got.get("active") or "not read", _whole(got.get("run_id"))
    before, after = (_whole(got.get(k)) for k in ("markers", "markers2"))
    faults = []
    if active != "active":
        faults.append(f"the painter does not run ({active})")
    if run_id is None:
        faults.append("the painter does not say its run id")
    if got.get("way") == "fbdev":  # vstack issue 189; one that says nothing is judged by its pictures
        faults.append("the painter draws torn pictures: it found the graphics card taken when it started; "
                      f"{UNIT} has to be started again")
    if before is None or after is None:
        faults.append("the marker log was not read")
    elif after <= before:
        faults.append(f"the painter plays no marker: its log stood at {before} lines for 2 s")
    if off is None:
        faults.append("its clock was not read")
    elif off > CLOCK_OFF_S:
        faults.append(f"up to {off:.1f} s lie between its clock and this machine's (limit {CLOCK_OFF_S:g} s): the cuts could not be placed")
    return run_id, faults, [] if faults else [
        f"run id {run_id}", f"{after - before} marker(s) in 2 s", f"its clock is within {off:.1f} s of this machine's"]


def markers_script(secs: float) -> str:
    """The log's head and its newest lines, enough for SECS."""
    rows = int(secs + SPARE_S) * A_SECOND * 2
    return (f"head -n 3 {MARKERS} | grep -v '^[0-9]'; tail -n {rows + 3} {MARKERS} | grep '^[0-9]' | tail -n {rows}")


def markers_fault(text: str, secs: float) -> str | None:
    """What is wrong with the marker log read after SECS of recording."""
    lines = [ln.strip() for ln in text.splitlines() if ln.strip()]
    names = [ln for ln in lines if not ln.startswith("#") and not ln[0].isdigit()]
    rows = sum(ln[0].isdigit() for ln in lines)
    if names != [HEADER]:
        return f"the marker log has another head than {HEADER}"
    if rows < secs:  # half of what it plays
        return f"the marker log has {rows} markers, too few for {secs:.0f} s"
    return None
