package Nacre::Fixture::Twin;

# Loaded once through @INC and once by absolute path from another test, and
# an identical copy lives at lib/Nacre/Fixture/TwinCopy.pm. Devel::Cover
# keys structure by content digest, so all of these are one "file".

use strict;
use warnings;

sub twin {
    my ($x) = @_;
    return $x ? "left" : "right";
}

1;
