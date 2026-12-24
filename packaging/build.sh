#!/usr/bin/env bash
# Build nacre for this machine as one static binary that runs on any Linux,
# and collect the licences of what is in it.
#
#   packaging/build.sh <outdir>     writes nacre-<amd64|arm64> and copyright-<...>
#
# Needs rustup and musl-tools.
set -euo pipefail

[[ $# -eq 1 ]] || { sed -n '2,7s/^# \{0,1\}//p' "$0" >&2; exit 2; }
mkdir -p "$1"
out=$(cd "$1" && pwd)
cd "$(dirname "$0")/.."
case $(uname -m) in
  x86_64) arch=amd64 ;;
  aarch64) arch=arm64 ;;
  *) echo "no packages for $(uname -m)" >&2; exit 1 ;;
esac
target=$(uname -m)-unknown-linux-musl
rustup target add "$target"
CARGO_PROFILE_RELEASE_STRIP=symbols cargo build --release --locked --target "$target"
cp "target/$target/release/nacre" "$out/nacre-$arch"
headers=$(readelf -l "$out/nacre-$arch")
if [[ $headers == *INTERP* ]]; then
  echo "nacre-$arch is not static" >&2
  exit 1
fi
packaging/third-party.pl "$target" >"$out/copyright-$arch"
