"""The lease client's own harness, ported from camera-box's Rust tests at 50571bddc2 (#259 step 1).

camera-box tested `scripts/lib/rig-lease.sh` from three Rust files that run only bash against the
lib; their crate moves to vstack and its rig tests leave camera-box (vstack#72), so they live here
as pytest, one test per Rust test, the same assertions (rig/lease/PROVENANCE.md):
- `tests/harness_rig_lease.rs` (#830): acquire/release round trip, refusal naming a live foreign
  holder, stale reclaim by heartbeat or by a dead run, release never destroying another holder;
- `tests/harness_rig_lease_release_atomicity_857.rs` (#857): the release renames the lockdir aside
  before deleting it, proven with an `rm` shim that pins the worst instant;
- `tests/harness_rig_lease_holder_summary_atomicity_980.rs` (#970/#980): the holder summary reads
  holder.json once, proven with a `python3` shim that deletes it after the first call.
Every test points RIG_LEASE_DIR at its own temp dir; dev1's live lease is never touched.
"""
from __future__ import annotations

import json
import os
import pathlib
import shlex
import shutil
import subprocess
import time

LIB = pathlib.Path(__file__).resolve().parents[2] / "rig" / "lib" / "rig-lease.sh"


def _env(lease_dir, **extra):
    env = {k: v for k, v in os.environ.items() if not k.startswith(("RIG_LEASE_", "GITHUB_"))}
    env["RIG_LEASE_DIR"] = str(lease_dir)
    env.update(extra)
    return env


def _run_sourced(lease_dir, body, **extra):
    """Source the real lib, then run `body` (stdout and stderr kept apart)."""
    return subprocess.run(["bash", "-c", f'set -uo pipefail\n. "$SCRIPT"\n{body}'],
                          env=_env(lease_dir, SCRIPT=str(LIB), **extra), capture_output=True, text=True,
                          timeout=60)


def _seed_holder(lease_dir, repo, run_id, run_url, job, expected_release_at, heartbeat_age_s=0):
    """holder.json + heartbeat written directly, with a chosen heartbeat age."""
    lease_dir.mkdir(parents=True, exist_ok=True)
    (lease_dir / "holder.json").write_text(json.dumps({
        "repo": repo, "run_id": run_id, "run_url": run_url, "job": job,
        "acquired_at": "2026-07-27T19:00:00Z", "expected_release_at": expected_release_at}))
    hb = lease_dir / "heartbeat"
    hb.write_text("")
    if heartbeat_age_s:
        stamp = time.time() - heartbeat_age_s
        os.utime(hb, (stamp, stamp))


def _holder(lease_dir):
    return json.loads((lease_dir / "holder.json").read_text())


def _exec(path, text):
    path.write_text(text)
    path.chmod(0o755)


# --- harness_rig_lease.rs (#830) ------------------------------------------------------------------


def test_rig_lease_sh_exists():
    assert LIB.is_file(), LIB


def test_acquire_then_release_round_trip(tmp_path):
    lease = tmp_path / "lease"
    r = _run_sourced(lease, 'rig_lease_acquire "camera-box-repo" "run-1" "https://example/run/1" "full-path" '
                            '"2026-07-27T22:00:00Z"')
    assert r.returncode == 0, r.stdout + r.stderr
    assert "RIG_LEASE_ACQUIRED" in r.stdout, r.stdout
    assert (lease / "holder.json").exists() and (lease / "heartbeat").exists()
    h = _holder(lease)
    assert (h["repo"], h["run_id"]) == ("camera-box-repo", "run-1")
    r2 = _run_sourced(lease, 'rig_lease_release "run-1"')
    assert r2.returncode == 0, r2.stdout + r2.stderr
    assert not lease.exists(), "the lease dir must be gone after a matching-run_id release"


def test_refuses_while_held_by_live_foreign_holder_and_names_it(tmp_path):
    lease = tmp_path / "lease"
    _seed_holder(lease, "zbynekdrlik/restreamer", "999", "https://github.com/zbynekdrlik/restreamer/actions/runs/999",
                 "e2e-obs-to-youtube", "2026-07-27T23:00:00Z")
    r = _run_sourced(lease, 'rig_lease_acquire "camera-box" "run-2" "https://example/run/2" "full-path" '
                            '"2026-07-27T22:30:00Z"')
    assert r.returncode == 1, r.stdout + r.stderr
    assert "RIG_LEASE_HELD_BY=zbynekdrlik/restreamer#999" in r.stdout, r.stdout
    assert "expected_release_at=2026-07-27T23:00:00Z" in r.stdout, r.stdout
    assert _holder(lease)["run_id"] == "999", "a refused acquire must never mutate the existing lease"


