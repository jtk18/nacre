use clap::{Args, Parser, Subcommand};

use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(
    author,
    version,
    args_override_self = true,
    after_help = "`nacre cover [cover's options] [DBS]` takes `cover`'s own option spelling\n(-report text, -select_re ^lib/, -nosummary, ...) and runs `nacre report`."
)]
/// A Perl test runner and coverage utility.
pub struct Opts {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Run tests in parallel under Devel::Cover, then report.
    Test(Box<TestArgs>),
    /// Report on an existing Devel::Cover database (like `cover`). Any
    /// further databases are merged in, as `cover db1 db2` does.
    Report(ReportCmd),
    /// Merge runs/ into cover.14, as `cover` does before reporting.
    Merge(MergeArgs),
    /// Delete databases and the reports in them, as `cover -delete` does.
    /// Anything else in the directory is left alone.
    Delete(DeleteArgs),
    /// Measure and check a suite end to end: run it under Devel::Cover with
    /// and without nacre's accelerator, check the accelerator in every
    /// process, and compare `cover` with nacre on the result. Writes
    /// report.md (no file names; shareable), report.json and details.txt.
    Compare(CompareArgs),
}

#[derive(Args, Debug, Clone)]
pub struct MergeArgs {
    #[command(flatten)]
    pub db: DbArgs,
    /// Show what would change without writing anything.
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Args, Debug, Clone)]
pub struct DeleteArgs {
    /// Databases to delete [default: cover_db]
    pub dbs: Vec<PathBuf>,
    /// Don't say what is deleted.
    #[arg(long)]
    pub silent: bool,
}

#[derive(Args, Debug, Clone)]
#[command(args_override_self = true)]
pub struct ReportCmd {
    /// Databases; the first is the one reported on (default cover_db).
    pub dbs: Vec<PathBuf>,
    #[command(flatten)]
    pub dist: DistArgs,
    #[command(flatten)]
    pub args: ReportArgs,
}

/// `cover -test` and `cover -gcov`.
#[derive(Args, Debug, Clone)]
pub struct DistArgs {
    /// First delete the databases and run the distribution's own tests under
    /// Devel::Cover (`./Build test` or `make test`), as `cover -test` does.
    /// --coverage, --select and --ignore then say what to collect. `nacre
    /// test` is faster. The exit status is that of the tests.
    #[arg(long)]
    pub test: bool,
    /// With --test, add to the databases instead of deleting them.
    #[arg(long)]
    pub keep_db: bool,
    /// Add coverage of C and XS code, with gcov and Devel::Cover's gcov2perl.
    /// auto: if perl was compiled with gcc (or clang) and there is something
    /// to add [default: auto with --test, else never]
    #[arg(long, value_name = "WHEN", num_args = 0..=1, require_equals = true,
          default_missing_value = "always")]
    pub gcov: Option<GcovWhen>,
    /// Run gcov in the directory of each file, for XS code in subdirectories.
    #[arg(long)]
    pub gcov_chdir: bool,
    /// Don't add coverage of files outside the distribution, such as perl's
    /// own headers (`gcov -r`).
    #[arg(long)]
    pub relative_only: bool,
    /// The `make` to run the tests with [default: the one perl was built with]
    #[arg(long, value_name = "PROG")]
    pub make: Option<String>,
}

#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum GcovWhen {
    Auto,
    Always,
    Never,
}

#[derive(Args, Debug, Clone)]
pub struct DbArgs {
    /// The Devel::Cover database directory [default: cover_db]
    #[arg(long)]
    pub db: Option<PathBuf>,
    /// Directory relative file names in the database are resolved against
    /// (where the tests ran). Defaults to the current directory, as `cover`.
    #[arg(long, default_value = ".")]
    pub base: PathBuf,
}

impl DbArgs {
    pub fn path(&self) -> PathBuf {
        self.db.clone().unwrap_or_else(|| PathBuf::from("cover_db"))
    }
}

