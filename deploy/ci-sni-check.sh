#!/usr/bin/env bash
set -Eeuo pipefail
# The CI package job's check of [sni] (#247), on a runner where the bundle
# is installed as a systemd service (root via sudo, apt, network
# namespaces). Not for a rig box: it installs and breaks things on purpose.
#
# [sni]: the box's SNI proxy (HAProxy, dcontroller-sni.service)
# sends dcontroller's name to its [tls] proxied listener and every
# other name (and none) to a stand-in for presenter: a second
# dcontroller that reads PROXY v2 on 127.0.0.1:4443 and serves TLS
# for presenter.example.org. The LAN client is a network namespace
# with its own address; both apps must name it from the header.
# A failed check says where, with the proxy's and the server's state.
on_error() {
  local status=$? line=$1
  echo "ci-sni-check: exit $status at line $line: $BASH_COMMAND" >&2
  sudo systemctl status --no-pager dcontroller-sni.service >&2 || true
  sudo journalctl -u dcontroller-sni.service -n 40 --no-pager >&2 || true
  sudo journalctl -u dcontroller.service -n 20 --no-pager >&2 || true
}
trap 'on_error $LINENO' ERR

bundle=${1:?usage: ci-sni-check.sh <dcontroller-<version>.tar.gz>}
dir=$(mktemp -d)
tar -xzf "$bundle" -C "$dir"
rel=$(echo "$dir"/dcontroller-*)
cfg=/etc/dcontroller/config.toml
had_haproxy=no
if dpkg -s haproxy >/dev/null 2>&1; then had_haproxy=yes; fi
# Without [sni] nothing of the proxy is installed or touched.
sudo "$rel/install.sh"
test ! -e /etc/dcontroller/sni.cfg
test ! -e /etc/systemd/system/dcontroller-sni.service
now=no
if dpkg -s haproxy >/dev/null 2>&1; then now=yes; fi
test "$now" = "$had_haproxy"

sudo ip netns add lanns
sudo ip link add lan0 type veth peer name lan0p
sudo ip link set lan0p netns lanns
sudo ip addr add 10.96.7.2/24 dev lan0
sudo ip link set lan0 up
sudo ip netns exec lanns ip addr add 10.96.7.9/24 dev lan0p
sudo ip netns exec lanns ip link set lan0p up
sb=$(mktemp -d)
cat > "$sb/config.toml" <<EOF
bind = "127.0.0.1:8792"
web_dir = "/opt/dcontroller/web"
changes_log = "$sb/changes.jsonl"
history_db = "$sb/history.db"

[tls]
listen = ["127.0.0.1:18443"]
proxied = ["127.0.0.1:4443"]
name = "presenter.example.org"
store = "$sb/tls"
token_file = "$sb/none.token"
directory = "http://127.0.0.1:9/directory"
cloudflare_api = "http://127.0.0.1:9/client/v4"
EOF
( setsid /opt/dcontroller/dcontroller "$sb/config.toml" > "$sb/log" 2>&1 < /dev/null & )

sudo tee -a "$cfg" >/dev/null <<'EOF'

[tls]
listen = ["127.0.0.1:2053"]
proxied = ["127.0.0.1:2054"]
name = "dcontroller.newlevel.media"
directory = "http://127.0.0.1:9/directory"
cloudflare_api = "http://127.0.0.1:9/client/v4"

[sni]
listen = ["10.96.7.2:443", "127.0.0.1:443"]
default = { address = "127.0.0.1:4443", send_proxy_v2 = true }

