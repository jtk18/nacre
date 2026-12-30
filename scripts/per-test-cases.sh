#!/usr/bin/env bash
# `nacre test --per-test-runs`: does each test of a batch get the coverage and
# the list of files that it gets in a process of its own?
#
#   scripts/per-test-cases.sh             a small suite of awkward cases
#   scripts/per-test-cases.sh Moo [...]   suites of the corpus. Expect differences
#       there: code that runs once per process (caches) ran in one of the
#       tests. Shows them next to those between two runs without batches.
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
NACRE=${NACRE:-$ROOT/target/release/nacre}
WORK=$(mktemp -d "${TMPDIR:-/tmp}/nacre-per-test.XXXXXX")
[ -n "${KEEP:-}" ] && WORK=$KEEP && mkdir -p "$KEEP" || trap 'rm -rf "$WORK"' EXIT
same() { "$ROOT/scripts/same-per-test.pl" "$@"; }

if [ $# -gt 0 ]; then
  CORPUS=${NACRE_CORPUS:-$ROOT/corpus}
  export PERL5LIB="$CORPUS/local/lib/perl5${PERL5LIB:+:$PERL5LIB}" PERL_HASH_SEED=0
  for d in "$@"; do
    cp -R "$(cat "$CORPUS/pristine/$d.srcdir")" "$WORK/$d"
    cd "$WORK/$d"
    lib=-l; [ ! -d blib/arch ] || lib=-b
    run() { "$NACRE" test $lib -j"${JOBS:-4}" --per-test-runs --db "../$d.$1" "${@:2}" t >"../$d.$1.out" 2>&1 || true; }
    run alone; run again; run batch --batch 20
    echo "$d, twice alone: $(same "../$d.alone" "../$d.again" | tail -1)"
    echo "$d, batched:     $(same "../$d.alone" "../$d.batch" | tail -1)"
  done
  exit
fi

mkdir -p "$WORK/lib/Sub" "$WORK/t"
cd "$WORK"
fail() { cat out; echo "per-test-cases: FAILED ($1)"; exit 1; }

# What a condition's counts look like depends on its kind, on whether it is
# in void context, and on what ran.
cat >lib/Cond.pm <<'EOF'
package Cond;
my $loaded = 0;
sub all {
    my ($x, $y) = @_;
    my @r = ($x && $y, $x || $y, $x // $y, ($x xor $y), $x && !$y || $y);
    $x and push @r, 1;
    $y or push @r, 2;
    if    ($x && $y) { push @r, 3 }
    elsif ($x)       { push @r, 4 }
    elsif ($y)       { push @r, 5 }
    push @r, 6 unless $x || $y;
    my $z = $x ? "yes" : "no";
    $z ||= 1; $r[9] //= $z; $x &&= 0;
    return $x if $y;
    @r;
}
sub pending { my $y = $_[0] && leave(); 1 }
sub leave { exit 0 }
sub void { my ($x, $y) = @_; $x && $y }
sub lazy { eval { require Lazy; 1 } or die $@; Lazy::f() }
sub never { 1 }
1;
EOF
cat >lib/Lazy.pm <<'EOF'
package Lazy;
use Leaf;
sub f { Leaf::g($_[0]) }
1;
EOF
cat >lib/Leaf.pm <<'EOF'
package Leaf;
BEGIN { our @seen = map { $_ * 2 } 1 .. 3 }
sub register { our %all; $all{ $_[0] }++ ? 0 : 1 }
sub g { $_[0] ? 1 : 2 }
register("Leaf");
1;
EOF
cat >lib/Ender.pm <<'EOF'
package Ender;
use Leaf;
sub e { 1 }
END { our $ended = Leaf::g(1) }
1;
EOF
# these load each other
echo 'package RoundA; use RoundB; sub a { 1 } 1;' >lib/RoundA.pm
echo 'package RoundB; use RoundA; use Leaf; Leaf::register("RoundB"); sub b { 2 } 1;' >lib/RoundB.pm
# no subs, so no coverage: only the list of files has it
echo 'package Consts; our $x = 3; 1;' >lib/Consts.pm
# loaders that don't ask perl for what is there
cat >lib/Loader.pm <<'EOF'
package Loader;
sub load { (my $f = "$_[1].pm") =~ s{::}{/}g; return 1 if $INC{$f}; require $f; 1 }
sub parent { my ($c, $p) = @_; no strict "refs"; (my $f = "$p.pm") =~ s{::}{/}g; $p->can("new") || require $f; push @{ caller() . "::ISA" }, $p }
1;
EOF
echo 'package Sub::Parent; use Leaf; Leaf::register("Parent"); sub new { bless {}, shift } sub hi { 1 } 1;' >lib/Sub/Parent.pm
echo 'package Sub::Child; use Loader; Loader->parent("Sub::Parent"); sub own { 1 } 1;' >lib/Sub/Child.pm
echo 'package Broken; use Leaf; sub b { 1 } use NoSuchModuleAtAll; 1;' >lib/Broken.pm
cat >lib/State.pm <<'EOF'
package State;
my $n = 0;
sub first { $n++ ? "again" : "first" }
1;
EOF
cat >lib/Where.pm <<'EOF'
package Where;
our @from = (caller)[0 .. 2];
sub x { 1 }
1;
EOF

t() { cat >"t/$1.t"; }
t a01 <<<'use Test::More tests => 1; use Cond; Cond::all(1, 0); Cond::all(0, 1); ok 1;'
t a02 <<<'use Test::More tests => 1; use Cond; my @x = Cond::all(0, 0); is Cond::lazy(), 2;'
t a03 <<<'use Test::More tests => 1; use Cond; my $x = Cond::all(1, 1); is Cond::lazy(), 2;'
t a04 <<<'use Test::More tests => 1; use Lazy; is Lazy::f(1), 1;'
t a05 <<<'use Test::More tests => 1; use Leaf; ok 1;'
t a06 <<<'use Test::More tests => 1; use Test::More; ok 1, "loads nothing";'
t a07 <<<'use Test::More tests => 1; use RoundA; is RoundA::a(), 1;'
t a08 <<<'use Test::More tests => 1; use RoundB; is RoundB::b(), 2;'
t a09 <<<'use Test::More tests => 1; use RoundA; ok 1;'
t b01 <<<'use Test::More tests => 1; use Consts; is $Consts::x, 3;'
t b02 <<<'use Test::More tests => 1; use Loader; Loader->load("Consts"); is $Consts::x, 3;'
t b03 <<<'use Test::More tests => 1; use Sub::Parent; ok 1;'
t b04 <<<'use Test::More tests => 1; use Sub::Child; ok 1;'
t b05 <<'EOF'
package Mine;
use Loader; BEGIN { Loader->parent("Sub::Parent") }
package main;
use Test::More tests => 1; ok 1;
EOF
cp t/b05.t t/b051.t; cp t/b05.t t/b052.t
t b06 <<<'use Test::More tests => 2; ok !eval "use Broken; 1"; like $@, qr/NoSuchModuleAtAll/;'
t b07 <<<'use Test::More tests => 1; ok !eval "use Broken; 1";'
# c02 fails in the batch, and is run again
t c01 <<<'use Test::More tests => 1; use State; ok State::first();'
t c02 <<<'use Test::More tests => 1; use State; is State::first(), "first" or Cond::never(); use Cond;'
# errors and `caller` are those of a require that nobody replaced
t d01 <<'EOF'
use Test::More tests => 4;
ok !eval { require No::Such; 1 };
like $@, qr/^Can't locate No\/Such\.pm in \@INC .* at t\/d01\.t line 2\.$/;
require Where;
is "@Where::from", "main t/d01.t 4";
ok !eval { require 99; 1 } && $@ =~ /^Perl v99.* at t\/d01\.t line 6\.$/;
EOF
# a child has what its test ran, and none of the others'
t d02 <<<'use Test::More tests => 1; use Leaf; use Cond; my $p = fork; if (!$p) { Leaf::g(1); exit 0 } waitpid $p, 0; is $?, 0;'
# leaves in the middle of a condition
t d06 <<<'use Test::More tests => 1; use Cond; ok 1; Cond::pending(1);'
t d07 <<<'use Test::More tests => 1; use Cond; ok 1; Cond::pending(0);'
t d04 <<<'use Test::More tests => 1; use Ender; ok 1;'
t d05 <<<'use Test::More tests => 1; use Ender; my $p = fork; if (!$p) { Leaf::g(0); exit 0 } waitpid $p, 0; is $?, 0;'
t d03 <<<'use Test::More tests => 1; use Cond; Cond::all(0, 0); ok 1; exit 0;'
# ends the process: it opens a package of a file that stays
t e01 <<<'use Test::More tests => 1; use Cond; $SIG{USR1} = \&Cond::never; Cond::all(1, 0); ok 1; { package Newer; } require "./t/tool.pl"; Newer::go();'
echo 'package Newer; use Leaf; sub go { Leaf::g(0) } 1;' >t/tool.pl
t e02 <<<'use Test::More tests => 1; use Lazy; is Lazy::f(1), 1;'
t e03 <<<'use Test::More tests => 1; use Cond; ok 1;'

"$NACRE" test -l -j2 --per-test-runs --db alone t >out 2>&1 || fail "the tests, on their own"
"$NACRE" test -l -j1 --batch 99 --per-test-runs -v --db batched t >out 2>&1 || fail "the tests, batched"
grep -q "batch-sensitive: t/c02.t" out || fail "c02 was to fail in its batch"
grep -q "ended their batch's process early" out || fail "e01 was to end its process"
# (Loader.pm's branch: whether the class is there already does differ)
same --counts --ignore '^t/|^lib/Loader\.pm:\d+ branch' alone batched >diff ||
  { mv diff out; fail "a test has other coverage in a batch"; }
if grep -l 'CORE::GLOBAL\|require(' {alone,batched}/structure/* >out; then fail "how a condition is written"; fi
"$NACRE" cover -report json -silent alone >/dev/null; "$NACRE" cover -report json -silent batched >/dev/null

# A test that replaces subs for good takes nothing from those before it.
rm -rf t; mkdir t
t a <<<'use Test::More tests => 1; use Cond; use Leaf; Cond::all(1, 0); is Leaf::g(1), 1;'
t b <<<'use Test::More tests => 1; use Cond; use Leaf; { no warnings; *Leaf::g = sub { 7 }; *Cond::all = sub { 8 } } is Leaf::g(1), 7;'
t c <<<'use Test::More tests => 1; use Leaf; ok 1;'
cp t/c.t t/d.t; cp t/c.t t/e.t; cp t/c.t t/f.t
"$NACRE" test -l -j2 --per-test-runs --db alone t >out 2>&1 || fail "the mocks, on their own"
"$NACRE" test -l -j1 --batch 99 --per-test-runs --db batched t >out 2>&1 || fail "the mocks, batched"
grep -q "6 test files, 0 failed; 2 processes" out || fail "the mocks were to share a process"
same --counts --ignore '^t/' alone batched >diff || { mv diff out; fail "a mock took coverage from another test"; }

# A module that an earlier test loaded is compiled once, whatever asks for it
# (base.pm's require is not the override), and again for a test that deletes
# it from %INC.
rm -rf t; mkdir t
cat >lib/Once.pm <<'EOF'
package Once;
our $Loads; $Loads++;
our $X = $ENV{ONCE_X} // 1;
sub new { bless {}, shift }
1;
EOF
t a <<<'use Test::More tests => 1; use Once; is $Once::Loads, 1, "the first load";'
t b <<<'use Test::More tests => 1; my $n; BEGIN { $n = $Once::Loads || 1 } { package Kid; use base "Once"; } is $Once::Loads, $n, "use base";'
t c <<<'use Test::More tests => 1; my $n; BEGIN { $n = $Once::Loads || 1 } { package Kid2; use parent "Once"; } is $Once::Loads, $n, "use parent";'
t d <<<'use Test::More tests => 1; ok 1;'
cp t/d.t t/e.t; cp t/d.t t/f.t
"$NACRE" test -l -j1 --batch 99 --per-test-runs --no-retry -v --db once t >out 2>&1 || fail "a module compiled again"
grep -q "6 test files, 0 failed; 2 processes" out || fail "the tests of Once were to share a process"
rm t/b.t t/c.t
t b <<<'use Test::More tests => 1; no warnings "redefine"; delete $INC{"Once.pm"}; local $ENV{ONCE_X} = 2; require Once; is $Once::X, 2, "a reload";'
rm -rf once
"$NACRE" test -l -j1 --batch 99 --per-test-runs --no-retry -v --db once t >out 2>&1 || fail "a module that a test deletes from %INC was not loaded again"

# A mock that calls ->original captures its Test::MockModule object. Once the
# mock is replaced, the object goes, and puts the sub back.
if perl -MTest::MockModule -e1 2>/dev/null; then
  rm -rf t; mkdir t
  cat >lib/Ck.pm <<'EOF'
package Ck;
sub load { "real" }
1;
EOF
  t a <<<'use Test::More tests => 2; use Test::MockModule; use Ck; { my $m = Test::MockModule->new("Ck"); $m->redefine(load => sub { $m->original("load")->(@_) . "!" }); require Leaf; } sub f { my $m = Test::MockModule->new("Ck"); $m->redefine(load => sub { "mock" }); Ck->load } is f(), "mock"; is(Ck->load, "real", "the sub is back");'
  t b <<<'use Test::More tests => 1; ok 1;'
  cp t/b.t t/c.t; cp t/b.t t/d.t
  "$NACRE" test -l -j1 --batch 99 --per-test-runs --no-retry -v --db closure t >out 2>&1 || fail "a mock that a closure held stayed in place"
fi

# A test that skips itself after another test of its batch is run again on its
# own, and only that run counts, as for a test that fails in its batch.
rm -rf t; mkdir t
printf 'package Skip;\nsub f { 1 }\nsub g { 2 }\n1;\n' >lib/Skip.pm
t a <<<'use Test::More tests => 1; use Skip; ok Skip::f();'
t b <<<'use Test::More; plan skip_all => "Skip is loaded" if Skip->can("f"); require Skip; is Skip::g(), 2; done_testing;'
t c <<<'use Test::More tests => 1; ok 1;'
rm -rf alone skips
"$NACRE" test -l -j2 --per-test-runs --db alone t >out 2>&1 || fail "the skips, on their own"
"$NACRE" test -l -j1 --batch 99 --per-test-runs -v --db skips t >out 2>&1 || fail "the skips, batched"
same alone skips >out || fail "the batch run of a test that skipped itself and ran again counts"

# What these load, and what that runs, counts for every test: base.pm's and
# if.pm's requires, which Devel::Cover compiled before the override, and what
# the suite's own hook loaded before the first test.
pair() { # name, nacre test options...: what t/ gives alone and in one batch
  local name=$1; shift
  "$NACRE" test -l -j1 --batch 1 --per-test-runs --no-retry --db "$name.alone" "$@" t >out 2>&1 || fail "$name, alone"
  "$NACRE" test -l -j1 --batch 99 --per-test-runs --no-retry -v --db "$name.batched" "$@" t >out 2>&1 || fail "$name, batched"
  grep -q "6 test files, 0 failed; 2 processes" out || fail "$name: the tests were to share a process"
  same --ignore '^t/' "$name.alone" "$name.batched" >diff || { mv diff out; fail "$name"; }
}
rm -rf t; mkdir t
printf 'package BUtil;\nour $X = 1;\n1;\n' >lib/BUtil.pm
printf 'package BTop;\nuse BUtil;\nsub new { bless {}, shift }\n1;\n' >lib/BTop.pm
printf 'package BKid1;\nuse base "BTop";\n1;\n' >lib/BKid1.pm
printf 'package BKid2;\nuse base "BTop";\nuse if 1, "BIf";\n1;\n' >lib/BKid2.pm
printf 'package BIf;\nour $X = 1;\n1;\n' >lib/BIf.pm
t a <<<'use Test::More tests => 1; use BKid1; use BIf; ok 1;'
t b <<<'use Test::More tests => 1; use BKid2; ok 1;'
t c <<<'use Test::More tests => 1; { package K; use base "BTop"; } ok(K->new);'
t d <<<'use Test::More tests => 1; ok 1;'
cp t/d.t t/e.t; cp t/d.t t/f.t
pair base
sed -i.bak 's/use base/use parent/' lib/BKid1.pm lib/BKid2.pm && rm lib/*.bak
PERL5OPT=-Mparent pair parent
# a class that is its own parent, which perl dies of: the test has its run
t c <<'EOF'
use Test::More tests => 1;
use BUtil;
{ package LoopA; our @ISA; }
{ package LoopB; our @ISA = "LoopA"; }
eval { @LoopA::ISA = "LoopB" };
ok 1;
EOF
pair loop

printf 'package BHook;\nuse BKid2;\nsub before_test { }\nsub after_test { BTop->new }\n1;\n' >lib/BHook.pm
# (what the hook runs to put things back is no test's)
pair hook --mux-hook BHook

# A test that asks for nothing when the class is there, though on its own it
# loads it, and what that loads. And a require in a file with a quote in its
# name.
rm -rf t; mkdir t
printf 'package UTop;\nuse BUtil;\nour $L = do { my $x = 1; $x + 1 };\nsub f {\n  return $L;\n}\n1;\n' >lib/UTop.pm
printf 'package UKid;\nuse UTop;\nour @ISA = "UTop";\nsub g {\n  return 1;\n}\n1;\n' >lib/UKid.pm
printf 'require UTop;\n1;\n' >'lib/a"quote.pl'
for i in a b c; do t $i <<<'use Test::More tests => 1; UKid->can("g") or require UKid; is(UKid->g, 1);'; done
for i in d e; do t $i <<<'use Test::More tests => 1; require q{a"quote.pl}; is(UTop->f, 2);'; done
t f <<<'use Test::More tests => 1; ok 1;'
pair unasked

# A run has all that Devel::Cover writes: digests, packed counts, times. A
# require gives what the file returns, or its error, and the file sees who
# asked for it, as if nothing was in between. And a condition with a require or
# an exit in it is written as it is without nacre's overrides of them.
rm -rf t; mkdir t
cat >lib/Whole.pm <<'EOF'
package Whole;
our @Caller = caller;

=head2 f

Has a branch and a condition.

=cut

sub f {
  my ($x, $y) = @_;
  if ($x && $y) { return 1 }
  exit if $x && $y;
  exit 3 if $y && $x > 5;
  require Whole::Not if $x && $x > 5;
  require "Whole/Not.pm" if $y && $y > 5;
  $x && $x > 5 && exit or $y && $y > 5 && exit 4 or $x && $x > 6 && require Whole::Not;
  return $x || $y;
}
1;
EOF
printf 'package Answer;\n42;\n' >lib/Answer.pm
printf 'package Whole::Bad;\ndie "bad file\\n";\n' >lib/Bad.pm
printf 'package Whole::Syntax;\nmy $x = ;\n1;\n' >lib/Syntax.pm
t a <<<'use Test::More tests => 1; use Whole; ok Whole::f(1, 1);'
t b <<<'use Test::More tests => 1; use Whole; ok !Whole::f(0, 0);'
t c <<'EOF'
use Test::More tests => 6;
is require(Answer), 42, "what a file of the suite returns";
ok require(Text::Abbrev), "what another returns";
for my $what (qw( Bad.pm Syntax.pm Not/There.pm )) {
  my $ok = eval { require $what; 1 };
  like $@, $what eq "Bad.pm" ? qr/^bad file$/m : $what eq "Syntax.pm" ? qr{^syntax error at \S*lib/Syntax\.pm line 2,}m
    : qr{^Can't locate Not/There\.pm in \@INC .* at \S*t/c\.t line 5\.$}m, "$what fails";
}
ok !$INC{"Not/There.pm"};
EOF
printf 'package Asked;\nour @C = caller;\n1;\n' >lib/Asked.pm
t d <<'EOF'
use Test::More tests => 1;

require Asked; like "@Asked::C", qr{^main \S*t/d\.t 3$}, "who asked for it";
EOF
t e <<<'use Test::More tests => 1; use Whole; ok Whole::f(1, 0);'
t f <<<'use Test::More tests => 1; ok 1;'
pair whole
"$ROOT/scripts/same-runs.pl" whole.alone whole.batched >out || fail "the runs are not whole"

# A role that a test composes, and that was loaded for another test
if perl -MRole::Tiny::With -e1 2>/dev/null; then
  rm -rf t; mkdir t
  printf 'package RUtil;\nour $X = 1;\n1;\n' >lib/RUtil.pm
  printf 'package RRole;\nuse Role::Tiny;\nuse RUtil;\nsub r { 1 }\n1;\n' >lib/RRole.pm
  printf 'package RClass;\nuse Role::Tiny::With;\nwith "RRole";\nsub new { bless {}, shift }\n1;\n' >lib/RClass.pm
  t a <<<'use Test::More tests => 1; use RClass; ok(RClass->new);'
  t b <<<'use Test::More tests => 1; { package K; use Role::Tiny::With; with "RRole"; } ok 1;'
  t c <<<'use Test::More tests => 1; use RClass; ok 1;'
  for i in d e f; do t $i <<<'use Test::More tests => 1; ok 1;'; done
  pair role
fi

# Switched off, it is a batch like any other, and it can log its times.
NACRE_PER_TEST=0 "$NACRE" test -l -j1 --batch 99 --per-test-runs --no-retry --db off t >out 2>&1 || fail "NACRE_PER_TEST=0"
[ "$(ls -d off/runs/* | wc -l)" -eq 2 ] || fail "NACRE_PER_TEST=0: a run for each test"
NACRE_PER_TEST_STATS=$PWD/stats "$NACRE" test -l -j1 --batch 99 --per-test-runs --no-retry --db stats.db t >out 2>&1 || fail "NACRE_PER_TEST_STATS"
grep -q '^per-test .*: tests [1-9]' stats || fail "no statistics"

# A loader that asks whether the class is there, before it looks in %INC: no
# sub of Plain runs, so only the loader's caller tells who loaded it.
rm -rf t; mkdir t; mkdir -p t/lib/Class/C3
cat >t/lib/Class/C3/Componentised.pm <<'EOF'
package Class::C3::Componentised;
sub ensure_class_loaded {
  my ($class, $f) = @_;
  no strict "refs";
  return if ${"${f}::VERSION"} || @{"${f}::ISA"};
  (my $file = "$f.pm") =~ s{::}{/}g;
  require $file;
  return;
}
1;
EOF
printf 'package Plain;\nour $VERSION = 1;\nuse BUtil;\nsub never { 1 }\n1;\n' >lib/Plain.pm
t a <<<'use Test::More tests => 1; use lib "t/lib"; use Class::C3::Componentised; Class::C3::Componentised->ensure_class_loaded("Plain"); is $Plain::VERSION, 1;'
cp t/a.t t/b.t
t c <<<'use Test::More tests => 1; use lib "t/lib"; use Class::C3::Componentised; ok 1;'
t d <<<'use Test::More tests => 1; ok 1;'
cp t/d.t t/e.t; cp t/d.t t/f.t
pair loader

# Subs made when a file loads, over plain values: the tests that ran them keep
# that when a later test replaces them all. And a sub of a file loaded again.
rm -rf t; mkdir t
cat >lib/Acc.pm <<'EOF'
package Acc;
for my $n (qw( name age )) {
  no strict "refs";
  *$n = sub {
    my $s = shift;
    return $s->{$n} || "none";
  };
}
1;
EOF
printf 'package Again;\nour $X = $ENV{AGAIN} || 1;\nsub f {\n  return $X;\n}\n1;\n' >lib/Again.pm
t a <<<'use Test::More tests => 1; use Acc; is Acc::name({}), "none";'
t b <<<'use Test::More tests => 1; use Acc; { no warnings; *Acc::name = *Acc::age = sub { "mock" }; } is Acc::name({}), "mock";'
t c <<<'use Test::More tests => 1; no warnings; use Again; delete $INC{"Again.pm"}; local $ENV{AGAIN} = 2; require Again; is Again::f(), 2;'
t d <<<'use Test::More tests => 1; no warnings; use Again; delete $INC{"Again.pm"}; local $ENV{AGAIN} = 3; require Again; is Again::f(), 3;'
# a handler sees the error of a require once
t e <<<'use Test::More tests => 1; my $n = 0; { local $SIG{__DIE__} = sub { $n++ }; eval { require Not::There }; } is $n, 1;'
t f <<<'use Test::More tests => 1; ok 1;'
pair replaced

# All tests together have what a batch without --per-test-runs has. No
# condition may have more outcomes, or fewer, for a test that did not run it.
# (Every process here has several tests, so none has conditions written by a
# perl whose `require` is its own.)
rm -rf t; mkdir t
t a <<<'use Test::More tests => 1; use Cond; Cond::all(1, 0); Cond::void(3, 1); ok 1;'
t b <<<'use Test::More tests => 1; use Cond; use Leaf; ok 1;'
t c <<<'use Test::More tests => 1; use Cond; Cond::lazy(); ok 1;'
cp t/a.t t/d.t; cp t/b.t t/e.t; cp t/c.t t/f.t
summary() { "$NACRE" cover -report json -silent "$1" >/dev/null; perl -MJSON::PP -0ne 'print JSON::PP->new->canonical->pretty->encode({ map { $_->[0] => $_->[1] } grep { delete $_->[1]{time}; $_->[0] =~ /^lib/ } map { [$_, $j->{summary}{$_}] } keys %{ ($j = decode_json($_))->{summary} } })' "$1/cover.json"; }
"$NACRE" test -l -j1 --batch 99 --db plain t >out 2>&1 || fail "a plain batch"
"$NACRE" test -l -j1 --batch 99 --per-test-runs --db each t >out 2>&1 || fail "the same, per test"
if grep -l 'CORE::GLOBAL\|require(' each/structure/* >out; then fail "how a batch writes a condition"; fi
summary plain >plain.txt; summary each >each.txt
grep -q '"condition"' plain.txt || fail "no summary"
diff plain.txt each.txt >out || fail "the totals of a batch"

# `cover` reads it, and says the same as nacre
if command -v cover >/dev/null; then
  cp -R each other
  DEVEL_COVER_DB_FORMAT=JSON cover -report json -silent each >out 2>&1 || fail "cover"
  "$NACRE" cover -report json -silent other >/dev/null
  cmp each/cover.json other/cover.json || fail "cover and nacre differ on it"
fi
echo "per-test-cases: ok"
