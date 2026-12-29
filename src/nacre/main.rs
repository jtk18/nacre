mod compare;
mod opts;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use anyhow::{Context, Result};
use clap::Parser;

use nacre::cover::db::{self, LoadOptions};
use nacre::cover::merge;
use nacre::dist;
use nacre::report::{self, editor::Editor};
use nacre::say;
use nacre::signals;
use nacre::test_runner::{self, TestOptions};
use opts::{
    Command, DeleteArgs, GcovWhen, MergeArgs, Opts, ReportArgs, ReportCmd, RunArgs, TestArgs,
};

// musl's own allocator makes every thread wait for one lock.
#[cfg(target_env = "musl")]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> ExitCode {
    let opts = Opts::parse_from(cover_compat(std::env::args().collect()));
    let command = match opts.command {
        // cover_compat has turned `nacre cover` into another command, unless
        // something came before "cover"
        Command::Cover { args } => {
            let argv = ["nacre", "cover"].map(String::from).into_iter();
            Opts::parse_from(cover_compat(argv.chain(args).collect())).command
        }
        c => c,
    };
    let result = match command {
        Command::Report(cmd) => do_cover(cmd),
        Command::Test(args) => do_test(&args),
        Command::Merge(args) => do_merge(&args).map(|_| ExitCode::SUCCESS),
        Command::Delete(args) => do_delete(&args).map(|_| ExitCode::SUCCESS),
        Command::Compare(args) => compare::run(&args),
        Command::Cover { .. } => unreachable!("cover_compat rewrites it"),
    };
    if let Some(sig) = signals::caught() {
        signals::die(sig);
    }
    match result {
        Ok(code) => code,
        // `nacre report | head`
        Err(e) if broken_pipe(&e) => signals::die(libc::SIGPIPE),
        Err(e) => {
            eprintln!("nacre: {e:#}");
            ExitCode::from(2)
        }
    }
}

fn broken_pipe(e: &anyhow::Error) -> bool {
    e.downcast_ref::<std::io::Error>()
        .is_some_and(|e| e.kind() == std::io::ErrorKind::BrokenPipe)
}

/// `nacre cover <cover's options>`: accept `cover`'s Getopt::Long spelling
/// (`-report text`, `-select_re=^lib`, `-nosummary`) by rewriting it to
/// `nacre report` flags.
fn cover_compat(mut argv: Vec<String>) -> Vec<String> {
    if argv.get(1).map(String::as_str) != Some("cover") {
        return argv;
    }
    argv[1] = "report".into();
    let negatable = [
        "summary",
        "silent",
        "prefer_lib",
        "ignore_covered_err",
        "launch",
        "test",
        "gcov",
        "gcov_chdir",
        "relative_only",
    ];
    // `=s` options: Getopt::Long takes the next argument as the value even
    // when it starts with "-" (as in `-coverage -time`).
    let with_value = [
        "coverage",
        "select",
        "ignore",
        "select_re",
        "ignore_re",
        "report",
        "annotation",
        "make",
        "outputdir",
        "outputfile",
        "summarytitle",
        "report_c0",
        "report_c1",
        "report_c2",
    ];
    let mut out = argv[..2].to_vec();
    out.push("--gcov=auto".into());
    let mut reports = false;
    let mut summary = true;
    let mut delete = false;
    let mut keep = false;
    let mut silent = false;
    let mut rest = argv[2..].iter().peekable();
    while let Some(a) = rest.next() {
        // cover's options may start with one dash or two
        let Some(opt) = a
            .strip_prefix("--")
            .or_else(|| a.strip_prefix('-'))
            .filter(|o| o.len() > 1)
        else {
            out.push(a.clone());
            continue;
        };
        let (name, value) = match opt.split_once('=') {
            Some((n, v)) => (n, Some(v.to_string())),
            None if with_value.contains(&opt.replace('-', "_").as_str()) => {
                (opt, rest.next().cloned())
            }
            // `:s`: the next argument, unless it's an option
            None if opt == "write" => (opt, rest.next_if(|a| !a.starts_with('-')).cloned()),
            None => (opt, None),
        };
        reports = reports || matches!(name, "report" | "json" | "help" | "h" | "version");
        // `cover -report html` is the classic report; -pod and -nopod choose
        // whether its pages show pod.
        let value = match value.as_deref().map(str::to_lowercase).as_deref() {
            Some("html" | "html_minimal") if name == "report" => Some("html-classic".into()),
            _ => value,
        };
        match name {
            "delete" => (delete, keep) = (true, false),
            "nodelete" | "no-delete" => (delete, keep) = (false, true),
            "silent" => silent = true,
            "nosilent" | "no-silent" => silent = false,
            "write" => (reports, summary) = (true, false),
            "summary" => summary = true,
            "nosummary" | "no-summary" => summary = false,
            _ => {}
        }
        if matches!(name, "delete" | "nodelete" | "no-delete") {
            continue;
        }
        if name == "nopod" {
            out.push("--no-html-pod".into());
            continue;
        }
        let flag = match name
            .strip_prefix("no")
            .map(|n| n.trim_start_matches(['-', '_']))
        {
            Some(n) if negatable.contains(&n) => format!("--no-{}", n.replace('_', "-")),
            _ => format!("--{}", name.replace('_', "-")),
        };
        // nacre has only the --no- form of this, and `-write` implies it
        if flag == "--summary" || flag == "--no-summary" {
            continue;
        }
        if flag == "--no-gcov" {
            out.push("--gcov=never".into());
            continue;
        }
        if matches!(
            flag.as_str(),
            "--no-launch" | "--no-test" | "--no-gcov-chdir" | "--no-relative-only"
        ) {
            let on = flag.replacen("--no-", "--", 1);
            out.retain(|a| *a != on);
            continue;
        }
        out.push(match value {
            Some(v) => format!("{flag}={v}"),
            None => flag,
        });
    }
    if delete {
        // whatever else was asked for, `cover` deletes and stops
        let mut del = vec![out[0].clone(), "delete".into()];
        del.extend(silent.then(|| "--silent".into()));
        del.push("--".into());
        del.extend(out.into_iter().skip(2).filter(|a| !a.starts_with("--")));
        return del;
    }
    if !summary {
        out.push("--no-summary".into());
    }
    let test = out.iter().any(|a| a == "--test");
    if test && keep {
        out.push("--keep-db".into());
    }
    // `-write` alone reports nothing, unless there are tests to run
    let chosen = |a: &String| a.starts_with("--report=") || a == "--json";
    if !reports || test && !out.iter().any(chosen) {
        out.push("--report=html-classic".into());
    }
    out
}

