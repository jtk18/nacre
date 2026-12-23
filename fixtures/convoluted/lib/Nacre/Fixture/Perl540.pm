package Nacre::Fixture::Perl540;

# Syntax new or newly stable in perl 5.40: try/catch, ^^, __CLASS__,
# :reader, foreach over several variables, the builtin functions.
use v5.40;
use experimental qw(class defer);

class Nacre::Fixture::Perl540::Shape {
    field $name :param :reader = "shape";
    field $sides :reader(count_sides) = __CLASS__->default_sides;
    sub default_sides { 0 }
}

class Nacre::Fixture::Perl540::Square :isa(Nacre::Fixture::Perl540::Shape) {
    sub default_sides { 4 }
}

sub attempt ($code) {
    try {
        my $r = $code->();
        return defined $r ? "ok $r" : "ok undef";
    }
    catch ($e) {
        chomp $e;
        return "caught $e" if $e =~ /^boom/;
        return "other $e";
    }
}

sub never_throws ($n) {
    my $r;
    try { $r = $n * 2 }
    catch ($e) { $r = "never: $e" }
    return $r;
}

sub one_of ($x, $y) {
    return "one" if $x ^^ $y;
    return "both or neither";
}

sub pairs (%h) {
    my @out;
    foreach my ($k, $v) (map { $_, $h{$_} } sort keys %h) {
        push @out, $v ? "$k=$v" : $k;
    }
    return join ",", @out;
}

sub cleanup ($log) {
    defer { push @$log, "deferred" if @$log < 5 }
    push @$log, "body";
    return trim("  done  ");
}
