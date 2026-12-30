# What frameworks keep for a whole process.
# (scripts/mux-cases.pl reads this)
use strict;
use warnings;

sub mojo { my ($text) = @_; <<"EOT" }
use Mojolicious::Lite -signatures; use Test::More; use Test::Mojo; use Mojo::IOLoop;
app->log->level("fatal"); get "/" => "index"; my \$t = Test::Mojo->new;
\$t->get_ok("/")->status_is(200)->content_like(qr/$text/); Mojo::IOLoop->recurring(1000 => sub { });
done_testing;
__DATA__
@@ index.html.ep
<p>$text</p>
EOT
suite mojolicious => { "t/a.t" => mojo("first"), "t/b.t" => mojo("second"), "t/c.t" => "use Mojo::Base -strict; use Test::More; is ref(Mojo::IOLoop->singleton), 'Mojo::IOLoop'; done_testing;" =~ s/use Test/use Mojo::IOLoop; use Test/r },
  needs => [qw(Mojolicious Test::Mojo)];

sub dancer { my ($text) = @_; <<"EOT" }
package App; use Dancer2; set logger => "Null"; get "/" => sub { "$text" };
package main; use Test::More tests => 2; use Plack::Test; use HTTP::Request::Common;
is(scalar(\@{ Dancer2->runner->apps }), 1); is(Plack::Test->create(App->to_app)->request(GET "/")->content, "$text");
EOT
suite dancer2 => { "t/a.t" => dancer("first"), "t/b.t" => dancer("second") }, needs => [qw(Dancer2 Plack::Test)];
# and an app of a module, which stays
suite dancer2_module => {
  "lib/ModApp.pm" => "package ModApp; use Dancer2; set logger => 'Null'; get '/' => sub { 'module' }; 1;",
  "t/a.t" => "use ModApp;\n" . dancer("first") =~ s/, 1\);/, 2);/r,
  "t/b.t" => "use ModApp;\n" . dancer("second") =~ s/, 1\);/, 2);/r,
}, needs => [qw(Dancer2 Plack::Test)];

# a timer that a test leaves on the shared loop
suite mojo_loop => {
  "t/a.t" => "use Mojo::IOLoop; Mojo::IOLoop->recurring(0 => sub { print qq{left\\n} }); print qq{a\\n};",
  "t/b.t" => "use Mojo::IOLoop; Mojo::IOLoop->timer(0.02 => sub { Mojo::IOLoop->stop }); Mojo::IOLoop->start; print qq{b\\n};",
}, needs => ["Mojolicious"];

suite type_tiny => {
  map { ("t/$_.t" => "use Test::More tests => 1; use Type::Registry qw(t); use Types::Standard qw(Int Str); t->add_type(" . ($_ eq "a" ? "Int" : "Str") . ", 'Thing'); is t('Thing')->name, '" . ($_ eq "a" ? "Int" : "Str") . "';") } qw(a b)
}, needs => ["Type::Tiny"];

suite template_toolkit => {
  "t/a.t" => "use Template::Test; ntests(2); ok(1); ok(1);",
  "t/b.t" => "use Template::Test; ok(1); ok(1); ok(1);",
  "t/c.t" => "use Template::Test; \$Template::Test::EXTRA = 1; test_expect(\\*DATA); ok(1);\n__DATA__\n-- test --\n[% 1 + 1 %]\n-- expect --\n2\n",
  "t/d.t" => "use Template::Test; test_expect(\\*DATA);\n__DATA__\n-- test --\n[% 1 + 2 %]\n-- expect --\n3\n",
  "t/e.t" => "print qq{1..1\\nok 1\\n};",
}, needs => ["Template::Test"];

# and when another test ends the process
suite template_toolkit_ends => {
  "helper.pl" => "sub helper { 1 } 1;",
  "t/a.t" => "use Template::Test; ntests(1); ok(1);",
  "t/b.t" => "require './helper.pl'; print qq{1..1\\nok 1\\n};",
  "t/c.t" => "require './helper.pl'; use Template::Test; ok(1); ok(1);",
  "t/d.t" => "print qq{1..1\\nok 1\\n};",
}, needs => ["Template::Test"], ends => [ [ 1, qr/helper is from/ ], [ 2, qr/helper is from/ ] ];

suite moo => {
  "lib/MyRole.pm" => "package MyRole; use Moo::Role; sub r { 'role' } 1;",
  "lib/TinyRole.pm" => "package TinyRole; use Role::Tiny; sub tr1 { 'tiny' } 1;",
  "t/a.t" => "package K; use Moo; with 'MyRole'; has x => (is => 'ro');\npackage K2; use Role::Tiny::With; with 'TinyRole';\npackage main; print K->new(x => 1)->x, K->r, K2->tr1, qq{\\n}; eval 'package Only; use Moo; 1'; print Only->new ? 1 : 0, qq{\\n};",
  "t/b.t" => "package K; use Moo; with 'MyRole'; has y => (is => 'ro');\npackage main; print K->new(y => 2)->y, K->r, K->can('x') ? 'left' : '', qq{\\n}; my \$o = Moo::Role->create_class_with_roles('K', 'MyRole'); print \$o->r, qq{\\n};",
  "t/c.t" => "package K2; use Role::Tiny; sub z { 1 } package Only; use Moo::Role;\npackage main; print Role::Tiny->is_role('K2') ? 1 : 0, qq{\\n};",
  "t/d.t" => "package K;\nuse Moo; has w => (is => 'ro');\npackage main; my \$o = Moo::Role->create_class_with_roles('K', 'MyRole') if require Moo::Role; print \$o->can('y') ? 'left' : 'own', qq{\\n};",
  "t/e.t" => "package K3;\nuse Role::Tiny::With; with 'TinyRole';\npackage main; print Role::Tiny::does_role('K3', 'TinyRole') ? 1 : 0, qq{\\n};",
  "t/f.t" => "package K3;\nsub new { }\npackage main; require Role::Tiny; print Role::Tiny::does_role('K3', 'TinyRole') ? 1 : 0, qq{\\n};",
}, needs => [qw(Moo Role::Tiny)];

suite moose => {
  map({ ("t/$_->[0].t" => <<"EOT") } [ "a", "< 5", 1 ], [ "b", "< 50", 20 ]),
use Moose::Util::TypeConstraints; subtype "Small", as "Int", where { \$_ $_->[1] };
package K; use Moose; has $_->[0] => (is => "ro", isa => "Small");
package main; print K->new($_->[0] => $_->[2])->${\"$_->[0]"}, K->can("a") && K->can("b") ? "left" : "", "\n";
eval "package Only; use Moose; 1" or die; print Only->new ? 1 : 0, "\n";
EOT
}, needs => ["Moose"];

# DBIx::Class notes the classes it has loaded. A stand-in that says when it
# has not.
suite dbix_class => {
  "lib/DBIx/Class/AccessorGroup.pm" => <<'EOT',
package DBIx::Class::AccessorGroup; use feature "state";
sub get_component_class { my (undef, $c) = @_; state $successfully_loaded_components;
  $successfully_loaded_components->{$c} ||= do { print "looks for $c\n"; 1 } } 1;
EOT
  map { ("t/$_.t" => "use DBIx::Class::AccessorGroup; DBIx::Class::AccessorGroup->get_component_class('X') for 1, 2;") } qw(a b)
};

1;
