//! `cover -report text`: a port of Devel::Cover::Report::Text.
//!
//! Output is built as bytes: source lines are copied verbatim (Perl reads
//! them without an encoding layer), and every other printed string goes
//! through [`perl_print_bytes`] one `print`/`printf` at a time, as Perl
//! decides per call whether it has to write UTF-8.

use std::collections::BTreeMap;
use std::path::Path;

use regex::bytes::Regex;

use super::{blame, perl_print_bytes};
use crate::cover::model::{Cover, FileCover, Names, Outcomes};
use crate::cover::run::perl_truthy;
use crate::cover::summary::{condition_count, err_chk, CRITERIA, CRITERIA_SHORT};
use crate::perlfmt::{gmtime, perl_str, sprintf};

pub struct TextOptions<'a> {
    /// Files to list, from `set_files`.
    pub files: &'a [String],
    /// Criteria to show (`-coverage`, else everything collected).
    pub show: &'a [String],
    pub ignore_covered_err: bool,
    /// Where relative file names are read from (the current directory).
    pub base: &'a Path,
    /// `-annotation git`
    pub git: bool,
}

/// One cell of coverage, as the report's criterion objects present it.
struct Cell {
    value: String,
    uncoverable: bool,
    error: bool,
}

pub(super) fn truthy(u: Option<&str>) -> bool {
    u.is_some_and(perl_truthy)
}

/// Branch::pad / Condition::pad: what calculate_summary leaves behind.
fn padded(o: &Outcomes, criterion: &str) -> Vec<u64> {
    let mut c = o.counts.clone();
    if criterion == "branch" {
        if c.is_empty() {
            c = vec![0, 0];
        }
    } else {
        let n = condition_count(o.type_.as_deref());
        if c.len() < n {
            c.resize(n, 0);
        }
    }
    c
}

pub(super) struct Outcome<'a> {
    o: &'a Outcomes,
    pub(super) counts: Vec<u64>,
}

impl<'a> Outcome<'a> {
    pub(super) fn new(o: &'a Outcomes, criterion: &str) -> Self {
        Outcome {
            o,
            counts: padded(o, criterion),
        }
    }
    pub(super) fn unc(&self, i: usize) -> Option<&str> {
        self.o.uncoverable.get(i).and_then(|u| u.as_deref())
    }
    fn uncoverable(&self) -> bool {
        self.o.uncoverable.iter().any(|u| truthy(u.as_deref()))
    }
    pub(super) fn errors(&self, ice: bool) -> usize {
        (0..self.counts.len())
            .filter(|&i| err_chk(self.counts[i] != 0, self.unc(i), ice))
            .count()
    }
    /// `sprintf "%3d", covered / total * 100`
    pub(super) fn percentage(&self) -> String {
        let t = self.counts.len();
        let covered = self.counts.iter().filter(|&&c| c != 0).count();
        let p = if t > 0 {
            covered as f64 / t as f64 * 100.0
        } else {
            0.0
        };
        format!("{:3}", p as i64)
    }
    /// The per-outcome columns: `(uncoverable($_) ? "-" : "") . (covered($_) || 0)`
    fn columns(&self) -> Vec<String> {
        (0..self.counts.len())
            .map(|i| {
                let dash = if truthy(self.unc(i)) { "-" } else { "" };
                format!("{dash}{}", self.counts[i])
            })
            .collect()
    }
}

fn cells_at(fc: &FileCover, criterion: &str, line: i64, ice: bool) -> Option<Vec<Cell>> {
    fn at<T>(lines: &Option<BTreeMap<i64, Vec<T>>>, line: i64) -> Option<&Vec<T>> {
        lines.as_ref().and_then(|l| l.get(&line))
    }
    let simple = |count: u64, value: String, unc: Option<&str>| Cell {
        value,
        uncoverable: truthy(unc),
        error: err_chk(count != 0, unc, ice),
    };
    Some(match criterion {
        "statement" => at(&fc.statement, line)?
            .iter()
            .map(|s| simple(s.count, s.count.to_string(), s.uncoverable.as_deref()))
            .collect(),
        "subroutine" => at(&fc.subroutine, line)?
            .iter()
            .map(|s| simple(s.count, s.count.to_string(), s.uncoverable.as_deref()))
            .collect(),
        "pod" => at(&fc.pod, line)?
            .iter()
            .map(|p| {
                let covered = u64::from(p.count != 0);
                simple(covered, covered.to_string(), p.uncoverable.as_deref())
            })
            .collect(),
        "time" => at(&fc.time, line)?
            .iter()
            .map(|t| Cell {
                value: t.to_string(),
                uncoverable: false,
                error: false,
            })
            .collect(),
        "branch" | "condition" => {
            let lines = if criterion == "branch" {
                &fc.branch
            } else {
                &fc.condition
            };
            at(lines, line)?
                .iter()
                .map(|o| {
                    let o = Outcome::new(o, criterion);
                    Cell {
                        value: o.percentage(),
                        uncoverable: o.uncoverable(),
                        error: o.errors(ice) > 0,
                    }
                })
                .collect()
        }
        _ => return None,
    })
}

