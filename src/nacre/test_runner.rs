//! A parallel test runner (think `prove -j`) that runs tests under
//! Devel::Cover so their coverage lands in a nacre-readable database.
//!
//! Tests are grouped into jobs, one perl process each:
//! * one test file per job (the default, like prove);
//! * batches of up to N files run one after another in one process by
//!   Devel::Nacre::Mux (`--batch N`), so that per-process costs, above all
//!   Devel::Cover's end-of-process walk, are paid once per batch;
//! * batches handed to the user's own runner command (`--runner`).
//!
//! Tests matching `--alone` patterns (and taint-mode tests, when batching)
//! always get a process of their own; `--serial` ones also run only when
//! nothing else is running, after everything else. A `testrules.yml` (see
//! [`crate::rules`]) can have tests run one after another.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use crossbeam::channel::unbounded;
use regex::Regex;

use crate::rules::{self, Step};
use crate::{cover, signals};

/// nacre's Perl modules, written to a temporary directory for each run.
pub const PERL_MODULES: &[(&str, &str)] = &[
    (
        "Devel/Nacre/Accel.pm",
        include_str!("../../perl/lib/Devel/Nacre/Accel.pm"),
    ),
    (
        "Devel/Nacre/Mux.pm",
        include_str!("../../perl/lib/Devel/Nacre/Mux.pm"),
    ),
    (
        "Devel/Nacre/ForkCheck.pm",
        include_str!("../../perl/lib/Devel/Nacre/ForkCheck.pm"),
    ),
    (
        "Devel/Nacre/StableOrder.pm",
        include_str!("../../perl/lib/Devel/Nacre/StableOrder.pm"),
    ),
    (
        "Devel/Nacre/Parts.pm",
        include_str!("../../perl/lib/Devel/Nacre/Parts.pm"),
    ),
    (
        "Devel/Nacre/PerTest.pm",
        include_str!("../../perl/lib/Devel/Nacre/PerTest.pm"),
    ),
    (
        "Devel/Nacre/Cover.pm",
        include_str!("../../perl/lib/Devel/Nacre/Cover.pm"),
    ),
    (
        "Devel/Nacre/SonarOut.pm",
        include_str!("../../perl/lib/Devel/Nacre/SonarOut.pm"),
    ),
];

/// A new directory that only this user can use, deleted when dropped. Others
/// may be able to write to the temporary directory, so its name must not be
/// one they could guess and create first.
pub fn private_dir(prefix: &str) -> Result<tempfile::TempDir> {
    use std::os::unix::fs::PermissionsExt;
    tempfile::Builder::new()
        .prefix(prefix)
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .context("creating a temporary directory")
}

/// Write nacre's Perl modules under `dir` (to put on @INC).
pub fn write_perl_lib(dir: &Path) -> Result<()> {
    for (rel, src) in PERL_MODULES {
        let p = dir.join(rel);
        fs::create_dir_all(p.parent().unwrap())
            .with_context(|| format!("creating {}", p.display()))?;
        fs::write(&p, src).with_context(|| format!("writing {}", p.display()))?;
    }
    Ok(())
}

/// A test path pattern: a glob (`*` within a path segment, `**` across
/// segments, `?`), or a regex after `re:`.
#[derive(Debug, Clone)]
pub struct Pattern {
    pub text: String,
    re: Regex,
}

impl Pattern {
    pub fn new(text: &str) -> Result<Self> {
        let re = match text.strip_prefix("re:") {
            Some(r) => Regex::new(r).with_context(|| format!("bad pattern {text}"))?,
            None => {
                let mut r = String::from("^");
                let mut chars = text.chars().peekable();
                while let Some(c) = chars.next() {
                    match c {
                        '*' if chars.peek() == Some(&'*') => {
                            chars.next();
                            r.push_str(".*");
                        }
                        '*' => r.push_str("[^/]*"),
                        '?' => r.push_str("[^/]"),
                        c => r.push_str(&regex::escape(&c.to_string())),
                    }
                }
                r.push('$');
                Regex::new(&r).with_context(|| format!("bad pattern {text}"))?
            }
        };
        Ok(Pattern {
            text: text.to_string(),
            re,
        })
    }
    pub fn matches(&self, test: &Path) -> bool {
        let s = test.to_string_lossy();
        self.re.is_match(&s) || self.re.is_match(s.trim_start_matches("./"))
    }
}

/// Which tests need a process of their own.
#[derive(Debug, Clone, Default)]
pub struct Isolation {
    /// Own process, still run in parallel with others.
    pub alone: Vec<Pattern>,
    /// Own process, run after everything else with nothing alongside.
    pub serial: Vec<Pattern>,
}

impl Isolation {
    /// Read an isolation file: lines `alone PATTERN` or `serial PATTERN`;
    /// blank lines and `#` comments are ignored.
    pub fn read_file(&mut self, path: &Path) -> Result<()> {
        let text =
            fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (kind, pat) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            let pat = Pattern::new(pat.trim())?;
            match kind {
                "alone" => self.alone.push(pat),
                "serial" => self.serial.push(pat),
                _ => bail!(
                    "{}:{}: expected `alone PATTERN` or `serial PATTERN`",
                    path.display(),
                    n + 1
                ),
            }
        }
        Ok(())
    }
    fn is_serial(&self, t: &Path) -> bool {
        self.serial.iter().any(|p| p.matches(t))
    }
    fn is_alone(&self, t: &Path) -> bool {
        self.alone.iter().any(|p| p.matches(t))
    }
}

#[derive(Debug, Clone)]
pub struct Job {
    pub id: usize,
    pub tests: Vec<PathBuf>,
    /// Run after the parallel phase, alone.
    pub serial: bool,
    /// The jobs that must be over before this one starts.
    pub after: Vec<usize>,
}

/// Group tests into jobs, keeping their order: runs of non-isolated tests
/// become batches of up to `batch`; isolated tests get jobs of their own.
/// With the built-in multiplexer, taint-mode tests (`#!perl -T`) are
/// isolated too, as the switch applies to the whole process.
pub fn plan_jobs(
    tests: &[PathBuf],
    batch: usize,
    jobs_at_once: usize,
    iso: &Isolation,
    dir: &Path,
    builtin_mux: bool,
) -> Vec<Job> {
    let mut jobs: Vec<Job> = Vec::new();
    let push = |jobs: &mut Vec<Job>, tests: Vec<PathBuf>, serial: bool| {
        let id = jobs.len();
        jobs.push(Job {
            id,
            tests,
            serial,
            after: Vec::new(),
        });
    };
    let mut batchable: Vec<&PathBuf> = Vec::new();
    for t in tests {
        let serial = iso.is_serial(t);
        let tainted = builtin_mux
            && batch > 1
            && shebang_switches(&dir.join(t))
                .iter()
                .any(|s| s.contains('T') || s.contains('t'));
        if serial || iso.is_alone(t) || tainted {
            push(&mut jobs, vec![t.clone()], serial);
        } else {
            batchable.push(t);
        }
    }
    let size = effective_batch(batchable.len(), batch, jobs_at_once);
    for chunk in batchable.chunks(size) {
        push(
            &mut jobs,
            chunk.iter().map(|t| (*t).clone()).collect(),
            false,
        );
    }
    jobs.sort_by_key(|j| j.serial);
    for (i, j) in jobs.iter_mut().enumerate() {
        j.id = i;
    }
    jobs
}

/// [`plan_jobs`] in the order of a rules file. Tests that can run at the same
/// time are batched as ever; one that has its place in a sequence gets a job
/// of its own, as the file says that it minds the others. `--serial` tests
/// still run last.
fn plan_by_rules(opts: &TestOptions, rules: &Step) -> Vec<Job> {
    let plan = |tests: &[PathBuf]| {
        plan_jobs(
            tests,
            opts.batch,
            opts.jobs,
            &opts.isolation,
            &opts.dir,
            opts.runner.is_none(),
        )
    };
    let mut jobs = Vec::new();
    add_step(opts, rules, &[], &plan, &mut jobs);
    let serial = opts.tests.iter().filter(|t| opts.isolation.is_serial(t));
    add_jobs(plan(&serial.cloned().collect::<Vec<_>>()), &[], &mut jobs);
    jobs
}

/// Add jobs that wait for those in `after`, and return their ids.
fn add_jobs(new: Vec<Job>, after: &[usize], jobs: &mut Vec<Job>) -> Vec<usize> {
    let first = jobs.len();
    jobs.extend(new.into_iter().enumerate().map(|(i, j)| Job {
        id: first + i,
        after: after.to_vec(),
        ..j
    }));
    (first..jobs.len()).collect()
}

