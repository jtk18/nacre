package Nacre::Fixture::Uncoverable;

# Every documented (and a few undocumented) spellings of Devel::Cover's
# "# uncoverable" comments. nacre must read these exactly as Devel::Cover does.

use strict;
use warnings;

sub same_line {
    my ($x) = @_;
    return "never" if $x eq "impossible"; # uncoverable branch true
    my $y = $x || "default";              # uncoverable condition right
    return $y;
}

sub defensive {
    my ($x) = @_;
    # uncoverable branch true
    if (!defined $x) {
        # uncoverable statement
        die "no x";
    }
    return $x * 2;
}

# uncoverable subroutine
sub never_called {
    return 42;
}

sub counted {
    my ($v) = @_;
    # uncoverable branch false count:2
    # uncoverable branch true count:1 class:ignore_covered_err note:defensive
    my $r = $v ? ($v > 10 ? "big" : "small") : "none";
    return $r;
}

sub ranges {
    my @x = @_;
    # uncoverable statement count:1..2,4
    my $a = 1; my $b = 2; my $c = 3; my $d = 4;
    return $a + $b + $c + $d + @x;
}

sub covered_but_marked {
    return "called"; # uncoverable statement
}

sub odd_types {
    my ($x) = @_;
    return 1 if $x && $x->{y}; # uncoverable condition sideways
    return 2 unless $x;        # uncoverable branch bogus count:9
    return 3;
}

1;