fn print(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(&perl_print_bytes(s));
}

fn printf(out: &mut Vec<u8>, fmt: &str, args: &[&str]) {
    print(out, &sprintf(fmt, args));
}

fn print_runs(out: &mut Vec<u8>, cover: &Cover) {
    for r in &cover.runs {
        let field = |k: &str| r.fields.get(k).and_then(|v| v.as_ref());
        let s = |k: &str| field(k).map(perl_str).unwrap_or_default();
        let t = |k: &str| gmtime(field(k).map(crate::cover::run::value_num).unwrap_or(0.0));
        print(out, &format!("Run:          {}\n", s("run")));
        print(out, &format!("Perl version: {}\n", s("perl")));
        print(out, &format!("OS:           {}\n", s("OS")));
        print(out, &format!("Start:        {}\n", t("start")));
        print(out, &format!("Finish:       {}\n", t("finish")));
        print(out, "\n");
    }
}

fn shown<'a>(opts: &'a TextOptions) -> impl Iterator<Item = (&'static str, &'static str)> + 'a {
    CRITERIA
        .iter()
        .zip(CRITERIA_SHORT)
        .filter(|(c, _)| opts.show.iter().any(|s| s == *c))
        .map(|(c, s)| (*c, s))
}

fn print_statement(
    out: &mut Vec<u8>,
    file: &str,
    fc: Option<&FileCover>,
    names: Names,
    opts: &TextOptions,
) {
    print(out, &format!("{file}\n\n"));
    let crits: Vec<(&str, &str)> = shown(opts).collect();
    let mut fmt = String::from("%-5s %3s ");
    let mut args = vec!["line", "err"];
    let blame_columns: &[(&str, usize)] = if opts.git { &blame::COLUMNS } else { &[] };
    for (heading, width) in blame_columns {
        fmt.push_str(&format!("%-{width}s "));
        args.push(heading);
    }
    for (_, short) in &crits {
        fmt.push_str("%6s ");
        args.push(short);
    }
    fmt.push_str("  %s\n");
    args.push("code");
    printf(out, &fmt, &args);
    // Everything before the code column; the code itself is raw bytes.
    let prefix_fmt = &fmt[..fmt.len() - "%s\n".len()];

    // For a non-ASCII name in a JSON database this is not the real file, so,
    // like `cover`, we fail to open it (see `Names`).
    let path = names.path(opts.base, file);
    let src = match std::fs::read(&path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Unable to open {file}: {e}");
            return;
        }
    };
    let ice = opts.ignore_covered_err;
    let use_autoloader = Regex::new(r"(?-u)use\s+AutoLoader").unwrap();
    let mut autoloader = false;
    let mut lines: Vec<&[u8]> = src.split_inclusive(|&b| b == b'\n').collect();
    for l in lines.iter_mut() {
        if l.last() == Some(&b'\n') {
            *l = &l[..l.len() - 1];
        }
    }

    let mut blamed = Vec::new();
    if opts.git && !lines.is_empty() {
        print(
            out,
            &format!("cover: Getting git annotation information for {file}\n"),
        );
        blamed = blame::blame(opts.base, &names.path(Path::new(""), file), file);
    }

    'line: for (i, l) in lines.iter().enumerate() {
        let n = i as i64 + 1;
        autoloader = autoloader || use_autoloader.is_match(l);
        let mut cells: Vec<std::collections::VecDeque<Cell>> = crits
            .iter()
            .map(|(c, _)| {
                fc.and_then(|fc| cells_at(fc, c, n, ice))
                    .unwrap_or_default()
                    .into()
            })
            .collect();
        let mut first = true;
        loop {
            let mut row: Vec<String> = vec![
                if first { n.to_string() } else { String::new() },
                String::new(),
            ];
            for (a, (_, width)) in blame_columns.iter().enumerate() {
                let text = blamed.get(i).filter(|_| first).map_or("", |b| &b[a]);
                row.push(text.chars().take(*width).collect());
            }
            let mut error = false;
            let mut more = false;
            for q in cells.iter_mut() {
                let o = q.pop_front();
                more = more || !q.is_empty();
                let mut value = String::new();
                if let Some(o) = o {
                    value = o.value;
                    if o.uncoverable {
                        value.insert(0, '-');
                    }
                    if o.error {
                        value.insert(0, '*');
                        error = true;
                    }
                }
                row.push(value);
            }
            if error {
                row[1] = "***".into();
            }
            let args: Vec<&str> = row.iter().map(String::as_str).collect();
            print(out, &sprintf(prefix_fmt, &args));
            if first {
                out.extend_from_slice(l);
            }
            out.push(b'\n');
            if first && !autoloader && (l.starts_with(b"__END__") || l.starts_with(b"__DATA__")) {
                break 'line;
            }
            first = false;
            if !more {
                break;
            }
        }
    }
    print(out, "\n\n");
}

