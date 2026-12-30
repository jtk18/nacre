#!/usr/bin/env perl
# Does each test's run in one database say that the same code ran as its run
# in another? For --per-test-runs: a batch's runs against a process per test.
# Compares what ran, not how often: a batch can count less (a cache that one
# test filled is full for the next). The files that each run says its test
# loaded must be the same too.
#
#   scripts/same-lines.pl solo_db batch_db [solo.json batch.json]
#
# With the --results files of the two runs, a test that passes in one and
# fails in the other is named and not compared: `nacre test` would run it
# again on its own, and that run is the one that counts.
#
# Items are found by their line, as the two databases number them each in
# their own way: of the branches or the conditions of a line, which outcomes
# any of them had (B::Deparse can write their text in two ways, by what the
# process had loaded, and a sub defined twice has two of each). Files are
# found by their digest: of two files with the same contents, a database
# names both by the one that it saw first. Test files are left out: a batch
# runs a test's top level with `do`.
use strict;
use warnings;
use Digest::MD5;
use JSON::PP;

my ($A, $B, @results) = @ARGV;
die "usage: $0 solo_db batch_db [solo.json batch.json]\n" unless defined $B && (@results == 0 || @results == 2);
my $json = JSON::PP->new->canonical;
sub slurp { local $/; open my $f, "<", $_[0] or die "$_[0]: $!"; my $d = <$f>; $d }

# "what#outcome" for each that ran
sub outcomes {
  my ($crit, $items, $counts) = @_;
  return unless $items && $counts;
  my @ran;
  for my $i (0 .. $#$items) {
    my $c = $counts->[$i];
    my $item = $items->[$i];
    my $what = !ref $item ? $item
      : ref $item eq "ARRAY" && ref $item->[1] ? $item->[0]
      : $json->encode($item);
    my @c = ref $c ? @$c : ($c);
    # a condition's 0 and 5 are state, not outcomes
    my @out = $crit eq "condition" ? grep { $_ >= 1 && $_ <= 4 } 0 .. $#c : 0 .. $#c;
    push @ran, map { "$what#$_" } grep { $c[$_] } @out;
  }
  @ran
}

# test => { ran => { "digest crit what#outcome" => file }, loaded => [files] }. A test that forks has a run for each
# process; together they are what it ran.
sub tests {
  my ($db) = @_;
  my (%hit, %loaded, %structure);
  for my $f (sort glob("$db/runs/*/cover.14"), grep -e, "$db/cover.14") {
    my $runs = decode_json(slurp($f))->{runs};
    for my $run (grep defined, values %$runs) {
      my $test = $run->{run} // "?";
      $hit{$test} //= {};
      $loaded{$test}{$_} = 1 for @{ $run->{loaded} || [] };
      $loaded{$test} //= {} if $run->{loaded};
      for my $file (sort keys %{ $run->{count} || {} }) {
        next if $file =~ m{^(?:t/|/)};
        my $digest = $run->{digests}{$file} or next;
        my $st = $structure{$digest} //= decode_json(slurp("$db/structure/$digest"));
        for my $crit (qw( statement branch condition subroutine )) {
          $hit{$test}{"$digest $crit $_"} = $file for outcomes($crit, $st->{$crit}, $run->{count}{$file}{$crit});
        }
      }
    }
  }
  +{ map {
    my $t = $_;
    $t => { ran => $hit{$t}, loaded => $loaded{$t} && [ sort keys %{ $loaded{$t} } ] }
  } keys %hit }
}

sub digest {
  my ($file) = @_;
  open my $f, "<:raw", $file or return $file;
  Digest::MD5->new->addfile($f)->hexdigest
}

# test => passed, in each run
my @ok = map {
  +{ map { $_->{test} => $_->{ok} ? 1 : 0 } @{ decode_json(slurp($_))->{tests} } }
} @results;
my %verdicts = map { $_ => 1 } grep { exists $ok[1]{$_} && $ok[0]{$_} != $ok[1]{$_} } keys %{ $ok[0] || {} };
print "$_: ", ($ok[0]{$_} ? "passes alone, fails in the batch" : "fails alone, passes in the batch"), ": not compared\n"
  for sort keys %verdicts;

my ($a, $b) = (tests($A), tests($B));
delete @$_{ keys %verdicts } for $a, $b;
my ($same, @bad) = (0);
for my $test (sort keys %{ { %$a, %$b } }) {
  my ($x, $y) = ($a->{$test}, $b->{$test});
  unless ($x && $y) { push @bad, "$test: only in " . ($x ? $A : $B); next }
  my @d;
  for my $k (sort keys %{ { %{ $x->{ran} }, %{ $y->{ran} } } }) {
    my ($m, $n) = map { $_->{ran}{$k} } $x, $y;
    next if $m && $n;
    (my $what = $k) =~ s/^\S+ //;
    push @d, "  " . ($m // $n) . " $what: ran " . ($m ? "alone" : "in the batch") . " only";
  }
  my ($l, $r) = map { $_->{loaded} } $x, $y;
  if (!$l != !$r) {
    push @d, "  no list of the files it loaded in " . ($l ? $B : $A);
  } elsif ($l) {
    # by contents, as for the lines
    my %in  = map { digest($_) => $_ } @$l;
    my %out = map { digest($_) => $_ } @$r;
    push @d, map({ "  loaded $in{$_} alone only" } grep { !$out{$_} } sort keys %in),
             map({ "  loaded $out{$_} in the batch only" } grep { !$in{$_} } sort keys %out);
  }
  if (@d) { push @bad, "$test:", @d } else { $same++ }
}
print "$_\n" for @bad;
my $n = keys %{ { %$a, %$b } };
print @bad ? "DIFFERENT: " : "same: ", "$same of $n tests ran the same code\n";
exit(@bad ? 1 : 0);
