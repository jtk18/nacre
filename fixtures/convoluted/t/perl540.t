use strict;
use warnings;
use Test::More;

BEGIN { plan skip_all => "needs perl 5.40" if $] < 5.040 }
use if $] >= 5.040, "Nacre::Fixture::Perl540";

is(Nacre::Fixture::Perl540::Square->new->count_sides, 4, "__CLASS__");
is(Nacre::Fixture::Perl540::Shape->new(name => "blob")->name, "blob", ":reader");
is Nacre::Fixture::Perl540::attempt(sub { 7 }), "ok 7", "try";
is Nacre::Fixture::Perl540::attempt(sub { die "boom\n" }), "caught boom", "catch";
is Nacre::Fixture::Perl540::never_throws(4), 8, "catch block never entered";
is Nacre::Fixture::Perl540::one_of(1, 0), "one", "^^ true, false";
is Nacre::Fixture::Perl540::one_of(1, 1), "both or neither", "^^ true, true";
is Nacre::Fixture::Perl540::pairs(a => 1, b => 0), "a=1,b", "two variables";
my @log;
is Nacre::Fixture::Perl540::cleanup(\@log), "done", "builtin::trim";
is "@log", "body deferred", "defer";
done_testing;
