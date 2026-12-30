#!/usr/bin/env perl
# Compare two JSON Devel::Cover databases that `-write` wrote: cover.14 and
# every structure must decode to the same data (keys come in random order,
# and Perl writes a number it has used as text as a string).
#
#   scripts/same-written-db.pl A B [FROM]
#
# A is what `cover` wrote. With only one database to read, it looks for the
# structures in the database it is writing, and leaves them all out; then
# B's must equal those of FROM, the database that was read.
use strict;
use warnings;
use JSON::PP ();

my ($x, $y, $from) = @ARGV;
my $json = JSON::PP->new->utf8->canonical->pretty;

sub names {
  my ($db) = @_;
  my @none = "cover.14";
  opendir my $d, "$db/structure" or return @none;
  (@none, map "structure/$_", sort grep !/^\./, readdir $d)
}

sub text {
  my ($file) = @_;
  open my $fh, "<", $file or return undef;  ## no critic (ProhibitExplicitReturnUndef) - one for each in a map
  local $/;
  my $d = $json->decode(<$fh>);
  # merging creates this in runs that loaded no covered file
  $_->{digests} ||= {} for grep { $_ } values %{ $d->{runs} || {} };
  $json->encode(strings($d))
}

sub strings {
  my ($v) = @_;
  ref $v eq "HASH"    ? { map { $_ => strings($v->{$_}) } keys %$v }
    : ref $v eq "ARRAY" ? [ map strings($_), @$v ]
    : defined $v        ? "$v"
    :                     undef
}

my @written = names($x);
my $lost = $from && @written == 1;

my %names = map { $_ => 1 } names($x), names($y);
my $differ = 0;
for my $n (sort keys %names) {
  my ($p, $q) = map text("$_/$n"), $lost && $n ne "cover.14" ? $from : $x, $y;
  next if defined $p && defined $q && $p eq $q;
  $differ++;
  print defined $p ? defined $q ? "differs" : "only in $x" : "only in $y", ": $n\n";
}
printf "%d files, %d differ\n", scalar keys %names, $differ;
exit($differ ? 1 : 0);
