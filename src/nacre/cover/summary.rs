//! Per-file and total coverage summaries: a port of
//! `Devel::Cover::DB::calculate_summary` and the criterion classes'
//! `calculate_summary` / `calculate_percentage`.
//!
//! Details that matter for byte-identical output:
//! * statement/subroutine only create `covered`/`uncoverable`/`error` keys
//!   when they first count something; branch/condition always add all four;
//! * percentages are `100 - error * 100 / total`, kept as integers when the
//!   division is exact (Perl IV) and `%.15g` doubles otherwise;
//! * `time` is a share of the total time, not a coverage percentage.

use std::collections::BTreeMap;

use super::model::{Cover, FileCover, Outcomes};
use super::run::perl_truthy;
use crate::perlfmt::Num;

/// Criteria in Devel::Cover's order (`@Devel::Cover::DB::Criteria`).
pub const CRITERIA: [&str; 7] = [
    "statement",
    "branch",
    "path",
    "condition",
    "subroutine",
    "pod",
    "time",
];
pub const CRITERIA_SHORT: [&str; 7] = ["stmt", "bran", "path", "cond", "sub", "pod", "time"];

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Counts {
    pub total: Option<i64>,
    pub covered: Option<i64>,
    pub uncoverable: Option<i64>,
    pub error: Option<i64>,
    pub percentage: Option<Num>,
}

/// file (or "Total") -> criterion (or "total") -> counts
pub type Summary = BTreeMap<String, BTreeMap<String, Counts>>;

#[derive(Debug, Clone, Default)]
pub struct SummaryOptions {
    /// Criteria to include (e.g. collected ones). `total` is implied.
    pub criteria: Vec<String>,
    /// Restrict to these files (None = all).
    pub files: Option<Vec<String>>,
    /// `cover -ignore_covered_err`
    pub ignore_covered_err: bool,
    /// Pod::Coverage available to the reporting process. Devel::Cover only
    /// summarises pod when it can load Pod::Coverage.
    pub pod: bool,
}

#[derive(Clone, Copy)]
enum Key {
    Total,
    Covered,
    Uncoverable,
    Error,
}

struct Acc<'a> {
    s: &'a mut Summary,
    file: &'a str,
}

impl Acc<'_> {
    fn aggregate(&mut self, criterion: &str, key: Key, t: i64) {
        for (f, c) in [
            (self.file, criterion),
            (self.file, "total"),
            ("Total", criterion),
            ("Total", "total"),
        ] {
            let counts = self
                .s
                .entry(f.to_string())
                .or_default()
                .entry(c.to_string())
                .or_default();
            let slot = match key {
                Key::Total => &mut counts.total,
                Key::Covered => &mut counts.covered,
                Key::Uncoverable => &mut counts.uncoverable,
                Key::Error => &mut counts.error,
            };
            *slot = Some(slot.unwrap_or(0) + t);
        }
    }
}

fn truthy(s: &Option<String>) -> bool {
    s.as_deref().is_some_and(perl_truthy)
}

/// `Devel::Cover::Criterion::err_chk`
pub fn err_chk(covered: bool, uncoverable: Option<&str>, ignore_covered_err: bool) -> bool {
    let unc = uncoverable.is_some_and(perl_truthy);
    if ignore_covered_err || uncoverable == Some("ignore_covered_err") {
        !(covered || unc)
    } else {
        !(covered ^ unc)
    }
}

/// Number of outcomes for a condition type (Condition_*::count).
pub fn condition_count(type_: Option<&str>) -> usize {
    match type_ {
        Some("and_2") | Some("or_2") => 2,
        Some("and_3") | Some("or_3") => 3,
        Some("xor_4") => 4,
        _ => 0,
    }
}

fn summarise_outcomes(acc: &mut Acc, criterion: &str, o: &Outcomes, ignore_covered_err: bool) {
    let mut counts = o.counts.clone();
    if criterion == "branch" {
        if counts.is_empty() {
            counts = vec![0, 0];
        }
    } else {
        let n = condition_count(o.type_.as_deref());
        if counts.len() < n {
            counts.resize(n, 0);
        }
    }
    let total = counts.len() as i64;
    let uncoverable = o.uncoverable.iter().filter(|u| truthy(u)).count() as i64;
    let covered = counts.iter().filter(|&&c| c != 0).count() as i64;
    let error = (0..counts.len())
        .filter(|&i| {
            let unc = o.uncoverable.get(i).and_then(|u| u.as_deref());
            err_chk(counts[i] != 0, unc, ignore_covered_err)
        })
        .count() as i64;
    acc.aggregate(criterion, Key::Total, total);
    acc.aggregate(criterion, Key::Uncoverable, uncoverable);
    acc.aggregate(criterion, Key::Covered, covered);
    acc.aggregate(criterion, Key::Error, error);
}