[[sni.route]]
name = "dcontroller.newlevel.media"
address = "127.0.0.1:2054"
send_proxy_v2 = true
EOF
sudo "$rel/install.sh"
systemctl is-active -q dcontroller-sni.service
systemctl is-enabled -q dcontroller-sni.service
if systemctl is-enabled -q haproxy.service; then echo "the distro's haproxy.service is enabled"; exit 1; fi
if systemctl is-active -q haproxy.service; then echo "the distro's haproxy.service runs"; exit 1; fi
sudo /opt/dcontroller/dcontroller --sni-config "$cfg" | sudo cmp - /etc/dcontroller/sni.cfg
sudo /usr/sbin/haproxy -c -f /etc/dcontroller/sni.cfg
left=$(sudo find /etc/dcontroller -maxdepth 1 -name '.sni.cfg.*')
if [ -n "$left" ]; then echo "a temporary sni.cfg is left: $left"; exit 1; fi
for port in 2054 4443; do
  for _ in $(seq 1 40); do grep -q "127.0.0.1:$port " <<<"$(ss -ltn)" && break; sleep 0.5; done
  grep -q "127.0.0.1:$port " <<<"$(ss -ltn)" || { echo "nothing listens on 127.0.0.1:$port"; cat "$sb/log"; exit 1; }
done
listening=$(sudo ss -ltnp)
grep '10.96.7.2:443 ' <<<"$listening" | grep -q haproxy

# cert <host> <s_client args>: the subject of the certificate :443 presents.
cert() {
  local host=$1; shift
  local run=()
  [ "$host" = 10.96.7.2 ] && run=(sudo ip netns exec lanns)
  "${run[@]}" timeout 15 openssl s_client -connect "$host:443" "$@" </dev/null 2>/dev/null | openssl x509 -noout -subject
}
for host in 10.96.7.2 127.0.0.1; do
  [[ "$(cert "$host" -servername dcontroller.newlevel.media)" == *"CN = dcontroller.newlevel.media"* ]]
  [[ "$(cert "$host" -servername DController.NewLevel.media)" == *"CN = dcontroller.newlevel.media"* ]]
  [[ "$(cert "$host" -servername presenter.example.org)" == *"CN = presenter.example.org"* ]]
  [[ "$(cert "$host" -noservername)" == *"CN = presenter.example.org"* ]]
done
# dcontroller's proxied port closes a client without the header.
if timeout 15 openssl s_client -connect 127.0.0.1:2054 -servername dcontroller.newlevel.media </dev/null 2>/dev/null | grep -q 'BEGIN CERTIFICATE'; then
  echo "the proxied listener served TLS without a PROXY header"; exit 1
fi

