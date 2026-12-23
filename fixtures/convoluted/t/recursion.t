use strict;
use warnings;
use Test::More;
use Nacre::Fixture::Recursion;

ok Nacre::Fixture::Recursion::is_even(10), "mutual recursion";
is_deeply [Nacre::Fixture::Recursion::sorted(qw(ccc a bb aa))], [qw(a aa bb ccc)], "sort sub";
is Nacre::Fixture::Recursion::nested_local(3), 4, "local";
my @c = Nacre::Fixture::Recursion::context();
is $c[0], "list", "wantarray";
my @subs = Nacre::Fixture::Recursion::make_counters();
is $subs[1]->(), 20, "closure";
done_testing;
