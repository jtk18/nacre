# Contributing to nacre

Thanks for helping. Bug reports, `report.md` files from `nacre compare` on
real suites, and pull requests are all welcome.

## The rule

nacre's output must be **identical to `cover`'s**. Every change to reading,
merging or reporting is checked by running `cover` and nacre on the same
database and comparing what they produce. If you find a database where they
differ, that's a bug, even if nacre's answer looks more sensible.

## Setup

You need Rust (stable) and a perl with Devel::Cover:

```sh
cpanm Devel::Cover JSON::MaybeXS
cpanm Devel::Cover::Report::SonarGeneric@0.7   # for the SonarQube comparisons
cargo build --release
```

CI tests Devel::Cover 1.51 and 1.52, perl 5.34, 5.38 and 5.44, and both
JSON::MaybeXS backends: Cpanel::JSON::XS, which a fresh install picks, and
JSON::XS. One of the 5.34s is built with threads. To try the JSON::XS backend
locally while Cpanel::JSON::XS is installed, set `PERL5OPT=-mJSON::XS`.

## Checks

| command | what it does | time |
|---|---|---|
| `cargo test` | unit tests, and golden tests on a checked-in database | seconds |
| `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check` | lint, formatting (CI enforces both) | seconds |
| `scripts/fixtures.sh` | `cover` vs nacre on the fixture distribution, 20 comparisons | about a minute |
| `scripts/xs.sh` | `cover -test` vs `nacre cover -test` on a distribution with XS code, gcov included | seconds |
| `scripts/batches.sh` | batches report what ran, and give the verdicts of a process per test | seconds |
| `scripts/mux-cases.pl` | a test prints and exits in a batch as it does on its own: a small suite for each thing that is put back between tests. Skips those whose modules aren't installed | seconds |
| `scripts/per-test-cases.sh` | `--per-test-runs` on small suites with awkward ways of loading code | seconds |
| `perlcritic perl/lib scripts packaging` | the Perl code, by the rules in `.perlcriticrc` (needs Perl::Critic; CI enforces it, with App::fperlcritic for speed) | seconds |
| `scripts/per-test-runs.sh` | `--per-test-runs`: what each batched test ran and loaded, against a process per test | seconds |
| `make corpus` | download 16 pinned CPAN distributions, install their test dependencies into `corpus/local`, and collect Devel::Cover data for each | about 3 minutes on 16 cores, once |
| `make compare` | the fixtures, then `cover` vs nacre on every corpus distribution | a few minutes |
| `make bench` | collation time and memory as Type-Tiny's runs are replicated 1–20x | a few minutes |
| `make accel-check` | the accelerator's exactness, checked in every test process | about 15 minutes |
| `make profile` | where Devel::Cover's collection time goes | slow |

CI runs `cargo test`, clippy, fmt, perlcritic and all the scripts above, from
`scripts/fixtures.sh` to `scripts/per-test-runs.sh`, on every push and pull
request. The corpus comparison runs weekly and on demand
(`.github/workflows/corpus.yml`).

What `scripts/compare.sh` requires to call two outputs the same is described
in [docs/DESIGN.md](docs/DESIGN.md), under "How it's verified". When a
comparison fails, the differing files are in `corpus/fixtures/<scenario>/compare`
or `/tmp/nacre-compare-<Dist>`. CI uploads them as an artifact.

## Adding a test case

- **A Perl construct:** add it to `fixtures/convoluted` (a module under
  `lib/Nacre/Fixture/` and a test under `t/`). Every scenario picks it up.
- **A way of running tests or calling `cover`:** add a scenario to
  `scripts/fixtures.sh`.
- **A golden test** (`tests/golden.rs`) doesn't need perl at all. Regenerate
  its expected files only from `cover`'s own output, as described at the top
  of that file.

## Pitfalls

- Don't run `perl -MDevel::Cover` in the repository root: it writes a
  `cover_db/` there.
- The scripts put `corpus/local/lib/perl5` *in front of* your `PERL5LIB`.
  If you run a corpus distribution's tests by hand, do the same, or its
  dependencies won't be found.
- nacre's Perl modules (`perl/lib`) are compiled into the binary. Rebuild
  after changing them.
- Devel::Cover's database isn't deterministic under parallel runs (see
  "quirks" in docs/DESIGN.md). Compare collectors with the fork check
  (`nacre test --check-accel`), not by diffing two runs.
- **macOS system perl:**
  - It refuses to load XS modules from relative paths, so pass absolute
    `-I` directories (nacre does this for `-l`, `-b` and `-I`).
  - Building XS modules against it can fail at link time with
    `tapi error: ... unknown architecture arm64e`. `scripts/corpus.sh` sets
    `ARCHFLAGS="-arch arm64"`. If that's not enough, point `SDKROOT` at an
    older SDK, e.g.
    `export SDKROOT=/Library/Developer/CommandLineTools/SDKs/MacOSX26.5.sdk`.

## Pull requests

Keep them focused. Add a fixture or scenario that fails without your change,
and make sure CI passes. By contributing you agree that your work is
released under the [MIT License](LICENSE).