/// Add the jobs of a step that waits for those in `after`, and return the
/// one to wait for to have the step over (`after` if it has no tests).
fn add_step(
    opts: &TestOptions,
    step: &Step,
    after: &[usize],
    plan: &impl Fn(&[PathBuf]) -> Vec<Job>,
    jobs: &mut Vec<Job>,
) -> Vec<usize> {
    let wanted = |i: usize| Some(&opts.tests[i]).filter(|t| !opts.isolation.is_serial(t));
    let lists = match step {
        Step::Test(i) => {
            return match wanted(*i) {
                Some(t) => add_jobs(plan(std::slice::from_ref(t)), after, jobs),
                None => after.to_vec(),
            }
        }
        Step::Par(lists) => lists,
    };
    let mut last = Vec::new();
    let mut together = Vec::new();
    for list in lists {
        if let [Step::Test(i)] = list[..] {
            together.extend(wanted(i).cloned());
            continue;
        }
        let end = list.iter().fold(after.to_vec(), |after, step| {
            add_step(opts, step, &after, plan, jobs)
        });
        if end != after {
            last.extend(end);
        }
    }
    last.extend(add_jobs(plan(&together), after, jobs));
    match last.len() {
        0 => after.to_vec(),
        1 => last,
        _ => {
            // without tests: something to wait for in place of them all
            let all = Job {
                id: 0,
                tests: Vec::new(),
                serial: false,
                after: Vec::new(),
            };
            add_jobs(vec![all], &last, jobs)
        }
    }
}

/// The batch size actually used: `batch`, made smaller when there would
/// otherwise be fewer than two batches per process slot (small suites), so
/// that all `jobs` processes have work. Smaller batches only isolate more.
pub fn effective_batch(batchable: usize, batch: usize, jobs: usize) -> usize {
    let per_two_slots = batchable.div_ceil(2 * jobs.max(1)).max(1);
    batch.max(1).min(per_two_slots)
}

/// Fork-check an add-on in every test process (Devel::Nacre::ForkCheck)
/// instead of simply loading it.
#[derive(Debug, Clone)]
pub struct CheckOptions {
    pub addon: String,
    pub log: PathBuf,
}

pub const ACCEL_OFF: &str = "nothing to check, for the accelerator \
    (Devel::Nacre::Accel) is off with this perl's B::Deparse";

/// What the processes of a check wrote to its log.
#[derive(Debug, Default)]
pub struct CheckLog {
    pub same: usize,
    pub different: Vec<String>,
    /// processes in which the add-on did nothing, so there was no comparing
    pub inactive: usize,
}

impl CheckLog {
    pub fn read(path: &Path) -> CheckLog {
        let mut c = CheckLog::default();
        for l in fs::read_to_string(path).unwrap_or_default().lines() {
            match l.split(' ').next() {
                Some("same") => c.same += 1,
                Some("DIFFERENT") => c.different.push(l.into()),
                Some("inactive") => c.inactive += 1,
                _ => {}
            }
        }
        c
    }

    pub fn checked(&self) -> usize {
        self.same + self.different.len()
    }

    /// The accelerator is off here, which is all there is to say.
    pub fn off(&self) -> bool {
        self.checked() == 0 && self.inactive > 0
    }
}

#[derive(Debug, Clone)]
pub struct TestOptions {
    pub tests: Vec<PathBuf>,
    pub jobs: usize,
    pub perl: OsString,
    /// Extra switches for every test perl (e.g. `-Ilib`).
    pub switches: Vec<String>,
    /// Collect coverage into this database (None = plain test run).
    pub cover_db: Option<PathBuf>,
    /// Extra Devel::Cover options, appended to `-MDevel::Cover=...`.
    pub cover_options: Vec<String>,
    /// Directory holding nacre's Perl modules (see [`write_perl_lib`]).
    pub nacre_lib: Option<PathBuf>,
    /// Load Devel::Nacre::Accel with Devel::Cover.
    pub accel: bool,
    pub check: Option<CheckOptions>,
    /// Test files per process (1 = one each).
    pub batch: usize,
    pub isolation: Isolation,
    /// Run batches with this shell command (`sh -c CMD nacre-batch FILES`)
    /// instead of Devel::Nacre::Mux.
    pub runner: Option<String>,
    /// Give each job its own empty TMPDIR.
    pub tmpdir_per_job: bool,
    /// Kill a job (and everything it started) after this long.
    pub timeout: Option<Duration>,
    /// Module for Devel::Nacre::Mux's before_test/after_test calls.
    pub mux_hook: Option<String>,
    /// Write a run for each test of a batch, and in every run the files that
    /// its test loaded (Devel::Nacre::PerTest).
    pub per_test: bool,
    /// Rerun each test that fails in a batch, or skips itself after another
    /// test, in a process of its own, and take that result (see
    /// [`TestResult::batch_failed`]).
    pub retry_alone: bool,
    /// Directory the tests run in.
    pub dir: PathBuf,
    /// Where processes write databases of their own; [`run`] sets it when
    /// they do.
    pub parts_dir: Option<PathBuf>,
}

impl TestOptions {
    /// Does each process write a database of its own, for
    /// [`cover::parts::Parts::fold`] to put together?
    pub fn parts(&self) -> bool {
        self.cover_db.is_some() && self.nacre_lib.is_some()
    }
}

#[derive(Debug, Clone)]
pub struct TestResult {
    pub test: PathBuf,
    pub job: usize,
    pub exit: Option<i32>,
    /// The signal that killed it.
    pub signal: Option<i32>,
    /// Why there is neither, when nacre knows.
    pub no_exit: Option<&'static str>,
    /// It skipped all its tests; the reason it gave, which may be empty.
    pub skipped: Option<String>,
    pub planned: Option<u64>,
    pub passed: u64,
    pub failed: u64,
    pub bailed_out: bool,
    /// What is wrong with its TAP, if something is.
    pub tap_error: Option<String>,
    pub duration: Duration,
    pub output: String,
    /// A whole batch run by a custom runner: only its exit status counts.
    pub opaque: bool,
    pub timed_out: bool,
    /// It failed in a batch; this is the result of running it again on
    /// its own.
    pub batch_failed: bool,
    /// Its batch ended before it started.
    pub not_run: bool,
    /// Its process ended after it, with tests of the batch still to run,
    /// because it left something the next one can't have: what that is.
    pub ended_batch: Option<String>,
    /// With `batch_failed`: its output in the batch.
    pub batch_output: String,
    /// Which process it ran in: a number of nacre's own.
    process: usize,
}

impl TestResult {
    /// Its output without what passed, for somebody who wants to know what
    /// failed: at most `max` lines, the last ones (they say how it ended).
    pub fn diagnostics(&self, max: usize) -> String {
        let passed = |l: &str| {
            let l = l.trim_start();
            l.starts_with("1..")
                || l.strip_prefix("ok")
                    .is_some_and(|r| r.is_empty() || r.starts_with(' '))
        };
        let lines: Vec<&str> = self.output.lines().filter(|l| !passed(l)).collect();
        let skip = lines.len().saturating_sub(max);
        let mut out = String::new();
        if skip > 0 {
            out = format!("  ({skip} more lines before this; -v shows everything)\n");
        }
        for l in &lines[skip..] {
            out.push_str("  ");
            out.push_str(l);
            out.push('\n');
        }
        out
    }

    fn new(test: PathBuf, job: usize) -> Self {
        TestResult {
            test,
            job,
            exit: None,
            signal: None,
            no_exit: None,
            skipped: None,
            planned: None,
            passed: 0,
            failed: 0,
            bailed_out: false,
            tap_error: None,
            duration: Duration::ZERO,
            output: String::new(),
            opaque: false,
            timed_out: false,
            batch_failed: false,
            not_run: false,
            ended_batch: None,
            batch_output: String::new(),
            process: 0,
        }
    }
    pub fn ok(&self) -> bool {
        if self.opaque {
            return self.exit == Some(0) && !self.timed_out;
        }
        self.exit == Some(0)
            && self.failed == 0
            && !self.bailed_out
            && self.tap_error.is_none()
            && self.planned.is_some_and(|p| p == self.passed + self.failed)
    }

    /// The result in a few words.
    pub fn verdict(&self) -> String {
        if self.ok() {
            let mut s = match &self.skipped {
                Some(why) if why.is_empty() => "skipped".to_string(),
                Some(why) => format!("skipped: {why}"),
                None => "ok".to_string(),
            };
            if self.batch_failed {
                s += " (failed in a batch, passed on its own)";
            }
            return s;
        }
        let ran = self.passed + self.failed;
        let tests = |n: u64| format!("{n} test{}", if n == 1 { "" } else { "s" });
        let mut why: Vec<String> = Vec::new();
        if self.timed_out {
            why.push("timeout".into());
        } else if let Some(sig) = self.signal {
            why.push(format!("killed by {}", signals::name(sig)));
        } else if self.not_run {
            why.push("not run".into());
        }
        if self.bailed_out {
            why.push("bailed out".into());
        }
        if self.failed > 0 {
            why.push(format!("{} of {} failed", self.failed, tests(ran)));
        }
        why.extend(self.tap_error.clone());
        match self.planned {
            Some(p) if p != ran && why.is_empty() => {
                why.push(format!("planned {}, ran {ran}", tests(p)));
            }
            None if self.exit == Some(0) && !self.opaque && why.is_empty() => {
                why.push(
                    if ran == 0 {
                        "no tests in its output"
                    } else {
                        "no plan"
                    }
                    .into(),
                );
            }
            _ => {}
        }
        // Test::More exits with the number of failures
        let told = |e: i32| e == 0 || self.failed > 0 && e as u64 == self.failed;
        match self.exit {
            Some(e) if why.is_empty() || !told(e) && self.failed > 0 => {
                why.push(format!("exit status {e}"));
            }
            None if why.is_empty() => why.push(self.no_exit.unwrap_or("no exit status").into()),
            _ => {}
        }
        format!("FAILED ({})", why.join(", "))
    }
}