/// The database to report on, and any to merge into it.
fn databases(args: &ReportArgs, dbs: &[PathBuf]) -> (PathBuf, Vec<PathBuf>) {
    match &args.db.db {
        Some(db) => (db.clone(), dbs.to_vec()),
        None => match dbs.split_first() {
            Some((first, rest)) => (first.clone(), rest.to_vec()),
            None => (PathBuf::from("cover_db"), Vec::new()),
        },
    }
}

/// `nacre report`: run the tests and gcov if asked to, then report.
fn do_cover(mut cmd: ReportCmd) -> Result<ExitCode> {
    let d = &cmd.dist;
    let args = &mut cmd.args;
    let (main_db, extra) = databases(args, &cmd.dbs);
    let db = report::rel2abs(&main_db)?;
    let mut status = 0;

    let when = d.gcov.unwrap_or(if d.test {
        GcovWhen::Auto
    } else {
        GcovWhen::Never
    });
    if d.test {
        let coverage = report::parse_coverage(&args.coverage)?;
        let config = dist::perl_config()?;
        let gcov = when == GcovWhen::Always || when == GcovWhen::Auto && config.gcc;
        if !d.keep_db {
            let dbs = std::iter::once(PathBuf::from(&db)).chain(extra).collect();
            let silent = args.silent;
            do_delete(&DeleteArgs { dbs, silent })?;
        }
        status = dist::run_tests(
            &db,
            &dist::Collect {
                coverage: &coverage,
                select: &args.select,
                ignore: &args.ignore,
                select_re: &args.select_re,
                ignore_re: &args.ignore_re,
            },
            d.make.as_deref().unwrap_or(&config.make),
            gcov,
        )?;
        // these have done their work
        args.select.clear();
        args.select_re.clear();
        args.ignore.clear();
    }
    let gcov = match when {
        GcovWhen::Never => false,
        // most code has no C, so look before asking perl
        GcovWhen::Auto => dist::has_gcov_data() && dist::perl_config()?.gcc,
        GcovWhen::Always => true,
    };
    if gcov && (d.test || main_db.is_dir()) {
        dist::gcov(
            &db,
            &dist::Gcov {
                ignore_re: &args.ignore_re,
                chdir: d.gcov_chdir,
                relative_only: d.relative_only,
            },
        )?;
    }
    if d.test && !main_db.is_dir() {
        anyhow::bail!("the tests left no coverage in {db}");
    }
    do_report(&cmd.args, &cmd.dbs)?;
    Ok(ExitCode::from(status))
}

