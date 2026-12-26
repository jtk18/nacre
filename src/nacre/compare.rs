//! `nacre compare`: measure and check a whole suite in one go.
//!
//! Steps (each optional, in order):
//! * plain: the suite under Devel::Cover alone;
//! * accel: the same with Devel::Nacre::Accel;
//! * check: the same with Devel::Nacre::ForkCheck, which compares Devel::Cover's
//!   end-of-process output with and without the accelerator inside every
//!   process;
//! * report: `cover` and `nacre cover` on copies of the plain database: speed,
//!   cover.json, summary output and SonarQube XML, plus Devel::Cover's and
//!   SonarQube's percentages side by side.
//!
//! All steps use the same job plan (batches, --alone, --serial). Output:
//! report.md and report.json (numbers only: no file or test names, so they
//! can be shared), details.txt (names: failing tests, differences), and each
//! step's database, results.json and failures.txt.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

use nacre::cover::db::{self, LoadOptions};
use nacre::cover::summary::{self, SummaryOptions};
use nacre::report::sonar::{self, Padding};
use nacre::say;
use nacre::signals;
use nacre::test_runner::{
    self, spawn_wait, CheckLog, CheckOptions, RunStats, TestResult, ACCEL_OFF,
};

use crate::opts::CompareArgs;
use crate::{
    batch_sensitive, fmt_bytes, isolation_file, results_json, select_tests, stale_blib,
    test_options, PerlLib,
};

const STEPS: [&str; 4] = ["plain", "accel", "check", "report"];

struct StepResult {
    name: &'static str,
    label: &'static str,
    results: Vec<TestResult>,
    stats: RunStats,
    db: PathBuf,
}

/// A finished subprocess with its resource use.
struct Measured {
    ok: bool,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    wall: Duration,
    cpu: f64,
    max_rss: u64,
}

fn measured(cmd: &mut Command) -> Result<Measured> {
    let f = spawn_wait(
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            // of its own, for spawn_wait to stop
            .process_group(0),
        None,
    )
    .with_context(|| format!("running {cmd:?}"))?;
    if signals::caught().is_some() {
        bail!("interrupted");
    }
    Ok(Measured {
        ok: f.exit == Some(0),
        stdout: f.stdout,
        stderr: f.stderr,
        wall: f.wall,
        cpu: f.usage.cpu(),
        max_rss: f.usage.max_rss,
    })
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to).with_context(|| format!("creating {}", to.display()))?;
    for e in fs::read_dir(from).with_context(|| format!("reading {}", from.display()))? {
        let e = e?;
        let p = e.path();
        let t = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_dir(&p, &t)?;
        } else {
            fs::copy(&p, &t).with_context(|| format!("copying {}", p.display()))?;
        }
    }
    Ok(())
}

fn which(prog: &str) -> Option<PathBuf> {
    if prog.contains('/') {
        return Some(PathBuf::from(prog));
    }
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|d| d.join(prog))
            .find(|p| p.is_file())
    })
}

fn perl_eval(perl: &str, switches: &[String], code: &str) -> Option<String> {
    let out = Command::new(perl)
        .args(switches)
        .arg("-e")
        .arg(code)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !s.is_empty()).then_some(s)
}

fn pct_change(from: f64, to: f64) -> String {
    if from <= 0.0 {
        return "-".into();
    }
    format!("{:+.1}%", (to - from) / from * 100.0)
}

fn progress(step: &str, done: usize, total: usize, failed: usize, t0: Instant) {
    say!(
        "[{step}] {done}/{total} tests, {failed} failed, {:.0}s",
        t0.elapsed().as_secs_f64()
    );
}

