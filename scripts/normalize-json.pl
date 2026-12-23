#!/usr/bin/env perl
# Re-encode a cover.json with runs that share a start time put in a fixed
# order. Devel::Cover orders such runs (e.g. forked children) by Perl's
# randomised hash order, so its own output varies from run to run.
use strict;
use warnings;
use JSON::PP ();

my $json = JSON::PP->new->utf8->ascii->canonical->pretty;
local $/;
open my $fh, "<", $ARGV[0] or die "$ARGV[0]: $!";
my $d = $json->decode(<$fh>);
$d->{runs} = [
  map $_->[1],
  sort { $a->[1]{start} <=> $b->[1]{start} or $a->[0] cmp $b->[0] }
  map [ $json->encode($_), $_ ], @{ $d->{runs} }
];
print $json->encode($d);
