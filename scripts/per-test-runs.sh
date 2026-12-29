#!/usr/bin/env bash
# Does --per-test-runs give each test of a batch the run that a process of
# its own gives it? Runs a suite once with a process per test, then in
# batches of several shapes, and compares what each test ran, and the files
# it loaded, with scripts/same-lines.pl.
#
#   scripts/per-test-runs.sh [dist [nacre test options]]
#
# Default: fixtures/convoluted, then a suite of mocks made here, in which
# tests replace subs that earlier tests ran, with Test::MockModule (if it is
# installed) and by hand. A dist given is used in place, with its databases
# in a directory of their own.
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
NACRE=${NACRE:-$ROOT/target/release/nacre}
WORK=$(mktemp -d "${TMPDIR:-/tmp}/nacre-per-test.XXXXXX")
# kept when a check fails, with each difference in a .diff file
trap '[[ ${status:-0} == 0 ]] && rm -rf "$WORK" || echo "per-test-runs: kept $WORK"' EXIT

check() { # name, dist, nacre test options...
  local name=$1 dist=$2; shift 2
  local out=$WORK/$name status=0
  mkdir -p "$out"
  # --no-retry: a rerun of a test that failed in its batch is a second run.
  # -j1: folded in another order, the parts of a string-eval'd sub defined at
  # run time can lose its counts, with or without a batch
  (cd "$dist" && "$NACRE" test "$@" -j1 --batch 1 --per-test-runs --no-retry --no-summary --db "$out/alone" --results "$out/alone.json") \
    >"$out/alone.log" 2>&1 || true
  # one long batch, then short ones side by side
  for how in "-j1 --batch 100" "-j3 --batch 3"; do
    local db=$out/batch-${how//[^0-9]/}
    # shellcheck disable=SC2086
    (cd "$dist" && "$NACRE" test "$@" $how --per-test-runs --no-retry --no-summary --db "$db" --results "$db.json") \
      >"$db.log" 2>&1 || true
    if ! (cd "$dist" && "$ROOT/scripts/same-lines.pl" "$out/alone" "$db" "$out/alone.json" "$db.json") >"$db.diff"; then
      head -40 "$db.diff"
      echo "per-test-runs: FAILED ($name, $how): $(tail -1 "$db.diff"), all in $db.diff"
      status=1
    else
      echo "per-test-runs: $name, $how: $(tail -1 "$db.diff")"
    fi
  done
  return $status
}

status=0
if [[ $# -gt 0 ]]; then
  dist=$(cd "$1" && pwd); shift
  check dist "$dist" "$@" || status=1
  exit $status
fi

cp -R "$ROOT/fixtures/convoluted" "$WORK/convoluted"
# t/posix-exit.t: a process of its own writes no run, a batch does.
# t/generated.t: two subs of one name on one line, as two processes order
# them by address; folding the parts loses the counts of one of them in
# some runs, with or without a batch.
check convoluted "$WORK/convoluted" -l --skip t/posix-exit.t --skip t/generated.t || status=1

mkdir -p "$WORK/mocks/lib" "$WORK/mocks/t"
cd "$WORK/mocks"
cat >lib/M.pm <<'EOF'
package M;
sub f { my $x = shift; return $x > 1 ? "big" : "small" }
sub g { my $x = shift; $x *= 2; return $x }
sub h { return f(@_) . g(@_) }
1;
EOF
cat >lib/Top.pm <<'EOF'
package Top;
# nothing but top-level code
our $Loaded = 1;
1;
EOF
cat >t/a.t <<'EOF'
use Test::More tests => 2;
use M;
use Top;
is M::f(2), "big";
is M::h(1), "small2";
EOF
# replaced by hand, and put back as it was
cat >t/b.t <<'EOF'
use Test::More tests => 1;
use M;
{
  no warnings "redefine";
  my $was = \&M::g;
  local *M::g = sub { 0 };
  is M::h(1), "small0";
}
EOF
cat >t/c.t <<'EOF'
use Test::More tests => 2;
use M;
is M::g(3), 6;
is M::f(0), "small";
EOF
cat >t/d.t <<'EOF'
use Test::More tests => 1;
use Top;
ok $Top::Loaded;
EOF
if perl -MTest::MockModule -e1 2>/dev/null; then
  cat >t/e.t <<'EOF'
use Test::More tests => 1;
use Test::MockModule;
use M;
my $m = Test::MockModule->new("M");
$m->redefine(f => sub { "mocked" });
is M::h(1), "mocked2";
EOF
  cp t/c.t t/f.t
fi
if perl -MMoo -e1 2>/dev/null; then
  # Moo looks in %INC before it requires a role: the second class's test
  # still loads the role, and runs what loading it ran
  mkdir -p lib/R
  cat >lib/R/Role.pm <<'EOF'
package R::Role;
use Moo::Role;
our $Loaded = 1;
sub greet { return "hi " . $_[0]->name }
1;
EOF
  for c in One Two; do
    printf 'package R::%s;\nuse Moo;\nwith "R::Role";\nsub name { "%s" }\n1;\n' "$c" "$c" >"lib/R/$c.pm"
  done
  printf 'use Test::More tests => 1;\nuse R::One;\nis R::One->new->greet, "hi One";\n' >t/r1.t
  printf 'use Test::More tests => 1;\nuse R::Two;\nis R::Two->new->greet, "hi Two";\n' >t/r2.t
fi
if perl -e 'require Test::NoWarnings' 2>/dev/null; then
  # a test library with Test::NoWarnings in it: the batch takes it out of
  # %INC, and a hook answers when the next test loads it
  cat >lib/MyTest.pm <<'EOF'
package MyTest;
use Test::More;
use Test::NoWarnings;
our $Ready = 1;
sub ready { $Ready }
1;
EOF
  for t in n1 n2 n3; do
    printf 'use Test::More tests => 2;\nuse MyTest;\nok MyTest::ready();\n' >"t/$t.t"
  done
fi
# replaced by hand for good, last, as no test after it could pass: a batch
# must still count what ran in the sub before
cat >t/z.t <<'EOF'
use Test::More tests => 1;
use M;
{ no warnings "redefine"; *M::g = sub { 0 }; }
is M::h(1), "small0";
EOF
check mocks "$WORK/mocks" -l || status=1
exit $status