fn run_step(
    args: &CompareArgs,
    name: &'static str,
    out: &Path,
    tests: &[PathBuf],
    lib: &PerlLib,
) -> Result<StepResult> {
    let dir = out.join(name);
    fs::create_dir_all(&dir)?;
    let db = dir.join("db");
    let mut o = test_options(&args.run, tests.to_vec(), lib)?;
    o.cover_db = Some(db.clone());
    let label = match name {
        "plain" => "Devel::Cover",
        "accel" => {
            o.accel = true;
            "Devel::Cover + Devel::Nacre::Accel"
        }
        _ => {
            fs::create_dir_all(&db)?;
            o.check = Some(CheckOptions {
                addon: "Devel::Nacre::Accel".into(),
                log: dir.join("forkcheck.log"),
            });
            "exactness check (3 walks per process)"
        }
    };
    say!("[{name}] {label}: {} tests", tests.len());
    let t0 = Instant::now();
    let total = tests.len();
    let (mut done, mut failed, mut next) = (0, 0, total.div_ceil(10).max(1));
    let mut failures = fs::File::create(dir.join("failures.txt"))?;
    let (results, stats) = test_runner::run(&o, |r| {
        done += 1;
        if !r.ok() {
            failed += 1;
            say!("[{name}] {}: {}", r.test.display(), r.verdict());
            let _ = writeln!(failures, "=== {}\n{}", r.test.display(), r.output);
        }
        if done >= next || done == total {
            progress(name, done, total, failed, t0);
            next += total.div_ceil(10).max(1);
        }
    })?;
    fs::write(
        dir.join("results.json"),
        serde_json::to_string_pretty(&results_json(&results, &stats))?,
    )?;
    let sensitive = batch_sensitive(&results);
    if !sensitive.is_empty() {
        fs::write(
            dir.join("batch-sensitive.isolation"),
            isolation_file(&sensitive, None),
        )?;
        say!(
            "[{name}] {} tests failed in a batch and passed on their own: {}/batch-sensitive.isolation",
            sensitive.len(),
            dir.display()
        );
    }
    say!(
        "[{name}] done: {:.1}s wall, {:.1}s CPU, {} processes",
        stats.wall.as_secs_f64(),
        stats.cpu(),
        stats.processes
    );
    Ok(StepResult {
        name,
        label,
        results,
        stats,
        db,
    })
}

/// cover.json equality: bytes, else with Devel::Cover's randomly ordered
/// runs (equal start times) put in a fixed order.
fn same_cover_json(a: &[u8], b: &[u8]) -> &'static str {
    if a == b {
        return "identical";
    }
    let norm = |x: &[u8]| -> Option<Value> {
        let mut v: Value = serde_json::from_slice(x).ok()?;
        if let Some(runs) = v.get_mut("runs").and_then(Value::as_array_mut) {
            runs.sort_by(|p, q| {
                let s = |r: &Value| r.get("start").and_then(Value::as_f64).unwrap_or(0.0);
                s(p).total_cmp(&s(q))
                    .then_with(|| p.to_string().cmp(&q.to_string()))
            });
        }
        Some(v)
    };
    match (norm(a), norm(b)) {
        (Some(x), Some(y)) if x == y => "identical (up to the order of tied runs)",
        _ => "DIFFERENT",
    }
}

/// stdout equality after replacing each tool's own paths, and sorting runs
/// of "Deleting old coverage" messages (hash order in Devel::Cover).
fn same_stdout(a: &[u8], b: &[u8], a_paths: &[(&Path, &str)], b_paths: &[(&Path, &str)]) -> bool {
    let norm = |x: &[u8], paths: &[(&Path, &str)]| -> String {
        let mut s = String::from_utf8_lossy(x).into_owned();
        for (p, r) in paths {
            s = s.replace(&p.display().to_string(), r);
        }
        let mut out = Vec::new();
        let mut group: Vec<&str> = Vec::new();
        for line in s.lines() {
            if line.starts_with("Devel::Cover: Deleting old coverage for changed file ") {
                group.push(line);
                continue;
            }
            group.sort();
            out.append(&mut group);
            out.push(line);
        }
        group.sort();
        out.append(&mut group);
        out.join("\n")
    };
    norm(a, a_paths) == norm(b, b_paths)
}

struct ReportStep {
    cover: Option<Measured>,
    nacre: Option<Measured>,
    json: String,
    stdout: String,
    sonar: String,
    runs: usize,
    files: usize,
    numbers: Value,
    notes: Vec<String>,
}