#[derive(Args, Debug, Clone)]
pub struct ReportArgs {
    #[command(flatten)]
    pub db: DbArgs,
    /// Reports to produce, in order (repeatable):
    /// json: cover.json in the output directory;
    /// text: per-line listing on stdout;
    /// sonargeneric: SonarQube generic coverage XML, as
    /// Devel::Cover::Report::SonarGeneric writes it (cover_db/sonar_generic.xml
    /// under the current directory, or in --outputdir if given);
    /// html: what the tests leave out, by file and line, starting at
    /// html/index.html in the output directory;
    /// html-classic: the pages `cover -report html` writes, starting at
    /// coverage.html in the output directory;
    /// compilation: a line for each uncovered thing on stdout, worded like
    /// Perl's errors, for an editor to step through;
    /// vim, nvim: coverage.vim or coverage.lua in the output directory, a
    /// script to source that shows coverage as signs beside the code;
    /// sonarsummary: SonarQube's coverage measures per file next to
    /// Devel::Cover's total, on stdout.
    #[arg(long, value_name = "FORMAT", ignore_case = true,
          value_parser = ["json", "text", "html", "html-classic", "compilation", "vim", "nvim",
                          "sonargeneric", "sonarsummary"])]
    pub report: Vec<String>,
    /// Add columns to the text report. git: the commit, author and date that
    /// last changed each line ($DEVEL_COVER_GIT_ANNOTATE holds extra options
    /// for `git blame`).
    #[arg(long, value_name = "WHAT", ignore_case = true, value_parser = ["git"])]
    pub annotation: Vec<String>,
    /// Open the HTML report when it's written, with $BROWSER if set.
    #[arg(long)]
    pub launch: bool,
    /// Same as --report json.
    #[arg(long)]
    pub json: bool,
    /// Criteria to show, e.g. `stmt,bran` or `default,-time`. Repeatable.
    #[arg(long, value_name = "CRITERIA")]
    pub coverage: Vec<String>,
    /// Only report on files matching these globs. Repeatable.
    #[arg(long, value_name = "GLOB")]
    pub select: Vec<String>,
    /// Don't report on files matching these globs. Repeatable.
    #[arg(long, value_name = "GLOB")]
    pub ignore: Vec<String>,
    /// Only report on files matching these regexes. Repeatable.
    #[arg(long, value_name = "RE")]
    pub select_re: Vec<String>,
    /// Don't report on files matching these regexes. Repeatable.
    #[arg(long, value_name = "RE")]
    pub ignore_re: Vec<String>,
    /// Report blib/lib/X as lib/X when that file exists.
    #[arg(long)]
    pub prefer_lib: bool,
    /// Don't print progress messages.
    #[arg(long)]
    pub silent: bool,
    /// Where to write reports. Defaults to the database directory.
    #[arg(long)]
    pub outputdir: Option<PathBuf>,
    /// Also write everything read, merged, as a database in DIR, and leave
    /// the databases read as they were. Without DIR, merge it all into the
    /// first database. JSON databases only.
    #[arg(long, value_name = "DIR", num_args = 0..=1, require_equals = true)]
    pub write: Option<Option<PathBuf>>,
    /// Don't print the summary table.
    #[arg(long)]
    pub no_summary: bool,
    /// Don't count covered-but-uncoverable code as an error.
    #[arg(long)]
    pub ignore_covered_err: bool,
    /// Summarise pod coverage even if the database has none (it is always
    /// summarised if it has: `-coverage -pod` leaves it out).
    #[arg(long)]
    pub pod: bool,
    #[command(flatten)]
    pub html: HtmlArgs,
    /// Width of the summary table (`cover` uses 80 when not on a terminal).
    #[arg(long, default_value_t = 80)]
    pub width: usize,
    /// Print timings and, from `nacre test`, all the output of tests that
    /// failed (also of those that failed only in a batch).
    #[arg(short, long)]
    pub verbose: bool,
}

