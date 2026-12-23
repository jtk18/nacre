package Nacre::Fixture::Conditions;

# Every logical operator and branch form Devel::Cover distinguishes, called
# with only some inputs so coverage is deliberately partial.

use strict;
use warnings;

use constant DEBUG => 0;

sub classify {
    my ($n) = @_;
    return "undef" unless defined $n;
    if ($n < 0) {
        return "negative";
    } elsif ($n == 0) {
        return "zero";
    } elsif ($n > 0 && $n < 10) {
        return "small";
    } elsif ($n >= 10 and $n < 100 or $n == 1000) {
        return "medium-ish";
    } else {
        return "large";
    }
}

sub defaults {
    my (%args) = @_;
    my $name  = $args{name}  // "anon";
    my $size  = $args{size}  || 1;
    my $flag  = $args{flag}  && "yes";
    $args{count} ||= 0;
    $args{count} &&= $args{count} + 1;
    $args{tag}   //= "none";
    print STDERR "debug\n" if DEBUG;
    return join ",", $name, $size, ($flag // "no"), $args{count}, $args{tag};
}

sub xor_and_not {
    my ($a, $b) = @_;
    my $x = ($a xor $b) ? "one" : "both-or-neither";
    my $y = !$a ? "not-a" : "a";
    my $z = (not $b) ? "not-b" : "b";
    return "$x/$y/$z";
}

sub ternary_chain {
    my ($v) = @_;
    return $v eq "a" ? 1
         : $v eq "b" ? 2
         : $v eq "c" ? 3
         : $v =~ /^\d+$/ ? $v + 0
         : -1;
}

sub loops {
    my (@items) = @_;
    my $total = 0;
    OUTER: for my $i (@items) {
        next OUTER if $i % 2;
        for my $j (1 .. $i) {
            last OUTER if $j > 50;
            next if $j == 3;
            $total += $j;
        }
    }
    my $k = 0;
    $k++ while $k < 5;
    $k-- until $k <= 2;
    do { $k += 10 } until $k > 30;
    unless ($total) {
        $total = -1;
    } else {
        $total *= 2;
    }
    return ($total, $k);
}

sub short_circuit_effects {
    my ($list) = @_;
    my @seen;
    @$list && push @seen, "nonempty";
    @$list || push @seen, "empty";
    (grep { $_ > 2 } @$list) and push @seen, "has-big";
    my $first = (grep { defined && $_ > 0 } @$list)[0] // "none";
    return (@seen, $first);
}

1;
