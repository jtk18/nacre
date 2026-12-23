#!/usr/bin/env perl
# Compare two directories of `cover -report html` pages. Prints one line per
# difference; exits 1 if there are any.
#
#   scripts/same-html.pl DC_DIR NACRE_DIR DC_WORK NACRE_WORK
#
# Ignored: the comment saying what generated a page, the report date, the
# work directories in the database's path, and cover.css (nacre has its own).
use strict;
use warnings;
my ($a, $b, $wa, $wb) = @ARGV;

sub pages {
  my ($dir) = @_;
  opendir my $d, $dir or return {};
  my %p = map { $_ => 1 } grep /\.html$/, readdir $d;
  \%p
}

sub page {
  my ($file, $work) = @_;
  open my $fh, "<", $file or die "$file: $!";
  local $/;
  my $s = <$fh>;
  $s =~ s/<!--.*?-->//s;
  $s =~ s/(Report Date:<.*?colspan="4">)[^<]*/$1/;
  $s =~ s/\Q$work\E\//<W>\//g;
  $s
}

my ($pa, $pb) = (pages($a), pages($b));
my $bad = 0;
for my $f (sort keys %{ { %$pa, %$pb } }) {
  if (!$pa->{$f} || !$pb->{$f}) {
    print "only in ", ($pa->{$f} ? $a : $b), ": $f\n";
    $bad++;
    next;
  }
  my @a = split /\n/, page("$a/$f", $wa), -1;
  my @b = split /\n/, page("$b/$f", $wb), -1;
  my $n = 0;
  $n++ while $n < @a && $n < @b && $a[$n] eq $b[$n];
  next if $n == @a && $n == @b;
  $bad++;
  print "$f:", $n + 1, "\n< ", $a[$n] // "(end)", "\n> ", $b[$n] // "(end)", "\n";
}
print scalar(keys %$pa), " pages, $bad differ\n";
exit($bad ? 1 : 0);
