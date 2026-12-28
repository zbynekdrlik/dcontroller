# shellcheck shell=bash
# Sourced by install.sh: moves an install of before 28.12.2026, when this
# project was called dcontroller (#197), to its new name, once per box.
#
# Moved: the system user and group (the ids stay, so every file keeps its
# owner), /etc, /opt and /var/lib/dcontroller, the units with their enabled
# state, the polkit rule; the paths inside the config follow. Each step puts
# its way back on `back` once it is done; `move_back` runs them all, the last
# first, and starts the units that ran before. install.sh calls it on every
# exit that is not a finished install. The old files a way back needs stay
# beside as *.moved until `move_done`.
#
# The old proxy keeps :443 (the other apps' pages go through it) until
# install.sh has the new one ready (`move_proxy`). The tunnel's own unit
# (cloudflared-dcontroller.service) keeps its name; it only learns after
# whom it starts.

was=dcontroller
now=mcontrol
units=/etc/systemd/system
polkit=/etc/polkit-1/rules.d
moved=0        # a move has begun and is not finished
back=()        # the ways back, first to last
ran=()         # the old units that ran before the move
was_on=()      # the old units that were enabled

# An older install is here and the new one is not. An older folder beside a
# new install is a move that was cut off (the power went): nobody guesses.
move_needed() {
    [ -d "/etc/$was" ] && [ ! -e "/etc/$now" ] && return 0
    local dir
    for dir in "/etc/$was" "/opt/$was" "/var/lib/$was" "$units/$was.service" "$units/$was.service.moved"; do
        [ ! -e "$dir" ] || { echo "$dir is there beside an install of $now: look at it first; nothing changed" >&2; exit 1; }
    done
    return 1
}

# <unit>: it runs, or it is between two tries (a far bridge without its
# sender): either way it is one to start again.
runs() {
    case $(systemctl show -p ActiveState --value "$1") in active|activating|reloading) return 0 ;; esac
    return 1
}

# The old units on this box: the server, its proxy, the far bridges.
old_units() {
    {
        systemctl list-unit-files --no-legend --plain "$was.service" "$was-sni.service" || true
        systemctl list-units --all --no-legend --plain "$was-far@*.service" || true
        find "$units/multi-user.target.wants" -maxdepth 1 -name "$was-far@*.service" -printf '%f\n' || true
    } | awk '{print $1}' | sort -u
}

move_in() {
    local u dir old
    for dir in "/opt/$now" "/var/lib/$now"; do
        [ ! -e "$dir" ] || { echo "$dir is there beside an install of $was: look at it first; nothing changed" >&2; return 1; }
    done
    if id "$now" >/dev/null 2>&1; then
        echo "the user $now is there beside an install of $was: look at it first; nothing changed" >&2
        return 1
    fi
    echo "this box has the older install $was: moving it to $now"
    old=$(old_units)
    for u in $old; do
        if runs "$u"; then ran+=("$u"); fi
        if systemctl is-enabled -q "$u"; then was_on+=("$u"); fi
    done
    moved=1
    # A signal between a step and the note of its way back would lose that
    # way: none is heard until the last step is noted (its commands inherit
    # that). install.sh hears them again from there on.
    trap '' INT TERM HUP
    # usermod refuses while anything of the user's runs. The proxy is not.
    for u in $old; do
        [ "$u" = "$was-sni.service" ] || systemctl stop "$u"
    done
    usermod -l "$now" -d "/home/$now" "$was"
    back+=("usermod -l $was -d /home/$was $now")
    groupmod -n "$now" "$was"
    back+=("groupmod -n $was $now")
    for dir in /etc /opt /var/lib; do
        [ -d "$dir/$was" ] || continue
        mv "$dir/$was" "$dir/$now"
        back+=("mv $dir/$now $dir/$was")
    done
    if [ -e "/opt/$now/$was" ]; then
        mv "/opt/$now/$was" "/opt/$now/$now"
        back+=("mv /opt/$now/$now /opt/$now/$was")
    fi
    cp -p "/etc/$now/config.toml" "/etc/$now/config.toml.before-$now"
    back+=("mv -f /etc/$now/config.toml.before-$now /etc/$now/config.toml")
    if [ -f "/etc/$now/sni.cfg" ]; then
        cp -p "/etc/$now/sni.cfg" "/etc/$now/sni.cfg.before-$now"
        back+=("mv -f /etc/$now/sni.cfg.before-$now /etc/$now/sni.cfg")
    fi
    sed -i -E "s#/(etc|opt|var/lib)/$was/#/\1/$now/#g" "/etc/$now/config.toml"
    # The old units go off and their files aside, so that neither a boot nor
    # a hand starts them on folders that are gone.
    for u in "${was_on[@]}"; do
        systemctl disable -q "$u"
        back+=("systemctl enable -q $u")
    done
    for u in "$was.service" "$was-sni.service" "$was-far@.service"; do
        [ -f "$units/$u" ] || continue
        mv "$units/$u" "$units/$u.moved"
        back+=("mv $units/$u.moved $units/$u")
    done
    if [ -f "$polkit/50-$was-far.rules" ]; then
        mv "$polkit/50-$was-far.rules" "$polkit/50-$was-far.moved"
        back+=("mv $polkit/50-$was-far.moved $polkit/50-$was-far.rules")
    fi
    systemctl daemon-reload
    trap 'exit 1' INT TERM HUP PIPE
}

