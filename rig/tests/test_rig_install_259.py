"""dcontroller#259 step 1 -- rig/install.sh installs the rig/ tree of a git TAG, never the working tree.

Each test builds its own git repository with a tag in a temp dir and runs the REAL install.sh with a
temp HOME and a temp release root (RIG_LIVE_ROOT; #293: the default is the shared /opt/rig-live, which
the dcontroller account can write, so no test ever installs without a temp root, conftest included).
The one thing replaced is systemctl (a fake that records its arguments): CI has no user manager, and
the install must only ever ask it for `--user daemon-reload`.
"""
from __future__ import annotations

import os
import pathlib
import re
import shutil
import stat
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
INSTALL = ROOT / "rig" / "install.sh"

FAKE_SYSTEMCTL = """#!/usr/bin/env bash
set -euo pipefail
printf '%s\\n' "$*" >> "$FAKE_SYSTEMCTL_LOG"
exit "${FAKE_SYSTEMCTL_RC:-0}"
"""


def _git(repo, *args):
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
    env.update(GIT_CONFIG_NOSYSTEM="1", HOME=str(repo.parent), GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@t",
               GIT_COMMITTER_NAME="t", GIT_COMMITTER_EMAIL="t@t")
    return subprocess.run(["git", "-C", str(repo), *args], env=env, check=True, capture_output=True,
                          text=True).stdout.strip()


def _write(repo, rel, text, executable=False):
    p = repo / rel
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(text)
    if executable:
        p.chmod(0o755)


def _commit_and_tag(repo, tag, message="c"):
    _git(repo, "add", "-A")
    _git(repo, "commit", "-q", "-m", message)
    _git(repo, "tag", tag)
    return _git(repo, "rev-parse", "HEAD")


def _repo(tmp_path):
    repo = tmp_path / "src"
    repo.mkdir()
    _git(repo, "init", "-q", "-b", "main")
    _write(repo, "rig/README.md", "rig v1\n")
    _write(repo, "rig/lease/server.py", "print('v1')\n")
    _write(repo, "rig/bin/run.sh", "#!/usr/bin/env bash\necho v1\n", executable=True)
    _write(repo, "rig/units/demo.service", "[Service]\nExecStart=/opt/rig-live/current/bin/run.sh\n")
    _write(repo, "crates/other.txt", "not rig\n")
    _commit_and_tag(repo, "v1")
    return repo


class Box:
    """A temp HOME, a temp release root plus the fake systemctl, and a runner for install.sh."""

    def __init__(self, tmp_path, repo):
        self.repo = repo
        self.home = tmp_path / "home"
        self.home.mkdir()
        self.sysctl_log = tmp_path / "systemctl.log"
        fake = tmp_path / "fake-systemctl"
        fake.write_text(FAKE_SYSTEMCTL)
        fake.chmod(0o755)
        self.fake = fake
        self.live = tmp_path / "opt" / "rig-live"
        self.units = self.home / ".config" / "systemd" / "user"

    def run(self, *args, systemctl_rc=0, script=INSTALL, repo_args=None, main_ref="refs/heads/main",
            root=True, umask=None):
        env = {k: v for k, v in os.environ.items() if not k.startswith(("GIT_", "XDG_", "RIG_"))}
        env.update(HOME=str(self.home), GIT_CONFIG_NOSYSTEM="1", RIG_INSTALL_SYSTEMCTL=str(self.fake),
                   FAKE_SYSTEMCTL_LOG=str(self.sysctl_log), FAKE_SYSTEMCTL_RC=str(systemctl_rc))
        if root:
            env["RIG_LIVE_ROOT"] = str(self.live)
        repo_args = ["--repo", str(self.repo)] if repo_args is None else repo_args
        ref_args = [] if main_ref is None else ["--main-ref", main_ref]
        # The temp repo has no origin, so its local main stands in for origin/main.
        return subprocess.run(["bash", str(script), *repo_args, *ref_args, *args], env=env,
                              capture_output=True, text=True, timeout=60,
                              preexec_fn=None if umask is None else (lambda: os.umask(umask)))

    def systemctl_calls(self):
        return self.sysctl_log.read_text().splitlines() if self.sysctl_log.exists() else []


def _box(tmp_path):
    return Box(tmp_path, _repo(tmp_path))


