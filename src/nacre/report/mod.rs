//! Reports compatible with Devel::Cover's.

mod blame;
pub mod classic;
pub mod compilation;
pub mod editor;
mod entities;
pub mod files;
pub mod html;
mod notes;
pub mod sonar;
pub mod text;
pub mod truth_table;

use std::collections::BTreeMap;
use std::fmt::Write;

use crate::cover::model::Cover;
use crate::cover::summary::{self, Counts, Summary, SummaryOptions, CRITERIA, CRITERIA_SHORT};
use crate::perlfmt::{to_pretty, Json, Num};

/// `cover -report json`: `{ runs: [...], summary: {...} }`, pretty and with
/// sorted keys like Devel::Cover::Report::Json writes it.
pub fn json(cover: &Cover, ignore_covered_err: bool, pod: bool) -> String {
    // Report::Json: all criteria except path and time.
    let opts = SummaryOptions {
        criteria: ["statement", "branch", "condition", "subroutine", "pod"]
            .map(String::from)
            .to_vec(),
        files: None,
        ignore_covered_err,
        pod,
    };
    let s = summary::calculate(cover, &opts);
    let runs = cover
        .runs
        .iter()
        .map(|r| {
            Json::Obj(
                r.fields
                    .iter()
                    .map(|(k, v)| {
                        (
                            k.to_string(),
                            v.as_ref().map(Json::from).unwrap_or(Json::Null),
                        )
                    })
                    .collect(),
            )
        })
        .collect();
    let mut top = BTreeMap::new();
    top.insert("runs".to_string(), Json::Arr(runs));
    top.insert("summary".to_string(), summary_json(&s));
    to_pretty(&Json::Obj(top))
}

pub fn summary_json(s: &Summary) -> Json {
    Json::Obj(
        s.iter()
            .map(|(file, crits)| {
                (
                    file.clone(),
                    Json::Obj(
                        crits
                            .iter()
                            .map(|(c, counts)| (c.clone(), counts_json(counts)))
                            .collect(),
                    ),
                )
            })
            .collect(),
    )
}

fn counts_json(c: &Counts) -> Json {
    let mut o = BTreeMap::new();
    let mut put = |k: &str, v: Option<i64>| {
        if let Some(v) = v {
            o.insert(k.to_string(), Json::Num(Num::Int(v)));
        }
    };
    put("total", c.total);
    put("covered", c.covered);
    put("uncoverable", c.uncoverable);
    put("error", c.error);
    if let Some(p) = c.percentage {
        o.insert("percentage".to_string(), Json::Num(p));
    }
    Json::Obj(o)
}

/// Options for the summary table.
#[derive(Debug, Clone, Default)]
pub struct TableOptions<'a> {
    /// `-coverage`: criteria to show (only collected ones are). Empty means
    /// everything collected.
    pub coverage: &'a [String],
    /// Files to summarise (`set_files`); empty means all of them.
    pub files: &'a [String],
    pub ignore_covered_err: bool,
    pub pod: bool,
    /// Terminal width; `cover` uses 80 when stdout is not a tty.
    pub width: usize,
}

/// The summary table `cover` prints (Devel::Cover::DB::print_summary).
pub fn text_summary(cover: &Cover, t: &TableOptions) -> String {
    let collected: Vec<String> = cover.collected.iter().cloned().collect();
    let wanted: Vec<String> = if t.coverage.is_empty() {
        collected.clone()
    } else {
        t.coverage
            .iter()
            .filter(|c| collected.contains(c))
            .cloned()
            .collect()
    };
    let mut shown: Vec<&str> = CRITERIA
        .iter()
        .copied()
        .filter(|c| wanted.iter().any(|x| x == c))
        .collect();
    if !shown.is_empty() {
        shown.push("total");
    }
    let n = shown.len();
    let opts = SummaryOptions {
        criteria: wanted,
        files: if t.files.is_empty() {
            None
        } else {
            Some(t.files.to_vec())
        },
        ignore_covered_err: t.ignore_covered_err,
        pod: t.pod,
    };
    let width = t.width;
    let s = summary::calculate(cover, &opts);

    let fmt_pct = |file: &str, crit: &str| -> String {
        match s
            .get(file)
            .and_then(|f| f.get(crit))
            .and_then(|c| c.percentage)
        {
            Some(p) => chopped(p.as_f64()),
            None => "n/a".to_string(),
        }
    };

    let mut files: Vec<&str> = s
        .keys()
        .map(|k| k.as_str())
        .filter(|k| *k != "Total")
        .collect();
    files.push("Total");
    let max = files
        .iter()
        .map(|f| f.chars().count())
        .max()
        .unwrap_or(0)
        .max(5);
    let mut fw = width as i64 - n as i64 * 7 - 3;
    if (max as i64) < fw {
        fw = max as i64;
    }
    let fw = fw.max(0) as usize;

    let mut out = String::new();
    let row = |out: &mut String, first: &str, cols: &[String]| {
        let _ = write!(out, "{:<fw$}", first, fw = fw);
        for c in cols {
            let _ = write!(out, " {:>6}", c);
        }
        out.push('\n');
    };
    let sep: Vec<String> = vec!["------".to_string(); n];
    let headers: Vec<String> = CRITERIA
        .iter()
        .zip(CRITERIA_SHORT)
        .filter(|(c, _)| shown.contains(c))
        .map(|(_, s)| s.to_string())
        .chain(if n > 0 {
            Some("total".to_string())
        } else {
            None
        })
        .collect();
    row(&mut out, &"-".repeat(fw), &sep);
    row(&mut out, "File", &headers);
    row(&mut out, &"-".repeat(fw), &sep);
    for f in &files {
        let cols: Vec<String> = shown.iter().map(|c| fmt_pct(f, c)).collect();
        row(&mut out, &trimmed_file(f, fw), &cols);
    }
    row(&mut out, &"-".repeat(fw), &sep);
    out.push_str("\n\n");
    out
}

