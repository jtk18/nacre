#!/usr/bin/env bash
# Build the package site: an apt repository, a yum repository, the public key
# and a page saying how to use them. It is all static files.
#
#   packaging/site.sh <dir of .deb and .rpm files> <outdir> <signing key id>
#
# The whole site is rebuilt from the packages each time, so there is no state
# to keep. The key must be in gpg's keyring, and every .rpm signed with it.
# Needs apt-ftparchive (apt-utils), createrepo_c, rpm and gpg.
set -euo pipefail

[[ $# -eq 3 ]] || { sed -n '2,9s/^# \{0,1\}//p' "$0" >&2; exit 2; }
here=$(cd "$(dirname "$0")" && pwd)
packages=$(cd "$1" && pwd) key=$3
URL=${SITE_URL:-https://jtk18.github.io/nacre}
mkdir -p "$2"
cd "$2"
[[ -z $(ls -A) ]] || { echo "$2 is not empty" >&2; exit 1; }

sign() { gpg --batch --yes --local-user "$key" --digest-algo SHA256 "$@"; }
gpg --batch --armor --export "$key" >nacre.asc
[[ -s nacre.asc ]] || { echo "no key $key in gpg's keyring" >&2; exit 1; }

# apt
mkdir -p deb/pool/main/n/nacre
cp "$packages"/*.deb deb/pool/main/n/nacre/
(
  cd deb
  for arch in amd64 arm64; do
    dir=dists/stable/main/binary-$arch
    mkdir -p "$dir"
    apt-ftparchive --arch "$arch" packages pool >"$dir/Packages"
    [[ -s $dir/Packages ]] || { echo "no $arch .deb" >&2; exit 1; }
    gzip -9nk "$dir/Packages"
    # Under a name that is never reused, so that a cached old index can't be
    # paired with a new InRelease.
    mkdir -p "$dir/by-hash/SHA256"
    for f in "$dir"/Packages "$dir"/Packages.gz; do
      cp "$f" "$dir/by-hash/SHA256/$(sha256sum "$f" | cut -d' ' -f1)"
    done
  done
  apt-ftparchive \
    -o APT::FTPArchive::Release::Origin=nacre \
    -o APT::FTPArchive::Release::Label=nacre \
    -o APT::FTPArchive::Release::Suite=stable \
    -o APT::FTPArchive::Release::Codename=stable \
    -o APT::FTPArchive::Release::Architectures="amd64 arm64" \
    -o APT::FTPArchive::Release::Components=main \
    -o APT::FTPArchive::Release::Acquire-By-Hash=yes \
    release dists/stable >Release.tmp
  mv Release.tmp dists/stable/Release
  sign --clearsign -o dists/stable/InRelease dists/stable/Release
  sign --armor --detach-sign -o dists/stable/Release.gpg dists/stable/Release
)
cat >nacre.sources <<EOF
Types: deb
URIs: $URL/deb
Suites: stable
Components: main
Signed-By: /etc/apt/keyrings/nacre.asc
EOF

# yum
rpmdb=$(mktemp -d)
trap 'rm -rf "$rpmdb"' EXIT
rpmkeys --dbpath "$rpmdb" --import nacre.asc
for arch in x86_64 aarch64; do
  mkdir -p "rpm/$arch"
  cp "$packages"/*."$arch".rpm "rpm/$arch/"
  for f in "rpm/$arch"/*.rpm; do
    # An unsigned package passes --checksig, so look for the word as well.
    [[ $(rpmkeys --dbpath "$rpmdb" --checksig "$f") == *"signatures OK" ]] ||
      { echo "$f is not signed with $key" >&2; exit 1; }
  done
  createrepo_c --quiet --general-compress-type gz "rpm/$arch"
  sign --armor --detach-sign "rpm/$arch/repodata/repomd.xml"
done
cat >nacre.repo <<EOF
[nacre]
name=nacre
baseurl=$URL/rpm/\$basearch
enabled=1
gpgcheck=1
repo_gpgcheck=1
gpgkey=$URL/nacre.asc
EOF

fingerprint=$(gpg --batch --with-colons --fingerprint "$key" | awk -F: '$1 == "fpr" { print $10; exit }')
sed -e "s|@URL@|$URL|g" -e "s|@FINGERPRINT@|$fingerprint|g" "$here/index.html" >index.html
