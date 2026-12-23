use strict;
use warnings;
use Test::More;
use Nacre::Fixture::Uncoverable;

my $U = "Nacre::Fixture::Uncoverable";
is $U->can("same_line")->("x"), "x", "same line";
is $U->can("defensive")->(2), 4, "defensive";
is $U->can("counted")->(20), "big", "counted";
is $U->can("ranges")->(1), 11, "ranges";
is $U->can("covered_but_marked")->(), "called", "covered but uncoverable";
is $U->can("odd_types")->(undef), 2, "odd types";
done_testing;
