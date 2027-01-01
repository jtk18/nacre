# Running nacre on a large suite

This is the guide for measuring nacre on a suite of thousands of test files
(10,000+): batched runs, tests that interfere with each other, your own
multiplexer, and which outputs are safe to share.

## The comparison run

From the project's top directory (where you would run `prove`):

```
nacre compare -l -j 16 --batch 50 --timeout 600 \
    --isolation isolation.txt --out /tmp/nacre-compare
```

It runs four steps (`--steps` picks a subset, in order):

| step | what it does | what it costs |
|---|---|---|
| `plain` | the suite under Devel::Cover | one coverage run |
| `accel` | the suite under Devel::Cover with nacre's accelerator (Devel::Nacre::Accel) | one coverage run |
| `check` | the suite again; at exit every process forks and writes its coverage both with and without the accelerator into scratch databases, and compares them (run data, every structure file, digests) | about one coverage run plus two extra end-of-run walks per process |
| `report` | `cover` and `nacre cover` on the `plain` database: their times, and whether cover.json, the summary table and sonar_generic.xml are identical | one `cover` run |

So the whole run is roughly three times your suite under coverage, plus a
`cover`. For timings only, use `--steps plain,accel`. For exactness only,
use `--steps check`.

Each step uses the same batches, isolation and parallelism, so the steps
are compared like for like.

### Output

In `--out`:

* `report.md`: numbers only (times, CPU, memory, counts, verdicts). No file
  or test names, so it is safe to share (in an issue, say).
* `report.json`: the same numbers, machine-readable.
* `details.txt`: names of failing, batch-sensitive and flaky tests, and of
  processes where the check found a difference. Keep it private if your
  code is.
* `<step>/db`: the coverage database. `<step>/results.json` holds per-test
  results and timings. Also `<step>/failures.txt` (test output),
  `<step>/batch-sensitive.isolation`, and `check/forkcheck.log`. All of
  these contain names; don't share them if your code is private.
* `report/`: the `cover` and `nacre cover` outputs being compared, and
  `sonar-summary.txt`.

`nacre compare` exits 1 if the check or the report step found a difference,
or if the check got no result from any process. Where the accelerator is off
(it only works with the B::Deparse of perl 5.34), there is nothing to check,
and the report says so.

## Batching: `--batch N`

Devel::Cover does most of its work when a process exits: it walks every sub
that was loaded, every time. In a large application that walk dominates,
and running many test files in one process pays for it once per batch.

`--batch N` runs up to N test files in each perl process. With no
`--runner`, nacre's multiplexer (Devel::Nacre::Mux) runs them one after
another.

N is an upper limit. nacre makes batches smaller when there are too few
tests to keep `-j` processes busy: it aims for at least two batches per
process slot, so a long batch at the end doesn't run alone. With 10,000
tests, `-j 16` and `--batch 50` nothing changes (200 batches); with 71
tests and `-j 15` a `--batch 20` becomes batches of 3. The summary line and
`report.md` give the size used.

What it saves, on five CPAN suites under Devel::Cover (`nacre compare
--steps plain,accel -j 15`; 16-core Apple M4 Max; wall seconds / CPU
seconds):

| suite | tests | one process per test | + accelerator | `--batch 20` | `--batch 20` + accelerator |
|---|---|---|---|---|---|
| Type-Tiny | 375 | 17.5 / 227 | 17.1 / 222 | 9.0 / 59 | 8.7 / 57 |
| Template-Toolkit | 160 | 28.6 / 321 | 18.0 / 169 | 16.7 / 88 | 13.8 / 52 |
| Mojolicious | 109 | 11.8 / 147 | 12.1 / 151 | 10.5 / 68 | 10.4 / 67 |
| PPI | 71 | 10.7 / 107 | 10.9 / 110 | 11.4 / 68 | 11.3 / 68 |
| Moo | 71 | 1.5 / 20 | 1.5 / 21 | 1.1 / 11 | 1.1 / 11 |

These suites are too small to keep 15 processes busy, so their wall time
is set by their slowest test file (PPI's takes 10–12 s, Mojolicious's
8–10 s). On a suite that keeps every core busy for its whole run, wall
time follows the CPU column.

Between tests the multiplexer puts back what it can:

* each file runs in package `main`, as it would on its own;
* what a test added to `main::` is deleted afterwards. So are packages it
  brought into being (`package Foo;` in the test, or a class a class
  builder made for it). So are the names Moo, Role::Tiny,
  Class::Method::Modifiers, Class::MOP and any other module's global hashes
  recorded for those packages. A package nested in one of the test's (a
  test's `package Types` and the module Types::Standard) stays;