/// Resource use of everything a run started.
#[derive(Debug, Clone, Default)]
pub struct RunStats {
    pub wall: Duration,
    /// Tests that failed in a batch and were run again on their own.
    pub retried: usize,
    /// CPU seconds of all child processes (and their waited-for children).
    pub user: f64,
    pub sys: f64,
    /// Largest peak RSS of any one child process, in bytes.
    pub max_rss: u64,
    pub processes: usize,
    pub jobs: usize,
}

impl RunStats {
    pub fn cpu(&self) -> f64 {
        self.user + self.sys
    }
}

/// CPU time and peak memory of one finished process (and the processes it
/// waited for), from wait4.
#[derive(Debug, Clone, Copy, Default)]
pub struct Usage {
    pub user: f64,
    pub sys: f64,
    pub max_rss: u64,
}

impl Usage {
    fn from_rusage(ru: &libc::rusage) -> Self {
        let secs = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
        // ru_maxrss is bytes on macOS, kilobytes on Linux.
        let max_rss = if cfg!(target_os = "macos") {
            ru.ru_maxrss as u64
        } else {
            ru.ru_maxrss as u64 * 1024
        };
        Usage {
            user: secs(ru.ru_utime),
            sys: secs(ru.ru_stime),
            max_rss,
        }
    }
    fn add(&mut self, u: Usage) {
        self.user += u.user;
        self.sys += u.sys;
        self.max_rss = self.max_rss.max(u.max_rss);
    }
    pub fn cpu(&self) -> f64 {
        self.user + self.sys
    }
}

/// Expand directories to the `*.t` files below them (sorted), like
/// `prove -r`.
pub fn discover(paths: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for p in paths {
        if p.is_dir() {
            let mut found = Vec::new();
            walk(p, &mut found)?;
            found.sort();
            out.extend(found);
        } else {
            out.push(p.clone());
        }
    }
    Ok(out)
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for e in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let p = e?.path();
        if p.is_dir() {
            walk(&p, out)?;
        } else if p.extension().is_some_and(|x| x == "t") {
            out.push(p);
        }
    }
    Ok(())
}

/// Switches on a test's `#!` line that must be repeated on the command
/// line (taint mode) or that prove honours (warnings).
fn shebang_switches(test: &Path) -> Vec<String> {
    let Ok(f) = fs::File::open(test) else {
        return Vec::new();
    };
    let mut line = String::new();
    if BufReader::new(f).read_line(&mut line).is_err()
        || !line.starts_with("#!")
        || !line.contains("perl")
    {
        return Vec::new();
    }
    line.split_whitespace()
        .skip(1)
        .filter(|w| w.starts_with('-'))
        .filter(|w| matches!(&w[1..2.min(w.len())], "T" | "t" | "w"))
        .map(|w| w.to_string())
        .collect()
}

/// Perl ignores $PERL5LIB and $PERL5OPT in taint mode; like prove, put what
/// they say on the command line.
fn taint_switches(switches: &[String]) -> Vec<String> {
    let taint = |s: &String| {
        s.strip_prefix('-')
            .is_some_and(|s| s.trim_start_matches(['w', 'W']).starts_with(['T', 't']))
    };
    if !switches.iter().any(taint) {
        return Vec::new();
    }
    let var = |k| std::env::var(k).unwrap_or_default();
    let mut v: Vec<String> = var("PERL5LIB")
        .split(':')
        .filter(|d| !d.is_empty())
        .map(|d| format!("-I{d}"))
        .collect();
    v.extend(var("PERL5OPT").split_whitespace().map(String::from));
    v
}

/// What sets up coverage (and nacre's add-ons) in a test perl.
struct Coverage {
    /// where the add-ons are
    lib: Option<PathBuf>,
    module: String,
    options: String,
}

impl Coverage {
    fn new(opts: &TestOptions) -> Option<Self> {
        let db = opts.cover_db.as_ref()?;
        let mut addons = String::new();
        if let Some(c) = &opts.check {
            addons += &format!("+Devel::Nacre::ForkCheck={}", c.addon);
        } else if opts.accel {
            addons += "+Devel::Nacre::Accel";
        }
        if opts.per_test && opts.runner.is_none() {
            addons += "+Devel::Nacre::PerTest";
        }
        if opts.parts() {
            // last: it goes around the others
            addons += "+Devel::Nacre::Parts";
        }
        let lib = opts.nacre_lib.clone().filter(|_| !addons.is_empty());
        let mut options = format!("-db,{},-silent,1", db.display());
        for o in &opts.cover_options {
            options.push(',');
            options.push_str(o);
        }
        Some(Coverage {
            module: match lib {
                Some(_) => format!("Devel::Nacre::Cover=Devel::Cover{addons}"),
                None => "Devel::Cover".into(),
            },
            lib,
            options,
        })
    }

    /// As switches, all in one -M: see Devel::Nacre::Cover.
    fn switches(&self) -> Vec<String> {
        let mut v = Vec::new();
        v.extend(self.lib.iter().map(|l| format!("-I{}", l.display())));
        let sep = if self.lib.is_some() { ',' } else { '=' };
        v.push(format!("-M{}{sep}{}", self.module, self.options));
        v
    }
}

/// Set up `cmd` to give the perls it starts these switches, `own` and
/// those of `cover`: a --runner, and the perls that a test starts, as
/// `cover -test` does. They get them in one variable, which they split at
/// blanks, as `prove` does. Paths can have blanks in them too, so what does
/// goes by way of the environment. Returns directories to put on $PERL5LIB.
fn export_switches(cmd: &mut Command, own: &[String], cover: Option<&Coverage>) -> Vec<String> {
    let blank = |s: &str| s.contains(char::is_whitespace);
    let mut switches: Vec<String> = own.to_vec();
    if let Some(c) = cover {
        if blank(&c.options) {
            switches.extend(c.lib.iter().map(|l| format!("-I{}", l.display())));
            switches.push(format!("-M{}", c.module));
            let mut options = c.options.clone();
            if let Ok(own) = std::env::var("DEVEL_COVER_OPTIONS") {
                options = format!("{options},{own}");
            }
            cmd.env("DEVEL_COVER_OPTIONS", options);
        } else {
            switches.extend(c.switches());
        }
    }
    let (mut dirs, switches): (Vec<String>, Vec<String>) = switches
        .into_iter()
        .partition(|s| s.starts_with("-I") && blank(s));
    cmd.env("NACRE_PERL_SWITCHES", switches.join(" "));
    cmd.env("HARNESS_PERL_SWITCHES", switches.join(" "));
    // nacre's modules in any case: `prove` ignores a -I in the variable
    let lib = cover.and_then(|c| c.lib.as_ref());
    dirs.extend(lib.map(|l| format!("-I{}", l.display())));
    dirs.dedup();
    dirs.iter().map(|d| d[2..].to_string()).collect()
}

