use strict;
use warnings;
use Test::More;
use Nacre::Fixture::Modern;

is Nacre::Fixture::Modern::greet("bob"), "hello, bob", "default arg";
is Nacre::Fixture::Modern::greet("al", "hi", 1, 2), "hi, al (+2)", "slurpy";
is Nacre::Fixture::Modern::counter(), $_, "state $_" for 1 .. 3;
is Nacre::Fixture::Modern::fact(5), 120, "lexical sub + __SUB__";
is Nacre::Fixture::Modern::deref([1, 2]), 2, "postfix array";
is(Nacre::Fixture::Modern::Inner->new->made, "made", "package block");
done_testing;
