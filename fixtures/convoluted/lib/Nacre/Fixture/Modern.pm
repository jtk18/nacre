package Nacre::Fixture::Modern;

use strict;
use warnings;
use feature qw(signatures state current_sub postderef say);
no warnings qw(experimental::signatures);

sub greet ($name, $greeting = "hello", @rest) {
    return "$greeting, $name" . (@rest ? " (+" . scalar(@rest) . ")" : "");
}

sub counter {
    state $n = 0;
    return ++$n;
}

sub fact ($n) {
    my sub helper ($k, $acc) {
        return $acc if $k <= 1;
        return __SUB__->($k - 1, $acc * $k);
    }
    return helper($n, 1);
}

sub deref ($ref) {
    return ref $ref eq 'ARRAY' ? scalar $ref->@*
         : ref $ref eq 'HASH'  ? join(",", sort keys $ref->%*)
         : "scalar";
}

package Nacre::Fixture::Modern::Inner {
    sub new ($class) { bless { made => 1 }, $class }
    sub made ($self) { $self->{made} ? "made" : "unmade" }
}

package Nacre::Fixture::Modern::Unused {
    sub never ($x) { return $x * 2 }
}

1;