/// `perl` by its full path, as `prove` starts it. Started by a bare name, a
/// perl without /proc (on macOS, say) has just that in $^X, and a test that
/// makes a path of it (`File::Spec->rel2abs($^X)`) finds no perl there.
pub fn find_perl(perl: &str, path: Option<&OsStr>) -> OsString {
    use std::os::unix::fs::PermissionsExt;
    let runs = |p: &PathBuf| {
        p.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    if perl.contains('/') {
        return perl.into();
    }
    std::env::split_paths(path.unwrap_or_default())
        .map(|dir| dir.join(perl))
        .find(runs)
        // one in a relative directory would be another file from opts.dir
        .filter(|p| p.is_absolute())
        .map_or_else(|| perl.into(), PathBuf::into_os_string)
}

/// Before anything is deleted or run: is there a perl, and has it got what
/// collecting coverage takes? If not, one message is better than the same one
/// from every test. `tip` is added when something isn't installed.
pub fn preflight(opts: &TestOptions, tip: &str) -> Result<()> {
    if opts.runner.is_some() {
        return Ok(()); // which perl is its business
    }
    const LOAD: &str = r#"
        for my $m (qw( Devel/Cover/DB.pm JSON/MaybeXS.pm )) {
            next if eval { require $m };
            print $@ =~ /^Can't locate \Q$m\E / ? "missing $m\n" : "broken $m $@";
            last;
        }"#;
    let perl = opts.perl.to_string_lossy();
    let out = Command::new(&opts.perl)
        .args(&opts.switches)
        .arg("-e")
        .arg(if opts.cover_db.is_some() { LOAD } else { "1" })
        .env("DEVEL_COVER_DB_FORMAT", "JSON")
        .current_dir(&opts.dir)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .with_context(|| format!("can't run the perl {perl:?}"))?;
    let out = String::from_utf8_lossy(&out.stdout);
    let module = |m: &str| match m {
        "Devel/Cover/DB.pm" => "Devel::Cover",
        _ => "JSON::MaybeXS",
    };
    if let Some(m) = out.lines().find_map(|l| l.strip_prefix("missing ")) {
        bail!(
            "{perl} can't find {}, which collecting coverage needs. Install it for that perl, \
             for example with `cpanm Devel::Cover JSON::MaybeXS`{tip}",
            module(m)
        );
    }
    if let Some(at) = out.find("broken ") {
        let (m, why) = out[at + 7..].split_once(' ').unwrap_or_default();
        bail!("{perl} can't load {}: {}", module(m), why.trim_end());
    }
    Ok(())
}

fn token() -> String {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    format!("{:x}{:x}", std::process::id(), t.as_nanos() & 0xffff_ffff)
}

fn job_command(opts: &TestOptions, job: &Job, mux_token: &str) -> Result<Command> {
    let cover = Coverage::new(opts);
    let cover_switches = cover.as_ref().map(Coverage::switches).unwrap_or_default();
    // directories for $PERL5LIB, besides those in opts.switches
    let mut dirs = Vec::new();
    let mut cmd;
    if let Some(runner) = &opts.runner {
        cmd = Command::new("sh");
        cmd.arg("-c")
            .arg(runner)
            .arg("nacre-batch")
            .args(&job.tests);
        dirs = export_switches(&mut cmd, &opts.switches, cover.as_ref());
        cmd.env("NACRE_PERL", &opts.perl);
    } else if job.tests.len() == 1 {
        cmd = Command::new(&opts.perl);
        let mut sw = shebang_switches(&opts.dir.join(&job.tests[0]));
        sw.extend(opts.switches.iter().cloned());
        cmd.args(&sw);
        cmd.args(taint_switches(&sw));
        cmd.args(&cover_switches);
        cmd.arg(&job.tests[0]);
    } else {
        let Some(lib) = &opts.nacre_lib else {
            bail!("batching needs nacre's Perl modules");
        };
        cmd = Command::new(&opts.perl);
        cmd.args(&opts.switches);
        cmd.args(&cover_switches);
        cmd.arg(format!("-I{}", lib.display()));
        cmd.arg("-MDevel::Nacre::Mux");
        cmd.arg("-e").arg("Devel::Nacre::Mux::main()");
        cmd.args(&job.tests);
        cmd.env("NACRE_MUX_TOKEN", mux_token);
        if let Some(h) = &opts.mux_hook {
            cmd.env("NACRE_MUX_HOOK", h);
        }
    }
    if opts.runner.is_none() && cover.is_some() {
        dirs = export_switches(&mut cmd, &[], cover.as_ref());
    }
    cmd.current_dir(&opts.dir);
    if opts.cover_db.is_some() {
        // nacre reads the JSON format only.
        cmd.env("DEVEL_COVER_DB_FORMAT", "JSON");
    }
    if let Some(c) = &opts.check {
        cmd.env("NACRE_FORKCHECK_LOG", &c.log);
    }
    // As prove does: perls that a test starts find the modules too
    let mut lib: Vec<OsString> = opts
        .switches
        .iter()
        .filter_map(|s| s.strip_prefix("-I"))
        .map(OsString::from)
        .collect();
    for d in dirs.into_iter().map(OsString::from) {
        if !lib.contains(&d) {
            lib.push(d);
        }
    }
    if !lib.is_empty() {
        lib.extend(std::env::var_os("PERL5LIB").filter(|l| !l.is_empty()));
        cmd.env("PERL5LIB", lib.join(std::ffi::OsStr::new(":")));
    }
    cmd.env("HARNESS_ACTIVE", "1");
    cmd.env("HARNESS_VERSION", "nacre");
    if std::env::var_os("PERL_USE_UNSAFE_INC").is_none() {
        // as prove does: '.' at the end of @INC
        cmd.env("PERL_USE_UNSAFE_INC", "1");
    }
    if let Some(d) = &opts.parts_dir {
        cmd.env("NACRE_PARTS", d);
    }
    cmd.env("NACRE_JOB", job.id.to_string());
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    // own process group, so a timeout can take down everything it started
    cmd.process_group(0);
    // From a terminal that makes it a background job, which is stopped when
    // it changes the terminal's settings or reads from it, and nobody would
    // continue it. Ignored, the first just works and the second is an error.
    // SAFETY: signal() is async-signal-safe.
    unsafe {
        cmd.pre_exec(|| {
            libc::signal(libc::SIGTTOU, libc::SIG_IGN);
            libc::signal(libc::SIGTTIN, libc::SIG_IGN);
            Ok(())
        });
    }
    Ok(cmd)
}

/// A finished process: exit code (None if killed by a signal), output,
/// resource use.
pub struct Finished {
    pub exit: Option<i32>,
    /// the signal that killed it
    pub signal: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub timed_out: bool,
    pub usage: Usage,
    pub wall: Duration,
}

impl Finished {
    /// How it ended, to follow "the process".
    fn ending(&self) -> String {
        match (self.exit, self.signal) {
            (Some(code), _) => format!("exited with status {code}"),
            (None, Some(sig)) => format!("was killed by {}", signals::name(sig)),
            (None, None) => "ended".into(),
        }
    }
}

/// Spawn `cmd` (its stdout/stderr should be piped) and wait for it,
/// collecting output and its resource use. With a timeout, the process
/// group is killed when it runs out (`cmd` should be in a group of its own).
pub fn spawn_wait(cmd: &mut Command, timeout: Option<Duration>) -> std::io::Result<Finished> {
    let child = cmd.spawn()?;
    Ok(run_child(child, timeout, None))
}

/// After a timeout's SIGTERM, how long the process gets to finish (a
/// batch under Devel::Cover writes its coverage on the way out) before
/// SIGKILL.
const TERM_GRACE: Duration = Duration::from_secs(60);
/// The same after Ctrl-C.
const INTERRUPT_GRACE: Duration = Duration::from_secs(5);
/// How long processes a test leaves behind may hold its output open after
/// it exits.
const LINGER: Duration = Duration::from_secs(30);

/// Collects a pipe's output on a thread of its own. The thread ends when the
/// last process holding the pipe closes it; nobody has to wait for that.
struct Reader {
    buf: Arc<Mutex<Vec<u8>>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Reader {
    /// `on_line` is given each complete line as it comes.
    fn new(
        pipe: Option<impl Read + Send + 'static>,
        on_line: impl Fn(&[u8]) + Send + 'static,
    ) -> Self {
        let buf = Arc::new(Mutex::new(Vec::new()));
        let thread = pipe.map(|mut pipe| {
            let buf = Arc::clone(&buf);
            thread::spawn(move || {
                let mut line = Vec::new();
                let mut chunk = [0; 16 * 1024];
                loop {
                    let new = match pipe.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(n) => &chunk[..n],
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    };
                    for part in new.split_inclusive(|b| *b == b'\n') {
                        line.extend_from_slice(part);
                        if part.ends_with(b"\n") {
                            on_line(&line);
                            line.clear();
                        }
                    }
                    buf.lock().unwrap().extend_from_slice(new);
                }
            })
        });
        Reader { buf, thread }
    }
    fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(|t| t.is_finished())
    }
    fn take(&self) -> Vec<u8> {
        std::mem::take(&mut self.buf.lock().unwrap())
    }
}

