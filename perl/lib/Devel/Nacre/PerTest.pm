package Devel::Nacre::PerTest;

# Write a run of its own for each test of a Devel::Nacre::Mux batch, as a
# process per test would have written it:
#
#   perl -MDevel::Nacre::Cover=Devel::Cover+Devel::Nacre::PerTest,OPTIONS \
#     -MDevel::Nacre::Mux -e 'Devel::Nacre::Mux::main()' t/a.t t/b.t ...
#
# A batch pays Devel::Cover's end-of-process walk once, but by itself it
# writes one run for all its tests, so nothing can tell which test ran what.
# This keeps the walk to once per process and still writes one run a test,
# with `run` the test's file, as `$0` is with a process per test.
#
# How:
#   * Around each test, the counts that Devel::Cover's XS keeps by op are
#     copied. What went up while a test ran is that test's.
#   * During the walk, each add_*_cover runs once for the process, and then
#     once more for each test, with Devel::Cover's $Coverage and %Run swapped
#     for that test's. Devel::Cover::DB::Structure::add_count hands the
#     replays the place it gave the first call, so the numbering is the
#     process's. The replays give exactly what Devel::Cover makes of the
#     counts (it rearranges a condition's in place), without a copy of it.
#   * A test that uses a module an earlier test of the batch loaded doesn't
#     load it again, so neither the module's file-scope code nor the modules
#     it loads would be in the test's run. A CORE::GLOBAL::require notes what
#     each file loads and what its loading ran; a test that requires a file
#     gets that file, what it loads, and what their loading ran, as if it
#     had loaded them itself. The loaders in %Loaders return before they
#     require a module that is loaded, or call CORE::require, so they are
#     wrapped to tell it too. A test
#     library that Mux takes out of %INC between tests, so that its hook
#     turns Test::NoWarnings on again, counts as loaded too.
#   * Loaders look in %INC first (`return 1 if $INC{$file}`), and then no
#     require is seen. So the suite's modules that an earlier test loaded
#     have "" in %INC when a test starts, and each gets its path back, with
#     what it loaded, when something asks for it. They stay in memory, and a
#     require that the override does not see (base.pm's, compiled before it)
#     still finds them there. A test that deletes one loads it again.
#   * Others ask whether the class is there (Mojo::Base, Moo's `extends`). So
#     the parents and roles of a class count as loaded for it.
#   * Each run has `loaded`: the files of the suite (those Devel::Cover
#     would cover) that its test loaded, by the same reckoning, less the
#     test itself. A process of one test writes it too, from %INC once its
#     END blocks have run; that process has no require override.
#   * A forked child writes the run of the test it came from, from the
#     start of that test, as a child of the test's own process would.
#
# What a test gets from loading is counted the way it was counted the first
# time. So is code that runs once per process: a cache filled by one test is
# found full by the next, which then runs less than it would on its own.
#
# Load it before Devel::Nacre::Parts, which goes around everything. Without a
# batch (no test starts), it only adds `loaded`. Set NACRE_PER_TEST=0 to
# switch it off, and NACRE_PER_TEST_STATS=FILE to add a line to FILE for each
# batch with where its time went.

use strict;
use warnings;

BEGIN {
  require Cwd;
  no warnings "once";
  $Devel::Cover::Files{$_} = 0 for grep defined, __FILE__, Cwd::abs_path(__FILE__);
}

our $VERSION = "0.01";

# Devel::Cover versions whose add_*_cover and _report this has been checked
# against.
my %Known_cover = map { $_ => 1 } qw( 1.51 1.52 );

my @Criteria = qw( statement branch condition subroutine );

my ($Coverage, $Run);  # Devel::Cover's own $Coverage and %Run
our $Replaying;        # in a test's add_*_cover call
my %Last;              # criterion => what add_count last gave the process
my @Tests;             # the tests that finished, in order
my $Current;           # the test that is running
my $Pid;               # of the batch, as against its children
my %Loaded;            # file => what its loading ran, and in which test
my %Loads;             # file => files its loading required
my @Loading;           # the files being loaded, innermost last
my %Kept;              # address => every named sub there has been
my $Cvs;               # Devel::Cover's own %Cvs
my (%Ends, %End_files); # the END blocks of the suite's modules, and the files with one
my $Before_ends;       # the counts when all that is left to run is END blocks
my %Hidden;            # key in %INC => its value, for what this test has not asked for
my %Shown;             # files for which _show has nothing left to put back

