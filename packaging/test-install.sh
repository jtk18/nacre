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

# And collecting, with the distribution's own Devel::Cover, which must have
# come along with nacre. RHEL's is in EPEL; without, nacre still installs.
if [[ ${PLATFORM_ID:-} == platform:el* ]]; then
  quiet dnf -y remove nacre
  quiet dnf -y install epel-release dnf-plugins-core
  quiet dnf config-manager --set-enabled "$([[ $VERSION_ID == 8* ]] && echo powertools || echo crb)"
  quiet dnf -y install nacre
fi
perl -MDevel::Cover::DB -e 'print "Devel::Cover $Devel::Cover::DB::VERSION\n"'
# All that nacre's modules load, but for Sonar's, which no distribution has
modules=$(grep -rhoE --exclude=SonarOut.pm '^ *(use|require) +[A-Z][A-Za-z0-9:]+' \
  "$repo/perl/lib" | sed -E 's/.* //' | grep -v '^Devel::' | sort -u)
for m in JSON::MaybeXS $modules; do perl -e "require $m"; done
echo "modules: ok"

mkdir -p /tmp/dist/lib /tmp/dist/t
cd /tmp/dist
printf 'package One;\nsub f { $_[0] ? 1 : 2 }\n1;\n' >lib/One.pm
# no Test::More: that is for the tests of a distribution to require
for t in one two three; do
  printf 'use One;\nprint "1..1\\n", One::f(1) == 1 ? "" : "not ", "ok 1\\n";\n' >t/$t.t
done
for how in "" "--batch 3 -j 1"; do
  nacre test -l $how --report json >/tmp/log 2>&1 || { cat /tmp/log; exit 1; }
  perl -MJSON::PP -0777 -ne '
    my $s = decode_json($_)->{summary}{"lib/One.pm"} or die "lib/One.pm is not covered\n";
    my ($st, $br) = map $s->{$_}{percentage}, qw(statement branch);
    $st == 100 && $br == 50 or die "statement $st, branch $br\n"' cover_db/cover.json
done
echo "test: ok"