* the test's END blocks run when it finishes;
* `exit`, `die` and `POSIX::_exit` end the test, not the batch, including
  an `exit` during compilation (`use Test::More skip_all => ...`);
* `%ENV` is restored, except for what a module set when the test loaded it
  (a test library that chooses the database, say): the module stays loaded,
  so nothing would set it again for the next test. nacre takes a variable
  for the module's if the test loaded a new module, doesn't assign the
  variable itself, and isn't named in it;
* `%SIG`, `@INC`, `@ARGV`, `$0`, the working directory, umask, the
  standard handles (untied, if the test tied them), pending alarms and the
  usual punctuation variables are restored, `$?` starts at 0 as in a new
  perl, and `DATA` is closed;
* Test::Builder/Test2 state is reset, FindBin recomputed, and `DATA` after
  `__END__` provided;
* process-wide state of some frameworks is reset: for Mojolicious,
  Test::Mojo's default app, the shared Mojo::IOLoop and the `__DATA__`
  template cache; for Type::Tiny, the type registry of `main`; for Moose,
  the types and the classes of the test; for Dancer2, its apps; for
  Template::Test, its plan and held-back results (printed at the end of
  the test, as its END block would at the end of a process);
* File::Spec is loaded before the first test, as Devel::Cover does, so a
  test that loads it pretending to be on Windows can't change it for the
  rest of the batch;
* taint-mode tests (`#!perl -T`) get a process of their own.

**Your application's own state: `--mux-hook MODULE`.** If your code keeps
things per process (a database handle, a config singleton, a cache), give
nacre a module of your own that resets them:

```perl
package MyApp::NacreHook;          # found through -I / -l like any module
sub before_test { my ($class, $file) = @_; ... }
sub after_test  { my ($class, $file) = @_; MyApp::DB->disconnect_all; ... }
1;
```

```
nacre compare --batch 50 --mux-hook MyApp::NacreHook ...
```

Both methods are optional. They run in the batch's process, around each
test; an exception is printed and otherwise ignored.

**Ending a process early.** Some things can only be had again by loading a
module or script again. When a test leaves one behind, its process ends as
it would have ended after that test alone, and the rest of the batch goes on
in a new one:
* a `__WARN__`, `__DIE__` or signal handler that a module installed
  (Test::Warnings does), without which later tests would pass whatever they
  warn about. Not the handlers of Test::NoWarnings and Carp::Always: the
  batch puts back what they keep. Test::NoWarnings's "no warnings" test runs
  at the end of each test that uses it, as its END block does at the end of
  a process of its own, and the next test that uses it gets its handler
  again. Carp::Always is turned off after each test that turned it on.
  It is the same if a test library of yours does the `use` for the tests,
  unless it uses both modules, or the tests load it by its path
  (`require "./bin/tool"`): then the process does end. A handler for
  Ctrl-C (`INT`, `HUP` or `QUIT`) is just dropped;
* code from another file that would have to go with what the test added: a
  script it loaded with `require "./bin/tool.pl"`, or a module whose package
  it reopened to replace a sub;
* a module whose package the next test declares for itself, without loading
  the module.

A suite in which every test does that gets a process per test, and no gain
from `--batch`. nacre says how many tests ended their process; `-v` lists
them with the reason. On the CPAN suites it is 9 of Type-Tiny's 375, 3 of
Mojolicious's 109, 1 of PPI's 71, and none of Moo's.

