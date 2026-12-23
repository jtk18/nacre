package Nacre::Fixture::Overloaded;

use strict;
use warnings;

use overload
    '""'   => sub { "Money(" . $_[0]->{cents} . ")" },
    '+'    => \&add,
    '<=>'  => sub { my ($a, $b, $swap) = @_; my $r = $a->{cents} <=> (ref $b ? $b->{cents} : $b); $swap ? -$r : $r },
    'bool' => sub { $_[0]->{cents} != 0 },
    fallback => 1;

sub new { my ($c, $cents) = @_; bless { cents => $cents }, $c }

sub add {
    my ($a, $b) = @_;
    return __PACKAGE__->new($a->{cents} + (ref $b ? $b->{cents} : $b));
}

package Nacre::Fixture::Overloaded::Counter;

sub TIEHASH  { bless { data => {}, reads => 0 }, shift }
sub FETCH    { my ($s, $k) = @_; $s->{reads}++; $s->{data}{$k} }
sub STORE    { my ($s, $k, $v) = @_; $s->{data}{$k} = $v }
sub EXISTS   { exists $_[0]{data}{$_[1]} }
sub DELETE   { delete $_[0]{data}{$_[1]} }
sub CLEAR    { %{ $_[0]{data} } = () }
sub FIRSTKEY { my @k = sort keys %{ $_[0]{data} }; $k[0] }
sub NEXTKEY  {
    my ($s, $last) = @_;
    my @k = sort keys %{ $s->{data} };
    for my $i (0 .. $#k) { return $k[$i + 1] if $k[$i] eq $last }
    return;
}

1;
