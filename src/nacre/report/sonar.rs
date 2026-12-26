//! SonarQube reports.
//!
//! * [`generic`]: `cover -report SonarGeneric`, a port of
//!   Devel::Cover::Report::SonarGeneric 0.7, which writes SonarQube's generic
//!   coverage XML (`sonar.coverageReportPaths`). Byte-identical, quirks
//!   included (see docs/SONARQUBE.md).
//! * [`summary`]: the numbers SonarQube derives from that XML (coverage, line
//!   coverage, condition coverage), per file and in total, next to
//!   Devel::Cover's own total. nacre only; there is no Devel::Cover
//!   equivalent.

use std::fmt::Write as _;

use anyhow::{bail, Result};

use super::perl_print_bytes;
use crate::cover::model::{Cover, FileCover, Outcomes};
use crate::cover::summary::condition_count;

/// One `<lineToCover>` element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineToCover {
    pub line: i64,
    pub covered: bool,
    pub branches: u64,
    pub covered_branches: u64,
}

/// Which criteria `cover` has padded before the report runs. Its
/// `calculate_summary` pads branch and condition outcomes only for the
/// criteria in the `-coverage` list (everything collected when none is
/// given), and SonarGeneric counts outcomes without padding them itself.
#[derive(Debug, Clone, Copy)]
pub struct Padding {
    pub branch: bool,
    pub condition: bool,
}

impl Padding {
    /// From the effective `-coverage` list.
    pub fn from_show(show: &[String]) -> Self {
        Padding {
            branch: show.iter().any(|c| c == "branch"),
            condition: show.iter().any(|c| c == "condition"),
        }
    }
}

/// `$covered |= $s->covered || $s->uncoverable`: a bitwise-or in numeric
/// context, so an uncoverable class counts only if Perl numifies it to a
/// non-zero integer, i.e. it starts with ASCII digits that aren't all zero
/// (`class:1` yes; the usual `default`, `0`, `inf` or `0x10` no).
fn class_numifies_nonzero(class: &str) -> bool {
    class
        .bytes()
        .take_while(u8::is_ascii_digit)
        .any(|b| b != b'0')
}

/// `$b->total` / `$b->covered` of one branch or condition.
fn outcome_counts(o: &Outcomes, criterion: &str, pad: bool) -> (u64, u64) {
    let mut total = o.counts.len();
    if pad {
        total = if criterion == "branch" {
            if total == 0 {
                2
            } else {
                total
            }
        } else {
            total.max(condition_count(o.type_.as_deref()))
        };
    }
    let covered = o.counts.iter().filter(|&&c| c != 0).count();
    (total as u64, covered as u64)
}

/// The `<lineToCover>` elements of one file, in line order.
pub fn lines(file: &str, fc: &FileCover, pad: Padding) -> Result<Vec<LineToCover>> {
    let Some(statements) = &fc.statement else {
        // `$st->items` on undef: the report dies, nothing is written.
        bail!(
            "Can't call method \"items\" on an undefined value \
             (SonarGeneric: no statement coverage for {file})"
        );
    };
    let mut out = Vec::with_capacity(statements.len());
    for (&line, stmts) in statements {
        let covered = stmts
            .iter()
            .any(|s| s.count != 0 || s.uncoverable.as_deref().is_some_and(class_numifies_nonzero));
        let (mut branches, mut covered_branches) = (0, 0);
        for (criterion, lines, padded) in [
            ("branch", &fc.branch, pad.branch),
            ("condition", &fc.condition, pad.condition),
        ] {
            for o in lines
                .as_ref()
                .and_then(|l| l.get(&line))
                .into_iter()
                .flatten()
            {
                let (t, c) = outcome_counts(o, criterion, padded);
                branches += t;
                covered_branches += c;
            }
        }
        out.push(LineToCover {
            line,
            covered,
            branches,
            covered_branches,
        });
    }
    Ok(out)
}

/// `sonar_generic.xml`, as Devel::Cover::Report::SonarGeneric writes it:
/// one string, printed in one go (so non-Latin-1 file names switch the whole
/// document to UTF-8), with file paths not XML-escaped. One deliberate
/// difference: a file with no statement data (e.g. a `.pl` file run with
/// `do` that has only file-scope code) makes SonarGeneric die without
/// writing anything; here it is left out, and returned in the second list.
pub fn generic(cover: &Cover, files: &[String], pad: Padding) -> (Vec<u8>, Vec<String>) {
    let mut s = String::from("<coverage version=\"1\">\n");
    let mut left_out = Vec::new();
    for file in files {
        let Some(fc) = cover.files.get(file) else {
            continue;
        };
        let Ok(lines) = lines(file, fc, pad) else {
            left_out.push(file.clone());
            continue;
        };
        let _ = writeln!(s, "  <file path=\"{file}\">");
        for l in lines {
            let _ = writeln!(
                s,
                "    <lineToCover lineNumber=\"{}\" covered=\"{}\" branchesToCover=\"{}\" coveredBranches=\"{}\"/>",
                l.line, l.covered, l.branches, l.covered_branches
            );
        }
        s.push_str("  </file>\n");
    }
    s.push_str("</coverage>\n");
    (perl_print_bytes(&s), left_out)
}

