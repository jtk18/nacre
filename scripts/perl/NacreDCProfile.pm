package NacreDCProfile;
# Where does Devel::Cover's per-process time go? Load after Devel::Cover:
#
#   NACRE_DC_PROFILE=/tmp/log perl -MDevel::Cover=... -MNacreDCProfile t/x.t
#
# Wraps the steps of Devel::Cover::_report (the END-time work) with timers
# and appends one line per process to $NACRE_DC_PROFILE:
#   script  cpu_before_report  report_wall  phase=seconds ...
# cpu_before_report is the process's user+sys CPU (children excluded) when
# END processing starts: module loading plus running the test under the
# runops hook.
use strict;
use warnings;
use Scalar::Util ();
use Time::HiRes ();

my $log = $ENV{NACRE_DC_PROFILE};
my %t;

sub wrap {
  my ($name, $label) = @_;
  no strict "refs";
  no warnings "redefine";
  my $orig = defined &{$name} ? \&{$name} : return;
  my $proto = prototype $orig;
  *{$name} = Scalar::Util::set_prototype(sub {
    my $t0 = Time::HiRes::time();
    my @r  = wantarray ? $orig->(@_) : scalar $orig->(@_);
    $t{$label} += Time::HiRes::time() - $t0;
    wantarray ? @r : $r[0];
  }, $proto);
}

if ($log && $INC{"Devel/Cover.pm"}) {
  require Devel::Cover::DB;
  require Devel::Cover::DB::Structure;
  wrap("Devel::Cover::DB::Structure::read_all", "read_structures");
  wrap("Devel::Cover::coverage",                "xs_coverage");
  wrap("Devel::Cover::check_files",             "find_subs");
  wrap("Devel::Cover::get_cover",               "walk_deparse");
  wrap("Devel::Cover::DB::Structure::write",    "write_structures");
  wrap("Devel::Cover::DB::write",               "write_db");
  no strict "refs";
  no warnings "redefine";
  my $orig = \&Devel::Cover::_report;
  *Devel::Cover::_report = sub {
    my ($u, $s) = times;
    my $t0 = Time::HiRes::time();
    my @r  = $orig->(@_);
    my $wall = Time::HiRes::time() - $t0;
    # write_db includes write_structures
    $t{write_run} = ($t{write_db} // 0) - ($t{write_structures} // 0);
    delete $t{write_db};
    if (open my $fh, ">>", $log) {
      printf $fh "%s\t%.4f\t%.4f\t%s\n", $0, $u + $s, $wall,
        join " ", map { sprintf "%s=%.4f", $_, $t{$_} } sort keys %t;
    }
    @r;
  };
}

1;
