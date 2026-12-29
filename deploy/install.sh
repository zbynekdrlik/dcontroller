#!/usr/bin/env bash
# Install or update mcontrol on the server box. Run as root from an
# unpacked release directory holding: mcontrol (binary), web/ (trunk dist),
# mcontrol.service (and dante-guard.*: an enabled guard gets this
# release's rules; mcontrol-sni.service: the SNI proxy with [sni]). Keeps
# /etc/mcontrol/config.toml if present (it must pass `mcontrol
# --check-config`); otherwise writes it from DC_BIND and DC_IFACE.
#
# With [sni] in the config (#247), the box's SNI proxy on :443 (HAProxy, run
# by mcontrol-sni.service, never the distro's haproxy.service): haproxy is
# installed if missing, the distro's unit stopped and disabled, and
# /etc/mcontrol/sni.cfg written from [sni] and checked (`haproxy -c`)
# before anything is swapped; last, once the new mcontrol answers, the
# proxy is (re)started when its config or unit changed, else left running. A proxy that does not start gets its previous
# config back (a first one is stopped and disabled) and the script fails.
# Without [sni] nothing of the proxy is installed, started or touched.
#
# Once the swap starts, any failure or signal (including the new version not
# answering /api/version) restores the previous binary, web and unit and
# restarts them; a failed FIRST install removes everything it created. The
# script then exits non-zero.
# Once the new version answers, the previous release's copies are removed.
set -euo pipefail

src=$(cd "$(dirname "$0")" && pwd)
opt=/opt/mcontrol
etc=/etc/mcontrol
cfg=$etc/config.toml
unit=/etc/systemd/system/mcontrol.service
test -x "$src/mcontrol" || { echo "missing $src/mcontrol" >&2; exit 1; }
test -f "$src/web/index.html" || { echo "missing $src/web/index.html" >&2; exit 1; }

# An install under this project's older name is moved here first (#197). Any
# exit before the last line of this script moves it back as it was.
# shellcheck source=move-in.sh source-path=SCRIPTDIR
. "$src/move-in.sh"
swapped=0
sni_new=""   # the SNI proxy's new config, until it is in place
at_exit() {
    # PIPE too: whoever read our words may be gone, and saying the next one
    # must not end the way back.
    trap '' INT TERM HUP PIPE
    set +e
    if [ -n "$sni_new" ]; then rm -f "$sni_new"; fi
    move_back
}
trap at_exit EXIT
trap 'exit 1' INT TERM HUP PIPE
# A program that works in the hall under one of this server's locks stops
# when they give no answer for 10 s (docs/work-locks.md): nothing is changed
# while one holds a lock. DC_OVER_LOCKS=1 goes on all the same.
locks_free() {
    local n bind said
    [ "${DC_OVER_LOCKS:-}" != 1 ] || return 0
    for n in "$now" "$was"; do
        [ -x "/opt/$n/$n" ] && [ -f "/etc/$n/config.toml" ] || continue
        bind=$("/opt/$n/$n" --check-config "/etc/$n/config.toml") || continue
        said=$(curl -sS -m 5 -w '\n%{http_code}' "http://$bind/api/locks" 2>/dev/null) || continue   # it does not run
        case ${said##*$'\n'} in
            200 | 404) ;;   # 404: a release from before the locks
            *) echo "the running server cannot say yet who works under its locks, try again in a minute; nothing changed" >&2; return 1 ;;
        esac
        if grep -q '"state":"program"' <<<"$said"; then
            echo "a program works under a lock of this server, nothing changed: $(grep -o '"who":"[^"]*"' <<<"$said" | sort -u | tr '\n' ' ')" >&2
            return 1
        fi
    done
}
locks_free
if move_needed; then move_in; fi

id mcontrol >/dev/null 2>&1 || useradd --system --no-create-home --shell /usr/sbin/nologin mcontrol
install -d -m 0755 "$opt"
install -d -m 0750 -o root -g mcontrol "$etc"

bind=""
created_cfg=0
healthy() {   # the service answers /api/version within ~15 s
    local i
    for i in $(seq 1 30); do
        if systemctl is-active -q mcontrol.service \
            && curl -fsS -m 2 "http://$bind/api/version" >/dev/null 2>&1; then
            return 0
        fi
        sleep 0.5
    done
    return 1
}