def test_the_tag_is_installed_never_the_working_tree(tmp_path):
    box = _box(tmp_path)
    _write(box.repo, "rig/lease/server.py", "print('uncommitted edit')\n")
    _write(box.repo, "rig/lease/untracked.py", "print('untracked')\n")
    r = box.run("v1")
    assert r.returncode == 0, r.stderr
    rel = box.live / "v1"
    assert (rel / "lease" / "server.py").read_text() == "print('v1')\n"
    assert not (rel / "lease" / "untracked.py").exists()
    assert sorted(p.relative_to(rel).as_posix() for p in rel.rglob("*") if p.is_file()) == [
        "README.md", "bin/run.sh", "lease/server.py", "units/demo.service"], "only rig/, its prefix stripped"


def test_current_points_at_the_tag_and_the_units_are_copied_and_reloaded_only(tmp_path):
    box = _box(tmp_path)
    r = box.run("v1")
    assert r.returncode == 0, r.stderr
    assert os.readlink(box.live / "current") == "v1", "a relative link, so the prefix can move"
    assert (box.live / "current" / "bin" / "run.sh").read_text() == "#!/usr/bin/env bash\necho v1\n"
    assert (box.units / "demo.service").read_text() == "[Service]\nExecStart=/opt/rig-live/current/bin/run.sh\n"
    assert box.systemctl_calls() == ["--user daemon-reload"], "never enable, start or restart a unit"
    log = (box.live / "install.log").read_text()
    assert re.search(r"tag=v1 commit=[0-9a-f]{40} installed previous=none", log), log
    # five installs in a day left the server, and with it the rig test, on the first one's code (dcontroller#329)
    last = (r.stdout + r.stderr).strip().splitlines()[-1]
    assert "NEXT:" in last and last.endswith("systemctl --user restart rig-lease-server"), last


def test_the_release_is_read_only_and_keeps_the_exec_bit(tmp_path):
    box = _box(tmp_path)
    assert box.run("v1").returncode == 0
    rel = box.live / "v1"
    for p in [rel, *rel.rglob("*")]:
        assert not p.stat().st_mode & (stat.S_IWUSR | stat.S_IWGRP | stat.S_IWOTH), p
    assert (rel / "bin" / "run.sh").stat().st_mode & stat.S_IXUSR
    assert not (rel / "lease" / "server.py").stat().st_mode & stat.S_IXUSR


def test_the_release_is_world_readable_and_read_only_whatever_the_umask(tmp_path):
    """#293: camera-box (newlevel) and the peers' CI source the lease client from the shared root, so a
    release is dirs 0555, files 0444, executables 0555, never the installing account's umask (0500 / 0400
    under umask 077, which only this account could read)."""
    box = _box(tmp_path)
    r = box.run("v1", umask=0o077)
    assert r.returncode == 0, r.stderr
    rel = box.live / "v1"
    modes = {p.relative_to(rel).as_posix() or ".": stat.S_IMODE(p.stat().st_mode) for p in [rel, *rel.rglob("*")]}
    assert modes == {".": 0o555, "README.md": 0o444, "bin": 0o555, "bin/run.sh": 0o555, "lease": 0o555,
                     "lease/server.py": 0o444, "units": 0o555, "units/demo.service": 0o444}, modes
    assert stat.S_IMODE(box.live.stat().st_mode) == 0o755, "a root the install makes is world-readable too"


def test_a_release_others_cannot_read_fails_its_verification(tmp_path):
    box = _box(tmp_path)
    assert box.run("v1").returncode == 0
    (box.live / "v1" / "lease" / "server.py").chmod(0o400)
    (box.live / "v1" / "bin" / "run.sh").chmod(0o500)
    (box.live / "v1" / "bin").chmod(0o500)
    (box.live / "v1").chmod(0o500)
    r = box.run("v1")
    assert r.returncode == 1, r.stderr
    for line in ("mode 400 ./lease/server.py", "mode 500 ./bin/run.sh", "mode 500 ./bin", "mode 500 ."):
        assert line + "\n" in r.stderr, (line, r.stderr)
    assert box.systemctl_calls() == ["--user daemon-reload"], "a refused install reloads nothing"


def test_a_setgid_root_never_leaves_its_bit_on_the_release(tmp_path):
    """GNU chmod keeps a directory's setgid bit on a plain numeric mode: under a setgid root a release made
    2555 would pass the first install and fail every verification after it."""
    box = _box(tmp_path)
    box.live.mkdir(parents=True)
    box.live.chmod(0o2755)
    r = box.run("v1")
    assert r.returncode == 0, r.stderr
    rel = box.live / "v1"
    for p in [rel, *rel.rglob("*")]:
        assert stat.S_IMODE(p.stat().st_mode) in (0o555, 0o444), (p, oct(p.stat().st_mode))
    r = box.run("v1")
    assert r.returncode == 0 and "already installed and matches the tag: reused" in r.stderr, r.stderr


