# How a test ends, and what is a test's own in its process.
# (scripts/mux-cases.pl reads this)
use strict;
use warnings;

my $after = qq{print "after: \$?\\n";\n};

suite exits => {
  "t/a.t" => "print qq{a\\n}; exit 3;",
  "t/b.t" => "print qq{b\\n}; exit;",
  "t/c.t" => "\$| = 1; print qq{c\\n}; require POSIX; POSIX::_exit(4);",
  "t/d.t" => "\$| = 1; print qq{d\\n}; use POSIX (); POSIX::_exit(0);",
  "t/e.t" => "BEGIN { print qq{e\\n}; exit 5 } print qq{never\\n};",
  "t/f.t" => "sub f { exit \$_[0] } eval { f(6) }; print qq{never\\n};" =~ s/eval \{ f\(6\) \}/f(6)/r,
  "t/g.t" => "exit 256 + 7;",
  "t/h.t" => "exit undef;",
  "t/i.t" => $after,
};

suite dies => {
  "t/a.t" => "die qq{with a newline\\n};",
  "t/b.t" => "die 'without';",
  "t/c.t" => "print qq{c\\n}; my \$x = ; print 1;",
  "t/d.t" => "die qq{two\\nlines\\n};",
  "t/e.t" => $after,
}, failures => 1;    # perl exits with errno, or 255

suite end_blocks => {
  "t/a.t" => "END { print qq{end a\\n}; exit 4 } print qq{a\\n};",
  "t/b.t" => "END { print qq{end b: \$?\\n}; \$? = 5 } exit 2;",
  "t/c.t" => "END { print qq{last\\n} } END { print qq{first\\n} } print qq{c\\n};",
  "t/d.t" => "END { eval 'BEGIN { exit 6 } 1' or die \$@ } print qq{d\\n};",
  "t/e.t" => "END { \$| = 1; if (my \$p = fork) { waitpid \$p, 0; print 'child: ', \$? >> 8, qq{\\n}; \$? = 0 } else { exit 9 } }",
  "t/f.t" => $after,
};

suite end_block_dies => {
  "t/a.t" => "END { die qq{newline\\n} } print qq{a\\n};",
  "t/b.t" => "END { die 'none' } print qq{b\\n};",
  "t/c.t" => $after,
}, failures => 1;

suite forks => {
  "t/a.t" => "\$| = 1; my \$p = fork; waitpid \$p, 0 if \$p; print \$p ? 'parent: ' . (\$? >> 8) : 'child', qq{\\n};",
  "t/b.t" => "\$| = 1; my \$p = fork; exit 3 unless \$p; waitpid \$p, 0; print \$? >> 8, qq{\\n};",
  "t/c.t" => "\$| = 1; use POSIX (); my \$p = fork; POSIX::_exit(4) unless \$p; waitpid \$p, 0; print \$? >> 8, qq{\\n};",
  "t/d.t" => "\$| = 1; my \$p = fork; die qq{child\\n} unless \$p; waitpid \$p, 0; print \$? ? qq{failed\\n} : qq{passed\\n};",
  # (an exit in a child ends it, whatever is around)
  "t/e.t" => "\$| = 1; my \$p = fork; if (!\$p) { eval { exit 5 }; print qq{went on\\n}; exit 0 } waitpid \$p, 0; print \$? >> 8, qq{\\n};",
  "t/f.t" => "\$| = 1; use POSIX (); my \$p = fork; if (!\$p) { eval { POSIX::_exit(5) }; print qq{went on\\n}; exit 0 } waitpid \$p, 0; print \$? >> 8, qq{\\n};",
  "t/g.t" => $after,
};

suite no_such_file => { "t/a.t" => "print qq{a\\n};", "t/z.t" => $after },
  order => [qw(t/a.t t/none.t t/z.t)];

suite unreadable => { "t/a.t" => "print qq{a\\n};", "t/b.t" => "print qq{b\\n};", "t/z.t" => $after },
  setup => sub { chmod 0, "t/b.t" }, failures => 1;

# --timeout sends SIGTERM: the END blocks run, and nacre is told
suite terminated => {
  "t/a.t" => "print qq{a\\n};",
  "t/b.t" => "print qq{b\\n}; kill TERM => \$\$; sleep 5; print qq{never\\n};",
}, check => sub {
  my ($alone, $batch) = @_;
  $batch->[0]{text} eq "a\n" && $batch->[1]{text} eq "b\n" && $batch->[1]{terminated} && $batch->[1]{status} == 143
};

suite data => {
  "t/a.t" => "print while <DATA>; print qq{line \$.\\n};\n__END__\none\ntwo\n",
  "t/b.t" => "package In; print while <In::DATA>;\npackage main;\n__END__\r\nin a package\n" =~ s/In::DATA/main::DATA/r,
  "t/c.t" => "print while <DATA>; warn 'c';\n__DATA__\nthree\nfour\n",
  "t/d.t" => "print defined fileno DATA ? qq{open\\n} : qq{none\\n}; warn 'd';\n",
  "t/e.t" => "print scalar <DATA>;\n__END__\nfive\nnot read\n",
  "t/f.t" => "print scalar <DATA>;\n__END__\nsix\n",
};

