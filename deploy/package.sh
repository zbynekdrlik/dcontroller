#!/usr/bin/env bash
# Build a release bundle: mcontrol-<version>.tar.gz with the server binary,
# the trunk dist as web/, the systemd units and install.sh. Prints the path.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
(cd crates/web && trunk build --release --locked >&2)
cargo build --release --locked -p mcontrol >&2
ver=$(sed -n '/^\[workspace.package\]/,/^\[/{s/^version = "\(.*\)"/\1/p}' Cargo.toml | head -1)
test -n "$ver"
out="$root/target/bundle/mcontrol-$ver"
rm -rf "$out" && mkdir -p "$out"
cp target/release/mcontrol "$out/"
cp -r crates/web/dist "$out/web"
cp deploy/mcontrol.service deploy/mcontrol-sni.service "deploy/mcontrol-far@.service" deploy/mcontrol-far.rules deploy/install.sh deploy/move-in.sh deploy/dante-guard.sh deploy/dante-leg.nft deploy/dante-guard.service "$out/"
tar -C "$root/target/bundle" -czf "$out.tar.gz" "mcontrol-$ver"
echo "$out.tar.gz"
