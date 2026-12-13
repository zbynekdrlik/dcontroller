#!/usr/bin/env bash
# Build a release bundle: dcontroller-<version>.tar.gz with the server binary,
# the trunk dist as web/, the systemd units and install.sh. Prints the path.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
(cd crates/web && trunk build --release --locked >&2)
cargo build --release --locked -p dcontroller >&2
ver=$(sed -n '/^\[workspace.package\]/,/^\[/{s/^version = "\(.*\)"/\1/p}' Cargo.toml | head -1)
test -n "$ver"
out="$root/target/bundle/dcontroller-$ver"
rm -rf "$out" && mkdir -p "$out"
cp target/release/dcontroller "$out/"
cp -r crates/web/dist "$out/web"
cp deploy/dcontroller.service deploy/dcontroller-sni.service "deploy/dcontroller-far@.service" deploy/dcontroller-far.rules deploy/install.sh deploy/dante-guard.sh deploy/dante-leg.nft deploy/dante-guard.service "$out/"
tar -C "$root/target/bundle" -czf "$out.tar.gz" "dcontroller-$ver"
echo "$out.tar.gz"
