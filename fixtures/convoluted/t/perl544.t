use strict;
use warnings;
use Test::More;

BEGIN { plan skip_all => "needs perl 5.44" if $] < 5.044 }
use if $] >= 5.044, "Nacre::Fixture::Perl544";

is Nacre::Fixture::Perl544::box("a", width => 3), "a 9", "named parameter default";
is Nacre::Fixture::Perl544::box("b", height => 2, width => 3), "b 6", "any order";
is Nacre::Fixture::Perl544::totals(x => [1, 2], y => []), "x=3,y=none", "\\\@items";
is Nacre::Fixture::Perl544::is_hex("beef"), 1, "/xx class over lines";
is Nacre::Fixture::Perl544::lookup(42), "answer", "numeric constant key";
done_testing;
