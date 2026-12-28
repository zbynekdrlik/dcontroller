#!/usr/bin/env bash
set -Eeuo pipefail
# The CI package job's check of the move from this project's older name
# (#197, move-in.sh), on a runner with nothing of ours installed (root via
# sudo). Not for a rig box: it installs and breaks things on purpose. It goes
# with move-in.sh once both venues' boxes are moved.
#
# The older install is the real release 1.19.0 with a change in its log, a
# proxy on :443 and a far bridge. Two installs of the new release that fail,
# one early and one at the very end, must leave it running as it was; then
# the good one must carry all of it over.
at_error() {
  local status=$? line=$1
  echo "ci-move-check: exit $status at line $line: $BASH_COMMAND" >&2
  sudo systemctl status --no-pager 'dcontroller*' 'mcontrol*' >&2 || true
  sudo journalctl -n 60 --no-pager >&2 || true
}
trap 'at_error $LINENO' ERR

older=${1:?usage: ci-move-check.sh <dcontroller-1.19.0.tar.gz> <mcontrol-<version>.tar.gz>}
newer=${2:?usage: ci-move-check.sh <dcontroller-1.19.0.tar.gz> <mcontrol-<version>.tar.gz>}
dir=$(mktemp -d)
tar -xzf "$older" -C "$dir"
tar -xzf "$newer" -C "$dir"
old=$(echo "$dir"/dcontroller-*)
new=$(echo "$dir"/mcontrol-*)
url=http://127.0.0.1:8790

sudo DC_BIND=127.0.0.1:8790 DC_IFACE=lo "$old/install.sh"
sudo tee -a /etc/dcontroller/config.toml >/dev/null <<'TOML'

[tls]
listen = ["127.0.0.1:2053"]
proxied = ["127.0.0.1:2054"]
name = "dcontroller.example.org"
token_file = "/etc/dcontroller/none.token"

[sni]
listen = ["127.0.0.1:443"]
default = { address = "127.0.0.1:4443", send_proxy_v2 = true }

[[sni.route]]
name = "dcontroller.example.org"
address = "127.0.0.1:2054"
send_proxy_v2 = true

[[far_bridges]]
sender = "ci-far"
sender_ip = "127.0.0.9"
stream = "127.0.0.1:19000"
ports = [4441, 8801, 4456]
process_id = 1
clock = "system"
TOML
sudo "$old/install.sh"
printf '[Unit]\nAfter=network-online.target dcontroller.service\n[Service]\nExecStart=/bin/true\n' \
  | sudo tee /etc/systemd/system/cloudflared-dcontroller.service >/dev/null
sudo systemctl daemon-reload
# A change in the log: a rename of a device nobody has is refused and logged.
curl -fsS -H 'content-type: application/json' -d '{"device":"ci-move-device","target":"device","name":"ci-move-x"}' "$url/api/rename" >/dev/null
said=$(curl -fsS "$url/api/version")
ids=$(id -u dcontroller):$(id -g dcontroller)
cfg=$(sudo cat /etc/dcontroller/config.toml | sha256sum)

# runs_as <name> <other name> <version>: the install under <name> runs whole, and
# nothing of the other name is left.
runs_as() {
  local name=$1 other=$2 left u
  test "$(curl -fsS "$url/api/version")" = "$3"
  grep -q ci-move-device <<<"$(curl -fsS "$url/api/changes")"
  test "$(id -u "$name"):$(id -g "$name")" = "$ids"
  for u in "$name.service" "$name-sni.service" "$name-far@ci-far.service"; do
    systemctl is-enabled -q "$u"
  done
  systemctl is-active -q "$name.service"
  systemctl is-active -q "$name-sni.service"
  grep -q 'CN = dcontroller.example.org' <<<"$(timeout 15 openssl s_client -connect 127.0.0.1:443 -servername dcontroller.example.org </dev/null 2>/dev/null | openssl x509 -noout -subject)"
  test "$(stat -c %U "/proc/$(systemctl show -p MainPID --value "$name")")" = "$name"
  test "$(sudo stat -c %U:%G "/var/lib/$name/history.db")" = "$name:$name"
  sudo test -f "/etc/polkit-1/rules.d/50-$name-far.rules"
  if id "$other" >/dev/null 2>&1; then echo "the user $other is there"; exit 1; fi
  left=$(sudo find /etc /opt /var/lib -maxdepth 4 \( -name "$other" -o -name "$other.service*" -o -name "$other-*" -o -name "50-$other-*" -o -name '*.moved' \) -not -path '/etc/ssl/*')
  if [ -n "$left" ]; then echo "left of $other: $left"; exit 1; fi
}
runs_as dcontroller mcontrol "$said"

# A program that cannot serve: the first thing to fail after the move.
bad="$dir/bad-program" && cp -r "$new" "$bad"
cat > "$bad/mcontrol" <<SH
#!/bin/sh
case \$1 in --check-config|--sni-config|--far-senders) exec "$new/mcontrol" "\$@" ;; esac
exit 3
SH
if sudo "$bad/install.sh"; then echo "a program that cannot serve was installed"; exit 1; fi
runs_as dcontroller mcontrol "$said"
test "$(sudo cat /etc/dcontroller/config.toml | sha256sum)" = "$cfg"

# A proxy that does not start: the last thing to fail, when the new server
# has answered already.
bad="$dir/bad-proxy" && cp -r "$new" "$bad"
sed -i 's|^ExecStart=.*|ExecStart=/nonexistent/haproxy|' "$bad/mcontrol-sni.service"
if sudo "$bad/install.sh"; then echo "a proxy that does not start was installed"; exit 1; fi
runs_as dcontroller mcontrol "$said"
test "$(sudo cat /etc/dcontroller/config.toml | sha256sum)" = "$cfg"

# The good one.
sudo "$new/install.sh"
now=$(curl -fsS "$url/api/version")
test "$now" != "$said"
runs_as mcontrol dcontroller "$now"
test "$(sudo grep -c '/etc/mcontrol/none.token\|/opt/mcontrol/web' /etc/mcontrol/config.toml)" = 2
grep -qx 'After=network-online.target mcontrol.service' /etc/systemd/system/cloudflared-dcontroller.service
# And an update after it is one like any other.
sudo "$new/install.sh"
runs_as mcontrol dcontroller "$now"

# The next steps begin with nothing of ours.
sudo systemctl disable --now mcontrol.service mcontrol-sni.service mcontrol-far@ci-far.service
sudo rm -rf /opt/mcontrol /etc/mcontrol /var/lib/mcontrol /etc/systemd/system/mcontrol* \
  /etc/systemd/system/cloudflared-dcontroller.service /etc/polkit-1/rules.d/50-mcontrol-far.rules
sudo systemctl daemon-reload
echo "ci-move-check: moved, and moved back twice"