had_old=0
[ -x "$opt/mcontrol" ] && had_old=1

step() { "$@" || echo "rollback step failed: $*" >&2; }

rolled=0
rollback() {
    [ "$rolled" = 1 ] && exit 1
    rolled=1
    trap - ERR
    trap '' INT TERM HUP PIPE   # finish the restore even if signalled again or nobody reads it
    set +e
    echo "install failed; rolling back" >&2
    [ "$moved" = 1 ] && exit 1   # `move_back` does it all
    if [ "$had_old" = 1 ] && [ "$swapped" = 0 ]; then
        echo "failed before the swap; the running version is untouched" >&2
    elif [ "$had_old" = 1 ]; then
        [ -e "$opt/mcontrol.old" ] && step mv -f "$opt/mcontrol.old" "$opt/mcontrol"
        if [ -d "$opt/web.old" ]; then step rm -rf "$opt/web"; step mv "$opt/web.old" "$opt/web"; fi
        [ -e "$unit.old" ] && step mv -f "$unit.old" "$unit"
        step systemctl daemon-reload
        systemctl reset-failed mcontrol.service 2>/dev/null
        step systemctl restart mcontrol.service
        if [ -z "$bind" ]; then echo "previous version restarted" >&2
        elif healthy; then echo "previous version restored and answering" >&2
        else echo "previous version NOT answering" >&2; fi
    else
        systemctl disable --now -q mcontrol.service 2>/dev/null
        step rm -rf "$opt/mcontrol" "$opt/web" "$opt/web.old" "$unit"
        [ "$created_cfg" = 1 ] && step rm -f "$cfg"
        step systemctl daemon-reload
        systemctl reset-failed mcontrol.service 2>/dev/null
        echo "first install removed" >&2
    fi
    rm -rf "$opt/mcontrol.new" "$opt/web.new" "$unit.new"
    exit 1
}
trap rollback ERR INT TERM HUP PIPE

if [ ! -f "$cfg" ]; then
    : "${DC_BIND:?set DC_BIND for the first install}" "${DC_IFACE:?set DC_IFACE for the first install}"
    re='^(\[[0-9a-fA-F:]+\]|[0-9.]+):[0-9]+$'
    [[ "$DC_BIND" =~ $re ]] || { echo "bad DC_BIND: $DC_BIND" >&2; exit 1; }
    [[ "$DC_IFACE" =~ ^[A-Za-z0-9._-]+$ ]] && [ -e "/sys/class/net/$DC_IFACE" ] \
        || { echo "no such interface: $DC_IFACE" >&2; exit 1; }
    tmp=$(mktemp "$etc/.config.XXXXXX")
    printf 'bind = "%s"\nweb_dir = "%s/web"\ndante_interface = "%s"\n' "$DC_BIND" "$opt" "$DC_IFACE" > "$tmp"
    chown root:mcontrol "$tmp" && chmod 0640 "$tmp"
    mv "$tmp" "$cfg"
    created_cfg=1
fi
# guard_users (0.1.60 and older) is gone: the generic Dante-leg filter names
# no user (#84). The config refuses unknown keys, so the line goes.
if grep -q '^guard_users *=' "$cfg"; then
    sed -i '/^guard_users *=/d' "$cfg"
    echo "config: removed guard_users (the generic Dante-leg filter names no user)"
fi
chown root:mcontrol "$cfg" && chmod 0640 "$cfg"
# The new binary must accept the config; it also tells us where to probe.
if ! bind=$("$src/mcontrol" --check-config "$cfg"); then
    echo "config $cfg refused by the new version" >&2
    trap - ERR INT TERM HUP
    [ "$created_cfg" = 1 ] && rm -f "$cfg"
    exit 1
fi

# The SNI proxy's config from [sni] (#247): rendered by the new version
# (nothing without [sni]) and checked by haproxy before anything is swapped.
sni_cfg=$etc/sni.cfg
sni_unit=/etc/systemd/system/mcontrol-sni.service
if ! sni_text=$("$src/mcontrol" --sni-config "$cfg"); then
    echo "config $cfg: the new version did not render [sni]" >&2
    trap - ERR INT TERM HUP
    [ "$created_cfg" = 1 ] && rm -f "$cfg"
    exit 1
