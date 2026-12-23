# SonarQube output, and why its numbers differ from Devel::Cover's

## Producing it

```
nacre cover cover_db --report sonargeneric            # cover_db/sonar_generic.xml under the current directory
nacre cover cover_db --report sonargeneric --outputdir out   # out/sonar_generic.xml
nacre cover -report SonarGeneric cover_db             # the same, in cover's option syntax
nacre cover cover_db --report sonarsummary            # SonarQube's numbers, per file, next to Devel::Cover's
```

`sonargeneric` writes what `cover -report SonarGeneric`
([Devel::Cover::Report::SonarGeneric](https://metacpan.org/pod/Devel::Cover::Report::SonarGeneric)
0.7) writes, byte for byte. That was checked on every fixture scenario and
all 16 CPAN suites in the corpus (`make compare`), with the -select, -ignore,
-coverage and -prefer_lib options among them. Its quirks are kept on
purpose:

* **Output path.** Without `--outputdir`, the file goes to
  `cover_db/sonar_generic.xml` relative to the *current directory*, whatever
  database you named. SonarGeneric ignores both the database path and
  `-outputdir`.
* **No escaping.** File paths are not XML-escaped. A path containing `&`,
  `<` or `"` makes the file invalid XML.
* **Encoding.** The document is written in one piece, so a file name with
  characters above U+00FF switches the whole document to UTF-8.

One deliberate difference: a file with **no statement data** (for example a
`.pl` file run with `do` that has only file-scope code, which Devel::Cover
never measures) makes SonarGeneric die with `Can't call method "items" on an
undefined value`, and it writes nothing at all. nacre leaves that file out,
says so on stderr (`nacre: sonar_generic.xml: left out FILE: no statement
data`) and writes the rest. The comparison tools check the rest against
SonarGeneric run with those files ignored.

To import it, add this to `sonar-project.properties`:

```
sonar.coverageReportPaths=cover_db/sonar_generic.xml
```

## What the file says

The [generic coverage format](https://docs.sonarsource.com/sonarqube-server/analyzing-source-code/test-coverage/generic-test-data)
is one `<file path="...">` per source file. Inside it there is one
`<lineToCover lineNumber="N" covered="true|false" branchesToCover="B"
coveredBranches="C"/>` per line. SonarGeneric fills those fields from
Devel::Cover's database as follows:

| field | from Devel::Cover |
|---|---|
| lines listed | every line with at least one *statement*; other lines are not listed |
| `covered` | true if any statement on the line ran, or carries an uncoverable class that is a non-zero number (see below) |
| `branchesToCover` | the line's branch outcomes plus its condition outcomes: 2 per `if`/`unless`/`?:`/`&&=`..., and per condition 2 (`and_2`/`or_2`), 3 (`and_3`/`or_3`) or 4 (`xor_4`) |
| `coveredBranches` | how many of those outcomes have a non-zero count |

Subroutine, pod and time coverage are not exported.

## How the percentages are computed

Devel::Cover, per criterion and in total:
`100 - 100 * errors / items`. An item is a statement, a branch outcome, a
condition outcome, a subroutine, or a pod-documented sub. An item is an
error when it never ran. An item marked uncoverable is an error only if it
*did* run (unless its class is `ignore_covered_err`, or
`-ignore_covered_err` is given). The **total** pools every collected
criterion, subroutines included.

SonarQube ([metric definitions](https://docs.sonarsource.com/sonarqube-server/10.7/user-guide/code-metrics/metrics-definition)):

* line coverage = covered lines / lines to cover
* condition coverage = covered conditions / conditions to cover (here, the
  sums of `coveredBranches` and `branchesToCover`)
* **coverage** = (covered conditions + covered lines) / (conditions to cover + lines to cover)

## The differences, one by one

1. **Lines, not statements.** `my $a = 1; my $b = 2;` is two statements on
   one line. One statement that ran makes the whole line covered, so a line
   such as `my $x = f(); return $x if $x; die "bad";` counts as fully
   covered when `die` never ran. Every line also weighs the same, however
   many statements it has. So Sonar's line coverage can come out above
   Devel::Cover's statement coverage (Try-Tiny: 98.3% vs 94.8%) or below it
   (Sub-Quote: 87.0% vs 91.5%).
2. **Branches and conditions are one number.** Devel::Cover reports `if`
   outcomes and `&&`/`||`/`//` outcomes separately. Sonar's condition
   coverage is the two pooled together, weighted by outcome.
3. **No subroutine or pod coverage.** Devel::Cover's total includes
   subroutine coverage, usually its highest criterion. That is the main
   reason Sonar's overall coverage is lower than Devel::Cover's total in 15
   of the 16 suites below.
4. **Uncoverable markers mostly don't carry over.**
   * `# uncoverable statement`: Devel::Cover counts it as satisfied when it
     didn't run. SonarGeneric ORs the statement's count with its uncoverable
     *class* taken as a number, so the line is reported uncovered unless the
     class is a non-zero number. The default class (`default`) and
     `ignore_covered_err` count as 0. A class like `1` or `2abc` would make
     the line covered.
   * `# uncoverable branch` / `# uncoverable condition` are ignored: the
     outcomes stay to cover and stay uncovered.

   Sonar has no line-level coverage exclusion. `sonar.coverage.exclusions`
   works on whole files.
5. **`-coverage` changes the branch counts.** When `cover` is limited to
   some criteria (`-coverage statement`), branches and conditions that were
   never reached are not padded to their full number of outcomes. A branch
   with nothing recorded then counts 0 outcomes instead of 2. Run the Sonar
   report with branch and condition coverage included (the default).
6. **Paths must match what Sonar indexed.** The database holds paths as the
   tests loaded them: `blib/lib/Foo.pm` after `make test`, `lib/Foo.pm`
   with `prove -l`, absolute paths for modules outside the project. Sonar
   ignores entries for files it didn't index, with a warning. Use
   `--prefer-lib` (cover's `-prefer_lib`) to report `blib/lib/X` as
   `lib/X`, or run the tests with `-l`.
7. **Test files.** Devel::Cover includes `t/*.t` unless told otherwise, and
   Sonar doesn't want coverage for files it treats as tests. Leave them out
   with `--ignore-re '^t/'` (or collect with `+ignore,^t/`).
8. **Line numbers must exist in the file.** Code compiled with `#line`
   directives, source filters or generated code can carry line numbers
   beyond the end of the file. Sonar reports an error for those ("Line N is
   out of range").
9. **Batching affects what is measured, not how it is reported.** When
   tests share processes (`nacre test --batch N`, or your own multiplexer),
   code that runs once per process runs once per batch. Code that only runs
   when a module isn't loaded yet may not run at all. Devel::Cover never
   measures the file-scope code of files loaded with `do`/`require`, so a
   batch also stops measuring the test files' own top-level statements.
   This affects both reports the same way.

## Real numbers

Devel::Cover's criteria and total next to the SonarQube measures computed
from the same databases (perl 5.34, Devel::Cover 1.51, the corpus suites
run with `prove -lr t`, one process per test):

| suite | stmt | bran | cond | sub | **D::C total** | Sonar line | Sonar cond | **Sonar coverage** | lines | conds |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Try-Tiny | 94.8 | 78.9 | 46.7 | 100.0 | **85.9** | 98.3 | 69.8 | **84.8** | 59 | 53 |
| Path-Tiny | 92.8 | 81.5 | 70.0 | 98.1 | **86.2** | 93.3 | 77.8 | **85.3** | 669 | 716 |
| Class-Tiny | 100.0 | 86.8 | 77.8 | 100.0 | **94.8** | 100.0 | 83.9 | **92.4** | 63 | 56 |
| Role-Tiny | 98.0 | 82.4 | 64.7 | 98.1 | **90.6** | 98.3 | 75.3 | **88.8** | 240 | 170 |
| Sub-Quote | 91.5 | 84.6 | 73.5 | 97.1 | **87.8** | 87.0 | 79.9 | **82.8** | 239 | 364 |
| Moo | 80.0 | 77.4 | 59.4 | 91.5 | **78.1** | 78.9 | 70.2 | **74.9** | 1043 | 885 |
| Exporter-Tiny | 92.6 | 70.9 | 55.0 | 87.8 | **82.1** | 92.2 | 66.5 | **79.4** | 219 | 218 |
| Type-Tiny | 92.3 | 75.0 | 63.0 | 95.0 | **84.5** | 92.3 | 70.7 | **82.1** | 5350 | 4747 |
| Mojolicious | 93.5 | 86.5 | 76.7 | 95.5 | **90.0** | 93.1 | 83.0 | **88.1** | 6656 | 6446 |
| PPI | 91.5 | 75.9 | 73.7 | 93.7 | **85.7** | 89.8 | 75.3 | **83.1** | 3463 | 2990 |
| Perl-Critic-Policy-PreferredModules | 93.8 | 76.4 | 64.7 | 91.9 | **85.7** | 93.5 | 73.6 | **84.1** | 310 | 276 |
| JSON-PP | 89.8 | 77.6 | 72.9 | 81.4 | **83.2** | 92.0 | 76.2 | **83.5** | 829 | 966 |
| Text-CSV | 93.7 | 87.6 | 81.2 | 97.4 | **89.1** | 94.1 | 85.0 | **88.8** | 1840 | 2638 |
| HTTP-Tiny | 89.3 | 73.1 | 66.6 | 91.8 | **79.9** | 89.5 | 70.5 | **78.8** | 638 | 821 |
| Getopt-Long | 62.9 | 34.3 | 33.8 | 84.6 | **47.7** | 60.5 | 34.1 | **44.9** | 658 | 944 |
| Template-Toolkit | 93.5 | 77.2 | 75.7 | 96.1 | **87.2** | 92.8 | 76.7 | **85.2** | 4072 | 3619 |

Sonar's coverage was 0.3 to 5.0 points below Devel::Cover's total. The one
exception is JSON-PP, whose low subroutine coverage pulls Devel::Cover's
total down. Pod coverage is absent from both columns: Pod::Coverage wasn't
installed where `cover` ran.

`nacre cover --report sonarsummary` prints this comparison per file for
your own database. `nacre compare` includes the totals in its report.
