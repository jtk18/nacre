package Devel::Nacre::Parts;

# Write each process's coverage into a database of its own, in the directory
# $NACRE_PARTS, instead of Devel::Cover's -db:
#
#   NACRE_PARTS=DIR perl -MDevel::Cover=-db,DB [-MDevel::Nacre::Accel] \
#     -MDevel::Nacre::Parts t/x.t
#
# Processes that hold different subs of one file (usual in batches, where a
# sub that a test replaces stays replaced, and in any process of a test that
# defines a sub at run time) would otherwise number its statements
# differently, and the last to finish decides what everybody's numbers mean. nacre puts the databases together when the
# tests are done (src/nacre/cover/parts.rs).
#
# Load it after every other add-on: it goes around their _report.
use strict;
use warnings;

BEGIN {
  require Cwd;
  no warnings "once";
  $Devel::Cover::Files{$_} = 0 for grep defined, __FILE__, Cwd::abs_path(__FILE__);
}
use B ();

our $VERSION = "0.01";

# A file lexical of Devel::Cover's: a reference to the very variable, from
# the pad of a sub that uses it.
sub _lexical {
  my ($want, @subs) = @_;
  for my $sub (@subs) {
    my $code = Devel::Cover->can($sub) or next;
    my ($names, $values) = B::svref_2object($code)->PADLIST->ARRAY;
    my @n = $names->ARRAY;
    my @v = $values->ARRAY;
    for my $i (0 .. $#n) {
      next if B::class($n[$i]) eq "SPECIAL" || !$n[$i]->can("PVX");
      return $v[$i]->object_2svref if ($n[$i]->PVX // "") eq $want;
    }
  }
  die "Devel::Nacre::Parts: this Devel::Cover has no $want\n";
}

sub import {
  # now: tests change %ENV. (The pattern is for taint mode.)
  my ($parts) = ($ENV{NACRE_PARTS} // "") =~ /\A(.+)\z/s or return;
  # which of nacre's processes this is, to leave out what a test did in one
  my ($process) = ($ENV{NACRE_PROCESS} // "") =~ /\A(\d+)\z/;
  return unless $INC{"Devel/Cover.pm"} && defined &Devel::Cover::_report;
  my $db      = _lexical('$DB',      qw( import _report ));
  my $digests = _lexical('$Digests', qw( normalised_file _report ));
  my $report  = \&Devel::Cover::_report;
  no warnings "redefine";
  *Devel::Cover::_report = sub {
    my $shared = $$db;
    # others may be writing under another user id (Devel::Cover's
    # -loose_perms), as far as the database itself lets them
    my $mode = (stat $shared)[2];
    my $own  = sprintf "%s/%s%d.%d.%05d", $parts, defined $process ? "$process-" : "", time, $$, rand 2**16;
    mkdir $own or die "Can't mkdir $own: $!\n";
    chmod $mode & oct 777, $own if defined $mode;
    $$db = $own;
    $$digests->{file} = "$own/digests" if ref $$digests;
    $report->(@_);
    $$db = $shared;
    return;
  };
}

1
