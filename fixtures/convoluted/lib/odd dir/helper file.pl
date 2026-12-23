# A file with a space in its path, loaded with do().
use strict;
use warnings;

sub odd_helper {
    my ($x) = @_;
    return $x > 1 ? "many" : "few";
}

1;
