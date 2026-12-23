use strict;
use warnings;
use Test::More tests => 2;
use Nacre::XSFixture;

is Nacre::XSFixture::describe(4),  "positive";
is Nacre::XSFixture::describe(-4), "negative";

# scripts/xs.sh checks that a failure reaches the exit status
BAIL_OUT("as asked") if $ENV{NACRE_XS_FAIL};
