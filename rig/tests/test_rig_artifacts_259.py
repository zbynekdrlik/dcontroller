"""dcontroller#259 step 3 -- the rig tools' pinned external inputs (rig/pins.toml, rig/bin/rig_artifacts.py).

The fetch is the one stand-in (no network in a test): tarballs and files are made here and served by URL from a
dict; the unpacking, the hashes and the cache are the real code."""
from __future__ import annotations

import hashlib
import io
import json
import sys
import tarfile
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "rig" / "bin"))
import rig_artifacts as ra  # noqa: E402


def _tar(files: dict, extra=None) -> bytes:
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w:gz") as tf:
        for name, body in files.items():
            info = tarfile.TarInfo(name)
            info.size = len(body)
            info.mode = 0o755
            tf.addfile(info, io.BytesIO(body))
        for info in extra or []:
            tf.addfile(info)
    return buf.getvalue()


def _sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


class Net:
    def __init__(self, served: dict):
        self.served, self.asked = served, []

    def __call__(self, url, timeout):
        self.asked.append(url)
        if url not in self.served:
            raise OSError(f"HTTP Error 404: {url}")
        return self.served[url]


def _pin(tmp_path, tarball, add_body=b"CAPTURE_RELEASE_TAG=v1.9.1\n", sha=None, add_sha=None):
    url, add_url = "https://example.invalid/b.tar.gz", "https://example.invalid/capture-release.pin"
    pins = tmp_path / "pins.toml"
    pins.write_text(f'[mediabox-helpers]\nurl = "{url}"\nsha256 = "{sha or _sha(tarball)}"\n'
                    f'[[mediabox-helpers.add]]\npath = "scripts/capture-release.pin"\nurl = "{add_url}"\n'
                    f'sha256 = "{add_sha or _sha(add_body)}"\n')
    return ra.load_pins(pins)["mediabox-helpers"], Net({url: tarball, add_url: add_body})


def test_a_pin_becomes_its_verified_directory_once(tmp_path):
    tarball = _tar({"MEDIABOX-HELPERS.json": b"{}", "scripts/camera-set.sh": b"camera_resolve() { :; }\n"})
    pin, net = _pin(tmp_path, tarball)
    cache = tmp_path / "cache"
    d = ra.ensure(pin, cache, fetch=net)
    assert d == cache / f"mediabox-helpers-{pin.key()}"
    assert (d / "scripts" / "camera-set.sh").read_bytes() == b"camera_resolve() { :; }\n"
    assert (d / "scripts" / "capture-release.pin").read_text() == "CAPTURE_RELEASE_TAG=v1.9.1\n"
    assert json.loads((d / ra.DONE).read_text())["sha256"] == pin.sha256
    assert ra.ensure(pin, cache, fetch=net) == d and len(net.asked) == 2, "a made directory is never fetched again"
    assert [p.name for p in cache.iterdir()] == [d.name], "no temp dir is left"


def test_a_download_with_another_hash_is_refused_and_nothing_is_unpacked(tmp_path):
    tarball = _tar({"scripts/x": b"x"})
    pin, net = _pin(tmp_path, tarball, sha="0" * 64)
    with pytest.raises(ra.ArtifactError, match=f"has sha256 {_sha(tarball)}, the pin says {'0' * 64}: refused"):
        ra.ensure(pin, tmp_path / "cache", fetch=net)
    assert not (tmp_path / "cache").exists()
    pin, net = _pin(tmp_path, tarball, add_sha="1" * 64)
    with pytest.raises(ra.ArtifactError, match="capture-release.pin has sha256"):
        ra.ensure(pin, tmp_path / "cache", fetch=net)
    assert not (tmp_path / "cache").exists()


def test_a_tarball_that_reaches_out_of_its_dir_is_refused(tmp_path):
    escape = tarfile.TarInfo("../escape")
    escape.size = 0
    link = tarfile.TarInfo("scripts/link")
    link.type, link.linkname = tarfile.SYMTYPE, "/etc/passwd"
    for extra in ([escape], [link]):
        tarball = _tar({"scripts/ok": b"ok"}, extra=extra)
        pin, net = _pin(tmp_path, tarball)
        with pytest.raises(ra.ArtifactError, match="no readable tarball"):
            ra.ensure(pin, tmp_path / "cache", fetch=net)
        assert not any(p.name.startswith("mediabox-helpers-") for p in (tmp_path / "cache").iterdir())
    assert not (tmp_path / "escape").exists()


def test_a_fetch_that_fails_is_named(tmp_path):
    pin, _ = _pin(tmp_path, _tar({"a": b"a"}))
    with pytest.raises(ra.ArtifactError, match="could not be fetched: HTTP Error 404"):
        ra.ensure(pin, tmp_path / "cache", fetch=Net({}))


@pytest.mark.parametrize("text, words", [
    ('[x]\nurl = "http://a"\nsha256 = "%s"\n' % ("a" * 64), "url is not an https:// URL"),
    ('[x]\nurl = "https://a"\nsha256 = "ABC"\n', "sha256 is not 64 lower-case hex"),
    ('[x]\nurl = "https://a"\nsha256 = "%s"\n[[x.add]]\npath = "../etc/x"\nurl = "https://b"\nsha256 = "%s"\n'
     % ("a" * 64, "b" * 64), "path must be a relative path inside the input"),
    ("not toml [", "unreadable"),
])
def test_a_pin_file_with_a_bad_entry_is_refused(tmp_path, text, words):
    f = tmp_path / "pins.toml"
    f.write_text(text)
    with pytest.raises(ra.ArtifactError, match=words.replace("(", r"\(")):
        ra.load_pins(f)


def test_the_repos_pins_name_the_bundle_and_the_probe_tools():
    pins = ra.load_pins()
    assert set(pins) == {"mediabox-helpers", "probe-tools", "intercom-phone"}
    assert pins["mediabox-helpers"].url.endswith("/mediabox-helpers.tar.gz")
    assert pins["mediabox-helpers"].add == (), "the bundle has every file the rig tools read (since v1.8.42)"
    assert pins["probe-tools"].url.endswith("/v2.5.1/vcapture-probe-tools-linux-amd64.tar.gz"), "the quick reading, vstack#187"
    assert pins["intercom-phone"].url.endswith("/intercom-phone-linux-amd64.tar.gz")


def test_the_tests_copies_are_the_pinned_bundles():
    """rig/tests/camera_box_copy/ stands in for the bundle's in the load's and the mode's tests (rig/bin/PROVENANCE.md):
    when pins.toml moves to another bundle, refresh the copies from it and their hashes here."""
    pins = ra.load_pins()
    assert "/download/v2.1.0/" in pins["mediabox-helpers"].url
    copies = ROOT / "rig" / "tests" / "camera_box_copy"
    for name, sha in (("camera-set.sh", "06f7c8a1779ab13c57e2cd6f79517148652dffe521dec5504c526eb98930b954"),
                      ("optical-chain-health.sh", "938c694ec087766db858b92b9801b52e6d6f4d7388148d0a0bc1bf653c953856"),
                      ("rig-mode-state.sh", "0abb320fd8595f9ec4ad37832e63acff8551531f7113f2dd35e0c01b914794fb")):
        assert _sha((copies / name).read_bytes()) == sha, name


def test_the_cli_names_an_unknown_input(capsys):
    assert ra.main(["fetch", "nothing"]) == 1
    assert "no pin named 'nothing'" in capsys.readouterr().err
    assert ra.main([]) == 2
