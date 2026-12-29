package Devel::Nacre::Cover;

# Load Devel::Cover and nacre's add-ons to it with one switch:
#
#   perl -MDevel::Nacre::Cover=Devel::Cover+ADDON[=ARG]+...,OPTIONS t/x.t
#
# where OPTIONS are Devel::Cover's. It must be one, for every -M is a `use`
# at line 0 of the script, and Devel::Cover counts what is in it: three
# statements and a sub, all covered. Another -M for each add-on gave a test
# file that much more than `prove` with -MDevel::Cover does.

use strict;
use warnings;
use Cwd ();

our $VERSION = "0.01";

sub import {
  my (undef, $modules, @options) = @_;
  my ($cover, @addons) = split /\+/, $modules // "";
  die "usage: -MDevel::Nacre::Cover=Devel::Cover+ADD::ON,OPTIONS\n"
    unless ($cover // "") eq "Devel::Cover";
  require Devel::Cover;
  Devel::Cover->import(@options);

  # Never report on nacre's own modules: they may be in a directory that
  # Devel::Cover doesn't know is a library. %Devel::Cover::Files caches
  # whether to collect a file, by its name as compiled and as reported, which
  # is relative to -dir if the file is below that (as with a $TMPDIR in the
  # project). Devel::Cover's import has emptied it, so not before.
  my $dir = Cwd::getcwd();
  for my $i (0 .. $#options - 1) {
    $dir = $options[ $i + 1 ] if $options[$i] =~ /^-dir/;
  }
  (my $lib = __FILE__) =~ s{Cover\.pm\z}{};
  for my $name (qw( Accel Cover ForkCheck Mux Parts PerTest SonarOut StableOrder )) {
    my $file = "$lib$name.pm";
    my $abs  = Cwd::abs_path($file) // $file;
    (my $rel = $abs) =~ s{^\Q$dir\E/}{};
    $Devel::Cover::Files{$_} = 0 for $file, $abs, $rel;
  }

  for (@addons) {
    my ($addon, @arg) = split /=/;
    (my $pm = "$addon.pm") =~ s{::}{/}g;
    require $pm;
    $addon->import(@arg) if $addon->can("import");
  }
}

1
