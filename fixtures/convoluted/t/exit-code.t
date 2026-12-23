use strict;
use warnings;
use Test::More tests => 1;
use Nacre::Fixture::Recursion;

ok Nacre::Fixture::Recursion::is_odd(1), "then exit 3";
exit 3;
