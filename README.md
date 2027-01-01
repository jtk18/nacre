# nacre

[![CI](https://github.com/jtk18/nacre/actions/workflows/ci.yml/badge.svg)](https://github.com/jtk18/nacre/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

**Fast, drop-in reporting for Perl's [Devel::Cover](https://metacpan.org/dist/Devel-Cover),
and a test runner that makes collecting coverage cheaper.**

nacre reads the databases Devel::Cover writes and produces the same output as
`cover`, byte for byte. It is typically 10–60x faster on the database of a
CPAN distribution's test suite, and hundreds of times faster on very large
ones. Its test runner runs a suite under Devel::Cover with an exact
accelerator and several test files per perl process, which cut the CPU cost of
collecting coverage by 1.5x to 6x on the CPAN suites measured below.

> *Nacre* (NAY-kər), mother of pearl: the strong, iridescent material some
> molluscs build their shells and pearls from.
> ([Wikipedia](https://en.wikipedia.org/wiki/Nacre))

## Why

Devel::Cover is how Perl measures coverage. It has two slow halves:

- **Reporting.** `cover` merges the runs of every test process in
  single-threaded Perl, and its time grows roughly with the square of the
  number of runs. 5,500 runs of Mojolicious's suite take it 6 minutes and
  4 GB. nacre does the same in 0.6 seconds and 243 MB.
- **Collection.** When a test process exits, Devel::Cover walks every sub it
  loaded with B::Deparse to find the statements and branches. For most suites
  that walk is most of the run, and it is paid again in every test process.

nacre keeps Devel::Cover's collector (its XS hook and its database format)
and replaces the reporting: from one database, `cover` and nacre report the
same numbers. It also makes the collection cheaper. The accelerator doesn't
change what is collected. Batching, which is optional, does a little: tests
that share a process can cover slightly different code than on their own
([what changes](docs/LARGE-SUITES.md#effects-on-coverage)).

## Results

All measured on a 16-core Apple M4 Max, perl 5.34, Devel::Cover 1.51.

### Reporting: `cover -report json` vs `nacre report --json`

Type-Tiny's and Mojolicious's real databases, with their runs replicated
(`scripts/bench.sh`). The outputs are identical at every size.

| runs | `cover` | `cover` peak RSS | nacre | nacre peak RSS | speedup |
|-----:|--------:|-----------------:|------:|---------------:|--------:|
| 375 (Type-Tiny ×1) | 1.89s | 150 MB | 0.030s | 69 MB | 63× |
| 750 | 3.10s | 271 MB | 0.050s | 80 MB | 62× |
| 1,875 | 8.42s | 633 MB | 0.100s | 105 MB | 84× |
| 3,750 | 25.42s | 1,239 MB | 0.170s | 119 MB | 150× |
| 7,500 | 98.08s | 2,450 MB | 0.320s | 136 MB | 306× |
| 110 (Mojolicious ×1) | 1.24s | 114 MB | 0.030s | 66 MB | 41× |
| 550 | 5.54s | 453 MB | 0.090s | 189 MB | 62× |
| 1,100 | 15.42s | 875 MB | 0.140s | 196 MB | 110× |
| 2,200 | 53.20s | 1,720 MB | 0.270s | 227 MB | 197× |
| 5,500 | 354.22s | 4,256 MB | 0.590s | 243 MB | 600× |

`cover`'s time grows roughly with the square of the number of runs. nacre's
grows linearly, and its memory stays nearly flat.

### Collecting: running a suite under Devel::Cover

`nacre compare --steps plain,accel -j 15` on five CPAN suites. Each cell is
**wall seconds / CPU seconds**. "One process per test" is what `prove -j 15`
does.

| suite | tests | one process per test | + accelerator | batches of ≤ 20 | batches + accelerator |
|---|---:|---:|---:|---:|---:|
| Type-Tiny | 375 | 17.5 / 227 | 17.1 / 222 | 9.0 / 59 | **8.7 / 57** |
| Template-Toolkit | 160 | 28.6 / 321 | 18.0 / 169 | 16.7 / 88 | **13.8 / 52** |
| Mojolicious | 109 | 11.8 / 147 | 12.1 / 151 | 10.5 / 68 | **10.4 / 67** |
| PPI | 71 | 10.7 / 107 | 10.9 / 110 | 11.4 / 68 | **11.3 / 68** |
| Moo | 71 | 1.5 / 20 | 1.5 / 21 | 1.1 / 11 | **1.1 / 11** |

- **The accelerator** (`Devel::Nacre::Accel`) removes one B::Deparse hotspot
  from Devel::Cover's end-of-process walk. It halves Template-Toolkit's run
  and leaves the database identical: checked in every process of these five
  suites. It only switches on with B::Deparse 1.57 (perl 5.34), the version
  it has been checked against. Perl 5.44 hardly needs it: there it saved 5%
  on Template-Toolkit and nothing on Mojolicious.
- **Batching** (`--batch N`) runs up to N test files one after another in a
  single perl process, so the end-of-process walk is paid once per batch.
  Between tests it puts back what it can, and a test that fails in a batch is
  rerun on its own; that result is the one that counts. Coverage moves a
  little: HTTP-Tiny reports 70.1% with a process per test and 70.4–71.8% in
  batches, Path-Tiny 86.2% and 85.4%.
- These suites are too small to keep 15 processes busy, so their wall time is
  set by their slowest test file (PPI's takes 10–12 s). On a suite large
  enough to keep every core busy, wall time follows the CPU column.

### Identical output, checked

Every change is checked against `cover` itself (`make compare`). The
fixtures run in CI on every push, on Linux, against Devel::Cover
1.51 and 1.52, perl 5.34, 5.38 and 5.44, and both JSON backends Devel::Cover may
write with (Cpanel::JSON::XS and JSON::XS):

- **Byte-identical** `cover.json`, stdout (messages and the summary table),
  `-report text` listing and SonarGeneric XML.
- **The same HTML pages** as `-report html`, byte for byte except for the
  comment naming the generator, the date and the stylesheet (nacre has its
  own, because Devel::Cover's is under Perl's licence).
- **The same databases** from `-write`, compared as decoded data.
- **Both directions of merging:** nacre reports a database `cover` merged
  identically, and `cover` reports a database nacre merged identically.
- **21 CPAN distributions:** Class-Tiny, Dancer2, DBIx-Class,
  Excel-Writer-XLSX, Exporter-Tiny, Getopt-Long, HTTP-Tiny, JSON-PP,
  Mojolicious, Moo, Moose, Path-Tiny, Perl-Critic-Policy-PreferredModules,
  PPI, Role-Tiny, Sub-Quote, Template-Toolkit (with its XS stash),
  Test-Simple, Text-CSV, Try-Tiny and Type-Tiny
  ([versions, sources and results](docs/TESTED-SUITES.md)).
- **19 scenarios on a deliberately convoluted fixture distribution:**
  - **Code:** string evals with `#line`, generated subs, AUTOLOAD/DESTROY/goto,
    fork and `_exit`, signatures, source filters, overload, tie, formats,
    `__DATA__`, the same file at three paths, and spaces and non-ASCII
    characters in file names.
  - **Runs:** serial and parallel; sources edited, reverted or deleted between
    runs; pre-merged databases; two conflicting databases; `blib/` with and
    without `-prefer_lib`; and a range of select, ignore and `-coverage`
    combinations.

How each check works, and the Devel::Cover quirks found along the way, are in
[docs/DESIGN.md](docs/DESIGN.md).

## Install

nacre runs on **Linux and macOS**.

**Debian, Ubuntu, Fedora, RHEL, Rocky and Alma:** there are packages for
x86-64 and arm64. Add the repository as described on
<https://jtk18.github.io/nacre>, then `apt install nacre` or
`dnf install nacre`.

**Anything else**, with [Rust](https://rustup.rs) (stable):

```sh
cargo install nacre-perl-cover
```

The command is `nacre`. (The crate called `nacre` is something else.)

Reports need nothing more. `nacre test` also needs perl with Devel::Cover 1.51
or 1.52 and JSON::MaybeXS, as it has Devel::Cover write its database as JSON:

```sh
cpanm Devel::Cover JSON::MaybeXS
```

It is tested with perl 5.34, 5.38 and 5.44.

Or build from a clone: `cargo build --release` puts the binary in
`target/release/nacre`. nacre's Perl modules (`perl/lib`) are built into the
binary, so there is nothing else to install.

## Usage

```sh
# Run a dist's tests in parallel under Devel::Cover, then summarise
nacre test -l -j16 t/            # like `prove -l -j16 t/`, then `cover`
nacre test -l -v t/              # with all the output of tests that fail
nacre test -b t/                 # after `perl Makefile.PL && make`

# Several test files per perl process, with retries and isolation lists
nacre test -l --batch 50 --timeout 600 --isolation isolation.txt t/

# Batches, but with a coverage run for each test: what it ran and what it loaded
nacre test -l --batch 50 --per-test-runs t/

# Report on a database Devel::Cover already wrote (run from the dist dir)
nacre report                     # summary table, same as `cover`
nacre report --json              # also cover_db/cover.json, as `cover -report json`
nacre report --report html       # what isn't tested, and where: cover_db/html/index.html
nacre report --report html-classic   # the pages `cover -report html` writes
nacre report --report text --select-re '^lib/' --coverage stmt,bran
nacre report cover_db other_db   # merge another database in, as `cover cover_db other_db`
nacre merge                      # fold runs/ into cover.14, as `cover` does
nacre report --write=all_db cover_db other_db   # write them merged, as a database of its own
nacre delete                     # delete cover_db, as `cover -delete`

# Or use cover's own option spelling
nacre cover -report text -select_re ^lib/ -coverage stmt,bran cover_db

# SonarQube: the generic coverage XML, and Sonar's numbers next to Devel::Cover's
nacre report --report sonargeneric       # cover_db/sonar_generic.xml
nacre report --report sonarsummary

# Measure all of it on your own suite: Devel::Cover with and without the
# accelerator, a per-process exactness check, and cover vs nacre
nacre compare -l --batch 50 --out /tmp/nacre-compare
```

nacre also reports on databases you collect yourself, in any format
Devel::Cover writes:

```sh
HARNESS_PERL_SWITCHES=-MDevel::Cover prove -lr t
nacre report
```

`nacre test -h` lists the options briefly, `nacre test --help` in full.
As with `cover -test`, `$HARNESS_PERL_SWITCHES` holds the switches that
collect coverage, so a test that starts perl can pass them on to it.

If there is a `blib/` directory, Devel::Cover tests the code in it even with
`-l`, under `prove` too. `nacre test` warns when that code differs from
`lib/`: build again, or add `--cover-options=-blib,0` to test `lib/`.

`nacre compare` writes `report.md` and `report.json` with numbers only: no
file or test names, so they are safe to share even for private code.

### The HTML report

`--report html` starts from what your tests leave out:

- **The first page** lists files with the most untested first, each with a
  strip that shows whereabouts in the file the gaps are, and the subs that
  were never called.
- **A file's page** shows its source with a note under each line that is only
  partly tested, in words: "`$x` was never false", "`$y` was never reached".
  *Next gap* (or the `n` key) steps through them, *Only show gaps* hides
  the rest, and the map at the edge shows where you are.

The percentages are Devel::Cover's. The pages are plain files that open from
disk, follow your light or dark setting and can be read without JavaScript.
For `cover`'s own pages, use `--report html-classic`.

## Compatibility

- **`cover` options:** `-report` with `html`, `html_minimal`, `json`, `text`,
  `compilation`, `vim`, `nvim` or `SonarGeneric`, `-select`, `-ignore`, `-select_re`, `-ignore_re`, `-coverage`,
  `-prefer_lib`, `-ignore_covered_err`, `-silent`, `-nosummary`,
  `-outputdir`, the HTML report's own options (`-outputfile`,
  `-summarytitle`, `-nopod`, `-data`, `-unified`, `-report_c0` to
  `-report_c2`), `-write`, `-delete`, `-annotation git` (text report),
  `-launch` (HTML reports), and extra databases. As with `cover`,
  `nacre cover` without `-report` writes HTML.
- **`cover -test`** works too, with coverage of XS and C code through gcov
  (`-gcov`, `-gcov_chdir`, `-relative_only`, `-make`). It runs `make test`
  or `./Build test` as they are; `nacre test` runs the tests in parallel but
  doesn't build anything or call gcov.
- **Databases:** JSON, Sereal and Storable. `nacre merge` and
  `-write` take JSON only.
- **Not yet:** the `html_basic` and `html_subtle` reports, and the options
  that edit lists of uncoverable code (`-add_uncoverable_point` and the like).
- **Devel::Cover:** checked against 1.51 and 1.52. With another version,
  run `nacre compare` (or `make compare`) and see whether the outputs match.
- **SonarQube:** the XML matches Devel::Cover::Report::SonarGeneric 0.7,
  except that files with no statement data, on which SonarGeneric dies, are
  left out with a warning. Why Sonar's percentages differ from Devel::Cover's
  is explained in [docs/SONARQUBE.md](docs/SONARQUBE.md).

## Documentation

- [docs/TESTED-SUITES.md](docs/TESTED-SUITES.md): the CPAN suites nacre has
  been run on, with versions, sources and results.
- [docs/LARGE-SUITES.md](docs/LARGE-SUITES.md): batching, tests that
  interfere with each other, a coverage run for each test of a batch, isolation lists, plugging in your own
  multiplexer, and the comparison run.
- [docs/SONARQUBE.md](docs/SONARQUBE.md): the SonarQube output, and nine
  reasons its numbers differ from Devel::Cover's.
- [docs/DESIGN.md](docs/DESIGN.md): the database format, the semantics
  nacre reproduces, Devel::Cover quirks, how it's verified, and where
  collection time goes.
- [CONTRIBUTING.md](CONTRIBUTING.md): building, testing and the
  comparison harness.

## Status

nacre is young (0.x) and its command-line options may still change.

Next:
- The rest of `cover`'s options.
- Faster collection: a replay cache for Devel::Cover's end-of-process walk
  (see [docs/DESIGN.md](docs/DESIGN.md), phase 3).
- Scheduling the slowest test files first.

Issues and pull requests are welcome. A `report.md` from `nacre compare` on
your suite is especially useful.

## License

[MIT](LICENSE). One exception: `docs/experiments/devel-cover-1.51-fast-hook.patch`
modifies Devel::Cover, so it is under Devel::Cover's own licence.
