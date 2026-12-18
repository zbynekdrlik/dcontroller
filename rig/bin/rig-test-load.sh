#!/usr/bin/env bash
set -euo pipefail
# rig/bin/rig-test-load.sh -- dcontroller#259 step 3: the rig test's event load, started or stopped through
# camera-box's load lib (rig/lib/e2e-production-load.sh, camera-box issue 1569), for one venue.
#
#   rig-test-load.sh start DIR STRIH_LAN STREAM PROBE_DIR SECS
#   rig-test-load.sh stop DIR
#
# DIR is the run's work dir (the lib's e2e-load.state between start and stop, its e2e-load.txt totals after the
# stop). STRIH_LAN is the strih as the stream box sees it (the phone and shading loops run there), STREAM the
# stream box as this machine dials it, PROBE_DIR holds ndi-recv-probe (vstack's probe tools).
#
# Env (required): RIG_MEDIABOX_SCRIPTS (the helper bundle's scripts/: its camera-set.sh resolves the cameras),
# CAMERA_ACTIVE_SET (the venue's cameras), E2E_LOAD_INTERKOM_SOURCE ('<strih NDI prefix> (interkom)'),
# CAM_PW and STREAM_PW (the logins, only through `airuleset.py secret exec`; the lib hands them to sshpass
# through SSHPASS, never an argv). Optional: RIG_TEST_CAMERA_NET, the first three octets this machine reaches
# the venue's cameras on (Poprad's 10.77.9.x LAN is 10.76.9.x from dev1); empty = camera_resolve's address.
#
# Exit: the lib's (start: 1 = the load is not running; stop: always 0), 2 = usage or a missing input.

usage() {
  echo "usage: rig-test-load.sh start DIR STRIH_LAN STREAM PROBE_DIR SECS | stop DIR" >&2
  exit 2
}

[ $# -ge 2 ] || usage
for v in RIG_MEDIABOX_SCRIPTS CAMERA_ACTIVE_SET E2E_LOAD_INTERKOM_SOURCE CAM_PW STREAM_PW; do
  [ -n "${!v:-}" ] || {
    echo "rig-test-load: $v is not set" >&2
    exit 2
  }
done
[ -r "$RIG_MEDIABOX_SCRIPTS/camera-set.sh" ] || {
  echo "rig-test-load: no camera-set.sh in $RIG_MEDIABOX_SCRIPTS" >&2
  exit 2
}
HERE="$(cd "$(dirname "$(realpath "${BASH_SOURCE[0]}")")" && pwd -P)"

# shellcheck source=/dev/null  # mediabox's, from the pinned helper bundle (rig/pins.toml)
. "$RIG_MEDIABOX_SCRIPTS/camera-set.sh"
# shellcheck source=/dev/null  # rig/lib/e2e-production-load.sh, camera-box's load lib (rig/bin/PROVENANCE.md)
. "$HERE/../lib/e2e-production-load.sh"

# The lib's camera address (camera_resolve's LAN address, resolved in a subshell), seen from this machine:
# its first three octets replaced by RIG_TEST_CAMERA_NET when set (mediabox's STRIH_CAMERA_DEV1_NET, the rule
# rig_links_check.py dials the cameras by).
_e2e_load_cam_ip() {
  local ip
  ip="$(camera_resolve "$1" >/dev/null && printf '%s' "$CAMERA_IP")" || return 1
  if [ -n "${RIG_TEST_CAMERA_NET:-}" ]; then
    ip="${RIG_TEST_CAMERA_NET}.${ip##*.}"
  fi
  printf '%s\n' "$ip"
}

cmd="$1"
shift
case "$cmd" in
  start)
    [ $# -eq 5 ] || usage
    e2e_production_load_start "$@"
    ;;
  stop)
    [ $# -eq 1 ] || usage
    e2e_production_load_stop "$1"
    ;;
  *) usage ;;
esac
