use strict;
use warnings;
use Test::More;
use Nacre::Fixture::Overloaded;

my $m = Nacre::Fixture::Overloaded->new(150);
is "$m", "Money(150)", "stringify";
is "" . ($m + 50), "Money(200)", "add";
ok $m > 100, "compare";
ok !Nacre::Fixture::Overloaded->new(0), "bool";
tie my %h, "Nacre::Fixture::Overloaded::Counter";
@h{qw(b a c)} = (2, 1, 3);
is join(",", map "$_=$h{$_}", keys %h), "a=1,b=2,c=3", "tied iteration";
done_testing;