def test_a_root_other_accounts_cannot_read_is_refused_before_anything_is_installed(tmp_path):
    """The root is shared: a root without read and search for others hides every release from the lease
    users. The install says so and installs nothing (airuleset makes /opt/rig-live 0755)."""
    box = _box(tmp_path)
    box.live.mkdir(parents=True)
    box.live.chmod(0o750)
    r = box.run("v1")
    assert r.returncode == 1 and "not readable by other accounts" in r.stderr, r.stderr
    assert not (box.live / "v1").exists() and box.systemctl_calls() == []
    r = box.run("--dry-run", "v1")
    assert r.returncode == 1 and "not readable by other accounts" in r.stderr, r.stderr


def test_the_default_root_is_the_shared_opt_rig_live_and_rig_live_root_moves_it(tmp_path):
    """The default is the shared /opt/rig-live (#293), read here only by a dry run: no test installs there.
    RIG_LIVE_ROOT moves the root, --prefix wins over both; ~/rig-live is retired."""
    box = _box(tmp_path)
    _git(box.repo, "tag", "dry-run-only-293")  # a name no release on dev1 has: the dry run only reads
    r = box.run("--dry-run", "dry-run-only-293", root=False)
    assert r.returncode == 0, r.stderr
    assert "prefix=/opt/rig-live " in r.stderr, r.stderr
    assert "would point /opt/rig-live/current at dry-run-only-293" in r.stderr, r.stderr
    r = box.run("--dry-run", "v1")
    assert f"prefix={box.live} " in r.stderr, r.stderr
    other = tmp_path / "other-root"
    r = box.run("--prefix", str(other), "v1")
    assert r.returncode == 0, r.stderr
    assert os.readlink(other / "current") == "v1" and not box.live.exists()
    assert not (box.home / "rig-live").exists()


def test_a_new_tag_moves_current_and_keeps_the_old_release(tmp_path):
    box = _box(tmp_path)
    assert box.run("v1").returncode == 0
    _write(box.repo, "rig/lease/server.py", "print('v2')\n")
    _write(box.repo, "rig/units/demo.service", "[Service]\nExecStart=/opt/rig-live/current/bin/run.sh --v2\n")
    _commit_and_tag(box.repo, "v2")
    r = box.run("v2")
    assert r.returncode == 0, r.stderr
    assert os.readlink(box.live / "current") == "v2"
    assert (box.live / "v1" / "lease" / "server.py").read_text() == "print('v1')\n"
    assert (box.live / "current" / "lease" / "server.py").read_text() == "print('v2')\n"
    assert "--v2" in (box.units / "demo.service").read_text()
    assert "current: v1 -> v2" in r.stderr
    assert box.systemctl_calls() == ["--user daemon-reload"] * 2


def test_installing_the_same_tag_again_reuses_the_verified_release(tmp_path):
    box = _box(tmp_path)
    assert box.run("v1").returncode == 0
    r = box.run("v1")
    assert r.returncode == 0, r.stderr
    assert "already installed and matches the tag: reused" in r.stderr
    assert "unit demo.service unchanged" in r.stderr


def test_a_dry_run_changes_nothing(tmp_path):
    box = _box(tmp_path)
    r = box.run("--dry-run", "v1")
    assert r.returncode == 0, r.stderr
    assert "would copy units/demo.service" in r.stderr and "nothing changed" in r.stderr
    assert not box.live.exists() and not box.units.exists()
    assert box.systemctl_calls() == []


def test_a_branch_a_commit_or_a_missing_tag_is_refused(tmp_path):
    box = _box(tmp_path)
    head = _git(box.repo, "rev-parse", "HEAD")
    for ref in ("main", head, "v9"):
        r = box.run(ref)
        assert r.returncode == 1, (ref, r.stderr)
        assert f"no tag '{ref}'" in r.stderr
    assert not box.live.exists() and box.systemctl_calls() == []


def test_a_bad_tag_name_is_refused(tmp_path):
    box = _box(tmp_path)
    for ref in ("current", "../v1", ".hidden", "v1/x"):
        r = box.run(ref)
        assert r.returncode == 1, (ref, r.stderr)
        assert "refusing tag name" in r.stderr
    assert not box.live.exists()


def test_a_tag_without_rig_is_refused(tmp_path):
    repo = tmp_path / "src"
    repo.mkdir()
    _git(repo, "init", "-q", "-b", "main")
    _write(repo, "crates/other.txt", "x\n")
    _commit_and_tag(repo, "v0")
    box = Box(tmp_path, repo)
    r = box.run("v0")
    assert r.returncode == 1 and "has no rig/ tree" in r.stderr, r.stderr
    assert not box.live.exists()