fn report_step(args: &CompareArgs, out: &Path, db: &Path, lib: &PerlLib) -> Result<ReportStep> {
    let dir = out.join("report");
    fs::create_dir_all(&dir)?;
    let cover_args: Vec<String> = args
        .cover_args
        .as_deref()
        .unwrap_or("")
        .split_whitespace()
        .map(String::from)
        .collect();
    let nacre_exe = std::env::current_exe()?;
    let mut notes = Vec::new();
    let cover = which(&args.cover);
    let runs = fs::read_dir(db.join("runs"))
        .map(|d| d.count())
        .unwrap_or(0);

    // speed, cover.json and stdout
    let (dc_db, n_db) = (dir.join("cover-db"), dir.join("nacre-db"));
    let (dc_out, n_out) = (dir.join("cover-out"), dir.join("nacre-out"));
    copy_dir(db, &dc_db)?;
    copy_dir(db, &n_db)?;
    say!("[report] nacre cover -report json");
    let nacre = measured(
        Command::new(&nacre_exe)
            .arg("cover")
            .args(["-report", "json", "-outputdir"])
            .arg(&n_out)
            .args(&cover_args)
            .arg(&n_db),
    )?;
    fs::write(dir.join("nacre.stdout"), &nacre.stdout)?;
    fs::write(dir.join("nacre.stderr"), &nacre.stderr)?;
    let mut dc = None;
    let (mut json_verdict, mut stdout_verdict) =
        ("not compared".to_string(), "not compared".to_string());
    match &cover {
        Some(c) => {
            say!("[report] cover -report json");
            let m = measured(
                Command::new(&args.run.perl)
                    .arg(c)
                    .args(["-report", "json", "-outputdir"])
                    .arg(&dc_out)
                    .args(&cover_args)
                    .arg(&dc_db),
            )?;
            fs::write(dir.join("cover.stdout"), &m.stdout)?;
            fs::write(dir.join("cover.stderr"), &m.stderr)?;
            let a = fs::read(dc_out.join("cover.json")).unwrap_or_default();
            let b = fs::read(n_out.join("cover.json")).unwrap_or_default();
            json_verdict = if a.is_empty() && b.is_empty() {
                "neither wrote cover.json".into()
            } else {
                same_cover_json(&a, &b).into()
            };
            stdout_verdict = if same_stdout(
                &m.stdout,
                &nacre.stdout,
                &[(&dc_db, "<DB>"), (&dc_out, "<OUT>")],
                &[(&n_db, "<DB>"), (&n_out, "<OUT>")],
            ) {
                "identical".into()
            } else {
                "DIFFERENT".into()
            };
            dc = Some(m);
        }
        None => notes.push(format!("`{}` not found: cover was not run", args.cover)),
    }
    let _ = fs::remove_dir_all(&dc_db);
    let _ = fs::remove_dir_all(&n_db);

    // SonarQube generic XML
    let switches: Vec<String> = test_options(&args.run, Vec::new(), lib)?.switches;
    let mut sonar_lib = switches.clone();
    sonar_lib.push(format!("-I{}", lib.0.display()));
    let have_sonar = perl_eval(
        &args.run.perl,
        &sonar_lib,
        "require Devel::Cover::Report::SonarGeneric; print 1",
    )
    .is_some();
    let sonar_verdict = match (&cover, have_sonar) {
        (Some(c), true) => {
            say!("[report] -report SonarGeneric, both tools");
            let (dc_db, n_db) = (dir.join("cover-sonar-db"), dir.join("nacre-sonar-db"));
            copy_dir(db, &dc_db)?;
            copy_dir(db, &n_db)?;
            let dc_xml = dir.join("cover.sonar_generic.xml");
            let n_xml_dir = dir.join("nacre-sonar-out");
            let n_out = Command::new(&nacre_exe)
                .arg("cover")
                .args(["-silent", "-report", "SonarGeneric", "-outputdir"])
                .arg(&n_xml_dir)
                .args(&cover_args)
                .arg(&n_db)
                .stdin(Stdio::null())
                .output()?;
            // Files nacre left out are where SonarGeneric dies: run it
            // without them, so the rest can still be compared.
            // bytes back to the characters Devel::Cover has (Latin-1)
            let stderr: String = n_out.stderr.iter().map(|&b| b as char).collect();
            let left_out: Vec<String> = stderr
                .lines()
                .filter_map(|l| l.strip_prefix("nacre: sonar_generic.xml: left out "))
                .filter_map(|l| l.strip_suffix(": no statement data"))
                .map(str::to_string)
                .collect();
            let mut dc_cmd = Command::new(&args.run.perl);
            dc_cmd
                .args(&sonar_lib)
                .arg("-MDevel::Nacre::SonarOut")
                .arg(c)
                .args(["-silent", "-report", "SonarGeneric"])
                .args(&cover_args);
            for f in &left_out {
                dc_cmd
                    .arg("-ignore_re")
                    .arg(format!("^{}$", perl_quotemeta(f)));
            }
            dc_cmd
                .arg(&dc_db)
                .env("NACRE_SONAR_OUT", &dc_xml)
                .stdin(Stdio::null())
                .output()?;
            let n_xml = dir.join("nacre.sonar_generic.xml");
            let _ = fs::rename(n_xml_dir.join("sonar_generic.xml"), &n_xml);
            let _ = fs::remove_dir_all(&dc_db);
            let _ = fs::remove_dir_all(&n_db);
            let _ = fs::remove_dir_all(&n_xml_dir);
            let same = match (fs::read(&dc_xml), fs::read(&n_xml)) {
                (Ok(a), Ok(b)) if a == b => "identical",
                (Err(_), Err(_)) => "neither wrote the file",
                _ => "DIFFERENT",
            };
            if left_out.is_empty() || same == "DIFFERENT" {
                same.to_string()
            } else {
                format!(
                    "{same} after leaving out {} file(s) with no statement data, \
                     on which SonarGeneric dies (docs/SONARQUBE.md)",
                    left_out.len()
                )
            }
        }
        (Some(_), false) => {
            notes.push(
                "Devel::Cover::Report::SonarGeneric is not installed: \
                 sonar_generic.xml not compared"
                    .into(),
            );
            "not compared".to_string()
        }
        _ => "not compared".to_string(),
    };

    // Devel::Cover's and SonarQube's numbers for the same data (all files)
    let (cv, _) = db::load(&LoadOptions::new(db))?;
    let files: Vec<String> = cv.files.keys().cloned().collect();
    let collected: Vec<String> = cv.collected.iter().cloned().collect();
    let dcs = summary::calculate(
        &cv,
        &SummaryOptions {
            criteria: collected.clone(),
            files: None,
            ignore_covered_err: false,
            pod: false,
        },
    );
    let pad = Padding::from_show(&collected);
    let (_, m) = sonar::measures(&cv, &files, pad);
    let dc_pct = |crit: &str| {
        dcs.get("Total")
            .and_then(|t| t.get(crit))
            .and_then(|c| c.percentage)
            .map(|p| p.as_f64())
    };
    let dc_count = |crit: &str, k: &str| {
        dcs.get("Total")
            .and_then(|t| t.get(crit))
            .and_then(|c| match k {
                "total" => c.total,
                _ => c.covered,
            })
    };
    let numbers = json!({
        "devel_cover": {
            "statement": dc_pct("statement"), "branch": dc_pct("branch"),
            "condition": dc_pct("condition"), "subroutine": dc_pct("subroutine"),
            "total": dc_pct("total"),
            "statements": dc_count("statement", "total"),
            "branch_outcomes": dc_count("branch", "total"),
            "condition_outcomes": dc_count("condition", "total"),
        },
        "sonarqube": {
            "coverage": m.coverage(), "line_coverage": m.line_coverage(),
            "condition_coverage": m.condition_coverage(),
            "lines_to_cover": m.lines_to_cover, "uncovered_lines": m.uncovered_lines,
            "conditions_to_cover": m.conditions_to_cover,
            "uncovered_conditions": m.uncovered_conditions,
        },
    });
    let mut summary_txt = sonar::summary(&cv, &files, pad, |f| {
        dcs.get(f)
            .and_then(|c| c.get("total"))
            .and_then(|c| c.percentage)
            .map(|p| p.as_f64())
    });
    summary_txt.push('\n');
    fs::write(dir.join("sonar-summary.txt"), summary_txt)?;

    Ok(ReportStep {
        cover: dc,
        nacre: Some(nacre),
        json: json_verdict,
        stdout: stdout_verdict,
        sonar: sonar_verdict,
        runs,
        files: files.len(),
        numbers,
        notes,
    })
}

