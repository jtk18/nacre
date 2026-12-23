package Nacre::Fixture::Perl542;

# Syntax new in perl 5.42: any/all, `my method` with ->&, :writer, ^^=.
use v5.42;
use experimental qw(class keyword_any keyword_all);

class Nacre::Fixture::Perl542::Account {
    field $balance :param :reader :writer = 0;

    my method fee ($amount) {
        return $amount > 100 ? 5 : 0;
    }

    method withdraw ($amount) {
        my $total = $amount + $self->&fee($amount);
        return "refused" if $total > $balance || $total <= 0;
        $balance -= $total;
        return $balance;
    }
}

sub check (@n) {
    return "empty" unless @n;
    return "all odd" if all { $_ % 2 } @n;
    return "some big" if any { $_ > 10 && $_ < 100 } @n;
    return "neither";
}

sub toggle ($on, $flip) {
    $on ^^= $flip;
    return $on ? "on" : "off";
}

# substr($x, 0, N) compiles to a new op, OP_SUBSTR_LEFT
sub prefix ($s, $n) {
    return substr($s, 0, $n) eq "ab" ? substr($s, 0, 1) : $s;
}
