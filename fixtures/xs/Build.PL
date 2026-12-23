use strict;
use warnings;
use Module::Build;

Module::Build->new(
  module_name          => "Nacre::XSFixture",
  license              => "mit",
  dist_author          => "nacre",
  dist_abstract        => "XS code for scripts/xs.sh",
  xs_files             => { "XSFixture.xs" => "lib/Nacre/XSFixture.xs" },
  extra_compiler_flags => ["-DNACRE_FIXTURE"],
)->create_build_script;