# Loaders that return before they require a module that %INC has, or that
# call CORE::require, which the override doesn't see: file => the sub, and
# whether to load through _require (else only note), and which argument is
# the class, if not the first.
my %Loaders = (
  "Moo/_Utils.pm"     => [ "Moo::_Utils::_load_module",       0 ],
  "Role/Tiny.pm"      => [ "Role::Tiny::_load_module",        0 ],
  "Module/Runtime.pm" => [ "Module::Runtime::require_module", 1 ],
  "Class/Load.pm"     => [ "Class::Load::try_load_class",     0 ],
  # a method: the class to load comes after the one it is called on
  "Class/C3/Componentised.pm" => [ "Class::C3::Componentised::ensure_class_loaded", 0, 1 ],
);
my %Preloaded;         # %INC when this loaded: Devel::Cover's, nacre's, -M's
our $Keep_secs = 0;
our %Secs;             # where the time goes, for NACRE_PER_TEST_STATS

# The counts as they are now, copied: by op key, a count for statements and
# times, a list of counts for branches and conditions. With $final, first
# settle the conditions whose second operand was still to be looked at, as
# Devel::Cover does when a process ends: a test ends here.
sub _counts {
  my ($final) = @_;
  my $t0 = Time::HiRes::time();
  my $c = Devel::Cover::coverage($final ? 1 : 0) || {};
  my %now;
  # With threads, these hashes don't share their keys as others do, and perl
  # (5.34) gets the strings wrong that it makes of them: a copy by hand, or
  # just `keys`, can crash it later. Storable's copy is safe.
  $now{$_} = Storable::dclone($c->{$_} || {}) for qw( statement time branch condition );
  $Secs{counts} += Time::HiRes::time() - $t0;
  $Secs{counts_n}++;
  \%now
}