def test_stale_by_heartbeat_is_reclaimed_loudly(tmp_path):
    lease = tmp_path / "lease"
    _seed_holder(lease, "zbynekdrlik/restreamer", "111", "https://github.com/zbynekdrlik/restreamer/actions/runs/111",
                 "e2e-fb-push", "2026-07-27T20:00:00Z", heartbeat_age_s=99999)
    r = _run_sourced(lease, 'rig_lease_acquire "camera-box" "run-3" "https://example/run/3" "full-path" '
                            '"2026-07-27T23:30:00Z" 100')
    assert r.returncode == 0, r.stdout + r.stderr
    assert "RIG_LEASE_RECLAIMED" in r.stdout, r.stdout
    assert "::warning" in r.stderr and "#830" in r.stderr, r.stderr
    h = _holder(lease)
    assert (h["repo"], h["run_id"]) == ("camera-box", "run-3")


def test_stale_by_dead_holder_run_status_is_reclaimed_even_with_fresh_heartbeat(tmp_path):
    lease = tmp_path / "lease"
    _seed_holder(lease, "zbynekdrlik/restreamer", "222", "https://github.com/zbynekdrlik/restreamer/actions/runs/222",
                 "e2e-streaming-test", "2026-07-27T23:00:00Z")
    checker = tmp_path / "fake_status_checker.sh"
    _exec(checker, "#!/usr/bin/env bash\necho not_in_progress\n")
    r = _run_sourced(lease, 'rig_lease_acquire "camera-box" "run-4" "https://example/run/4" "full-path" '
                            '"2026-07-27T23:45:00Z" 5400', RIG_LEASE_RUN_STATUS_CMD=str(checker))
    assert r.returncode == 0, r.stdout + r.stderr
    assert "RIG_LEASE_RECLAIMED" in r.stdout, r.stdout


def test_unknown_run_status_with_fresh_heartbeat_is_never_reclaimed(tmp_path):
    lease = tmp_path / "lease"
    _seed_holder(lease, "zbynekdrlik/restreamer", "333", "https://github.com/zbynekdrlik/restreamer/actions/runs/333",
                 "e2e-obs-to-youtube", "2026-07-27T23:00:00Z")
    r = _run_sourced(lease, 'rig_lease_acquire "camera-box" "run-5" "https://example/run/5" "full-path" '
                            '"2026-07-27T23:45:00Z"')
    assert r.returncode == 1, r.stdout + r.stderr
    assert "RIG_LEASE_HELD_BY=zbynekdrlik/restreamer#333" in r.stdout, r.stdout


def test_release_never_destroys_a_different_holders_lease(tmp_path):
    lease = tmp_path / "lease"
    _seed_holder(lease, "camera-box", "theirs", "https://example/run/theirs", "full-path", "2026-07-27T23:00:00Z")
    r = _run_sourced(lease, 'rig_lease_release "ours"')
    assert r.returncode == 0, r.stdout + r.stderr
    assert (lease / "holder.json").exists(), "a mismatched release must leave the holder's lease intact"
    assert _holder(lease)["run_id"] == "theirs"


def test_release_of_absent_lease_is_a_safe_noop(tmp_path):
    r = _run_sourced(tmp_path / "never-created", 'rig_lease_release "whatever"')
    assert r.returncode == 0, r.stdout + r.stderr


# --- harness_rig_lease_release_atomicity_857.rs (#857) --------------------------------------------


