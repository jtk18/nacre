#!/usr/bin/env bash
# Does a collector add-on change what Devel::Cover writes? Runs a corpus
# dist's suite serially with hash randomisation pinned.
#
#   scripts/accel-check.sh Dist [...]
#
# MODE=fork (default): one run. In every test process, at exit,
#   perl/lib/Devel/Nacre/ForkCheck.pm forks; one side walks with plain
#   Devel::Cover, the other with $ADDON, from identical process state, and
#   the two databases are compared. Test timing can't make them differ.
# MODE=runs: two whole runs, plain and with -M$ADDON, comparing CPU time and
#   the databases (scripts/same-db.pl). Both load
#   perl/lib/Devel/Nacre/StableOrder.pm (DESIGN.md quirk 9). Suites with
#   timing-dependent tests (event loops, servers) differ here regardless.
#   STABLE=0 leaves the shim out (pure timing; the comparison then means
#   little, as two plain runs can differ).
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
CORPUS=${NACRE_CORPUS:-$ROOT/corpus}
MODE=${MODE:-fork}
ADDON=${ADDON:-Devel::Nacre::Accel}
STABLE=${STABLE:-1}
# Serial: with parallel jobs Devel::Cover itself is not deterministic
# (processes race to rewrite the shared structure files).
JOBS=${JOBS:-1}
export PERL5LIB="$CORPUS/local/lib/perl5:$ROOT/perl/lib:$ROOT/scripts/perl${PERL5LIB:+:$PERL5LIB}"
export PERL_HASH_SEED=0 PERL_PERTURB_KEYS=0 DEVEL_COVER_DB_FORMAT=JSON
cpu() { awk '/^user/{u=$2} /^sys/{s=$2} END{printf "%.1f", u+s}' "$1"; }
wall() { awk '/^real/{printf "%.1f", $2}' "$1"; }
suite() { # name, extra switches
  (cd "$src" && /usr/bin/time -p env \
    HARNESS_PERL_SWITCHES="-MDevel::Cover=-db,$work/$1,-silent,1 $2" \
    prove -b -r -j"$JOBS" t >"$work/$1.prove" 2>"$work/$1.time" || true)
}
for d in "$@"; do
  src=$(cat "$CORPUS/pristine/$d.srcdir")
  work=$(mktemp -d "${TMPDIR:-/tmp}/nacre-accel.XXXXXX")
  if [[ $MODE == fork ]]; then
    NACRE_FORKCHECK_LOG="$work/fork.log" suite db "-MDevel::Nacre::ForkCheck=$ADDON"
    total=$(grep -c . "$work/fork.log" 2>/dev/null || true)
    bad=$(grep -c '^DIFFERENT' "$work/fork.log" 2>/dev/null || true)
    runs=$(ls "$work/db/runs" 2>/dev/null | grep -c . || true)
    if [[ $bad == 0 && $total -gt 0 && $total == "$runs" ]]; then
      result="same in all $total processes"
    else
      result="DIFFERENT in $bad of $total checked processes ($runs runs)"
    fi
    grep -q '^Result: PASS' "$work/db.prove" || result="tests FAIL; $result"
    printf "%-18s %-22s %s\n" "$d" "$ADDON" "$result"
  else
    shim=; [[ $STABLE == 1 ]] && shim=-MDevel::Nacre::StableOrder
    suite plain "$shim"
    suite extra "$shim -M$ADDON"
    result=$("$ROOT/scripts/same-db.pl" "$work/plain" "$work/extra" | tail -1 || true)
    printf "%-18s plain %6.1fs CPU %6.1fs wall   with %s %6.1fs CPU %6.1fs wall   %s\n" \
      "$d" "$(cpu "$work/plain.time")" "$(wall "$work/plain.time")" "$ADDON" \
      "$(cpu "$work/extra.time")" "$(wall "$work/extra.time")" "$result"
  fi
  [[ $result == same* ]] && rm -rf "$work" || echo "  kept $work"
done
