package Devel::Nacre::Mux;

# Run several test files one after another in ONE perl process, so that
# per-process costs (starting perl, loading the code under test and, under
# Devel::Cover, its end-of-process walk over every loaded sub) are paid once
# per batch instead of once per test file.
#
#   perl [-MDevel::Cover=...] -MDevel::Nacre::Mux \
#     -e 'Devel::Nacre::Mux::main()' t/a.t t/b.t ...
#
# `nacre test --batch N` builds these command lines. Each test's output
# (stdout and stderr, merged) is framed by marker lines on stdout:
#
#   # nacre-mux TOKEN begin INDEX
#   # nacre-mux TOKEN end INDEX EXIT SECONDS
#   # nacre-mux TOKEN last INDEX REASON
#
# "last" instead of "end": the test left something that the next one would
# not find in a process of its own and that can't be undone, so the process
# ends as it would have ended after this test alone (its exit status and
# whatever its END blocks print belong to the test), and nacre goes on with
# the rest of the batch in a new one. That is so for:
#   * code of other files that would have to be deleted with what the test
#     added (a script it loaded with `require "./x.pl"`, a module whose
#     package it reopened): the next test may need it, and Devel::Cover
#     could not report it;
#   * signal, __WARN__ and __DIE__ handlers that a module installed (as
#     Test::Warnings does): only loading the module again would bring them
#     and what they keep back. Not those of Test::NoWarnings and
#     Carp::Always, which are put back (see below).
#
# TOKEN comes from $NACRE_MUX_TOKEN, so test output can't fake a marker.
# EXIT is what the test file would have exited with on its own as far as
# the batch can tell: the argument of exit(), 255 if it died, else 0, unless
# its END blocks change $? (TAP tells the rest: plan, failures). On SIGTERM (nacre's --timeout, which
# counts per test) the batch exits through its END blocks, so Devel::Cover
# still writes the coverage of the tests that ran.
#
# Isolation between the tests of one batch is best effort:
#   * each file runs in package main, as it would on its own (tests say
#     `::is(...)` and `main->can(...)`); afterwards, what it added to main::
#     (subs, imports, package variables) is deleted again, and so are the
#     packages it declared (`package Foo;`) that didn't exist before it ran,
#     together with what Moo, Role::Tiny, Class::Method::Modifiers and
#     Class::MOP recorded about them, and their %INC entries (a deleted
#     package's nested packages stay when they aren't the test's: a test's
#     `package Types` leaves Types::Standard alone);
#   * END blocks the file defines run when it finishes, not at the end of
#     the batch;
#   * exit() is caught (CORE::GLOBAL::exit is installed before any test is
#     compiled), and so are die and POSIX::_exit (which, unlike in a process
#     of its own, lets Devel::Cover record what the test ran);
#   * %ENV is put back, except for what modules set as they were loaded,
#     as far as that can be told: they stay loaded, so no later test would
#     have it set again (think of a test library choosing the database).
#     What names the test file goes, for it is not true of the next one;
#   * @INC, %SIG, $0, @ARGV, the working directory, umask, $/, $\, $,,
#     $", $;, $^W, pending alarms, STDIN/STDOUT/STDERR (untied, if the test
#     tied them) and the selected handle are put back after each test, and
#     DATA is closed (perl would otherwise carry its $. over);
#   * Test::Builder / Test2 state is reset before each test, FindBin is
#     recomputed, and DATA after __END__ is opened (a file run with `do`
#     only gets DATA from __DATA__);
#   * a forked child that returns from the test file exits, as it would
#     have on its own, instead of running the rest of the batch;
#   * Mojolicious's process-wide state is reset: Test::Mojo's default app
#     (the first Mojolicious::Lite app), the shared Mojo::IOLoop, and
#     Mojo::Loader's cache of __DATA__ templates; so is Type::Tiny's type
#     registry for main (types a test declared there); and so is
#     Template::Test's (its held-back results are printed at the end of the
#     test, as its END block would);
#   * Test::NoWarnings's "no warnings" test runs at the end of each test
#     that uses it, as its END block would at the end of the process; then
#     the warnings it saved are forgotten, and its handler is installed again
#     for the next test that uses it (it installs it only as it loads);
#   * Carp::Always is turned off after each test that turned it on, so that
#     the next one to use it turns it on again (a second import does
#     nothing);
#   * a module that loads one of these two for the tests (a test library) is
#     taken out of %INC, and a hook in @INC turns them on again when the next
#     test loads it;
#   * File::Spec is loaded before the first test, as under Devel::Cover;
#   * $NACRE_MUX_HOOK (nacre's --mux-hook) names a module of the suite's
#     own whose before_test(FILE) and after_test(FILE) class methods run
#     around each test, to reset the application's own singletons.
# What can't be undone: modules stay loaded (that is the point), changes a
# test makes to packages that existed before it ran (monkey-patching,
# package variables, caches) stay, and an `eval` around exit() catches the
# exit. Tests that need a process of their own go in nacre's --alone or
# --serial lists; `nacre test --batch N` reruns a test that fails in a batch
# on its own, and reports the ones that pass that way.
#
# Devel::Cover never measures the file-scope code of a file loaded with
# `do` or `require` (only subs and BEGIN/END blocks), so in a batch the
# top-level statements of the test files themselves go unrecorded; code
# under test is unaffected.
#
# Not covered by Devel::Cover: it is loaded from a directory added after
# Devel::Cover started, and the driver runs as -e.
use strict;
use warnings;

BEGIN {
  require Cwd;
  no warnings "once";
  $Devel::Cover::Files{$_} = 0 for grep defined, __FILE__, Cwd::abs_path(__FILE__);
}

our $VERSION = "0.01";

our $Pid     = $$;
our $Running = 0;
# exit code of the last exit()/_exit() turned into an exception: when that
# happens during compilation (`use Test::More skip_all => ...`), perl
# hands back "BEGIN failed" text instead of the object
our $LastExit;
our $File;

