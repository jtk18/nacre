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
//! nothing else is running, after everything else.

use std::ffi::OsString;
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use crossbeam::channel::unbounded;
use regex::Regex;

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
        "Devel/Nacre/SonarOut.pm",
        include_str!("../../perl/lib/Devel/Nacre/SonarOut.pm"),
    ),
];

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
        jobs.push(Job { id, tests, serial });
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
    /// Rerun each test that fails in a batch in a process of its own, and
    /// take that result (see [`TestResult::batch_failed`]).
    pub retry_alone: bool,
    /// Directory the tests run in.
    pub dir: PathBuf,
}

#[derive(Debug, Clone)]
pub struct TestResult {
    pub test: PathBuf,
    pub job: usize,
    pub exit: Option<i32>,
    pub planned: Option<u64>,
    pub passed: u64,
    pub failed: u64,
    pub bailed_out: bool,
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
    /// With `batch_failed`: its output in the batch.
    pub batch_output: String,
}

impl TestResult {
    fn new(test: PathBuf, job: usize) -> Self {
        TestResult {
            test,
            job,
            exit: None,
            planned: None,
            passed: 0,
            failed: 0,
            bailed_out: false,
            duration: Duration::ZERO,
            output: String::new(),
            opaque: false,
            timed_out: false,
            batch_failed: false,
            not_run: false,
            batch_output: String::new(),
        }
    }
    pub fn ok(&self) -> bool {
        if self.opaque {
            return self.exit == Some(0) && !self.timed_out;
        }
        self.exit == Some(0)
            && self.failed == 0
            && !self.bailed_out
            && self.planned.is_some_and(|p| p == self.passed + self.failed)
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

/// The switches that set up coverage (and nacre's add-ons) in a test perl.
pub fn coverage_switches(opts: &TestOptions) -> Vec<String> {
    let mut v = Vec::new();
    let Some(db) = &opts.cover_db else {
        return v;
    };
    let mut arg = format!("-MDevel::Cover=-db,{},-silent,1", db.display());
    for o in &opts.cover_options {
        arg.push(',');
        arg.push_str(o);
    }
    v.push(arg);
    if let Some(lib) = &opts.nacre_lib {
        if let Some(c) = &opts.check {
            v.push(format!("-I{}", lib.display()));
            v.push(format!("-MDevel::Nacre::ForkCheck={}", c.addon));
        } else if opts.accel {
            v.push(format!("-I{}", lib.display()));
            v.push("-MDevel::Nacre::Accel".into());
        }
    }
    v
}

fn token() -> String {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    format!("{:x}{:x}", std::process::id(), t.as_nanos() & 0xffff_ffff)
}

fn job_command(opts: &TestOptions, job: &Job, mux_token: &str) -> Result<Command> {
    let cover = coverage_switches(opts);
    let mut cmd;
    if let Some(runner) = &opts.runner {
        cmd = Command::new("sh");
        cmd.arg("-c")
            .arg(runner)
            .arg("nacre-batch")
            .args(&job.tests);
        let mut sw = opts.switches.clone();
        sw.extend(cover);
        cmd.env("NACRE_PERL_SWITCHES", sw.join(" "));
        cmd.env("HARNESS_PERL_SWITCHES", sw.join(" "));
        cmd.env("NACRE_PERL", &opts.perl);
    } else if job.tests.len() == 1 {
        cmd = Command::new(&opts.perl);
        cmd.args(shebang_switches(&opts.dir.join(&job.tests[0])));
        cmd.args(&opts.switches);
        cmd.args(&cover);
        cmd.arg(&job.tests[0]);
    } else {
        let Some(lib) = &opts.nacre_lib else {
            bail!("batching needs nacre's Perl modules");
        };
        cmd = Command::new(&opts.perl);
        cmd.args(&opts.switches);
        cmd.args(&cover);
        cmd.arg(format!("-I{}", lib.display()));
        cmd.arg("-MDevel::Nacre::Mux");
        cmd.arg("-e").arg("Devel::Nacre::Mux::main()");
        cmd.args(&job.tests);
        cmd.env("NACRE_MUX_TOKEN", mux_token);
        if let Some(h) = &opts.mux_hook {
            cmd.env("NACRE_MUX_HOOK", h);
        }
    }
    cmd.current_dir(&opts.dir);
    if opts.cover_db.is_some() {
        // nacre reads the JSON format only.
        cmd.env("DEVEL_COVER_DB_FORMAT", "JSON");
    }
    if let Some(c) = &opts.check {
        cmd.env("NACRE_FORKCHECK_LOG", &c.log);
    }
    cmd.env("HARNESS_ACTIVE", "1");
    cmd.env("HARNESS_VERSION", "nacre");
    if std::env::var_os("PERL_USE_UNSAFE_INC").is_none() {
        // as prove does: '.' at the end of @INC
        cmd.env("PERL_USE_UNSAFE_INC", "1");
    }
    cmd.env("NACRE_JOB", job.id.to_string());
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    // own process group, so a timeout can take down everything it started
    cmd.process_group(0);
    Ok(cmd)
}

/// A finished process: exit code (None if killed by a signal), output,
/// resource use.
pub struct Finished {
    pub exit: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub timed_out: bool,
    pub usage: Usage,
    pub wall: Duration,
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
/// How long processes a test leaves behind may hold its output open after
/// it exits.
const LINGER: Duration = Duration::from_secs(30);

/// Wait for `child`, collecting its output. With a timeout, it is
/// terminated (SIGTERM to its process group, then SIGKILL after
/// TERM_GRACE) when it runs out; when `progress` is given, the clock
/// restarts at each stdout line starting with it (a batch's per-test
/// markers), so the timeout is per test.
fn run_child(mut child: Child, timeout: Option<Duration>, progress: Option<String>) -> Finished {
    use std::io::BufRead;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;
    let start = Instant::now();
    let last = Arc::new(AtomicU64::new(0)); // ms after start
    let out = {
        let r = child.stdout.take();
        let last = Arc::clone(&last);
        thread::spawn(move || {
            let mut buf = Vec::new();
            let Some(r) = r else { return buf };
            let mut r = std::io::BufReader::new(r);
            loop {
                let n = buf.len();
                match r.read_until(b'\n', &mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        if progress
                            .as_ref()
                            .is_some_and(|p| buf[n..].starts_with(p.as_bytes()))
                        {
                            last.store(start.elapsed().as_millis() as u64, Ordering::Relaxed);
                        }
                    }
                }
            }
            buf
        })
    };
    let err = thread::spawn({
        let r = child.stderr.take();
        move || {
            let mut buf = Vec::new();
            if let Some(mut r) = r {
                let _ = r.read_to_end(&mut buf);
            }
            buf
        }
    });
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
    let mut killed_at: Option<Instant> = None;
    let (status, usage) = loop {
        if let Some(x) = wait(libc::WNOHANG) {
            break x;
        }
        match killed_at {
            None => {
                let since = Duration::from_millis(last.load(Ordering::Relaxed));
                if timeout.is_some_and(|t| start.elapsed().saturating_sub(since) > t) {
                    timed_out = true;
                    signal_group(libc::SIGTERM);
                    killed_at = Some(Instant::now());
                }
            }
            Some(k) if k.elapsed() > TERM_GRACE => {
                signal_group(libc::SIGKILL);
                // status SIGKILL: reported as killed by a signal if wait4 fails
                break wait(0).unwrap_or((libc::SIGKILL, Usage::default()));
            }
            Some(_) => {}
        }
        thread::sleep(Duration::from_millis(5));
    };
    let wall = start.elapsed();
    let exit = libc::WIFEXITED(status).then(|| libc::WEXITSTATUS(status));
    // Processes the test left behind may still hold the pipes open.
    let linger = Instant::now() + timeout.map_or(LINGER, |t| t.min(LINGER));
    while !(out.is_finished() && err.is_finished()) && Instant::now() < linger {
        thread::sleep(Duration::from_millis(10));
    }
    if !(out.is_finished() && err.is_finished()) {
        signal_group(libc::SIGKILL);
    }
    drop(child); // already reaped by wait4
    Finished {
        exit,
        stdout: out.join().unwrap_or_default(),
        stderr: err.join().unwrap_or_default(),
        timed_out,
        usage,
        wall,
    }
}

/// Split a Devel::Nacre::Mux batch's output into per-test results.
fn split_mux_output(
    job: &Job,
    token: &str,
    stdout: &str,
    f: &Finished,
    wall: Duration,
) -> Vec<TestResult> {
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
            continue;
        }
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
                    format!("exited ({:?})", f.exit)
                }
            ));
        } else if !seen_end[i] {
            r.exit = None;
            r.timed_out = f.timed_out;
            r.output.push_str(&if f.timed_out {
                "\n# nacre: timeout: the batch process was stopped during this test\n".to_string()
            } else {
                format!(
                    "\n# nacre: the batch process exited ({:?}) before this test finished\n",
                    f.exit
                )
            });
        }
    }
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
    results
}