/// Wait for `child`, collecting its output. With a timeout, it is
/// terminated (SIGTERM to its process group, then SIGKILL after
/// TERM_GRACE) when it runs out; when `progress` is given, the clock
/// restarts at each stdout line starting with it (a batch's per-test
/// markers), so the timeout is per test. A signal that tells nacre to stop
/// is passed on, with SIGKILL after INTERRUPT_GRACE.
fn run_child(mut child: Child, timeout: Option<Duration>, progress: Option<String>) -> Finished {
    use std::sync::atomic::AtomicU64;
    let start = Instant::now();
    let last = Arc::new(AtomicU64::new(0)); // ms after start
    let out = Reader::new(child.stdout.take(), {
        let last = Arc::clone(&last);
        move |line: &[u8]| {
            if progress
                .as_ref()
                .is_some_and(|p| line.starts_with(p.as_bytes()))
            {
                last.store(start.elapsed().as_millis() as u64, Ordering::Relaxed);
            }
        }
    });
    let err = Reader::new(child.stderr.take(), |_| ());
    let pgid = child.id() as i32;
    let signal_group = |sig: i32| {
        // SAFETY: signalling our own child's process group.
        unsafe { libc::kill(-pgid, sig) };
    };
    let mut timed_out = false;
    // wait4 rather than Child::wait, for the process's own resource use
    let wait = |flags: i32| -> Option<(i32, Usage)> {
        let mut status = 0;
        // SAFETY: plain out-parameters.
        let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
        let r = unsafe { libc::wait4(pgid, &mut status, flags, &mut ru) };
        (r == pgid).then(|| (status, Usage::from_rusage(&ru)))
    };
    // when it was told to stop, and how long it gets
    let mut stopping: Option<(Instant, Duration)> = None;
    let (status, usage) = loop {
        if let Some(x) = wait(libc::WNOHANG) {
            break x;
        }
        match stopping {
            None => {
                let since = Duration::from_millis(last.load(Ordering::Relaxed));
                if let Some(sig) = signals::caught() {
                    // SIGPIPE is about nacre's output, not theirs
                    signal_group(if sig == libc::SIGPIPE {
                        libc::SIGTERM
                    } else {
                        sig
                    });
                    stopping = Some((Instant::now(), INTERRUPT_GRACE));
                } else if timeout.is_some_and(|t| start.elapsed().saturating_sub(since) > t) {
                    timed_out = true;
                    signal_group(libc::SIGTERM);
                    stopping = Some((Instant::now(), TERM_GRACE));
                }
            }
            Some((at, grace)) => {
                let grace = match signals::caught() {
                    Some(_) if signals::insisted() => Duration::ZERO,
                    Some(_) => grace.min(INTERRUPT_GRACE),
                    None => grace,
                };
                if at.elapsed() > grace {
                    signal_group(libc::SIGKILL);
                    // status SIGKILL: reported as killed by a signal if wait4 fails
                    break wait(0).unwrap_or((libc::SIGKILL, Usage::default()));
                }
            }
        }
        thread::sleep(Duration::from_millis(5));
    };
    let wall = start.elapsed();
    let exit = libc::WIFEXITED(status).then(|| libc::WEXITSTATUS(status));
    let signal = libc::WIFSIGNALED(status).then(|| libc::WTERMSIG(status));
    // Processes the test left behind may still hold the pipes open.
    let linger = Instant::now() + timeout.map_or(LINGER, |t| t.min(LINGER));
    let finished = |until: Instant| {
        while !(out.is_finished() && err.is_finished()) {
            if Instant::now() >= until || signals::caught().is_some() {
                return false;
            }
            thread::sleep(Duration::from_millis(10));
        }
        true
    };
    if !finished(linger) {
        signal_group(libc::SIGKILL);
        // A process that left the group (a daemon) is still there, and may
        // keep the pipes open for good: take what has come.
        finished(Instant::now() + Duration::from_millis(500));
    }
    drop(child); // already reaped by wait4
    Finished {
        exit,
        signal,
        stdout: out.take(),
        stderr: err.take(),
        timed_out,
        usage,
        wall,
    }
}

/// How far a batch's process got.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Reached {
    /// All of it, or a test ran out of time.
    End,
    /// It ended after this test, on purpose: see Devel::Nacre::Mux's "last".
    Last(usize),
    /// It died during this test, and took the coverage of all of them along.
    Died(usize),
}

/// Split a Devel::Nacre::Mux batch's output into per-test results.
fn split_mux_output(
    job: &Job,
    token: &str,
    stdout: &str,
    f: &Finished,
    wall: Duration,
) -> (Vec<TestResult>, Reached) {
    let last = format!("# nacre-mux {token} last ");
    let terminated = format!("# nacre-mux {token} terminated");
    let mut last_at: Option<usize> = None;
    let mut was_terminated = false;
    let mut other_exit = false;
    let begin = format!("# nacre-mux {token} begin ");
    let end = format!("# nacre-mux {token} end ");
    let mut results: Vec<TestResult> = job
        .tests
        .iter()
        .map(|t| TestResult::new(t.clone(), job.id))
        .collect();
    let mut seen_end = vec![false; results.len()];
    let mut seen_begin = vec![false; results.len()];
    let mut current: Option<usize> = None;
    let mut preamble = String::new();
    let mut at_end = String::new(); // what the process printed after its last test
    for line in stdout.split_inclusive('\n') {
        let l = line.trim_end_matches(['\n', '\r']);
        if let Some(rest) = l.strip_prefix(&begin) {
            current = rest
                .trim()
                .parse()
                .ok()
                .filter(|&i: &usize| i < results.len());
            if let Some(i) = current {
                seen_begin[i] = true;
            }
            continue;
        }
        if let Some(rest) = l.strip_prefix(&end) {
            let mut it = rest.split_whitespace();
            let i: Option<usize> = it.next().and_then(|x| x.parse().ok());
            if let Some(i) = i.filter(|&i| i < results.len()) {
                results[i].exit = it.next().and_then(|x| x.parse().ok());
                results[i].duration = it
                    .next()
                    .and_then(|x| x.parse::<f64>().ok())
                    .map(Duration::from_secs_f64)
                    .unwrap_or_default();
                seen_end[i] = true;
            }
            current = None;
            at_end.clear();
            continue;
        }
        if let Some(rest) = l.strip_prefix(&last) {
            // what comes now is still its output
            let (i, why) = rest.split_once(' ').unwrap_or((rest, ""));
            last_at = i.parse().ok().filter(|&i: &usize| i < results.len());
            at_end.clear();
            if let Some(i) = last_at {
                // it had ended already: the next one can't run in this process
                let ended = seen_end[i].then_some(results[i].exit).flatten();
                other_exit = ended.is_some() && ended != f.exit;
                results[i].exit = f.exit;
                results[i].signal = f.signal;
                seen_end[i] = true;
                if i + 1 < results.len() {
                    results[i].ended_batch = Some(why.to_string());
                }
            }
            continue;
        }
        was_terminated |= l == terminated;
        at_end.push_str(line);
        match current {
            Some(i) => results[i].output.push_str(line),
            None => preamble.push_str(line),
        }
    }
    for (i, r) in results.iter_mut().enumerate() {
        let out = std::mem::take(&mut r.output);
        parse_tap(&out, r);
        r.output = out;
        if !seen_begin[i] {
            r.exit = None;
            r.not_run = true;
            r.output.push_str(&format!(
                "\n# nacre: not run: the batch process {} before this test started\n",
                if f.timed_out {
                    "was stopped (another test's timeout)".to_string()
                } else {
                    f.ending()
                }
            ));
        } else if !seen_end[i] {
            r.exit = None;
            r.signal = f.signal;
            r.no_exit = Some("it ended its batch's process");
            r.timed_out = f.timed_out;
            r.output.push_str(&if f.timed_out {
                "\n# nacre: timeout: the batch process was stopped during this test\n".to_string()
            } else {
                format!(
                    "\n# nacre: the batch process {} before this test finished\n",
                    f.ending()
                )
            });
        }
    }
    // An END block of some module made the process fail when all its tests had
    // ended, or ran a test of its own that failed (DBIx::Class's test library
    // looks for leaks there). On its own that would have failed one of them;
    // no telling which.
    let ended = match last_at {
        Some(i) => &mut results[..=i],
        None if seen_end.iter().all(|e| *e) => &mut results[..],
        None => &mut [],
    };
    let mut tap = TestResult::new(PathBuf::new(), job.id);
    parse_tap(&at_end, &mut tap);
    let failed = if last_at.is_none() && f.exit != Some(0) || other_exit {
        Some(f.ending())
    } else {
        (tap.failed > 0).then(|| "failed a test".to_string())
    };
    if let Some(how) = failed {
        for r in ended {
            r.exit = f.exit.map(|e| if e == 0 { 1 } else { e });
            r.signal = f.signal;
            r.output.push_str(&format!(
                "\n# nacre: the batch process {how} after all its tests\n"
            ));
        }
    }
    // Terminated, it goes through its END blocks and writes what it has.
    let reached = match (last_at, seen_end.iter().position(|e| !*e)) {
        (Some(i), _) => Reached::Last(i),
        (None, Some(i)) if !(was_terminated && f.exit == Some(143)) => Reached::Died(i),
        _ => Reached::End,
    };
    // Output outside any test (module loading, END blocks, the process's
    // own stderr) goes with the first test that failed, or the first test.
    let extra = format!("{preamble}{}", String::from_utf8_lossy(&f.stderr));
    if !extra.trim().is_empty() {
        let k = results.iter().position(|r| !r.ok()).unwrap_or(0);
        if let Some(r) = results.get_mut(k) {
            r.output
                .push_str("\n# nacre: batch output outside the tests:\n");
            r.output.push_str(&extra);
        }
    }
    if results.iter().all(|r| r.duration.is_zero()) {
        let each = wall / results.len().max(1) as u32;
        for r in &mut results {
            r.duration = each;
        }
    }
    (results, reached)
}

/// A test that was run again, and the process whose result doesn't count.
type Superseded = (usize, PathBuf);

/// What came of a job.
struct JobRun {
    results: Vec<TestResult>,
    usage: Usage,
    processes: usize,
    superseded: Vec<Superseded>,
}