fn opt_pct(v: &Value) -> String {
    v.as_f64().map_or("-".into(), |p| format!("{p:.1}%"))
}

/// Says that a directory is `nacre compare`'s, to replace with --force.
const MARKER: &str = ".nacre-compare";
/// What `nacre compare` writes in one.
const OUTPUT: [&str; 7] = [
    "plain",
    "accel",
    "check",
    "report",
    "report.md",
    "report.json",
    "details.txt",
];

/// Empty an earlier run's output directory, and only that: --out could name
/// anything.
fn clear_output(out: &Path) -> Result<()> {
    let real = fs::canonicalize(out)?;
    if fs::canonicalize(".")?.starts_with(&real) {
        bail!(
            "won't replace {}: it is or contains the current directory",
            out.display()
        );
    }
    let names = fs::read_dir(out)
        .with_context(|| format!("reading {}", out.display()))?
        .map(|e| Ok(e?.file_name().to_string_lossy().into_owned()))
        .collect::<Result<Vec<String>>>()?;
    let has = |n: &str| names.iter().any(|x| x == n);
    // before there was a marker: a finished run's three files
    let ours = names.is_empty() || has(MARKER) || OUTPUT[4..].iter().all(|n| has(n));
    let other = names
        .iter()
        .find(|n| *n != MARKER && !OUTPUT.contains(&n.as_str()));
    if !ours || other.is_some() {
        bail!(
            "won't replace {}: it has other things in it than nacre compare's output{}",
            out.display(),
            other.map_or(String::new(), |n| format!(" ({n})"))
        );
    }
    for n in &names {
        let p = out.join(n);
        if p.is_dir() && !p.is_symlink() {
            fs::remove_dir_all(&p)
        } else {
            fs::remove_file(&p)
        }
        .with_context(|| format!("deleting {}", p.display()))?;
    }
    Ok(())
}

