use strict;
use warnings;
use Test::More;

BEGIN { plan skip_all => "needs perl 5.38" if $] < 5.038 }
use if $] >= 5.038, "Nacre::Fixture::Perl538";

my $p = Nacre::Fixture::Perl538::Point->new(x => -3, y => undef);
is $p->where, "0,10", "ADJUST and //= field default";
is $p->move(2)->where, "2,11", "||= signature default";
is scalar($p->history), 2, "array field";
is(Nacre::Fixture::Perl538::Point3D->new(x => 1)->where, "1,10,5", "subclass");
is Nacre::Fixture::Perl538::defaults(1, undef, 0), "1 undef false", "defaults";
done_testing;
