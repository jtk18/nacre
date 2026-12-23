use strict;
use warnings;
use Test::More;
use Nacre::Fixture::Generated;

my $p = Nacre::Fixture::Generated::Point->new(x => 3, y => 4);
is $p->norm, 5, "norm via generated accessors";
ok $p->has_x, "predicate";
$p->x(6);
is $p->x, 6, "setter";
ok !eval { Nacre::Fixture::Generated::Point->new(x => 1); 1 }, "constructor check fires";
ok( Nacre::Fixture::Generated::Point->new(lenient => 1), "lenient");
done_testing;
