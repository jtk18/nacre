# Notes about setup

1. `dnf install cpan perl-Devel-Peek perl-open.noarch`
1. `cpan App::cpanminus`
1. `cpanm B::COW`
1. `cpanm Devel::Cover`
1. `cpanm Devel::Trace`
1. `cpanm Test2::Suite`


## macOS (system perl)

* Devel::Cover, Test2::Suite and JSON::MaybeXS from `cpanm` (into `~/perl5` with local::lib).
* The corpus script installs CPAN test dependencies into `corpus/local`, not `~/perl5`.
* Building XS modules against `/usr/bin/perl` can fail at link time with
  `tapi error: ... unknown architecture arm64e.x1-macos`. That happens when the
  newest Command Line Tools SDK is newer than the linker. `scripts/corpus.sh`
  sets `ARCHFLAGS="-arch arm64"`. Also point `SDKROOT` at an older SDK, e.g.:

      export SDKROOT=/Library/Developer/CommandLineTools/SDKs/MacOSX26.5.sdk

## Checking nacre against Devel::Cover

    make corpus      # download + build the CPAN corpus, collect coverage (slow, once)
    make compare     # nacre vs `cover` on every corpus dist and fixture scenario
    make bench       # collation scaling benchmark
