#!/usr/bin/env bash
# Put a built nacre into a .deb and an .rpm.
#
#   packaging/package.sh <binary> <copyright file> <amd64|arm64> <version> <outdir>
#
# Needs nfpm. With SIGN_WITH set to the id of a key in gpg's keyring, the .rpm
# is signed. (apt checks its repository's signature, not one in the .deb.)
set -euo pipefail

[[ $# -eq 5 ]] || { sed -n '2,7s/^# \{0,1\}//p' "$0" >&2; exit 2; }
here=$(cd "$(dirname "$0")" && pwd)
STAGE=$(mktemp -d)
trap 'rm -rf "$STAGE"' EXIT
install -m 755 "$1" "$STAGE/nacre"
install -m 644 "$2" "$STAGE/copyright"
export STAGE ARCH=$3 VERSION=$4
mkdir -p "$5"
for kind in deb rpm; do
  nfpm package --config "$here/nfpm.yaml" --packager "$kind" --target "$5/"
done
if [[ -n ${SIGN_WITH:-} ]]; then
  case $3 in amd64) rpmarch=x86_64 ;; arm64) rpmarch=aarch64 ;; esac
  # Not nfpm's own signing, which dates the signature 1970, before the key.
  rpmsign --define "__gpg $(command -v gpg)" --define "_gpg_name $SIGN_WITH" \
    --addsign "$5/nacre-$4-1.$rpmarch.rpm" >/dev/null
fi