pub fn run(args: &CompareArgs) -> Result<ExitCode> {
    for s in &args.steps {
        if !STEPS.contains(&s.as_str()) {
            bail!("unknown step {s} (steps: {})", STEPS.join(","));
        }
    }
    let want = |s: &str| args.steps.iter().any(|x| x == s);
    let out = std::env::current_dir()?.join(&args.out);
    if out.exists() {
        if !args.force {
            bail!("{} exists (use --force to replace it)", out.display());
        }
        clear_output(&out)?;
    }
    fs::create_dir_all(&out)?;
    fs::write(out.join(MARKER), "")?;
    // for the whole run: between the steps there is work to stop too
    let _watch = signals::watch();
    let tests = select_tests(&args.run)?;
    let lib = PerlLib::new()?;
    let mut topts = test_options(&args.run, tests.clone(), &lib)?;
    topts.cover_db = Some(out.join("plain/db"));
    test_runner::preflight(&topts, "")?;
    if let Some(warning) = stale_blib(&args.run) {
        eprintln!("{warning}");
    }
    let plan = test_runner::plan_jobs(
        &tests,
        topts.batch,
        topts.jobs,
        &topts.isolation,
        &topts.dir,
        topts.runner.is_none(),
    );
    let batched = plan.iter().filter(|j| j.tests.len() > 1).count();
    let size = plan.iter().map(|j| j.tests.len()).max().unwrap_or(1);
    let alone = plan
        .iter()
        .filter(|j| j.tests.len() == 1 && !j.serial)
        .count();
    let serial = plan.iter().filter(|j| j.serial).count();

    let perl = &args.run.perl;
    let sw = &topts.switches;
    let env = json!({
        "nacre": env!("CARGO_PKG_VERSION"),
        "perl": perl_eval(perl, sw, r#"printf "%vd", $^V"#),
        "devel_cover": perl_eval(perl, sw, "require Devel::Cover::DB; print $Devel::Cover::DB::VERSION"),
        "b_deparse": perl_eval(perl, sw, "require B::Deparse; print $B::Deparse::VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "cpus": num_cpus::get(),
    });

    let mut steps: Vec<StepResult> = Vec::new();
    for s in ["plain", "accel", "check"] {
        if want(s) {
            steps.push(run_step(args, s, &out, &tests, &lib)?);
        }
    }

    // exactness check
    let check = steps.iter().find(|s| s.name == "check").map(|s| {
        let log = CheckLog::read(&out.join("check/forkcheck.log"));
        let runs = fs::read_dir(s.db.join("runs"))
            .map(|d| d.count())
            .unwrap_or(0);
        (log, runs)
    });

    let report_db = steps
        .iter()
        .find(|s| s.name == "plain")
        .or_else(|| steps.first())
        .map(|s| s.db.clone());
    let report = match (want("report"), &report_db) {
        (true, Some(db)) => Some(report_step(args, &out, db, &lib)?),
        (true, None) => bail!("the report step needs a database: run plain (or accel/check) too"),
        _ => None,
    };

    // tests whose outcome differs between steps
    let mut outcome: BTreeMap<String, Vec<(&str, bool)>> = BTreeMap::new();
    for s in &steps {
        for r in &s.results {
            outcome
                .entry(r.test.display().to_string())
                .or_default()
                .push((s.name, r.ok()));
        }
    }
    let flaky: Vec<(&String, &Vec<(&str, bool)>)> = outcome
        .iter()
        .filter(|(_, v)| v.iter().any(|x| x.1) && v.iter().any(|x| !x.1))
        .collect();

    // report.md
    let mut md = String::new();
    let _ = writeln!(md, "# nacre compare\n");
    let e = |k: &str| {
        env[k]
            .as_str()
            .map(String::from)
            .unwrap_or_else(|| env[k].to_string())
    };
    let _ = writeln!(
        md,
        "nacre {} · perl {} · Devel::Cover {} · B::Deparse {} · {} {} · {} CPUs\n",
        e("nacre"),
        e("perl"),
        e("devel_cover"),
        e("b_deparse"),
        e("os"),
        e("arch"),
        e("cpus")
    );
    let _ = writeln!(
        md,
        "Suite: {} test files in {} processes ({} batches of up to {}{}, {} on their own, {} serial), {} at a time{}.\n",
        tests.len(),
        plan.len(),
        batched,
        size,
        if size < args.run.batch.max(1) {
            format!(" (--batch {}, made smaller to keep every process busy)", args.run.batch)
        } else {
            String::new()
        },
        alone,
        serial,
        args.run.jobs,
        if args.run.runner.is_some() { ", custom runner" } else { "" }
    );
    if !steps.is_empty() {
        let _ = writeln!(md, "## Collection\n");
        let _ = writeln!(
            md,
            "| step | wall | CPU | largest process RSS | tests ok | failed | timed out | batch-sensitive |"
        );
        let _ = writeln!(md, "|---|---:|---:|---:|---:|---:|---:|---:|");
        for s in &steps {
            let ok = s.results.iter().filter(|r| r.ok()).count();
            let _ = writeln!(
                md,
                "| {} | {:.1}s | {:.1}s | {} | {} | {} | {} | {} |",
                s.label,
                s.stats.wall.as_secs_f64(),
                s.stats.cpu(),
                fmt_bytes(s.stats.max_rss),
                ok,
                s.results.len() - ok,
                s.results.iter().filter(|r| r.timed_out).count(),
                batch_sensitive(&s.results).len()
            );
        }
        let get = |n: &str| steps.iter().find(|s| s.name == n);
        let off = check.as_ref().is_some_and(|(log, _)| log.off());
        if let (Some(p), Some(a), false) = (get("plain"), get("accel"), off) {
            let _ = writeln!(
                md,
                "\nWith the accelerator: wall {}, CPU {}.",
                pct_change(p.stats.wall.as_secs_f64(), a.stats.wall.as_secs_f64()),
                pct_change(p.stats.cpu(), a.stats.cpu())
            );
        }
        let _ = writeln!(
            md,
            "\nTests passing in one step and failing in another: {} (names in details.txt).\n",
            flaky.len()
        );
    }
    if let Some((log, _)) = check.as_ref().filter(|(l, _)| l.off()) {
        let _ = writeln!(
            md,
            "## Accelerator exactness\n\nIn {} processes there was {ACCEL_OFF}. The accel step \
             measured plain Devel::Cover too.\n",
            log.inactive
        );
    } else if let Some((log, runs)) = &check {
        let _ = writeln!(md, "## Accelerator exactness\n");
        let checked = log.checked();
        let _ = writeln!(
            md,
            "{} of {checked} checked processes wrote identical output with and without \
             Devel::Nacre::Accel; {} differed. The check step's database has {runs} runs \
             (processes that reached Devel::Cover's report){}.\n",
            log.same,
            log.different.len(),
            if *runs > checked {
                format!("; {} of them have no check result", runs - checked)
            } else {
                String::new()
            }
        );
    }
    if let Some(r) = &report {
        let _ = writeln!(
            md,
            "## Reporting: `cover` vs nacre\n\nOn the {} database: {} runs, {} files.\n",
            report_db
                .as_ref()
                .and_then(|d| d.parent())
                .and_then(|d| d.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            r.runs,
            r.files
        );
        if let (Some(c), Some(n)) = (&r.cover, &r.nacre) {
            let _ = writeln!(md, "| | cover | nacre | speedup |\n|---|---:|---:|---:|");
            let _ = writeln!(
                md,
                "| wall | {:.2}s | {:.2}s | {:.1}x |",
                c.wall.as_secs_f64(),
                n.wall.as_secs_f64(),
                c.wall.as_secs_f64() / n.wall.as_secs_f64().max(1e-6)
            );
            let _ = writeln!(
                md,
                "| CPU | {:.2}s | {:.2}s | {:.1}x |",
                c.cpu,
                n.cpu,
                c.cpu / n.cpu.max(1e-6)
            );
            let _ = writeln!(
                md,
                "| peak RSS | {} | {} | {:.1}x |\n",
                fmt_bytes(c.max_rss),
                fmt_bytes(n.max_rss),
                c.max_rss as f64 / (n.max_rss as f64).max(1.0)
            );
            if !c.ok {
                let _ = writeln!(
                    md,
                    "`cover` exited with an error (see report/cover.stderr).\n"
                );
            }
        }
        let _ = writeln!(md, "* cover.json: {}", r.json);
        let _ = writeln!(md, "* stdout (messages and summary table): {}", r.stdout);
        let _ = writeln!(md, "* sonar_generic.xml: {}", r.sonar);
        for n in &r.notes {
            let _ = writeln!(md, "* note: {n}");
        }
        let d = &r.numbers["devel_cover"];
        let s = &r.numbers["sonarqube"];
        let _ = writeln!(
            md,
            "\n## Devel::Cover vs SonarQube, same data (all files)\n\n\
             | Devel::Cover | | SonarQube | |\n|---|---:|---|---:|\n\
             | statement | {} | line coverage | {} |\n\
             | branch | {} | condition coverage | {} |\n\
             | condition | {} | | |\n\
             | subroutine | {} | | |\n\
             | **total** | **{}** | **coverage** | **{}** |\n\
             | statements | {} | lines to cover | {} |\n\
             | branch + condition outcomes | {} | conditions to cover | {} |\n\n\
             Why they differ: docs/SONARQUBE.md. Per file: report/sonar-summary.txt.\n",
            opt_pct(&d["statement"]),
            opt_pct(&s["line_coverage"]),
            opt_pct(&d["branch"]),
            opt_pct(&s["condition_coverage"]),
            opt_pct(&d["condition"]),
            opt_pct(&d["subroutine"]),
            opt_pct(&d["total"]),
            opt_pct(&s["coverage"]),
            d["statements"],
            s["lines_to_cover"],
            d["branch_outcomes"].as_i64().unwrap_or(0)
                + d["condition_outcomes"].as_i64().unwrap_or(0),
            s["conditions_to_cover"],
        );
    }
    fs::write(out.join("report.md"), &md)?;

    // report.json
    let rj = json!({
        "environment": env,
        "suite": {
            "tests": tests.len(), "processes": plan.len(), "batches": batched,
            "batch_size": args.run.batch.max(1), "batch_size_used": size,
            "alone": alone, "serial": serial,
            "jobs": args.run.jobs, "custom_runner": args.run.runner.is_some(),
        },
        "steps": steps.iter().map(|s| json!({
            "step": s.name,
            "wall_seconds": s.stats.wall.as_secs_f64(),
            "cpu_seconds": s.stats.cpu(),
            "max_rss_bytes": s.stats.max_rss,
            "tests_ok": s.results.iter().filter(|r| r.ok()).count(),
            "tests_failed": s.results.iter().filter(|r| !r.ok()).count(),
            "batch_sensitive": batch_sensitive(&s.results).len(),
            "retried_alone": s.stats.retried,
        })).collect::<Vec<_>>(),
        "outcome_differs": flaky.len(),
        "check": check.as_ref().map(|(log, runs)| json!({
            "same": log.same, "different": log.different.len(), "inactive": log.inactive,
            "runs": runs,
        })),
        "report": report.as_ref().map(|r| json!({
            "runs": r.runs, "files": r.files,
            "cover": r.cover.as_ref().map(|c| json!({"wall_seconds": c.wall.as_secs_f64(), "cpu_seconds": c.cpu, "max_rss_bytes": c.max_rss, "ok": c.ok})),
            "nacre": r.nacre.as_ref().map(|c| json!({"wall_seconds": c.wall.as_secs_f64(), "cpu_seconds": c.cpu, "max_rss_bytes": c.max_rss, "ok": c.ok})),
            "cover_json": r.json, "stdout": r.stdout, "sonar_generic_xml": r.sonar,
            "numbers": r.numbers,
        })),
    });
    fs::write(out.join("report.json"), serde_json::to_string_pretty(&rj)?)?;

    // details.txt: names stay local
    let mut det = String::new();
    for s in &steps {
        let failed: Vec<&TestResult> = s.results.iter().filter(|r| !r.ok()).collect();
        let _ = writeln!(det, "## {} ({}): {} failed", s.name, s.label, failed.len());
        for r in failed {
            let _ = writeln!(det, "  {}", r.test.display());
        }
        let sensitive = batch_sensitive(&s.results);
        if !sensitive.is_empty() {
            let _ = writeln!(
                det,
                "## {}: {} batch-sensitive (failed in a batch, passed alone)",
                s.name,
                sensitive.len()
            );
            for r in sensitive {
                let _ = writeln!(det, "  {}", r.test.display());
            }
        }
    }
    let _ = writeln!(det, "\n## outcome differs between steps: {}", flaky.len());
    for (t, v) in &flaky {
        let states: Vec<String> = v
            .iter()
            .map(|(s, ok)| format!("{s}={}", if *ok { "ok" } else { "FAIL" }))
            .collect();
        let _ = writeln!(det, "  {t}: {}", states.join(" "));
    }
    if let Some((log, _)) = &check {
        let _ = writeln!(
            det,
            "\n## exactness check differences: {}",
            log.different.len()
        );
        for d in &log.different {
            let _ = writeln!(det, "  {d}");
        }
    }
    fs::write(out.join("details.txt"), det)?;

    say!("\n{md}");
    say!(
        "Wrote {0}/report.md, report.json (shareable) and details.txt (file names).",
        args.out.display()
    );
    // A check that never came to checking anything hasn't passed
    let bad = check
        .as_ref()
        .is_some_and(|(log, _)| !log.different.is_empty() || log.checked() == 0 && !log.off())
        || report.as_ref().is_some_and(|r| {
            r.json.starts_with("DIFFERENT") || r.stdout == "DIFFERENT" || r.sonar == "DIFFERENT"
        });
    Ok(if bad {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    })
}

/// A Perl regex matching exactly `s` as Devel::Cover sees file names
/// (decoded characters): ASCII punctuation escaped, the rest as \x{...}.
fn perl_quotemeta(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '/' {
            out.push(c);
        } else if c.is_ascii() {
            out.push('\\');
            out.push(c);
        } else {
            out.push_str(&format!("\\x{{{:x}}}", c as u32));
        }
    }
    out
}
