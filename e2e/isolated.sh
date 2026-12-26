#!/usr/bin/env bash
# Runs a command (the E2E suite) in a network namespace of its own
# (dcontroller #95). The suite's server, its test device and the specs'
# packets (fake dstack peers, mDNS floods, 96 s Dante browsers) are all on
# one host and multicast loops back, so they need no real network; on a
# real one they reach every Dante device on it. Inside: `lo` and a dummy
# interface `e2e0` (multicast on, its own subnet, the default route), and
# nothing else. `playwright.config.ts` refuses to run anywhere else.
#
#   e2e/isolated.sh npx playwright test [args]
#
# Needs unprivileged user namespaces. Ubuntu 24.04 restricts them through
# AppArmor: CI lifts it (kernel.apparmor_restrict_unprivileged_userns=0);
# on dev1 this account has its own unshare with an AppArmor profile
# (airuleset#1337), used when present.
set -euo pipefail

if [ "${DC_E2E_NETNS:-}" != 1 ]; then
    u=/usr/local/lib/airuleset/userns/dcontroller/unshare
    [ -x "$u" ] || u=unshare
    exec "$u" --user --map-root-user --net --mount env DC_E2E_NETNS=1 "$0" "$@"
fi
# dstack reads an interface's MAC from /sys/class/net: a sysfs of this
# namespace, not the host's.
mount -t sysfs sysfs /sys
# Ports the system picks stay off the devices' fixed ones (29800-31879): on
# CI one of them was taken before the test device bound it (run 51977688043,
# 26.12.2026). The range found is said, so the next log tells whether it was
# another than Linux's own.
echo "isolated.sh: ports picked by the system: $(tr '\t' '-' < /proc/sys/net/ipv4/ip_local_port_range)"
echo "32768 60999" > /proc/sys/net/ipv4/ip_local_port_range
ip link set lo up
ip link add e2e0 type dummy
ip link set e2e0 multicast on up
ip addr add 10.199.0.1/24 dev e2e0
# A second address for the bridge test device (#108).
ip addr add 10.199.0.2/24 dev e2e0
# A third for a device a spec switches on and off (#122).
ip addr add 10.199.0.3/24 dev e2e0
# A fourth: with the third, two devices with one name (#169).
ip addr add 10.199.0.4/24 dev e2e0
# A fifth: another controller that re-patches the test device (#175).
ip addr add 10.199.0.6/24 dev e2e0
# Another network the server only listens on (#188): a device that moved
# off the Dante network is heard there.
ip link add e2e1 type dummy
ip link set e2e1 multicast on up
ip addr add 10.198.0.1/24 dev e2e1
ip addr add 10.198.0.5/24 dev e2e1
# Two stand-in MikroTik switches on the LAN the server reads them on (#215).
ip addr add 10.198.0.11/24 dev e2e1
ip addr add 10.198.0.12/24 dev e2e1
ip route add default via 10.199.0.254 dev e2e0 onlink
# Names (#345): the suite's own DNS stand-in on loopback (`global-setup.ts`
# `startDns`), in place of the host's, which nothing here reaches.
mkdir -p "$(dirname "$0")/.run"
echo "nameserver 127.0.0.1" > "$(dirname "$0")/.run/resolv.conf"
mount --bind "$(dirname "$0")/.run/resolv.conf" /etc/resolv.conf
exec "$@"
