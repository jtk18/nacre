use strict;
use warnings;
use Test::More;
use FindBin;

chdir "$FindBin::Bin" or die;
require "../lib/Nacre/Fixture/Chdir.pm";
is Nacre::Fixture::Chdir::where(), "chdir'd", "loaded relative to t/";
done_testing;
