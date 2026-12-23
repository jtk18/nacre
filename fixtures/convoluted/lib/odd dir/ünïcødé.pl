# A file with a non-ASCII name.
use strict;
use warnings;
use utf8;

sub unicode_helper {
    my ($s) = @_;
    return length($s) > 3 ? "long-ü" : "short-é";
}

1;
