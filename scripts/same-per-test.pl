#!/usr/bin/env perl
# Does each test have the same coverage in both databases? For databases of
# `nacre test --per-test-runs`, one without --batch and one with it:
#
#   scripts/same-per-test.pl [--counts] [--union] [--ignore RE] alone batched
#
# Compares, for each test, the files it has coverage for, the files it
# loaded, and which statements, branches, conditions, subs and pod of them it
# covered (with --counts, how often too). With --union, all tests together.
# By line, as each database has numbers of its own. --ignore leaves out files,
# or what is printed for a difference; by default the test files, as a batch
# does not measure their top level. Prints what differs; exit status 1 if
# anything does.
use strict;
use warnings;
use Getopt::Long;
use JSON::PP;

my $known = GetOptions("counts" => \my $Counts, "union" => \my $Union, "ignore=s" => \(my $Ignore = "^t/"));
die "usage: $0 [--counts] [--union] [--ignore RE] alone batched\n" unless $known && @ARGV == 2;
sub slurp { local (@ARGV, $/) = $_[0]; decode_json(scalar <>) }

# test => { "what" => 1 }
sub tests {
  my ($db) = @_;
  my (%st, %tests);
  for my $f (grep !/\.lock\z/, glob "$db/runs/*/cover.*") {
    for my $r (values %{ slurp($f)->{runs} }) {
      my $t = $tests{ $r->{run} } ||= {};
      $t->{"runs"}++;
      $t->{"loaded $_"} = 1 for grep $_ !~ $Ignore, @{ $r->{loaded} || ["no list of files"] };
      for my $file (grep $_ !~ $Ignore, keys %{ $r->{count} }) {
        $t->{"measured $file"} = 1;
        my $st = $st{ $r->{digests}{$file} } ||= slurp("$db/structure/$r->{digests}{$file}");
        add_counts($t, $file, $_, $st->{$_}, $r->{count}{$file}{$_} || [])
          for qw( statement branch condition subroutine pod );
      }
    }
  }
  \%tests
}

# To $t, what a run counted of a criterion $c, whose items the structure has
sub add_counts {
  my ($t, $file, $c, $items, $n) = @_;
  for my $i (0 .. $#$n) {
    my $line = $items->[$i];
    # an entry for each copy of a closure that there was at the end
    my $copies = $c eq "subroutine" && ($line->[1] // "") eq "__ANON__";
    $line = $line->[0] if ref $line;
    my @got = ref $n->[$i] ? @{ $n->[$i] } : $n->[$i];
    for my $j (grep $got[$_], 0 .. $#got) {
      $t->{"$file:$line $c" . (@got > 1 ? " $j" : "")} += $Counts ? $got[$j] : 1;
      $t->{"$file:$line $c"} = 1 if $copies;
    }
  }
}

# All tests' as if they were one's, to see whether anything got lost in
# telling a batch's tests apart: the first database is then `--batch`'s.
sub union {
  my ($tests) = @_;
  my %all;
  for my $t (values %$tests) { @all{ grep !/^(?:loaded|runs)/, keys %$t } = (1) x keys %$t }
  { "all tests" => \%all }
}

my ($x, $y) = map tests($_), @ARGV;
($x, $y) = map union($_), $x, $y if $Union;
%$x or die "no tests in $ARGV[0]\n";
my ($same, $bad) = (0, 0);
for my $t (sort keys %{ { %$x, %$y } }) {
  my ($p, $q) = map $_->{$t} || {}, $x, $y;
  my @diff = grep $_ !~ $Ignore && ($p->{$_} // 0) != ($q->{$_} // 0), sort keys %{ { %$p, %$q } };
  @diff ? $bad++ : $same++;
  next unless @diff;
  print "$t: ", scalar @diff, " of ", scalar keys %$p, " differ\n";
  print "  $_: ", $p->{$_} // 0, " alone, ", $q->{$_} // 0, " batched\n" for splice @diff, 0, 8;
}
print $bad ? "DIFFERENT in $bad of " . ($bad + $same) . " tests\n" : "same in all $same tests\n";
exit !!$bad;