{
  package Devel::Nacre::Mux::Exit;
  sub code { $_[0]{code} }
}

BEGIN {
  # Installed before any test (or Test::Builder) is compiled, so their
  # exit() calls come here.
  no warnings "once";
  *CORE::GLOBAL::exit = sub (;$) {
    my $code = @_ ? $_[0] : 0;
    $code = defined $code ? int($code) : 0;
    CORE::exit($code) if !$Running || $$ != $Pid;
    local $SIG{__DIE__};
    $LastExit = $code;
    die bless { code => $code }, "Devel::Nacre::Mux::Exit";
  };
  # POSIX::_exit in a test's own process (not a child it forked) would end
  # the whole batch: make it end just the test, like exit() (END blocks
  # still run once, at the end of the batch). Replaced before any test
  # imports it.
  require POSIX;
  # loaded before any test, as Devel::Cover does: a test that loads it under
  # `local $^O = "MSWin32"` would give every later test Windows paths
  require File::Spec;
  my $real = \&POSIX::_exit;
  no warnings "redefine";
  *POSIX::_exit = sub {
    $real->(@_) if !$Running || $$ != $Pid;
    local $SIG{__DIE__};
    $LastExit = int($_[0] // 0);
    die bless { code => $LastExit }, "Devel::Nacre::Mux::Exit";
  };
}

my $Token = $ENV{NACRE_MUX_TOKEN} // "nacre";

sub _source {
  my ($file) = @_;
  open my $fh, "<", $file or return "";
  local $/;
  my $s = <$fh>;
  defined $s ? $s : "";
}

# A file run with `do` gets no DATA handle from __END__ (only from
# __DATA__). Open one with what follows __END__, in the packages the test
# is likely to read it from.
sub _open_data {
  my ($src) = @_;
  return unless $src =~ /^__(END|DATA)__[ \t]*\r?$/m && $1 eq "END";
  my $data = substr $src, $+[0];
  $data =~ s/\A\r?\n//;
  my %pkgs = map { $_ => 1 } "main", _declared($src);
  no strict "refs";
  for my $p (keys %pkgs) {
    my $copy = $data;
    close *{"${p}::DATA"} if defined fileno *{"${p}::DATA"};
    open *{"${p}::DATA"}, "<", \$copy;
  }
}

# Packages a test file declares (`package Foo;`, `package Foo {`,
# `{ package Foo;`).
sub _declared {
  my ($src) = @_;
  my %seen;
  grep { !$seen{$_}++ && $_ ne "main" } $src =~ /^\s*(?:(?:BEGIN\s*)?\{\s*)?package\s+([A-Za-z_][\w:]*)/mg;
}

sub _stash_exists {
  my ($pkg) = @_;
  my $stash = \%main::;
  for my $part (split /::/, $pkg) {
    my $glob = $stash->{"${part}::"} or return 0;
    $stash = *{$glob}{HASH} or return 0;
  }
  1
}

# Every package name in the symbol table.
sub _all_packages {
  my (@out, %seen);
  my @todo = ([ "", \%main:: ]);
  while (my $x = pop @todo) {
    my ($name, $tab) = @$x;
    for my $k (keys %$tab) {
      next unless $k =~ /\A(.+)::\z/;
      my $leaf = $1;
      next if $name eq "" && $leaf eq "main";
      my $glob = $tab->{$k};
      next unless ref \$glob eq "GLOB";
      my $sub = *{$glob}{HASH} or next;
      next if $seen{ 0 + $sub }++;
      my $full = $name eq "" ? $leaf : "${name}::$leaf";
      push @out, $full;
      push @todo, [ $full, $sub ];
    }
  }
  @out
}

sub _has_subs {
  my ($pkg) = @_;
  return 0 unless _stash_exists($pkg);
  no strict "refs";
  my $tab = \%{"${pkg}::"};
  for my $k (keys %$tab) {
    next if $k =~ /::\z/;
    my $g = $tab->{$k};
    return 1 if ref \$g eq "GLOB" ? defined *{$g}{CODE} : 1;  # stub/constant
  }
  0
}

# Does the test declare a package that a module which an earlier test loaded
# has filled? On its own it would start with an empty one. (Two of Moose's
# tests have a BinaryTree each, one of them in a module. With both, creating
# a node never ended.) Not if it loads the module itself, to change it.
my %Had_subs;    # packages that were there before the first test
sub _clash {
  my ($file) = @_;
  my $src = _source($file);
  for my $pkg (_declared($src)) {
    next if $Had_subs{$pkg} || !_has_subs($pkg);
    (my $pm = "$pkg.pm") =~ s{::}{/}g;
    next if $src =~ /\b(?:use|require|use_ok|require_ok)\b[\s("']*(?:\Q$pkg\E(?![\w:])|[^;\n]*\Q$pm\E)/;
    return "$file declares $pkg, which " . ($INC{$pm} ? "is loaded from $INC{$pm}" : "a module has defined");
  }
  undef
}

# The sub of a symbol table's entry. Perl keeps one that nothing has called
# yet as a reference to its code, without a glob.
sub _code_in {
  my ($entry) = @_;
  ref \$entry eq "GLOB" ? *{$entry}{CODE} : ref $entry eq "CODE" ? $entry : undef
}

# Whether a package that came into being during a test belongs to the
# test (and is deleted after it): 1 if one of its subs was compiled from a
# file that isn't a loaded module (the test, or a file it ran with `do`);
# 0 if a loaded module defines subs in it; otherwise (only imported or
# generated subs, or none) whether a class builder made a class of it.
sub _from_test_side {
  my ($pkg, $modules) = @_;
  (my $as_inc = "$pkg.pm") =~ s{::}{/}g;
  # (Moo and others set $INC{"Foo.pm"} to the file that built class Foo)
  return 0 if $INC{$as_inc} && $modules->{ $INC{$as_inc} };
  no strict "refs";
  my $tab = \%{"${pkg}::"};
  require B;
  my $module_sub = 0;
  for my $k (keys %$tab) {
    next if $k =~ /::\z/;
    my $g = $tab->{$k};
    my $code = _code_in($g) or next;
    my $cv = B::svref_2object($code);
    my $f  = $cv->FILE;
    next if !defined $f || $f eq "" || $f =~ /\A\(eval/;
    if ($modules->{$f} || $f !~ /\.(?:t|pl|pm)\z/i) {
      # XS (a .c file) counts as a module's
      my $gv = $cv->GV;
      $module_sub = 1 if $gv->can("STASH") && $gv->STASH->NAME eq $pkg;
      next;
    }
    return 1 if -f $f;
  }
  return 0 if $module_sub;
  no warnings "once";
  return 1 if exists $Moo::MAKERS{$pkg} || exists $Role::Tiny::INFO{$pkg};
  return 1 if defined &Class::MOP::get_metaclass_by_name
    && Class::MOP::get_metaclass_by_name($pkg);
  0
}

# Stashes of the packages that _delete_package took out. Devel::Cover keeps
# every BEGIN block (a `use` in the test's own package is one) for its walk
# at the end, and the walk asks the block's glob for its package's name: with
# the stash freed it dies (B::SPECIAL->NAME) and writes nothing for the batch.
my @Gone_stashes;

# Symbol::delete_package, without loading Symbol into every test process
sub _delete_package {
  my ($pkg) = @_;
  my ($stem, $leaf) = $pkg =~ /^(?:(.*)::)?([^:]+)$/ or return;
  $stem = "main" unless defined $stem && length $stem;
  no strict "refs";
  my $stem_tab = *{"${stem}::"}{HASH} or return;
  my $glob     = $stem_tab->{"${leaf}::"} or return;
  my $tab      = *{$glob}{HASH} or return;
  my @own = grep !/::\z/, keys %$tab;
  undef *{"${pkg}::$_"} for @own;
  delete @$tab{@own};
  # A stash holds its nested packages too: a test's "package Types" must not
  # take Types::Standard with it.  Packages are deleted deepest first, so any
  # nested stash still here belongs to a package that stays.
  return if grep /::\z/, keys %$tab;
  push @Gone_stashes, $tab;
  delete $stem_tab->{"${leaf}::"};
}

# Class builders remember classes by name (Moo's %MAKERS, Moo::Object's
# %NO_BUILD, Role::Tiny's %INFO, Class::Method::Modifiers' cache, ...): a
# test's class Foo must not look built already to the next test that
# declares a Foo. Every global hash loses its keys naming deleted packages;
# these also keep them one level down ($COMPOSED{role}{Foo}).
my @TwoLevel = qw(
  Moo::Role::COMPOSED Role::Tiny::COMPOSED Moo::Role::APPLIED_TO
  Role::Tiny::APPLIED_TO
);

sub _forget_packages {
  my (@pkgs) = @_;
  return unless @pkgs;
  my %gone = map { $_ => 1 } @pkgs;
  no strict "refs";
  _forget_keys(\%{"${_}::"}, @pkgs) for grep { !$gone{$_} && $_ ne "main" } _all_packages();
  for my $name (@TwoLevel) {
    my ($pkg) = $name =~ /^(.*)::/;
    next unless _stash_exists($pkg);
    for my $v (values %{$name}) {
      delete @$v{@pkgs} if ref $v eq "HASH";
    }
  }
  if (defined &Class::MOP::remove_metaclass_by_name) {
    Class::MOP::remove_metaclass_by_name($_) for @pkgs;
  }
  for my $k (keys %INC) {
    (my $p = $k) =~ s{/}{::}g;
    $p =~ s/\.pm\z//;
    delete $INC{$k} if $gone{$p};
  }
}

# Take these keys out of every hash of a package.
sub _forget_keys {
  my ($tab, @keys) = @_;
  for my $k (keys %$tab) {
    next if $k =~ /::\z/ || $k eq "INC" || $k eq "ENV" || $k eq "SIG";
    my $g = $tab->{$k};
    next unless ref \$g eq "GLOB";
    my $h = *{$g}{HASH} or next;
    delete @$h{@keys} unless tied %$h;
  }
}

# main:: entries a test may add and that are deleted again after it
sub _main_names {
  grep { /\A[A-Za-z_]\w*\z/ && !/\A(?:STDIN|STDOUT|STDERR|ARGV|ARGVOUT|ENV|INC|SIG|DATA|_)\z/ }
    keys %main::;
}

# Is there code from another file than the test in these packages (of
# main::, in these names)? Subs that are imported, generated by an eval or
# clones of a closure are also somewhere else, and stay.
sub _others_code {
  my ($test, $main_names, @pkgs) = @_;
  require B;
  my %doomed = map { $_ => 1 } "main", @pkgs;
  no strict "refs";
  for my $pkg ("main", @pkgs) {
    my $tab = \%{"${pkg}::"};
    for my $k ($pkg eq "main" ? @$main_names : keys %$tab) {
      next if $k =~ /::\z/;
      my $g = $tab->{$k};
      my $code = _code_in($g) or next;
      my $cv = B::svref_2object($code);
      next if ref $cv->ROOT eq "B::NULL" || $cv->CvFLAGS & B::CVf_CLONED();
      my $f = $cv->FILE;
      next if !defined $f || $test->{$f} || !(-f $f || -f "$test->{cwd}/$f");
      my $gv = $cv->GV;
      next unless $gv->can("STASH") && $gv->STASH->can("NAME") && $doomed{ $gv->STASH->NAME // "" };
      return "${pkg}::$k is from $f";
    }
  }
  undef
}

# Handlers in %SIG that weren't there before the test, from another file. Not
# those for signals that only come from outside, to stop the run: a test
# library cleans up on Ctrl-C (DBIx::Class's DBICTest), and the tests after
# do as well without that.
sub _others_handler {
  my ($test, $before) = @_;
  require B;
  for my $k (sort keys %SIG) {
    next if $k =~ /\A(?:HUP|INT|QUIT)\z/;
    my $h = $SIG{$k};
    next if !ref $h || ref $h ne "CODE" || ref $before->{$k} && $h == $before->{$k};
    my $f = B::svref_2object($h)->FILE;
    next if !defined $f || $test->{$f} || $f =~ /\A\(eval/ || _taken_back($f);
    return "\$SIG{$k} is from $f";
  }
  undef
}

# An override in CORE::GLOBAL:: that the test's modules installed, such as
# Test::MockFile's open: code compiled after the test would call it, and a
# second load of the module would not install it again. nacre's own (exit,
# --per-test-runs' require) are not the test's.
# Overrides that only pass through to the builtin, as Contextual::Return's
# caller does when there was none before it: key in %INC => [ names ].
# Test::Exception loads Sub::Uplevel, whose caller does more only while
# uplevel() runs. Hook::LexWrap's leaves out the frames of its own wrappers.
my %Passes_through = map { $_ => ["caller"] } qw(Contextual/Return.pm Sub/Uplevel.pm Hook/LexWrap.pm);
sub _others_global {
  my ($before) = @_;
  require B;
  no strict "refs";
  for my $k (sort keys %CORE::GLOBAL::) {
    next unless defined &{"CORE::GLOBAL::$k"};
    my $cv = \&{"CORE::GLOBAL::$k"};
    next if ref $before->{$k} && $before->{$k} == $cv;
    my $f = B::svref_2object($cv)->FILE;
    next if $f =~ m{/Devel/Nacre/[^/]+\.pm\z};
    next if grep { ($INC{$_} // "") eq $f && grep { $_ eq $k } @{ $Passes_through{$_} } } keys %Passes_through;
    return "CORE::GLOBAL::$k is from $f";
  }
  undef
}

# Is this the file of a module whose handlers _reset_handlers takes back? Not
# if it is a version that keeps its state elsewhere, nor if a test library
# loads both modules: which one's __WARN__ handler stays depends on the order.
sub _taken_back {
  my ($f) = @_;
  if (($INC{"Test/NoWarnings.pm"} // "") eq $f) {
    my $v = eval { _pad_vars(\&Test::NoWarnings::clear_warnings) } || {};
    return 0 unless ref $v->{'@WARNINGS'} eq "ARRAY";
  } elsif (($INC{"Carp/Always.pm"} // "") eq $f) {
    # old versions don't keep the classes it is on for
    return 0 unless grep { !/\A__\w+__\z/ } _carp_always_on();
  } else {
    return 0;
  }
  my %libs = _test_libraries();
  # perl asks @INC, and so the hook, only for a path that is relative
  !grep { keys %{ $libs{$_} } > 1 || m{\A\.{0,2}/} } keys %libs
}

# Modules that load Test::NoWarnings or Carp::Always for the tests (a test
# library with `use Test::NoWarnings` in it), or load one that does. They are
# loaded once, so the next test to use one would get no handler, and would
# pass whatever it warns about. Told by their source, in which a statement
# loads the module.
# Returns (key in %INC => { module => 1 }).
my (%Code, %Tests);
my %Loads_it;    # file => { key in %INC => whether a statement of it loads that }
sub _test_libraries {
  my %found;
  for my $module ("Test::NoWarnings", "Carp::Always") {
    (my $own = $module) =~ s{::}{/}g;
    next unless $INC{"$own.pm"};
    my @files = grep {
      # `do` puts the tests in %INC too
      defined $INC{$_} && !ref $INC{$_} && !$Tests{$_} && $INC{$_} ne __FILE__
        && !m{\A(?:\Q$own\E|Test/Builder|Test/More|Test2|Devel/Nacre)(?:/|\.pm\z)}
    } keys %INC;
    my @names = ("$own.pm");
    while (defined(my $k = shift @names)) {
      (my $name = $k) =~ s{/}{::}g;
      $name =~ s/\.pm\z//;
      my $named = qr/(?<![\w:\$\@%&])(?:\Q$name\E|\Q$k\E)(?![\w:])/;
      # only where a statement loads it: a name may be any word (T.pm), and
      # code can look in %INC for a module that it does not load
      $named = qr/(?:^|[;{])\s*(?:use|require|load|extends|with)(?:_\w+)?\b[^;]*?$named|$named['"]?\s*->\s*import\b/m;
      for my $f (@files) {
        next if $f eq $k || $found{$f}{$module};
        my $p = $INC{$f};
        next unless $Loads_it{$p}{$k} //= ($Code{$p} //= _code($p)) =~ $named ? 1 : 0;
        $found{$f}{$module} = 1;
        push @names, $f;
      }
    }
  }
  delete @found{ grep { !%{ $found{$_} } } keys %found };
  %found
}

# A file's source without its pod, comment lines and what follows __END__.
sub _code {
  my $src = _source($_[0]);
  $src =~ s/^__(?:END|DATA)__\b.*//ms;
  $src =~ s/^=[a-zA-Z].*?(?:^=cut\b[^\n]*|\z)//msg;
  $src =~ s/^\s*#.*//mg;
  $src
}

# Between tests, those libraries are taken out of %INC, so that perl looks
# for one again when the next test uses it. It asks this hook, first in @INC,
# which turns on what loading the library would, and has perl load nothing:
# its subs are still there. If a test gets a directory in before the hook,
# perl does load the library again, which turns it on too.
my %Library;    # key in %INC => [ its value, { module => 1 } ]
my $Library_hook = sub {
  my (undef, $k) = @_;
  my $lib = $Library{$k};
  return if !$lib || $INC{$k};
  my %on = %{ $lib->[1] };
  $_->import for sort keys %on;
  # and those that it loads, or that load it
  for my $l (keys %Library) {
    $INC{$l} = $Library{$l}[0] if !exists $INC{$l} && !grep { !$on{$_} } keys %{ $Library{$l}[1] };
  }
  my $src = qq{#line 1 "@{[__FILE__]}"\n1;\n};
  return \$src;
};

sub _hook_first {
  @INC = ($Library_hook, grep { !ref || $_ != $Library_hook } @INC);
}

# Will the hook answer when a test requires this file, rather than perl load
# it again? Devel::Nacre::PerTest asks: what the first load ran still counts.
sub library_hook_answers {
  my ($k) = @_;
  $Library{$k} && !$INC{$k} && ref $INC[0] && $INC[0] == $Library_hook
}

# Not over an entry that a test made: a require that failed leaves undef,
# which perl will not let anything replace.
sub _put_libraries_back {
  exists $INC{$_} or $INC{$_} = $Library{$_}[0] for keys %Library;
}

my $Lib_import;
sub _take_libraries_out {
  _put_libraries_back();
  my %libs = _test_libraries();
  %Library = map { $_ => [ $INC{$_}, $libs{$_} ] } grep { !m{\A\.{0,2}/} } keys %libs;
  return unless %Library;
  delete @INC{ keys %Library };
  return if $Lib_import;
  # `use lib` puts its directories first
  require lib;
  $Lib_import = \&lib::import;
  no warnings "redefine";
  *lib::import = sub {
    &$Lib_import;
    _hook_first() if grep { ref && $_ == $Library_hook } @INC;
    return;
  };
}

# The classes that Carp::Always is turned on for (it and its subclasses).
sub _carp_always_on {
  return () unless $INC{"Carp/Always.pm"} && defined &Carp::Always::import;
  my $on = eval { _pad_vars(\&Carp::Always::import)->{'%OLD_SIG'} };
  ref $on eq "HASH" ? keys %$on : ()
}

# At the end of a test: what Test::NoWarnings's END block would do at the
# end of the process. Before the test's state goes, so that its result is
# the test's.
sub _end_no_warnings {
  no warnings "once";
  return unless $INC{"Test/NoWarnings.pm"} && $Test::NoWarnings::do_end_test;
  eval { Test::NoWarnings::had_no_warnings(); 1 } or print STDERR $@;
}

# After a test: the handlers of Test::NoWarnings and Carp::Always, and what
# they keep, as the next test would find them in a process of its own.
my $No_warnings_import;
sub _reset_handlers {
  my ($carp_before) = @_;
  # unimport puts back the handlers and $Carp::Verbose as they were
  $_->unimport for grep { !$carp_before->{$_} } _carp_always_on();
  return unless $INC{"Test/NoWarnings.pm"} && defined &Test::NoWarnings::make_catcher;
  my $v = eval { _pad_vars(\&Test::NoWarnings::clear_warnings) } || {};
  my $saved = $v->{'@WARNINGS'};
  return unless ref $saved eq "ARRAY";
  @$saved = ();
  no warnings "once";
  $Test::NoWarnings::do_end_test = 0;
  my $early = eval { _pad_vars(\&Test::NoWarnings::import)->{'$EARLY'} };
  $$early = 0 if ref $early eq "SCALAR";
  return if $No_warnings_import;
  # it installs its handler as it loads, and loads once: install it as a
  # test imports it
  $No_warnings_import = \&Test::NoWarnings::import;
  no warnings "redefine";
  *Test::NoWarnings::import = sub {
    $SIG{__WARN__} = Test::NoWarnings::make_catcher($saved) if $Running;
    goto &$No_warnings_import;
  };
}

# Environment variables that changed while the test ran and that it doesn't
# set itself, by the look of it. Not one that names the test, though: a
# module sets that for each script that uses it (Mojolicious::Lite's
# $ENV{MOJO_EXE} ||= caller's file), and the next test is another one.
sub _others_env {
  my ($file, $src, $before) = @_;
  # what it localises is back already
  $src =~ s/\blocal\s*\(?\s*[\$\@%]ENV\b//g;
  return if $src =~ /%ENV\s*=[^~=]|\@ENV\s*\{|\\\s*%ENV/;
  my @changed;
  for my $k (keys %{ { %$before, %ENV } }) {
    my ($old, $new) = ($before->{$k}, $ENV{$k});
    next if defined $old ? defined $new && $old eq $new : !defined $new;
    next if defined $new && index($new, $file) >= 0;
    my $var = qr/\$ENV\s*\{\s*(["']?)\Q$k\E\1\s*\}/;
    next if $src =~ m{$var\s*(?:\|\||//|&&|[.+x])?=(?![=~])}
      || $src =~ /\bdelete\b[^;]*?$var/;
    push @changed, [ $k, $new ];
  }
  @changed
}

# The exit status of code that ended with this in $@: what it gave exit(), or
# 255 if it died, which it says.
sub _status_of {
  my ($e) = @_;
  return $e->code if ref $e && ref $e eq "Devel::Nacre::Mux::Exit";
  return $LastExit // 0 if !ref $e && $e =~ /^Devel::Nacre::Mux::Exit=HASH\(0x[0-9a-f]+\)/;    # exit() in a BEGIN block
  print STDERR $e =~ /\n\z/ ? $e : "$e\n";
  255
}

# END blocks compiled from the test file: run them now, not at the end of
# the batch. Takes and returns the test's exit code, which they see and may
# change as $?.
sub _run_own_end_blocks {
  my ($exit, @names) = @_;
  require B;
  my $av = B::end_av();
  return $exit unless $av->isa("B::AV");
  my %mine = map { $_ => 1 } @names;
  # PL_endav holds the CVs themselves, not references: pick them out
  # through B, then take them out of the real array
  my @cvs = $av->ARRAY;
  my @idx = grep { $cvs[$_]->can("FILE") && $mine{ $cvs[$_]->FILE } } 0 .. $#cvs;
  return $exit unless @idx;
  my @run  = map { $cvs[$_]->object_2svref } @idx;
  my $real = $av->object_2svref;
  splice @$real, $_, 1 for reverse @idx;
  # not local: a child that an END block forks would exit with the old value
  $? = $exit;
  for my $cv (@run) {
    eval { $cv->(); 1 } or $? = _status_of($@);
  }
  $? & 255
}

# A sub's own lexicals (`state` variables included), by name.
sub _pad_vars {
  my ($code) = @_;
  require B;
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

# Process-wide singletons of common frameworks that a test sets up for
# itself on first use and that the next test must not inherit. Each gets the
# packages that go with the test, and main.
sub _reset_frameworks {
  my (@gone) = ("main", @_);
  _reset_mojolicious(@gone);
  _reset_roles(@gone);
  _reset_dbix_class();
  _reset_dancer2(@gone);
  _reset_moose(@gone);
  _reset_type_tiny(@gone);
}

sub _reset_mojolicious {
  my (@gone) = @_;
  if ($INC{"Mojo/Loader.pm"} && defined &Mojo::Loader::_all) {
    # data_section() caches each package's __DATA__ templates by package
    # name in file lexicals: main's are the next test's too
    my $v = eval { _pad_vars(\&Mojo::Loader::_all) } || {};
    delete @$_{@gone} for grep { ref eq "HASH" } @$v{qw(%CACHE %BIN)};
  }
  if ($INC{"Mojo/UserAgent/Server.pm"} && defined &Mojo::UserAgent::Server::app) {
    # Mojolicious::Lite registers the first Lite app of the process as
    # Test::Mojo's default (`state $singleton`), and only if none is set
    my $v = eval { _pad_vars(\&Mojo::UserAgent::Server::app) } || {};
    my $slot = $v->{'$singleton'};
    $$slot = undef if ref $slot eq "SCALAR" || ref $slot eq "REF";
  }
  # servers, connections and timers a test left on the shared loop
  return unless $INC{"Mojo/IOLoop.pm"} && Mojo::IOLoop->can("reset");
  eval { Mojo::IOLoop->reset; 1 } or return;
}

# What `use Moo` or `use Moo::Role` in a test's own package made of it: the
# next test may make a class of main where this one had a role, or skip
# itself as it can't load Moo there.
sub _reset_roles {
  my (@gone) = @_;
  no warnings "once";
  delete @$_{@gone} for \(%Role::Tiny::INFO, %Role::Tiny::APPLIED_TO, %Moo::Role::INFO, %Moo::MAKERS);
}

# DBIx::Class notes the classes that it has loaded, and doesn't ask for one
# again: Devel::Nacre::PerTest would not see that the next test uses it.
sub _reset_dbix_class {
  return unless $INC{"DBIx/Class/AccessorGroup.pm"} && DBIx::Class::AccessorGroup->can("get_component_class");
  my $v = eval { _pad_vars(DBIx::Class::AccessorGroup->can("get_component_class")) } || {};
  my $noted = $v->{'$successfully_loaded_components'};
  $$noted = undef if ref $noted eq "REF";
}

# Dancer2 keeps the apps of the process by name, and gives the next
# `package App; use Dancer2;` the first one's. Those of modules stay.
sub _reset_dancer2 {
  return unless $INC{"Dancer2.pm"} && ref $Dancer2::runner;
  my %gone = map { $_ => 1 } @_;
  my @apps = grep { !$gone{ $_->name } } @{ $Dancer2::runner->apps };
  if (@apps) {
    @{ $Dancer2::runner->apps } = @apps;
    delete @{ $Dancer2::runner->postponed_hooks }{ keys %gone };
  } else {
    undef $Dancer2::runner;
  }
}

sub _reset_moose {
  if (defined &Moose::Util::TypeConstraints::get_type_constraint_registry) {
    # Moose keeps the types of the process by name: those that the test
    # declared, and those that Moose made for its classes
    my %gone = map { $_ => 1 } @_;
    my $reg = Moose::Util::TypeConstraints::get_type_constraint_registry();
    my $all = eval { $reg->type_constraints } || {};
    for my $name (keys %$all) {
      my $from = eval { $all->{$name}->_package_defined_in } // "";
      delete $all->{$name} if $gone{$name} || $gone{$from};
    }
  }
  # a test that has `use Moose` or `use Moose::Role` in main
  Class::MOP::remove_metaclass_by_name("main") if defined &Class::MOP::remove_metaclass_by_name;
}

# Type::Tiny keeps one type registry per package in a file lexical: types a
# test declares in main would clash with the next test's.
sub _reset_type_tiny {
  my (@gone) = @_;
  return unless $INC{"Type/Registry.pm"} && defined &Type::Registry::for_class;
  my $v = eval { _pad_vars(\&Type::Registry::for_class) } || {};
  my $h = $v->{'%registries'};
  delete @$h{@gone} if ref $h eq "HASH";
}

# Before a test: Template::Test holds results back until a test declares its
# plan, and remembers in file lexicals that one did: the next test's results
# would come out before its plan. With a true argument, when no test is left
# for its END block to do anything for: as if there was a plan.
sub _reset_template_test {
  my ($done) = @_;
  return unless $INC{"Template/Test.pm"} && defined &Template::Test::ok;
  my $v = eval { _pad_vars(\&Template::Test::ok) } || {};
  ${ $v->{'$plan_declared'} } = $done ? 1 : 0 if ref $v->{'$plan_declared'} eq "SCALAR";
  @{ $v->{'@results'} } = () if ref $v->{'@results'} eq "ARRAY";
  no warnings "once";
  ($Template::Test::EXTRA, $Template::Test::NO_FLUSH, $Template::Test::PRESERVE) = (0, 0, 0);
}

# Is this one of Template::Test's? Its END block says of a test that has
# nothing to do with it, after one that loaded it, that it was skipped.
sub _uses_template_test {
  my ($src) = @_;
  return 0 unless $INC{"Template/Test.pm"} && defined &Template::Test::ok;
  my $v = eval { _pad_vars(\&Template::Test::ok) } || {};
  my $held = $v->{'@results'};
  $src =~ /\bTemplate::Test\b/ || ref $held ne "ARRAY" || @$held > 0
}

# A test that never declares its plan relies on Template::Test's END block to
# print the plan and results: do now, for this test, what that block would do
# at the end of its process.
sub _end_template_test {
  return unless defined &Template::Test::flush;
  eval { Template::Test::flush(); 1 } or return;
}

# --mux-hook: a module of the suite's own with before_test/after_test
my $Hook = $ENV{NACRE_MUX_HOOK};

# nacre's add-ons with before_test/after_test (Devel::Nacre::PerTest). They
# go inside the suite's hook: what that does to put things back is no test's.
our @Hooks;

sub _hook {
  my ($when, $file) = @_;
  my @hooks = grep { $_ && $_->can($when) } $Hook, @Hooks;
  @hooks = reverse @hooks if $when eq "after_test";
  for my $h (@hooks) {
    eval { $h->$when($file); 1 } or print STDERR "Devel::Nacre::Mux: $h->$when: $@";
  }
}

# To nacre's add-ons only, at points that a suite's hook does not know.
sub _tell {
  my ($when, @args) = @_;
  $_->$when(@args) for grep { $_->can($when) } @Hooks;
}

sub _reset_test_state {
  if ($INC{"Test/Builder.pm"}) {
    my $tb = Test::Builder->new;
    if ($INC{"Test2/API.pm"}) {
      # drop hubs left behind by a test that died inside a subtest
      my $stack = Test2::API::test2_stack();
      pop @$stack while ref $stack eq "Test2::API::Stack" && @$stack > 1;
    }
    $tb->reset;
  } elsif ($INC{"Test2/API.pm"}) {
    my $stack = Test2::API::test2_stack();
    pop @$stack while ref $stack eq "Test2::API::Stack" && @$stack > 1;
    my $hub = $stack->top;
    $hub->reset_state if $hub->can("reset_state");
  }
}

# The packages to delete after a test: those it declared and those that came
# into being with it, nested ones first.
sub _gone {
  my ($declared, $before) = @_;
  my %modules = map { $_ => 1 } grep { defined && !ref && /\.pm\z/ } values %INC;
  my @new  = grep { !$before->{$_} } _all_packages();
  my %gone = map { $_ => 1 } @$declared, grep { _from_test_side($_, \%modules) } @new;
  # classes composed from them (Role::Tiny's Foo__WITH__Role1__AND__Role2)
  $gone{$_} = 1 for grep { /__WITH__/ && grep { $gone{$_} } split /__WITH__|__AND__/ } @new;
  sort { ($b =~ tr/:/:/) <=> ($a =~ tr/:/:/) || $a cmp $b } keys %gone;
}

# The test file, by `do`, from a sub of its own: Want (under
# Contextual::Return) panics with "null list in lastop" when a block or a
# loop of the same sub encloses the `do`.
sub _do_test {
  return eval q{package main; do $Devel::Nacre::Mux::File; die $@ if $@; 1};  ## no critic (ProhibitStringyEval) - in main, without this file's lexicals
}

# What there is before a test, to know what it added and to put back what it
# changed.
sub _state_before {
  my ($src) = @_;
  no strict "refs";
  +{
    declared => [ grep !_has_subs($_), _declared($src) ],
    main     => { map { $_ => 1 } _main_names() },
    pkgs     => { map { $_ => 1 } _all_packages() },
    inc      => { %INC, map { $_ => $Library{$_}[0] } keys %Library },
    env      => {%ENV},
    sig      => {%SIG},
    umask    => umask,
    carp     => { map { $_ => 1 } _carp_always_on() },
    global   => { map { $_ => \&{"CORE::GLOBAL::$_"} } grep { defined &{"CORE::GLOBAL::$_"} } keys %CORE::GLOBAL:: },
  }
}

sub _run_one {
  my ($i, $file, $saved) = @_;
  my $src = _source($file);
  my ($shebang) = $src =~ /\A#!([^\n]*)/;
  my $before = _state_before($src);

  local $0    = $file;
  local @ARGV = ();
  local %ENV  = %ENV;
  # As prove does (PERL_USE_UNSAFE_INC): '.' last. It also lets `do`
  # find "t/foo.t" under that very name.
  local @INC = (@INC, ".");
  _hook_first() if %Library;
  local ($/, $\, $,, $", $;) = ("\n", undef, undef, " ", "\034");
  local $^W = ($shebang && $shebang =~ /\s-\w*w/) ? 1 : $^W;
  local ($@, $!, $_);
  # a new perl starts at 0, whatever the test before this one ran; not
  # local, as exit() in a child the test forks unwinds to here
  $? = 0;

  FindBin::again() if $INC{"FindBin.pm"} && defined &FindBin::again;
  _reset_test_state();
  _reset_template_test();
  _open_data($src);
  _hook(before_test => $file);

  my $t0   = Time::HiRes::time();
  my $exit = _run_file($i, $file, $src, $before, $saved);
  my $secs = Time::HiRes::time() - $t0;

  _hook(after_test => $file);

  _remove_what_it_added($before);
  _put_back($before, $saved);
  my @env = grep({ !exists $before->{inc}{$_} } keys %INC) ? _others_env($file, $src, $before->{env}) : ();
  ($exit, $secs, @env)
}

# Run the file and what its process would do at its end; returns its exit
# status. Ends the process if the test left something that has to stay.
sub _run_file {
  my ($i, $file, $src, $before, $saved) = @_;
  local $Running = 1;
  my $path = $file =~ m{^\.{0,2}/} || !grep({ -e "$_/$file" } grep { !ref } @INC[0 .. $#INC - 1])
    ? $file
    : "./$file";
  local $File = $path;
  $Tests{$path} = 1;
  my $exit = 0;
  if (!-f $file || !-r _) {
    # `do` would quietly return undef; perl itself exits 2
    print STDERR qq{Can't open perl script "$file": } . (-e _ ? "Permission denied" : "No such file or directory") . "\n";
    $exit = 2;
  } elsif (!_do_test()) {
    $exit = _status_of($@);
  }
  # a forked child came back out of the test file: on its own it would have
  # exited here
  CORE::exit($exit) if $$ != $Pid;

  # (before the modules that this test did not ask for are back)
  my $template_test = _uses_template_test($src);
  _tell("test_ran");
  if (defined(my $why = _why_last($before, $saved->{cwd}, $file, $path))) {
    $why =~ s/\s+/ /g;
    print { $saved->{out} } "# nacre-mux $Token last $i $why\n";
    _reset_template_test(1) unless $template_test;
    _tell("tests_done");
    # Devel::Cover and the END blocks do the rest
    CORE::exit($exit & 255);
  }
  $exit = _run_own_end_blocks($exit & 255, $file, $path, "./$file");
  _end_no_warnings();
  _end_template_test() if $template_test;
  # (a child that one of those END blocks forked, and that came back)
  CORE::exit($exit) if $$ != $Pid;
  $exit
}

# Why no other test can run in this process after this one, if so.
sub _why_last {
  my ($before, $cwd, $file, $path) = @_;
  my @names = grep !$before->{main}{$_}, _main_names();
  my %test  = (cwd => $cwd, map { $_ => 1 } $file, $path, "./$file");
  _others_code(\%test, \@names, _gone($before->{declared}, $before->{pkgs}))
    // _others_handler(\%test, $before->{sig}) // _others_global($before->{global})
}

sub _remove_what_it_added {
  my ($before) = @_;
  # standard handles the test tied (to its own classes, deleted below), and
  # DATA: perl keeps $. of a DATA handle it reuses, so the next test's
  # messages would say "<DATA> chunk 3" where on its own they say "chunk 1"
  for my $h (\*STDIN, \*STDOUT, \*STDERR) { untie *$h if tied *$h }
  {
    no strict "refs";
    no warnings;
    close *{"${_}::DATA"} for "main", @{ $before->{declared} };
  }
  delete $main::{$_} for grep !$before->{main}{$_}, _main_names();
  my @gone = _gone($before->{declared}, $before->{pkgs});
  _delete_package($_) for @gone;
  _forget_packages(@gone);
  _reset_frameworks(@gone);
  _reset_handlers($before->{carp});
  _take_libraries_out();
}

sub _put_back {
  my ($before, $saved) = @_;
  my $sig = $before->{sig};
  alarm 0;
  for my $k (keys %SIG) {
    next if $k eq "__WARN__" || $k eq "__DIE__";
    no warnings;
    $SIG{$k} = $sig->{$k} if ($SIG{$k} // "") ne ($sig->{$k} // "");
  }
  $SIG{__WARN__} = $sig->{__WARN__};
  $SIG{__DIE__}  = $sig->{__DIE__};
  umask $before->{umask};
  chdir $saved->{cwd};
  open STDIN,  "<&", $saved->{in};
  open STDOUT, ">&", $saved->{out};
  open STDERR, ">&", $saved->{out};
  select STDOUT;
  STDOUT->autoflush(1);
  STDERR->autoflush(1);
}

sub main {
  my @files = @ARGV;
  require Time::HiRes;
  require IO::Handle;
  # stderr goes where stdout goes, so each test's output stays together
  open STDERR, ">&", \*STDOUT or die "Devel::Nacre::Mux: dup stdout: $!";
  STDOUT->autoflush(1);
  STDERR->autoflush(1);
  my %saved = (cwd => Cwd::getcwd());
  open $saved{out}, ">&", \*STDOUT or die "Devel::Nacre::Mux: dup stdout: $!";
  open $saved{in},  "<&", \*STDIN  or die "Devel::Nacre::Mux: dup stdin: $!";
  $saved{out}->autoflush(1);
  _tell("batch_starts");
  if ($Hook) {
    (my $pm = "$Hook.pm") =~ s{::}{/}g;
    require $pm;
  }
  # nacre's --timeout sends SIGTERM: leave through the END blocks, so that
  # Devel::Cover still writes what the finished tests covered (put back
  # after every test, like the rest of %SIG)
  $SIG{TERM} = sub {
    print { $saved{out} } "# nacre-mux $Token terminated\n";
    CORE::exit(143);
  };

  $Had_subs{$_} = 1 for grep _has_subs($_), _all_packages();
  my $exit = 0;
  for my $i (0 .. $#files) {
    if ($i && defined(my $why = _clash($files[$i]))) {
      $why =~ s/\s+/ /g;
      printf { $saved{out} } "# nacre-mux %s last %d %s\n", $Token, $i - 1, $why;
      _finish();
      CORE::exit($exit & 255);
    }
    print { $saved{out} } "# nacre-mux $Token begin $i\n";
    ($exit, my ($secs, @env)) = _run_one($i, $files[$i], \%saved);
    defined $_->[1] ? $ENV{ $_->[0] } = $_->[1] : delete $ENV{ $_->[0] } for @env;
    printf { $saved{out} } "# nacre-mux %s end %d %d %.6f\n", $Token, $i, $exit, $secs;
  }
  _finish();
  $? = 0;
}

sub _finish {
  _put_libraries_back();
  # the last test's state must not trigger Test::Builder's end-of-run checks
  if ($INC{"Test/Builder.pm"}) {
    _reset_test_state();
    Test::Builder->new->no_ending(1);
  }
  _reset_template_test(1);
  _tell("tests_done");
}

1
