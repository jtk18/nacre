package Nacre::Fixture::Formats;

use strict;
use warnings;

our ($name, $qty);

format REPORT =
@<<<<<<<<<< @>>>>
$name,      $qty
.

sub report {
    my (%items) = @_;
    my $out = "";
    open my $fh, ">", \$out or die;
    my $old = select $fh;
    $~ = "REPORT";
    for (sort keys %items) {
        ($name, $qty) = ($_, $items{$_});
        write;
    }
    select $old;
    close $fh;
    return $out;
}

sub heredocs {
    my ($which) = @_;
    my $a = <<~EOT;
        indented $which
        EOT
    my $b = <<'RAW' . <<"COOKED";
raw $which
RAW
cooked $which
COOKED
    return $which eq "a" ? $a : $b;
}

=head1 NAME

Nacre::Fixture::Formats - pod in the middle of code

=cut

sub after_pod { return "after pod" }

sub data_lines {
    my @lines = grep { length } map { chomp; $_ } <DATA>;
    return scalar @lines;
}

1;

__DATA__
line one
line two

line three
