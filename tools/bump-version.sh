#!/usr/bin/env bash
# Sets the workspace version and removes the build outputs of the older ones
# (#327): Cargo puts a crate's version into the name of its outputs and never
# deletes one, 22 programs a version (37 GB in target/ on 23.12.2026).
# Usage: tools/bump-version.sh 0.1.218
set -euo pipefail

new="${1:?usage: tools/bump-version.sh <x.y.z>}"
[[ "$new" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "not a version: $new" >&2; exit 1; }
cd "$(dirname "$0")/.."

# Before the version changes: Cargo cleans the packages of the current lock.
# Ours and dstack's (its tag moves); every other dependency stays built.
cargo clean \
  -p dcontroller -p dcontroller-api -p dcontroller-web -p buildver \
  -p dstack -p dstack-far -p dlink

sed -i -E "0,/^version = \"[^\"]+\"/s//version = \"$new\"/" Cargo.toml
grep -q "^version = \"$new\"" Cargo.toml || { echo "Cargo.toml has no version line" >&2; exit 1; }
cargo update --workspace --offline
git diff --stat -- Cargo.toml Cargo.lock
