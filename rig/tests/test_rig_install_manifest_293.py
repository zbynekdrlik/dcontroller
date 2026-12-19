"""dcontroller#293 -- the per-release sha256 manifest beside each installed release.

The trust boundary of /opt/rig-live (ROZHODNUTÉ 19.12.2026, airuleset comment 7861304389, camera-box
comment 7861304202): each caller pins a tag and the sha256 of every file it sources or runs in its own
repo, copies /opt/rig-live/<tag>/ into a dir it owns, verifies there and runs only that copy.
dcontroller keeps tags immutable and publishes, beside each release, the manifest the callers copy
their pins from: /opt/rig-live/<tag>.sha256, `sha256sum` lines with paths below the release root.

The real install.sh runs against a temp git repo and a temp release root (the Box of
test_rig_install_259); nothing here touches /opt/rig-live.
"""
from __future__ import annotations

import hashlib
import shutil
import stat
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_rig_install_259 import _box, _commit_and_tag, _write  # noqa: E402  (the install's temp box)


def _sha(p: Path) -> str:
    return hashlib.sha256(p.read_bytes()).hexdigest()


def _lines(manifest: Path) -> dict:
    out = {}
    for line in manifest.read_text().splitlines():
        digest, sep, path = line.partition("  ")
        assert sep and len(digest) == 64, f"not a sha256sum line: {line!r}"
        out[path] = digest
    return out


def test_the_install_publishes_the_releases_sha256_of_every_file_beside_it(tmp_path):
    box = _box(tmp_path)
    r = box.run("v1")
    assert r.returncode == 0, r.stderr
    manifest = box.live / "v1.sha256"
    rel = box.live / "v1"
    files = sorted(p.relative_to(rel).as_posix() for p in rel.rglob("*") if p.is_file())
    lines = _lines(manifest)
    assert sorted(lines) == files, "every file of the release, nothing else, no ./ prefix"
    assert list(lines) == sorted(lines), "sorted by path, so two installs of one tag write the same bytes"
    for path, digest in lines.items():
        assert digest == _sha(rel / path), path
    # A caller's own check is `sha256sum -c` from the copy's root.
    check = subprocess.run(["sha256sum", "--strict", "-c", str(manifest)], cwd=rel, capture_output=True, text=True)
    assert check.returncode == 0, check.stdout + check.stderr
    mode = stat.S_IMODE(manifest.stat().st_mode)
    assert mode == 0o444, oct(mode)
    assert "manifest" in r.stderr and str(manifest) in r.stderr


def test_the_manifest_is_published_before_current_moves(tmp_path):
    box = _box(tmp_path)
    r = box.run("v1")
    assert r.returncode == 0, r.stderr
    log = r.stderr
    assert log.index(str(box.live / "v1.sha256")) < log.index("current: none -> v1"), log


def test_a_reinstall_keeps_the_manifest_and_a_release_installed_before_it_gets_one(tmp_path):
    box = _box(tmp_path)
    assert box.run("v1").returncode == 0
    manifest = box.live / "v1.sha256"
    first = manifest.read_bytes()
    r = box.run("v1")
    assert r.returncode == 0, r.stderr
    assert manifest.read_bytes() == first
    # A release installed by an older install.sh has no manifest: the next install of its tag writes it.
    manifest.chmod(0o644)
    manifest.unlink()
    r = box.run("v1")
    assert r.returncode == 0, r.stderr
    assert manifest.read_bytes() == first


def test_a_changed_manifest_is_never_overwritten_and_refuses_the_install(tmp_path):
    box = _box(tmp_path)
    assert box.run("v1").returncode == 0
    manifest = box.live / "v1.sha256"
    manifest.chmod(0o644)
    edited = manifest.read_text().replace(_sha(box.live / "v1" / "README.md"), "0" * 64)
    manifest.write_text(edited)
    r = box.run("v1")
    assert r.returncode == 1, r.stderr
    assert "v1.sha256" in r.stderr and "differs" in r.stderr
    assert manifest.read_text() == edited, "a published manifest is never changed in place"


def test_each_tag_has_its_own_manifest(tmp_path):
    box = _box(tmp_path)
    assert box.run("v1").returncode == 0
    _write(box.repo, "rig/lease/server.py", "print('v2')\n")
    _commit_and_tag(box.repo, "v2")
    assert box.run("v2").returncode == 0
    v1, v2 = _lines(box.live / "v1.sha256"), _lines(box.live / "v2.sha256")
    assert v1["lease/server.py"] == _sha(box.live / "v1" / "lease" / "server.py")
    assert v2["lease/server.py"] == _sha(box.live / "v2" / "lease" / "server.py")
    assert v1["lease/server.py"] != v2["lease/server.py"]
    assert v1["README.md"] == v2["README.md"]


def test_a_dry_run_says_the_manifest_and_writes_none(tmp_path):
    box = _box(tmp_path)
    r = box.run("--dry-run", "v1")
    assert r.returncode == 0, r.stderr
    assert "v1.sha256" in r.stderr
    assert not (box.live / "v1.sha256").exists()


def _stale_manifest_without_its_release(box):
    """A manifest left beside a tag whose release is not installed (moved aside), its content not the tag's."""
    assert box.run("v1").returncode == 0
    manifest = box.live / "v1.sha256"
    manifest.chmod(0o644)
    manifest.write_text(manifest.read_text().replace(_sha(box.live / "v1" / "README.md"), "0" * 64))
    rel = box.live / "v1"
    for p in [rel, *rel.rglob("*")]:
        if p.is_dir():
            p.chmod(0o755)
    shutil.rmtree(rel)
    (box.live / "current").unlink()
    return manifest


def test_a_differing_manifest_refuses_before_anything_is_installed(tmp_path):
    box = _box(tmp_path)
    manifest = _stale_manifest_without_its_release(box)
    r = box.run("v1")
    assert r.returncode == 1, r.stderr
    assert "v1.sha256" in r.stderr and "differs" in r.stderr
    assert not (box.live / "v1").exists(), "the release is never installed beside a manifest that differs"
    assert not (box.live / "current").exists()
    assert "0" * 64 in manifest.read_text()


def test_a_dry_run_refuses_a_differing_manifest_like_the_install(tmp_path):
    box = _box(tmp_path)
    _stale_manifest_without_its_release(box)
    r = box.run("--dry-run", "v1")
    assert r.returncode == 1, r.stderr
    assert "v1.sha256" in r.stderr and "differs" in r.stderr
    assert not (box.live / "v1").exists()


def test_a_dry_run_over_a_matching_manifest_says_it_is_kept(tmp_path):
    box = _box(tmp_path)
    assert box.run("v1").returncode == 0
    r = box.run("--dry-run", "v1")
    assert r.returncode == 0, r.stderr
    assert "v1.sha256" in r.stderr and "matches" in r.stderr


def test_a_symlink_in_the_manifests_place_refuses_the_install(tmp_path):
    box = _box(tmp_path)
    assert box.run("v1").returncode == 0
    manifest = box.live / "v1.sha256"
    good = tmp_path / "elsewhere.sha256"
    good.write_bytes(manifest.read_bytes())
    manifest.chmod(0o644)
    manifest.unlink()
    manifest.symlink_to(good)
    r = box.run("v1")
    assert r.returncode == 1, r.stderr
    assert "v1.sha256" in r.stderr and "differs" in r.stderr
    assert manifest.is_symlink(), "left as it is"