fn print_branches(out: &mut Vec<u8>, fc: &FileCover, ice: bool) {
    let Some(branches) = &fc.branch else { return };
    print(out, "Branches\n--------\n\n");
    let tpl = "%-5s %3s %6s %6s %6s   %s\n";
    printf(out, tpl, &["line", "err", "%", "true", "false", "branch"]);
    printf(
        out,
        tpl,
        &["-----", "---", "------", "------", "------", "------"],
    );
    for (line, list) in branches {
        for (n, b) in list.iter().enumerate() {
            let o = Outcome::new(b, "branch");
            let loc = if n == 0 {
                line.to_string()
            } else {
                String::new()
            };
            let pct = format!(
                "{}{}",
                if o.uncoverable() { "-" } else { "" },
                o.percentage()
            );
            let cols = o.columns();
            let mut args: Vec<&str> = vec![&loc, if o.errors(ice) > 0 { "***" } else { "" }, &pct];
            args.extend(cols.iter().map(String::as_str));
            args.push(b.text.as_deref().unwrap_or(""));
            printf(out, tpl, &args);
        }
    }
    print(out, "\n\n");
}

pub(super) fn headers(type_: Option<&str>) -> &'static [&'static str] {
    match type_ {
        Some("and_2") | Some("or_2") => &["l", "!l"],
        Some("and_3") => &["!l", "l&&!r", "l&&r"],
        Some("or_3") => &["l", "!l&&r", "!l&&!r"],
        Some("xor_4") => &["l&&r", "l&&!r", "!l&&r", "!l&&!r"],
        _ => &[],
    }
}

pub(super) fn condition_text(c: &Outcomes) -> String {
    format!(
        "{} {} {}",
        c.left.as_deref().unwrap_or(""),
        c.op.as_deref().unwrap_or(""),
        c.right.as_deref().unwrap_or("")
    )
}

fn print_conditions(out: &mut Vec<u8>, fc: &FileCover, ice: bool) {
    let Some(conditions) = &fc.condition else {
        return;
    };
    let mut by_type: BTreeMap<String, Vec<(&Outcomes, String)>> = BTreeMap::new();
    for (line, list) in conditions {
        let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
        for c in list {
            let t = c.type_.as_deref().unwrap_or("");
            let k = seen.entry(t).or_default();
            let loc = if *k == 0 {
                line.to_string()
            } else {
                String::new()
            };
            *k += 1;
            by_type.entry(t.to_string()).or_default().push((c, loc));
        }
    }
    print(out, "Conditions\n----------\n\n");
    for (type_, list) in &by_type {
        let hs = headers(Some(type_));
        let tpl = format!("%-5s %3s %6s {}  %s\n", "%6s ".repeat(hs.len()));
        print(out, &format!("{} conditions\n\n", type_.replace('_', " ")));
        let mut h: Vec<&str> = vec!["line", "err", "%"];
        h.extend(hs);
        h.push("expr");
        printf(out, &tpl, &h);
        let mut h: Vec<&str> = vec!["-----", "---"];
        h.extend(std::iter::repeat_n("------", hs.len() + 1));
        h.push("----");
        printf(out, &tpl, &h);
        for (c, loc) in list {
            let o = Outcome::new(c, "condition");
            let pct = format!(
                "{}{}",
                if o.uncoverable() { "-" } else { "" },
                o.percentage()
            );
            let cols = o.columns();
            let text = condition_text(c);
            let mut args: Vec<&str> = vec![loc, if o.errors(ice) > 0 { "***" } else { "" }, &pct];
            args.extend(cols.iter().map(String::as_str));
            args.push(&text);
            printf(out, &tpl, &args);
        }
        print(out, "\n");
    }
    print(out, "\n");
}

