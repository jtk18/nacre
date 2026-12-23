package Nacre::Fixture::Generated;

# Accessor generation in the style of Moo/Sub::Quote and Class::Accessor:
# closures installed into the symbol table, and string-eval'd constructors.

use strict;
use warnings;

sub import {
    my ($class, @fields) = @_;
    my $target = caller;
    no strict 'refs';
    for my $f (@fields) {
        *{"${target}::$f"} = sub {
            my $self = shift;
            $self->{$f} = shift if @_;
            return $self->{$f};
        };
        *{"${target}::has_$f"} = sub { exists $_[0]{$f} };
    }
    my $checks = join "\n", map {
        qq{    die "missing $_" unless exists \$args{$_} || \$lenient;}
    } @fields;
    my $src = <<"CODE";
package $target;
sub new {
    my (\$class, \%args) = \@_;
    my \$lenient = delete \$args{lenient};
$checks
    return bless {\%args}, ref(\$class) || \$class;
}
1;
CODE
    eval $src or die $@;
}

package Nacre::Fixture::Generated::Point;
BEGIN { Nacre::Fixture::Generated->import(qw(x y)) }

sub norm {
    my ($self) = @_;
    return sqrt($self->x ** 2 + $self->y ** 2);
}

1;
