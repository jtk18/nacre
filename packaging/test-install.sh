#!/usr/bin/env bash
# Install nacre from the package site the way index.html says to, and use it.
# Run as root in a throwaway container, with the repository at /repo:
#
#   docker run --rm --network host -v "$PWD:/repo:ro" debian:13 \
#     /repo/packaging/test-install.sh <version> [site URL]
set -euo pipefail

version=$1 real=https://jtk18.github.io/nacre
url=${2:-$real}
repo=$(cd "$(dirname "$0")/.." && pwd)
. /etc/os-release
echo "== $PRETTY_NAME $(uname -m), from $url"

quiet() { "$@" >/tmp/log 2>&1 || { cat /tmp/log; exit 1; }; }
# The site's files name its real address; point them at the one under test.
fetch() { curl -fsSL --create-dirs -o "$2" "$url/$1"; sed -i "s|$real|$url|g" "$2"; }

if command -v apt-get >/dev/null; then
  export DEBIAN_FRONTEND=noninteractive
  quiet apt-get update
  # An image's old perl-base keeps apt 3 from installing what nacre recommends
  quiet apt-get upgrade -y
  quiet apt-get install -y ca-certificates curl
  fetch nacre.asc /etc/apt/keyrings/nacre.asc
  fetch nacre.sources /etc/apt/sources.list.d/nacre.sources
  # apt only warns about an index it can't use
  quiet apt-get update -o APT::Update::Error-Mode=any
  quiet apt-get install -y nacre
  files=$(dpkg -L nacre)
else
  fetch nacre.repo /etc/yum.repos.d/nacre.repo
  quiet dnf -y install nacre
  files=$(rpm -ql nacre)
fi

[[ $(nacre --version) == "nacre $version" ]] || { nacre --version; exit 1; }
! grep -qx /usr/bin/cover <<<"$files" || { echo "the package has a cover of its own" >&2; exit 1; }

# A database Devel::Cover wrote, reported without any perl
cp -R "$repo/tests/golden/convoluted/cover_db" /tmp/db
nacre report --json --db /tmp/db --outputdir /tmp/out >/dev/null
[[ -s /tmp/out/cover.json ]]
echo "report: ok"

# And collecting, with the distribution's own Devel::Cover. RHEL has none.
if [[ ${PLATFORM_ID:-} == platform:el* ]]; then
  echo "test: skipped, no Devel::Cover package"
else
  perl -MJSON::MaybeXS -MDevel::Cover::DB -e 'print "Devel::Cover $Devel::Cover::DB::VERSION\n"'
  mkdir -p /tmp/dist/lib /tmp/dist/t
  cd /tmp/dist
  printf 'package One;\nsub f { $_[0] ? 1 : 2 }\n1;\n' >lib/One.pm
  printf 'use Test::More tests => 1;\nuse One;\nis One::f(1), 1;\n' >t/one.t
  nacre test -I lib t/one.t
  echo "test: ok"
fi
