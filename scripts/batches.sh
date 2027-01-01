#!/usr/bin/env bash
# Does a run report what ran, and only that, batched or not? Every test
# calls one sub of a module, replaces some others and defines one of its own
# as it runs, so the processes, which end together, all know different subs
# of it. Devel::Cover numbers them in each process; see
# src/nacre/cover/parts.rs.
#
# Then: does `nacre test` measure what `prove` and `cover` do, test files and
# all, and nothing of nacre's own? And can `cover` go on with a database that
# nacre has reported on? And do tests run in the order that a testrules.yml
# asks for?
#
#   scripts/batches.sh [rounds]
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
NACRE=${NACRE:-$ROOT/target/release/nacre}
WORK=$(mktemp -d "${TMPDIR:-/tmp}/nacre-batches.XXXXXX")
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$WORK/lib" "$WORK/t"
cd "$WORK"
perl -e '
  open my $m, ">", "lib/M.pm"; print $m "package M;\n";
  # odd ones are never called
  print $m "sub s$_ {\n  my \$x = shift;\n", "  \$x++;\n" x ($_ % 7), "  return \$x || $_;\n}\n"
    for 1 .. 60;
  # a sub of its own for each test, defined as it runs, on line 100 + its number
  print $m q{sub define { my $n = shift; eval "#line @{[100 + $n]} \"lib/M.pm\"\nsub M::late$n { $n }\n1" or die $@; "M::late$n"->() }}, "\n";
  print $m "1\n"; close $m;
  for my $t (1 .. 24) {
    open my $f, ">", sprintf "t/%02d.t", $t;
    my $call = 2 * $t;
    my @gone = grep $_ % 2 || $_ > 48, map { 1 + ($t * 7 + $_ * 5) % 60 } 1 .. 6;
    print $f "use Test::More tests => 2; use M;\n",
      "{ no warnings; ", (map "*M::s$_ = sub { 0 }; ", @gone), "}\n",
      "ok M::s$call(1);\n", "ok M::define($t);\n";
  }'