/// Run a job. A batch may take several processes: the tests after one that
/// ended or killed its process go on in another.
fn run_job(opts: &TestOptions, job: &Job) -> JobRun {
    let mut superseded = Vec::new();
    let mut results = Vec::new();
    let mut usage = Usage::default();
    let mut processes = 0;
    // tests to run, and whether they are being run again
    let mut todo = vec![(job.tests.clone(), false)];
    while let Some((tests, again)) = todo.pop() {
        if tests.is_empty() || signals::caught().is_some() {
            continue;
        }
        let part = Job {
            id: job.id,
            tests,
            serial: job.serial,
            after: Vec::new(),
        };
        let (mut rs, u, reached) = run_process(opts, &part);
        usage.add(u);
        processes += 1;
        match reached {
            Reached::End => {}
            Reached::Last(i) => {
                rs.truncate(i + 1);
                todo.push((part.tests[i + 1..].to_vec(), again));
            }
            Reached::Died(i) => {
                todo.push((part.tests[i + 1..].to_vec(), again));
                rs.truncate(i + 1);
                // The tests before it passed or failed, but their coverage
                // is gone.
                if i > 0 && opts.cover_db.is_some() {
                    if opts.retry_alone && !again {
                        superseded.extend(rs.drain(..i).map(|r| (r.process, r.test)));
                        todo.push((part.tests[..i].to_vec(), true));
                    } else if opts.retry_alone {
                        for r in &mut rs[..i] {
                            r.exit = None;
                            r.not_run = true;
                        }
                    } else {
                        eprintln!(
                            "nacre: the coverage of {i} finished tests is lost: {} ended their process",
                            part.tests[i].display()
                        );
                    }
                }
            }
        }
        results.extend(rs);
    }
    JobRun {
        results,
        usage,
        processes,
        superseded,
    }
}

/// Run a job's tests in one process.
fn run_process(opts: &TestOptions, job: &Job) -> (Vec<TestResult>, Usage, Reached) {
    static PROCESSES: AtomicUsize = AtomicUsize::new(1);
    let process = PROCESSES.fetch_add(1, Ordering::Relaxed);
    let (mut results, usage, reached) = run_process_as(opts, job, process);
    for r in &mut results {
        r.process = process;
    }
    (results, usage, reached)
}

fn run_process_as(
    opts: &TestOptions,
    job: &Job,
    process: usize,
) -> (Vec<TestResult>, Usage, Reached) {
    let start = Instant::now();
    let tok = token();
    let tmp = opts
        .tmpdir_per_job
        .then(|| private_dir("nacre-job-"))
        .transpose();
    let failed = |msg: String| -> (Vec<TestResult>, Usage, Reached) {
        let rs = job
            .tests
            .iter()
            .map(|t| {
                let mut r = TestResult::new(t.clone(), job.id);
                r.output = msg.clone();
                r.no_exit = Some("not started");
                r
            })
            .collect();
        (rs, Usage::default(), Reached::End)
    };
    let tmp = match tmp {
        Ok(t) => t,
        Err(e) => return failed(format!("{e:#}")),
    };
    let mut cmd = match job_command(opts, job, &tok) {
        Ok(c) => c,
        Err(e) => return failed(format!("{e:#}")),
    };
    if let Some(d) = &tmp {
        cmd.env("TMPDIR", d.path());
    }
    cmd.env("NACRE_PROCESS", process.to_string());
    let child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let program = cmd.get_program().to_string_lossy();
            return failed(format!("can't run {program}: {e}"));
        }
    };
    let batched = opts.runner.is_none() && job.tests.len() > 1;
    let progress = batched.then(|| format!("# nacre-mux {tok} "));
    let f = run_child(child, opts.timeout, progress);
    let wall = start.elapsed();
    drop(tmp); // and what is in it
    let stdout = String::from_utf8_lossy(&f.stdout).into_owned();
    if opts.runner.is_some() {
        let name = if job.tests.len() == 1 {
            job.tests[0].clone()
        } else {
            PathBuf::from(format!(
                "[batch {}: {} tests from {}]",
                job.id,
                job.tests.len(),
                job.tests[0].display()
            ))
        };
        let mut r = TestResult::new(name, job.id);
        r.opaque = true;
        r.exit = f.exit;
        r.signal = f.signal;
        r.timed_out = f.timed_out;
        r.duration = wall;
        r.output = format!("{stdout}{}", String::from_utf8_lossy(&f.stderr));
        return (vec![r], f.usage, Reached::End);
    }
    if job.tests.len() > 1 {
        let (rs, reached) = split_mux_output(job, &tok, &stdout, &f, wall);
        return (rs, f.usage, reached);
    }
    let mut r = TestResult::new(job.tests[0].clone(), job.id);
    r.exit = f.exit;
    r.signal = f.signal;
    r.timed_out = f.timed_out;
    parse_tap(&stdout, &mut r);
    r.output = format!("{stdout}{}", String::from_utf8_lossy(&f.stderr));
    if f.timed_out {
        r.output.push_str("\n# nacre: killed (timeout)\n");
    }
    r.duration = wall;
    (vec![r], f.usage, Reached::End)
}

