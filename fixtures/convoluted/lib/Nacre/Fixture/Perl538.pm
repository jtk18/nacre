package Nacre::Fixture::Perl538;

# Syntax new in perl 5.38. t/perl538.t skips itself on older perls.
# No true value at the end: `use v5.38` turns on module_true.
use v5.38;
use experimental qw(class);

class Nacre::Fixture::Perl538::Point {
    field $x :param = 0;
    field $y :param //= 10;
    field @history;

    ADJUST {
        $x = 0 if $x < 0;
        push @history, "made" if $y || $x;
    }

    method where { return "$x,$y" }

    method move ($dx, $dy ||= 1) {
        $x += $dx;
        $y += $dy unless $dy > 100;
        push @history, "moved";
        return $self;
    }

    method history { return wantarray ? @history : scalar @history }

    method unused { return $x && $y ? "both" : "not both" }
}

class Nacre::Fixture::Perl538::Point3D :isa(Nacre::Fixture::Perl538::Point) {
    field $z :param = 5;
    method where { return $self->SUPER::where() . ",$z" }
}

sub defaults ($a, $b //= "undef", $c ||= "false") {
    return "$a $b $c";
}
