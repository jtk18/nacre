#!/usr/bin/env bash
# Build a corpus of real CPAN distributions with Devel::Cover data, for
# differential testing (nacre vs `cover`) and collation benchmarks.
#
#   scripts/corpus.sh fetch            download + unpack every dist, install deps
#   scripts/corpus.sh collect <Dist>   run a dist's tests under Devel::Cover
#   scripts/corpus.sh collect-all      collect every dist
#   scripts/corpus.sh list             list dist names
#
# Layout (everything under $NACRE_CORPUS, default ./corpus, gitignored):
#   tarballs/            downloaded .tar.gz files
#   src/<Dist-Ver>/      unpacked + built dists (tests run from here)
#   local/               cpanm -L target for dependencies (keeps ~/perl5 clean)
#   pristine/<Dist>/     untouched copy of the raw per-test cover_db
#                        (runs/ + structure/ + digests), never merged in place
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
CORPUS=${NACRE_CORPUS:-$ROOT/corpus}
JOBS=${JOBS:-$(sysctl -n hw.ncpu 2>/dev/null || nproc)}

# Pinned so benchmark numbers stay comparable between runs.
DISTS=(
  E/ET/ETHER/Try-Tiny-0.32
  D/DA/DAGOLDEN/Path-Tiny-0.150
  D/DA/DAGOLDEN/Class-Tiny-1.008
  H/HA/HAARG/Role-Tiny-2.002005
  H/HA/HAARG/Sub-Quote-2.006009
  H/HA/HAARG/Moo-2.005005
  T/TO/TOBYINK/Exporter-Tiny-1.006003
  T/TO/TOBYINK/Type-Tiny-2.010001
  S/SR/SRI/Mojolicious-9.55
  M/MI/MITHALDU/PPI-1.296
  A/AT/ATOOMIC/Perl-Critic-Policy-PreferredModules-0.005
  I/IS/ISHIGAKI/JSON-PP-4.19
  I/IS/ISHIGAKI/Text-CSV-2.06
  H/HA/HAARG/HTTP-Tiny-0.096
  J/JV/JV/Getopt-Long-2.58
  A/AT/ATOOMIC/Template-Toolkit-3.107
)

dist_path() { # Dist-Name -> pinned path
  local want=$1 d
  for d in "${DISTS[@]}"; do
    local base=${d##*/}
    [[ ${base%-*} == "$want" || $base == "$want" ]] && { echo "$d"; return; }
  done
  echo "unknown dist: $want" >&2; return 1
}

perl_env() {
  export PERL5LIB="$CORPUS/local/lib/perl5${PERL5LIB:+:$PERL5LIB}"
  export PATH="$CORPUS/local/bin:$PATH"
  export PERL_MM_USE_DEFAULT=1 AUTOMATED_TESTING=1 NONINTERACTIVE_TESTING=1
  # macOS system perl wants arm64e, which newer SDK linkers reject; building
  # XS deps needs a plain arch (and possibly an older SDKROOT, see CONTRIBUTING.md).
  if [[ $(uname) == Darwin ]]; then
    export ARCHFLAGS=${ARCHFLAGS:-"-arch $(uname -m)"}
  fi
}

fetch_one() {
  local d=$1 base=${1##*/}
  mkdir -p "$CORPUS/tarballs" "$CORPUS/src"
  local tgz="$CORPUS/tarballs/$base.tar.gz"
  [[ -s $tgz ]] || curl -fsSL --retry 3 -o "$tgz" \
    "https://cpan.metacpan.org/authors/id/$d.tar.gz"
  if [[ ! -d $CORPUS/src/$base ]]; then
    tar -xzf "$tgz" -C "$CORPUS/src"
  fi
  echo "$CORPUS/src/$base"
}

cmd_fetch() {
  perl_env
  local d dir
  for d in "${DISTS[@]}"; do
    dir=$(fetch_one "$d")
    echo "== deps for ${d##*/}"
    # Deps only; the dist itself is tested from its own build dir.
    (cd "$dir" && cpanm -q -n -L "$CORPUS/local" --installdeps . ) \
      || echo "!! dependency install failed for ${d##*/} (continuing)"
  done
}

cmd_collect() {
  perl_env
  local name=$1 d base dir
  d=$(dist_path "$name"); base=${d##*/}
  dir=$(fetch_one "$d")
  cd "$dir"
  if [[ -f Build.PL && ! -f Makefile.PL ]]; then
    [[ -f Build ]] || perl Build.PL >/dev/null
    ./Build >/dev/null
  else
    [[ -f Makefile ]] || perl Makefile.PL >/dev/null
    make >/dev/null
  fi
  rm -rf cover_db
  local t0 t1
  t0=$(perl -MTime::HiRes=time -e 'printf "%.3f", time')
  # Same switches `cover -test` uses; JSON so both tools read one format.
  DEVEL_COVER_DB_FORMAT=JSON \
  HARNESS_PERL_SWITCHES="-MDevel::Cover=-db,$dir/cover_db,-silent,1" \
    prove -b -r -j"$JOBS" t > "$dir/nacre-prove.log" 2>&1 || true
  t1=$(perl -MTime::HiRes=time -e 'printf "%.3f", time')
  local runs; runs=$(ls cover_db/runs 2>/dev/null | wc -l | tr -d ' ')
  echo "$base: $runs runs collected in $(perl -e "printf '%.1f', $t1-$t0")s" \
       "($(tail -1 "$dir/nacre-prove.log"))"
  rm -rf "$CORPUS/pristine/${base%-*}"
  mkdir -p "$CORPUS/pristine"
  cp -R cover_db "$CORPUS/pristine/${base%-*}"
  echo "$dir" > "$CORPUS/pristine/${base%-*}.srcdir"
}

case ${1:-} in
  fetch) cmd_fetch ;;
  collect) shift; cmd_collect "$1" ;;
  collect-all)
    for d in "${DISTS[@]}"; do b=${d##*/}; ( cmd_collect "${b%-*}" ) || echo "!! $b failed"; done ;;
  list) for d in "${DISTS[@]}"; do b=${d##*/}; echo "${b%-*}"; done ;;
  *) sed -n '2,16p' "$0"; exit 2 ;;
esac
