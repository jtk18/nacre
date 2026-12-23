use strict;
use warnings;
use Test::More;
use Nacre::Fixture::Forky;

is Nacre::Fixture::Forky::fork_and_wait("soft"), 0, "child exited";
is Nacre::Fixture::Forky::fork_and_wait("hard"), 0, "child _exit'd";
is Nacre::Fixture::Forky::parent_only(), "parent", "parent";
done_testing;