/// Just enough TAP to tell pass from fail, by TAP::Parser's rules: a plan
/// that comes twice or in the middle and numbers out of order are failures.
fn parse_tap(stdout: &str, r: &mut TestResult) {
    static TEST: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(not )?ok\b\s*([0-9]+)?\s*(.*)$").unwrap());
    // a `#` that isn't escaped
    static TODO: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^[^\\#]*(?:\\.[^\\#]*)*#\s*TODO\b").unwrap());
    static SKIP: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^1\.\.0+\s*(?:#\s*skip\S*\s*(.*))?$").unwrap());
    let mut plan_after_tests = false;
    let mut wrong = |what: String| {
        r.tap_error.get_or_insert(what);
    };
    for line in stdout.lines() {
        let digits = line
            .strip_prefix("1..")
            .map(|l| &l[..l.len() - l.trim_start_matches(|c: char| c.is_ascii_digit()).len()])
            .filter(|d| !d.is_empty());
        if let Some(n) = digits {
            if r.planned.is_some() {
                wrong("more than one plan".into());
            }
            r.planned = n.parse().ok();
            r.skipped = SKIP.captures(line).map(|c| {
                let why = c.get(1).map_or("", |w| w.as_str());
                why.trim().to_string()
            });
            plan_after_tests = r.passed + r.failed > 0;
        } else if let Some(c) = TEST.captures(line) {
            let count = r.passed + r.failed + 1;
            if let Some(n) = c.get(2).filter(|n| n.as_str().parse() != Ok(count)) {
                wrong(format!(
                    "tests out of sequence: found {} but expected {count}",
                    n.as_str()
                ));
            }
            if plan_after_tests {
                wrong("the plan is neither at the beginning nor at the end".into());
            }
            if c.get(1).is_none() || TODO.is_match(&c[3]) {
                r.passed += 1;
            } else {
                r.failed += 1;
            }
        } else if line.starts_with("Bail out!") {
            r.bailed_out = true;
        }
    }
}

/// Run every job: the parallel ones `jobs` at a time, then the serial ones
/// one by one. `on_result` is called (on the calling thread) as each test
/// finishes, in completion order. When [`signals::caught`] says to stop, the
/// tests running are stopped and no more are started.
pub fn run(
    opts: &TestOptions,
    mut on_result: impl FnMut(&TestResult),
) -> Result<(Vec<TestResult>, RunStats)> {
    let _watch = signals::watch();
    let parts = match &opts.cover_db {
        Some(db) if opts.parts() => {
            fs::create_dir_all(db).with_context(|| format!("creating {}", db.display()))?;
            Some(cover::parts::Parts::new(db)?)
        }
        _ => None,
    };
    let opts = &TestOptions {
        parts_dir: parts.as_ref().map(|p| p.dir().to_path_buf()),
        ..opts.clone()
    };
    let plan = match rules::load(&opts.perl, &opts.dir, &opts.tests)? {
        Some(rules) => plan_by_rules(opts, &rules),
        None => plan_jobs(
            &opts.tests,
            opts.batch,
            opts.jobs,
            &opts.isolation,
            &opts.dir,
            opts.runner.is_none(),
        ),
    };
    let start = Instant::now();
    let mut total = Usage::default();
    let mut processes = 0;
    let mut results = Vec::with_capacity(opts.tests.len());
    // Failures in batches wait for their rerun before being reported. With
    // --runner only whole batches fail, so which test did is unknown (flag
    // false): their tests are rerun for results of their own.
    let mut retry: Vec<(PathBuf, bool)> = Vec::new();
    let mut batch_outputs: HashMap<PathBuf, String> = Default::default();
    let retrying = opts.retry_alone && opts.batch > 1;
    let mut superseded: Vec<Superseded> = Vec::new();
    let mut take = |job: &Job, run: JobRun, results: &mut Vec<TestResult>| {
        superseded.extend(run.superseded);
        for r in run.results {
            // What a test before it left can be why a test skips itself, and
            // a skip is no failure: see what it does on its own.
            if retrying && r.skipped.is_some() && r.ok() && job.tests.first() != Some(&r.test) {
                superseded.push((r.process, r.test.clone()));
                retry.push((r.test, false));
                continue;
            }
            if retrying && job.tests.len() > 1 && !r.ok() {
                if r.opaque {
                    retry.extend(job.tests.iter().map(|t| (t.clone(), false)));
                } else {
                    retry.push((r.test.clone(), !r.not_run));
                    superseded.push((r.process, r.test.clone()));
                    batch_outputs.insert(r.test.clone(), r.output);
                }
                continue;
            }
            on_result(&r);
            results.push(r);
        }
    };
    let (parallel, serial): (Vec<&Job>, Vec<&Job>) = plan.iter().partition(|j| !j.serial);
    processes += run_parallel(opts, &parallel, &mut total, |j, b| take(j, b, &mut results));
    for j in serial {
        if signals::caught().is_some() {
            break;
        }
        let run = run_job(opts, j);
        total.add(run.usage);
        processes += run.processes;
        if signals::caught().is_none() {
            take(j, run, &mut results);
        }
    }
    let retried = retry.len();
    if signals::caught().is_some() {
        superseded.clear(); // nothing took their place
    }
    if !retry.is_empty() && signals::caught().is_none() {
        let known: std::collections::HashSet<PathBuf> = retry
            .iter()
            .filter(|(_, k)| *k)
            .map(|(t, _)| t.clone())
            .collect();
        let again: Vec<Job> = retry
            .into_iter()
            .enumerate()
            .map(|(i, (t, _))| Job {
                id: plan.len() + i,
                tests: vec![t],
                serial: false,
                after: Vec::new(),
            })
            .collect();
        let refs: Vec<&Job> = again.iter().collect();
        processes += run_parallel(opts, &refs, &mut total, |_, run| {
            for mut r in run.results {
                r.batch_failed = known.contains(&r.test);
                if r.batch_failed {
                    r.batch_output = batch_outputs.remove(&r.test).unwrap_or_default();
                }
                on_result(&r);
                results.push(r);
            }
        });
    }
    // after an interruption too: what did run is measured
    if let Some(parts) = parts {
        if !opts.per_test {
            superseded.clear(); // their coverage can't be told from the others'
        }
        for w in parts.fold(&superseded)? {
            eprintln!("nacre: {w}");
        }
    }
    if signals::caught().is_some() {
        bail!("interrupted");
    }
    let stats = RunStats {
        wall: start.elapsed(),
        user: total.user,
        sys: total.sys,
        max_rss: total.max_rss,
        processes,
        jobs: opts.jobs.max(1),
        retried,
    };
    Ok((results, stats))
}

/// Hands out jobs once those that they wait for are over.
struct Queue<'a> {
    jobs: HashMap<usize, &'a Job>,
    /// How many jobs each one still waits for.
    waits: HashMap<usize, usize>,
    /// The jobs that wait for each one.
    next: HashMap<usize, Vec<usize>>,
    /// How many aren't over yet.
    left: usize,
}

impl<'a> Queue<'a> {
    /// The queue, and the jobs that can start at once.
    fn new(jobs: &[&'a Job]) -> (Self, Vec<&'a Job>) {
        let mut q = Queue {
            jobs: jobs.iter().map(|j| (j.id, *j)).collect(),
            waits: jobs.iter().map(|j| (j.id, j.after.len())).collect(),
            next: HashMap::new(),
            left: jobs.len(),
        };
        for j in jobs {
            for a in &j.after {
                q.next.entry(*a).or_default().push(j.id);
            }
        }
        let first = jobs.iter().filter(|j| j.after.is_empty()).copied();
        let first = first.collect();
        (q, first)
    }

    /// The jobs that can start now that this one is over.
    fn over(&mut self, id: usize) -> Vec<&'a Job> {
        let mut ready = Vec::new();
        let mut over = vec![id];
        while let Some(id) = over.pop() {
            self.left -= 1;
            for n in self.next.remove(&id).unwrap_or_default() {
                let waits = self.waits.get_mut(&n).expect("a job of this queue");
                *waits -= 1;
                if *waits > 0 {
                    continue;
                }
                let job = self.jobs[&n];
                if job.tests.is_empty() {
                    over.push(n);
                } else {
                    ready.push(job);
                }
            }
        }
        ready
    }
}

/// Run jobs on up to `opts.jobs` threads, handing each job's results to
/// `done` (on this thread) as it finishes.
fn run_parallel(
    opts: &TestOptions,
    jobs: &[&Job],
    total: &mut Usage,
    mut done: impl FnMut(&Job, JobRun),
) -> usize {
    let mut processes = 0;
    let (mut queue, first) = Queue::new(jobs);
    let (tx_job, rx_job) = unbounded::<&Job>();
    for j in first {
        tx_job.send(j).unwrap();
    }
    // dropped when there is no more to send, which ends the threads
    let mut tx_job = (queue.left > 0).then_some(tx_job);
    let (tx, rx) = unbounded::<(&Job, Option<JobRun>)>();
    thread::scope(|s| {
        for _ in 0..opts.jobs.max(1).min(jobs.len().max(1)) {
            let rx_job = rx_job.clone();
            let tx = tx.clone();
            s.spawn(move || {
                for j in rx_job.iter() {
                    let run = signals::caught().is_none().then(|| run_job(opts, j));
                    if tx.send((j, run)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        for (j, run) in rx.iter() {
            if let Some(run) = run {
                total.add(run.usage);
                processes += run.processes;
                // tests that were stopped have no result
                if signals::caught().is_none() {
                    done(j, run);
                }
            }
            if signals::caught().is_some() {
                tx_job = None;
            }
            for next in queue.over(j.id) {
                if let Some(tx_job) = &tx_job {
                    tx_job.send(next).unwrap();
                }
            }
            if queue.left == 0 {
                tx_job = None;
            }
        }
    });
    processes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn perl_by_its_full_path() {
        let path = |p: &str| find_perl("sh", Some(OsStr::new(p)));
        assert_eq!(path("/nonexistent:/bin:/usr/bin"), "/bin/sh");
        assert_eq!(path("/nonexistent"), "sh");
        assert_eq!(find_perl("sh", None), "sh");
        assert_eq!(find_perl("./sh", Some(OsStr::new("/bin"))), "./sh");
    }

    #[test]
    fn tap_counts() {
        let mut r = TestResult::new("x.t".into(), 0);
        r.exit = Some(0);
        parse_tap(
            "ok 1\nnot ok 2 # TODO later\nok 3 - fine\nokay\n# ok 4\n1..3\n",
            &mut r,
        );
        assert_eq!((r.planned, r.passed, r.failed), (Some(3), 3, 0));
        assert!(r.ok());
    }

    /// Each of these is a failure to `prove`.
    #[test]
    fn tap_that_is_wrong() {
        for tap in [
            "1..2\nok 1\nok 1\n",
            "1..2\nok 1\nok 3\n",
            "1..1\nok 1\n1..1\n",
            "ok 1\n1..2\nok 2\n",
            "1..1\nnot ok 1 - escaped \\# TODO\n",
            "ok 1\n",
        ] {
            let mut r = TestResult::new("x.t".into(), 0);
            r.exit = Some(0);
            parse_tap(tap, &mut r);
            assert!(!r.ok(), "{tap}");
        }
        for tap in [
            "1..0 # SKIP no db\n",
            "ok\nok\n1..2\n",
            "1..1\nnot ok # todo\n",
        ] {
            let mut r = TestResult::new("x.t".into(), 0);
            r.exit = Some(0);
            parse_tap(tap, &mut r);
            assert!(r.ok(), "{tap}");
        }
    }

    #[test]
    fn verdicts() {
        let verdict = |tap: &str, exit: Option<i32>, signal: Option<i32>| {
            let mut r = TestResult::new("x.t".into(), 0);
            (r.exit, r.signal) = (exit, signal);
            parse_tap(tap, &mut r);
            r.verdict()
        };
        for (tap, exit, signal, want) in [
            ("1..1\nok 1\n", Some(0), None, "ok"),
            ("1..0 # SKIP no db\n", Some(0), None, "skipped: no db"),
            ("1..0\n", Some(0), None, "skipped"),
            (
                "1..2\nok 1\nnot ok 2\n",
                Some(1),
                None,
                "FAILED (1 of 2 tests failed)",
            ),
            (
                "not ok 1\n",
                Some(255),
                None,
                "FAILED (1 of 1 test failed, exit status 255)",
            ),
            (
                "1..3\nok 1\n",
                Some(255),
                None,
                "FAILED (planned 3 tests, ran 1)",
            ),
            ("ok 1\n", Some(0), None, "FAILED (no plan)"),
            ("", Some(0), None, "FAILED (no tests in its output)"),
            ("", Some(2), None, "FAILED (exit status 2)"),
            ("1..1\nok 1\n", Some(3), None, "FAILED (exit status 3)"),
            (
                "ok 1\n",
                None,
                Some(libc::SIGSEGV),
                "FAILED (killed by SIGSEGV)",
            ),
            ("Bail out!  no\n", Some(255), None, "FAILED (bailed out)"),
        ] {
            assert_eq!(verdict(tap, exit, signal), want, "{tap:?}");
        }
    }

    fn options() -> TestOptions {
        TestOptions {
            tests: Vec::new(),
            jobs: 1,
            perl: "perl".into(),
            switches: vec!["-I/my dist/lib".into(), "-I/other".into()],
            cover_db: Some("/my dist/cover_db".into()),
            cover_options: Vec::new(),
            nacre_lib: Some("/tmp/nacre-lib".into()),
            accel: true,
            check: None,
            batch: 2,
            isolation: Isolation::default(),
            runner: Some("true".into()),
            tmpdir_per_job: false,
            timeout: None,
            mux_hook: None,
            per_test: false,
            retry_alone: true,
            dir: ".".into(),
            parts_dir: None,
        }
    }

    /// A --runner splits its switches at blanks.
    #[test]
    fn no_blanks_in_a_runners_switches() {
        let opts = options();
        let mut cmd = Command::new("true");
        let dirs = export_switches(&mut cmd, &opts.switches, Coverage::new(&opts).as_ref());
        assert_eq!(dirs, ["/my dist/lib", "/tmp/nacre-lib"]);
        let env = |k: &str| {
            let (_, v) = cmd.get_envs().find(|(n, _)| *n == k).unwrap();
            v.unwrap().to_str().unwrap().to_string()
        };
        assert_eq!(
            env("NACRE_PERL_SWITCHES"),
            "-I/other -I/tmp/nacre-lib \
             -MDevel::Nacre::Cover=Devel::Cover+Devel::Nacre::Accel+Devel::Nacre::Parts"
        );
        assert!(env("DEVEL_COVER_OPTIONS").starts_with("-db,/my dist/cover_db,-silent,1"));
    }

    #[test]
    fn batch_size_shrinks_for_small_suites() {
        // 10,000 tests, 16 processes: as asked
        assert_eq!(effective_batch(10_000, 50, 16), 50);
        // 71 tests, 15 processes: 3 per batch, 24 batches
        assert_eq!(effective_batch(71, 20, 15), 3);
        assert_eq!(effective_batch(5, 20, 16), 1);
        assert_eq!(effective_batch(0, 20, 16), 1);
        assert_eq!(effective_batch(100, 1, 4), 1);
    }

    #[test]
    fn patterns() {
        let p = Pattern::new("t/db/*.t").unwrap();
        assert!(p.matches(Path::new("t/db/a.t")));
        assert!(p.matches(Path::new("./t/db/a.t")));
        assert!(!p.matches(Path::new("t/db/x/a.t")));
        let p = Pattern::new("t/**/slow?.t").unwrap();
        assert!(p.matches(Path::new("t/a/b/slow1.t")));
        assert!(!p.matches(Path::new("t/a/b/slow10.t")));
        let p = Pattern::new("re:^t/(db|net)/").unwrap();
        assert!(p.matches(Path::new("t/net/x.t")));
        assert!(!p.matches(Path::new("t/unit/x.t")));
    }

    #[test]
    fn planning() {
        let tests: Vec<PathBuf> = [
            "t/a.t",
            "t/b.t",
            "t/db/c.t",
            "t/d.t",
            "t/e.t",
            "t/net/f.t",
            "t/g.t",
        ]
        .iter()
        .map(PathBuf::from)
        .collect();
        let iso = Isolation {
            alone: vec![Pattern::new("t/db/*").unwrap()],
            serial: vec![Pattern::new("t/net/*").unwrap()],
        };
        let jobs = plan_jobs(&tests, 2, 1, &iso, Path::new("/nonexistent"), true);
        let shape: Vec<(Vec<&str>, bool)> = jobs
            .iter()
            .map(|j| {
                (
                    j.tests.iter().map(|t| t.to_str().unwrap()).collect(),
                    j.serial,
                )
            })
            .collect();
        assert_eq!(
            shape,
            vec![
                (vec!["t/db/c.t"], false),
                (vec!["t/a.t", "t/b.t"], false),
                (vec!["t/d.t", "t/e.t"], false),
                (vec!["t/g.t"], false),
                (vec!["t/net/f.t"], true),
            ]
        );
    }

    /// Sequences wait, one test a job; what can run together is batched.
    #[test]
    fn planning_by_rules() {
        let opts = TestOptions {
            tests: ["a", "b", "c", "d", "e", "f", "net", "z"]
                .map(PathBuf::from)
                .to_vec(),
            batch: 2,
            isolation: Isolation {
                alone: Vec::new(),
                serial: vec![Pattern::new("net").unwrap()],
            },
            runner: None,
            dir: "/nonexistent".into(),
            ..options()
        };
        let t = Step::Test;
        // seq: [ seq: {b,a,net}, par: [c,d,e,f] ], and z, which no rule names
        let seq = Step::Par(vec![vec![t(1), t(0), t(6)]]);
        let par = Step::Par([2, 3, 4, 5].map(|i| vec![t(i)]).to_vec());
        let rules = Step::Par(vec![vec![Step::Par(vec![vec![seq, par]]), t(7)]]);
        let plan = plan_by_rules(&opts, &rules);
        let shape: Vec<(String, &[usize], bool)> = plan
            .iter()
            .map(|j| {
                let names: Vec<_> = j.tests.iter().map(|t| t.to_str().unwrap()).collect();
                (names.join(" "), &j.after[..], j.serial)
            })
            .collect();
        let want: [(&str, &[usize], bool); 7] = [
            ("b", &[], false),
            ("a", &[0], false),
            ("c d", &[1], false),
            ("e f", &[1], false),
            ("", &[2, 3], false),
            ("z", &[4], false),
            ("net", &[], true),
        ];
        assert_eq!(shape, want.map(|(n, a, s)| (n.to_string(), a, s)));
        assert!(plan.iter().enumerate().all(|(i, j)| j.id == i));

        let jobs: Vec<&Job> = plan.iter().filter(|j| !j.serial).collect();
        let (mut q, first) = Queue::new(&jobs);
        let ids = |jobs: Vec<&Job>| jobs.iter().map(|j| j.id).collect::<Vec<_>>();
        assert_eq!(ids(first), [0]);
        assert_eq!(ids(q.over(0)), [1]);
        assert_eq!(ids(q.over(1)), [2, 3]);
        assert!(q.over(3).is_empty());
        assert_eq!(ids(q.over(2)), [5]);
        assert!(q.over(5).is_empty());
        assert_eq!(q.left, 0);
    }

    #[test]
    fn mux_output_split() {
        let job = Job {
            id: 3,
            tests: vec!["t/a.t".into(), "t/b.t".into(), "t/c.t".into()],
            serial: false,
            after: Vec::new(),
        };
        let out = "loading\n# nacre-mux TOK begin 0\n1..1\nok 1\n# nacre-mux TOK end 0 0 0.5\n\
                   # nacre-mux TOK begin 1\n1..2\nok 1\nnot ok 2\n# nacre-mux TOK end 1 1 0.25\n\
                   # nacre-mux TOK begin 2\n1..1\n";
        let f = Finished {
            exit: Some(255),
            signal: None,
            stdout: Vec::new(),
            stderr: b"boom\n".to_vec(),
            timed_out: false,
            usage: Usage::default(),
            wall: Duration::ZERO,
        };
        let (r, reached) = split_mux_output(&job, "TOK", out, &f, Duration::from_secs(1));
        assert_eq!(reached, Reached::Died(2));
        assert!(r[0].ok());
        assert_eq!(r[0].duration, Duration::from_millis(500));
        assert!(!r[1].ok());
        assert_eq!((r[1].exit, r[1].failed), (Some(1), 1));
        assert!(!r[2].ok());
        assert_eq!(r[2].exit, None);
        // stray output goes with the first failure
        assert!(r[1].output.contains("loading") && r[1].output.contains("boom"));
    }

    #[test]
    fn failures_after_all_tests() {
        let job = Job {
            id: 0,
            tests: vec!["t/a.t".into(), "t/b.t".into(), "t/c.t".into()],
            serial: false,
            after: Vec::new(),
        };
        let one = |i: usize, exit| {
            format!("# nacre-mux T begin {i}\n1..1\nok 1\n# nacre-mux T end {i} {exit} 0.1\n")
        };
        let run = |end: &str, exit| {
            let f = Finished {
                exit: Some(exit),
                signal: None,
                stdout: Vec::new(),
                stderr: Vec::new(),
                timed_out: false,
                usage: Usage::default(),
                wall: Duration::ZERO,
            };
            let (r, _) = split_mux_output(&job, "T", end, &f, Duration::from_secs(1));
            r.iter().map(|r| r.ok()).collect::<Vec<_>>()
        };
        let all = one(0, 0) + &one(1, 0) + &one(2, 0);
        assert_eq!(run(&all, 0), [true; 3]);
        assert_eq!(
            run(&(all.clone() + "ok 1\nnot ok 2 # TODO x\n"), 0),
            [true; 3]
        );
        // no telling whose it is
        assert_eq!(run(&(all.clone() + "not ok 1 - leaks\n"), 0), [false; 3]);
        assert_eq!(run(&all, 7), [false; 3]);
        // the process ended before the third test, which declares a package
        let two = one(0, 0) + &one(1, 0) + "# nacre-mux T last 1 t/c.t declares X\n";
        assert_eq!(run(&two, 0), [true, true, false]);
        assert_eq!(run(&(two.clone() + "not ok 1 - leaks\n"), 0), [false; 3]);
        assert_eq!(run(&two, 7), [false; 3]);
        // the test before it had failed, and its exit code is the process's
        let two = one(0, 0) + &one(1, 3) + "# nacre-mux T last 1 t/c.t declares X\n";
        assert_eq!(run(&two, 3), [true, false, false]);
    }
}
