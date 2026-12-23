package Nacre::Fixture::Filter::Swap;

use strict;
use warnings;
use Filter::Simple;

FILTER_ONLY code => sub { s/\bSWAPME\(/uc(/g };

1;
