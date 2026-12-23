#!/usr/bin/env perl
# Are two Devel::Cover JSON databases the same apart from run ids, times
# and `time` coverage (wall-clock, so different every run)? Compares every run's counts, vectors, digests and metadata (in run
# order) and every structure file.
#   scripts/same-db.pl db_a db_b
use strict;
use warnings;
use JSON::PP;

my ($A, $B) = @ARGV;
my $json = JSON::PP->new->canonical;
sub slurp { local $/; open my $f, "<", $_[0] or die "$_[0]: $!"; my $d = <$f>; $d }
sub runs {
  my ($db) = @_;
  my @runs;
  for my $f (sort glob("$db/runs/*/cover.14"), grep -e, "$db/cover.14") {
    my $r = decode_json(slurp($f))->{runs};
    for my $id (sort keys %$r) {
      my $run = $r->{$id};
      delete @$run{qw( start finish )};
      # time is wall-clock per statement: never the same twice
      delete $_->{time} for values %{ $run->{count} || {} };
      push @runs, $run;
    }
  }
  # order-independent: same multiset of runs
  sort map { $json->encode($_) } @runs;
}
my @a = runs($A);
my @b = runs($B);
my $bad = 0;
if ("@a" ne "@b") { print "runs differ (", scalar @a, " vs ", scalar @b, ")\n"; $bad++ }
my %sa = map { s{.*/}{}r => 1 } grep !/\.lock$/, glob "$A/structure/*";
my %sb = map { s{.*/}{}r => 1 } grep !/\.lock$/, glob "$B/structure/*";
for my $d (sort keys %{{ %sa, %sb }}) {
  my ($x, $y) = map { -e "$_/structure/$d" ? $json->encode(decode_json(slurp("$_/structure/$d"))) : "missing" } $A, $B;
  if ($x ne $y) { print "structure $d differs\n"; $bad++ }
}
print $bad ? "DIFFERENT\n" : "same (" . scalar(@a) . " runs, " . scalar(keys %sa) . " structures)\n";
exit($bad ? 1 : 0);