pub fn do_report(args: &ReportArgs, dbs: &[PathBuf]) -> Result<()> {
    let t0 = Instant::now();
    let (main_db, extra) = databases(args, dbs);
    let abs_db = report::rel2abs(&main_db)?;
    if !main_db.is_dir() {
        anyhow::bail!("Can't open database {abs_db}");
    }
    let outputdir = report::rel2abs(args.outputdir.as_deref().unwrap_or(Path::new(&abs_db)))?;
    fs::create_dir_all(&outputdir).with_context(|| format!("creating {outputdir}"))?;
    let coverage = report::parse_coverage(&args.coverage)?;
    let mut reports: Vec<String> = args.report.iter().map(|r| r.to_lowercase()).collect();
    if args.json && !reports.iter().any(|r| r == "json") {
        reports.push("json".into());
    }

    let mut lo = LoadOptions::new(&main_db);
    lo.base = args.db.base.clone();
    lo.extra = extra;
    lo.prefer_lib = args.prefer_lib;
    let (cover, diag) = db::load(&lo)?;
    // pod is only collected where there is Pod::Coverage, and there `cover`
    // counts it
    let pod = args.pod
        || cover
            .files
            .values()
            .any(|f| f.pod.as_ref().is_some_and(|p| !p.is_empty()));
    let t_load = t0.elapsed();

    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    if !args.silent {
        writeln!(out, "Reading database from {abs_db}")?;
        for line in &diag.stdout {
            out.write_all(&report::perl_print_bytes(line))?;
            out.write_all(b"\n")?;
        }
    }
    // always: they say what the numbers leave out
    for w in &diag.warnings {
        eprintln!("{w}");
    }
    if let Some(into) = &args.write {
        let into = into.as_deref().unwrap_or(Path::new(&abs_db));
        if !args.silent {
            writeln!(out, "Writing database to {}", into.display())?;
        }
        if !merge::is_valid(into) {
            eprintln!("Devel::Cover: {} is an invalid database", into.display());
        }
        merge::write_db(&main_db, &lo.extra, into, &args.db.base)?;
    }
    if args.no_summary && reports.is_empty() {
        return Ok(());
    }
    if !args.silent {
        out.write_all(b"\n\n")?;
    }

    // `-coverage` empty means everything collected.
    let show: Vec<String> = if coverage.is_empty() {
        cover.collected.iter().cloned().collect()
    } else {
        coverage
    };
    let filter = report::files::FileFilter {
        select: args.select.clone(),
        ignore: args.ignore.clone(),
        select_re: args.select_re.clone(),
        ignore_re: args.ignore_re.clone(),
    };
    let files = filter.files(&cover, &args.db.base)?;
    if files.is_empty() && !cover.files.is_empty() {
        eprintln!(
            "nacre: --select and --ignore leave no file of the database to report on. \
             The summary table is of all of them, as `cover`'s is"
        );
    }

    if !args.no_summary {
        let table = report::text_summary(
            &cover,
            &report::TableOptions {
                coverage: &show,
                files: &files,
                ignore_covered_err: args.ignore_covered_err,
                pod,
                width: args.width,
            },
        );
        out.write_all(&report::perl_print_bytes(&table))?;
    }
    // Those that write files, and where
    for r in &reports {
        let dir = match r.as_str() {
            "json" | "html" | "html-classic" | "vim" | "nvim" => Path::new(&outputdir),
            "sonargeneric" if args.outputdir.is_none() => Path::new("cover_db"),
            "sonargeneric" => Path::new(&outputdir),
            _ => continue,
        };
        merge::allow_reports(dir)?;
    }
    for r in &reports {
        let mut page = None;
        match r.as_str() {
            "compilation" => out.write_all(&report::compilation::report(
                &cover,
                &report::compilation::Options {
                    files: &files,
                    show: &show,
                    ignore_covered_err: args.ignore_covered_err,
                },
            ))?,
            "vim" | "nvim" => {
                let (editor, name, kind) = match r.as_str() {
                    "vim" => (Editor::Vim, "coverage.vim", "Vim"),
                    _ => (Editor::Nvim, "coverage.lua", "Neovim Lua"),
                };
                let script = report::editor::script(
                    &cover,
                    editor,
                    &report::editor::Options {
                        files: &files,
                        show: &show,
                        ignore_covered_err: args.ignore_covered_err,
                    },
                );
                let name = args.html.outputfile.as_deref().unwrap_or(name);
                let path = format!("{outputdir}/{name}");
                fs::write(&path, script).with_context(|| format!("writing {path}"))?;
                if !args.silent {
                    writeln!(out, "{kind} script written to {path}")?;
                }
            }
            "json" => {
                let path = format!("{outputdir}/cover.json");
                writeln!(out, "JSON sent to {path}")?;
                fs::write(&path, report::json(&cover, args.ignore_covered_err, pod))
                    .with_context(|| format!("writing {path}"))?;
            }
            "text" => {
                let text = report::text::report(
                    &cover,
                    &report::text::TextOptions {
                        files: &files,
                        show: &show,
                        ignore_covered_err: args.ignore_covered_err,
                        base: &args.db.base,
                        git: !args.annotation.is_empty(),
                    },
                );
                out.write_all(&text)?;
            }
            "html" => {
                let summary = nacre::cover::summary::calculate(
                    &cover,
                    &nacre::cover::summary::SummaryOptions {
                        criteria: show.clone(),
                        files: Some(files.clone()),
                        ignore_covered_err: args.ignore_covered_err,
                        pod,
                    },
                );
                // like the summary, report pod only when asked to
                let show: Vec<String> = show
                    .iter()
                    .filter(|c| *c != "pod" || pod)
                    .cloned()
                    .collect();
                let path = report::html::write(
                    &cover,
                    &summary,
                    &report::html::Options {
                        outputdir: Path::new(&outputdir),
                        files: &files,
                        show: &show,
                        ignore_covered_err: args.ignore_covered_err,
                        base: &args.db.base,
                        date: &nacre::perlfmt::local_date(),
                        title: args.html.summarytitle.as_deref(),
                    },
                )?;
                if !args.silent {
                    writeln!(out, "HTML report written to {}", path.display())?;
                }
                page = Some(path);
            }
            "html-classic" => {
                let h = &args.html;
                let summary = nacre::cover::summary::calculate(
                    &cover,
                    &nacre::cover::summary::SummaryOptions {
                        criteria: show.clone(),
                        // printing the table is what narrows cover's totals
                        // to the files selected
                        files: (!args.no_summary && !files.is_empty()).then(|| files.clone()),
                        ignore_covered_err: args.ignore_covered_err,
                        pod,
                    },
                );
                let path = report::classic::write(
                    &cover,
                    &summary,
                    &report::classic::Options {
                        db: &abs_db,
                        outputdir: Path::new(&outputdir),
                        files: &files,
                        show: &show,
                        ignore_covered_err: args.ignore_covered_err,
                        base: &args.db.base,
                        date: &nacre::perlfmt::local_date(),
                        layout: &report::classic::Layout {
                            outputfile: h
                                .outputfile
                                .clone()
                                .unwrap_or_else(|| "coverage.html".into()),
                            title: h
                                .summarytitle
                                .clone()
                                .unwrap_or_else(|| "Coverage Summary".into()),
                            pod: !h.no_html_pod,
                            data: h.data,
                            unified: h.unified,
                            thresholds: [h.report_c0, h.report_c1, h.report_c2],
                        },
                    },
                )?;
                if !args.silent {
                    writeln!(out, "HTML output written to {}\ndone.", path.display())?;
                }
                page = Some(path);
            }
            "sonargeneric" => {
                // Devel::Cover::Report::SonarGeneric always writes
                // cover_db/sonar_generic.xml under the current directory,
                // whatever the database or -outputdir; nacre does the same
                // unless --outputdir is given.
                let pad = report::sonar::Padding::from_show(&show);
                let (xml, left_out) = report::sonar::generic(&cover, &files, pad);
                for f in &left_out {
                    // where Devel::Cover::Report::SonarGeneric dies with
                    // `Can't call method "items" on an undefined value`
                    // (printed as Perl would: file names hold bytes)
                    let msg =
                        format!("nacre: sonar_generic.xml: left out {f}: no statement data\n");
                    let _ = std::io::Write::write_all(
                        &mut std::io::stderr(),
                        &report::perl_print_bytes(&msg),
                    );
                }
                let path = match &args.outputdir {
                    Some(_) => PathBuf::from(&outputdir).join("sonar_generic.xml"),
                    None => {
                        fs::create_dir_all("cover_db").context("creating cover_db")?;
                        PathBuf::from("cover_db/sonar_generic.xml")
                    }
                };
                fs::write(&path, xml).with_context(|| format!("writing {}", path.display()))?;
            }
            "sonarsummary" => {
                let pad = report::sonar::Padding::from_show(&show);
                let wanted: Vec<String> = show
                    .iter()
                    .filter(|c| cover.collected.contains(*c))
                    .cloned()
                    .collect();
                let dc = nacre::cover::summary::calculate(
                    &cover,
                    &nacre::cover::summary::SummaryOptions {
                        criteria: wanted,
                        files: Some(files.clone()),
                        ignore_covered_err: args.ignore_covered_err,
                        pod,
                    },
                );
                let dc_total = |f: &str| {
                    dc.get(f)
                        .and_then(|c| c.get("total"))
                        .and_then(|c| c.percentage)
                        .map(|p| p.as_f64())
                };
                let table = report::sonar::summary(&cover, &files, pad, dc_total);
                out.write_all(&report::perl_print_bytes(&table))?;
            }
            other => anyhow::bail!("unknown report {other}"),
        }
        if args.launch {
            out.flush()?;
            match page {
                Some(path) => launch(&path),
                None => eprintln!("The launch option is not available for the {r} report."),
            }
        }
    }
    out.flush()?;
    if args.verbose {
        eprintln!(
            "nacre: read {} runs, {} files in {:.3}s (total {:.3}s)",
            diag.runs_read,
            cover.files.len(),
            t_load.as_secs_f64(),
            t0.elapsed().as_secs_f64()
        );
    }
    Ok(())
}