# The new proxy is about to take :443: the old one lets go of it.
move_proxy() {
    [ "$moved" = 1 ] && runs "$was-sni.service" || return 0
    systemctl stop "$was-sni.service"
    systemctl reset-failed "$was-sni.service" 2>/dev/null || true
}

# The old install answers again and all of its units run, within ~20 s: a
# unit of `Type=simple` counts as started even when its program ends at once.
runs_again() {
    local i u bind up
    bind=$("/opt/$was/$was" --check-config "/etc/$was/config.toml") || return 1
    for ((i = 0; i < 40; i++)); do
        up=1
        for u in "${ran[@]}"; do runs "$u" || up=0; done
        if [ "$up" = 1 ] && curl -fsS -m 2 "http://$bind/api/version" >/dev/null 2>&1; then return 0; fi
        sleep 0.5
    done
    return 1
}

# Everything as it was; says whether it is. `swapped` is install.sh's: the
# new program is (partly) in the place of the old one, which is beside.
move_back() {
    [ "$moved" = 1 ] || return 0
    moved=0
    local i u failed=0
    echo "moving back to $was" >&2
    for u in "$now.service" "$now-sni.service" $(systemctl list-units --all --no-legend --plain "$now-far@*.service" | awk '{print $1}'); do
        systemctl disable --now -q "$u" 2>/dev/null
        systemctl reset-failed "$u" 2>/dev/null
    done
    rm -f "$units/$now".service* "$units/$now"-sni.service* "$units/$now-far@.service" "$polkit/50-$now-far.rules"
    rm -rf "/opt/$now/web.new" "/opt/$now/$now.new"
    if [ "${swapped:-0}" = 1 ]; then
        if [ -e "/opt/$now/$now.old" ]; then mv -f "/opt/$now/$now.old" "/opt/$now/$now" || failed=1; fi
        if [ -d "/opt/$now/web.old" ]; then
            rm -rf "/opt/$now/web"
            mv "/opt/$now/web.old" "/opt/$now/web" || failed=1
        fi
    fi
    for ((i = ${#back[@]} - 1; i >= 0; i--)); do
        # The units' files are back by now: systemd reads them before it
        # enables them.
        case ${back[i]} in "systemctl enable"*) systemctl daemon-reload ;; esac
        # shellcheck disable=SC2086 # a command written above, no blanks in its words
        ${back[i]} || { echo "way back failed: ${back[i]}" >&2; failed=1; }
    done
    systemctl daemon-reload
    for u in "${ran[@]}"; do
        systemctl reset-failed "$u" 2>/dev/null
        systemctl start "$u" || { echo "$u did not start again" >&2; failed=1; }
    done
    runs_again || { echo "$was does not answer again" >&2; failed=1; }
    if [ "$failed" = 0 ]; then
        echo "moved back: $was runs as before" >&2
    else
        echo "the way back to $was is NOT complete, see above" >&2
    fi
}

# The new install is finished: what was kept for the way back goes.
move_done() {
    [ "$moved" = 1 ] || return 0
    moved=0
    rm -f "$units/$was.service.moved" "$units/$was-sni.service.moved" "$units/$was-far@.service.moved" \
        "$polkit/50-$was-far.moved" "/etc/$now/sni.cfg.before-$now"
    if [ -f "$units/cloudflared-$was.service" ]; then
        sed -i "/^After=/s/\b$was\.service/$now.service/" "$units/cloudflared-$was.service"
    fi
    systemctl daemon-reload
    echo "moved: $was is $now on this box"
}
