//! `testrules.yml`: which tests `prove` runs one after another, and in which
//! order (TAP::Parser::Scheduler, "Rules data structure"). prove's own
//! scheduler reads the file and says which test each rule is for, so nacre
//! takes the order from it. Without such a file, no perl is run for this.

use std::ffi::OsStr;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{bail, Context, Result};
use serde_json::Value;

/// What to run, as TAP::Parser::Scheduler has it.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// A test, by its index.
    Test(usize),
    /// Lists that can run at the same time; the steps of a list run one
    /// after another.
    Par(Vec<Vec<Step>>),
}

const SCHEDULE: &str = r#"
use strict; use warnings;
my $file = shift;
for my $module (qw( CPAN::Meta::YAML TAP::Parser::Scheduler )) {
  next if eval "require $module; 1";
  print STDERR "$module is not installed";
  exit 3;
}
my @tests = do { local $/; split /\0/, <STDIN> };
open my $h, "<:encoding(UTF-8)", $file or die "$!\n";
my $yaml = CPAN::Meta::YAML->read_string(do { local $/; <$h> }) or die CPAN::Meta::YAML->errstr, "\n";
# a test's description is its index
my $schedule = TAP::Parser::Scheduler->new(
  tests => [ map { [ $tests[$_], $_ ] } 0 .. $#tests ], rules => $yaml->[0] )->{schedule};
sub show {
  my ($s) = @_;
  return $s->description unless ref $s eq "ARRAY";
  "[" . join(",", map { "[" . join(",", map { show($_) } @$_) . "]" } @$s) . "]";
}
print show($schedule);
"#;

/// The file prove would read, if there is one.
fn find(dir: &Path, from_env: Option<&OsStr>) -> Option<PathBuf> {
    let names = match from_env {
        Some(f) => vec![f],
        None => vec![OsStr::new("testrules.yml"), OsStr::new("t/testrules.yml")],
    };
    let mut files = names.into_iter().map(|f| dir.join(f));
    files.find(|f| f.is_file())
}

/// The order that the rules file in `dir` asks for, if there is one.
pub fn load(perl: &OsStr, dir: &Path, tests: &[PathBuf]) -> Result<Option<Step>> {
    let env = std::env::var_os("HARNESS_RULESFILE");
    let Some(file) = find(dir, env.as_deref()) else {
        return Ok(None);
    };
    if tests.is_empty() {
        return Ok(None);
    }
    let mut child = Command::new(perl)
        .args(["-e", SCHEDULE])
        .arg(&file)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("running {}", perl.to_string_lossy()))?;
    let names: Vec<&[u8]> = tests
        .iter()
        .map(|t| {
            let t = t.as_os_str().as_bytes();
            t.strip_prefix(b"./").unwrap_or(t)
        })
        .collect();
    // it can end without reading them; what it says tells why
    let _ = child.stdin.take().unwrap().write_all(&names.join(&0));
    let out = child.wait_with_output()?;
    let said = String::from_utf8_lossy(&out.stderr);
    if out.status.code() == Some(3) {
        eprintln!("nacre: {} is not followed: {said}", file.display());
        return Ok(None);
    }
    if !out.status.success() {
        bail!("{}: {}", file.display(), said.trim());
    }
    let schedule = serde_json::from_slice(&out.stdout)
        .ok()
        .and_then(|v| step(&v, tests.len()))
        .with_context(|| format!("{}: can't tell the order it asks for", file.display()))?;
    Ok(Some(schedule))
}

fn step(v: &Value, tests: usize) -> Option<Step> {
    match v {
        Value::Array(lists) => lists
            .iter()
            .map(|l| l.as_array()?.iter().map(|s| step(s, tests)).collect())
            .collect::<Option<_>>()
            .map(Step::Par),
        _ => {
            let i = v.as_u64()? as usize;
            (i < tests).then_some(Step::Test(i))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedules() {
        let v = serde_json::from_str("[[[[2,0]],[[1],[3]]]]").unwrap();
        let t = Step::Test;
        let want = Step::Par(vec![vec![
            Step::Par(vec![vec![t(2), t(0)]]),
            Step::Par(vec![vec![t(1)], vec![t(3)]]),
        ]]);
        assert_eq!(step(&v, 4), Some(want));
        assert_eq!(step(&v, 3), None);
    }

    #[test]
    fn which_file() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        assert_eq!(find(d, None), None);
        std::fs::create_dir(d.join("t")).unwrap();
        std::fs::write(d.join("t/testrules.yml"), "").unwrap();
        assert_eq!(find(d, None), Some(d.join("t/testrules.yml")));
        std::fs::write(d.join("testrules.yml"), "").unwrap();
        assert_eq!(find(d, None), Some(d.join("testrules.yml")));
        // prove looks for no other file then
        assert_eq!(find(d, Some(OsStr::new("none.yml"))), None);
    }
}
