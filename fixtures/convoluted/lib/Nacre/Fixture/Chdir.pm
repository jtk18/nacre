package Nacre::Fixture::Chdir;

# Loaded after the test chdir()s, via a relative path, so the file name
# Devel::Cover records is relative to a different directory than the one
# `cover` runs from.

use strict;
use warnings;

sub where { return "chdir'd" }

1;
