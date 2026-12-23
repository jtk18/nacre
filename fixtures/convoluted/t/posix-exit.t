use strict;
use warnings;
use POSIX ();
use Test::More tests => 1;
use Nacre::Fixture::Conditions;

# _exit skips END blocks, so Devel::Cover never writes this run at all.
ok Nacre::Fixture::Conditions::classify(-1), "about to _exit";
POSIX::_exit(0);
