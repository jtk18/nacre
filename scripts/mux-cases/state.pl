# Packages, environment and overrides that a test or its modules leave.
# (scripts/mux-cases.pl reads this)
use strict;
use warnings;

# (Made stays: nothing says that an eval of the test's made it)
suite packages => {
  "t/a.t" => <<'EOT',
package Foo; our $x = 1; sub new { bless {}, shift } package Foo::Bar::Baz; sub f { 1 } package Foo::Bar; our @ISA = "Foo";
package main; print Foo::Bar->new->isa("Foo") ? "isa\n" : "not\n"; eval 'package Made; sub g { 2 } 1' or die; print Made->g, "\n";
eval qq{#line 1 "no-such-file.t"\npackage Nowhere; sub h { 3 } 1} or die; print Nowhere->h, "\n";
EOT
  "t/b.t" => <<'EOT',
package Foo; sub other { 1 } package main;
print join(",", map { $_->can("new") || $_->can("f") ? $_ : () } qw(Foo Foo::Bar Foo::Bar::Baz)), "\n";
print defined $Foo::x ? "left\n" : "gone\n";
EOT
};

# a package of a test's whose name is the start of a module's
suite nested_in_ours => {
  "lib/Outer/In.pm" => "package Outer::In; sub f { 'module' } 1;",
  "t/a.t" => "package Outer; sub g { 1 } package main; require Outer::In; print Outer->g, Outer::In->f, qq{\\n};",
  "t/b.t" => "use Outer::In; print Outer::In->f, Outer->can('g') ? 'left' : '', qq{\\n};",
};

suite clash => {
  "lib/Mod.pm"  => "package Mod; sub f { 1 } package Mod::Inner; sub g { 1 } 1;",
  "t/a.t" => "use Mod; print Mod->f, qq{\\n};",
  "t/b.t" => "package Mod; sub h { 2 } package main; print Mod->can('f') ? 'left' : 'own', qq{\\n};",
  "t/c.t" => "use Mod; print Mod->f, qq{\\n};",
  "t/d.t" => "package Mod::Inner; sub i { 2 } package main; print Mod::Inner->can('g') ? 'left' : 'own', qq{\\n};",
  "t/e.t" => "use Mod; print Mod->f, qq{\\n};",
  "t/f.t" => "use Mod;\n{ package Mod; no warnings; sub f2 { 4 } } print Mod->f2, qq{\\n};",
}, ends => [ [ 0, qr/declares Mod, which is loaded from/ ], [ 2, qr/declares Mod::Inner, which a module has defined/ ] ];

suite scripts => {
  "helper.pl" => "sub helper { 'helped' } 1;",
  "t/a.t" => "require './helper.pl'; print helper(), qq{\\n};",
  "t/b.t" => "require './helper.pl'; print helper(), qq{\\n};",
  "t/c.t" => "print defined &helper ? 1 : 0, qq{\\n};",
}, ends => [ [ 0, qr/^main::helper is from/ ], [ 1, qr/^main::helper is from/ ] ];

# (a sub that nothing has called or taken a reference to has no glob of its own)
suite scripts_uncalled => {
  "helper.pl" => "sub helper { 'helped' } 1;",
  "t/a.t" => "require './helper.pl'; print qq{a\\n};",
  "t/b.t" => "require './helper.pl'; print helper(), qq{\\n};",
}, ends => [ [ 0, qr/^main::helper is from/ ], [ 1, qr/^main::helper is from/ ] ];

suite environment => {
  "lib/Env1.pm" => "package Env1; \$ENV{NACRE_E1} = 'set'; delete \$ENV{NACRE_GONE}; \$ENV{NACRE_FILE} = \$0; \$ENV{NACRE_E4} = 'mod'; \$ENV{NACRE_E5} = 'mod'; 1;",
  "t/a.t" => "use Env1; \$ENV{NACRE_E4} = 'test'; \$ENV{NACRE_E5} ||= 1; print \$ENV{NACRE_E1}, qq{\\n};",
  "t/b.t" => "use Env1; print join(',', map { \$_ // 'none' } \@ENV{qw(NACRE_E1 NACRE_GONE)}), qq{\\n};",
  "lib/Env2.pm" => "package Env2; \$ENV{NACRE_E2} = 'set'; 1;",
  "t/c.t" => "use Env2; local \$ENV{NACRE_E6} = 1; my \$e = \\%ENV; print \$ENV{NACRE_E2}, qq{\\n};",
  "lib/Env3.pm" => "package Env3; \$ENV{NACRE_E3} = 'set'; 1;",
  "t/d.t" => "use Env3; delete \$ENV{NACRE_E3}; print \$ENV{NACRE_E3} // 'none', qq{\\n};",
  "t/e.t" => "print \$ENV{NACRE_E4} // 'none', \$ENV{NACRE_FILE} // 'none', \$ENV{NACRE_E3} // 'none', qq{\\n};",
}, env => { NACRE_GONE => "here" };

suite handlers => {
  "lib/Hand.pm" => "package Hand; \$SIG{__WARN__} = sub { print qq{caught \@_} }; 1;",
  "lib/Usr.pm"  => "package Usr; \$SIG{INT} = sub { exit 1 }; 1;",
  "t/a.t" => "use Usr; print qq{a\\n};",
  "t/b.t" => "use Hand; warn qq{b\\n};",
  "t/c.t" => "use Hand; warn qq{c\\n};",
  "t/d.t" => "warn qq{d\\n};",
}, ends => [ [ 1, qr/^\$SIG\{__WARN__\} is from/ ], [ 2, qr/^\$SIG\{__WARN__\} is from/ ] ];

suite builtin_overrides => {
  "lib/Tm.pm" => "package Tm; BEGIN { *CORE::GLOBAL::time = sub { 42 } } 1;",
  "t/a.t" => "use Tm; print eval 'time', qq{\\n};",
  "t/b.t" => "print eval('time') > 42 ? qq{real\\n} : qq{mocked\\n};",
}, ends => [ [ 0, qr/^CORE::GLOBAL::time is from/ ] ];

# versions that keep their state where nacre can't find it: nothing to put
# back, so the process ends
suite old_versions => {
  "lib/Carp/Always.pm" => "package Carp::Always; sub import { } \$SIG{__DIE__} = sub { print qq{always: \@_} }; 1;",
  "lib/Test/NoWarnings.pm" => <<'EOT',
package Test::NoWarnings; our $do_end_test = 0; my @other; sub clear_warnings { @other = () } sub had_no_warnings { }
sub make_catcher { } $SIG{__WARN__} = sub { print "kept: @_" }; 1;
EOT
  "t/a.t" => "use Carp::Always; eval { die qq{a\\n} };",
  "t/b.t" => "use Test::NoWarnings; warn qq{b\\n};",
  "t/c.t" => "use Test::NoWarnings; warn qq{c\\n};",
  "t/d.t" => "warn qq{d\\n}; eval { die qq{d\\n} };",
}, ends => [ [ 0, qr/__DIE__/ ], [ 1, qr/__WARN__/ ], [ 2, qr/__WARN__/ ] ];

# a test library that turns Carp::Always on, and tests that `use lib` first
my $lib_test = "use lib 't/lib'; use TLib; sub f { die 'here' } eval { f(1) }; print \$@ =~ /called at/ ? qq{trace\\n} : qq{plain\\n};";
suite carp_always => {
  "t/lib/TLib.pm" => "package TLib; use Carp::Always; 1;",
  "t/lib/TOther.pm" => "package TOther; use TLib; 1;",
  "t/a.t" => $lib_test,
  "t/b.t" => $lib_test,
  "t/c.t" => "sub f { die 'here' } eval { f(1) }; print \$@ =~ /called at/ ? qq{trace\\n} : qq{plain\\n};",
  "t/d.t" => "use Carp::Always; sub f { die 'here' } eval { f(1) }; print \$@ =~ /called at/ ? qq{trace\\n} : qq{plain\\n};",
  "t/e.t" => $lib_test =~ s/TLib/TOther/r,
  "t/f.t" => $lib_test,
}, needs => ["Carp::Always"];

suite no_warnings => {
  "t/lib/NLib.pm" => "package NLib; use Test::NoWarnings; 1;",
  "t/a.t" => "use lib 't/lib'; use Test::More tests => 2; use NLib; ok 1;",
  "t/b.t" => "use Test::More tests => 1; use NLib; ok 1; warn qq{seen\\n};" =~ s/use NLib; //r,
  "t/c.t" => "use lib 't/lib'; use Test::More tests => 2; use NLib; ok 1;",
  "t/d.t" => "use Test::More tests => 2; use Test::NoWarnings; ok 1;",
  "t/e.t" => "use Test::More tests => 1; use Test::NoWarnings ':early'; ok 1; \$Test::NoWarnings::do_end_test = 0;",
}, needs => ["Test::NoWarnings"];

1;
