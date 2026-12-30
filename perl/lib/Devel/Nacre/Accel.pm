package Devel::Nacre::Accel;

# Make Devel::Cover's end-of-process work faster without changing what it
# writes. Load it after Devel::Cover:
#
#   perl -MDevel::Cover=-db,cover_db -MDevel::Nacre::Accel t/foo.t
#   HARNESS_PERL_SWITCHES="-MDevel::Cover -MDevel::Nacre::Accel" prove ...
#
# At exit every covered process deparses each sub it loaded (that is how
# Devel::Cover finds statements, branches and conditions), and most of
# that time goes to B::Deparse::populate_curcvlex: for every sub it walks
# the pads of the whole CvOUTSIDE chain, typically a file-level CV with
# thousands of unnamed op-target slots, through several XS calls per slot.
# Each CV's contribution is the same every time, so we compute it once per
# CV and rebuild the identical lookup table from those pieces.
#
# The patch is only active while Devel::Cover::_report runs, when the CVs
# being walked are kept alive by Devel::Cover, and only for the B::Deparse
# versions it has been checked against. Set NACRE_ACCEL=0 to disable.

# Never report on this file itself (it may live in a directory Devel::Cover
# doesn't know is a library). %Devel::Cover::Files caches per file whether
# to collect, under both the name as compiled and the normalised (absolute)
# name; Devel::Cover's import has already run when we load.
use strict;
use warnings;

BEGIN {
  require Cwd;
  no warnings "once";
  $Devel::Cover::Files{$_} = 0 for grep defined, __FILE__, Cwd::abs_path(__FILE__);
}

our $VERSION = "0.01";

use B qw( class SVf_FAKE SVpad_OUR );

# B::Deparse versions whose populate_curcvlex this reproduces (add others
# only after checking their source).
my %Known_deparse = map { $_ => 1 } qw( 1.57 );

our %Stats;
my %Pad_entries;  # address of CV => [ [ key, [ st, en, padname ] ], ... ]

sub pad_entries {
  my ($cv) = @_;
  my @e;
  my $padlist = $cv->PADLIST;
  return \@e if class($padlist) eq "SPECIAL";  # an undef CV in the chain
  my @padlist = $padlist->ARRAY;
  my @ns      = $padlist[0]->ARRAY;
  for (my $i = 0; $i < @ns; ++$i) {
    next if class($ns[$i]) eq "SPECIAL";
    next if class($ns[$i]) eq "PV";  # probably that pesky lexical @_
    my $name = $ns[$i]->PVX;
    next unless defined $name;
    my $flags = $ns[$i]->FLAGS;
    my ($seq_st, $seq_en)
      = ($flags & SVf_FAKE)
      ? (0, 999999)
      : ($ns[$i]->COP_SEQ_RANGE_LOW, $ns[$i]->COP_SEQ_RANGE_HIGH);
    push @e, [ ($flags & SVpad_OUR ? "o" : "m") . $name,
      [ $seq_st, $seq_en, $ns[$i] ] ];
  }
  \@e
}

# Same result as B::Deparse::populate_curcvlex, entry for entry.
sub populate_curcvlex {
  my $self = shift;
  for (my $cv = $self->{curcv}; class($cv) eq "CV"; $cv = $cv->OUTSIDE) {
    my $entries = $Pad_entries{$$cv} ||= do { $Stats{pads}++; pad_entries($cv) };
    push @{ $self->{curcvlex}{ $_->[0] } }, $_->[1] for @$entries;
  }
  $Stats{populate}++;
}

sub install {
  return if defined $ENV{NACRE_ACCEL} && !$ENV{NACRE_ACCEL};
  return unless $INC{"Devel/Cover.pm"} && defined &Devel::Cover::_report;
  require B::Deparse;
  return unless $Known_deparse{$B::Deparse::VERSION};
  no warnings "redefine";
  my $report = \&Devel::Cover::_report;
  *Devel::Cover::_report = sub {
    %Pad_entries = ();
    local *B::Deparse::populate_curcvlex = \&populate_curcvlex;
    my @r = $report->(@_);
    %Pad_entries = ();
    @r
  };
}

install();

1