When a test kills its process (`exec`, a crash, an unhandled `alarm`), the
tests that had finished in it are run again too, as their coverage is gone.
When a process fails after all its tests (a module's END block sets `$?`, or
runs a test that fails, as DBIx::Class's test library does to find leaks),
all of them are run again on their own, to find out whose fault it was.

It cannot undo these:
* modules loaded by one test are loaded for the next;
* changes to packages that existed before the test (monkey-patching,
  caches, package variables of loaded modules). For instance, a Type-Tiny
  test removes the `Str` type from Types::Standard on purpose, and seven
  tests run after it in the same process fail;
* objects that outlive the test;
* `eval { exit }`;
* a file that an earlier test loaded, when a test requires it by another
  path (`require "$FindBin::Bin/../bin/tool"` after `require "./bin/tool"`).
  Perl takes it for a new file and compiles it again, so its subs are
  redefined, and a file with fatal warnings dies. The retry below runs such
  a test alone.

Tests that check that something is *not* loaded fail in any shared process.

**Retry.** A test that fails inside a batch is run again in a process of its
own, and that result is the one that counts. If it passes alone it is
reported as *batch-sensitive*. `--write-isolation FILE` (or
`batch-sensitive.isolation` from `nacre compare`) lists those tests as
`alone` lines, ready for `--isolation`. It adds to FILE, so that can be the
file `--isolation` reads. `--no-retry` turns retrying off.

On the CPAN suites in the corpus, under coverage, `--batch 20 -j 15`
(batches shrunk to 3–13 tests, see above):

| suite | tests | batch-sensitive | all that pass alone pass after retry |
|---|---|---|---|
| Moo | 71 | 2 | yes |
| Mojolicious | 109 | 2 | yes |
| PPI | 71 | 0–1 | yes |
| Template-Toolkit | 160 | 1–2 | yes |
| Type-Tiny | 375 | 13–14 (7 with its one destructive test `--alone`) | yes |

Which tests show up depends on what else is in their batch, so the list
changes with `--batch`, `-j` and the isolation file. Retrying costs a
process per failing test; a long list is the cue to add `alone` lines
(or a `--mux-hook`).

It works the other way too: a test can pass in a batch and fail on its
own, because it relies on something an earlier test did (Template-Toolkit's
compile1–5.t reuse each other's compiled templates; run unbatched in
parallel, they race). nacre doesn't look for those; an unbatched run now
and then shows them.

### Effects on coverage

Batching changes what Devel::Cover sees, the same way for every step:

* code that runs once per process (lazy loading, caches, singletons) runs
  once per batch, so counts are lower, and code that only runs when
  something isn't loaded yet may not run at all;
* Devel::Cover never measures the file-scope statements of files loaded
  with `do` or `require`, and a batch loads each test file that way. So
  the test files' own top-level lines go unmeasured: leave `t/` out of the
  report (`--cover-options +ignore,^t/`). The same goes for the top-level
  lines of modules and scripts that tests load, batched or not;
* a sub that a test replaces (`*Foo::bar = sub {...}`) stays replaced for
  the rest of the batch, and Devel::Cover can't see the original any more:
  what ran in it before is not recorded in that process;
* a sub that Test::MockModule mocked and then put back has no pod entry
  in that process, because perl marks its glob as imported and
  Pod::Coverage leaves imported subs out. Only processes that did not mock
  it count its pod. This is the same with a process per test;
* a test that fails in a batch is rerun on its own, and both runs count.

So totals can differ from an unbatched run: by up to two points on the CPAN
suites tried, in either direction, and by more if tests replace many subs. When a number has to be comparable (a
coverage gate, say), always collect it the same way.

Each test process, batched or not, writes a database of its own, in
`nacre-parts` inside the database, and nacre puts them together at the end. Several runs may add to one database at the same time, with
`--keep-db`. Processes that share one, as Devel::Cover has them do, number a
file's statements differently when they know different subs of it, and the
last one to finish decides which numbers count: code that never ran could
then be reported as covered. Until the end of the run this takes disk space
for a structure of every file in every process: for PPI (93 files) 0.5 MB
per process.

### One run per test: `--per-test-runs`

A batch writes one Devel::Cover run for all of its tests, so the database
cannot say which test ran which line. With `--per-test-runs`, each test of
a batch gets a run of its own, with `run` set to the test file, as with a
process per test. The end-of-process walk is still paid once per batch.

Each run, batched or not, also has `loaded`: the files of the suite that
the test loaded, other than the test itself. "The files of the suite" are
those that Devel::Cover would cover, so `+ignore` and `+select` change
the list. A tool that runs only the tests that a change can break needs
this list for a file whose code all runs at load time. Such a file has
nothing to count after the test that loaded it first.

A module that an earlier test of the batch loaded is not loaded again. So
the flag puts a `CORE::GLOBAL::require` in each batch. It records what
each file loads, and what loading it ran. A test that requires a file then
gets that file, the files that it loads, and what their loading ran, as if
it had loaded them itself. Moo, Role::Tiny and Module::Runtime load modules
in ways that the override does not see, so their loaders are wrapped too.
`--per-test-runs` changes these things:

* each batch costs more. On 59 tests of one suite at `-j4`, CPU time was
  81 s with a process per test, 39 s with `--batch 20`, and 49 s with
  `--batch 20 --per-test-runs`. The database holds one run per test;
* a require through the override has more stack frames. Its errors, and
  `caller` at the file scope of a required file, name the same place as
  without it. A suite that sets a `CORE::GLOBAL::require` of its own after
  the batch starts replaces the override;
* when a test starts, the suite's modules that earlier tests loaded are not
  in `%INC` until something asks for them, though they are in memory. Code
  that looks in `%INC` to find out what is there can fail on that. The test
  is then run again alone;
* a test that is run again alone counts once;
* END blocks of modules run once, at the end of the batch. What they run
  counts for each test that loaded a file with one;
* what a test gets from loading a file is counted as it was the first
  time, and the other effects of a batch above still apply: code that runs
  once per process runs once per batch;
* a loader that asks whether a class is there, rather than for its file,
  hides the module from the tests after the first one that loaded it,
  unless the test runs a sub of it, or it is a parent or role of a class
  that the test loaded.

`scripts/per-test-runs.sh` runs a suite with a process per test, and then
in batches, and compares what each test ran and what it loaded. It
compares which lines ran, not how often. Give it a distribution and the
options of `nacre test` to run it on your own suite:

    scripts/per-test-runs.sh ~/src/My-Dist -l

## Your own multiplexer: `--runner`

If you already batch your tests, keep doing it:

```
nacre compare --batch 50 --runner 'perl $NACRE_PERL_SWITCHES bin/my-mux "$@"' ...
```

For each batch nacre runs `sh -c CMD nacre-batch FILE...`, in the
project's top directory, with:

* `$NACRE_PERL_SWITCHES` (also in `$HARNESS_PERL_SWITCHES`): the perl
  switches for the step: `-I...` and one `-M...` that loads Devel::Cover
  and nacre's additions to it. Put them on the command
  line of every perl that runs tests, since that is where coverage is
  collected. A runner built on TAP::Harness or prove picks up
  `$HARNESS_PERL_SWITCHES` by itself. Leave it unquoted: it is several
  switches, split at blanks. When a path has a blank in it, that part goes in
  `$PERL5LIB` or `$DEVEL_COVER_OPTIONS` instead, so pass those on too.
* `$NACRE_PERL`: the perl to use (`--perl`).
* `$NACRE_JOB`, `$HARNESS_ACTIVE`, `$DEVEL_COVER_DB_FORMAT=JSON`, and
  `$TMPDIR` with `--tmpdir-per-job`.

The runner's exit status is the batch's result. A batch that fails has its
tests rerun one at a time through the runner, for per-test results. Your
isolation rules still apply: `--alone`/`--serial` tests are handed to the
runner one per invocation. `--timeout` counts per batch with a runner.

## Isolation

```
--alone PATTERN      own process, in parallel with the rest
--serial PATTERN     own process, run last, one at a time, nothing else running
--isolation FILE     a file of such lines
```

```
# isolation.txt
alone  t/db/**                  # ** matches across directories
alone  t/legacy/*_slow.t        # * and ? stay within one
serial t/integration/*.t        # e.g. tests that bind fixed ports
alone  re:^t/(web|api)/.*_ws\.t$
```

Patterns match test paths as given, with or without a leading `./`. Only
`*`, `**` and `?` are special: for `[0-9]` and the like, use `re:`.

### `testrules.yml`

nacre follows the rules file that `prove` follows: `$HARNESS_RULESFILE`, or
else `testrules.yml` or `t/testrules.yml`. With this one, from
Template-Toolkit, the `compile` tests run one after another and then the rest
in parallel:

```yaml
seq:
  - seq: t/compile*.t
  - par: **
```

prove's own module (TAP::Parser::Scheduler, which describes the format) reads
the file and matches the tests. Tests that the rules let run at the same time
are batched as usual. Each test of a sequence gets a process of its own, so a
file that puts every test in a sequence leaves nothing to batch. `--serial`
tests run last, whatever the file says. To go without the file, set
`HARNESS_RULESFILE` to one that doesn't exist.

## Other options

| option | |
|---|---|
| `--timeout SECS` | stop a test that runs longer: SIGTERM to its process group, SIGKILL a minute later. In a batch the clock restarts with each test. The batch exits through its END blocks, so the tests that finished keep their coverage, and the test that hung (and the ones not started) are rerun on their own |
| `--test-list FILE` | the tests to run, one per line, instead of searching `t/` |
| `--skip PATTERN` | leave tests out (repeatable) |
| `--tmpdir-per-job` | an empty `TMPDIR` per process, removed afterwards |
| `--mux-hook MODULE` | your `before_test`/`after_test` reset hooks (see Batching) |
| `--no-retry` | don't rerun tests that fail in a batch |
| `--write-isolation FILE` | (`nacre test`) add the batch-sensitive tests as `alone` lines |
| `-j N` | processes at a time (default: CPUs) |
| `-l`, `-b`, `-I DIR` | as for prove (passed to perl as absolute paths) |
| `--cover-options OPTS` | more Devel::Cover options, e.g. `+ignore,^t/` |
| `--results FILE` | (`nacre test`) per-test results and timings as JSON |

`nacre test` takes the same options for an ordinary coverage run (with the
accelerator; `--no-accel` without). `nacre test --check-accel` runs the
exactness check alone.
