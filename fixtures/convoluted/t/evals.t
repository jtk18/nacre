use strict;
use warnings;
use Test::More;
use Nacre::Fixture::Evals;

my $add5 = Nacre::Fixture::Evals::make_adder(5);
is $add5->(1), 6, "generated adder";
my $add7 = Nacre::Fixture::Evals::make_adder(7);
is $add7->(-1), -8, "second generated adder, other branch";
is Nacre::Fixture::Evals::make_phantom()->(1), "phantom-true", "phantom file";
is Nacre::Fixture::Evals::anonymous_eval(3), "big", "string eval";
is Nacre::Fixture::Evals::block_eval(0), "lived", "block eval";
like Nacre::Fixture::Evals::block_eval(1), qr/died/, "block eval dies";
is Nacre::Fixture::Evals::define_named()->(), "undef", "late bound";
is Nacre::Fixture::Evals::generated_count(), 2, "count";
done_testing;
