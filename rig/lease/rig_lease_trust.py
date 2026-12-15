#!/usr/bin/env python3
"""dcontroller#259 step 2 -- which files beside the rig lease this account may trust.

The lease lives in dev1's `/var/lib/rig-lease` (airuleset#1485): `root:root 0770` with a per-uid ACL
(`user:newlevel:rwx`, `user:dcontroller:rwx`, the same as default entries, `other::---`). Two
accounts write there: camera-box's scripts as newlevel and the lease server as dcontroller. So a side
file (`lock-queue.json`, `lock-bookings.json` and their `.lock`) or the mirrored marker file in
`serve/` may belong to either account, and "only this uid's files" no longer works.

The rule: a file of ANOTHER account is trusted only where no outsider can have put it --
  * it is a regular file and not world-writable;
  * its directory is not world-writable and is owned by this account or root; or it is owned by
    another account but sits in a parent that this account or root owns and that is not
    world-writable (that parent's owner chose, by mode bits or ACL, who may create in it).
This account's own files and root's are trusted (a world-writable file never is). A file of another
account in sticky `/var/tmp` (the lease's old place) stays refused: anyone can create there.

Group bits never refuse: with an ACL they show the ACL mask, not a group, and stdlib `stat` cannot tell
the two apart. Only the world bit does.
"""
from __future__ import annotations

import os
import stat

ROOT_UID = 0


def _trusted_owner(uid: int, me: int) -> bool:
    return uid in (me, ROOT_UID)


def _world_writable(st: os.stat_result) -> bool:
    return bool(st.st_mode & stat.S_IWOTH)


def dir_problem(st: os.stat_result, parent_st: os.stat_result | None, me: int) -> str | None:
    """Why files in a directory (stat ST, its parent's PARENT_ST) may come from an outsider, else None.
    The reason reads after the directory's name ("... is writable by every account")."""
    if not stat.S_ISDIR(st.st_mode):
        return "is not a directory"
    if _world_writable(st):
        return f"is writable by every account (mode {stat.S_IMODE(st.st_mode):o})"
    if _trusted_owner(st.st_uid, me):
        return None
    if parent_st is not None and _trusted_owner(parent_st.st_uid, me) and not _world_writable(parent_st):
        return None
    return f"is owned by uid {st.st_uid} in a parent that neither this account nor root controls"


def path_dir_problem(path: str, me: int | None = None) -> str | None:
    """`dir_problem` of the directory PATH (symlinks resolved), read from the filesystem now."""
    me = os.geteuid() if me is None else me
    real = os.path.realpath(path)
    parent = os.path.dirname(real)
    try:
        st = os.stat(real)
        parent_st = os.stat(parent) if parent != real else None
    except OSError as exc:
        return f"cannot be read ({exc.strerror or exc})"
    return dir_problem(st, parent_st, me)


def file_problem(st: os.stat_result, dir_reason: str | None, me: int) -> str | None:
    """Why a file (stat ST) must not be trusted, else None. DIR_REASON is `dir_problem` of the
    directory it sits in (None = no outsider can write there); it matters only for another account's
    file."""
    if not stat.S_ISREG(st.st_mode):
        return "not a regular file"
    if _world_writable(st):
        return "world-writable"
    if _trusted_owner(st.st_uid, me) or dir_reason is None:
        return None
    return f"owned by uid {st.st_uid}, not this account, in a directory that {dir_reason}"


def opened_file_problem(fd: int, path: str, me: int | None = None) -> str | None:
    """`file_problem` of the file open on FD at PATH. Its directory is read only for another
    account's regular file (this account's own and root's never need it)."""
    me = os.geteuid() if me is None else me
    st = os.fstat(fd)
    dir_reason = None
    if stat.S_ISREG(st.st_mode) and not _trusted_owner(st.st_uid, me):
        dir_reason = path_dir_problem(os.path.dirname(os.path.abspath(path)), me)
    return file_problem(st, dir_reason, me)
