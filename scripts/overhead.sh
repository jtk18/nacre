#!/usr/bin/env bash
# How much does collection (Devel::Cover's tracker) cost? Runs each corpus
# dist's test suite with and without coverage and reports wall and CPU time.
#
#   scripts/overhead.sh [Dist ...]       default: a representative set
#
# Set COLLECTOR to the perl switches to measure a different collector, e.g.
# Devel::Cover with nacre's accelerator:
#   PERL5LIB=$PWD/perl/lib:$PERL5LIB \
#     COLLECTOR="-MDevel::Cover=-db,{db},-silent,1 -MDevel::Nacre::Accel" \
#     scripts/overhead.sh Moo
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
CORPUS=${NACRE_CORPUS:-$ROOT/corpus}
JOBS=${JOBS:-$(sysctl -n hw.ncpu 2>/dev/null || nproc)}
export PERL5LIB="$CORPUS/local/lib/perl5${PERL5LIB:+:$PERL5LIB}"
COLLECTOR=${COLLECTOR:-"-MDevel::Cover=-db,{db},-silent,1"}
DISTS=("${@:-Moo Type-Tiny Mojolicious PPI Template-Toolkit JSON-PP}")
[[ $# -eq 0 ]] && DISTS=(Moo Type-Tiny Mojolicious PPI Template-Toolkit JSON-PP)

run() { # label switches -> "wall user sys"
  local sw=$1 db=$2
  rm -rf "$db"
  /usr/bin/time -p env DEVEL_COVER_DB_FORMAT=JSON HARNESS_PERL_SWITCHES="$sw" \
    prove -b -r -j"$JOBS" t >/dev/null 2>/tmp/nacre-overhead.$$ || true
  awk '/^real/{r=$2} /^user/{u=$2} /^sys/{s=$2} END{print r, u, s}' /tmp/nacre-overhead.$$
}

echo "| dist | tests | plain wall | plain CPU | covered wall | covered CPU | CPU overhead |"
echo "|---|---:|---:|---:|---:|---:|---:|"
for d in "${DISTS[@]}"; do
  src=$(cat "$CORPUS/pristine/$d.srcdir")
  cd "$src"
  tests=$(find t -name '*.t' | wc -l | tr -d ' ')
  db="$src/cover_db.overhead"
  read -r pw pu ps < <(run "" "$db")
  read -r cw cu cs < <(run "${COLLECTOR//\{db\}/$db}" "$db")
  rm -rf "$db"
  perl -e 'my ($d,$t,$pw,$pu,$ps,$cw,$cu,$cs)=@ARGV;
    printf "| %s | %d | %.1fs | %.1fs | %.1fs | %.1fs | %.1fx |\n",
      $d,$t,$pw,$pu+$ps,$cw,$cu+$cs,($cu+$cs)/(($pu+$ps)||1)' \
    "$d" "$tests" "$pw" "$pu" "$ps" "$cw" "$cu" "$cs"
done
rm -f /tmp/nacre-overhead.$$
