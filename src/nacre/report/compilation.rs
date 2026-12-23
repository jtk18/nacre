//! `cover -report compilation`: one line per uncovered thing, in the form of
//! Perl's own error messages, for editors that can step through those.

use super::perl_print_bytes;
use super::text::{condition_text, headers, Outcome};
use crate::cover::model::{Cover, FileCover, Outcomes};

pub struct Options<'a> {
    pub files: &'a [String],
    /// Criteria to report.
    pub show: &'a [String],
    pub ignore_covered_err: bool,
}

/// `cover` lists statements, subroutines and pod in random order; here
/// everything is in line order.
pub fn report(cover: &Cover, opts: &Options) -> Vec<u8> {
    let show = |c: &str| opts.show.iter().any(|s| s == c);
    let mut lines = Vec::new();
    for file in opts.files {
        let Some(fc) = cover.files.get(file) else {
            continue;
        };
        if show("statement") {
            for (line, l) in fc.statement.iter().flatten() {
                for _ in l.iter().filter(|s| s.count == 0) {
                    lines.push(format!("Uncovered statement at {file} line {line}:"));
                }
            }
        }
        if show("branch") {
            branches(&mut lines, file, fc, opts.ignore_covered_err);
        }
        if show("condition") {
            conditions(&mut lines, file, fc, opts.ignore_covered_err);
        }
        if show("subroutine") {
            for (line, l) in fc.subroutine.iter().flatten() {
                for s in l.iter().filter(|s| s.count == 0) {
                    let name = s.name.as_deref().unwrap_or("");
                    lines.push(format!("Uncovered subroutine {name} at {file} line {line}"));
                }
            }
        }
        if show("pod") {
            for (line, l) in fc.pod.iter().flatten() {
                for _ in l.iter().filter(|p| p.count == 0) {
                    lines.push(format!("Uncovered pod at {file} line {line}"));
                }
            }
        }
    }
    let mut out = Vec::new();
    for l in lines {
        out.extend_from_slice(&perl_print_bytes(&l));
        out.push(b'\n');
    }
    out
}

fn branches(lines: &mut Vec<String>, file: &str, fc: &FileCover, ice: bool) {
    for (line, l) in fc.branch.iter().flatten() {
        for b in l {
            let o = Outcome::new(b, "branch");
            if o.errors(ice) == 0 {
                continue;
            }
            let ran = |i: usize| o.counts.get(i).is_some_and(|&c| c != 0);
            let text = b.text.as_deref().unwrap_or("");
            // the condition without its keyword, and whether it was true
            let (text, t, f) = match text.strip_prefix("unless ") {
                Some(rest) => (rest, ran(1), ran(0)),
                None => (text.strip_prefix("if ").unwrap_or(text), ran(0), ran(1)),
            };
            let never = match (t, f) {
                (true, true) => "???", // marked uncoverable, but covered
                (true, false) => "false",
                (false, true) => "true",
                (false, false) => "reached",
            };
            lines.push(format!(
                "Branch never {never} at {file} line {line}: {text}"
            ));
        }
    }
}

fn conditions(lines: &mut Vec<String>, file: &str, fc: &FileCover, ice: bool) {
    let mut all: Vec<(&str, i64, &Outcomes)> = Vec::new();
    for (line, l) in fc.condition.iter().flatten() {
        all.extend(
            l.iter()
                .map(|c| (c.type_.as_deref().unwrap_or(""), *line, c)),
        );
    }
    all.sort_by_key(|(type_, _, _)| *type_); // stable: lines stay in order
    for (type_, line, c) in all {
        let o = Outcome::new(c, "condition");
        if o.errors(ice) == 0 {
            continue;
        }
        let missing: Vec<&str> = o
            .counts
            .iter()
            .enumerate()
            .filter(|(_, &n)| n == 0)
            .map(|(i, _)| headers(Some(type_)).get(i).copied().unwrap_or(""))
            .collect();
        lines.push(format!(
            "Uncovered condition ({}) at {file} line {line}: {}",
            missing.join(", "),
            condition_text(c)
        ));
    }
}
