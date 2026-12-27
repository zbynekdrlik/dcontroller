"""dcontroller#259 -- one command on a machine of the venue over ssh, and one paced copy from it.

The login reaches sshpass as SSHPASS from `airuleset.py secret exec` (LOGIN is the start of that command, rig_test's
`_login`), so it is in no argument, no line of the report and not in the runner's own environment."""
from __future__ import annotations

import subprocess

SSH = ("-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null", "-o", "ConnectTimeout=10", "-o", "LogLevel=ERROR")
QUIET = "nice -n 19 ionice -c 3"  # what reads a whole recording on a machine of the rig


class NoAnswer(Exception):
    """A machine did not do what it was asked: why, in plain words."""


def on(login: list, account: str, script: str) -> list:
    """The command that runs SCRIPT on ACCOUNT (user@host)."""
    return [*login, "sshpass", "-e", "ssh", "-n", *SSH, account, script]


def talk(login: list, account: str, here: str, script: str) -> list:
    """The command that runs the bash script HERE on this machine, with the ssh that runs SCRIPT on ACCOUNT as its "$@"."""
    return [*login, "bash", "-c", here, "talk", "sshpass", "-e", "ssh", *SSH, account, script]


def copy(login: list, account: str, path: str, to: str, mbit: int) -> list:
    """The command that copies PATH from ACCOUNT to TO at no more than MBIT a second: a recording never fills the
    network card of a machine of the rig."""
    return [*login, "sshpass", "-e", "scp", "-q", "-l", str(mbit * 1000), *SSH, f"{account}:{path}", to]


def said(text: str) -> dict:
    """The `name=value` lines of a script's answer."""
    return dict(ln.split("=", 1) for ln in text.splitlines() if "=" in ln)


def ask(run, cmd: list, timeout: float) -> str:
    """The stdout of CMD; RUN(cmd, timeout) runs it. Raises NoAnswer with the machine's last word."""
    try:
        r = run(cmd, timeout)
    except subprocess.TimeoutExpired as exc:
        raise NoAnswer(f"no answer in {timeout:g} s") from exc
    except OSError as exc:
        raise NoAnswer(f"{type(exc).__name__}: {exc}") from exc
    if r.rc != 0:
        words = [ln.strip() for ln in (r.err or r.out).splitlines() if ln.strip()]
        raise NoAnswer(f"rc {r.rc}" + (f": {words[-1][:200]}" if words else ""))
    return r.out
