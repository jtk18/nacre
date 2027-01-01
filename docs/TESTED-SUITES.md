# Suites nacre has been run on

The CPAN distributions whose own test suites nacre is checked with: which
version, where it comes from and what came out.

## All of them on perl 5.44, 2026-12-31

The 21 suites on this page, 3703 test files, with perl 5.44.0 and
Devel::Cover 1.52 on macOS: with a process per test, and with `--batch 8
--per-test-runs`. Every test file passed, failed or skipped itself in a batch
as it did on its own. One fails, both ways and under `prove`, and only with
coverage: Template-Toolkit's `t/fileline.t`.

## Large suites, 2026-12-29

Run on macOS 27.3.1 (16 cores) with perl 5.34.1 and Devel::Cover 1.51.
Every test file passed or failed as it did under `prove`, one process per
test and in batches, but for the one named below.

| distribution | source | test files |
|---|---|---:|
| [Excel-Writer-XLSX 1.16](https://cpan.metacpan.org/authors/id/J/JM/JMCNAMARA/Excel-Writer-XLSX-1.16.tar.gz) | [jmcnamara/excel-writer-xlsx](https://github.com/jmcnamara/excel-writer-xlsx) | 1263 |
| [Moose 2.4001](https://cpan.metacpan.org/authors/id/E/ET/ETHER/Moose-2.4001.tar.gz) | [moose/Moose](https://github.com/moose/Moose) | 478 |
| [Test-Simple 1.302226](https://cpan.metacpan.org/authors/id/E/EX/EXODIST/Test-Simple-1.302226.tar.gz) | [Test-More/test-more](https://github.com/Test-More/test-more) | 375 |
| [DBIx-Class 0.082844](https://cpan.metacpan.org/authors/id/R/RI/RIBASUSHI/DBIx-Class-0.082844.tar.gz) | [Perl5/DBIx-Class](https://github.com/Perl5/DBIx-Class) | 314 |
| [Dancer2 2.3.1](https://cpan.metacpan.org/authors/id/B/BI/BIGPRESH/Dancer2-2.3.1.tar.gz) | [PerlDancer/Dancer2](https://github.com/PerlDancer/Dancer2) | 218 |

**Without coverage**, 8 at a time. Wall seconds / CPU seconds, once each.
*Sensitive* tests failed in a batch and passed when nacre ran them again on
their own.

| suite | one process per test | `--batch 20` | processes | sensitive |
|---|---:|---:|---:|---:|
| Excel-Writer-XLSX | 13.7 / 100 | 3.0 / 22 | 81 | 15 |
| Moose | 4.9 / 34 | 2.4 / 13 | 71 | 31 |
| Test-Simple | 3.7 / 14 | 4.7 / 13 | 222 | 72 |
| DBIx-Class | 8.3 / 40 | 7.2 / 22 | 80 | 58 |
| Dancer2 | 4.5 / 34 | 3.7 / 15 | 43 | 24 |

**With coverage**, 12 at a time, and the report from the database that
`prove` collected (`scripts/compare.sh`: everything nacre writes was the same
as `cover`'s). Wall seconds.

| suite | `prove` | `nacre test --batch 20` | runs | `cover` | `nacre cover` |
|---|---:|---:|---:|---:|---:|
| Excel-Writer-XLSX | 191 | 17 | 1263 | 21.5 | 0.19 |
| Moose | 94 | 26 | 478 | 15.5 | 0.15 |
| Test-Simple | 36 | 54 | 436 | 9.8 | 0.18 |
| DBIx-Class | 123 | 88 | 338 | 5.2 | 0.08 |
| Dancer2 | 16 | 7 | 218 | 1.8 | 0.12 |

* **Test-Simple** gains nothing from batches: its tests look at the very
  state of Test::Builder that a batch shares and resets.
* **Excel-Writer-XLSX**: its 15 sensitive tests come from a bug in the
  module. After a workbook with macros, every other one that the process
  writes says that it has macros too.
* **DBIx-Class**: 12 of its tests fail under Devel::Cover, with `prove` too:
  11 find leaks, and `t/53lean_startup.t` finds modules it didn't expect. In
  a batch that last one passes, as it looks at which modules get loaded, and
  they are already.

## The corpus

Pinned in `scripts/corpus.sh` and compared with `cover` throughout nacre's
development. Last run, batched and without coverage, on 2026-12-29.

| distribution | source | test files |
|---|---|---:|
| [Class-Tiny 1.008](https://cpan.metacpan.org/authors/id/D/DA/DAGOLDEN/Class-Tiny-1.008.tar.gz) | [dagolden/Class-Tiny](https://github.com/dagolden/Class-Tiny) | 10 |
| [Exporter-Tiny 1.006003](https://cpan.metacpan.org/authors/id/T/TO/TOBYINK/Exporter-Tiny-1.006003.tar.gz) | [tobyink/p5-exporter-tiny](https://github.com/tobyink/p5-exporter-tiny) | 17 |
| [Getopt-Long 2.58](https://cpan.metacpan.org/authors/id/J/JV/JV/Getopt-Long-2.58.tar.gz) | [sciurius/perl-Getopt-Long](https://github.com/sciurius/perl-Getopt-Long) | 8 |
| [HTTP-Tiny 0.096](https://cpan.metacpan.org/authors/id/H/HA/HAARG/HTTP-Tiny-0.096.tar.gz) | [Perl-Toolchain-Gang/HTTP-Tiny](https://github.com/Perl-Toolchain-Gang/HTTP-Tiny) | 32 |
| [JSON-PP 4.19](https://cpan.metacpan.org/authors/id/I/IS/ISHIGAKI/JSON-PP-4.19.tar.gz) | [makamaka/JSON-PP](https://github.com/makamaka/JSON-PP) | 80 |
| [Mojolicious 9.55](https://cpan.metacpan.org/authors/id/S/SR/SRI/Mojolicious-9.55.tar.gz) | [mojolicious/mojo](https://github.com/mojolicious/mojo) | 109 |
| [Moo 2.005005](https://cpan.metacpan.org/authors/id/H/HA/HAARG/Moo-2.005005.tar.gz) | [moose/Moo](https://github.com/moose/Moo) | 71 |
| [PPI 1.296](https://cpan.metacpan.org/authors/id/M/MI/MITHALDU/PPI-1.296.tar.gz) | [Perl-Critic/PPI](https://github.com/Perl-Critic/PPI) | 71 |
| [Path-Tiny 0.150](https://cpan.metacpan.org/authors/id/D/DA/DAGOLDEN/Path-Tiny-0.150.tar.gz) | [dagolden/Path-Tiny](https://github.com/dagolden/Path-Tiny) | 30 |
| [Perl-Critic-Policy-PreferredModules 0.005](https://cpan.metacpan.org/authors/id/A/AT/ATOOMIC/Perl-Critic-Policy-PreferredModules-0.005.tar.gz) | [cpan-authors/Perl-Critic-Policy-PreferredModules](https://github.com/cpan-authors/Perl-Critic-Policy-PreferredModules) | 3 |
| [Role-Tiny 2.002005](https://cpan.metacpan.org/authors/id/H/HA/HAARG/Role-Tiny-2.002005.tar.gz) | [moose/Role-Tiny](https://github.com/moose/Role-Tiny) | 23 |
| [Sub-Quote 2.006009](https://cpan.metacpan.org/authors/id/H/HA/HAARG/Sub-Quote-2.006009.tar.gz) | [moose/Sub-Quote](https://github.com/moose/Sub-Quote) | 15 |
| [Template-Toolkit 3.107](https://cpan.metacpan.org/authors/id/A/AT/ATOOMIC/Template-Toolkit-3.107.tar.gz) | [abw/Template2](https://github.com/abw/Template2) | 160 |
| [Text-CSV 2.06](https://cpan.metacpan.org/authors/id/I/IS/ISHIGAKI/Text-CSV-2.06.tar.gz) | [makamaka/Text-CSV](https://github.com/makamaka/Text-CSV) | 40 |
| [Try-Tiny 0.32](https://cpan.metacpan.org/authors/id/E/ET/ETHER/Try-Tiny-0.32.tar.gz) | [p5sagit/Try-Tiny](https://github.com/p5sagit/Try-Tiny) | 11 |
| [Type-Tiny 2.010001](https://cpan.metacpan.org/authors/id/T/TO/TOBYINK/Type-Tiny-2.010001.tar.gz) | [tobyink/p5-type-tiny](https://github.com/tobyink/p5-type-tiny) | 375 |

The two that failed for Template-Toolkit, `t/date_locale.t` and
`t/ttree_preserve_mode.t`, fail under `prove` too.
