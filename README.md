# nacre

[![CI](https://github.com/jtk18/nacre/actions/workflows/ci.yml/badge.svg)](https://github.com/jtk18/nacre/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

**Fast, drop-in reporting for Perl's [Devel::Cover](https://metacpan.org/dist/Devel-Cover),
and a test runner that makes collecting coverage cheaper.**

nacre reads the databases Devel::Cover writes and produces the same output as
`cover`, byte for byte. It is typically 10–50x faster on the database of a
CPAN distribution's test suite, and over 1,000x faster on very large ones. Its test runner runs a suite under Devel::Cover with an exact
accelerator and several test files per perl process, which cut the CPU cost of
collecting coverage by 1.5x to 8x on the CPAN suites measured below.

> *Nacre* (NAY-kər), mother of pearl: the strong, iridescent material some
> molluscs build their shells and pearls from.
> ([Wikipedia](https://en.wikipedia.org/wiki/Nacre))

## Why

Devel::Cover is how Perl measures coverage. It has two slow halves:

- **Reporting.** `cover` merges the runs of every test process in
  single-threaded Perl, and its time grows roughly with the square of the
  number of runs. 5,500 runs of Mojolicious's suite take it 13 minutes and
  4 GB. nacre does the same in 0.7 seconds and 241 MB.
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
| 375 (Type-Tiny ×1) | 1.83s | 150 MB | 0.030s | 68 MB | 61× |
| 750 | 3.06s | 270 MB | 0.050s | 80 MB | 61× |
| 1,875 | 10.02s | 634 MB | 0.110s | 103 MB | 91× |
| 3,750 | 33.52s | 1,239 MB | 0.200s | 118 MB | 168× |
| 7,500 | 144.73s | 2,450 MB | 0.360s | 136 MB | 402× |
| 110 (Mojolicious ×1) | 1.35s | 114 MB | 0.040s | 66 MB | 34× |
| 550 | 5.93s | 453 MB | 0.100s | 188 MB | 59× |
| 1,100 | 17.73s | 875 MB | 0.160s | 195 MB | 111× |
| 2,200 | 68.74s | 1,719 MB | 0.290s | 227 MB | 237× |
| 5,500 | 781.74s | 4,258 MB | 0.690s | 241 MB | 1,133× |

`cover`'s time grows roughly with the square of the number of runs. nacre's
grows linearly, and its memory stays nearly flat.

### Collecting: running a suite under Devel::Cover

`nacre compare --steps plain,accel -j 15` on five CPAN suites. Each cell is
**wall seconds / CPU seconds**. "One process per test" is what `prove -j 15`
does.

| suite | tests | one process per test | + accelerator | batches of ≤ 20 | batches + accelerator |
|---|---:|---:|---:|---:|---:|
| Type-Tiny | 375 | 15.5 / 218 | 15.4 / 219 | 5.5 / 49 | **5.3 / 47** |
| Template-Toolkit | 160 | 22.2 / 303 | 12.3 / 162 | 10.9 / 71 | **9.2 / 38** |
| Mojolicious | 109 | 12.0 / 150 | 12.0 / 150 | 10.7 / 64 | **10.7 / 63** |
| PPI | 71 | 11.6 / 108 | 11.6 / 110 | 12.8 / 71 | **12.9 / 71** |
| Moo | 71 | 1.5 / 20 | 1.5 / 20 | 1.0 / 10 | **1.0 / 10** |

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
- **16 CPAN distributions:** Class-Tiny, Exporter-Tiny, Getopt-Long,
  HTTP-Tiny, JSON-PP, Mojolicious, Moo, Path-Tiny,
  Perl-Critic-Policy-PreferredModules, PPI, Role-Tiny, Sub-Quote,
  Template-Toolkit (with its XS stash), Text-CSV, Try-Tiny and Type-Tiny.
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

Requirements:
- **Rust** (stable) to build.
- **perl** with **Devel::Cover 1.51** and **JSON::MaybeXS**. `nacre test`
  has Devel::Cover write its database as JSON.
  Tested with perl 5.34 (macOS and Ubuntu), 5.38 and 5.44 (Ubuntu).
- **macOS or Linux.** The test runner uses Unix process groups.

```sh
cpanm Devel::Cover@1.51 JSON::MaybeXS
cargo install --git https://github.com/jtk18/nacre
```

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

- [docs/LARGE-SUITES.md](docs/LARGE-SUITES.md): batching, tests that
  interfere with each other, isolation lists, plugging in your own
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
