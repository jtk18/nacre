#!/usr/bin/env perl
# Does a test give in a batch what it gives in a perl of its own? Runs small
# suites, one for each thing that Devel::Nacre::Mux puts back or hands on
# between tests, both ways, and compares each test's output (stdout and
# stderr) and exit status. No Devel::Cover, and no nacre: this script does
# what nacre does with a batch that ends early, and goes on in a new process.
#
#   scripts/mux-cases.pl [CASE...]
#
# A case that needs a module which isn't installed is skipped, and says so.
# With NACRE_ALL_CASES=1 that is a failure.
use strict;
use warnings;
use Cwd ();
use File::Basename qw(dirname);
use File::Path qw(mkpath);
use File::Temp ();

my $root = dirname(dirname(Cwd::abs_path(__FILE__)));
my @cases;

# NAME => { FILE => source, ... }, with these options:
#   needs => [ modules ]      skip the case without them
#   ends  => [ [ I, qr/WHY/ ], ... ]  the tests that end their process, and why
#   order => [ files ]        rather than t/*.t, sorted
#   env   => { ... }          for both runs
#   failures => 1             any two statuses but 0 are the same
#   setup => sub { ... }      called in the suite's directory
#   check => sub { my ($alone, $batch) = @_; ... }  true if all is well, in
#                             place of comparing the two
sub suite { my ($name, $files, %o) = @_; push @cases, { %o, name => $name, files => $files } }

require "$root/scripts/mux-cases/$_.pl" for qw(process state frameworks);  ## no critic (RequireBarewordIncludes) - files, not modules

sub write_file {
  my ($file, $src) = @_;
  mkpath(dirname($file));
  open my $fh, ">", $file or die "$file: $!\n";
  print $fh $src;
  close $fh or die "$file: $!\n";
}

# What a command prints, both streams, and its status (128 + the signal)
sub run {
  my (@cmd) = @_;
  defined(my $pid = open my $out, "-|") or die "fork: $!\n";
  if (!$pid) {
    open STDIN,  "<",  "/dev/null" or die $!;
    open STDERR, ">&", \*STDOUT    or die $!;
    exec @cmd or die "$cmd[0]: $!\n";
  }
  my $text = do { local $/; <$out> } // "";
  close $out;
  ($text, $? & 127 ? 128 + ($? & 127) : $? >> 8)
}

# perl adds these to an error that ends it. `do` and `eval` don't, except that
# from 5.38 on `do` adds the first.
sub without_what_perl_adds {
  my ($text) = @_;
  $text =~ s/^(?:Execution of \S+ aborted due to compilation errors|END failed--call queue aborted)\.\n//mg;
  $text
}

my @perl = ($^X, "-I$root/perl/lib", "-Ilib");