/// Options of the HTML reports, most of them `cover -report html`'s.
#[derive(Args, Debug, Clone)]
pub struct HtmlArgs {
    /// html-classic, vim, nvim: name of the file [default: coverage.html,
    /// coverage.vim, coverage.lua]
    #[arg(long, value_name = "FILE")]
    pub outputfile: Option<String>,
    /// html, html-classic: heading of the main page [default: the
    /// distribution's name, or "Coverage Summary" for html-classic]
    #[arg(long, value_name = "TEXT")]
    pub summarytitle: Option<String>,
    /// html-classic: leave out pod and blank lines.
    #[arg(long)]
    pub no_html_pod: bool,
    /// html-classic: show what follows __END__ or __DATA__ too.
    #[arg(long)]
    pub data: bool,
    /// html-classic: show branch and condition detail in the file's page,
    /// and don't write separate pages for it.
    #[arg(long)]
    pub unified: bool,
    /// html-classic: percentage below which a figure is red.
    #[arg(long, default_value_t = 75.0, value_name = "PERCENT")]
    pub report_c0: f64,
    /// html-classic: percentage below which a figure is orange.
    #[arg(long, default_value_t = 90.0, value_name = "PERCENT")]
    pub report_c1: f64,
    /// html-classic: percentage below which a figure is yellow.
    #[arg(long, default_value_t = 100.0, value_name = "PERCENT")]
    pub report_c2: f64,
}

/// How to run a test suite: shared by `nacre test` and `nacre compare`.
#[derive(Args, Debug, Clone)]
pub struct RunArgs {
    /// Tests to run; directories are searched for *.t files. Default: t
    pub tests: Vec<PathBuf>,
    /// Read the test files to run from FILE (one per line), instead of
    /// searching directories.
    #[arg(long, value_name = "FILE")]
    pub test_list: Option<PathBuf>,
    /// Leave out tests matching PATTERN (glob, `**` for any depth, or
    /// `re:REGEX`). Repeatable.
    #[arg(long, value_name = "PATTERN")]
    pub skip: Vec<String>,
    /// The number of processes to run concurrently. Default is number of cpus.
    #[arg(short, long, default_value_t = num_cpus::get())]
    pub jobs: usize,
    /// Add lib/ to @INC (like prove -l).
    #[arg(short = 'l', long)]
    pub lib: bool,
    /// Add blib/lib and blib/arch to @INC (like prove -b).
    #[arg(short = 'b', long)]
    pub blib: bool,
    /// Extra include directories.
    #[arg(short = 'I', value_name = "DIR")]
    pub include: Vec<PathBuf>,
    /// Perl interpreter to use.
    #[arg(long, default_value = "perl")]
    pub perl: String,
    /// Run up to N test files one after another in each perl process
    /// (nacre's multiplexer, Devel::Nacre::Mux), so per-process costs such as
    /// Devel::Cover's end-of-run work are paid once per batch. Tests matching
    /// --alone/--serial, and taint-mode tests, still get a process each.
    #[arg(long, default_value_t = 1, value_name = "N")]
    pub batch: usize,
    /// Tests that need a process of their own (PATTERN as for --skip).
    /// Repeatable.
    #[arg(long, value_name = "PATTERN")]
    pub alone: Vec<String>,
    /// Tests that need a process of their own with nothing else running:
    /// they run last, one at a time. Repeatable.
    #[arg(long, value_name = "PATTERN")]
    pub serial: Vec<String>,
    /// File of `alone PATTERN` and `serial PATTERN` lines (# comments).
    #[arg(long, value_name = "FILE")]
    pub isolation: Option<PathBuf>,
    /// Run each batch with your own command instead of nacre's multiplexer:
    /// `sh -c CMD nacre-batch FILE...`. $NACRE_PERL_SWITCHES (also in
    /// $HARNESS_PERL_SWITCHES) holds the perl switches that turn coverage on,
    /// e.g. --runner 'perl $NACRE_PERL_SWITCHES bin/my-mux "$@"'.
    #[arg(long, value_name = "CMD")]
    pub runner: Option<String>,
    /// A Perl module of the suite's own (found through -I/-l) whose
    /// before_test(FILE) and after_test(FILE) class methods nacre's
    /// multiplexer calls around each test in a batch, to reset what the
    /// application keeps per process (connections, caches, singletons).
    #[arg(long, value_name = "MODULE")]
    pub mux_hook: Option<String>,
    /// Don't rerun a test that fails in a batch on its own. By default it
    /// is, its result is the one that counts, and if it passes that way it
    /// is listed as batch-sensitive (a candidate for --alone).
    #[arg(long)]
    pub no_retry: bool,
    /// Add the batch-sensitive tests to FILE as `alone` lines, for
    /// --isolation. What is in it stays.
    #[arg(long, value_name = "FILE")]
    pub write_isolation: Option<PathBuf>,
    /// Give each process its own empty TMPDIR.
    #[arg(long)]
    pub tmpdir_per_job: bool,
    /// Stop a test after this many seconds: SIGTERM to its process and
    /// everything it started, SIGKILL a minute later. In a batch the clock
    /// is per test, and the batch exits through its END blocks so the tests
    /// that finished keep their coverage; the test that hung, and those
    /// that never started, are rerun on their own. With --runner it is per
    /// batch.
    #[arg(long, value_name = "SECS")]
    pub timeout: Option<f64>,
    /// Extra Devel::Cover options, e.g. `+ignore,^t/` (comma separated, as
    /// after -MDevel::Cover=).
    #[arg(long, value_name = "OPTS")]
    pub cover_options: Option<String>,
}

