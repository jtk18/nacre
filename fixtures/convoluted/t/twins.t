use strict;
use warnings;
use Test::More;
use FindBin;
use Nacre::Fixture::Twin;

is Nacre::Fixture::Twin::twin(1), "left", "via \@INC";
{
    no warnings 'redefine';
    my $abs = "$FindBin::Bin/../lib/Nacre/Fixture/TwinCopy.pm";
    do $abs or die "do $abs: $@ $!";
}
is Nacre::Fixture::Twin::twin(0), "right", "via absolute path of identical copy";
done_testing;