fn run_job(opts: &TestOptions, job: &Job) -> (Vec<TestResult>, Usage) {
    let start = Instant::now();
    let tok = token();
    let tmp = opts
        .tmpdir_per_job
        .then(|| std::env::temp_dir().join(format!("nacre-job-{}-{}", std::process::id(), job.id)));
    let failed = |msg: String| -> (Vec<TestResult>, Usage) {
        let rs = job
            .tests
            .iter()
            .map(|t| {
                let mut r = TestResult::new(t.clone(), job.id);
                r.output = msg.clone();
                r
            })
            .collect();
        (rs, Usage::default())
    };
    let mut cmd = match job_command(opts, job, &tok) {
        Ok(c) => c,
        Err(e) => return failed(format!("{e:#}")),
    };
    if let Some(d) = &tmp {
        if let Err(e) = fs::create_dir_all(d) {
            return failed(format!("creating {}: {e}", d.display()));
        }
        cmd.env("TMPDIR", d);
    }
    let child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return failed(format!("failed to start job {}: {e}", job.id)),
    };
    let batched = opts.runner.is_none() && job.tests.len() > 1;
    let progress = batched.then(|| format!("# nacre-mux {tok} "));
    let f = run_child(child, opts.timeout, progress);
    let wall = start.elapsed();
    if let Some(d) = &tmp {
        let _ = fs::remove_dir_all(d);
    }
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
        r.timed_out = f.timed_out;
        r.duration = wall;
        r.output = format!("{stdout}{}", String::from_utf8_lossy(&f.stderr));
        return (vec![r], f.usage);
    }
    if job.tests.len() > 1 {
        return (split_mux_output(job, &tok, &stdout, &f, wall), f.usage);
    }
    let mut r = TestResult::new(job.tests[0].clone(), job.id);
    r.exit = f.exit;
    r.timed_out = f.timed_out;
    parse_tap(&stdout, &mut r);
    r.output = format!("{stdout}{}", String::from_utf8_lossy(&f.stderr));
    if f.timed_out {
        r.output.push_str("\n# nacre: killed (timeout)\n");
    }
    r.duration = wall;
    (vec![r], f.usage)
}

