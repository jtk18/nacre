package Devel::Nacre::StableOrder;
# Makes Devel::Cover's database reproducible, so that two collectors (or
# Devel::Cover with and without an add-on) can be compared run for run.
# Used by Devel::Nacre::ForkCheck; not needed for normal runs.
#
# Devel::Cover walks loaded subs sorted by (start line, name). Subs that tie,
# such as the anonymous subs in
#   use overload bool => sub {1}, '""' => sub { ${$_[0]} };
# come out in the order of a hash keyed by B object addresses, which change
# from run to run. Structure indices are assigned in walk order, so even two
# plain runs of the same test can number those statements differently.
#
# The order matters twice: it numbers the entries, and get_cover merges
# consecutive anonymous subs from the same file and line into one subroutine
# entry. The tie is on (line, name) across all files, so Mojo/File.pm's three
# line-3 overload subs merge into one entry or stay three depending on whether
# Mojo/ByteStream.pm's line-3 subs land between them.
#
# Load after Devel::Cover in BOTH runs being compared
# (-MDevel::Cover=... -MDevel::Nacre::StableOrder). Ties are then broken by file,
# then by the compile sequence number (cop_seq) of the sub's first statement,
# then by an op-tree fingerprint, none of which depend on memory layout.
# cop_seq tells apart same-shaped subs such as
#   ->then(sub { $self->resolve(@_); () }, sub { $self->reject(@_); () })
# (whose merged entry takes the count of whichever comes first); code compiled
# before the test, such as an add-on, shifts every cop_seq equally, so the
# numeric order is the same in both runs. Subs left tied share an op tree
# (closure clones), so their relative order does not matter.

# Never report on this file itself (see Devel::Nacre::Accel).
use strict;
use warnings;

BEGIN {
  require Cwd;
  no warnings "once";
  $Devel::Cover::Files{$_} = 0 for grep defined, __FILE__, Cwd::abs_path(__FILE__);
}
use B ();

defined &Devel::Cover::get_cover_progress
  or die "Devel::Nacre::StableOrder: load Devel::Cover first\n";
my $orig = \&Devel::Cover::get_cover_progress;

# (cop_seq of the first statement or -1, op-tree fingerprint)
sub fingerprint {
  my ($cv) = @_;
  my ($seq, @parts) = (-1);
  my @todo = (${ $cv->ROOT } ? $cv->ROOT : ());
  while (my $op = shift @todo) {
    my $p = join ":", $op->name, $op->flags, $op->private;
    if ($op->isa("B::COP")) {
      $p .= "@" . $op->line;
      $seq = $op->cop_seq if $seq < 0;
    }
    push @parts, $p;
    my @kids;
    if ($op->flags & B::OPf_KIDS) {
      for (my $k = $op->first; $$k; $k = $k->sibling) { push @kids, $k }
    }
    unshift @todo, @kids;
  }
  ($seq, join ",", @parts);
}

no warnings "redefine";
*Devel::Cover::get_cover_progress = sub {
  my ($type, @cvs) = @_;
  if ($type eq "CV") {
    my $i = 0;
    my @keyed = map {
      my ($name, $start) = Devel::Cover::sub_info($_);
      local ($Devel::Cover::Line, $Devel::Cover::File);
      Devel::Cover::get_location($start) if $start;
      [ $_, $Devel::Cover::Line // 0, $name // "", $Devel::Cover::File // "",
        fingerprint($_), $i++ ]
    } @cvs;
    # Same primary order as check_files; only ties are re-sorted.
    @cvs = map $_->[0], sort {
      $a->[1] <=> $b->[1] || $a->[2] cmp $b->[2] || $a->[3] cmp $b->[3]
        || $a->[4] <=> $b->[4] || $a->[5] cmp $b->[5] || $a->[6] <=> $b->[6]
    } @keyed;
  }
  @_ = ($type, @cvs);
  goto &$orig;
};

1;
