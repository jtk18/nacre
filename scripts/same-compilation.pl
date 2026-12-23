#!/usr/bin/env perl
# Compare what `-report compilation` prints.
#
#   scripts/same-compilation.pl DC NACRE
#
# `cover` lists statements, subroutines and pod in random order, so those are
# compared sorted. Conditions come in a fixed order, but `cover` leaves out
# the line number of all but the first of a type on a line; where it has one,
# nacre's must be the same.
use strict;
use warnings;

sub report {
  my ($file) = @_;
  open my $fh, "<", $file or die "$file: $!\n";
  my (@conditions, @rest);
  push @{ /^Uncovered condition / ? \@conditions : \@rest }, $_ while <$fh>;
  ([sort @rest], \@conditions)
}

my ($ra, $ca) = report($ARGV[0]);
my ($rb, $cb) = report($ARGV[1]);
my $bad = 0;

sub differ {
  my ($x, $y) = @_;
  print "< ", $x // "(end)\n", "> ", $y // "(end)\n" if $bad++ < 5;
}

for my $n (0 .. (@$ra > @$rb ? $#$ra : $#$rb)) {
  my ($x, $y) = ($ra->[$n], $rb->[$n]);
  differ($x, $y) unless defined $x && defined $y && $x eq $y;
}
for my $n (0 .. (@$ca > @$cb ? $#$ca : $#$cb)) {
  my ($x, $y) = ($ca->[$n], $cb->[$n]);
  my $z = $y;
  $z =~ s/ line \d+: / line : / if defined $x && defined $y && $x =~ / line : /;
  differ($x, $y) unless defined $x && defined $y && $x eq $z;
}
exit($bad ? 1 : 0);