def test_a_changed_installed_release_is_never_reused_or_overwritten(tmp_path):
    box = _box(tmp_path)
    assert box.run("v1").returncode == 0
    target = box.live / "v1" / "lease" / "server.py"
    target.chmod(0o644)
    target.write_text("print('edited in place')\n")
    r = box.run("v1")
    assert r.returncode == 1, r.stderr
    assert "differs from tag v1" in r.stderr and "lease/server.py" in r.stderr
    assert target.read_text() == "print('edited in place')\n", "the install never overwrites a release"
    assert box.systemctl_calls() == ["--user daemon-reload"], "a refused install reloads nothing"


def test_an_extra_file_in_an_installed_release_fails_its_verification(tmp_path):
    box = _box(tmp_path)
    assert box.run("v1").returncode == 0
    lease = box.live / "v1" / "lease"
    lease.chmod(0o755)
    (lease / "planted.py").write_text("print('planted')\n")
    r = box.run("v1")
    assert r.returncode == 1 and "lease/planted.py" in r.stderr, r.stderr


def test_a_failing_daemon_reload_fails_the_install(tmp_path):
    box = _box(tmp_path)
    r = box.run("v1", systemctl_rc=3)
    assert r.returncode == 1
    assert "daemon-reload' failed" in r.stderr
    after_start = (box.live / "install.log").read_text().split("start\n", 1)[1]
    assert "installed" not in after_start and "failed rc=1" in after_start, after_start


def test_a_tag_that_is_not_on_main_is_refused(tmp_path):
    box = _box(tmp_path)
    _git(box.repo, "checkout", "-q", "-b", "dev")
    _write(box.repo, "rig/lease/server.py", "print('dev only')\n")
    _commit_and_tag(box.repo, "v2-dev")
    r = box.run("v2-dev")
    assert r.returncode == 1 and "is not on refs/heads/main" in r.stderr, r.stderr
    assert not box.live.exists()


def test_without_the_main_ref_nothing_is_installed(tmp_path):
    box = _box(tmp_path)
    r = box.run("v1", main_ref=None)
    assert r.returncode == 1 and "no refs/remotes/origin/main" in r.stderr, r.stderr
    assert not box.live.exists()


def test_a_symlink_in_the_tag_is_refused(tmp_path):
    box = _box(tmp_path)
    (box.repo / "rig" / "lease" / "link.py").symlink_to("server.py")
    _commit_and_tag(box.repo, "v2")
    r = box.run("v2")
    assert r.returncode == 1 and "not a plain file" in r.stderr and "lease/link.py" in r.stderr, r.stderr
    assert not (box.live / "v2").exists()


def test_a_lost_exec_bit_in_an_installed_release_fails_its_verification(tmp_path):
    box = _box(tmp_path)
    assert box.run("v1").returncode == 0
    (box.live / "v1" / "bin" / "run.sh").chmod(0o444)
    r = box.run("v1")
    assert r.returncode == 1 and "bin/run.sh" in r.stderr, r.stderr


def test_a_release_made_writable_fails_its_verification(tmp_path):
    box = _box(tmp_path)
    assert box.run("v1").returncode == 0
    (box.live / "v1" / "README.md").chmod(0o644)
    r = box.run("v1")
    assert r.returncode == 1 and "writable README.md" in r.stderr, r.stderr


def test_an_empty_directory_in_an_installed_release_fails_its_verification(tmp_path):
    box = _box(tmp_path)
    assert box.run("v1").returncode == 0
    (box.live / "v1").chmod(0o755)
    (box.live / "v1" / "stray").mkdir()
    r = box.run("v1")
    assert r.returncode == 1 and "empty directory stray" in r.stderr, r.stderr


def test_a_dry_run_over_an_installed_release_tells_reuse_from_refusal(tmp_path):
    box = _box(tmp_path)
    assert box.run("v1").returncode == 0
    r = box.run("--dry-run", "v1")
    assert r.returncode == 0 and "matches the tag: would reuse it" in r.stderr, r.stderr
    target = box.live / "v1" / "lease" / "server.py"
    target.chmod(0o644)
    target.write_text("print('edited in place')\n")
    r = box.run("--dry-run", "v1")
    assert r.returncode == 1 and "the install would refuse" in r.stderr, r.stderr
    assert box.systemctl_calls() == ["--user daemon-reload"]


def test_a_symlinked_release_dir_is_refused(tmp_path):
    box = _box(tmp_path)
    elsewhere = tmp_path / "elsewhere"
    elsewhere.mkdir()
    box.live.mkdir(parents=True)
    (box.live / "v1").symlink_to(elsewhere)
    r = box.run("v1")
    assert r.returncode == 1 and "is a symlink" in r.stderr, r.stderr
    assert not (box.live / "current").exists()


