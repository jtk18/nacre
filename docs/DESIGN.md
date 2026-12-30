# nacre design notes and plan

## What nacre is

Devel::Cover has two halves:

1. **Collection.** An XS runops hook counts statements, branches,
   conditions and subroutines while the tests run. At `END` each test
   process writes its counts to `cover_db/runs/<id>/cover.14`, and the
   structure of every file it compiled to `cover_db/structure/<md5>`.
2. **Collation and reporting.** The `cover` program merges every run,
   maps counts onto source lines, and computes summaries and reports.

Collection works, and replacing it means re-implementing Perl's op tree
walking (see "Later" below). Collation is pure data processing done in
single-threaded Perl, with an algorithm that grows faster than linearly in
the number of test files. That is where nacre starts:

* `nacre report`: read a `cover_db` and produce the **same** summary table
  and **byte-identical** `cover.json` as `cover -report json`.
* `nacre merge`: fold `runs/` into `cover.14` exactly as `cover` does, in a
  form `cover` reads back with identical results.
* `nacre test`: a parallel test runner (`prove -j`-like) that runs each test
  under `-MDevel::Cover` with the JSON database format, then reports.

## The database, as Devel::Cover 1.51 writes it

```
cover_db/
  cover.14                  merged runs (after `cover` has run once; nacre
                            adds an empty one when it writes a report here,
                            or `cover -delete` wouldn't know the database)
  runs/<time>.<pid>.<rand>/cover.14   one per test process (incl. forks)
  structure/<md5 of source> one per source file version
  digests                   md5 -> file name (used only by collection)
```

