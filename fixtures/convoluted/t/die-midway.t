use strict;
use warnings;
use Test::More;
use Nacre::Fixture::Conditions;

ok Nacre::Fixture::Conditions::classify(1000), "before death";
die "this test dies on purpose\n";
