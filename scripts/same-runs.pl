#!/usr/bin/env perl
# Are the runs of two databases the same in all that Devel::Cover writes?
#
#   scripts/same-runs.pl alone_db batch_db
#
# For small suites whose files get the same numbers in both. Compares each
# test's run: which files it has a digest for, the counts and their packed
# form (vec) of every criterion, and the structure's text (how B::Deparse wrote
# a condition). Of times, only that they are there. Prints what differs; exit
# status 1 if anything does.
use strict;
use warnings;
use JSON::PP;

my $json = JSON::PP->new->canonical->allow_nonref;
die "usage: $0 alone_db batch_db\n" unless @ARGV == 2;

sub slurp { local (@ARGV, $/) = $_[0]; decode_json(scalar <>) }

# "test: what" => its value
sub facts {
  my ($db) = @_;
  my %facts;
  for my $f (glob "$db/runs/*/cover.14") {
    for my $r (values %{ slurp($f)->{runs} }) {
      my $t = $r->{run};
      $facts{"$t: runs"}++;
      $facts{"$t: starts, then finishes"} = $r->{start} && $r->{finish} && $r->{start} <= $r->{finish} ? 1 : 0;
      # (a batch does not measure the top level of a test)
      my @files = grep { $_ ne $t } keys %{ $r->{count} };
      $facts{"$t: digests"} = join " ", sort grep { $_ ne $t } keys %{ $r->{digests} };
      for my $file (@files) {
        my $count = $r->{count}{$file};
        $facts{"$t: $file timed"} = $count->{time} ? 1 : 0;
        $facts{"$t: $file count $_"} = $json->encode($count->{$_}) for grep { $_ ne "time" } keys %$count;
        $facts{"$t: $file vec $_"} = $json->encode($r->{vec}{$file}{$_}) for keys %{ $r->{vec}{$file} || {} };
        my $st = slurp("$db/structure/$r->{digests}{$file}");
        $facts{"$file: $_"} = $json->encode($st->{$_}) for grep { ref $st->{$_} } keys %$st;
      }
    }
  }
  \%facts
}

my ($alone, $batch) = map { facts($_) } @ARGV;
my $bad = 0;
for my $k (sort keys %{ { %$alone, %$batch } }) {
  my ($x, $y) = map { $_->{$k} // "none" } $alone, $batch;
  next if $x eq $y;
  $bad++;
  print "$k\n  alone:   $x\n  batched: $y\n";
}
print $bad ? "DIFFERENT\n" : "same: " . keys(%$alone) . " facts\n";
exit($bad ? 1 : 0);
