#!/usr/bin/env bash
set -euo pipefail
# rig/bin/rig-mode-read.sh -- dcontroller#259 step 4: does the rig stand in TEST or in EVENT?
#
#   rig-mode-read.sh HOST
#
# HOST is the venue's test camera (rig/facts/venues.toml `test_camera`) as this machine dials it. Only reads: one ssh
# with camera-box's own probe and its own rule (rig-mode-state.sh of the pinned helper bundle): TEST when the test
# camera's painter runs or starts at boot, EVENT when neither. The machine status (:8893) does not list the painter's
# unit, so HTTP cannot say it.
#
# Env (required): RIG_MEDIABOX_SCRIPTS (the helper bundle's scripts/), CAM_PW (the cameras' login, only through
# `airuleset.py secret exec`; it reaches sshpass through SSHPASS, never an argv).
#
# stdout: TEST or EVENT. Exit: 0; 1 = not read (why on stderr); 2 = usage or a missing input.

[ $# -eq 1 ] || { echo "usage: rig-mode-read.sh HOST" >&2; exit 2; }
for v in RIG_MEDIABOX_SCRIPTS CAM_PW; do
  [ -n "${!v:-}" ] || { echo "$v is not set" >&2; exit 2; }
done
[ -r "$RIG_MEDIABOX_SCRIPTS/lib/rig-mode-state.sh" ] || {
  echo "no lib/rig-mode-state.sh in the helper bundle" >&2
  exit 2
}
# shellcheck source=/dev/null  # mediabox's, from the pinned helper bundle (rig/pins.toml)
. "$RIG_MEDIABOX_SCRIPTS/lib/rig-mode-state.sh"

seen="$(SSHPASS="$CAM_PW" timeout 20 sshpass -e ssh -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
  -o ConnectTimeout=10 -o LogLevel=ERROR "root@$1" "$(rig_mode_state_probe_remote_snippet)")" || {
  echo "ssh to the test camera failed (rc $?)" >&2
  exit 1
}
mode="$(rig_mode_from_painter_snapshot "$seen")"
case "$mode" in
  TEST | EVENT) echo "$mode" ;;
  *)
    echo "the test camera does not say whether it paints" >&2
    exit 1
    ;;
esac
