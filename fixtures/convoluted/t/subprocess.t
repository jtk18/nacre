use strict;
use warnings;
use Test::More;

# A child perl only gets coverage if the test passes the switches along,
# as many dists do with $ENV{HARNESS_PERL_SWITCHES}.
my @sw = split ' ', ($ENV{HARNESS_PERL_SWITCHES} // "");
my $out = `$^X @sw -Ilib -MNacre::Fixture::Recursion -e "print Nacre::Fixture::Recursion::is_even(4)"`;
is $out, 1, "subprocess ran";
done_testing;
