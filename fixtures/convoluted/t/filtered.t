use strict;
use warnings;
use Test::More;
use Nacre::Fixture::Filtered;

is Nacre::Fixture::Filtered::shout("hey"), "HEY", "filtered code ran";
done_testing;