suite own_variables => {
  "t/a.t" => <<'EOT',
print "$0 @ARGV\n"; $0 = "changed"; @ARGV = (1, 2);
$/ = undef; $, = "-"; $\ = "!\n"; $" = "+"; $; = "x"; $| = 1; $_ = "left"; $@ = "left"; $! = 2;
$ENV{NACRE_T} = "a"; umask 0; chdir "/"; alarm 100; open our $null, ">", "/dev/null"; my $keep = $null; select $keep; push @INC, "nowhere";
$SIG{ALRM} = sub { }; $SIG{__WARN__} = sub { }; $SIG{__DIE__} = sub { print "handler\n" };
our $left = 1; our @left = 1; sub left { 1 }
EOT
  "t/b.t" => <<'EOT',
no strict; print "$0 @ARGV\n"; print "a", "b", "\n"; my @l = (1, 2); print "@l\n";
print defined $_ ? "set" : "unset", " [$@] ", $! + 0, "\n";
print $ENV{NACRE_T} // "none", " ", umask, " ", alarm(0), "\n";
print -e "t/b.t" ? "here\n" : "elsewhere\n"; print scalar(grep { $_ eq "nowhere" } @INC), "\n";
print join(",", map { defined $SIG{$_} ? $_ : () } qw(ALRM __WARN__ __DIE__)), "\n"; warn "seen\n";
print defined $left || @left || defined &left ? "left\n" : "gone\n";
EOT
};

suite ties => {
  "t/a.t" => <<'EOT',
package Tie; sub TIEHANDLE { bless [] } sub PRINT { 1 } sub WRITE { 1 } sub READLINE { "tied\n" } sub UNTIE { }
package main; tie *STDOUT, "Tie"; tie *STDERR, "Tie"; tie *STDIN, "Tie"; print "hidden\n";
EOT
  "t/b.t" => "print tied *STDOUT ? 1 : 0, qq{\\n}; warn qq{seen\\n}; print defined(<STDIN>) ? qq{input\\n} : qq{eof\\n};",
  "t/c.t" => "close STDOUT; close STDERR; close STDIN;",
  "t/d.t" => "print qq{out\\n}; warn qq{err\\n}; print defined fileno STDIN ? 1 : 0, qq{\\n}; \$| = 0; STDERR->autoflush(0);",
  "t/e.t" => "print qq{out\\n}; warn qq{err\\n}; print qq{out\\n};",
};

# nothing of the last test's is left for the end of the process
suite last_fails => { "t/a.t" => "print qq{a\\n};", "t/b.t" => "use Test::More tests => 3; ok 1; exit 9;" }, 
  check => sub { my (undef, $batch) = @_; $batch->[1]{status} == 9 && $batch->[1]{text} eq "1..3\nok 1\n" };

suite shebang => {
  "t/a.t" => "#!/usr/bin/perl -w\nmy \$x; my \$y = qq{\$x}; print \$^W, qq{\\n};",
  "t/b.t" => "#!/usr/bin/perl\nmy \$x; my \$y = qq{\$x}; print \$^W, qq{\\n};",
  "t/c.t" => "#!perl -Tw\nprint \$^W, qq{\\n};" =~ s/-Tw/-w/r,
};

suite find_bin => {
  "t/a.t"     => "use FindBin; print \$FindBin::Bin =~ m{([^/]+)\$}, qq{\\n};",
  "t/sub/b.t" => "use FindBin; print \$FindBin::Bin =~ m{([^/]+)\$}, qq{\\n};",
};

# `do` looks through @INC: never at another file of that name
suite same_name => { "lib/t/a.t" => "print qq{the wrong one\\n};", "t/a.t" => "print qq{a\\n};", "t/b.t" => $after };

my $test2 = 'use Test2::API qw(context); sub ok1 { my $c = context(); $c->ok(1, "one"); $c->release } sub plan1 { my $c = context(); $c->plan(1); $c->release } plan1(); ok1();';
suite test2_without_builder => {
  "t/a.t" => $test2,
  "t/b.t" => "$test2 use Test2::Hub; Test2::API::test2_stack()->push(Test2::Hub->new); use POSIX (); POSIX::_exit(0);",
  "t/c.t" => $test2,
};

suite builder_left_in_subtest => {
  "t/a.t" => "use Test::More; \$| = 1; plan tests => 1; ok 1; Test2::API::test2_stack()->push(Test2::Hub->new); require POSIX; POSIX::_exit(0);",
  "t/b.t" => "use Test::More tests => 1; ok 1, 'its own';",
};

suite hook => {
  "lib/Hk.pm" => "package Hk; our \$n = 0; sub before_test { print qq{# before \$_[1]\\n}; die qq{oops\\n} if \$_[1] =~ /b/ } sub after_test { \$n++ } 1;",
  "t/a.t" => "print qq{a\\n};",
  "t/b.t" => "print qq{b\\n};",
  "t/c.t" => "print qq{\$Hk::n\\n};",
}, env => { NACRE_MUX_HOOK => "Hk" }, check => sub {
  my (undef, $batch) = @_;
  $batch->[0]{text} eq "# before t/a.t\na\n" && $batch->[1]{text} =~ /oops\nb\n/ && $batch->[2]{text} eq "# before t/c.t\n2\n"
};

# what the suite's hook overrides is no test's
suite hook_overrides => {
  "lib/HkT.pm" => "package HkT; BEGIN { *CORE::GLOBAL::time = sub { 42 } } 1;",
  "t/a.t" => "print qq{a\\n};",
  "t/b.t" => "print qq{b\\n};",
}, env => { NACRE_MUX_HOOK => "HkT" };

1;
