//! `cover -test` and `cover -gcov`: run a distribution's own test command
//! under Devel::Cover, and bring in the coverage of its XS and C code.
//!
//! gcov does the counting for C, and Devel::Cover's `gcov2perl` turns its
//! output into runs in the database. nacre runs both, as `cover` does, so
//! the database is in whatever format Devel::Cover writes.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

use anyhow::{Context, Result};
use regex::Regex;

use crate::cover::run::perl_truthy;
use crate::report::files::glob;

/// Compiler and linker switches for a coverage run.
const GCOV_FLAGS: &str = "-fprofile-arcs -ftest-coverage";

/// What to collect, for [`run_tests`].
#[derive(Debug, Default)]
pub struct Collect<'a> {
    pub coverage: &'a [String],
    pub select: &'a [String],
    pub ignore: &'a [String],
    pub select_re: &'a [String],
    pub ignore_re: &'a [String],
}

/// What nacre needs to know about the perl on the path.
pub struct PerlConfig {
    pub make: String,
    /// gcc, or something that claims to be (clang does)
    pub gcc: bool,
}

pub fn perl_config() -> Result<PerlConfig> {
    let out = Command::new("perl")
        .args(["-MConfig", "-e"])
        .arg(r#"print join "\n", map $_ // "", @Config{qw(make gccversion)}"#)
        .output()
        .context("running perl")?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut lines = text.lines();
    Ok(PerlConfig {
        make: lines
            .next()
            .filter(|m| !m.is_empty())
            .unwrap_or("make")
            .into(),
        gcc: lines.next().is_some_and(perl_truthy),
    })
}

/// Run `./Build test` if there is a Build script, else `make test`, with
/// Devel::Cover writing to `db`. Returns the exit status.
pub fn run_tests(db: &str, collect: &Collect, make: &str, gcov: bool) -> Result<u8> {
    let test = test_command(make, gcov)?;
    if gcov {
        // so that they are compiled again, with the switches above
        let c = Regex::new(r"\.(xs|cc?|cpp|hh?|hpp)$").unwrap();
        let now = SystemTime::now();
        for f in walk(Path::new(".")) {
            if c.is_match(&f.to_string_lossy()) {
                if let Ok(f) = std::fs::File::options().append(true).open(&f) {
                    let _ = f.set_modified(now);
                }
            }
        }
    }
    let switches = perl_switches(db, collect);
    eprintln!("nacre: running {test}");
    let status = Command::new("sh")
        .args(["-c", &test])
        .env("HARNESS_PERL_SWITCHES", &switches)
        .env("PERL5OPT", &switches)
        .status()
        .with_context(|| format!("running {test}"))?;
    Ok(status.code().map_or(1, |c| c as u8))
}

fn test_command(make: &str, gcov: bool) -> Result<String> {
    if !Path::new("Build").exists() {
        let mut test = format!("{make} test");
        if gcov {
            test += &format!(" \"OPTIMIZE=-O0 {GCOV_FLAGS}\" \"OTHERLDFLAGS={GCOV_FLAGS}\"");
        }
        return Ok(test);
    }
    let mut test = "./Build test".to_string();
    if gcov {
        // Module::Build's own switches have to be repeated
        let out = Command::new("perl")
            .arg("-e")
            .arg(
                r#"my $p = do "./_build/build_params";
                   print join(" ", @{ ref $p && $p->[-1]{$_} || [] }), "\n"
                     for qw(extra_compiler_flags extra_linker_flags)"#,
            )
            .output()
            .context("running perl")?;
        let text = String::from_utf8_lossy(&out.stdout);
        let mut lines = text.lines().map(|l| {
            if l.is_empty() {
                String::new()
            } else {
                format!("{l} ")
            }
        });
        let c = lines.next().unwrap_or_default() + GCOV_FLAGS;
        let l = lines.next().unwrap_or_default() + &c;
        test += &format!(" --extra_compiler_flags=\"-O0 {c}\" --extra_linker_flags=\"{l}\"");
    }
    Ok(test)
}

/// The value of HARNESS_PERL_SWITCHES and PERL5OPT.
fn perl_switches(db: &str, collect: &Collect) -> String {
    let here = Path::new(".");
    let quoted = |globs: &[String]| -> Vec<String> {
        globs
            .iter()
            .flat_map(|g| glob(g, here))
            .map(|f| quotemeta(&f))
            .collect()
    };
    let mut s = format!("-MDevel::Cover=-db,{}", db.replace(' ', "\\ "));
    for c in collect.coverage {
        s += &format!(",-coverage,{c}");
    }
    for (option, res, globs) in [
        ("ignore", collect.ignore_re, collect.ignore),
        ("select", collect.select_re, collect.select),
    ] {
        for re in res.iter().chain(&quoted(globs)) {
            s += &format!(",-{option},{re}");
        }
    }
    match std::env::var("DEVEL_COVER_TEST_OPTS") {
        Ok(o) if perl_truthy(&o) => format!("{o} {s}"),
        _ => s,
    }
}

fn quotemeta(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii() && !c.is_ascii_alphanumeric() && c != '_' {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[derive(Debug, Default)]
pub struct Gcov<'a> {
    pub ignore_re: &'a [String],
    /// Run gcov in each file's directory.
    pub chdir: bool,
    /// Leave out files with absolute paths, i.e. perl's own.
    pub relative_only: bool,
}

/// Is there anything here for [`gcov`]: files the compiler left for it, or
/// its output?
pub fn has_gcov_data() -> bool {
    walk(Path::new("."))
        .iter()
        .any(|f| f.extension().is_some_and(|e| e == "gcno" || e == "gcov"))
}

/// Run gcov on the C and XS files compiled for it, and add all the .gcov
/// files there are to `db`.
pub fn gcov(db: &str, opts: &Gcov) -> Result<()> {
    let source = Regex::new(r"\.(xs|cc?|hh?)$").unwrap();
    let ignore = opts
        .ignore_re
        .iter()
        .map(|r| Regex::new(r).with_context(|| format!("bad regex {r:?}")))
        .collect::<Result<Vec<_>>>()?;
    for f in walk(Path::new(".")) {
        let path = f.to_string_lossy();
        if !source.is_match(&path) || !f.with_extension("gcno").exists() {
            continue;
        }
        let (Some(dir), Some(name)) = (f.parent(), f.file_name()) else {
            continue;
        };
        // with -gcov_chdir, `cover` sees only the name
        let seen = if opts.chdir {
            name.to_string_lossy()
        } else {
            path
        };
        if ignore.iter().any(|r| r.is_match(&seen)) {
            continue;
        }
        let mut c = Command::new("gcov");
        c.arg(if opts.relative_only { "-abcr" } else { "-abc" });
        if opts.chdir {
            c.current_dir(dir);
        } else {
            c.arg("-o").arg(dir);
        }
        run(c.arg(name));
    }

    // gcov names its output after the XS file where the C code says that is
    // its source, and then the C file's isn't wanted
    let from_c = Regex::new(r"\.(cc?|hh?)\.gcov$").unwrap();
    let found: Vec<PathBuf> = walk(Path::new("."))
        .into_iter()
        .filter(|f| f.extension().is_some_and(|e| e == "gcov"))
        .filter(|f| {
            let f = f.to_string_lossy();
            let xs = from_c.replace(&f, ".xs.gcov");
            xs == f || !Path::new(&*xs).exists()
        })
        .map(|f| f.strip_prefix(".").map(Path::to_path_buf).unwrap_or(f))
        .collect();
    if found.is_empty() {
        return Ok(());
    }
    let Some(gcov2perl) = find_gcov2perl() else {
        eprintln!("nacre: can't add gcov's coverage: Devel::Cover's gcov2perl isn't on the PATH");
        return Ok(());
    };
    let test_opts = std::env::var("DEVEL_COVER_TEST_OPTS").unwrap_or_default();
    run(Command::new("perl")
        .args(test_opts.split_whitespace())
        .arg(gcov2perl)
        .args(["-db", db])
        .args(found));
    Ok(())
}

/// Run a command, saying so, and carry on whatever comes of it.
fn run(c: &mut Command) {
    let words: Vec<String> = std::iter::once(c.get_program())
        .chain(c.get_args())
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let line = words.join(" ");
    eprintln!("nacre: running {line}");
    match c.status() {
        Ok(s) if !s.success() => eprintln!("nacre: {} failed: {s}", words[0]),
        Ok(_) => {}
        Err(e) => eprintln!("nacre: can't run {}: {e}", words[0]),
    }
}

/// `gcov2perl` from the PATH, or beside the real `cover`.
fn find_gcov2perl() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let on_path = |name: &str| {
        std::env::split_paths(&path)
            .map(|d| d.join(name))
            .find(|f| f.is_file())
    };
    on_path("gcov2perl").or_else(|| {
        let cover = on_path("cover")?.canonicalize().ok()?;
        Some(cover.with_file_name("gcov2perl")).filter(|f| f.is_file())
    })
}

/// Every file below `dir`, in order. Symbolic links aren't followed.
fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            files.extend(walk(&e.path()));
        } else {
            files.push(e.path());
        }
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switches_like_cover() {
        let s = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let (coverage, ignore, ignore_re) = (s(&["branch"]), s(&["a-b.pm"]), s(&["^t/"]));
        let c = Collect {
            coverage: &coverage,
            ignore: &ignore,
            ignore_re: &ignore_re,
            ..Default::default()
        };
        assert!(perl_switches("/my db", &c).ends_with(
            r"-MDevel::Cover=-db,/my\ db,-coverage,branch,-ignore,^t/,-ignore,a\-b\.pm"
        ));
    }
}
