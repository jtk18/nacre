use strict;
use warnings;
use Test::More;
use Nacre::Fixture::Autoload;

{
    my $o = Nacre::Fixture::Autoload->new(id => 1, colour => "red");
    is $o->colour, "red", "autoloaded";
    is $o->colour, "red", "installed";
    ok $o->can("colour"), "can";
    ok !$o->can("nope"), "can't";
    is $o->dispatch(upper => "abc"), "ABC", "goto dispatch";
    is $o->dispatch("missing"), undef, "no dispatch";
}
is_deeply \@Nacre::Fixture::Autoload::destroyed, [1], "DESTROY ran";
done_testing;