/// Open a page in the user's browser, without waiting for it.
fn launch(page: &Path) {
    let browser = std::env::var("BROWSER").ok().filter(|b| !b.is_empty());
    let default = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let browser = browser.as_deref().unwrap_or(default);
    let started = std::process::Command::new(browser)
        .arg(page)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .spawn();
    if let Err(e) = started {
        eprintln!("nacre: can't open {} with {browser}: {e}", page.display());
    }
}

fn do_merge(args: &MergeArgs) -> Result<()> {
    let t0 = Instant::now();
    let stats = nacre::cover::merge::merge_runs(&args.db.path(), args.dry_run)?;
    for f in &stats.changed_files {
        say!("Devel::Cover: Deleting old coverage for changed file {f}");
    }
    say!(
        "{} {} runs into {} in {:.3}s",
        if args.dry_run {
            "Would merge"
        } else {
            "Merged"
        },
        stats.runs_merged,
        args.db.path().join(nacre::cover::run::DB_FILE).display(),
        t0.elapsed().as_secs_f64()
    );
    Ok(())
}

/// Say so when a database's directory had other things in it.
fn note_left(db: &Path, others: usize) {
    if others > 0 {
        eprintln!(
            "nacre: {} has {others} other file{} in it, not deleted",
            db.display(),
            if others == 1 { "" } else { "s" }
        );
    }
}