#[derive(Args, Debug, Clone)]
pub struct TestArgs {
    #[command(flatten)]
    pub run: RunArgs,
    /// Run without coverage.
    #[arg(long)]
    pub no_cover: bool,
    /// Keep any existing database instead of deleting it first.
    #[arg(long)]
    pub keep_db: bool,
    /// Don't load nacre's Devel::Cover accelerator (Devel::Nacre::Accel),
    /// which speeds up each test's end-of-run coverage processing without
    /// changing the database.
    #[arg(long)]
    pub no_accel: bool,
    /// Check in every test process that Devel::Nacre::Accel leaves
    /// Devel::Cover's output unchanged (fork at exit, compare both ways;
    /// slower). Results go to forkcheck.log in the database directory.
    #[arg(long)]
    pub check_accel: bool,
    /// Write per-test results and timings as JSON to FILE.
    #[arg(long, value_name = "FILE")]
    pub results: Option<PathBuf>,
    #[command(flatten)]
    pub report: ReportArgs,
}

#[derive(Args, Debug, Clone)]
pub struct CompareArgs {
    #[command(flatten)]
    pub run: RunArgs,
    /// Directory for databases, logs and the report (created; must not
    /// exist unless --force).
    #[arg(long, default_value = "nacre-compare", value_name = "DIR")]
    pub out: PathBuf,
    /// Replace --out if it exists.
    #[arg(long)]
    pub force: bool,
    /// Steps, in order: plain (suite under Devel::Cover), accel (with
    /// Devel::Nacre::Accel), check (per-process exactness check of the
    /// accelerator), report (`cover` vs nacre on the plain database: speed,
    /// identical cover.json, summary and SonarQube XML).
    #[arg(
        long,
        value_delimiter = ',',
        default_value = "plain,accel,check,report"
    )]
    pub steps: Vec<String>,
    /// The `cover` program to compare with.
    #[arg(long, default_value = "cover")]
    pub cover: String,
    /// Options for both `cover` and `nacre cover` in the report step, in
    /// cover's syntax, e.g. "-select_re ^lib/ -coverage default,-time".
    #[arg(long, allow_hyphen_values = true, value_name = "ARGS")]
    pub cover_args: Option<String>,
}
