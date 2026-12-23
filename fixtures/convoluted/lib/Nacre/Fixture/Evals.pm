package Nacre::Fixture::Evals;

# String evals: with #line directives pointing back into this file, to a
# file that doesn't exist, and plain "(eval N)" code. Devel::Cover can only
# attribute coverage to files it can read and digest.

use strict;
use warnings;

my $generated = 0;

sub make_adder {
    my ($n) = @_;
    $generated++;
    my $code = <<"CODE";
#line 200 "lib/Nacre/Fixture/Evals.pm"
sub {
    my (\$x) = \@_;
    return \$x > 0 ? \$x + $n : \$x - $n;
}
CODE
    my $sub = eval $code or die $@;
    return $sub;
}

sub make_phantom {
    my $code = <<'CODE';
#line 1 "lib/Nacre/Fixture/DoesNotExist.pm"
sub {
    my ($x) = @_;
    if ($x) { return "phantom-true" }
    return "phantom-false";
}
CODE
    return eval $code or die $@;
}

sub anonymous_eval {
    my ($x) = @_;
    my $r = eval q{ $x && $x > 1 ? "big" : "small" };
    die $@ if $@;
    return $r;
}

sub block_eval {
    my ($should_die) = @_;
    my $ok = eval {
        die "asked to die\n" if $should_die;
        1;
    };
    return $ok ? "lived" : "died: $@";
}

sub define_named {
    # Defines a named sub at run time, attributed to this file.
    eval <<'CODE' or die $@;
#line 300 "lib/Nacre/Fixture/Evals.pm"
sub Nacre::Fixture::Evals::late_bound {
    my ($v) = @_;
    return $v // "undef";
}
1;
CODE
    return \&late_bound;
}

sub generated_count { $generated }

1;
