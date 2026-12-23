package Nacre::Fixture::Filtered;

# A source filter rewrites the code Perl compiles, so the statements
# Devel::Cover sees no longer match the text on disk line-for-line.

use strict;
use warnings;
use Nacre::Fixture::Filter::Swap;

sub shout {
    my ($s) = @_;
    return SWAPME($s) if length $s;
    return "";
}

sub quiet {
    my ($s) = @_;
    return lc $s;
}

1;
