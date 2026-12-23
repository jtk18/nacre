#!/usr/bin/env perl
# Run `cover` for its vim and nvim reports, which Devel::Cover 1.52 can't
# write by itself: Template 3 calls its template provider's fetch() with one
# more argument than it accepts, and it dies. Other versions run as they are.
#
#   scripts/cover-editor.pl COVER ARGS...
use strict;
use warnings;

if (eval { require Devel::Cover::Base::Editor }) {
  my $class = "Devel::Cover::Base::Editor::Template::Provider";
  my $fetch = $class->can("fetch");
  no strict "refs";
  no warnings "redefine";
  *{"${class}::fetch"} = sub { $fetch->(@_[0, 1]) };
}
$0 = shift;
do $0;
die $@ if $@;
