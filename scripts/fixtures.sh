#!/usr/bin/env bash
# Build Devel::Cover databases from fixtures/convoluted under awkward
# scenarios, then compare nacre with `cover` on each.
#
#   scripts/fixtures.sh [scenario ...]     default: all scenarios
#
# Each scenario works on a fresh copy of the fixture dist in
# $NACRE_CORPUS/fixtures/<scenario>/src (sources may be edited mid-way) and
# saves its raw database as .../pristine before comparing.
#
# DB_FORMAT=Sereal or Storable uses databases in that format (default JSON).
set -euo pipefail

DB_FORMAT=${DB_FORMAT:-JSON}
# `cover` reads the format it is told to, whatever the files hold
export DEVEL_COVER_DB_FORMAT=$DB_FORMAT

ROOT=$(cd "$(dirname "$0")/.." && pwd)
CORPUS=${NACRE_CORPUS:-$ROOT/corpus}
NACRE=${NACRE:-$ROOT/target/release/nacre}
FIX=$ROOT/fixtures/convoluted
SCENARIOS=(basic serial ignore-t changed flip-flop premerged deleted ice nacre-runner options multi blib annotate)

setup() { # scenario -> prints src dir
  local d=$CORPUS/fixtures/$1
  rm -rf "$d"; mkdir -p "$d"
  cp -R "$FIX" "$d/src"
  echo "$d"
}

prove_cover() { # db, extra Devel::Cover opts, prove args...
  local db=$1 extra=$2; shift 2
  DEVEL_COVER_DB_FORMAT=$DB_FORMAT \
  HARNESS_PERL_SWITCHES="-MDevel::Cover=-db,$db,-silent,1$extra" \
    prove "${PROVE_LIB:--l}" "$@" >/dev/null 2>&1 || true
}

edit_conditions() { # append a sub, changing the file's digest
  cat >> lib/Nacre/Fixture/Conditions.pm <<'EOF'

package Nacre::Fixture::Conditions;
sub added_later { return $_[0] ? "yes" : "no" }
1;
EOF
}

run_scenario() {
  local s=$1 d; d=$(setup "$s")
  local db=$d/src/cover_db
  (
    cd "$d/src"
    case $s in
      basic)    prove_cover "$db" "" -j8 -r t ;;
      serial)   prove_cover "$db" "" -j1 -r t ;;
      ignore-t) prove_cover "$db" ",+ignore,^t/" -j8 -r t ;;
      changed)
        prove_cover "$db" "" -j8 -r t
        sleep 1; edit_conditions
        prove_cover "$db" "" t/conditions.t t/die-midway.t ;;
      flip-flop) # A, then B, then A again: only the last streak survives
        cp lib/Nacre/Fixture/Conditions.pm /tmp/nacre-conditions-A.$$
        prove_cover "$db" "" -j8 -r t
        sleep 1; edit_conditions
        prove_cover "$db" "" t/conditions.t
        sleep 1; cp /tmp/nacre-conditions-A.$$ lib/Nacre/Fixture/Conditions.pm
        prove_cover "$db" "" t/die-midway.t
        rm -f /tmp/nacre-conditions-A.$$ ;;
      premerged) # cover.14 from an earlier `cover`, plus newer runs/
        prove_cover "$db" "" -j8 -r t
        cover -silent -nosummary -report json -outputdir /tmp/nacre-junk.$$ "$db" >/dev/null 2>&1
        rm -rf /tmp/nacre-junk.$$
        sleep 1; edit_conditions
        prove_cover "$db" "" t/conditions.t t/recursion.t ;;
      deleted)  # a source file vanishes after the run
        prove_cover "$db" "" -j8 -r t
        rm lib/Nacre/Fixture/Formats.pm ;;
      ice)      prove_cover "$db" "" -j8 -r t ;;
      nacre-runner) "$NACRE" test -l -j8 --no-summary t >/dev/null 2>&1 || true ;;
      options)  prove_cover "$db" "" -j8 -r t ;;
      multi) # a second database, with a newer version of one file
        prove_cover "$db" "" -j8 $(ls t/*.t | grep -v twins)
        sleep 1; edit_conditions
        prove_cover "$d/src/cover_db_b" "" t/twins.t t/conditions.t
        rm -rf "$d/pristine_b"; cp -R "$d/src/cover_db_b" "$d/pristine_b" ;;
      annotate) # lines from two commits, by authors with awkward names
        commit() { # name, date
          git add -A lib t
          GIT_AUTHOR_DATE="$2" GIT_COMMITTER_DATE="$2" git -c user.name="$1" -c user.email=x@example.com \
            -c commit.gpgsign=false commit -q --no-verify -m "$1"
        }
        git init -q
        commit "Zoë Longname-Overflowing" "2024-02-29T23:59:59Z"
        edit_conditions
        perl -pi -e 's/^(use strict;)$/$1 # again/' lib/Nacre/Fixture/*.pm
        commit "Al" "2025-07-01T12:00:00Z"
        prove_cover "$db" ",+ignore,^t/" -j8 -r t ;;
      blib) # tests run against blib/, reported with -prefer_lib
        mkdir -p blib; cp -R lib blib/lib
        PROVE_LIB=-b prove_cover "$db" "" -j8 -r t ;;
    esac
  )
  rm -rf "$d/pristine"; cp -R "$db" "$d/pristine"
  cmp_with() { # label, cover options, [extra databases]
    COVER_ARGS=$2 EXTRA_DBS=${3:-} NAME="fixture:$1" \
      "$ROOT/scripts/compare.sh" "$d/src" "$d/pristine" "$d/compare"
  }
  case $s in
    ice) cmp_with "$s" "-ignore_covered_err" ;;
    options)
      local rc=0
      cmp_with "$s:select" "-select lib/Nacre/Fixture/*.pm -ignore lib/Nacre/Fixture/Twin*.pm -select {t/conditions,t/twins}.t" || rc=1
      cmp_with "$s:regex" "-select_re Fixture -select_re odd -ignore_re Twin|Evals" || rc=1
      cmp_with "$s:coverage" "-coverage stmt,sub,pod -coverage cond" || rc=1
      cmp_with "$s:default-x" "-coverage default,-time -nosummary" || rc=1
      cmp_with "$s:none" "-select no-such-file* -coverage branch" || rc=1
      HTML_ARGS="-unified -data -report_c0 60 -report_c2 95" cmp_with "$s:html" "-nosummary" || rc=1
      cmp_with "$s:silent" "-silent -coverage -statement,-time" || rc=1
      return $rc ;;
    multi) cmp_with "$s" "" "$d/pristine_b" ;;
    # `cover` names the wrong author unless blame repeats it on every line,
    # and can't annotate a file with a space in its name
    annotate) DEVEL_COVER_GIT_ANNOTATE=--line-porcelain TEXT_ARGS="-annotation git" cmp_with "$s" "-ignore_re odd" ;;
    blib)
      local rc=0
      cmp_with "$s" "" || rc=1
      cmp_with "$s:prefer_lib" "-prefer_lib" || rc=1
      return $rc ;;
    *) cmp_with "$s" "" ;;
  esac
}

# `nacre test` always collects JSON
[[ $DB_FORMAT == JSON ]] || SCENARIOS=("${SCENARIOS[@]/nacre-runner/}")

status=0
for s in "${@:-${SCENARIOS[@]}}"; do
  [[ -n $s ]] || continue
  run_scenario "$s" || status=1
done
exit $status