Formats are Sereal, JSON or Storable, in that order of preference. nacre
detects and reads all three (`src/nacre/cover/format.rs`; compressed Sereal,
which Devel::Cover doesn't write, is rejected). `nacre test` collects JSON,
and `nacre merge` only merges JSON databases: `cover` expects a database's
files to share one format. The formats differ in one visible way: Sereal and
Storable keep a non-ASCII file name as bytes, so `cover` can open that file,
while through JSON it can't and shows `n/a`. nacre does the same for each.

**Run file**: `{"runs": {"<id>": {collected, count, digests, vec, start,
finish, run, perl, OS, dir, name, version}}}`.
`count.<file>.<criterion>` is a list positionally aligned with the same
criterion's list in the file's structure. Statement, subroutine, pod and
time hold one number per location. Branch and condition hold an array per
location. Numbers may come through as strings, and `null` reads as 0.

**Structure file**: `{file, digest, statement: [line...], branch: [[line,
{text}]...], condition: [[line, {left, op, right, type}]...], subroutine:
[[line, name]...], start: {...}}`.

## Semantics nacre reproduces (all verified against `cover`)

* **Merge order**: `cover.14` first, then `runs/*` sorted by name. When a
  newer run has a different digest for a file *name*, everything older
  runs recorded for that name is dropped. Only the last streak of
  identical digests survives (A, B, A keeps only the final A).
* **Structure trust**: a structure is used only while the source file,
  read *relative to the current directory*, still has that MD5. Otherwise
  the file still appears, but with no criteria (`{}` in JSON, `n/a` in the
  table).
* **Canonical names**: counts are keyed by digest. The name comes from the
  newest run (by `start`, then id) that saw that digest, so identical
  files loaded via different paths are reported once.
* **Positions → lines**: the nth location on a line is the nth time that
  line appears in the structure list. A run's counts beyond the structure,
  or past the first undefined structure entry, are ignored.
* **Summary keys**: statement and subroutine only create `covered`,
  `uncoverable` and `error` once they count something. Branch and condition
  always add all four. Branch pads to 2 outcomes, conditions to their
  type's count (and_2 2, and_3 3, or_2 2, or_3 3, xor_4 4).
* **Errors and percentages**: `error = !(covered xor uncoverable)` (or
  `!(covered || uncoverable)` with `-ignore_covered_err` or class
  `ignore_covered_err`). `percentage = 100 - error*100/total`, an integer
  when the division is exact (a Perl IV), otherwise `%.15g`. `time` is a
  share of total time, not a coverage percentage.
* **Uncoverable comments**: ported from `uncoverable_comments` and tested
  against its actual output. The marker needs exactly one space on each
  side. The last marker on a line wins. A comment-only marker applies to
  the next line that has no marker itself, even a plain comment. `count:1..3,5`
  ranges work. Unknown types become 999, and a missing type acts as outcome 0.
* **Table formatting**: `%5.2f` then chop (66.67 → `66.6`), width 80 when
  not a tty, long names trimmed to `...tail`. Strings print the way Perl
  prints them with no encoding layer.
* **File selection** (`set_files`): `-select` globs (or every file), minus
  `-ignore` globs, kept only if in the database, then `-ignore_re` /
  `-select_re`. Globs are Perl's `glob`: split on whitespace, braces
  expand, and a pattern with no `*?[` comes back as-is. The selection only
  affects the table and the text report. `cover.json` always covers every
  file. An empty selection makes the table show *every* file, while the
  text report lists none.
* **`-coverage`**: comma lists, `stmt`/`bran`/`cond`/`sub` abbreviations,
  `default`, and `-x` exclusions. If nothing is left, everything collected
  is shown. The table shows the intersection with what was collected; the
  text report shows exactly what was asked for.
* **Several databases** (`cover db extra...`): each extra database's runs
  are merged, then its digests delete differing older ones from the main
  database's runs. Extra databases' runs never delete each other's.
  Structures are combined as `Structure::merge` does it: keyed by the
  *file name* they record and merged element by element (later value
  wins, longer tail appended). That matters when one process loads two
  identical files: their structures go into one file and come out twice as
  long.
* **stdout framing**: `Reading database from <rel2abs db>`, merge messages,
  `Merging database from <as given>`, a blank pair (unless `-silent`),
  the table, then each report in command-line order. `rel2abs` keeps `..`.
* **Text report** (`Devel::Cover::Report::Text`): run list (`scalar
  gmtime`), then per file the statement listing (stops at
  `__END__`/`__DATA__` unless the file uses AutoLoader), branches,
  conditions grouped by type, and subroutines (sorted by name, then by
  `file:line` *as a string*). Padding from the summary shows up here too.
  `printf` with too few or too many arguments behaves as in Perl.

## Devel::Cover quirks found along the way

These are reproduced unless noted, so output stays identical.

1. **Nondeterministic run order.** Runs with equal `start` (forked
   children inherit it) are ordered by Perl's randomised hash order. In 6
   runs, `cover` gave 4 different `cover.json` files for Try-Tiny. nacre
   breaks ties by run id. The test harness compares such runs order-free
   and reports `run ties reordered`.
2. **Non-ASCII file names lose their coverage.** The name is stored
   double-encoded (`Ã¼` for `ü`). `cover` then tries to open the
   double-encoded name, can't, and reports the file as `n/a`. nacre does
   the same. A `--fix-utf8-names` option could recover these later.
3. **Same-digest name choice within a run** is hash-order random in
   `cover`. nacre takes the smallest name.
4. **Pod coverage** is summarised only if Pod::Coverage loads in the
   *reporting* process. nacre summarises it if the database has any, which
   takes Pod::Coverage in the collecting ones; `--pod` does it regardless.
5. **Collation cost.** `cover()` looks up structure with a linear scan per
   (run × file × criterion), on top of holding every run in memory.
6. **Reading is not read-only.** Loading structures deletes stale ones
   (source changed) from `structure/`. nacre's reports never write to the
   database; only `nacre merge` does.
7. **`-coverage -statement`** works because Getopt::Long gives an `=s`
   option the next argument even when it starts with `-`. `nacre cover`
   does the same.
8. **Text report on non-ASCII names**: Perl opens the JSON-decoded name's
   internal UTF-8 buffer, so the double-encoded name fails to open (a
   warning, with the header printed but no listing). nacre reproduces this.
9. **Collection is not reproducible, even serially.** At exit, subs are
   walked in (start line, name) order; ties come out in the order of a hash
   keyed by B object addresses, which change from run to run. Structure
   indices follow walk order, and consecutive anonymous subs from the same
   file and line are merged into one subroutine entry. So a line like
   `use overload bool => sub {1}, '""' => sub { ${$_[0]} };` in two
   files gives one entry in some runs and several in others: three plain
   runs of Mojolicious's `t/mojo/asset.t` wrote three different databases.
   A merged entry also takes the count of whichever sub came first, so in
   `->then(sub { $self->resolve(@_); () }, sub { $self->reject(@_); () })`
   the line's subroutine count is either sub's. Even two walks from one
   forked process can differ, because allocating slightly differently
   before the walk moves the B objects. Collection is Devel::Cover's, so
   nacre does not change this; `Devel::Nacre::StableOrder`
   (`perl/lib`, harness only) breaks the ties by file, compile order (`cop_seq`) and
   op tree, so that two collectors can be compared.
10. **The JSON depends on the backend.** Devel::Cover writes through
   JSON::MaybeXS, which uses Cpanel::JSON::XS if it is installed (it is on
   a fresh install) and JSON::XS otherwise. Cpanel::JSON::XS writes a
   scalar Perl last used as a number as a JSON number, so the condition
   `$x || 1` is stored as `"right": 1` where JSON::XS writes `"right": "1"`.
   `cover` reads both as the string "1". nacre reads every text field that
   way; a reader expecting a string would stop at that entry and drop
   every condition after it. CI checks both backends.
11. **`class` methods without a signature are invisible** (seen with
   Devel::Cover 1.52 on perl 5.44). `check_file` skips a sub whose first op
   isn't a COP, and such a method starts with `methstart`. So
   `method foo { ... }` is missing from the database, called or not, while
   `method foo () { ... }` is recorded. An untested one doesn't lower the
   percentages. nacre reports what the database holds, as `cover` does.
12. **Short-circuits are credited to the innermost operator only.** In
   `if ($a && $b) { ... }` without an `else`, the branch isn't counted as
   false when `$a` is false, only when `$b` is: called with (0, 0) and
   (1, 1) it reads 1 true, 0 false, and with (0, 0) alone 0 and 0. In the
   same way `$a && $b && $c` with a false `$a` counts nothing for the outer
   `&&`. The reports that match `cover` show these counts as they are.
13. **The text report's headings for `and` with a constant right side are
   swapped.** For `$x && 1` it heads the columns `l` and `!l`, but the first
   counts the times `$x` was false. nacre's text report prints the same.
14. **`cover -write DIR` loses the structures** when it reads only one
   database. It looks for them in `DIR`, which it has just made, so the copy
   holds counts that can't be placed and reports as `n/a`. With a second
   database they are read in time, and kept. nacre always keeps them. It also
   leaves the databases it reads unmerged, unless one of them is `DIR`.
15. **`cover -annotation git` names the wrong people.** It reads
   `git blame --porcelain`, which gives a commit's author and date only where
   the commit first appears, and shows every later line with those of the last
   commit it met for the first time. Its version column is always blank, and a
   file with a space in its path gets no annotation. nacre gets all three
   right. `cover`'s authors and dates are right, and match nacre's, with
   `DEVEL_COVER_GIT_ANNOTATE=--line-porcelain`.
16. **`cover -report compilation` leaves out line numbers.** Of several
   conditions of one type on a line, only the first has it; the others say
   `at FILE line :`. nacre always prints it. It also lists everything in line
   order, where `cover` lists statements, subroutines and pod in random order.
17. **The sign `cover -report vim` shows is random.** Its documentation says a
   line with several criteria shows the last of pod, subroutine, statement,
   branch and condition, but the script lists them in a Perl hash's order,
   which changes from run to run. nacre keeps to the documented order, in vim
   and nvim. In Devel::Cover 1.52 neither report works with Template Toolkit
   3.107: `cover` dies with "Too many arguments for subroutine" and writes
   nothing (`scripts/cover-editor.pl` gets it going for the comparison).
18. **Processes that end together can spoil each other's counts.** Counts are
   recorded by number, and what a number means is in the file's structure,
   which every process reads, adds its own subs to and writes back, without
   a lock around the three. Two processes with different subs of a file give
   the same numbers to different code; the last to write decides. That is
   common in batches, where a sub that one test replaces stays replaced, but
   a process per test has it too: a test that defines a sub at run time (an
   `eval` with `#line`, or a string-eval'd constructor) has one that the
   others lack. Even one after another, two processes that compiled such
   subs in a different order disagree. So every process writes a database
   of its own (`Devel::Nacre::Parts`) and `cover/parts.rs` matches them up
   sub by sub. `scripts/batches.sh` checks the result against what ran.
19. **A process's numbers can be one off.** A statement compiled as part of a
   sub in one file but located in another (`#line`, or a `BEGIN` that loads a
   module) is counted in the first file and listed in the second. Every later
   sub of the file is then off by one in that process, and the end recorded in
   `start` disagrees with the lists' lengths. `cover` reports the wrong lines;
   when putting batches together, nacre goes by the other processes.

20. **Every `-M` counts.** `perl -MDevel::Cover t/x.t` compiles a `use` at
   line 0 of `t/x.t`, which Devel::Cover reports as three statements and a
   subroutine of that file, all covered. `cover` has that too, so nacre does,
   but once: `Devel::Nacre::Cover` loads Devel::Cover and nacre's add-ons
   with a single `-M`.

21. **With threads, Devel::Cover's hashes don't own their keys.** In a perl
   built with threads, the counts are in hashes whose keys are not shared
   strings, and perl 5.34 gets the strings wrong that `keys` or a copy of
   such a hash gives. `Devel::Nacre::PerTest` copies the counts at the end of
   each test, so it does that with Storable, whose copy is safe. Without it,
   processes crashed.

22. **END blocks compiled late are not reported.** Devel::Cover looks for them
   when the first of its own END blocks runs. Those compiled after it put
   that in its place have run by then and are gone, such as those of modules
   loaded at run time. In a batch that is all of them, so
   `Devel::Nacre::PerTest` holds on to those of the suite's modules.

## How it's verified

`scripts/compare.sh <src> <pristine db>` runs `cover ARGS` and
`nacre cover ARGS` (the same arguments; `nacre cover` takes `cover`'s
option syntax) on copies of the same database. It requires:

* byte-identical `cover.json` (or identical up to tied run order),
* identical stdout: progress messages and the summary table,
* an identical `-report text` listing,
* the same lines from `-report compilation` and the same scripts from
  `-report vim` and `nvim` (`scripts/same-compilation.pl` and
  `scripts/same-editor.pl` say what is let through: quirks 16 and 17),
* the same `-report html` pages, compared by `scripts/same-html.pl`, which
  ignores only the generator comment, the date, the work directory's name
  and the stylesheet,
* the same database from `-write DIR` (compared as data by
  `scripts/same-written-db.pl`), and the same `cover.json` from a database `-write`
  updated in place,
* nacre on the database `cover` merged → same `cover.json`,
* `cover` on the database **nacre** merged → same `cover.json`.

`COVER_ARGS` and `EXTRA_DBS` choose the options and extra databases.

Inputs:

* `scripts/corpus.sh`: 16 pinned CPAN dists (Type-Tiny, Mojolicious,
  PPI, Moo, Template-Toolkit with its XS stash, ...), tested under
  Devel::Cover.
* `scripts/xs.sh`: `cover -test` and `nacre cover -test` each build and test
  their own copy of `fixtures/xs`, a distribution with XS code, and must print
  the same, exit the same and report the same coverage.
* `scripts/fixtures.sh`: `fixtures/convoluted` (string evals with `#line`
  to real and missing files, generated accessors and constructors,
  AUTOLOAD/DESTROY/goto, fork with exit and `_exit`, signatures, lexical
  subs, package blocks, source filters, overload, tie, formats, `__DATA__`,
  identical files at three paths, spaces and non-ASCII in paths, tests
  that die, `exit 3`, `_exit`, `chdir`, or spawn covered subprocesses, and
  the syntax new in perl 5.38, 5.40, 5.42 and 5.44, whose tests skip
  themselves on older perls).
  It runs them in scenarios: parallel, serial, `+ignore ^t/`, a source
  edited between runs, edit-and-revert, a pre-merged `cover.14` plus new
  runs, a source deleted after the run, `-ignore_covered_err`, a DB
  produced by `nacre test`, select/ignore/regex/`-coverage` combinations
  (including an empty selection and `-silent`), two databases with a
  conflicting file version, and tests run from `blib/` with and without
  `-prefer_lib`.

Collection add-ons (`Devel::Nacre::Accel`) are checked by
`nacre test --check-accel`, the `check` step of `nacre compare`, and
`scripts/accel-check.sh` on whole corpus suites. Every test process forks
at exit (`Devel::Nacre::ForkCheck`): Devel::Cover's plain end-of-process
walk and the walk with the add-on each write into a scratch copy of the
database, and the new run, every structure file and the digests must hold
the same data. They are compared decoded: Devel::Cover writes JSON keys in
hash order (sorted only with its `pretty` option), and that order differs
between any two processes whose hash activity differed. Then the add-on's
walk writes the real database. Both
sides start from the same counters, so test timing can't make them differ.
A no-op add-on passes and one that skips a single sub fails in every
process. `Devel::Nacre::Accel` is identical in every process of Moo (71),
PPI (71), Mojolicious (110), Template-Toolkit (160) and Type-Tiny (375).
(`MODE=runs` instead compares two whole runs and their CPU time; there,
Mojolicious's event-loop tests differ by run regardless of the add-on.)

## Plan

### Done (phase 1: collation)
- [x] Run/structure readers, merge semantics, canonical naming, uncoverable
- [x] Summary + `cover.json` byte-identical, summary table identical
- [x] `nacre merge` writing a `cover.14` that `cover` reads identically
- [x] `nacre test` parallel runner producing JSON databases
- [x] Differential harness, CPAN corpus, convoluted fixtures, scaling bench

### Done (phase 2: report parity)
- [x] `-select`/`-ignore`/`-select_re`/`-ignore_re` and `-prefer_lib`
- [x] `-coverage`, `-silent`, `-nosummary`, `-outputdir`, exact stdout
- [x] Merging several databases (`cover db1 db2`)
- [x] Per-line text report (`-report text`)

### Not yet
- [x] `-write` (write the merged database elsewhere) and `-delete`
- [x] `-report html` (Html_minimal, `cover`'s default), as `html-classic`
- [x] A new HTML report, `--report html` (below)
- [x] vim, nvim and compilation reports, `-annotation git`, `-launch`
- [x] `-test`, and gcov by way of Devel::Cover's `gcov2perl`
- [x] Very large `cover.14` files: runs are found first and decoded a batch at
  a time. A 162 MB file of 7,500 runs takes 0.3 GB of memory, not 1.7 GB.
  (`nacre merge` and `-write` still hold everything they write.)
- [ ] `html_basic` and `html_subtle`
- [x] Read Sereal and Storable databases

### The HTML report

`report/html.rs` writes the pages and `report/notes.rs` the words. Some
decisions behind them:

- **Percentages come from the same summary as `cover`'s**, so the reports never
  disagree. Lines are classed separately: never ran, partly tested (some
  criterion has an error there) or tested.
- **Colour marks what is missing.** Tested code is pale, so gaps stand out
  even in a file that is 98% covered. The two gap colours stay apart
  for colour-blind readers and also differ in shape (solid or dashed, full
  or part height).
- **Strips never hide a gap.** Each of up to 200 segments shows the worst line in
  it, so a single untested line in 10,000 is still visible.
- **Notes speak about one operand at a time.** Perl evaluates the right side
  of `$a && $b` only when `$a` is true, so "`$a` true and `$b` false never
  happened" is said as "`$b` was never false". A condition that is an
  operand of another gets no note of its own value: its parts say it.
- **Notes don't claim what didn't happen.** Branch counts alone aren't enough
  for that (quirk 12), so each claim is checked against the line's
  condition counts. Where those can't settle it, the note says "was never
  *counted* as false".

### Phase 3: collection (Devel::Cover's tracker)

Measured with `scripts/dc-profile.sh`, which wraps each step of
`Devel::Cover::_report` with timers (`scripts/perl/NacreDCProfile.pm`).
Results are summed over every test process (`prove -b -r -j16`, Apple M4
Max, perl 5.34). "Before END" is module loading plus running the tests
under the runops hook. "END" is Devel::Cover's end-of-process work.

| dist | procs | before END | END | of which: Deparse walk | find subs | read+write structures |
|---|---:|---:|---:|---:|---:|---:|
| Template-Toolkit | 160 | 35s (7%) | 493s (93%) | 482s | 10s | 5s |
| Type-Tiny | 375 | 68s (26%) | 189s (74%) | 166s | 19s | 13s |
| Mojolicious | 110 | 51s (28%) | 132s (72%) | 121s | 11s | 5s |
| Moo | 71 | 9s (41%) | 13s (59%) | 11s | 3s | 0.5s |
| PPI | 71 | 78s (60%) | 52s (40%) | 46s | 4s | 4s |
| JSON-PP | 80 | 251s (92%) | 20s (8%) | 18s | 4s | 0.2s |

Findings:

1. **The END-time walk dominates for most suites.** At exit every
   process runs `B::Deparse` over *every sub it loaded* from a covered
   file, executed or not. Statements, branches and conditions are recorded
   as side effects of the deparse (hooks on `deparse`, `logop`,
   `logassignop`, `binop`). A dist whose tests each load the whole library
   pays the whole library's deparse in every test.
2. **One B::Deparse hotspot.** `populate_curcvlex` runs once per deparsed
   sub and walks the pads of the whole `CvOUTSIDE` chain. That usually
   includes a file-level CV with thousands of unnamed op-target slots, at
   several XS calls per slot. On a Template-Toolkit test it was 78% of the
   walk. **`Devel::Nacre::Accel`** (`perl/lib`) caches each CV's
   contribution during `_report` only, and only for B::Deparse versions
   checked against (1.57 so far). It writes the identical database
   (`scripts/accel-check.sh`, see "How it's verified"):
   Template-Toolkit's walk drops from 482s to 157s, and `nacre test`
   (which loads it by default) runs that suite in 14s wall / 175s CPU
   instead of 27s / 352s. Other suites spread the walk across Deparse
   generally and see no change. On perl 5.44 the hotspot has mostly gone:
   B::Deparse 1.89's `populate_curcvlex` differs only in a constant's name
   (`PADNAMEf_OUR`), and with that change the add-on was identical in 682
   processes of six suites, but it saved only 5% of Template-Toolkit's CPU
   and nothing on Mojolicious. So it stays off there.
3. **Runtime hook**: about 100ns per counted statement or branch (a tight
   loop runs 14.5x slower). The `time` criterion, collected by default,
   costs about 40% of that (a clock read and a second keyed hash update per
   statement); `-coverage default,-time` avoids it at the price of the
   time column. `$^P`'s NOOPT flag costs nothing measurable. Two prototype
   changes to Cover.xs (`docs/experiments/devel-cover-1.51-fast-hook.patch`)
   kept the database identical: pointer-keyed statement counting flushed
   through `get_key` on op free or report, and a per-COP cache of the
   "collecting here?" decision. Together they saved only about 7%. The rest
   is spread over the per-op wrappers, conditionals and time, so a
   meaningfully faster hook means rewriting Cover.xs's whole per-op path.
4. **Structure files**: every process reads every structure file and
   rewrites them all at exit (upstream has a TODO about it). With parallel
   jobs, processes race on the per-sub `start` registry kept in those
   files, so Devel::Cover's database is not deterministic under `-j`.
   Compare collectors with serial runs, and with `Devel::Nacre::StableOrder`
   loaded (quirk 9); `scripts/accel-check.sh` does both.

Next, in order of expected payoff:
1. **A replay cache for the END walk.** The walk is a deterministic
   function of the optree and the walk order (quirk 9: the order of tied
   subs is not deterministic upstream, so a cache may fix one). Record each file digest's events once (op
   positions in a canonical traversal, plus the deparsed texts), then
   replay them in later processes. A cheap traversal finds the live ops,
   and the real `add_*_cover` calls still run, because some decisions
   depend on runtime counts. Any file whose optree fingerprint differs
   falls back to Deparse. The hard parts are the process-global `%Seen`
   dedupe and Deparse descending into nested closures. Expected: most of
   the 72-93% END share for suites like Template-Toolkit, Type-Tiny and
   Mojolicious.
2. Only rewrite structure files that changed.
3. A rewritten runops hook (XS), worthwhile mainly for compute-heavy
   suites (JSON-PP, PPI).
