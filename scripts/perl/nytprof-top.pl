#!/usr/bin/env perl
# Top subs by exclusive time from an NYTProf profile.
#   nytprof-top.pl nytprof.out [N]
use strict;
use warnings;
use Devel::NYTProf::Data;
my ($file, $n) = (@ARGV, 30);
my $p = Devel::NYTProf::Data->new({ filename => $file, quiet => 1 });
my @s = sort { $b->excl_time <=> $a->excl_time }
  grep { $_->calls } values %{ $p->subname_subinfo_map };
printf "%-60s %8s %8s %10s\n", "sub", "excl", "incl", "calls";
printf "%-60s %8.3f %8.3f %10d\n", substr($_->subname, 0, 60), $_->excl_time,
  $_->incl_time, $_->calls
  for grep defined, @s[ 0 .. $n - 1 ];