# What went up from $old to $new. Of a condition's list only 1 to 4 count:
# 0 is state between two ops, 5 says the op is in void context, and both
# are taken as they are now.
sub _delta {
  my ($old, $new) = @_;
  my %d;
  for my $k (qw( statement time )) {
    my ($o, $n) = ($old->{$k}, $new->{$k});
    my %up;
    while (my ($key, $v) = each %$n) {
      my $was = $o->{$key} || 0;
      $up{$key} = $v - $was if ($v || 0) > $was;
    }
    $d{$k} = \%up if %up;
  }
  for my $k (qw( branch condition )) {
    my ($o, $n) = ($old->{$k}, $new->{$k});
    for my $key (keys %$n) {
      my ($was, $is) = ($o->{$key} || [], $n->{$key});
      # most are as they were: this runs for each file that is loaded
      { no warnings "uninitialized"; next if "@$is" eq "@$was" }
      my @v = map { ($is->[$_] || 0) - ($was->[$_] || 0) } 0 .. $#$is;
      @v[ grep { $_ == 0 || $_ == 5 } 0 .. $#$is ] = @{$is}[ grep { $_ == 0 || $_ == 5 } 0 .. $#$is ]
        if $k eq "condition";
      my @counted = $k eq "condition" ? grep { $_ >= 1 && $_ <= 4 } 0 .. $#v : 0 .. $#v;
      $d{$k}{$key} = \@v if grep { ($v[$_] || 0) > 0 } @counted;
    }
  }
  \%d
}

# Add the counts of $from to $to, which may be undefined.
sub _add {
  my ($to, $from) = @_;
  for my $k (qw( statement time )) {
    $to->{$k}{$_} += $from->{$k}{$_} for keys %{ $from->{$k} || {} };
  }
  for my $k (qw( branch condition )) {
    for my $key (keys %{ $from->{$k} || {} }) {
      my ($t, $f) = ($to->{$k}{$key} ||= [], $from->{$k}{$key});
      for (0 .. $#$f) {
        if ($k eq "condition" && ($_ == 0 || $_ == 5)) { $t->[$_] = $f->[$_] }
        else { $t->[$_] = ($t->[$_] || 0) + ($f->[$_] || 0) }
      }
    }
  }
  $to
}

# Take the counts of $less from $from: what loading a file ran, without what
# loading the files it loaded ran.
sub _subtract {
  my ($from, $less) = @_;
  for my $k (qw( statement time )) {
    for (keys %{ $less->{$k} || {} }) {
      next unless exists $from->{$k}{$_};
      $from->{$k}{$_} -= $less->{$k}{$_};
      delete $from->{$k}{$_} if $from->{$k}{$_} <= 0;
    }
  }
  for my $k (qw( branch condition )) {
    for my $key (keys %{ $less->{$k} || {} }) {
      my $f = $from->{$k}{$key} or next;
      my $l = $less->{$k}{$key};
      for (0 .. $#$l) {
        next if $k eq "condition" && ($_ == 0 || $_ == 5);
        $f->[$_] = ($f->[$_] || 0) - ($l->[$_] || 0);
      }
    }
  }
  $from
}

# Hold on to every named sub there is, so that a sub one test replaces is
# still there for the walk, with what the tests before ran in it. With a
# process per test, Devel::Cover's CHECK does that for the subs the test
# loads when it compiles; in a batch the tests compile after CHECK. Not a
# closure over a reference: holding it would keep that alive, such as the
# Test::MockModule object of a mock that calls ->original, which then never
# puts the sub back. One over plain values (`*$name = sub { ... $name }`) is
# held: its ops are its prototype's, and that goes when the file has loaded.
my (%Stash_size, %Stash_kids);
my $Outer;    # the flag of a pad name that a closure has from outside

sub _holds_ref {
  my ($cv) = @_;
  my ($names, $values) = eval { map { [ $_->ARRAY ] } ($cv->PADLIST->ARRAY)[ 0, 1 ] } or return 1;
  for my $i (1 .. $#$names) {
    my $name = $names->[$i];
    # only what comes from outside the sub
    next unless $name->can("PV") && defined $name->PV && $name->FLAGS & $Outer;
    my $v = $values->[$i];
    next if !$v || $v->isa("B::SPECIAL");
    return 1 if $name->PV !~ /\A\$/ || ref ${ $v->object_2svref };
  }
  0
}

sub _keep {
  my $t = Time::HiRes::time();
  my @todo = ("main::");
  my %seen;
  no strict "refs";
  while (defined(my $pkg = shift @todo)) {
    next if $seen{$pkg}++;
    my $stash = \%{$pkg};
    # a package with as many names as last time has no sub we haven't kept
    my $size = keys %$stash;
    if (($Stash_size{$pkg} // -1) == $size) {
      push @todo, @{ $Stash_kids{$pkg} };
      next;
    }
    my @kids;
    for my $name (keys %$stash) {
      my $glob = $stash->{$name};
      if ($name =~ /::\z/) {
        push @kids, $pkg eq "main::" ? $name : "$pkg$name";
        next;
      }
      next unless ref \$glob eq "GLOB";
      my $code = *{$glob}{CODE} or next;
      next if $Kept{ 0 + $code };
      my $cv = B::svref_2object($code);
      next if $cv->CvFLAGS & B::CVf_CLONED() && _holds_ref($cv);
      $Kept{ 0 + $code } = $code;
    }
    ($Stash_size{$pkg}, $Stash_kids{$pkg}) = ($size, \@kids);
    push @todo, @kids;
  }
  $Keep_secs += Time::HiRes::time() - $t;
}

# Would Devel::Cover count the file that requiring $file loads?
sub _covered {
  my ($file) = @_;
  my @paths = $file =~ m{\A\.{0,2}/} ? ($file) : map { "$_/$file" } grep { !ref } @INC;
  my ($path) = grep { -f } @paths or return 0;
  Devel::Cover::use_file($path)
}

# The require itself, compiled as if it were where the caller is, so that an
# error, `caller` in the file, and what Devel::Cover notes of where it was
# loaded from are what they are without the override.
sub _real {
  my ($i, $pkg, $file, $line) = (0);
  do { ($pkg, $file, $line) = caller $i++ } while defined $file && $file eq __FILE__;
  my $code;
  if (defined $file && $pkg =~ /\A\w+(?:::\w+)*\z/ && $file !~ /["\n]/) {
    local ($@, $SIG{__DIE__});
    my ($src) = qq{package $pkg;\n#line $line "$file"\nsub { CORE::require(\$_[0]) }} =~ /\A(.*)\z/s;
    $code = eval $src;  ## no critic (ProhibitStringyEval) - #line takes no variable
  }
  $code || sub { CORE::require($_[0]) }
}

# A handler has seen this error once.
sub _rethrow { local $SIG{__DIE__}; die $_[0] }

# Load a file that Devel::Cover doesn't count, noting what it loads.
sub _load {
  my ($file) = @_;
  my $real = _real();
  push @Loading, $file;
  my ($ok, $r, $err);
  {
    local $@;
    $ok  = eval { $r = $real->($file); 1 };
    $err = $@;
  }
  pop @Loading;
  _rethrow($err) unless $ok;
  _wrap_loader($file) if $Loaders{$file};
  $r
}

# Hold on to a module's END blocks. Devel::Cover looks for them when the first
# of its own runs; those compiled after it put that in its place are gone then.
sub _hold_ends {
  my $av = B::end_av();
  return unless $av->isa("B::AV");
  for my $cv (grep { $_->isa("B::CV") && !$Ends{$$_} } $av->ARRAY) {
    my $path = $cv->FILE;
    next unless defined $path && Devel::Cover::use_file($path);
    $Ends{$$cv} = $cv->object_2svref;
    $End_files{ Devel::Cover::normalised_file($path) } = 1;
  }
}

sub _is_file { defined $_[0] && !ref $_[0] && $_[0] =~ m{\.p[lmh]\z|/} }

# A file that a test asks for, loaded or not: what loading it ran counts for
# the test, and so do the files that loading it loaded.
sub _note {
  my ($file) = @_;
  _show($file);
  _loads($Loading[-1], $file) if @Loading;
  $Current->{required}{$file} = 1 if $Current;
}

sub _loads {
  my ($file, @loaded) = @_;
  for (grep { !$Loads{$file}{$_} } @loaded) {
    $Loads{$file}{$_} = 1;
    %Shown = ();
  }
}

# Hide the suite's modules in %INC: "" is false to a loader, and perl's own
# require skips it. Only those that came by way of the override, for only it
# can put them back.
sub _hide {
  %Shown = ();
  for my $file (grep { defined $INC{$_} && !$Preloaded{$_} } keys %Loaded) {
    $Hidden{$file} = $INC{$file};
    $INC{$file} = "";
  }
}

# Is this entry still the one that _hide left, not one the test changed?
sub _still_hidden { defined $INC{ $_[0] } && $INC{ $_[0] } eq "" }

# Put back files, and what loading them loaded.
sub _show {
  my ($asked) = @_;
  return if $Shown{$asked};
  my @files = _closure($asked);
  @Shown{@files} = (1) x @files;
  for my $file (grep { exists $Hidden{$_} } @files) {
    my $path = delete $Hidden{$file};
    $INC{$file} = $path if _still_hidden($file);
  }
}

# The files of the classes that these packages inherit from and the roles
# (Role::Tiny's, so Moo's too) that they have.
sub _parents {
  my (@pkgs) = @_;
  require mro;
  no warnings "once";
  my %files;
  for my $pkg (@pkgs) {
    # (perl dies of a class that is its own parent, which a test can leave)
    my $isa  = eval { mro::get_linear_isa($pkg) } || [];
    my @from = grep { $_ ne $pkg } @$isa;
    push @from, grep { $Role::Tiny::APPLIED_TO{$_}{$pkg} } keys %Role::Tiny::APPLIED_TO;
    for my $file (grep { defined } map { _module_file($_) } @from) {
      $files{$file} = 1 if $Loaded{$file};
    }
  }
  keys %files
}

sub _module_file {
  my ($module) = @_;
  return unless defined $module && !ref $module && $module =~ /\A[A-Za-z_]\w*(?:::\w+)*\z/;
  (my $file = "$module.pm") =~ s{::}{/}g;
  $file
}

# Done when the loader's file has loaded, so that the modules that import
# the sub get the wrapper.
sub _wrap_loader {
  my ($file) = @_;
  my $loader = delete $Loaders{$file} or return;
  my ($name, $load, $arg) = (@$loader, 0);
  no strict "refs";
  no warnings "redefine";
  my $orig = defined &$name ? \&$name : return;
  my $wrap = sub {
    my $f = _module_file($_[$arg]);
    if (defined $f) { $load ? _require($f) : _note($f) }
    goto &$orig;
  };
  Scalar::Util::set_prototype(\&$wrap, prototype $orig);
  *$name = $wrap;
}

sub _require {
  my ($file) = @_;
  # A sub can require a module each time it is called: nothing is left to do
  # for one that this test has asked for before.
  return CORE::require($file)
    if defined $file && $Shown{$file} && $INC{$file} && !@Loading && $Current && $Current->{required}{$file};
  return _real()->($file) unless _is_file($file);
  _note($file);
  return CORE::require($file) if exists $INC{$file};
  return CORE::require($file) if _library_is_back($file);
  # Only what loading a covered file runs is worth counting; the rest only
  # says what it loads.
  return _load($file) unless _covered($file);
  my $real   = _real();
  my $before = _counts();
  push @Loading, $file;
  my ($ok, $r, $err);
  {
    local $@;
    $ok  = eval { $r = $real->($file); 1 };
    $err = $@;
  }
  pop @Loading;
  # a file that is loaded again replaces subs, and adds none to its package
  %Stash_size = () if $Loaded{$file};
  _rethrow($err) unless $ok;
  _has_loaded($file, $before);
  $r
}

# A test library that Mux took out of %INC, for its hook to turn on
# Test::NoWarnings again: perl loads nothing, as if it were in %INC.
sub _library_is_back {
  my ($file) = @_;
  $Loaded{$file} && Devel::Nacre::Mux->can("library_hook_answers") && Devel::Nacre::Mux::library_hook_answers($file)
}

# A covered file has loaded: note what ran since the counts were $before, less
# what the files that it loaded did.
sub _has_loaded {
  my ($file, $before) = @_;
  _keep() if !@Loading && $Current;
  _wrap_loader($file) if $Loaders{$file};
  my $ran = _delta($before, _counts());
  _subtract($ran, $Loaded{$_}{ran}) for grep { ($Loaded{$_}{by} // "") eq $file } keys %Loaded;
  $Loaded{$file} = { ran => $ran, test => $Current, by => $Loading[-1] // "" };
  _hold_ends();
  (my $pkg = $file) =~ s{/}{::}g;
  _loads($file, grep { $_ ne $file } _parents($pkg)) if $pkg =~ s/\.pm\z//;
}

# The files that requiring these loads, or loaded when it was first done.
sub _closure {
  my %seen;
  my @todo = @_;
  while (defined(my $f = shift @todo)) {
    next if $seen{$f}++;
    push @todo, keys %{ $Loads{$f} || {} };
  }
  keys %seen
}

# What a test's run says that it loaded: the files that these %INC keys
# name, as Devel::Cover names them, if Devel::Cover would cover them, less
# those loaded before the first test, and less the test.  The covered files
# are the suite's: a file outside is loaded, or not, by whatever ran first.
sub _loaded {
  my ($test, @keys) = @_;
  my $self = Devel::Cover::normalised_file($test);
  [ sort grep { $_ ne $self } map { Devel::Cover::normalised_file($_) }
      grep { defined && Devel::Cover::use_file($_) } map { $INC{$_} } grep { !$Preloaded{$_} } @keys ]
}

# What a process of one test loaded, when its END blocks have run and
# before Devel::Cover's, which load modules of their own.
my $Solo_loaded;
END { $Solo_loaded = _loaded($0, keys %INC) unless defined $Pid }

# To $ran, what loading these files ran, when that was in an earlier test.
sub _add_loading {
  my ($t, $ran, @files) = @_;
  for my $f (@files) {
    next if $t->{has}{$f}++;
    my $l = $Loaded{$f} or next;
    _add($ran, $l->{ran}) unless ($l->{test} // 0) == $t;
  }
}

# Some loaders ask for nothing when a class is there. But a test that ran a
# sub of a file had loaded it, and what comes with it.
sub _add_unasked {
  my %file_of = map { (Devel::Cover::normalised_file($INC{$_}) => $_) } grep { defined $INC{$_} } keys %Loaded;
  my (%by_op, %file_at);
  for my $code (values %Kept) {
    my $cv = B::svref_2object($code);
    my $path = $cv->FILE // next;
    $file_at{$path} //= Devel::Cover::use_file($path) && $file_of{ Devel::Cover::normalised_file($path) } || "";
    my $file = $file_at{$path} or next;
    my (undef, $start) = Devel::Cover::sub_info($cv);
    $by_op{ Devel::Cover::get_key($start) } = $file if $start;
  }
  for my $t (@Tests) {
    my $ran = $t->{coverage};
    my %ran = map { $_ => 1 } grep { defined && !$t->{has}{$_} } @by_op{ keys %{ $ran->{statement} || {} } };
    my @more = grep { !$t->{has}{$_} && defined $INC{$_} } _closure(keys %ran) or next;
    _add_loading($t, $ran, @more);
    $t->{files}{ Devel::Cover::normalised_file($INC{$_}) } = 1 for @more;
    my %loaded = map { $_ => 1 } @{ $t->{loaded} }, @{ _loaded($t->{test}, @more) };
    $t->{loaded} = [ sort keys %loaded ];
  }
}

# From here on, see each require. Only a batch needs to: a process of one test
# has no file that is loaded already. Devel::Cover, or what it uses, has
# loaded base.pm and if.pm, and can have loaded the others here. Their require
# is compiled as perl's own: compile them again, for what they load to be seen.
sub _watch {
  return if defined $Pid;
  $Pid = $$;
  no warnings "once";
  *CORE::GLOBAL::require = \&_require;
  _wrap_loader($_) for grep { $INC{$_} } keys %Loaders;
  local ($@, $SIG{__DIE__}, $^W);
  local $SIG{__WARN__} = sub { };    # (their subs are redefined)
  for my $file (grep { $INC{$_} } qw( base.pm if.pm parent.pm Module/Load.pm )) {
    my $path = delete $INC{$file};
    eval { CORE::require($file); 1 } or $INC{$file} = $path;
  }
}

# Mux is about to load the suite's hook, which can load the suite's modules.
sub batch_starts { _watch() }

sub before_test {
  my (undef, $file) = @_;
  _end_test() if $Current;
  _watch();
  $Current = {
    test     => $file,
    before   => _counts(),
    inc      => { map { $_ => 1 } keys %INC },
    required => {},
    start    => Devel::Cover::get_elapsed() / 1e6,
  };
  _hide();
}

# The test's file is done, and Mux will want to know what is loaded.
sub test_ran {
  _still_hidden($_) and $INC{$_} = $Hidden{$_} for keys %Hidden;
  %Hidden = ();
}

sub after_test { _end_test() }

# The last test of the process is done. What runs now, once for all of them,
# goes to each test that loaded a file with an END block, as far as it is in
# files that the test loaded.
sub tests_done {
  _end_test();
  $Before_ends = _counts(1);
}

sub _add_ends {
  my $ran = _delta($Before_ends, _counts(1));
  for my $t (grep { grep { $End_files{$_} } keys %{ $_->{files} } } @Tests) {
    $t->{own} = { map { $_ => 1 } keys %{ $t->{coverage}{statement} || {} } };
    _add($t->{coverage}, $ran);
  }
}

sub _end_test {
  my $t = $Current or return;
  undef $Current;
  my @own = eval { Devel::Nacre::Mux::_declared(Devel::Nacre::Mux::_source($t->{test})) };
  $t->{required}{$_} = 1 for _parents("main", @own);
  my $ran = _delta(delete $t->{before}, _counts(1));
  my @files = _closure(keys %{ delete $t->{required} });
  _add_loading($t, $ran, @files);
  my $inc = delete $t->{inc};
  push @files, grep { !$inc->{$_} } keys %INC;
  $t->{files}  = { map { Devel::Cover::normalised_file($_) => 1 } grep { defined } map { $INC{$_} } @files };
  $t->{loaded} = _loaded($t->{test}, @files);
  _keep();
  $t->{coverage} = $ran;
  $t->{finish}   = Devel::Cover::get_elapsed() / 1e6;
  push @Tests, $t;
}

# The overrides of require and exit (Mux's) change how B::Deparse writes a
# condition.
sub _spelling {
  for (@_) {
    next unless defined;
    s{(?<![\w:>&\$])require\((['"])([A-Za-z_]\w*(?:/\w+)*)\.pm\1\)}{ (my $m = $2) =~ s!/!::!g; "require $m" }ge;
    s/(?<![\w:>&\$])require\(('[^']*'|"[^"]*"|\$\w+|[\d.]+)\)/require $1/g;
    s/&CORE::GLOBAL::exit\(\)/exit/g;
    s/&CORE::GLOBAL::exit\((-?\d+|\$\w+)\)/exit $1/g;
  }
}

# Run a test's add_*_cover: Devel::Cover's state is the test's for the call.
# Of %Run, those change only count and vec: the process's own call, which came
# first, has set the file's digest. This runs for each statement of each test,
# so it doesn't copy the rest.
sub _replay {
  my ($t, $add, @args) = @_;
  my @process  = @$Run{qw( count vec )};
  my $coverage = $$Coverage;
  @$Run{qw( count vec )} = ($t->{count} ||= {}, $t->{vec} ||= {});
  $$Coverage = $t->{coverage};
  my $ok = eval { $add->(@args); 1 };
  my $err = $@;
  @$Run{qw( count vec )} = @process;
  $$Coverage = $coverage;
  die $err unless $ok;
}

# The runs of the tests, in place of the process's.
sub _runs {
  my ($id, $process) = @_;
  my %runs;
  my ($time, $pid) = split /\./, $id;
  for my $t (@Tests) {
    my $name;
    do { $name = sprintf "%s.%s.%05d", $time, $pid, rand 2**16 } while $runs{$name};
    $runs{$name} = _run_of($t, $process);
  }
  \%runs
}

# One test's run, made of the process's.
sub _run_of {
  my ($t, $process) = @_;
  my $files  = $process->{count} || {};
  my $self   = Devel::Cover::normalised_file($t->{test});
  my %loaded = map { $_ => 1 } @{ $t->{loaded} }, grep { $_ ne $self && $files->{$_} } keys %{ $t->{ran} || {} };
  my (%count, %vec);
  for my $file (grep { $t->{files}{$_} || $t->{ran}{$_} } keys %$files) {
    for my $crit (keys %{ $files->{$file} }) {
      my ($count, $vec) = _criterion_of($t, $process, $file, $crit);
      $count{$file}{$crit} = $count if $count;
      $vec{$file}{$crit}   = $vec   if $vec;
    }
  }
  +{
    %$process,
    run     => $t->{test},
    start   => $t->{start},
    finish  => $t->{finish},
    loaded  => [ sort keys %loaded ],
    count   => \%count,
    vec     => \%vec,
    digests => { map { $_ => $process->{digests}{$_} } grep { exists $process->{digests}{$_} } keys %count },
  }
}

# A test's counts of a file by one criterion, and their packed form.
sub _criterion_of {
  my ($t, $process, $file, $crit) = @_;
  my $all  = $process->{count}{$file}{$crit};
  my $mine = $t->{count}{$file}{$crit};
  if ($crit eq "statement" || $crit eq "subroutine") {
    # (only those that ran were replayed)
    my @count = map { $mine->[$_] || 0 } 0 .. $#$all;
    my $v = "";
    vec($v, $_, 1) = $count[$_] ? 1 : 0 for 0 .. $#count;
    return (\@count, { vec => $v, size => scalar @count });
  }
  return $mine if $crit eq "time";
  return ($all, $process->{vec}{$file}{pod}) if $crit eq "pod";
  ($mine, $t->{vec}{$file}{$crit})
}

sub import {
  return if defined $ENV{NACRE_PER_TEST} && !$ENV{NACRE_PER_TEST};
  return unless $INC{"Devel/Cover.pm"} && defined &Devel::Cover::_report;
  return unless $Known_cover{$Devel::Cover::VERSION // ""};
  return if $Coverage;  # once
  require Devel::Nacre::Parts;
  $Coverage = Devel::Nacre::Parts::_lexical('$Coverage', qw( add_statement_cover ));
  $Run      = Devel::Nacre::Parts::_lexical('%Run',      qw( add_statement_cover ));
  $Cvs      = Devel::Nacre::Parts::_lexical('%Cvs',      qw( check_files ));
  require Time::HiRes;
  require B;
  $Outer = B->can("PADNAMEt_OUTER") ? B::PADNAMEt_OUTER() : B::SVf_FAKE();
  require Scalar::Util;
  require Storable;
  no warnings qw( once redefine );
  push @Devel::Nacre::Mux::Hooks, __PACKAGE__;
  %Preloaded = map { $_ => 1 } keys %INC;

  _wrap_add_count();
  _wrap_add_cover($_) for @Criteria;
  my $report = \&Devel::Cover::_report;
  *Devel::Cover::_report = sub { _report($report, @_) };
}

# The numbers that the structure gives, for a replay to get them again.
sub _wrap_add_count {
  no warnings "redefine";
  my $add_count = \&Devel::Cover::DB::Structure::add_count;
  *Devel::Cover::DB::Structure::add_count = sub {
    my (undef, $criterion) = @_;
    return ($Last{$criterion}[0], 0) if $Replaying;
    my @r = $add_count->(@_);
    $Last{$criterion} = [@r];
    wantarray ? @r : $r[0]
  };
}

# add_*_cover: once for the process, then again for the tests.
sub _wrap_add_cover {
  my ($crit) = @_;
  my $name = "Devel::Cover::add_${crit}_cover";
  no strict "refs";
  no warnings "redefine";
  my $add = \&$name;
  # Statements and subs need replaying only for the tests that ran them;
  # a branch's or a condition's counts have a shape, made in the call.
  my $some = $crit eq "statement" || $crit eq "subroutine";
  *$name = sub {
    if (@Tests && !$some && !$Replaying) {
      my @args = @_;
      _spelling($crit eq "branch" ? $args[2] : @args[ 2, 3 ]);
      @_ = @args;
    }
    $add->(@_);
    return if $Replaying || !@Tests;
    my $key = $some && Devel::Cover::get_key($_[0]);
    local $Replaying = 1;
    for my $t (@Tests) {
      next if $some
        && !exists $t->{coverage}{statement}{$key}
        && !exists $t->{coverage}{time}{$key};
      # code that ran was loaded, whether or not that was seen
      $t->{ran}{$Devel::Cover::File} = 1 if $some && (!$t->{own} || $t->{own}{$key});
      _replay($t, $add, @_);
    }
    return;
  };
}

# Devel::Cover's _report, for a database with the tests' runs.
sub _report {
  my ($report, @args) = @_;
  # A child that a test forked writes that test's run alone.
  if (defined $Pid && $$ != $Pid) {
    @Tests = ();
    undef $Before_ends;
  }
  _end_test();
  _add_unasked();
  _add_ends() if $Before_ends;
  my $t0 = Time::HiRes::time();
  _give_back_subs() if @Tests;
  # a process of one test, or no batch at all, has one run
  my $loaded = @Tests ? undef : $Solo_loaded // _loaded($0, keys %INC);
  # the database that _report writes gets the runs in place of the process's
  my $new = \&Devel::Cover::DB::new;
  no warnings "redefine";
  local *Devel::Cover::DB::new = sub {
    my ($class, %db) = @_;
    if (ref $db{runs} eq "HASH" && keys %{ $db{runs} } == 1) {
      $db{runs} = @Tests ? _runs(%{ $db{runs} }) : _solo_run($loaded, %{ $db{runs} });
    }
    $new->($class, %db)
  };
  my @r = $report->(@args);
  _log_times($t0) if $ENV{NACRE_PER_TEST_STATS} && @Tests;
  @r
}

# Show Devel::Cover the subs that a test ran and that are no longer in place.
sub _give_back_subs {
  my $ends = Devel::Cover::get_ends();
  delete @Ends{ map { $$_ } $ends->ARRAY } if $ends->isa("B::AV");
  for my $code (values %Kept, values %Ends) {
    my $cv = B::svref_2object($code);
    $Cvs->{$cv} ||= $cv if Devel::Cover::check_file($cv);
  }
}

# The process's own run, with the files that it loaded.
sub _solo_run {
  my ($loaded, $id, $process) = @_;
  # %INC has no file that did not compile, but some of it ran
  my $self  = Devel::Cover::normalised_file($0);
  my $count = $process->{count} || {};
  my %files = map { $_ => 1 } @$loaded,
    grep { $_ ne $self && grep { $_ } @{ $count->{$_}{statement} || [] } } keys %$count;
  +{ $id => { %$process, loaded => [ sort keys %files ] } }
}

sub _log_times {
  my ($t0) = @_;
  open my $log, ">>", $ENV{NACRE_PER_TEST_STATS} or die "$ENV{NACRE_PER_TEST_STATS}: $!";
  printf $log "per-test %d: tests %d, counts %.2fs (%d), keep %.2fs, report %.2fs, keys %d\n", $$, scalar @Tests,
    $Secs{counts} // 0, $Secs{counts_n} // 0, $Keep_secs, Time::HiRes::time() - $t0,
    scalar keys %{ Devel::Cover::coverage(0)->{statement} || {} };
}

1
