#!/usr/bin/env perl
# Canonicalise `cover` / `nacre cover` stdout where Devel::Cover's own order
# is random: runs with identical start times (forked children) in the text
# report's run list, and several "Deleting old coverage" messages for one
# run (hash order). Everything else is left alone.
use strict;
use warnings;

local $/;
my $s = <>;
$s =~ s{((?:^Devel::Cover: Deleting old coverage for changed file .*\n)+)}
       {join "", sort split /^/m, $1}gme;
$s =~ s{((?:^Run:  .*\n^Perl version: .*\n^OS: .*\n^Start: .*\n^Finish: .*\n\n)+)}
       {my $b = $1; join "", sort $b =~ /(^Run:.*?\n\n)/msg}gme;
print $s;