# The same for each test of a batch, and which ended their process and why
sub batched {
  my (@files) = @_;
  my (@got, @ends);
  my $after = "";    # what a process says when its last test is over
  for (my $first = 0; $first < @files;) {
    my ($text, $status) = run(@perl, "-MDevel::Nacre::Mux", "-e", "Devel::Nacre::Mux::main()", @files[$first .. $#files]);
    my ($now, $last);
    # (a marker can come after output without a newline)
    for my $part (split /(# nacre-mux T [^\n]*\n)/, $text) {
      my ($what, $i, $rest) = $part =~ /\A# nacre-mux T (\w+) ?(\d*) ?(.*)\n\z/;
      if (!$what) {
        if (defined $now) { $got[$now]{text} .= $part }
        else              { $after .= $part }
      } elsif ($what eq "begin") {
        $now = $first + $i;
        $got[$now] = { text => "", status => $status };
      } elsif ($what eq "end") {
        ($got[$now]{status}) = $rest =~ /^(\d+)/;
        undef $now;
      } elsif ($what eq "last") {
        $last = $now = $first + $i;
        push @ends, [ $last, $rest ];
      } elsif ($what eq "terminated") {
        $got[$now]{terminated} = 1 if defined $now;
      }
    }
    $after .= "(status $status)" if $status && !defined $last;
    $first = defined $last ? $last + 1 : @files;
  }
  # `do` is given ./t/a.t
  $_->{text} = without_what_perl_adds($_->{text} =~ s{(?<= at )\./(?=t/)}{}gr) for grep defined, @got;
  (\@got, \@ends, $after)
}

my $flush = File::Temp->newdir("nacre-mux.XXXXXX", TMPDIR => 1);
write_file("$flush/NacreFlush.pm", 'package NacreFlush; $| = 1; 1;');

my %only = map { $_ => 1 } @ARGV;
my ($failed, $skipped, $ran) = (0, 0, 0);
$ENV{NACRE_MUX_TOKEN}     = "T";
$ENV{PERL_USE_UNSAFE_INC} = 1;       # as nacre and prove set it
delete @ENV{qw(NACRE_MUX_HOOK HARNESS_ACTIVE HARNESS_VERSION PERL5OPT)};

for my $c (@cases) {
  next if %only && !$only{ $c->{name} };
  if (my ($missing) = grep { system("$^X -m$_ -e1 >/dev/null 2>&1") } @{ $c->{needs} || [] }) {
    print "$c->{name}: skipped, no $missing\n";
    $skipped++;
    next;
  }
  $ran++;
  my $dir = File::Temp->newdir("nacre-mux.XXXXXX", TMPDIR => 1);
  chdir $dir or die "$dir: $!\n";
  mkpath([qw(lib t)]);
  write_file($_, $c->{files}{$_}) for keys %{ $c->{files} };
  $c->{setup}->() if $c->{setup};
  local %ENV = (%ENV, %{ $c->{env} || {} });
  my @files = @{ $c->{order} || [ sort grep m{^t/.*\.t$}, keys %{ $c->{files} } ] };
  my @alone;
  for my $file (@files) {
    # stdout and stderr in the order of the prints, as in a batch
    my ($text, $status) = run(@perl, "-I$flush", "-MNacreFlush", $file);
    push @alone, { text => without_what_perl_adds($text), status => $status };
  }
  my ($batch, $ends, $after) = batched(@files);

  my @bad;
  if ($c->{check}) {
    push @bad, "not as expected" unless $c->{check}->(\@alone, $batch);
  } else {
    for my $i (0 .. $#files) {
      for my $what (qw(status text)) {
        next if $what eq "status" && $c->{failures} && $batch->[$i]{status} && $alone[$i]{status};
        push @bad, "$files[$i]: another $what" if ($batch->[$i]{$what} // "none") ne $alone[$i]{$what};
      }
    }
  }
  push @bad, "after the last test: $after" if $after ne "" && !$batch->[-1]{terminated};
  my @want = @{ $c->{ends} || [] };
  push @bad, "processes ended after: " . (join("; ", map "@$_", @$ends) || "none")
    if @want != @$ends || grep { $want[$_][0] != $ends->[$_][0] || $ends->[$_][1] !~ $want[$_][1] } 0 .. $#want;
  chdir "/";
  next unless @bad;
  $failed++;
  print "$c->{name}: FAILED\n", map "  $_\n", @bad;
  for my $i (0 .. $#files) {
    for ([ alone => $alone[$i] ], [ batched => $batch->[$i] ]) {
      my ($how, $r) = @$_;
      print "  --- $files[$i] $how, status ", $r->{status} // "none", "\n", map "  | $_\n", split /\n/, $r->{text} // "";
    }
  }
}
print "mux-cases: ", ($failed ? "FAILED ($failed of $ran)" : "ok, $ran cases"), ($skipped ? ", $skipped skipped" : ""), "\n";
exit($failed || ($skipped && $ENV{NACRE_ALL_CASES}) ? 1 : 0);
