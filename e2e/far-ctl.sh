#!/usr/bin/env bash
# systemd's stand-in for the E2E suite (#190): `far-ctl.sh <action> <sender>`
# starts, stops or restarts `dcontroller far-bridge <config> <sender>` as
# systemctl does `dcontroller-far@<sender>.service`. The config is the
# suite's (`e2e/.run/config.toml`); the bridge's pid and log stay there.
set -euo pipefail
action=$1
sender=$2
here=$(cd "$(dirname "$0")" && pwd)
run="$here/.run"
pid="$run/far-$sender.pid"
stop() {
    if [ -f "$pid" ] && kill -0 "$(cat "$pid")" 2>/dev/null; then
        kill "$(cat "$pid")"
        for _ in $(seq 1 50); do
            kill -0 "$(cat "$pid")" 2>/dev/null || break
            sleep 0.1
        done
    fi
    rm -f "$pid"
}
start() {
    if [ -f "$pid" ] && kill -0 "$(cat "$pid")" 2>/dev/null; then
        return 0
    fi
    setsid "$here/../target/debug/dcontroller" far-bridge "$run/config.toml" "$sender" \
        >>"$run/far-$sender.log" 2>&1 </dev/null &
    echo $! >"$pid"
    sleep 0.5
    kill -0 "$(cat "$pid")" 2>/dev/null || { echo "the bridge exited at once (see $run/far-$sender.log)" >&2; exit 1; }
}
case "$action" in
    start) start ;;
    stop) stop ;;
    restart) stop; start ;;
    *) echo "unknown action $action" >&2; exit 2 ;;
esac
