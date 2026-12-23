use strict;
use warnings;
use Test::More;
use Nacre::Fixture::Formats;

like Nacre::Fixture::Formats::report(apples => 3, pears => 10), qr/apples\s+3\n/, "format";
is Nacre::Fixture::Formats::heredocs("a"), "indented a\n", "indented heredoc";
is Nacre::Fixture::Formats::data_lines(), 3, "__DATA__";
done_testing;
