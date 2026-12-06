#!/usr/bin/env bash
# Install or update dcontroller on the server box. Run as root from an
# unpacked release directory holding: dcontroller (binary), web/ (trunk dist),
# dcontroller.service (and dante-guard.*: an enabled guard gets this
# release's rules). Keeps /etc/dcontroller/config.toml if present (it must
# pass `dcontroller --check-config`); otherwise writes it from DC_BIND and
# DC_IFACE.
#
# Once the swap starts, any failure or signal (including the new version not
# answering /api/version) restores the previous binary, web and unit and
# restarts them; a failed FIRST install removes everything it created. The
# script then exits non-zero.
# Once the new version answers, the previous release's copies are removed.
set -euo pipefail

src=$(cd "$(dirname "$0")" && pwd)
opt=/opt/dcontroller
etc=/etc/dcontroller
cfg=$etc/config.toml
unit=/etc/systemd/system/dcontroller.service
test -x "$src/dcontroller" || { echo "missing $src/dcontroller" >&2; exit 1; }
test -f "$src/web/index.html" || { echo "missing $src/web/index.html" >&2; exit 1; }

id dcontroller >/dev/null 2>&1 || useradd --system --no-create-home --shell /usr/sbin/nologin dcontroller
install -d -m 0755 "$opt"
install -d -m 0750 -o root -g dcontroller "$etc"

bind=""
created_cfg=0
healthy() {   # the service answers /api/version within ~15 s
    local i
    for i in $(seq 1 30); do
        if systemctl is-active -q dcontroller.service \
            && curl -fsS -m 2 "http://$bind/api/version" >/dev/null 2>&1; then
            return 0
        fi
        sleep 0.5
    done
    return 1
}

had_old=0
swapped=0
[ -x "$opt/dcontroller" ] && had_old=1

step() { "$@" || echo "rollback step failed: $*" >&2; }

rolled=0
rollback() {
    [ "$rolled" = 1 ] && exit 1
    rolled=1
    trap - ERR
    trap '' INT TERM HUP   # finish the restore even if signalled again
    set +e
    echo "install failed; rolling back" >&2
    if [ "$had_old" = 1 ] && [ "$swapped" = 0 ]; then
        echo "failed before the swap; the running version is untouched" >&2
    elif [ "$had_old" = 1 ]; then
        [ -e "$opt/dcontroller.old" ] && step mv -f "$opt/dcontroller.old" "$opt/dcontroller"
        if [ -d "$opt/web.old" ]; then step rm -rf "$opt/web"; step mv "$opt/web.old" "$opt/web"; fi
        [ -e "$unit.old" ] && step mv -f "$unit.old" "$unit"
        step systemctl daemon-reload
        systemctl reset-failed dcontroller.service 2>/dev/null
        step systemctl restart dcontroller.service
        if [ -z "$bind" ]; then echo "previous version restarted" >&2
        elif healthy; then echo "previous version restored and answering" >&2
        else echo "previous version NOT answering" >&2; fi
    else
        systemctl disable --now -q dcontroller.service 2>/dev/null
        step rm -rf "$opt/dcontroller" "$opt/web" "$opt/web.old" "$unit"
        [ "$created_cfg" = 1 ] && step rm -f "$cfg"
        step systemctl daemon-reload
        systemctl reset-failed dcontroller.service 2>/dev/null
        echo "first install removed" >&2
    fi
    rm -rf "$opt/dcontroller.new" "$opt/web.new" "$unit.new"
    exit 1
}
trap rollback ERR INT TERM HUP

