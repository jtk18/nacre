# Nacre - A Perl coverage utility

Nacre is a fast and lightweight Perl coverage test runner and library.

> Nacre (/ˈneɪkər/ NAY-kər, also /ˈnækrə/ NAK-rə), also known as *mother of pearl*, is an organic–inorganic composite material produced by some molluscs as an inner shell layer. It is also the material of which pearls are composed. It is strong, resilient, and iridescent.

[Wikipedia](https://en.wikipedia.org/wiki/Nacre)

---

### Goals

I want a utility that can do coverage analysis on Perl code using `Devel::Cover` and it should be faster than `Devel::Cover` in collation of test runs. Especially over a larger testset.

### Usage

```sh
cargo build --release

# Run a dist's tests in parallel under Devel::Cover, then summarise
nacre test -l -j16 t/            # like `prove -l -j16 t/` + `cover`
nacre test -b t/                 # after `perl Makefile.PL && make`

# Or report on a database Devel::Cover already wrote (run from the dist dir)
nacre report                     # summary table, same as `cover`
nacre report --report json       # also cover_db/cover.json, same as `cover -report json`
nacre report --report text --select-re '^lib/' --coverage stmt,bran
nacre report cover_db other_db   # merge another database in, like `cover cover_db other_db`
nacre merge                      # fold runs/ into cover.14, as `cover` does

# Or use cover's own option spelling
nacre cover -report text -select_re ^lib/ -coverage stmt,bran cover_db

# SonarQube: the generic coverage XML, and Sonar's numbers next to Devel::Cover's
nacre report --report sonargeneric       # cover_db/sonar_generic.xml, as cover -report SonarGeneric
nacre report --report sonarsummary

# Large suites: several test files per perl process, with retries and isolation
nacre test -l --batch 50 --timeout 600 --isolation isolation.txt t/

# Measure it all on your suite: Devel::Cover with and without the accelerator,
# a per-process exactness check, and cover vs nacre; report.md has no file names
nacre compare -l --batch 50 --out /tmp/nacre-compare
```

nacre reads Devel::Cover's JSON database format (`DEVEL_COVER_DB_FORMAT=JSON`;
`nacre test` sets it for you). Its output (stdout, the summary table, `cover.json`
and the `-report text` listing) is byte-identical to `cover`'s, and `cover` reads
databases merged by nacre with identical results. Supported `cover` options:
`-report json|text|SonarGeneric`, `-select`, `-ignore`, `-select_re`, `-ignore_re`, `-coverage`,
`-prefer_lib`, `-ignore_covered_err`, `-silent`, `-nosummary`, `-outputdir`, and
extra databases. Not yet: HTML reports, `-write`. See [docs/DESIGN.md](docs/DESIGN.md) for the format, the semantics that
are reproduced, and the Devel::Cover quirks found along the way;
[docs/SONARQUBE.md](docs/SONARQUBE.md) for the SonarQube output and how its numbers
differ from Devel::Cover's; [docs/LARGE-SUITES.md](docs/LARGE-SUITES.md) for batching,
isolation, your own multiplexer, and the comparison run.

### Collection speed

Collection (running the tests under Devel::Cover) usually costs much more than
collation. For most suites the biggest share is Devel::Cover's end-of-process
work: it deparses every loaded sub in every test process. `nacre test` loads
`Devel::Nacre::Accel` (in `perl/lib`; usable with plain `prove` too, after
`-MDevel::Cover`), which removes a B::Deparse hotspot in that work and leaves
the database identical (checked in each of the 787 test processes of five
CPAN suites: `make accel-check`). On Template-Toolkit's suite that halves the
run: 27s to 14s wall, 352s to 175s CPU. See docs/DESIGN.md, phase 3, for the measurements
and what's next.

The other lever is paying for that end-of-process work less often:
`nacre test --batch N` runs up to N test files in one perl process
(Devel::Nacre::Mux puts back what it can between them, and reruns on its own
any test that fails in a batch). Under coverage, batches of up to 20 cut
CPU time 1.5–4.4x on five CPAN suites, 8x on Template-Toolkit together with
the accelerator (303s to 38s CPU, 22s to 9s wall). See
[docs/LARGE-SUITES.md](docs/LARGE-SUITES.md).

### Collation speed

`cover -report json` vs `nacre report --json` on Type-Tiny's and Mojolicious's real
databases with their runs replicated (Apple M4 Max; `scripts/bench.sh`). Outputs match at every size:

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

`cover`'s time grows roughly with the square of the number of runs; nacre's grows
linearly and its memory stays nearly flat.

### Roadmap

- [x] flesh out binary interaction
  - [x] basic binary for direct testing
  - [x] CLI opts (`test`, `report`, `merge`)
  - [x] Output format (summary table and `cover.json` identical to `cover`'s)
  - [ ] Error formatting
- [x] Coverage using `Devel::Cover`
  - [x] Find some upstream repos for coverage testing and comparison (16 pinned CPAN dists in `scripts/corpus.sh`)
    - [Perl::Critic::Policy::PreferredModules](https://metacpan.org/dist/Perl-Critic-Policy-PreferredModules) by [ATOOMIC](https://metacpan.org/author/ATOOMIC).
  - [x] Create basic test fixture for unit testing purposes with branches/conditions
  - [x] Convoluted fixtures (`fixtures/convoluted`) run under awkward scenarios (`scripts/fixtures.sh`)
  - [x] Need a parser for `Devel::Cover` JSON output
- [x] Get the test repos downloading for pipeline testing purposes (`make corpus`)
- [x] Differential test against `cover` (`make compare`)
- [ ] Create a CI test pipeline
- [x] Find a public large test set to compare the collation speed between `Devel::Cover` and `nacre` (Type-Tiny, Mojolicious)
- [ ] Create comparison charts of collation speeds vs number of contributing tests
- [x] Report parity: `-select`/`-ignore`/regexes, `-coverage`, `-prefer_lib`, multiple databases, per-line text report
- [ ] HTML report, `-write`
- [x] Measure where collection time goes (`scripts/dc-profile.sh`)
- [x] `Devel::Nacre::Accel`: exact speedup of Devel::Cover's end-of-process walk
- [ ] Replay cache for that walk; leaner runops hook (see docs/DESIGN.md, phase 3)
