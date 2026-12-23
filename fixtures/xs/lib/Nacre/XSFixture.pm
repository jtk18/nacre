package Nacre::XSFixture;
use strict;
use warnings;

our $VERSION = "0.01";

require XSLoader;
XSLoader::load("Nacre::XSFixture", $VERSION);

sub describe {
  my ($n) = @_;
  my $sign = sign($n);
  return "negative" if $sign < 0;
  $sign ? "positive" : "zero"
}

sub never { sum_to(3) }

1;
