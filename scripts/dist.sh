#!/usr/bin/env bash
# Builds the release binary and prints its identity. Nothing is uploaded anywhere.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build --release --locked
target=$(rustc -vV | sed -n 's/^host: //p')
version=$(sed -n 's/^version = "\(.*\)"/\1/p' crates/cli/Cargo.toml | head -1)
[ -n "$version" ] || version=$(cargo metadata --no-deps --format-version 1 | sed -n 's/.*"name":"warroom-cli","version":"\([^"]*\)".*/\1/p')
protocol=$(sed -n 's/.*PROTOCOL_MAJOR: u8 = \([0-9]*\).*/\1/p' crates/core/src/version.rs)

bin=target/release/warroom
[ -f "$bin.exe" ] && bin="$bin.exe"
sha=$(sha256sum "$bin" | cut -d' ' -f1)
name="warroom-$version-$target"
case "$bin" in *.exe) name="$name.exe" ;; esac

mkdir -p dist
cp "$bin" "dist/$name"
tar -C dist -czf "dist/$name.tar.gz" "$name"

echo "warroom $version (protocol $protocol)"
echo "  target : $target"
echo "  sha256 : $sha  $name"
echo "  built  : $(date -u +%Y-%m-%dT%H:%M:%SZ)"
echo "  dist   : dist/$name (and .tar.gz)"
