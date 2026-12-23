use strict;
use warnings;
use Test::More;

do "./lib/odd dir/helper file.pl" or die "helper: $@ $!";
is odd_helper(5), "many", "space in path";
do "./lib/odd dir/ünïcødé.pl" or die "unicode: $@ $!";
ok unicode_helper("abcd"), "non-ascii path";
do "./lib/odd dir/recursion copy.pl" or die "copy: $@ $!";
ok Nacre::Fixture::Recursion::is_odd(3), "identical content, third path";
done_testing;