/// Just enough TAP to tell pass from fail.
fn parse_tap(stdout: &str, r: &mut TestResult) {
    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix("1..") {
            let n: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            r.planned = n.parse().ok();
        } else if line.starts_with("ok") && matches!(line.as_bytes().get(2), None | Some(b' ')) {
            r.passed += 1;
        } else if line.starts_with("not ok") {
            let todo = line.contains("# TODO") || line.contains("# todo");
            if todo {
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
/// finishes, in completion order.
pub fn run(
    opts: &TestOptions,
    mut on_result: impl FnMut(&TestResult),
) -> (Vec<TestResult>, RunStats) {
    let plan = plan_jobs(
        &opts.tests,
        opts.batch,
        opts.jobs,
        &opts.isolation,
        &opts.dir,
        opts.runner.is_none(),
    );
    let start = Instant::now();
    let mut total = Usage::default();
    let mut results = Vec::with_capacity(opts.tests.len());
    // Failures in batches wait for their rerun before being reported. With
    // --runner only whole batches fail, so which test did is unknown (flag
    // false): their tests are rerun for results of their own.
    let mut retry: Vec<(PathBuf, bool)> = Vec::new();
    let mut batch_outputs: std::collections::HashMap<PathBuf, String> = Default::default();
    let retrying = opts.retry_alone && opts.batch > 1;
    let mut take = |job: &Job, batch: Vec<TestResult>, results: &mut Vec<TestResult>| {
        for r in batch {
            if retrying && job.tests.len() > 1 && !r.ok() {
                if r.opaque {
                    retry.extend(job.tests.iter().map(|t| (t.clone(), false)));
                } else {
                    retry.push((r.test.clone(), !r.not_run));
                    batch_outputs.insert(r.test.clone(), r.output);
                }
                continue;
            }
            on_result(&r);
            results.push(r);
        }
    };
    let (parallel, serial): (Vec<&Job>, Vec<&Job>) = plan.iter().partition(|j| !j.serial);
    run_parallel(opts, &parallel, &mut total, |j, b| take(j, b, &mut results));
    for j in serial {
        let (batch, u) = run_job(opts, j);
        total.add(u);
        take(j, batch, &mut results);
    }
    let retried = retry.len();
    if !retry.is_empty() {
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
            })
            .collect();
        let refs: Vec<&Job> = again.iter().collect();
        run_parallel(opts, &refs, &mut total, |_, batch| {
            for mut r in batch {
                r.batch_failed = known.contains(&r.test);
                if r.batch_failed {
                    r.batch_output = batch_outputs.remove(&r.test).unwrap_or_default();
                }
                on_result(&r);
                results.push(r);
            }
        });
    }
    let stats = RunStats {
        wall: start.elapsed(),
        user: total.user,
        sys: total.sys,
        max_rss: total.max_rss,
        processes: plan.len() + retried,
        jobs: opts.jobs.max(1),
        retried,
    };
    (results, stats)
}

/// Run jobs on up to `opts.jobs` threads, handing each job's results to
/// `done` (on this thread) as it finishes.
fn run_parallel(
    opts: &TestOptions,
    jobs: &[&Job],
    total: &mut Usage,
    mut done: impl FnMut(&Job, Vec<TestResult>),
) {
    let (tx_job, rx_job) = unbounded::<&Job>();
    for j in jobs {
        tx_job.send(j).unwrap();
    }
    drop(tx_job);
    let (tx, rx) = unbounded::<(&Job, Vec<TestResult>, Usage)>();
    thread::scope(|s| {
        for _ in 0..opts.jobs.max(1).min(jobs.len().max(1)) {
            let rx_job = rx_job.clone();
            let tx = tx.clone();
            s.spawn(move || {
                for j in rx_job.iter() {
                    let (rs, u) = run_job(opts, j);
                    if tx.send((j, rs, u)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        for (j, rs, u) in rx.iter() {
            total.add(u);
            done(j, rs);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn mux_output_split() {
        let job = Job {
            id: 3,
            tests: vec!["t/a.t".into(), "t/b.t".into(), "t/c.t".into()],
            serial: false,
        };
        let out = "loading\n# nacre-mux TOK begin 0\n1..1\nok 1\n# nacre-mux TOK end 0 0 0.5\n\
                   # nacre-mux TOK begin 1\n1..2\nok 1\nnot ok 2\n# nacre-mux TOK end 1 1 0.25\n\
                   # nacre-mux TOK begin 2\n1..1\n";
        let f = Finished {
            exit: Some(255),
            stdout: Vec::new(),
            stderr: b"boom\n".to_vec(),
            timed_out: false,
            usage: Usage::default(),
            wall: Duration::ZERO,
        };
        let r = split_mux_output(&job, "TOK", out, &f, Duration::from_secs(1));
        assert!(r[0].ok());
        assert_eq!(r[0].duration, Duration::from_millis(500));
        assert!(!r[1].ok());
        assert_eq!((r[1].exit, r[1].failed), (Some(1), 1));
        assert!(!r[2].ok());
        assert_eq!(r[2].exit, None);
        // stray output goes with the first failure
        assert!(r[1].output.contains("loading") && r[1].output.contains("boom"));
    }
}
