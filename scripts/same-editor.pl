#!/usr/bin/env perl
# Compare two coverage.vim or coverage.lua files, as `-report vim` and
# `-report nvim` write them.
#
#   scripts/same-editor.pl DC NACRE
#
# Ignored: the comment saying what wrote the file; the order of the runs
# listed, random in `cover`'s when they started together; that of the criteria,
# which is that of a Perl hash in `cover`'s; and its "total" criterion, which
# never has any lines. So are spaces at the ends of lines, where versions of
# Devel::Cover differ.
use strict;
use warnings;

sub script {
  my ($file) = @_;
  open my $fh, "<", $file or die "$file: $!\n";
  local $/;
  my $s = <$fh>;
  $s =~ s/\A(?:(?:"|--) .*\n)+// or die "$file: no heading\n";
  $s =~ s{\A\n((?:\n(?:"|--) Run: .*\n(?:(?:"|--) .*\n)+\n)+)}
         {join "", sort split /(?<=\n\n)(?=\n)/, $1}e
    or die "$file: no runs\n";
  $s =~ s/ +$//mg;
  # the list of criteria, on one line after "types ="
  $s =~ s{^((?:let s:|local )types = [\[\{])( ".*",)}
         {$1 . join ",", sort grep !/"total/, split /,/, $2}me
    or die "$file: no criteria\n";
  # each file's lines for each criterion
  my @out;
  my @crit;
  for my $l (split /\n/, $s, -1) {
    if ($l =~ /^(?:\\         '\w+': \[.*\],|      \w+ = \{[ \d,]*\},)$/) {
      push @crit, $l unless $l =~ /^\W+total(?:_error)?\b/;
      next;
    }
    push @out, sort splice @crit;
    push @out, $l;
  }
  @out
}

my @a = script($ARGV[0]);
my @b = script($ARGV[1]);
my $n = 0;
$n++ while $n < @a && $n < @b && $a[$n] eq $b[$n];
exit 0 if $n == @a && $n == @b;
print "line ", $n + 1, " (normalised)\n< ", $a[$n] // "(end)", "\n> ", $b[$n] // "(end)", "\n";
exit 1;
