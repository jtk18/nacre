#!/usr/bin/env bash
# Break down Devel::Cover's per-process cost over a corpus dist's test suite
# (see scripts/perl/NacreDCProfile.pm).
#
#   scripts/dc-profile.sh Dist [...]
# EXTRA="-MDevel::Nacre::Accel" adds switches after -MDevel::Cover.
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
CORPUS=${NACRE_CORPUS:-$ROOT/corpus}
JOBS=${JOBS:-$(sysctl -n hw.ncpu 2>/dev/null || nproc)}
export PERL5LIB="$CORPUS/local/lib/perl5:$ROOT/perl/lib:$ROOT/scripts/perl${PERL5LIB:+:$PERL5LIB}"
for d in "$@"; do
  src=$(cat "$CORPUS/pristine/$d.srcdir")
  log=$(mktemp "${TMPDIR:-/tmp}/nacre-dcprof.XXXXXX")
  db="$src/cover_db.profile"
  rm -rf "$db"
  (cd "$src" && NACRE_DC_PROFILE=$log DEVEL_COVER_DB_FORMAT=JSON \
    HARNESS_PERL_SWITCHES="-MDevel::Cover=-db,$db,-silent,1 ${EXTRA:-} -MNacreDCProfile" \
    prove -b -r -j"$JOBS" t >/dev/null 2>&1 || true)
  rm -rf "$db"
  perl -e '
    my ($d, $log) = @ARGV; my (%t, $n, $before, $rep);
    open my $fh, "<", $log or die;
    while (<$fh>) {
      chomp; my ($s, $cpu, $wall, $ph) = split /\t/;
      $n++; $before += $cpu; $rep += $wall;
      $t{$1} += $2 while $ph =~ /(\w+)=([\d.]+)/g;
    }
    my $tot = $before + $rep;
    printf "%-18s %4d procs  before-END %7.1fs (%2.0f%%)  END %7.1fs (%2.0f%%)", $d, $n,
      $before, 100*$before/$tot, $rep, 100*$rep/$tot;
    printf "  | %s %.1fs", $_, $t{$_} for sort { $t{$b} <=> $t{$a} } keys %t;
    print "\n";' "$d" "$log"
  rm -f "$log"
done