fn summarise_simple(
    acc: &mut Acc,
    criterion: &str,
    count: u64,
    unc: &Option<String>,
    ignore_covered_err: bool,
) {
    let covered = count != 0;
    acc.aggregate(criterion, Key::Total, 1);
    if truthy(unc) {
        acc.aggregate(criterion, Key::Uncoverable, 1);
    }
    if covered {
        acc.aggregate(criterion, Key::Covered, 1);
    }
    if err_chk(covered, unc.as_deref(), ignore_covered_err) {
        acc.aggregate(criterion, Key::Error, 1);
    }
}

fn summarise_file(
    s: &mut Summary,
    name: &str,
    fc: &FileCover,
    opts: &SummaryOptions,
    want: &dyn Fn(&str) -> bool,
) {
    s.entry(name.to_string()).or_default();
    let mut acc = Acc { s, file: name };
    let ice = opts.ignore_covered_err;
    if want("statement") {
        if let Some(lines) = &fc.statement {
            for loc in lines.values().flatten() {
                summarise_simple(&mut acc, "statement", loc.count, &loc.uncoverable, ice);
            }
        }
    }
    for crit in ["branch", "condition"] {
        if !want(crit) {
            continue;
        }
        let lines = if crit == "branch" {
            &fc.branch
        } else {
            &fc.condition
        };
        if let Some(lines) = lines {
            for loc in lines.values().flatten() {
                summarise_outcomes(&mut acc, crit, loc, ice);
            }
        }
    }
    if want("subroutine") {
        if let Some(lines) = &fc.subroutine {
            for loc in lines.values().flatten() {
                summarise_simple(&mut acc, "subroutine", loc.count, &loc.uncoverable, ice);
            }
        }
    }
    if want("pod") && opts.pod {
        if let Some(lines) = &fc.pod {
            for loc in lines.values().flatten() {
                // Pod::calculate_summary: error is always aggregated.
                let covered = loc.count != 0;
                acc.aggregate("pod", Key::Total, 1);
                if covered {
                    acc.aggregate("pod", Key::Covered, 1);
                }
                let e = err_chk(covered, loc.uncoverable.as_deref(), ice) as i64;
                acc.aggregate("pod", Key::Error, e);
            }
        }
    }
    if want("time") {
        if let Some(lines) = &fc.time {
            for t in lines.values().flatten() {
                for f in [name, "Total"] {
                    let c = acc
                        .s
                        .entry(f.to_string())
                        .or_default()
                        .entry("time".into())
                        .or_default();
                    c.total = Some(c.total.unwrap_or(0) + *t as i64);
                }
            }
        }
    }
}

fn error_percentage(c: &mut Counts) {
    let errors = c.error.unwrap_or(0);
    c.percentage = Some(match c.total {
        Some(t) if t != 0 => Num::sub_from(100, Num::div(errors * 100, t)),
        _ => Num::Int(100),
    });
}

fn time_percentage(c: &mut Counts, grand: Option<i64>) {
    c.percentage = Some(match grand {
        Some(t) if t != 0 => Num::div(c.total.unwrap_or(0) * 100, t),
        _ => Num::Int(100),
    });
}

pub fn calculate(cover: &Cover, opts: &SummaryOptions) -> Summary {
    let mut s = Summary::new();
    let want = |c: &str| opts.criteria.iter().any(|x| x == c);
    let files: Vec<&String> = match &opts.files {
        Some(only) => cover.files.keys().filter(|f| only.contains(f)).collect(),
        None => cover.files.keys().collect(),
    };
    for f in &files {
        summarise_file(&mut s, f, &cover.files[*f], opts, &want);
    }

    let grand_time = s
        .get("Total")
        .and_then(|t| t.get("time"))
        .and_then(|c| c.total);
    for f in &files {
        let fc = &cover.files[*f];
        let Some(fs) = s.get_mut(f.as_str()) else {
            continue;
        };
        for crit in fc.criteria() {
            if let Some(c) = fs.get_mut(crit) {
                if crit == "time" {
                    time_percentage(c, grand_time);
                } else {
                    error_percentage(c);
                }
            }
        }
        if let Some(c) = fs.get_mut("total") {
            error_percentage(c);
        }
    }
    if let Some(t) = s.get_mut("Total") {
        for crit in CRITERIA {
            if let Some(c) = t.get_mut(crit) {
                if crit == "time" {
                    time_percentage(c, grand_time);
                } else {
                    error_percentage(c);
                }
            }
        }
        if let Some(c) = t.get_mut("total") {
            error_percentage(c);
        }
    }
    s
}
