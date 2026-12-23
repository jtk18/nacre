package Devel::Nacre::SonarOut;

# For comparisons only (`nacre compare`, scripts/compare.sh).
# Devel::Cover::Report::SonarGeneric always writes cover_db/sonar_generic.xml
# under the current directory (it ignores the database path and -outputdir),
# and `cover` has to run in the source tree. This sends the file to
# $NACRE_SONAR_OUT instead, so the tree's own cover_db is left alone:
#
#   NACRE_SONAR_OUT=/tmp/x.xml perl -MDevel::Nacre::SonarOut "$(command -v cover)" \
#     -report SonarGeneric some_db
use strict;
use warnings;
require Devel::Cover::Report::SonarGeneric;
require Path::Tiny;

my $out = $ENV{NACRE_SONAR_OUT}
  or die "Devel::Nacre::SonarOut: set NACRE_SONAR_OUT\n";
no warnings "redefine";
*Devel::Cover::Report::SonarGeneric::path = sub {
  Path::Tiny::path($_[0] eq "cover_db/sonar_generic.xml" ? $out : @_);
};

1