fn print_subroutines(out: &mut Vec<u8>, file: &str, fc: &FileCover, show_pod: bool) {
    let Some(subs) = &fc.subroutine else { return };
    let pods = if show_pod { fc.pod.as_ref() } else { None };
    let len = |s: &str| s.chars().count();
    let (mut maxh, mut maxc, mut maxp, mut maxs) = (8, 5, 3, 10);
    // covered/uncovered -> name -> rows of [count, (pod), location]
    let mut rows: BTreeMap<&str, BTreeMap<String, Vec<Vec<String>>>> = BTreeMap::new();
    for (line, list) in subs {
        let mut d = pods.and_then(|p| p.get(line)).map(|v| v.iter());
        for sub in list {
            let h = format!("{file}:{line}");
            let c = format!(
                "{}{}",
                if truthy(sub.uncoverable.as_deref()) {
                    "-"
                } else {
                    ""
                },
                sub.count
            );
            let p = match d.as_mut().and_then(|d| d.next()) {
                Some(e) => format!(
                    "{}{}",
                    if truthy(e.uncoverable.as_deref()) {
                        "-"
                    } else {
                        ""
                    },
                    u64::from(e.count != 0)
                ),
                None => String::new(),
            };
            let s = sub.name.clone().unwrap_or_default();
            maxh = maxh.max(len(&h));
            maxc = maxc.max(len(&c));
            if perl_truthy(&p) {
                maxp = maxp.max(len(&p));
            }
            maxs = maxs.max(len(&s));
            let mut row = vec![c];
            if pods.is_some() {
                row.push(p);
            }
            row.push(h);
            rows.entry(if sub.count != 0 {
                "covered"
            } else {
                "uncovered"
            })
            .or_default()
            .entry(s)
            .or_default()
            .push(row);
        }
    }
    let mut tpl = format!("%-{maxs}s %{maxc}s ");
    if pods.is_some() {
        tpl.push_str(&format!("%{maxp}s "));
    }
    tpl.push_str(&format!("%-{maxh}s\n"));
    for (type_, names) in &rows {
        let title = format!("{}{}", type_[..1].to_uppercase(), &type_[1..]);
        print(out, &format!("{title} Subroutines\n"));
        print(out, &format!("{}\n\n", "-".repeat(12 + type_.len())));
        let mut h = vec!["Subroutine", "Count"];
        if pods.is_some() {
            h.push("Pod");
        }
        h.push("Location");
        printf(out, &tpl, &h);
        let (ds, dc, dp, dh) = (
            "-".repeat(maxs),
            "-".repeat(maxc),
            "-".repeat(maxp),
            "-".repeat(maxh),
        );
        let mut h = vec![ds.as_str(), dc.as_str()];
        if pods.is_some() {
            h.push(&dp);
        }
        h.push(&dh);
        printf(out, &tpl, &h);
        for (name, list) in names {
            let mut list: Vec<&Vec<String>> = list.iter().collect();
            // stable, by "file:line" as a string
            list.sort_by(|a, b| a.last().cmp(&b.last()));
            for row in list {
                let mut args = vec![name.as_str()];
                args.extend(row.iter().map(String::as_str));
                printf(out, &tpl, &args);
            }
        }
        print(out, "\n");
    }
    print(out, "\n");
}

/// The whole report, as the bytes `cover -report text` writes to stdout.
pub fn report(cover: &Cover, opts: &TextOptions) -> Vec<u8> {
    let mut out = Vec::new();
    print_runs(&mut out, cover);
    let show = |c: &str| opts.show.iter().any(|s| s == c);
    let ice = opts.ignore_covered_err;
    for file in opts.files {
        let fc = cover.files.get(file);
        if show("statement") {
            print_statement(&mut out, file, fc, cover.names, opts);
        }
        let Some(fc) = fc else { continue };
        if show("branch") {
            print_branches(&mut out, fc, ice);
        }
        if show("condition") {
            print_conditions(&mut out, fc, ice);
        }
        if show("subroutine") || show("pod") {
            print_subroutines(&mut out, file, fc, show("pod"));
        }
    }
    out
}
