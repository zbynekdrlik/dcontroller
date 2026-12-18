#!/usr/bin/env python3
"""dcontroller#259 -- the rig tools' external, read-only inputs (rig/pins.toml), fetched once and verified.

WHY: the rig test runs camera-box's event load and grade, which read mediabox's box facts, pins and box-side
helpers (camera-set.sh, obs_phase2.py) and vstack's ndi-recv-probe. Intake design point 5: a box-side helper
comes from mediabox's pinned helper bundle, never as a copy in this repo. So rig/pins.toml names each input by
its URL and sha256, and this module turns a pin into a directory:

  <cache>/<name>-<key>/    the tarball's tree (tarfile's "data" filter: no absolute path, no `..`, no device,
                           no link out of it), plus each `[[<name>.add]]` file at its `path`, plus `.pinned.json`
                           (what was fetched); made in a temp dir beside it and renamed into place in one step

`<key>` is the first 16 hex of the sha256 over the pin's own hashes, so a changed pin is a new directory and a
directory once made is never changed. A download whose sha256 differs from the pin is refused, never unpacked.
The cache is `$RIG_ARTIFACTS_DIR`, else `~/.cache/rig/artifacts`.

CLI: rig_artifacts.py fetch [NAME ...]   -> one `<name> <dir>` line per input; exit 1 with the reason on a miss.
"""
from __future__ import annotations

import hashlib
import io
import json
import os
import secrets
import shutil
import sys
import tarfile
import tomllib
import urllib.request
from dataclasses import dataclass, field
from pathlib import Path, PurePosixPath
from typing import Callable

HERE = Path(os.path.realpath(__file__)).parent
PINS = HERE.parent / "pins.toml"
MAX_BYTES = 128 * 1024 * 1024
FETCH_TIMEOUT_S = 60
DONE = ".pinned.json"
_HEX = set("0123456789abcdef")


class ArtifactError(Exception):
    """A pin that cannot be made into its directory: the reason in plain words."""


@dataclass(frozen=True)
class Extra:
    path: str
    url: str
    sha256: str


@dataclass(frozen=True)
class Pin:
    name: str
    url: str
    sha256: str
    add: tuple[Extra, ...] = field(default_factory=tuple)

    def key(self) -> str:
        parts = [self.sha256] + [f"{e.path}={e.sha256}" for e in self.add]
        return hashlib.sha256("\n".join(parts).encode()).hexdigest()[:16]


def default_cache() -> Path:
    return Path(os.environ.get("RIG_ARTIFACTS_DIR") or Path.home() / ".cache" / "rig" / "artifacts")


def _sha(value, where: str) -> str:
    if not isinstance(value, str) or len(value) != 64 or not set(value) <= _HEX:
        raise ArtifactError(f"{where}: sha256 is not 64 lower-case hex characters")
    return value


def _url(value, where: str) -> str:
    if not isinstance(value, str) or not value.startswith("https://"):
        raise ArtifactError(f"{where}: url is not an https:// URL")
    return value


def _rel(value, where: str) -> str:
    p = PurePosixPath(value) if isinstance(value, str) else None
    if p is None or not value or p.is_absolute() or ".." in p.parts or value.startswith("."):
        raise ArtifactError(f"{where}: path must be a relative path inside the input")
    return str(p)


def load_pins(path: Path = PINS) -> dict[str, Pin]:
    """Every pin of the file, checked: https URLs, 64-hex sha256, relative add paths."""
    try:
        data = tomllib.loads(Path(path).read_text(encoding="utf-8"))
    except (OSError, tomllib.TOMLDecodeError) as exc:
        raise ArtifactError(f"{path}: unreadable ({exc})") from exc
    pins = {}
    for name, entry in data.items():
        if not isinstance(entry, dict):
            raise ArtifactError(f"{path}: [{name}] is not a table")
        adds = []
        for i, extra in enumerate(entry.get("add", [])):
            where = f"{path}: [[{name}.add]] #{i + 1}"
            if not isinstance(extra, dict):
                raise ArtifactError(f"{where} is not a table")
            adds.append(Extra(_rel(extra.get("path"), where), _url(extra.get("url"), where),
                              _sha(extra.get("sha256"), where)))
        pins[name] = Pin(name, _url(entry.get("url"), f"{path}: [{name}]"),
                         _sha(entry.get("sha256"), f"{path}: [{name}]"), tuple(adds))
    return pins


def download(url: str, timeout: float = FETCH_TIMEOUT_S) -> bytes:
    """The body of an https GET, at most MAX_BYTES. Raises OSError (urllib's errors are OSErrors)."""
    with urllib.request.urlopen(url, timeout=timeout) as r:
        data = r.read(MAX_BYTES + 1)
    if len(data) > MAX_BYTES:
        raise OSError(f"{url}: more than {MAX_BYTES} bytes")
    return data


def _fetch_checked(url: str, sha256: str, fetch: Callable[[str, float], bytes]) -> bytes:
    try:
        data = fetch(url, FETCH_TIMEOUT_S)
    except OSError as exc:
        raise ArtifactError(f"{url} could not be fetched: {exc}") from exc
    got = hashlib.sha256(data).hexdigest()
    if got != sha256:
        raise ArtifactError(f"{url} has sha256 {got}, the pin says {sha256}: refused")
    return data


def ensure(pin: Pin, cache: Path | None = None, fetch: Callable[[str, float], bytes] = download) -> Path:
    """The pin's directory, fetched, verified and unpacked on first use. Raises ArtifactError."""
    cache = Path(cache or default_cache())
    dest = cache / f"{pin.name}-{pin.key()}"
    if (dest / DONE).is_file():
        return dest
    data = _fetch_checked(pin.url, pin.sha256, fetch)
    extras = [(e, _fetch_checked(e.url, e.sha256, fetch)) for e in pin.add]
    try:
        cache.mkdir(parents=True, exist_ok=True)
        tmp = cache / f".tmp-{pin.name}-{secrets.token_hex(6)}"
        tmp.mkdir()
    except OSError as exc:
        raise ArtifactError(f"cache {cache} cannot be written: {exc}") from exc
    try:
        try:
            with tarfile.open(fileobj=io.BytesIO(data), mode="r:*") as tf:
                tf.extractall(tmp, filter="data")
        except (tarfile.TarError, OSError) as exc:
            raise ArtifactError(f"{pin.url} is no readable tarball: {exc}") from exc
        for extra, body in extras:
            target = tmp / extra.path
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(body)
        (tmp / DONE).write_text(json.dumps({"url": pin.url, "sha256": pin.sha256,
                                            "add": [e.__dict__ for e in pin.add]}, indent=1) + "\n")
        try:
            os.rename(tmp, dest)
        except OSError:
            if not (dest / DONE).is_file():  # a run beside this one made it meanwhile: keep theirs
                raise
    except OSError as exc:
        raise ArtifactError(f"{dest} could not be made: {exc}") from exc
    finally:
        if tmp.exists():
            shutil.rmtree(tmp, ignore_errors=True)
    return dest


def main(argv=None) -> int:
    args = list(sys.argv[1:] if argv is None else argv)
    if not args or args[0] != "fetch":
        print("usage: rig_artifacts.py fetch [NAME ...]", file=sys.stderr)
        return 2
    try:
        pins = load_pins()
        names = args[1:] or list(pins)
        for name in names:
            if name not in pins:
                raise ArtifactError(f"no pin named {name!r} in {PINS} (known: {', '.join(pins)})")
            print(f"{name} {ensure(pins[name])}")
    except ArtifactError as exc:
        print(f"rig-artifacts: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