def test_a_current_that_is_not_a_link_is_refused_before_anything_is_installed(tmp_path):
    box = _box(tmp_path)
    (box.live / "current").mkdir(parents=True)
    r = box.run("v1")
    assert r.returncode == 1 and "is not a link" in r.stderr, r.stderr
    assert not (box.live / "v1").exists() and box.systemctl_calls() == []


def test_the_default_repo_is_the_one_the_script_lives_in(tmp_path):
    box = _box(tmp_path)
    script = box.repo / "rig" / "install.sh"
    script.write_text(INSTALL.read_text())
    r = box.run("v1", script=script, repo_args=[])
    assert r.returncode == 0, r.stderr
    assert f"repo={box.repo} " in r.stderr
    assert (box.live / "v1" / "lease" / "server.py").read_text() == "print('v1')\n"


def test_a_running_release_resolves_its_own_files_never_through_current(tmp_path):
    """The units run through /opt/rig-live/current. After an install moves `current`, a service still
    running must keep its own release's bash client and resource table, never mix in the next one:
    the lease's modules resolve their directory with realpath."""
    rel = tmp_path / "rig-live" / "v1"
    for part in ("lease", "lib", "bin", "facts", "watch"):  # #259 step 3: the server imports bin/rig_test_store.py
        shutil.copytree(ROOT / "rig" / part, rel / part, ignore=shutil.ignore_patterns("__pycache__"))
    (tmp_path / "rig-live" / "current").symlink_to("v1")
    lease = tmp_path / "rig-live" / "current" / "lease"
    env = {k: v for k, v in os.environ.items() if not k.startswith("RIG_")}

    def probe(code):
        return subprocess.run([sys.executable, "-c", code], capture_output=True, text=True, check=True,
                              env=env).stdout.splitlines()

    # the server puts its own release's directory first on sys.path
    server = probe("import importlib.util, sys\n"
                   f"spec = importlib.util.spec_from_file_location('srv', {str(lease / 'rig-lease-server.py')!r})\n"
                   "spec.loader.exec_module(importlib.util.module_from_spec(spec))\n"
                   "print(sys.path[0])\n")
    # the modules, even when imported through `current`, name their own release's client and table
    modules = probe("import sys\n"
                    f"sys.path.insert(0, {str(lease)!r})\n"
                    "import rig_lease_write, rig_lease_resources\n"
                    "print(rig_lease_write.LIB); print(rig_lease_resources.DEFAULT_TABLE)\n")
    # the lease watch, started through `current`, takes its decision and the lease's modules from its own release
    watch = probe("import sys\n"
                  f"sys.path.insert(0, {str(lease.parent / 'watch')!r})\n"
                  "import rig_lease_watch as w\n"
                  "print(sys.path[0]); print(sys.path[1]); print(w.rsc.__file__)\n")
    alarms = probe("import sys\n"
                   f"sys.path.insert(0, {str(lease.parent / 'watch')!r})\n"
                   "import rig_alarm_watch as w\n"
                   "print(w.decision.__file__); print(w.rig_http.__file__); print(w.store.VENUES)\n")
    real = str(rel.resolve())
    assert len(server) == 1 and len(modules) == 2 and len(watch) == 3 and len(alarms) == 3, (server, modules, watch)
    for p in server + modules + watch + alarms:
        assert p.startswith(real + os.sep) and f"{os.sep}current{os.sep}" not in p, (p, real)
    assert pathlib.Path(modules[0]).resolve() == (rel / "lib" / "rig-lease.sh").resolve()


def test_the_repo_units_run_from_the_installed_release():
    """Every unit in rig/units/ starts a file of the installed release in the shared root
    (/opt/rig-live/current/..., #293) that exists in rig/, never a checkout path or the retired ~/rig-live."""
    units = sorted((ROOT / "rig" / "units").glob("*.service"))
    assert units, "rig/units/ has no unit"
    for unit in units:
        execs = [ln.split("=", 1)[1] for ln in unit.read_text().splitlines() if ln.startswith("ExecStart=")]
        assert execs, unit.name
        for line in execs:
            paths = re.findall(r"/opt/rig-live/current/(\S+)", line)
            assert paths, f"{unit.name}: ExecStart does not run from the installed release: {line}"
            for rel in paths:
                assert (ROOT / "rig" / rel).is_file(), f"{unit.name}: {rel} is not in rig/"
            assert "devel/" not in line and "%h/rig-live" not in line, f"{unit.name}: {line}"