/// SonarQube's measures for a set of `<lineToCover>` elements.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Measures {
    pub lines_to_cover: u64,
    pub uncovered_lines: u64,
    pub conditions_to_cover: u64,
    pub uncovered_conditions: u64,
}

impl Measures {
    pub fn add_lines(&mut self, lines: &[LineToCover]) {
        for l in lines {
            self.lines_to_cover += 1;
            self.uncovered_lines += u64::from(!l.covered);
            self.conditions_to_cover += l.branches;
            self.uncovered_conditions += l.branches - l.covered_branches.min(l.branches);
        }
    }
    pub fn add(&mut self, o: &Measures) {
        self.lines_to_cover += o.lines_to_cover;
        self.uncovered_lines += o.uncovered_lines;
        self.conditions_to_cover += o.conditions_to_cover;
        self.uncovered_conditions += o.uncovered_conditions;
    }
    fn pct(covered: u64, total: u64) -> Option<f64> {
        (total > 0).then_some(covered as f64 * 100.0 / total as f64)
    }
    /// `line_coverage`: covered lines / lines to cover.
    pub fn line_coverage(&self) -> Option<f64> {
        Self::pct(
            self.lines_to_cover - self.uncovered_lines,
            self.lines_to_cover,
        )
    }
    /// `branch_coverage` ("Condition coverage"): covered / conditions to cover.
    pub fn condition_coverage(&self) -> Option<f64> {
        Self::pct(
            self.conditions_to_cover - self.uncovered_conditions,
            self.conditions_to_cover,
        )
    }
    /// `coverage`: (covered conditions + covered lines) /
    /// (conditions to cover + lines to cover).
    pub fn coverage(&self) -> Option<f64> {
        Self::pct(
            self.conditions_to_cover - self.uncovered_conditions + self.lines_to_cover
                - self.uncovered_lines,
            self.conditions_to_cover + self.lines_to_cover,
        )
    }
}

/// Per file (in `files` order) and in total. Files without statement
/// coverage are skipped here rather than failing.
pub fn measures(
    cover: &Cover,
    files: &[String],
    pad: Padding,
) -> (Vec<(String, Measures)>, Measures) {
    let mut per_file = Vec::new();
    let mut total = Measures::default();
    for file in files {
        let Some(fc) = cover.files.get(file) else {
            continue;
        };
        let Ok(lines) = lines(file, fc, pad) else {
            continue;
        };
        let mut m = Measures::default();
        m.add_lines(&lines);
        total.add(&m);
        per_file.push((file.clone(), m));
    }
    (per_file, total)
}

/// SonarQube shows one decimal place.
fn pct(p: Option<f64>) -> String {
    match p {
        Some(p) => format!("{:.1}", (p * 10.0).round() / 10.0),
        None => "-".into(),
    }
}