fn do_delete(args: &DeleteArgs) -> Result<()> {
    // `cover` makes the first name absolute, and prints it so
    let first = args.dbs.first().map_or(Path::new("cover_db"), |d| d);
    let first = PathBuf::from(report::rel2abs(first)?);
    for db in std::iter::once(&first).chain(args.dbs.iter().skip(1)) {
        if !merge::is_valid(db) {
            if !args.silent {
                say!(
                    "Devel::Cover: {} is an invalid database - ignoring",
                    db.display()
                );
            }
            continue;
        }
        if db.exists() {
            if !args.silent {
                say!("Deleting database {}", db.display());
            }
            note_left(db, merge::delete_db(db)?);
        }
    }
    Ok(())
}

/// nacre's Perl modules in a temporary directory, removed on drop.
pub struct PerlLib(pub PathBuf, #[allow(dead_code)] tempfile::TempDir);

impl PerlLib {
    pub fn new() -> Result<Self> {
        let tmp = test_runner::private_dir("nacre-lib-")?;
        test_runner::write_perl_lib(tmp.path())?;
        // the real path, as Devel::Cover will record it (/var -> /private/var)
        let real = fs::canonicalize(tmp.path())?;
        Ok(PerlLib(real, tmp))
    }
}

/// The test files `run` selects, in order.
pub fn select_tests(run: &RunArgs) -> Result<Vec<PathBuf>> {
    let mut tests = match &run.test_list {
        Some(list) => fs::read_to_string(list)
            .with_context(|| format!("reading {}", list.display()))?
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(PathBuf::from)
            .collect(),
        None => {
            let roots = if run.tests.is_empty() {
                if !Path::new("t").exists() {
                    anyhow::bail!(
                        "there is no t directory here. Run nacre in the distribution's \
                         top directory, or name the tests to run"
                    );
                }
                vec![PathBuf::from("t")]
            } else {
                run.tests.clone()
            };
            // to a --runner they may be something other than files
            if let Some(p) = roots.iter().find(|p| run.runner.is_none() && !p.exists()) {
                anyhow::bail!("no such test file or directory: {}", p.display());
            }
            let found = test_runner::discover(&roots)?;
            if found.is_empty() {
                let names: Vec<_> = roots.iter().map(|p| p.display().to_string()).collect();
                anyhow::bail!("no tests: there are no *.t files in {}", names.join(", "));
            }
            found
        }
    };
    let all = tests.len();
    let skip = run
        .skip
        .iter()
        .map(|p| test_runner::Pattern::new(p))
        .collect::<Result<Vec<_>>>()?;
    tests.retain(|t| !skip.iter().any(|p| p.matches(t)));
    if tests.is_empty() {
        match &run.test_list {
            Some(list) if all == 0 => anyhow::bail!("no tests: {} names none", list.display()),
            _ => anyhow::bail!("no tests: --skip leaves out all {all}"),
        }
    }
    Ok(tests)
}

/// Devel::Cover puts blib/ before everything else on @INC when there is one,
/// whatever -l says, under `prove` too. If it isn't up to date, that is old
/// code being tested, and the tests may well pass. Returns what to say.
pub fn stale_blib(run: &RunArgs) -> Option<String> {
    let told = run.cover_options.as_deref().unwrap_or_default();
    if run.blib || told.contains("-blib") {
        return None;
    }
    let (built, source) = (Path::new("blib/lib"), Path::new("lib"));
    if !built.is_dir() {
        return None;
    }
    let mut stale: Vec<PathBuf> = Vec::new();
    let mut dirs = vec![PathBuf::new()];
    while let Some(dir) = dirs.pop() {
        for e in fs::read_dir(source.join(&dir)).ok()?.flatten() {
            let file = dir.join(e.file_name());
            let Ok(kind) = e.file_type() else { continue };
            if kind.is_dir() {
                dirs.push(file);
            } else if file.extension().is_some_and(|x| x == "pm" || x == "pl") {
                let (new, old) = (fs::read(source.join(&file)), fs::read(built.join(&file)));
                if matches!((new, old), (Ok(new), Ok(old)) if new != old) {
                    stale.push(source.join(file));
                }
            }
        }
    }
    stale.sort();
    let first = stale.first()?.display();
    let what = match stale.len() {
        1 => format!("{first} has"),
        2 => format!("{first} and another file have"),
        n => format!("{first} and {} others have", n - 1),
    };
    Some(format!(
        "nacre: warning: this tests the code in blib/, not in lib/, for Devel::Cover uses \
         blib/ when there is one, and {what} changed since it was built. \
         Build again (`make` or `./Build`), or add --cover-options=-blib,0 to test lib/"
    ))
}

/// Runner options from the command line (coverage off; callers set it).
pub fn test_options(run: &RunArgs, tests: Vec<PathBuf>, lib: &PerlLib) -> Result<TestOptions> {
    // Absolute, as prove and Devel::Cover make them: a test that chdirs still
    // finds its modules, and macOS's system perl refuses to load XS from a
    // relative path.
    let cwd = std::env::current_dir()?;
    let mut dirs: Vec<PathBuf> = Vec::new();
    if run.lib {
        dirs.push("lib".into());
    }
    if run.blib {
        dirs.push("blib/lib".into());
        dirs.push("blib/arch".into());
    }
    dirs.extend(run.include.iter().cloned());
    let switches: Vec<String> = dirs
        .iter()
        .map(|d| format!("-I{}", cwd.join(d).display()))
        .collect();
    let mut isolation = test_runner::Isolation::default();
    for p in &run.alone {
        isolation.alone.push(test_runner::Pattern::new(p)?);
    }
    for p in &run.serial {
        isolation.serial.push(test_runner::Pattern::new(p)?);
    }
    if let Some(f) = &run.isolation {
        isolation.read_file(f)?;
    }
    Ok(TestOptions {
        tests,
        jobs: run.jobs,
        perl: test_runner::find_perl(&run.perl, std::env::var_os("PATH").as_deref()),
        switches,
        cover_db: None,
        cover_options: run.cover_options.iter().map(|s| s.to_string()).collect(),
        nacre_lib: Some(lib.0.clone()),
        accel: false,
        check: None,
        batch: run.batch,
        isolation,
        runner: run.runner.clone(),
        tmpdir_per_job: run.tmpdir_per_job,
        timeout: run.timeout.map(std::time::Duration::from_secs_f64),
        retry_alone: !run.no_retry,
        mux_hook: run.mux_hook.clone(),
        per_test: run.per_test_runs,
        dir: std::env::current_dir()?,
        parts_dir: None,
    })
}

/// Per-test results and run statistics as JSON.
pub fn results_json(
    results: &[test_runner::TestResult],
    stats: &test_runner::RunStats,
) -> serde_json::Value {
    serde_json::json!({
        "stats": {
            "wall_seconds": stats.wall.as_secs_f64(),
            "cpu_user_seconds": stats.user,
            "cpu_sys_seconds": stats.sys,
            "max_rss_bytes": stats.max_rss,
            "processes": stats.processes,
            "jobs": stats.jobs,
            "retried_alone": stats.retried,
        },
        "tests": results.iter().map(|r| serde_json::json!({
            "test": r.test.display().to_string(),
            "ok": r.ok(),
            "job": r.job,
            "exit": r.exit,
            "signal": r.signal.map(signals::name),
            "skipped": r.skipped,
            "planned": r.planned,
            "passed": r.passed,
            "failed": r.failed,
            "timed_out": r.timed_out,
            "batch_failed": r.batch_failed,
            "seconds": r.duration.as_secs_f64(),
        })).collect::<Vec<_>>(),
    })
}

/// Tests that failed in a batch and passed on their own.
pub fn batch_sensitive(results: &[test_runner::TestResult]) -> Vec<&test_runner::TestResult> {
    results
        .iter()
        .filter(|r| r.batch_failed && r.ok())
        .collect()
}

/// An --isolation file putting these tests in processes of their own.
/// A list for --isolation of these tests, after what is in `old`.
pub fn isolation_file(tests: &[&test_runner::TestResult], old: Option<String>) -> String {
    let mut s = old.unwrap_or_else(|| {
        "# Tests that failed in a batch and passed on their own (nacre test --batch).\n\
         # Use with --isolation FILE.\n"
            .into()
    });
    if !s.is_empty() && !s.ends_with('\n') {
        s.push('\n');
    }
    for r in tests {
        let line = format!("alone {}", r.test.display());
        if !s.lines().any(|l| l.trim() == line) {
            s.push_str(&line);
            s.push('\n');
        }
    }
    s
}

pub fn fmt_bytes(b: u64) -> String {
    format!("{:.0} MB", b as f64 / 1e6)
}

fn do_test(args: &TestArgs) -> Result<ExitCode> {
    let tests = select_tests(&args.run)?;
    let db = std::env::current_dir()?.join(args.report.db.path());
    let lib = PerlLib::new()?;
    let mut topts = test_options(&args.run, tests.clone(), &lib)?;
    topts.cover_db = (!args.no_cover).then(|| db.clone());
    test_runner::preflight(&topts, ", or use --no-cover to run the tests without it")?;
    if !args.no_cover && !args.keep_db && db.exists() {
        if !merge::is_valid(&db) {
            anyhow::bail!(
                "{} has other things in it than a Devel::Cover database, so it won't be \
                 deleted to start afresh; choose another --db, or use --keep-db",
                db.display()
            );
        }
        note_left(&db, merge::delete_db(&db)?);
    }
    if !args.no_cover {
        topts.accel = !args.no_accel;
        if args.check_accel {
            fs::create_dir_all(&db)?;
            topts.check = Some(test_runner::CheckOptions {
                addon: "Devel::Nacre::Accel".into(),
                log: db.join("forkcheck.log"),
            });
        }
    }

    let stale = stale_blib(&args.run).filter(|_| !args.no_cover);
    if let Some(warning) = &stale {
        eprintln!("{warning}");
    }

    let width = tests
        .iter()
        .map(|t| t.display().to_string().len())
        .max()
        .unwrap_or(0)
        .min(70);
    let (results, stats) = test_runner::run(&topts, |r| {
        say!(
            "{:<width$} .. {} {:>6.2}s",
            r.test.display(),
            r.verdict(),
            r.duration.as_secs_f64(),
            width = width
        );
        if args.report.verbose && !r.ok() {
            say!("{}", r.output);
        } else if !r.ok() {
            signals::print(format_args!("{}", r.diagnostics(100)));
        }
        if r.batch_failed && args.report.verbose {
            say!("# its output in the batch:\n{}", r.batch_output);
        }
    })?;
    let failed: Vec<_> = results.iter().filter(|r| !r.ok()).collect();
    let skipped = results
        .iter()
        .filter(|r| r.ok() && r.skipped.is_some())
        .count();
    let opaque = results.iter().filter(|r| r.opaque).count();
    say!(
        "{} test files, {} {}failed{}; {} processes; {:.2}s wall, {:.2}s CPU, peak RSS {}",
        tests.len(),
        failed.len(),
        if opaque > 0 {
            "results (batches or files) "
        } else {
            ""
        },
        match skipped {
            0 => String::new(),
            n => format!(", {n} skipped"),
        },
        stats.processes,
        stats.wall.as_secs_f64(),
        stats.cpu(),
        fmt_bytes(stats.max_rss)
    );
    for f in &failed {
        say!("  failed: {}", f.test.display());
    }
    // again, if the first one is likely to have gone off the screen
    if let Some(warning) = stale.filter(|_| tests.len() > 20) {
        eprintln!("{warning}");
    }
    let sensitive = batch_sensitive(&results);
    if !sensitive.is_empty() {
        say!(
            "{} tests failed in a batch but passed on their own (batch-sensitive){}",
            sensitive.len(),
            if args.run.write_isolation.is_some() {
                ""
            } else {
                "; --write-isolation FILE lists them for --isolation"
            }
        );
        for r in &sensitive {
            say!("  batch-sensitive: {}", r.test.display());
        }
    }
    let ended: Vec<_> = results
        .iter()
        .filter_map(|r| Some((r, r.ended_batch.as_ref()?)))
        .collect();
    if !ended.is_empty() {
        say!(
            "{} tests ended their batch's process early, for what they load can't be undone{}",
            ended.len(),
            if args.report.verbose {
                ":"
            } else {
                " (-v lists them)"
            }
        );
        if args.report.verbose {
            for (r, why) in ended {
                say!("  {}: {why}", r.test.display());
            }
        }
    }
    if let Some(path) = &args.run.write_isolation {
        // add to a list that is there: it may be the one for --isolation,
        // with lines written by hand
        let old = match fs::read_to_string(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            r => Some(r.with_context(|| format!("reading {}", path.display()))?),
        };
        fs::write(path, isolation_file(&sensitive, old))
            .with_context(|| format!("writing {}", path.display()))?;
    }
    if let Some(path) = &args.results {
        fs::write(
            path,
            serde_json::to_string_pretty(&results_json(&results, &stats))?,
        )
        .with_context(|| format!("writing {}", path.display()))?;
    }
    if let Some(c) = &topts.check {
        let log = test_runner::CheckLog::read(&c.log);
        if log.off() {
            say!("accelerator check: {}", test_runner::ACCEL_OFF);
        } else {
            say!(
                "accelerator check: {} of {} processes identical{}",
                log.same,
                log.checked(),
                if log.different.is_empty() {
                    ""
                } else {
                    "; DIFFERENT:"
                }
            );
        }
        for d in &log.different {
            say!("  {d}");
        }
    }

    // nobody reads what comes next
    if signals::caught().is_some() {
        return Ok(ExitCode::FAILURE);
    }
    if !args.no_cover && !db.is_dir() {
        eprintln!("nacre: no test got as far as writing any coverage, so there is no report");
        return Ok(ExitCode::from(if failed.is_empty() { 2 } else { 1 }));
    }
    if !args.no_cover {
        let mut rargs = args.report.clone();
        rargs.db.db = Some(db);
        do_report(&rargs, &[])?;
    }
    Ok(if failed.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}