if [ ! -f "$cfg" ]; then
    : "${DC_BIND:?set DC_BIND for the first install}" "${DC_IFACE:?set DC_IFACE for the first install}"
    re='^(\[[0-9a-fA-F:]+\]|[0-9.]+):[0-9]+$'
    [[ "$DC_BIND" =~ $re ]] || { echo "bad DC_BIND: $DC_BIND" >&2; exit 1; }
    [[ "$DC_IFACE" =~ ^[A-Za-z0-9._-]+$ ]] && [ -e "/sys/class/net/$DC_IFACE" ] \
        || { echo "no such interface: $DC_IFACE" >&2; exit 1; }
    tmp=$(mktemp "$etc/.config.XXXXXX")
    printf 'bind = "%s"\nweb_dir = "%s/web"\ndante_interface = "%s"\n' "$DC_BIND" "$opt" "$DC_IFACE" > "$tmp"
    chown root:dcontroller "$tmp" && chmod 0640 "$tmp"
    mv "$tmp" "$cfg"
    created_cfg=1
fi
# guard_users (0.1.60 and older) is gone: the generic Dante-leg filter names
# no user (#84). The config refuses unknown keys, so the line goes.
if grep -q '^guard_users *=' "$cfg"; then
    sed -i '/^guard_users *=/d' "$cfg"
    echo "config: removed guard_users (the generic Dante-leg filter names no user)"
fi
chown root:dcontroller "$cfg" && chmod 0640 "$cfg"
# The new binary must accept the config; it also tells us where to probe.
if ! bind=$("$src/dcontroller" --check-config "$cfg"); then
    echo "config $cfg refused by the new version" >&2
    trap - ERR INT TERM HUP
    [ "$created_cfg" = 1 ] && rm -f "$cfg"
    exit 1
fi

# Stage the new release next to the live one.
install -m 0755 "$src/dcontroller" "$opt/dcontroller.new"
rm -rf "$opt/web.new" && cp -r "$src/web" "$opt/web.new" && chmod -R a+rX "$opt/web.new"
install -m 0644 "$src/dcontroller.service" "$unit.new"


# Swap: keep the previous release as *.old until the new one answers.
swapped=1
rm -rf "$opt/web.old" "$opt/dcontroller.old" "$unit.old"
if [ "$had_old" = 1 ]; then
    cp -p "$opt/dcontroller" "$opt/dcontroller.old"
    if [ -f "$unit" ]; then cp -p "$unit" "$unit.old"; fi
fi
if [ -d "$opt/web" ]; then mv "$opt/web" "$opt/web.old"; fi
mv "$opt/web.new" "$opt/web"
mv -f "$opt/dcontroller.new" "$opt/dcontroller"
mv -f "$unit.new" "$unit"
systemctl daemon-reload
systemctl enable -q dcontroller.service
systemctl reset-failed dcontroller.service 2>/dev/null || true
systemctl restart dcontroller.service
healthy || false
served=$(curl -fsS -m 2 "http://$bind/api/version")
trap - ERR INT TERM HUP
echo "dcontroller $served active"
# The rollback needed the previous release only until the new one answered.
rm -rf "$opt/dcontroller.old" "$opt/web.old" "$unit.old"

# The far senders' bridges (#190): their template unit and the server's
# right to start, stop and restart them (polkit, that unit only). A running
# bridge keeps running: its audio goes on across the deploy, and it takes
# this release on the page's Restart. A configured bridge that does not run
# is started; one no longer configured is stopped and disabled.
install -m 0644 "$src/dcontroller-far@.service" /etc/systemd/system/dcontroller-far@.service
install -d -m 0755 /etc/polkit-1/rules.d
install -m 0644 "$src/dcontroller-far.rules" /etc/polkit-1/rules.d/50-dcontroller-far.rules
systemctl daemon-reload
senders=$("$opt/dcontroller" --far-senders "$cfg")
for s in $senders; do
    systemctl enable -q "dcontroller-far@$s.service"
    if systemctl is-active -q "dcontroller-far@$s.service"; then
        echo "far bridge $s: running, left as it is"
    else
        systemctl start "dcontroller-far@$s.service"
        echo "far bridge $s: started"
    fi
done
known=$( { systemctl list-units --all --plain --no-legend 'dcontroller-far@*.service' | awk '{print $1}'
    ls /etc/systemd/system/multi-user.target.wants/ 2>/dev/null | grep '^dcontroller-far@.*\.service$' || true; } | sort -u)
for u in $known; do
    s=${u#dcontroller-far@}; s=${s%.service}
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
