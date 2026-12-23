use strict;
use warnings;
use Test::More;

BEGIN { plan skip_all => "needs perl 5.42" if $] < 5.042 }
use if $] >= 5.042, "Nacre::Fixture::Perl542";

my $a = Nacre::Fixture::Perl542::Account->new(balance => 50);
is $a->withdraw(20), 30, "lexical method";
is $a->withdraw(40), "refused", "refused";
is $a->set_balance(7)->balance, 7, ":writer";
is Nacre::Fixture::Perl542::check(1, 3), "all odd", "all";
is Nacre::Fixture::Perl542::check(2, 50), "some big", "any";
is Nacre::Fixture::Perl542::toggle(1, 0), "on", "^^=";
is Nacre::Fixture::Perl542::prefix("abc", 2), "a", "substr from 0";
done_testing;
