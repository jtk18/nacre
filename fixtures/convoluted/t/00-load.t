use strict;
use warnings;
use Test::More;

for my $m (qw(Conditions Evals Generated Autoload Forky Modern Filtered
              Overloaded Formats Recursion Twin Uncoverable)) {
    use_ok("Nacre::Fixture::$m");
}
done_testing;