def _release_setup(tmp_path):
    """An `rm` shim on PATH: for a path under the lease dir it deletes holder.json + heartbeat first,
    records whether the ACTIVE lease dir is then present without holder.json (TORN), optionally lets
    a concurrent acquirer run at that instant, then deletes the dir. Any other `rm` passes through."""
    lease, probe, acq_out = tmp_path / "lease", tmp_path / "probe", tmp_path / "acq_out"
    shim_dir = tmp_path / "shim"
    shim_dir.mkdir()
    real_rm = shutil.which("rm")
    assert real_rm, "rm must be on PATH"
    clean_path = os.environ["PATH"]
    q = shlex.quote
    _exec(shim_dir / "rm", f"""#!/usr/bin/env bash
target="${{@: -1}}"
if [ -z "${{SHIM_PASSTHROUGH:-}}" ] && [[ "$target" == "$RIG_LEASE_DIR"* ]]; then
  {q(real_rm)} -f "$target/holder.json" "$target/heartbeat" 2>/dev/null
  if [ -d "$RIG_LEASE_DIR" ] && [ ! -f "$RIG_LEASE_DIR/holder.json" ]; then echo TORN >> {q(str(probe))}; fi
  if [ -n "${{ACQUIRE_DURING:-}}" ]; then
    PATH={q(clean_path)} SHIM_PASSTHROUGH=1 bash -c 'set -uo pipefail; . "$1"; rig_lease_acquire "camera-box" "new" "https://example/run/new" "full-path" "2099-01-01T00:00:00Z"' _ {q(str(LIB))} > {q(str(acq_out))} 2>&1
  fi
  {q(real_rm)} -rf "$target"
else
  {q(real_rm)} "$@"
fi
""")
    return lease, probe, acq_out, f"{shim_dir}:{clean_path}"


def _release(lease, path_env, run_id, acquire_during=False):
    extra = {"PATH": path_env}
    if acquire_during:
        extra["ACQUIRE_DURING"] = "1"
    r = _run_sourced(lease, f"rig_lease_release {shlex.quote(run_id)}", **extra)
    assert r.returncode == 0, r.stdout + r.stderr


def _seed_old(lease):
    _seed_holder(lease, "camera-box", "old", "https://example/run/old", "full-path", "2099-01-01T00:00:00Z")


def test_release_never_exposes_a_holderless_lease_dir(tmp_path):
    lease, probe, _, path_env = _release_setup(tmp_path)
    _seed_old(lease)
    _release(lease, path_env, "old")
    torn = probe.read_text() if probe.exists() else ""
    assert "TORN" not in torn, "#857: the active lease dir must never be present without holder.json"
    assert not lease.exists(), "the lease dir must be gone after a matching-run_id release"


def test_release_never_destroys_a_concurrently_acquired_lease(tmp_path):
    lease, _, acq_out, path_env = _release_setup(tmp_path)
    _seed_old(lease)
    _release(lease, path_env, "old", acquire_during=True)
    acq = acq_out.read_text() if acq_out.exists() else ""
    assert "RIG_LEASE_ACQUIRED" in acq or "RIG_LEASE_RECLAIMED" in acq, acq
    assert _holder(lease)["run_id"] == "new", f"#857: the new holder's lease must survive the release: {acq}"


# --- harness_rig_lease_holder_summary_atomicity_980.rs (#970/#980) --------------------------------


def test_holder_summary_is_atomic_under_a_concurrent_delete(tmp_path):
    run_id, run_url = "888", "https://github.com/zbynekdrlik/restreamer/actions/runs/888"
    job, exp = "e2e-obs-to-youtube", "2099-01-01T00:00:00Z"
    lease = tmp_path / "lease"
    lease.mkdir()
    holder = lease / "holder.json"
    holder.write_text(json.dumps({"repo": "zbynekdrlik/restreamer", "run_id": run_id, "run_url": run_url,
                                  "job": job, "acquired_at": "2026-07-27T18:00:00Z", "expected_release_at": exp}))
    # a python3 shim that runs the real interpreter, then deletes holder.json right after its FIRST call
    shim_dir, counter = tmp_path / "shim", tmp_path / "py_calls"
    shim_dir.mkdir()
    real_py = shutil.which("python3")
    assert real_py, "python3 must be on PATH"
    q = shlex.quote
    _exec(shim_dir / "python3", f"""#!/usr/bin/env bash
n="$(cat {q(str(counter))} 2>/dev/null || echo 0)"
echo $((n+1)) > {q(str(counter))}
{q(real_py)} "$@"; rc=$?
[ "$n" -eq 0 ] && rm -f {q(str(holder))}
exit $rc
""")
    r = subprocess.run(["bash", "-c", '. "$1"; rig_lease_holder_summary', "_", str(LIB)],
                       env=_env(lease, PATH=f"{shim_dir}:{os.environ['PATH']}"), capture_output=True, text=True,
                       timeout=60)
    assert r.stdout.strip() == (f"zbynekdrlik/restreamer#{run_id} run_url={run_url} job={job} "
                                f"expected_release_at={exp}"), r.stdout + r.stderr
