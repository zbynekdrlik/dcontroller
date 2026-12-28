"""Issue 1659 -- the steady-tone verdict on the recorded program audio.

The E2E was green while mbc lost samples: it read counters of the OBS inputs, never the sound. While the
test records, cam2 plays two quiet steady tones under its marker, and scripts/program_audio_tones.py must
find every hole, repeat or jump in them, name its time, and never pass a track without the tones.

Imported from camera-box (rig/bin/PROVENANCE.md). numpy, no ffmpeg, no rig.
"""
import json
import pathlib
import subprocess
import sys

import numpy as np
import pytest

SCRIPTS = pathlib.Path(__file__).resolve().parents[1] / "bin" / "release"
sys.path.insert(0, str(SCRIPTS))

import program_audio_tones as pt  # noqa: E402

FS = 48000
LEVEL = 10 ** (-30 / 20)


def marker(n, rng, every_s=0.5):
    """cam2's QPSK marker: ten 442 Hz symbols, smoothed at the symbol edges, twice a second."""
    out = np.zeros(n)
    length = int(10 / 442 * FS)
    t = np.arange(length) / FS * 442
    frac = t % 1
    env = np.where(frac < .25, .5 - .5 * np.cos(frac / .25 * np.pi),
                   np.where(frac > .75, .5 - .5 * np.cos((1 - frac) / .25 * np.pi), 1.0))
    for s in range(FS // 4, n - length, int(every_s * FS)):
        phase = rng.integers(0, 4, 10)[np.minimum(t.astype(int), 9)] * np.pi / 2
        out[s:s + length] = .5 * env * np.sin(2 * np.pi * t + phase)
    return out


def track(seconds=20.0, level=LEVEL, noise_db=-75.0, seed=3, edit=None, tones=pt.TONES_HZ, glide=None):
    """The recorded program as the rig gave it on 24.12.2026: cam2's sound card wanders by up to 150 ppm, a limiter
    takes 10 dB off the tones at each marker; `edit` is applied to that, then the analogue noise. GLIDE = (at_s, by_s,
    within_s): the card's time moves by that much more, evenly."""
    rng = np.random.default_rng(seed)
    n = int(seconds * FS)
    t = np.arange(n) / FS
    t = t + 1e-6 * (3000 * np.sin(2 * np.pi * t / 60) / 6.3 * 3 + 3 * np.sin(2 * np.pi * 9 * t))
    if glide is not None:
        at, by, within = glide
        t = t - by * np.clip((np.arange(n) / FS - at) / within, 0.0, 1.0)
    marks = marker(n, rng)
    since = (np.arange(n) - FS // 4) % (FS // 2) / FS
    limiter = 10 ** (-10 / 20 * np.where(np.arange(n) >= FS // 4, np.exp(-since / .08), 0.0))
    x = limiter * sum(level * np.sin(2 * np.pi * f * t + i) for i, f in enumerate(tones)) + marks
    if edit is not None:
        x = edit(x)
    return x + 10 ** (noise_db / 20) * rng.standard_normal(len(x))


def hole(at_s, samples):
    def edit(x):
        x = x.copy()
        a = int(at_s * FS)
        x[a:a + samples] = 0
        return x
    return edit


def drop(at_s, samples):
    a = int(at_s * FS)
    return lambda x: np.concatenate([x[:a], x[a + samples:]])


def repeat(at_s, samples):
    a = int(at_s * FS)
    return lambda x: np.concatenate([x[:a], x[a - samples:a], x[a:]])


def test_a_clean_track_passes():
    v = pt.judge(track(60))
    assert v["verdict"] == "PASS", v
    assert v["events"] == [] and v["coverage"] > pt.MIN_COVERAGE


@pytest.mark.parametrize("samples", [5, 12, 48, 256, 4800, 48000])
def test_a_hole_fails_and_is_named(samples):
    v = pt.judge(track(edit=hole(8.45, samples)))
    assert v["verdict"] == "FAIL", v
    assert abs(v["events"][0]["at_s"] - 8.45) < 0.03


@pytest.mark.parametrize("edit", [drop, repeat])
@pytest.mark.parametrize("samples", [1, 16, 48, 96, 192, 256, 480, 912, 960, 1008])
def test_a_lost_or_repeated_block_without_silence_fails(edit, samples):
    v = pt.judge(track(edit=edit(8.45, samples)))
    assert v["verdict"] == "FAIL", v
    assert abs(v["events"][0]["at_s"] - 8.45) < 0.03


@pytest.mark.parametrize("by_s, within_s", [(3.4e-6, 0.005), (-3.4e-6, 0.005), (4.0e-6, 0.004)])
def test_a_glide_of_the_sound_cards_time_is_no_lost_sample(by_s, within_s):
    """28.12.2026, 19:14:07 CET: cam2's sound card moved by a sixth of a sample within 5 ms, and a release test failed for
    it. Both tones turn by the same angle then; no lost block does that."""
    v = pt.judge(track(glide=(8.45, by_s, within_s)))
    assert v["verdict"] == "PASS", v


def test_no_lost_block_of_a_size_in_use_looks_like_a_glide():
    """Why the pair is 17527 / 18428: 17500 and 18500 repeat together every 96 samples. A lost block turns the tones apart
    or both of them far."""
    n = np.array(sorted({b * k / fs for fs in (48000, 96000) for b in (48, 64, 128) for k in range(1, int(.04 * fs) // b + 1)}
                        | {k / fs for fs in (48000, 96000) for k in range(1, 49)}))

    def traces(tones):
        a, b = (np.exp(2j * np.pi * f * n) for f in tones)
        return np.abs(a * np.conj(b) - 1), np.sqrt(np.abs(a - 1) ** 2 + np.abs(b - 1) ** 2)
    apart, together = traces((17500, 18500))
    assert np.any((apart < 1e-9) & (together < 1e-9))
    apart, together = traces(pt.TONES_HZ)
    assert np.all((apart > 1.2 * pt.APART_MIN) | (together > 1.1 * pt.STEP_MIN))


@pytest.mark.parametrize("edit", [hole(8.257, 960), drop(8.257, 256)])
def test_a_big_fault_under_the_marker_fails(edit):
    """The marker sounds from 8.25 s on: clicks are not judged there, a hole and a big step are."""
    v = pt.judge(track(edit=edit))
    assert v["verdict"] == "FAIL" and abs(v["events"][0]["at_s"] - 8.257) < 0.03, v


def test_no_tones_is_never_a_pass():
    v = pt.judge(track(level=0.0))
    assert v["verdict"] == "UNKNOWN" and "tone" in v["reason"]


def test_one_missing_tone_is_never_a_pass():
    v = pt.judge(track(tones=(pt.TONES_HZ[0],)))
    assert v["verdict"] == "UNKNOWN"


def test_tones_that_stop_half_way_fail():
    v = pt.judge(track(edit=lambda x: np.concatenate([x[:10 * FS], np.zeros(10 * FS)])))
    assert v["verdict"] == "FAIL"


def test_a_covered_track_is_never_a_pass():
    """Loud foreign sound in the marker's band hides the tones' faults: not measured, so not passed."""
    n = 20 * FS
    loud = .3 * np.sin(2 * np.pi * 500 * np.arange(n) / FS)
    v = pt.judge(track() + loud)
    assert v["verdict"] != "PASS"


def write_raw(path, chans):
    """The sound as decode.sound() leaves it: float32, the channels interleaved."""
    np.stack(chans, 1).astype("<f4").tofile(path)


def run_cli(path, *extra):
    r = subprocess.run([sys.executable, str(SCRIPTS / "program_audio_tones.py"), str(path), *extra],
                       capture_output=True, text=True, check=False)
    return r.returncode, json.loads(r.stdout.strip().splitlines()[-1])


def test_each_channel_of_the_file_is_judged_alone(tmp_path):
    clean, bad = track(30), track(30, edit=hole(14.45, 12))
    for name, right, want in (("clean", clean, 0), ("bad", bad, 1)):
        write_raw(tmp_path / f"{name}.f32", [clean, right])
        rc, doc = run_cli(tmp_path / f"{name}.f32")
        assert rc == want, doc
    # the fault is only on the right channel: never a mix of both
    assert [c["verdict"] for c in doc["channels"]] == ["PASS", "FAIL"]


@pytest.mark.parametrize("content", [None, b"", b"\0" * 12], ids=["missing", "empty", "half-a-sample-of-stereo"])
def test_an_unreadable_file_is_unknown(tmp_path, content):
    if content is not None:
        (tmp_path / "x.f32").write_bytes(content)
    rc, doc = run_cli(tmp_path / "x.f32")
    assert rc == 2 and doc["verdict"] == "UNKNOWN" and doc["channels"][0]["reason"], doc