# The LAN client through the proxy: named lan:10.96.7.9 by both
# apps, its forged Access user dropped, the far bridge's routes
# refused; the box itself (loopback through the proxy) is the box.
lan() { sudo ip netns exec lanns curl -fsSk --resolve "$1:443:10.96.7.2" -H 'content-type: application/json' -H 'cf-access-authenticated-user-email: forged@example.org' -d "$3" "https://$1$2"; }
plan='{"sender":"ci-sni","old":"a","new":"b"}'
grep -q 'only a far bridge on this box asks this' <<<"$(lan dcontroller.newlevel.media /api/far/plan "$plan")"
grep -q 'only a far bridge on this box asks this' <<<"$(lan presenter.example.org /api/far/plan "$plan")"
box=$(curl -fsSk --resolve dcontroller.newlevel.media:443:127.0.0.1 -H 'content-type: application/json' -d "$plan" https://dcontroller.newlevel.media/api/far/plan)
grep -q 'ci-sni is not a configured far sender' <<<"$box"
grep -q '"ok":false' <<<"$(lan dcontroller.newlevel.media /api/rename '{"device":"ci-sni-device","target":"device","name":"ci-sni-x"}')"
logged=""
for _ in $(seq 1 20); do
  journal=$(sudo journalctl -u dcontroller.service --no-pager)
  logged=$(sed 's/\x1b\[[0-9;]*m//g' <<<"$journal" | grep 'ci-sni-device' || true)
  [ -n "$logged" ] && break
  sleep 0.5
done
echo "$logged"
grep -q 'user=lan:10.96.7.9' <<<"$logged"
if grep -q forged <<<"$logged"; then echo "the forged Access user was kept"; exit 1; fi

# The proxy logs each routing decision: the name, the backend, the client.
for want in 'sni=dcontroller.newlevel.media backend=dcontroller.newlevel.media client=10.96.7.9:' \
            'sni=presenter.example.org backend=default client=10.96.7.9:' \
            'sni=- backend=default client=10.96.7.9:' \
            'sni=dcontroller.newlevel.media backend=dcontroller.newlevel.media client=127.0.0.1:'; do
  for _ in $(seq 1 20); do
    log=$(sudo journalctl -u dcontroller-sni.service --no-pager)
    grep -qF "$want" <<<"$log" && break
    sleep 0.5
  done
  grep -qF "$want" <<<"$log" || { echo "not logged: $want"; tail -20 <<<"$log"; exit 1; }
done

# An unchanged proxy keeps running across an install.
pid=$(systemctl show -p MainPID --value dcontroller-sni.service)
sudo "$rel/install.sh"
test "$(systemctl show -p MainPID --value dcontroller-sni.service)" = "$pid"

# A config haproxy refuses changes nothing: not the proxy, not dcontroller.
sudo cp /etc/dcontroller/sni.cfg "$dir/sni.cfg.keep"
bad="$dir/bad-sni" && cp -r "$rel" "$bad"
cat > "$bad/dcontroller" <<'SH'
#!/bin/sh
case "$1" in
  --check-config) echo 127.0.0.1:8790 ;;
  --sni-config) printf 'frontend x\n    no-such-keyword\n' ;;
  *) exit 3 ;;
esac
SH
chmod +x "$bad/dcontroller"
if sudo "$bad/install.sh"; then echo "a config haproxy refuses was installed"; exit 1; fi
sudo cmp "$dir/sni.cfg.keep" /etc/dcontroller/sni.cfg
cmp "$rel/dcontroller" /opt/dcontroller/dcontroller
test "$(systemctl show -p MainPID --value dcontroller-sni.service)" = "$pid"
left=$(sudo find /etc/dcontroller -maxdepth 1 -name '.sni.cfg.*')
if [ -n "$left" ]; then echo "a temporary sni.cfg is left: $left"; exit 1; fi

# A proxy that cannot bind gets its previous config back.
sudo cp "$cfg" "$dir/config.keep"
sudo sed -i 's/^listen = \["10.96.7.2:443", "127.0.0.1:443"\]$/listen = ["10.96.8.2:443"]/' "$cfg"
sudo grep -q '^listen = \["10.96.8.2:443"\]$' "$cfg"
if sudo "$rel/install.sh"; then echo "a proxy that cannot bind was installed"; exit 1; fi
sudo cmp "$dir/sni.cfg.keep" /etc/dcontroller/sni.cfg
systemctl is-active -q dcontroller-sni.service
[[ "$(cert 10.96.7.2 -servername dcontroller.newlevel.media)" == *"CN = dcontroller.newlevel.media"* ]]
# A first proxy that cannot bind is stopped, disabled and removed.
sudo systemctl disable --now dcontroller-sni.service
sudo rm /etc/dcontroller/sni.cfg /etc/systemd/system/dcontroller-sni.service
sudo systemctl daemon-reload
if sudo "$rel/install.sh"; then echo "a first proxy that cannot bind was installed"; exit 1; fi
test ! -e /etc/dcontroller/sni.cfg
test ! -e /etc/systemd/system/dcontroller-sni.service
if systemctl is-active -q dcontroller-sni.service; then echo "the failed first proxy runs"; exit 1; fi
# Back to the good config: the proxy runs again.
sudo cp "$dir/config.keep" "$cfg"
sudo "$rel/install.sh"
[[ "$(cert 10.96.7.2 -servername presenter.example.org)" == *"CN = presenter.example.org"* ]]