/// A percentage as `cover` shows it: two decimals, then the last chopped off
/// rather than rounded.
pub(crate) fn chopped(p: f64) -> String {
    let mut x = format!("{p:5.2}");
    x.pop();
    x
}

/// The bytes Perl writes when printing `s` to a handle with no encoding
/// layer: characters below 256 as single bytes, otherwise UTF-8 (with a
/// "Wide character" warning). Devel::Cover stores non-ASCII file names
/// double-encoded, and printing them this way is what undoes it on screen.
pub fn perl_print_bytes(s: &str) -> Vec<u8> {
    if s.chars().all(|c| (c as u32) < 256) {
        s.chars().map(|c| c as u8).collect()
    } else {
        s.as_bytes().to_vec()
    }
}

/// Devel::Cover::DB::trimmed_file: replace the start with "..." to fit.
fn trimmed_file(f: &str, len: usize) -> String {
    let chars: Vec<char> = f.chars().collect();
    if chars.len() > len && len >= 3 {
        let keep = len - 3;
        format!(
            "...{}",
            chars[chars.len() - keep..].iter().collect::<String>()
        )
    } else {
        f.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::trimmed_file;

    #[test]
    fn trims_like_devel_cover() {
        // substr $f, 0, 3 - $len, "..." with $len = 10
        assert_eq!(trimmed_file("lib/Some/Long/Module.pm", 10), "...dule.pm");
        assert_eq!(trimmed_file("short.pm", 10), "short.pm");
    }
}

/// `cover -coverage ...`: comma separated, abbreviations as printed in the
/// table (stmt, bran, cond, sub), `default` for everything, and `-x` to
/// exclude. An empty result means "everything collected".
pub fn parse_coverage(args: &[String]) -> anyhow::Result<Vec<String>> {
    const ABBREV: [(&str, &str); 4] = [
        ("stmt", "statement"),
        ("bran", "branch"),
        ("cond", "condition"),
        ("sub", "subroutine"),
    ];
    const ALLOWED: [&str; 6] = [
        "statement",
        "branch",
        "condition",
        "subroutine",
        "time",
        "pod",
    ];
    // split /,/, join ",", @coverage   (trailing empty fields dropped)
    let joined = args.join(",");
    let mut fields: Vec<&str> = joined.split(',').collect();
    while fields.last() == Some(&"") {
        fields.pop();
    }
    let mut set: std::collections::BTreeSet<String> =
        fields.into_iter().map(String::from).collect();
    if set.remove("default") {
        set.extend(ALLOWED.iter().map(|s| s.to_string()));
    }
    for (abbr, full) in ABBREV {
        if set.remove(abbr) {
            set.insert(full.to_string());
        }
        if set.remove(&format!("-{abbr}")) {
            set.insert(format!("-{full}"));
        }
    }
    for k in set.clone() {
        if let Some(pos) = k.strip_prefix('-') {
            set.remove(&k);
            set.remove(pos);
        }
    }
    for c in &set {
        if !ALLOWED.contains(&c.as_str()) {
            anyhow::bail!("Unrecognised -coverage: {c}");
        }
    }
    Ok(set.into_iter().collect())
}

/// `File::Spec->rel2abs`: join onto the (physical) cwd and canonpath,
/// which tidies `//`, `/./` and a trailing `/` but keeps `..`.
pub fn rel2abs(p: &std::path::Path) -> std::io::Result<String> {
    let s = p.to_string_lossy();
    let joined = if s.starts_with('/') {
        s.into_owned()
    } else {
        format!("{}/{}", std::env::current_dir()?.to_string_lossy(), s)
    };
    Ok(canonpath(&joined))
}

/// File::Spec::Unix::canonpath
pub fn canonpath(path: &str) -> String {
    use regex::Regex;
    let mut p = Regex::new("/{2,}")
        .unwrap()
        .replace_all(path, "/")
        .into_owned();
    p = Regex::new(r"(?:/\.)+(?:/|\z)")
        .unwrap()
        .replace_all(&p, "/")
        .into_owned();
    if p != "./" {
        p = Regex::new(r"^(?:\./)+")
            .unwrap()
            .replace(&p, "")
            .into_owned();
    }
    p = Regex::new(r"^/(?:\.\./)+")
        .unwrap()
        .replace(&p, "/")
        .into_owned();
    if p == "/.." {
        p = "/".into();
    }
    if p != "/" && p.ends_with('/') {
        p.pop();
    }
    p
}

#[cfg(test)]
mod cover_opts_tests {
    use super::*;

    fn cov(a: &[&str]) -> Vec<String> {
        parse_coverage(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap()
    }

    #[test]
    fn coverage_like_cover() {
        assert_eq!(cov(&["stmt,bran"]), ["branch", "statement"]);
        assert_eq!(
            cov(&["default,-time", "-pod"]),
            ["branch", "condition", "statement", "subroutine"]
        );
        assert!(cov(&[]).is_empty());
        assert!(parse_coverage(&["path".into()]).is_err());
    }

    #[test]
    fn canonpath_like_file_spec() {
        assert_eq!(canonpath("/a//b/./c/"), "/a/b/c");
        assert_eq!(canonpath("/a/../b"), "/a/../b");
        assert_eq!(canonpath("/x/./"), "/x");
    }
}
