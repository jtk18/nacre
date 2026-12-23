use strict;
use warnings;
use Test::More;
use Nacre::Fixture::Conditions;

my $C = "Nacre::Fixture::Conditions";
is $C->can("classify")->($_->[0]), $_->[1], "classify $_->[1]"
    for [undef, "undef"], [-3, "negative"], [5, "small"], [50, "medium-ish"];
is Nacre::Fixture::Conditions::defaults(name => "x", count => 2),
   "x,1,no,3,none", "defaults";
is Nacre::Fixture::Conditions::defaults(), "anon,1,no,0,none", "all defaults";
is Nacre::Fixture::Conditions::xor_and_not(1, 0), "one/a/not-b", "xor";
is Nacre::Fixture::Conditions::ternary_chain($_->[0]), $_->[1], "ternary $_->[0]"
    for ["a", 1], ["c", 3], ["42", 42];
is_deeply [Nacre::Fixture::Conditions::loops(2, 3, 4)], [20, 32], "loops";
is_deeply [Nacre::Fixture::Conditions::short_circuit_effects([1, 3])],
          ["nonempty", "has-big", 1], "short circuit";
done_testing;
