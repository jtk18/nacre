package Nacre::Fixture::Recursion;

use strict;
use warnings;

sub is_even { my ($n) = @_; return $n == 0 ? 1 : is_odd($n - 1) }
sub is_odd  { my ($n) = @_; return $n == 0 ? 0 : is_even($n - 1) }

sub by_length_then_alpha { length($a) <=> length($b) or $a cmp $b }

sub sorted { return sort by_length_then_alpha @_ }

our $depth = 0;
sub nested_local {
    my ($n) = @_;
    local $depth = $depth + 1;
    return $n <= 0 ? $depth : nested_local($n - 1);
}

sub context {
    return wantarray ? "list" : defined(wantarray) ? "scalar" : do { our $void = 1; "void" };
}

sub make_counters {
    my @subs;
    for my $i (1 .. 3) {
        my $count = $i * 10;
        push @subs, sub { return $count++ };
    }
    return @subs;
}

1;
