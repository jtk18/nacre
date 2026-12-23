package Nacre::Fixture::Autoload;

use strict;
use warnings;

our $AUTOLOAD;
our @destroyed;

sub new { my ($c, %a) = @_; bless {%a}, $c }

sub AUTOLOAD {
    my $self = shift;
    my $name = $AUTOLOAD;
    $name =~ s/.*:://;
    return if $name eq 'DESTROY';
    die "no method $name" unless ref $self && exists $self->{$name};
    no strict 'refs';
    *{$AUTOLOAD} = sub { $_[0]{$name} };    # install for next time
    unshift @_, $self;
    goto &$AUTOLOAD;
}

sub DESTROY {
    my ($self) = @_;
    push @destroyed, $self->{id} // "?";
}

sub can {
    my ($self, $m) = @_;
    return $self->SUPER::can($m) || (ref $self && exists $self->{$m} ? sub { $_[0]->$m } : undef);
}

sub dispatch {
    my ($self, $how, @args) = @_;
    my %table = (
        upper => sub { uc shift },
        lower => sub { lc shift },
        rev   => sub { scalar reverse shift },
    );
    my $code = $table{$how} or return;
    @_ = @args;
    goto &$code;
}

1;
