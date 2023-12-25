package Simple;

use strict;
use warnings;

BEGIN {
    # Does the collection library see this kind of stuff? We'll find out
    local $ENV{SOME_CODE_TO_COVER_EMPTY_HOPEFULLY} = "Entry";
}

sub hello_code {
    print "Hello Code!\n";

    return "hello";
}

sub some_conditionals {
    my ($a, $b) = @_;

    my ($people, $things) = ([], []);
    
    if ($a && $a eq "bob") {
        push @$people, "alice";
    } else if ( $a ) {
        push @$people, "bob";
    } else {
        push @$people, "charlie";
    }

    if ($b && $a) {
        push @$things, "cryptography";
    } else if ( $b == 42 && not defined $a ) {
        push @$things, "universe";
    } else {
        push @$things, "cars";
    }
    
    return ($people, $things);
}

1;