fi
if [ -n "$sni_text" ]; then
    test -f "$src/mcontrol-sni.service" || { echo "missing $src/mcontrol-sni.service" >&2; false; }
    if [ ! -x /usr/sbin/haproxy ]; then
        echo "[sni]: installing haproxy"
        export DEBIAN_FRONTEND=noninteractive
        apt-get install -y --no-install-recommends haproxy \
            || { apt-get update && apt-get install -y --no-install-recommends haproxy; } \
            || true
        [ -x /usr/sbin/haproxy ] || { echo "[sni]: haproxy could not be installed" >&2; false; }
    fi
    # The distro's own unit never runs (the package starts it on install):
    # mcontrol-sni.service owns the proxy.
    if systemctl is-enabled -q haproxy.service 2>/dev/null || systemctl is-active -q haproxy.service; then
        systemctl disable --now -q haproxy.service
        echo "[sni]: the distro's haproxy.service stopped and disabled"
    fi
    sni_new=$(mktemp "$etc/.sni.cfg.XXXXXX")
    printf '%s\n' "$sni_text" > "$sni_new"
    chmod 0644 "$sni_new"
    if ! checked=$(/usr/sbin/haproxy -c -f "$sni_new" 2>&1); then
        printf '%s\n' "$checked" >&2
        echo "[sni]: haproxy refuses the config rendered from $cfg; nothing changed (the running proxy keeps $sni_cfg)" >&2
        trap - ERR INT TERM HUP
        [ "$created_cfg" = 1 ] && rm -f "$cfg"
        exit 1
    fi
fi

# Stage the new release next to the live one.
install -m 0755 "$src/mcontrol" "$opt/mcontrol.new"
rm -rf "$opt/web.new" && cp -r "$src/web" "$opt/web.new" && chmod -R a+rX "$opt/web.new"
install -m 0644 "$src/mcontrol.service" "$unit.new"


# Swap: keep the previous release as *.old until the new one answers.
swapped=1
rm -rf "$opt/web.old" "$opt/mcontrol.old" "$unit.old"
if [ "$had_old" = 1 ]; then
    ln "$opt/mcontrol" "$opt/mcontrol.old"   # a second name, never half a copy
    if [ -f "$unit" ]; then cp -p "$unit" "$unit.old"; fi
fi
if [ -d "$opt/web" ]; then mv "$opt/web" "$opt/web.old"; fi
mv "$opt/web.new" "$opt/web"
mv -f "$opt/mcontrol.new" "$opt/mcontrol"
mv -f "$unit.new" "$unit"
systemctl daemon-reload
systemctl enable -q mcontrol.service
systemctl reset-failed mcontrol.service 2>/dev/null || true
systemctl restart mcontrol.service
healthy || false
served=$(curl -fsS -m 2 "http://$bind/api/version")
trap - ERR
trap 'exit 1' INT TERM HUP PIPE
echo "mcontrol $served active"
# The rollback needed the previous release only until the new one answered;
# a move may still go back, so there it stays to the end.
if [ "$moved" = 0 ]; then rm -rf "$opt/mcontrol.old" "$opt/web.old" "$unit.old"; fi

# The far senders' bridges (#190): their template unit and the server's
# right to start, stop and restart them (polkit, that unit only). A running
# bridge keeps running: its audio goes on across the deploy, and it takes
# this release on the page's Restart. A configured bridge that does not run
# is started; one no longer configured is stopped and disabled.
install -m 0644 "$src/mcontrol-far@.service" /etc/systemd/system/mcontrol-far@.service
install -d -m 0755 /etc/polkit-1/rules.d
install -m 0644 "$src/mcontrol-far.rules" /etc/polkit-1/rules.d/50-mcontrol-far.rules
systemctl daemon-reload
senders=$("$opt/mcontrol" --far-senders "$cfg")
for s in $senders; do
    systemctl enable -q "mcontrol-far@$s.service"
    if systemctl is-active -q "mcontrol-far@$s.service"; then
        echo "far bridge $s: running, left as it is"
    else
        systemctl start "mcontrol-far@$s.service"
        echo "far bridge $s: started"
    fi
