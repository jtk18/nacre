package Devel::Nacre::ForkCheck;

# Does an add-on change what Devel::Cover writes? Checked inside every
# covered process, so test timing (event loops, servers) and memory layout
# cannot make the two sides differ:
#
#   NACRE_FORKCHECK_LOG=check.log \
#   perl -MDevel::Cover=-db,DB -MDevel::Nacre::ForkCheck=Devel::Nacre::Accel t/x.t
#
# (`nacre test --check-accel` and `nacre compare` set this up.)
#
# At load it keeps Devel::Cover::_report as it is, loads
# Devel::Nacre::StableOrder (Devel::Cover's walk order otherwise depends on
# memory addresses, and the two sides allocate differently) and then the
# add-on, which wraps _report. At exit, before Devel::Cover's walk, it
# copies the database's structure files and digests once, and forks twice
# from that same state:
#   - one child runs the plain _report into its own copy,
#   - the other runs the add-on's _report into another copy.
# The copies are private, so parallel test processes writing the real
# database can't disturb the comparison. Then this process writes the real
# database as usual (with the add-on). The new run (all fields but `finish`)
# every structure file and the digests must be byte-identical; one line per
# process goes to $NACRE_FORKCHECK_LOG:
#   same <job> <pid> <script>
#   DIFFERENT <job> <pid> <script>: <what> (kept <dir>)
#   inactive <job> <pid> <script>
# The last if the add-on leaves _report alone, as Accel does with versions of
# B::Deparse it doesn't know: then there is nothing to compare.

use strict;
use warnings;

BEGIN {
  require Cwd;
  no warnings "once";
  $Devel::Cover::Files{$_} = 0 for grep defined, __FILE__, Cwd::abs_path(__FILE__);
}
use B ();
use File::Copy ();
use File::Path ();
use File::Temp ();
use POSIX ();

our $VERSION = "0.01";

my ($Plain, $With, $Addon);

sub import {
  my (undef, $addon) = @_;
  die "usage: -MDevel::Nacre::ForkCheck=Add::On (after -MDevel::Cover)\n"
    unless $addon && defined &Devel::Cover::_report;
  require Devel::Nacre::StableOrder;
  $Plain = \&Devel::Cover::_report;
  (my $pm = "$addon.pm") =~ s{::}{/}g;
  require $pm;
  $With = \&Devel::Cover::_report;
  return _log("inactive") if $With == $Plain;
  $Addon = $addon;
  no warnings "redefine";
  *Devel::Cover::_report = \&check;
}

# The lexicals a named sub closes over, by name: refs to the very variables
# (what PadWalker::closed_over does). Devel::Cover keeps its database path
# in file lexicals.
sub closed_over {
  my ($code) = @_;
  my ($names, $values) = B::svref_2object($code)->PADLIST->ARRAY;
  my @n = $names->ARRAY;
  my @v = $values->ARRAY;
  my %vars;
  for my $i (0 .. $#n) {
    next if B::class($n[$i]) eq "SPECIAL";
    my $name = $n[$i]->can("PVX") ? $n[$i]->PVX : undef;
    next unless defined $name && $name =~ /^[\$\@%]/;
    $vars{$name} = $v[$i]->object_2svref;
  }
  \%vars
}

sub _slurp {
  open my $f, "<", $_[0] or return undef;  ## no critic (ProhibitExplicitReturnUndef) - one for each in a map
  local $/;
  scalar <$f>;
}

sub _copy_db {
  my ($from, $to) = @_;
  File::Path::mkpath("$to/structure");
  File::Copy::copy($_, "$to/structure/") for grep m{/[^./][^/]*$} && !/\.lock$/,
    glob "$from/structure/*";
  File::Copy::copy("$from/digests", "$to/digests") if -e "$from/digests";
}

sub _new_run {
  my ($db) = @_;
  my ($dir) = glob "$db/runs/*";
  return "" unless $dir;
  require JSON::PP;
  my $raw  = _slurp("$dir/cover.14") // return "unreadable";
  my $runs = JSON::PP::decode_json($raw)->{runs};
  my ($run) = values %$runs;
  delete $run->{finish};
  JSON::PP->new->canonical->encode($run);
}

# A database file's content for comparison: Devel::Cover writes JSON with
# keys in hash order (sorted only with its "pretty" option), which differs
# between any two processes that did different hash work, so compare the
# data, not the bytes. Not JSON (another DB format): the bytes.
sub _canon {
  my ($path) = @_;
  my $raw = _slurp($path) // return undef;  ## no critic (ProhibitExplicitReturnUndef) - one for each in a map
  require JSON::PP;
  my $data = eval { JSON::PP::decode_json($raw) } or return $raw;
  JSON::PP->new->canonical->encode($data);
}

# One line for this process in the log.
sub _log {
  my ($verdict, $what) = @_;
  my $log = $ENV{NACRE_FORKCHECK_LOG} or return;
  open my $l, ">>", $log or return;
  print $l join(" ", $verdict, $ENV{NACRE_JOB} // "-", $$, $0), $what // "", "\n";
  close $l;
  return;
}

sub check {
  local $?;  # the exit status during END; waitpid below would overwrite it
  my $vars    = closed_over($Plain);
  my $db_ref  = $vars->{'$DB'}      or die "Devel::Nacre::ForkCheck: no \$DB\n";
  my $dig_ref = $vars->{'$Digests'} or die "Devel::Nacre::ForkCheck: no \$Digests\n";
  my $db      = $$db_ref;
  my $base    = File::Temp::tempdir("nacre-forkcheck-XXXXXX", TMPDIR => 1);
  _copy_db($db, "$base/snapshot");

  for my $side ([ plain => $Plain ], [ with => $With ]) {
    my ($name, $code) = @$side;
    _copy_db("$base/snapshot", "$base/$name");
    my $pid = fork;
    die "Devel::Nacre::ForkCheck: fork: $!\n" unless defined $pid;
    unless ($pid) {
      $$db_ref = "$base/$name";
      $$dig_ref->{file} = "$base/$name/digests" if ref $$dig_ref;
      eval { $code->(); 1 } or print STDERR "Devel::Nacre::ForkCheck ($name): $@";
      POSIX::_exit(0);
    }
    waitpid $pid, 0;
  }

  my @bad;
  push @bad, "run" if _new_run("$base/plain") ne _new_run("$base/with");
  my %names = map { s{.*/}{}r => 1 } grep !/\.lock$/,
    glob("$base/plain/structure/*"), glob("$base/with/structure/*");
  for my $name (sort keys %names) {
    my ($x, $y) = map _canon("$base/$_/structure/$name"), qw( plain with );
    push @bad, "structure $name" unless defined $x && defined $y && $x eq $y;
  }
  push @bad, "digests"
    if (_canon("$base/plain/digests") // "") ne (_canon("$base/with/digests") // "");

  @bad ? _log("DIFFERENT", ": @bad (kept $base)") : _log("same");
  File::Path::rmtree($base) unless @bad;

  $With->(@_);
}

1