/// The table printed by `--report sonarsummary`. `dc_total` gives
/// Devel::Cover's total percentage for a file (or "Total").
pub fn summary(
    cover: &Cover,
    files: &[String],
    pad: Padding,
    dc_total: impl Fn(&str) -> Option<f64>,
) -> String {
    let (per_file, total) = measures(cover, files, pad);
    let width = per_file
        .iter()
        .map(|(f, _)| f.chars().count())
        .max()
        .unwrap_or(0)
        .clamp(5, 60);
    let mut s = String::new();
    let _ = writeln!(
        s,
        "SonarQube measures (from sonar_generic.xml) next to Devel::Cover's total\n"
    );
    let header = [
        "coverage", "line%", "cond%", "lines", "uncov", "conds", "uncov", "D::C%",
    ];
    let _ = write!(s, "{:<width$}", "File");
    for h in header {
        let _ = write!(s, " {h:>8}");
    }
    s.push('\n');
    let rule = format!(
        "{} {}\n",
        "-".repeat(width),
        vec!["--------"; header.len()].join(" ")
    );
    s.push_str(&rule);
    fn row(s: &mut String, width: usize, name: &str, m: &Measures, dc: Option<f64>) {
        let n = name.chars().count();
        let shown = if n > width {
            let tail: String = name.chars().skip(n - (width - 3)).collect();
            format!("...{tail}")
        } else {
            name.to_string()
        };
        let _ = writeln!(
            s,
            "{shown:<width$} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8}",
            pct(m.coverage()),
            pct(m.line_coverage()),
            pct(m.condition_coverage()),
            m.lines_to_cover,
            m.uncovered_lines,
            m.conditions_to_cover,
            m.uncovered_conditions,
            pct(dc)
        );
    }
    for (f, m) in &per_file {
        row(&mut s, width, f, m, dc_total(f));
    }
    s.push_str(&rule);
    row(&mut s, width, "Total", &total, dc_total("Total"));
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cover::model::Statement;
    use std::collections::BTreeMap;

    fn stmt(count: u64, unc: Option<&str>) -> Statement {
        Statement {
            count,
            uncoverable: unc.map(String::from),
        }
    }

    #[test]
    fn classes_numify_like_perl() {
        // perl -e '$v = 0; $v |= (0 || $c)' for each class
        for (c, want) in [
            ("default", false),
            ("1", true),
            ("0", false),
            ("2abc", true),
            ("007", true),
            ("00", false),
            ("inf", false),
            ("nan", false),
            ("0x10", false),
            ("_1", false),
            ("1_000", true),
            ("1e3", true),
            ("e5", false),
        ] {
            assert_eq!(class_numifies_nonzero(c), want, "{c}");
        }
    }

    #[test]
    fn lines_and_measures() {
        let mut fc = FileCover::default();
        let mut st = BTreeMap::new();
        st.insert(3, vec![stmt(0, None), stmt(2, None)]); // any statement covers the line
        st.insert(5, vec![stmt(0, Some("default"))]); // uncoverable, but not numeric
        st.insert(7, vec![stmt(0, Some("1"))]);
        st.insert(9, vec![stmt(0, None)]);
        fc.statement = Some(st);
        let mut br = BTreeMap::new();
        br.insert(
            3,
            vec![Outcomes {
                counts: vec![4],
                ..Default::default()
            }],
        );
        br.insert(
            9,
            vec![Outcomes {
                counts: vec![],
                ..Default::default()
            }],
        );
        fc.branch = Some(br);
        let mut cn = BTreeMap::new();
        cn.insert(
            3,
            vec![Outcomes {
                counts: vec![1, 0],
                type_: Some("and_3".into()),
                ..Default::default()
            }],
        );
        fc.condition = Some(cn);

        let padded = lines(
            "f",
            &fc,
            Padding {
                branch: true,
                condition: true,
            },
        )
        .unwrap();
        let l = |line, covered, b, c| LineToCover {
            line,
            covered,
            branches: b,
            covered_branches: c,
        };
        assert_eq!(
            padded,
            vec![
                l(3, true, 4, 2),
                l(5, false, 0, 0),
                l(7, true, 0, 0),
                l(9, false, 2, 0)
            ]
        );
        let raw = lines(
            "f",
            &fc,
            Padding {
                branch: false,
                condition: false,
            },
        )
        .unwrap();
        assert_eq!(raw[0], l(3, true, 3, 2));
        assert_eq!(raw[3], l(9, false, 0, 0));

        let mut m = Measures::default();
        m.add_lines(&padded);
        assert_eq!(
            m,
            Measures {
                lines_to_cover: 4,
                uncovered_lines: 2,
                conditions_to_cover: 6,
                uncovered_conditions: 4
            }
        );
        assert_eq!(m.line_coverage(), Some(50.0));
        assert_eq!(m.condition_coverage(), Some(2.0 * 100.0 / 6.0));
        assert_eq!(m.coverage(), Some(40.0));
    }

    #[test]
    fn xml_shape() {
        let mut cover = Cover::default();
        let mut fc = FileCover::default();
        let mut st = BTreeMap::new();
        st.insert(1, vec![stmt(1, None)]);
        fc.statement = Some(st);
        cover.files.insert("lib/A&B.pm".into(), fc);
        let (xml, left_out) = generic(
            &cover,
            &["lib/A&B.pm".into()],
            Padding {
                branch: true,
                condition: true,
            },
        );
        assert!(left_out.is_empty());
        assert_eq!(
            String::from_utf8(xml).unwrap(),
            "<coverage version=\"1\">\n  <file path=\"lib/A&B.pm\">\n    <lineToCover lineNumber=\"1\" covered=\"true\" branchesToCover=\"0\" coveredBranches=\"0\"/>\n  </file>\n</coverage>\n"
        );
    }
}