for ((i = 1; i <= ${1:-5}; i++)); do
  for how in "--batch 1" "--batch 3" "--batch 3 --runner 'for t; do perl \$NACRE_PERL_SWITCHES \"\$t\" || exit; done'"; do
    eval "$NACRE test -l -j8 $how --no-summary" >out 2>&1 || { cat out; exit 1; }
    "$NACRE" cover -report json -silent >/dev/null
    perl -MJSON::PP -e '
      # line of each sub, from the source: what must be covered on it
      my (%want, $n); open my $s, "<", "lib/M.pm";
      while (<$s>) { $n = $1 if /^sub s(\d+)/; $want{$.} = $n % 2 == 0 && $n <= 48 if /my \$x|return/ }
      $want{ 100 + $_ } = 1 for 1 .. 24;
      my ($st) = grep { ($_->{file} // "") =~ /M\.pm$/ } map { local (@ARGV, $/) = $_; decode_json(<>) }
        grep !/lock$/, glob "cover_db/structure/*";
      my @sum;
      for (glob "cover_db/runs/*/cover.14") {
        my $j = do { local (@ARGV, $/) = $_; decode_json(<>) };
        for my $r (values %{ $j->{runs} }) {
          my ($c) = map $r->{count}{$_}{statement}, grep /M\.pm$/, keys %{ $r->{count} };
          $sum[$_] += $c->[$_] // 0 for 0 .. $#$c;
        }
      }
      my (%got, @bad); $got{ $st->{statement}[$_] } += $sum[$_] // 0 for 0 .. $#{ $st->{statement} };
      for (sort { $a <=> $b } keys %want) {
        push @bad, "line $_ " . ($want{$_} ? "ran" : "never ran") . ": count " . ($got{$_} // "none")
          if !!$want{$_} ne !!$got{$_};
      }
      print "$_\n" for @bad; exit !!@bad' || { echo "batches: FAILED ($how, round $i)"; exit 1; }
  done
done

mkdir -p "$WORK/plain/lib" "$WORK/plain/t" "$WORK/plain/tmp"
cd "$WORK/plain"
cat >lib/P.pm <<'EOF'
package P;
sub f { $_[0] ? 1 : 2 }
sub g { 3 }
sub never { 3 }
1;
EOF
for t in a b c d e f g h; do
  # different, or Devel::Cover takes them for one file
  echo "use Test::More tests => 1; use P; sub $t { P::f(1) } is $t(), 1;" >"t/$t.t"
done
# A package of the test's own with a BEGIN block in it. Devel::Cover keeps
# the block for its walk at the end; when the batch frees the package, the
# walk dies on it, and the process writes nothing. Only this test runs P::g.
cat >t/i.t <<'EOF'
use Test::More tests => 1;
use P;
{
    package Mine;
    use parent -norequire, 'P';
}
is P::g(), 3;
EOF
# a perl that a test starts is covered too, as with cover -test
cat >t/child.t <<'EOF'
use Test::More tests => 1;
my @sw = split ' ', $ENV{HARNESS_PERL_SWITCHES} // "";
is `$^X @sw -Ilib -MP -e "print P::never()"`, 3;
EOF
# and so is one that runs `prove`, which ignores a -I in those switches
mkdir -p nested
echo 'use Test::More tests => 1; use P; ok 1;' >nested/a.t
cat >t/prove.t <<'EOF'
use Test::More tests => 1;
my $out = `prove -l nested/a.t 2>&1`;
is $?, 0 or diag $out;
EOF
summary() {
  perl -MJSON::PP -e '
    local (@ARGV, $/) = "cover_db/cover.json"; my $s = decode_json(<>)->{summary};
    for my $f (sort keys %$s) {
      delete $s->{$f}{time};
      print "$f: ", JSON::PP->new->canonical->encode($s->{$f}), "\n";
    }'
}
DEVEL_COVER_DB_FORMAT=JSON HARNESS_PERL_SWITCHES=-MDevel::Cover=-silent,1 prove -l t >out 2>&1 ||
  { cat out; exit 1; }
DEVEL_COVER_DB_FORMAT=JSON cover -report json -silent >/dev/null
summary >want
for how in "--no-accel" "" "--check-accel" "--batch 4"; do
  for tmp in "${TMPDIR:-/tmp}" "$PWD/tmp"; do
    # shellcheck disable=SC2086
    TMPDIR=$tmp "$NACRE" test -l -j2 $how --report json t >out 2>&1 || { cat out; exit 1; }
    summary >got
    # a batch doesn't measure the top level of test files
    case $how in
      --batch*) grep '^lib' want >want1; grep '^lib' got >got1; ! grep Nacre got ;;
      *) cp want want1; cp got got1 ;;
    esac && diff want1 got1 ||
      { echo "batches: FAILED (nacre test $how, TMPDIR=$tmp: not what prove and cover say)"; exit 1; }
  done
done

# A database with a report of nacre's in it is still one to `cover`, whatever
# its format: same results, and it can be deleted.
for format in JSON Storable Sereal; do
  export DEVEL_COVER_DB_FORMAT=$format
  if [ $format = Sereal ] && ! perl -MSereal::Decoder -MSereal::Encoder -e1 2>/dev/null; then continue; fi
  rm -rf cover_db copy
  HARNESS_PERL_SWITCHES=-MDevel::Cover=-silent,1 prove -l t >out 2>&1 || { cat out; exit 1; }
  cp -R cover_db copy
  "$NACRE" report --report html >/dev/null
  cover -report json -silent copy >out 2>&1
  cover -report json -silent >>out 2>&1
  cmp copy/cover.json cover_db/cover.json || { cat out; echo "batches: FAILED (cover after nacre, $format)"; exit 1; }
  for report in html json; do
    rm -rf cover_db; cp -R copy cover_db; rm cover_db/cover.14 cover_db/cover.json
    HARNESS_PERL_SWITCHES=-MDevel::Cover=-silent,1 prove -l t/a.t >out 2>&1
    "$NACRE" cover -report "$report" >/dev/null
    cover -delete >out 2>&1
    [ ! -e cover_db ] || { cat out; echo "batches: FAILED (cover -delete after nacre, $format)"; exit 1; }
  done
done
# Test::NoWarnings and Carp::Always change %SIG, and the batch puts back what
# they keep, rather than end the process after each test that uses them. So
# the tests give the results that they give on their own, in one process.
# (`-MTest::NoWarnings -e1` would fail: it runs its test, without a plan.)
if perl -e 'require Test::NoWarnings; require Carp::Always' 2>/dev/null; then
  mkdir -p "$WORK/handlers/t" "$WORK/handlers/tmp"
  cd "$WORK/handlers"
  cat >t/a.t <<'EOF'
use Test::More tests => 2; use Test::NoWarnings; ok 1, "quiet";
EOF
  cat >t/b.t <<'EOF'
use Test::More tests => 2; use Test::NoWarnings; warn "loud\n"; ok 1, "warns";
EOF
  cat >t/c.t <<'EOF'
use Test::More tests => 2; use Test::NoWarnings; ok 1, "quiet after a loud one";
EOF
  cat >t/d.t <<'EOF'
use Test::More tests => 2; use Carp::Always; ok $Carp::Verbose, "verbose"; ok ref $SIG{__DIE__}, "dies verbosely";
EOF
  cat >t/e.t <<'EOF'
use Test::More tests => 3; ok !$Carp::Verbose, "not verbose"; ok !$SIG{__DIE__}, "no die handler";
my @w; local $SIG{__WARN__} = sub { push @w, @_ }; warn "x\n"; is scalar @w, 1, "its own warn handler";
EOF
  cat >t/f.t <<'EOF'
use Test::More tests => 1; use Carp::Always; ok $Carp::Verbose, "verbose again";
EOF
  cat >t/g.t <<'EOF'
use Test::More; use Test::NoWarnings qw(had_no_warnings); ok 1; had_no_warnings(); done_testing;
EOF
  cat >t/h.t <<'EOF'
use Test::More tests => 1; warn "nobody counts this\n"; ok 1, "no Test::NoWarnings here";
EOF
  verdicts() {
    perl -MJSON::PP -e '
      local (@ARGV, $/) = shift; my $r = decode_json(<>);
      print "$_->{test} ", ($_->{ok} ? "ok" : "not ok"), " $_->{passed}/$_->{planned}\n"
        for sort { $a->{test} cmp $b->{test} } @{ $r->{tests} }' "$1"
  }
  "$NACRE" test -j1 --no-cover --no-retry --results alone.json t >out 2>&1 && { cat out; exit 1; }
  "$NACRE" test -j1 --no-cover --no-retry --batch 8 -v --results batch.json t >out 2>&1 && { cat out; exit 1; }
  ! grep "ended their batch's process early" out ||
    { cat out; echo "batches: FAILED (Test::NoWarnings or Carp::Always ended the batch)"; exit 1; }
  verdicts alone.json >want
  verdicts batch.json >got
  diff want got || { cat out; echo "batches: FAILED (Test::NoWarnings or Carp::Always: not as alone)"; exit 1; }
  # The same if a test library does the `use` for the tests: it is loaded once
  # per process, but each of its tests must get the handler. Also if it is
  # loaded through another one, or after `use lib`, or with the test's own `use`.
  mkdir -p "$WORK/helper/t" "$WORK/helper/lib"
  cd "$WORK/helper"
  cat >lib/MyTest.pm <<'EOF'
package MyTest;
use Test::More;
use Test::NoWarnings;
sub import { no strict "refs"; *{"main::$_"} = \&{"Test::More::$_"} for qw(ok done_testing) }
1;
EOF
  cat >t/a.t <<'EOF'
use Test::NoWarnings; use MyTest; ok 1, "both"; Test::NoWarnings::had_no_warnings(); done_testing;
EOF
  cat >t/b.t <<'EOF'
use MyTest; warn "loud\n"; ok 1, "after both"; Test::NoWarnings::had_no_warnings(); done_testing;
EOF
  cat >t/c.t <<'EOF'
use MyTest; ok 1, "quiet"; Test::NoWarnings::had_no_warnings(); done_testing;
EOF
  cat >t/d.t <<'EOF'
use MyTest; warn "loud\n"; ok 1, "after a quiet one"; Test::NoWarnings::had_no_warnings(); done_testing;
EOF
  cat >lib/Outer.pm <<'EOF'
package Outer;
use MyTest;
sub outer { 1 }
1;
EOF
  cat >t/e.t <<'EOF'
use Test::More; use Outer; warn "loud\n"; ok Outer::outer(); Test::NoWarnings::had_no_warnings(); done_testing;
EOF
  cat >t/f.t <<'EOF'
use lib "lib"; use Test::More tests => 2; use Outer; ok $INC{"Outer.pm"} && $INC{"MyTest.pm"}, "both are loaded";
EOF
  cat >t/g.t <<'EOF'
use lib "lib"; use MyTest; warn "loud\n"; ok 1; Test::NoWarnings::had_no_warnings(); done_testing;
EOF
  cat >t/h.t <<'EOF'
use Test::More tests => 1; warn "nobody counts this\n"; ok 1, "no test library here";
EOF
  # a statement can load it on its second line
  printf 'package Wide;\nuse parent\n  "MyTest";\nsub wide { 1 }\n1;\n' >lib/Wide.pm
  for t in i j k; do
    echo 'use Test::More; use Wide; warn "loud\n"; ok Wide::wide(); Test::NoWarnings::had_no_warnings(); done_testing;' >"t/$t.t"
  done
  "$NACRE" test -l -j1 --no-cover --no-retry --results alone.json t >out 2>&1 || true # some fail
  "$NACRE" test -l -j1 --no-cover --no-retry --batch 8 -v --results batch.json t >out 2>&1 || true
  ! grep "ended their batch's process early" out ||
    { cat out; echo "batches: FAILED (a test library with Test::NoWarnings ended the batch)"; exit 1; }
  verdicts alone.json >want
  verdicts batch.json >got
  grep -q "t/b.t not ok" want || { cat out; echo "batches: FAILED (the test library check checks nothing)"; exit 1; }
  diff want got || { cat out; echo "batches: FAILED (Test::NoWarnings through a test library: not as alone)"; exit 1; }
  # Carp::Always too, from a library whose name is found in any source
  mkdir -p "$WORK/short/t" "$WORK/short/lib"
  cd "$WORK/short"
  echo "package H; use Carp::Always; 1;" >lib/H.pm
  for t in a b c d; do
    echo "use Test::More; use H; ok ref \$SIG{__DIE__}, '$t'; done_testing(1);" >"t/$t.t"
  done
  for t in e f g h; do
    echo "use Test::More tests => 1; ok !\$Carp::Verbose && !\$SIG{__DIE__}, '$t';" >"t/$t.t"
  done
  "$NACRE" test -l -j1 --no-cover --no-retry --batch 8 -v t >out 2>&1 ||
    { cat out; echo "batches: FAILED (Carp::Always through a test library)"; exit 1; }
  ! grep "ended their batch's process early" out ||
    { cat out; echo "batches: FAILED (a test library with Carp::Always ended the batch)"; exit 1; }
  # A test library that the tests require by a path, which perl looks for in
  # no directory of @INC, so the hook can't answer for it: the batch ends, and
  # the next test loads it, in a process of its own.
  mkdir -p "$WORK/bypath/t" "$WORK/bypath/bin"
  cd "$WORK/bypath"
  cat >bin/tool <<'EOF'
package Tool;
use strict;
use warnings FATAL => 'all';
use Carp::Always;
sub main { 1 }
1;
EOF
  for t in a b c d; do
    echo "use Test::More tests => 1; require_ok './bin/tool';" >"t/$t.t"
  done
  "$NACRE" test -l -j1 --no-cover --no-retry --results alone.json t >out 2>&1 || { cat out; exit 1; }
  "$NACRE" test -l -j1 --no-cover --no-retry --batch 8 -v --results batch.json t >out 2>&1 ||
    { cat out; echo "batches: FAILED (a test library required by its path)"; exit 1; }
  verdicts alone.json >want
  verdicts batch.json >got
  diff want got || { cat out; echo "batches: FAILED (a test library required by its path: not as alone)"; exit 1; }
  # Code that only looks in %INC for Carp::Always, or prose that names a
  # module, loads neither: no test that uses it gets Carp::Always turned on.
  mkdir -p "$WORK/mention/t" "$WORK/mention/lib"
  cd "$WORK/mention"
  echo 'package Hint; sub hint { $INC{"Carp/Always.pm"} ? "" : "use Carp::Always for a trace" } 1;' >lib/Hint.pm
  echo "package Real; use Carp::Always; 1;" >lib/Real.pm
  printf 'package Prose;\nour $About = "this goes well with Real";\n1;\n' >lib/Prose.pm
  echo "use Test::More tests => 1; use Real; use Hint; use Prose; ok 1, 'a';" >t/a.t
  echo "use Test::More tests => 1; use Hint; ok !\$Carp::Verbose && !\$SIG{__DIE__}, 'b';" >t/b.t
  echo "use Test::More tests => 1; use Prose; ok !\$Carp::Verbose && !\$SIG{__DIE__}, 'c';" >t/c.t
  for t in d e f; do
    echo "use Test::More tests => 1; ok 1, '$t';" >"t/$t.t"
  done
  "$NACRE" test -l -j1 --no-cover --no-retry --batch 8 -v t >out 2>&1 ||
    { cat out; echo "batches: FAILED (a module that only names Carp::Always turned it on)"; exit 1; }
fi
# A test starts with $? at 0, as it does in a new perl, whatever the test
# before it in the batch ran, and a child that it forks exits with what it
# gave exit(). At -j1 the first two of four files share a process.
mkdir -p "$WORK/status/t"
cd "$WORK/status"
cat >t/a.t <<'EOF'
use Test::More tests => 2; system $^X, "-e", "exit 3"; is $? >> 8, 3, "a child that exits 3";
my $pid = fork // die "fork: $!"; exit 3 if !$pid; waitpid $pid, 0; is $? >> 8, 3, "a forked child that exits 3";
EOF
cat >>t/a.t <<'EOF'
my $me = $$;
END {
  if ($$ == $me) {
    my $kid = fork // die "fork: $!";
    exit 3 if !$kid;
    waitpid $kid, 0;
    $? = $? >> 8 == 3 ? 0 : 1;    # the test's own exit code
  }
}
EOF
cat >t/b.t <<'EOF'
use Test::More tests => 1; is $?, 0, "a test starts with \$? at 0";
EOF
cp t/b.t t/c.t
cp t/b.t t/d.t
"$NACRE" test -j1 --no-cover --no-retry --batch 8 t >out 2>&1 || { cat out; echo "batches: FAILED (a test saw the \$? of the test before it)"; exit 1; }
grep -q "4 test files, 0 failed; 2 processes" out || { cat out; echo "batches: FAILED (the \$? check did not share a process)"; exit 1; }
# Test::MockFile overrides open and the rest in CORE::GLOBAL:: once, when it
# loads. Code compiled after it calls the override, where `open $fh, ">&",
# STDOUT` doesn't compile under strict. So a test that leaves an override
# behind ends its batch.
# MockOpen does what Test::MockFile does, which may not be installed.
mkdir -p "$WORK/global/t" "$WORK/global/lib"
cd "$WORK/global"
cat >lib/MockOpen.pm <<'EOF'
package MockOpen;
use strict;
BEGIN {
  no warnings "once";
  *CORE::GLOBAL::open = sub (*;$@) { die "mocked" };
}
1;
EOF
cat >lib/Dup.pm <<'EOF'
package Dup;
use strict;
sub dup { open(my $fh, '>&', STDOUT) or die "dup: $!"; 1 }
1;
EOF
echo "use Test::More tests => 1; use MockOpen; ok 1, 'mocks open';" >t/a.t
echo "use strict; use Test::More tests => 1; use Dup; ok Dup::dup(), 'dups STDOUT';" >t/b.t
echo "use Test::More tests => 1; ok 1;" >t/c.t
cp t/c.t t/d.t
"$NACRE" test -l -j1 --no-cover --no-retry --batch 8 -v t >out 2>&1 ||
  { cat out; echo "batches: FAILED (an override in CORE::GLOBAL:: outlived its test)"; exit 1; }
grep -q "CORE::GLOBAL::" out || { cat out; echo "batches: FAILED (the CORE::GLOBAL:: check shared no process)"; exit 1; }
# Contextual::Return's caller passes through to the builtin, so a test that
# loads it doesn't end its batch.
if perl -MContextual::Return -e1 2>/dev/null; then
  mkdir -p "$WORK/caller/t"
  cd "$WORK/caller"
  echo "use Test::More tests => 1; use Contextual::Return; sub f { return SCALAR { 7 } } sub g { my \$x = f(); \$x } is g(), 7;" >t/a.t
  for t in b c d; do
    echo "use Test::More tests => 1; sub up { (caller(0))[3] } is up(), 'main::up';" >"t/$t.t"
  done
  "$NACRE" test -l -j1 --no-cover --no-retry --batch 8 -v t >out 2>&1 || { cat out; echo "batches: FAILED (caller after Contextual::Return)"; exit 1; }
  ! grep "ended their batch's process early" out || { cat out; echo "batches: FAILED (Contextual::Return ended the batch)"; exit 1; }
fi
# Contextual::Return, through Want, reads the context that its caller was
# called in. Called from the top level of a test, it works as it does alone.
if perl -MContextual::Return -e1 2>/dev/null; then
  mkdir -p "$WORK/want/t"
  cd "$WORK/want"
  echo "use Test::More tests => 1; use Contextual::Return; sub f { return SCALAR { 7 } } is scalar(f()), 7;" >t/a.t
  for t in b c d; do echo "use Test::More tests => 1; ok 1;" >"t/$t.t"; done
  "$NACRE" test -l -j1 --no-cover --no-retry --batch 8 t >out 2>&1 || { cat out; echo "batches: FAILED (Contextual::Return at the top level of a test)"; exit 1; }
fi
# So does that of Sub::Uplevel, which Test::Exception loads.
if perl -MTest::Exception -e1 2>/dev/null; then
  mkdir -p "$WORK/uplevel/t"
  cd "$WORK/uplevel"
  for t in a b c d; do
    echo "use Test::More tests => 1; use Test::Exception; dies_ok { die 1 } 'dies';" >"t/$t.t"
  done
  "$NACRE" test -j1 --no-cover --no-retry --batch 8 -v t >out 2>&1 || { cat out; echo "batches: FAILED (Test::Exception)"; exit 1; }
  ! grep "ended their batch's process early" out || { cat out; echo "batches: FAILED (Test::Exception ended the batch)"; exit 1; }
fi
# A test may declare a package that an earlier one loaded as a module: it
# gets a process in which nobody has. And a test library's $SIG{INT} doesn't
# end the batch. The failure of the test before a clash still counts.
mkdir -p "$WORK/clash/t" "$WORK/clash/lib"
cd "$WORK/clash"
echo 'package Tree; $SIG{INT} = sub { exit 1 }; sub new { bless { from => "module" }, shift } sub old { 1 } 1;' >lib/Tree.pm
echo 'use Test::More tests => 1; use Tree; is(Tree->new->{from}, "module");' >t/a.t
echo '{ package Tree; sub new { bless { from => "test" }, shift } } use Test::More tests => 2; is(Tree->new->{from}, "test"); ok !Tree->can("old");' >t/b.t
cp t/a.t t/c.t
cp t/a.t t/d.t
"$NACRE" test -l -j1 --no-cover --no-retry --batch 8 -v t >out 2>&1 ||
  { cat out; echo "batches: FAILED (a test's package was a module's of an earlier test)"; exit 1; }
grep -q "declares Tree, which is loaded from .*lib/Tree.pm" out || { cat out; echo "batches: FAILED (the clash check shared no process)"; exit 1; }
! grep -q "SIG{INT}" out || { cat out; echo "batches: FAILED (\$SIG{INT} ended the batch)"; exit 1; }
echo 'use Test::More tests => 1; use Tree; ok 0;' >t/a.t
if "$NACRE" test -l -j1 --no-cover --no-retry --batch 8 t >out 2>&1 || ! grep -q "4 test files, 1 failed" out; then
  cat out; echo "batches: FAILED (a test that failed before a clash passed)"; exit 1
fi
# A test library may have a test of its own in an END block, which runs after
# all the tests of the batch (DBIx::Class's looks for leaks). It fails for one
# of them, and only that one fails when they are run again on their own.
mkdir -p "$WORK/end/t" "$WORK/end/lib"
cd "$WORK/end"
echo 'package Leaks; use Test::More; our $n = 0; END { ok 0, "no leaks" if $n } 1;' >lib/Leaks.pm
echo 'use Test::More tests => 1; use Leaks; ok 1; $Leaks::n++;' >t/a.t
for t in b c d; do echo 'use Test::More tests => 1; use Leaks; ok 1;' >"t/$t.t"; done
if "$NACRE" test -l -j1 --no-cover --batch 8 t >out 2>&1 || ! grep -q "4 test files, 1 failed" out || ! grep -q "failed: t/a.t" out; then
  cat out; echo "batches: FAILED (a test in a module's END block failed, unnoticed)"; exit 1
fi
# What a test tells Moose or Dancer2 about its own classes and apps, the
# next test doesn't see
if perl -MMoose -e1 2>/dev/null; then
  mkdir -p "$WORK/moose/t"
  cd "$WORK/moose"
  echo "package Foo; use Moose; package main; use Test::More tests => 1; use Moose; use Moose::Util::TypeConstraints; subtype 'Even', as 'Int', where { !(\$_ % 2) }; ok find_type_constraint('Even')->check(2);" >t/a.t
  echo "use Test::More tests => 3; use Moose::Role; use Moose::Util::TypeConstraints; ok !find_type_constraint(\$_), \$_ for qw(Even Foo); ok find_type_constraint('Int');" >t/b.t
  cp t/a.t t/c.t
  cp t/b.t t/d.t
  "$NACRE" test -j1 --no-cover --no-retry --batch 8 t >out 2>&1 || { cat out; echo "batches: FAILED (Moose's types and classes of an earlier test)"; exit 1; }
  grep -q "; 2 processes" out || { cat out; echo "batches: FAILED (the Moose check did not share a process)"; exit 1; }
fi
if perl -MDancer2 -MPlack::Test -e1 2>/dev/null; then
  mkdir -p "$WORK/dancer/t"
  cd "$WORK/dancer"
  for t in a b c d; do
    echo "package App; use Dancer2; set logger => 'null'; get '/' => sub { '$t' }; package main; use Test::More tests => 1; use Plack::Test; use HTTP::Request::Common; is(Plack::Test->create(App->to_app)->request(GET '/')->content, '$t');" >"t/$t.t"
  done
  "$NACRE" test -j1 --no-cover --no-retry --batch 8 t >out 2>&1 || { cat out; echo "batches: FAILED (Dancer2's app of an earlier test)"; exit 1; }
  grep -q "; 2 processes" out || { cat out; echo "batches: FAILED (the Dancer2 check did not share a process)"; exit 1; }
fi
# A sub that one process mocked and another did not is still one sub. Where
# Test::MockModule put g back, perl marks the glob imported, and Pod::Coverage
# leaves g out; where Q is loaded, B::Deparse writes the call to Q::k as &Q::k.
# At -j1, a.t and c.t run in separate processes.
if perl -MTest::MockModule -MPod::Coverage -e1 2>/dev/null; then
  mkdir -p "$WORK/mocked/t" "$WORK/mocked/lib"
  cd "$WORK/mocked"
  cat >lib/M.pm <<'EOF'
package M;

=head2 g

Says whether Q gives more than it is asked.

=cut

sub g {
    if ( Q::k() > $_[0] ) { return 1 }
    return 0;
}

1;
EOF
  cat >lib/Q.pm <<'EOF'
package Q;
sub k () { 7 }
1;
EOF
  cat >t/a.t <<'EOF'
use Test::More tests => 1; use M; use Q; is M::g(1), 1, "g asks Q";
EOF
  cat >t/b.t <<'EOF'
use Test::More tests => 1; ok 1;
EOF
  cat >t/c.t <<'EOF'
use Test::More tests => 1; use Test::MockModule; use M;
{ my $m = Test::MockModule->new("M"); $m->redefine(g => sub { 3 }); is M::g(1), 3, "mocked"; }
EOF
  cp t/b.t t/d.t
  totals() {
    perl -MJSON::PP -e '
      local (@ARGV, $/) = shift; my $s = decode_json(<>)->{summary}{"lib/M.pm"};
      print join(" ", map { "$_ " . ($s->{$_}{total} // "none") } qw(statement branch subroutine pod)), "\n"' cover_db/cover.json
  }
  for batch in 1 8; do
    rm -rf cover_db
    "$NACRE" test -l -j1 --no-retry --batch "$batch" --report json t >out 2>&1 || { cat out; exit 1; }
    totals >"totals.$batch"
  done
  diff totals.1 totals.8 || { cat out; echo "batches: FAILED (a sub that a test mocked is counted twice)"; exit 1; }
fi

# A test that skips itself because of a test before it is run on its own, as
# one that fails is. And what Moo made of main is not the next test's.
rm -rf "$WORK/skips"; mkdir -p "$WORK/skips/lib" "$WORK/skips/t"; cd "$WORK/skips"
printf 'package Once;\nsub f { 1 }\n1;\n' >lib/Once.pm
printf 'use Test::More; use Once; ok(Once::f()); done_testing;\n' >t/a.t
printf 'use Test::More; plan skip_all => "Once is loaded" if Once->can("f"); ok 1; done_testing;\n' >t/b.t
cp t/a.t t/c.t; cp t/a.t t/d.t
"$NACRE" test -l -j1 --batch 99 --no-cover -v t >out 2>&1 || { cat out; exit 1; }
if grep -q "Once is loaded" out; then cat out; echo "batches: FAILED (a test skipped itself in a batch only)"; exit 1; fi
if perl -MMoo -e1 2>/dev/null; then
  printf 'use Test::More; use Moo::Role; ok 1; done_testing;\n' >t/a.t
  printf 'use Test::More; use Moo; has x => (is => "ro"); is(main->new(x => 3)->x, 3); done_testing;\n' >t/b.t
  printf 'use Test::More; ok 1; done_testing;\n' >t/c.t; cp t/c.t t/d.t
  "$NACRE" test -l -j1 --batch 99 --no-retry --no-cover -v t >out 2>&1 || { cat out; echo "batches: FAILED (Moo in main)"; exit 1; }
fi

# Tests that a testrules.yml puts in a sequence run in that order, one at a
# time, before or after the others, as under prove.
rm -rf "$WORK/rules"; mkdir -p "$WORK/rules/t"; cd "$WORK/rules"
perl -e '
  my $log = q{open my $l, ">>", "log"; $l->autoflush; (my $n = __FILE__) =~ s{.*/}{}; print $l "$n in\n"; select undef, undef, undef, %s; print $l "$n out\n";};
  for my $n (qw(s1 s2 s3 last), map "p$_", 1 .. 12) {
    open my $f, ">", "t/$n.t"; print $f "use Test::More tests => 1; use IO::Handle; ";
    printf $f "$log ok 1;\n", $n =~ /^p/ ? .02 : .1;
  }'
printf -- '---\nseq:\n  - seq: t/s{3,1,2}.t\n  - par: t/p*.t\n' >testrules.yml
in_order() {
  perl -ne '
    my ($n, $what) = /(\w+)\.t (in|out)/ or die;
    if ($what eq "in") {
      die "$n.t ran with $_.t\n" for grep { "$n $_" =~ /s\d|last/ } keys %now;
      $now{$n} = 1; $n =~ s/\d+// if $n =~ /^p/; push @order, $n unless @order && $order[-1] eq $n;
    } else { delete $now{$n} }
    END { my $o = "@order"; die "order: $o\n" if $o ne "s1 s2 s3 p last" }' log
}
prove -j6 t >out 2>&1 && in_order || { cat out; echo "batches: FAILED (prove and testrules.yml)"; exit 1; }
for how in "" "--batch 4"; do
  rm log; "$NACRE" test -j6 $how --no-cover t >out 2>&1 && in_order || { cat out log; echo "batches: FAILED (testrules.yml $how)"; exit 1; }
done
printf 'par: {\n' >bad.yml
if HARNESS_RULESFILE=bad.yml "$NACRE" test --no-cover t >out 2>&1 || ! grep -q 'bad.yml: ' out; then cat out; echo "batches: FAILED (a broken rules file)"; exit 1; fi
HARNESS_RULESFILE=none.yml "$NACRE" test -j6 --no-cover t >out 2>&1 || { cat out; echo "batches: FAILED (HARNESS_RULESFILE)"; exit 1; }
echo "batches: ok"
