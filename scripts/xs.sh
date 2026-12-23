#!/usr/bin/env bash
# `cover -test` against `nacre cover -test`, on a distribution with XS code
# (fixtures/xs), so that gcov is part of it.
#
#   scripts/xs.sh [scenario ...]     default: all of them, at the same time
#
# Each tool builds and tests its own copy of the distribution. They must
# print the same (apart from times and run names), exit the same and arrive
# at the same cover.json summary. Needs a C compiler and gcov, and
# Module::Build for the "build" scenario (skipped without it).
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
NACRE=${NACRE:-$ROOT/target/release/nacre}
WORK=${NACRE_CORPUS:-$ROOT/corpus}/xs
SCENARIOS=(plain options nogcov chdir fail keep later build)
export DEVEL_COVER_DB_FORMAT=JSON

both() { # scenario, command: run in each copy, with $COVER the tool to use
  local t
  for t in dc nacre; do
    rm -rf "${WORK:?}/$1/$t"; mkdir -p "$WORK/$1/$t"
    cp -R "$ROOT/fixtures/xs" "$WORK/$1/$t/dist"
    (
      cd "$WORK/$1/$t/dist"
      if [[ $1 == build ]]; then perl Build.PL; else perl Makefile.PL; fi >/dev/null 2>&1
      COVER=cover; [[ $t == nacre ]] && COVER="$NACRE cover"
      export COVER
      rc=0; bash -c "$2" >"../out" 2>"../err" || rc=$?
      echo "exit $rc" >>"../out"
    ) &
  done
  wait
}

normal() { # tool dir: its output without what differs from run to run
  sed -E -e "s|$1/|<W>/|g" -e 's|(cover_db/runs/)[0-9.]+|\1RUN|' \
    -e '/^Deleting database /d' -e 's/^(Files=[0-9]+, Tests=[0-9]+),.*/\1/' \
    -e 's/ +[0-9]+ ms / /' "$1/out"
}

summary() { # tool dir
  perl -MJSON::PP -e 'local $/; my $j = decode_json(<>);
    print JSON::PP->new->canonical->pretty->encode($j->{summary})' "$1/dist/cover_db/cover.json"
}

scenario() {
  local s=$1 d=$WORK/$1 bad=
  local r="-report json"
  case $s in
    plain) # and again, over the reports; make tells times apart by the second
      both $s "\$COVER -test $r -report html && sleep 2 && \$COVER -test && \$COVER $r -nogcov" ;;
    options) both $s "\$COVER -test $r -silent -relative_only -coverage stmt,bran -ignore_re '\\.h\$'" ;;
    nogcov) both $s "\$COVER -test $r -nogcov -select_re XSFixture" ;;
    chdir) both $s "\$COVER -test $r -gcov_chdir -make make" ;;
    fail) both $s "NACRE_XS_FAIL=1 \$COVER -test $r" ;;
    keep) both $s "\$COVER -test $r -nogcov -nosummary; \$COVER -test $r -nogcov -nodelete" ;;
    later) # the tests run by hand; gcov's files are found by `cover` itself
      both $s "HARNESS_PERL_SWITCHES=-MDevel::Cover make test OPTIMIZE='-O0 --coverage' OTHERLDFLAGS=--coverage
        \$COVER $r" ;;
    build)
      if ! perl -MModule::Build -e1 2>/dev/null; then echo "xs:build  skipped: no Module::Build"; return; fi
      both $s "\$COVER -test $r -coverage default,-time" ;;
    *) echo "no such scenario: $s" >&2; return 2 ;;
  esac
  diff <(normal "$d/dc") <(normal "$d/nacre") >"$d/out.diff" || bad="$bad STDOUT-DIFF"
  if ! summary "$d/dc" >"$d/dc.json" || ! summary "$d/nacre" >"$d/nacre.json"; then
    bad="$bad NO-JSON"
  elif ! diff "$d/dc.json" "$d/nacre.json" >"$d/json.diff"; then
    bad="$bad JSON-DIFF"
  fi
  # and that there was something to compare
  case $s in
    nogcov | keep) ;;
    *) grep -q '"XSFixture.xs"\|/XSFixture.xs"' "$d/dc.json" || bad="$bad NO-XS-COVERAGE" ;;
  esac
  case $s in
    fail) if grep -q '^exit 0' "$d/dc/out"; then bad="$bad DID-NOT-FAIL"; fi ;;
    *) grep -q '^exit 0' "$d/dc/out" || bad="$bad FAILED" ;;
  esac
  printf 'xs:%-10s %s\n' "$s" "${bad:+${bad# } (see $d)}${bad:-ok}" | sed 's/).*/)/'
  [[ -z $bad ]]
}

pids=()
for s in "${@:-${SCENARIOS[@]}}"; do scenario "$s" & pids+=($!); done
status=0
for p in "${pids[@]}"; do wait "$p" || status=1; done
exit $status
