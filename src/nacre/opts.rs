use clap::{Args, Parser, Subcommand};

use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(
    name = "nacre", // the package is nacre-perl-cover
    author,
    version,
    args_override_self = true,
    max_term_width = 100,
    after_help = "To start, in a distribution's top directory:\n  \
        nacre test -l                 run t/ with lib/ on @INC, and report\n  \
        nacre report --report html    then see what isn't tested, line by line"
)]
/// Fast reports from Devel::Cover, and a test runner that makes collecting
/// coverage cheaper.
pub struct Opts {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Run tests in parallel under Devel::Cover, then report.
    Test(Box<TestArgs>),
    /// Report on an existing Devel::Cover database, like `cover`.
    ///
    /// Any further databases are merged in, as `cover db1 db2` does.
    Report(ReportCmd),
    /// Merge runs/ into cover.14, as `cover` does before reporting.
    Merge(MergeArgs),
    /// Delete databases and the reports in them, as `cover -delete` does.
    ///
    /// Anything else in the directory is left alone.
    Delete(DeleteArgs),
    /// Measure what nacre saves on your suite, and check its results against
    /// `cover`.
    ///
    /// Runs the suite under Devel::Cover with and without nacre's accelerator,
    /// checks the accelerator in every process, and compares `cover` with
    /// nacre on the result. Writes report.md (no file names; shareable),
    /// report.json and details.txt.
    Compare(CompareArgs),
    /// Report, with the options spelled as `cover` spells them.
    ///
    /// Such as -report text, -select_re ^lib/ and -nosummary. Without -report
    /// it writes `cover`'s HTML pages, as `cover` does. `nacre cover -help`
    /// lists the options, in nacre's spelling.
    #[command(disable_help_flag = true)]
    Cover {
        /// `cover`'s options and databases
        #[arg(
            value_name = "COVER'S OPTIONS",
            trailing_var_arg = true,
            allow_hyphen_values = true
        )]
        args: Vec<String>,
    },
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
    /// Run the distribution's own tests first, as `cover -test` does.
    ///
    /// Deletes the databases, then runs `./Build test` or `make test` under
    /// Devel::Cover. --coverage, --select and --ignore then say what to
    /// collect. `nacre test` is faster. The exit status is that of the tests.
    #[arg(long)]
    pub test: bool,
    /// With --test, add to the databases instead of deleting them.
    #[arg(long)]
    pub keep_db: bool,
    /// Add coverage of C and XS code, with gcov and Devel::Cover's gcov2perl.
    ///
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
    /// Directory the tests ran in, if not this one.
    ///
    /// Relative file names in the database are resolved against it.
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
    /// Reports to produce: html, text, json and others. Repeatable.
    ///
    /// html: what the tests leave out, by file and line, starting at
    /// html/index.html in the output directory
    ///
    /// html-classic: the pages `cover -report html` writes, starting at
    /// coverage.html in the output directory
    ///
    /// text: per-line listing on stdout
    ///
    /// json: cover.json in the output directory
    ///
    /// compilation: a line for each uncovered thing on stdout, worded like
    /// Perl's errors, for an editor to step through
    ///
    /// vim, nvim: coverage.vim or coverage.lua in the output directory, a
    /// script to source that shows coverage as signs beside the code
    ///
    /// sonargeneric: SonarQube generic coverage XML, as
    /// Devel::Cover::Report::SonarGeneric writes it (cover_db/sonar_generic.xml
    /// under the current directory, or in --outputdir if given)
    ///
    /// sonarsummary: SonarQube's coverage measures per file next to
    /// Devel::Cover's total, on stdout
    #[arg(long, value_name = "FORMAT", ignore_case = true,
          hide_possible_values = true,
          value_parser = ["json", "text", "html", "html-classic", "compilation", "vim", "nvim",
                          "sonargeneric", "sonarsummary"])]
    pub report: Vec<String>,
    /// Add columns to the text report: git, for who last changed each line.
    ///
    /// git: the commit, author and date ($DEVEL_COVER_GIT_ANNOTATE holds extra
    /// options for `git blame`).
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
    /// Also write everything read, merged, as a database in DIR.
    ///
    /// The databases read stay as they were. Without DIR, merge it all into
    /// the first database. JSON databases only.
    #[arg(long, value_name = "DIR", num_args = 0..=1, require_equals = true)]
    pub write: Option<Option<PathBuf>>,
    /// Don't print the summary table.
    #[arg(long)]
    pub no_summary: bool,
    /// Don't count covered-but-uncoverable code as an error.
    #[arg(long)]
    pub ignore_covered_err: bool,
    /// Summarise pod coverage even if the database has none.
    ///
    /// It is always summarised if it has: `-coverage -pod` leaves it out.
    #[arg(long)]
    pub pod: bool,
    #[command(flatten)]
    pub html: HtmlArgs,
    /// Width of the summary table (`cover` uses 80 when not on a terminal).
    #[arg(long, default_value_t = 80)]
    pub width: usize,
    /// Print timings, and all the output of tests that failed.
    ///
    /// Also of tests that failed only in a batch.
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
    /// Leave out tests matching PATTERN. Repeatable.
    ///
    /// PATTERN is a glob (`**` for any depth), or `re:REGEX`.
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
    /// Add DIR to @INC. Repeatable.
    #[arg(short = 'I', value_name = "DIR")]
    pub include: Vec<PathBuf>,
    /// Perl interpreter to use.
    #[arg(long, default_value = "perl")]
    pub perl: String,
    /// Run up to N test files one after another in each perl process.
    ///
    /// With nacre's multiplexer, Devel::Nacre::Mux. Per-process costs such as
    /// Devel::Cover's end-of-run work are then paid once per batch. Tests
    /// matching --alone or --serial, and taint-mode tests, still get a process
    /// each.
    #[arg(long, default_value_t = 1, value_name = "N")]
    pub batch: usize,
    /// Tests that need a process of their own. Repeatable.
    ///
    /// PATTERN is as for --skip.
    #[arg(long, value_name = "PATTERN")]
    pub alone: Vec<String>,
    /// Tests that must run with nothing else running. Repeatable.
    ///
    /// They get a process of their own, last, one at a time. PATTERN is as for
    /// --skip.
    #[arg(long, value_name = "PATTERN")]
    pub serial: Vec<String>,
    /// File of `alone PATTERN` and `serial PATTERN` lines (# comments).
    #[arg(long, value_name = "FILE")]
    pub isolation: Option<PathBuf>,
    /// Run each batch with your own command instead of nacre's multiplexer.
    ///
    /// It is run as `sh -c CMD nacre-batch FILE...`. $NACRE_PERL_SWITCHES
    /// (also in $HARNESS_PERL_SWITCHES) holds the perl switches that turn
    /// coverage on.
    ///
    /// For example: --runner 'perl $NACRE_PERL_SWITCHES bin/my-mux "$@"'
    #[arg(long, value_name = "CMD")]
    pub runner: Option<String>,
    /// A Perl module of the suite's to call around each test in a batch.
    ///
    /// Found through -I or -l. nacre's multiplexer calls its class methods
    /// before_test(FILE) and after_test(FILE), to reset what the application
    /// keeps per process (connections, caches, singletons).
    #[arg(long, value_name = "MODULE")]
    pub mux_hook: Option<String>,
    /// In a batch, write a Devel::Cover run for each test, not one for all.
    ///
    /// Each run is the test's own, as with a process per test, so a database
    /// still says which test ran which line. Devel::Cover's end-of-run work is
    /// still paid once per batch. Every run, batched or not, also lists the
    /// files that its test loaded, under `loaded`. Not with --runner.
    #[arg(long)]
    pub per_test_runs: bool,
    /// Don't rerun a test that fails in a batch on its own.
    ///
    /// By default it is, its result is the one that counts, and if it passes
    /// that way it is listed as batch-sensitive (a candidate for --alone).
    #[arg(long)]
    pub no_retry: bool,
    /// Add tests that pass only outside a batch to FILE, for --isolation.
    ///
    /// As `alone` lines. What is in the file stays.
    #[arg(long, value_name = "FILE")]
    pub write_isolation: Option<PathBuf>,
    /// Give each process its own empty TMPDIR.
    #[arg(long)]
    pub tmpdir_per_job: bool,
    /// Stop a test after this many seconds.
    ///
    /// SIGTERM to its process and everything it started, SIGKILL a minute
    /// later. In a batch the clock is per test, and the batch exits through
    /// its END blocks so the tests that finished keep their coverage; the test
    /// that hung, and those that never started, are rerun on their own. With
    /// --runner it is per batch.
    #[arg(long, value_name = "SECS")]
    pub timeout: Option<f64>,
    /// Extra Devel::Cover options, e.g. `+ignore,^t/`.
    ///
    /// Comma separated, as after -MDevel::Cover=.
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
    /// Don't use nacre's accelerator for Devel::Cover.
    ///
    /// Devel::Nacre::Accel speeds up each test's end-of-run coverage
    /// processing without changing the database.
    #[arg(long)]
    pub no_accel: bool,
    /// Check in every test that the accelerator changes nothing. Slower.
    ///
    /// Forks at exit and compares Devel::Cover's output with and without
    /// Devel::Nacre::Accel. Results go to forkcheck.log in the database
    /// directory.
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
    /// Steps to run, in order.
    ///
    /// plain: the suite under Devel::Cover
    ///
    /// accel: with Devel::Nacre::Accel
    ///
    /// check: per-process exactness check of the accelerator
    ///
    /// report: `cover` vs nacre on the plain database: speed, identical
    /// cover.json, summary and SonarQube XML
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

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    /// `--version` prints it, and packaging/test-install.sh checks that.
    #[test]
    fn the_command_is_nacre_whatever_the_package_is_called() {
        assert_eq!(Opts::command().get_name(), "nacre");
    }
}