done
known=$( { systemctl list-units --all --plain --no-legend 'mcontrol-far@*.service' | awk '{print $1}'
    ls /etc/systemd/system/multi-user.target.wants/ 2>/dev/null | grep '^mcontrol-far@.*\.service$' || true; } | sort -u)
for u in $known; do
    s=${u#mcontrol-far@}; s=${s%.service}
    if ! grep -qx -- "$s" <<<"$senders"; then
        systemctl disable --now -q "$u"
        echo "far bridge $s: no longer configured, stopped and disabled"
    fi
done

# The Dante NIC guard, when installed: this release's rules (a new release
# may open or close ports), for the config's interface. Routing is left as
# dante-guard.sh set it.
if systemctl is-enabled -q dante-guard.service 2>/dev/null && [ -x "$src/dante-guard.sh" ]; then
    iface=$(sed -n 's/^dante_interface *= *"\([A-Za-z0-9._-]*\)".*/\1/p' "$cfg")
    if [ -z "$iface" ]; then
        echo "dante-guard is enabled but $cfg names no dante_interface; rules not refreshed" >&2
        exit 1
    fi
    DC_IFACE="$iface" DC_GUARD_SKIP_ROUTING=1 "$src/dante-guard.sh" \
        || { echo "dante-guard rules not refreshed" >&2; exit 1; }
fi

# The SNI proxy (#247), only with [sni], last: a proxy that does not start
# fails the install after the far bridges and the guard are done. An
# unchanged proxy keeps running: a mcontrol deploy does not cut the other
# apps' connections. A `.old` copy left means an earlier switch was cut
# short (the file on disk may not be what runs): that is no "unchanged".
if [ -n "$sni_new" ]; then
    if cmp -s "$sni_new" "$sni_cfg" && cmp -s "$src/mcontrol-sni.service" "$sni_unit" \
        && [ ! -e "$sni_cfg.old" ] && systemctl is-active -q mcontrol-sni.service; then
        echo "sni proxy: config and unit unchanged, left running"
    else
        had_sni=0
        rm -f "$sni_cfg.old" "$sni_unit.old"
        if [ -f "$sni_cfg" ]; then had_sni=1; cp -p "$sni_cfg" "$sni_cfg.old"; fi
        if [ -f "$sni_unit" ]; then cp -p "$sni_unit" "$sni_unit.old"; fi
        mv -f "$sni_new" "$sni_cfg"
        sni_new=""
        install -m 0644 "$src/mcontrol-sni.service" "$sni_unit"
        systemctl daemon-reload
        systemctl enable -q mcontrol-sni.service
        systemctl reset-failed mcontrol-sni.service 2>/dev/null || true
        move_proxy
        if systemctl restart mcontrol-sni.service && systemctl is-active -q mcontrol-sni.service; then
            rm -f "$sni_cfg.old" "$sni_unit.old"
            echo "sni proxy: listening ($sni_cfg)"
        else
            echo "sni proxy did not start; its journal:" >&2
            journalctl -u mcontrol-sni.service -n 20 --no-pager >&2 || true
            if [ "$had_sni" = 1 ]; then
                mv -f "$sni_cfg.old" "$sni_cfg"
                if [ -f "$sni_unit.old" ]; then mv -f "$sni_unit.old" "$sni_unit"; fi
                systemctl daemon-reload
                systemctl reset-failed mcontrol-sni.service 2>/dev/null || true
                if systemctl restart mcontrol-sni.service; then
                    echo "sni proxy: the previous config restored and running" >&2
                else
                    echo "sni proxy: the previous config restored, NOT running" >&2
                fi
            else
                systemctl disable --now -q mcontrol-sni.service
                rm -f "$sni_cfg" "$sni_unit" "$sni_unit.old"
                systemctl daemon-reload
                systemctl reset-failed mcontrol-sni.service 2>/dev/null || true
                echo "sni proxy: the first one stopped, disabled and removed" >&2
            fi
            exit 1
        fi
    fi
fi

if [ "$moved" = 1 ]; then
    move_done
    rm -rf "$opt/mcontrol.old" "$opt/web.old" "$unit.old"
fi
