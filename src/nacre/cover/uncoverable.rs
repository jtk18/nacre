//! `# uncoverable <criterion> [type] [count:N] [class:X] [note:...]` comments.
//!
//! A port of `Devel::Cover::DB::uncoverable_comments`, matching its observed
//! behaviour (checked against Devel::Cover 1.51, see tests):
//!
//! * the marker must be exactly `# uncoverable ` (one space each side);
//! * the *last* marker on a line wins (the regex's leading `(.*)` is greedy);
//! * a marker with only whitespace before it applies to the next line that
//!   doesn't itself carry a marker, even a plain comment line;
//! * branch types are `true`/`false`, condition types `left`/`right`/`false`;
//!   anything else is type 999, and a missing type acts as index 0;
//! * `count:1..3,5` expands to several entries (1-based in the comment).

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

use regex::bytes::Regex;

/// One uncoverable mark: `[type, class, note]` in Devel::Cover.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    /// Index into the branch/condition outcomes; None for other criteria.
    pub type_: Option<i64>,
    pub class: String,
    pub note: String,
}

/// criterion -> line -> nth location on that line -> marks
pub type Uncoverable = HashMap<String, HashMap<i64, Vec<Vec<Mark>>>>;

const CRITERIA: &str = "statement|branch|path|condition|subroutine|pod|time|total";

fn marker_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(&format!(r"(?-u)^(.*)# uncoverable ({CRITERIA})(.*)$")).unwrap())
}

fn info_res() -> &'static [Regex; 5] {
    static RES: OnceLock<[Regex; 5]> = OnceLock::new();
    RES.get_or_init(|| {
        [
            Regex::new(r"(?-u)^\s*(\w+)(?:\s|$)").unwrap(),
            Regex::new(r"(?-u)count:(\d+(?:\.\.\d+)?(?:,\d+(?:\.\.\d+)?)*)").unwrap(),
            Regex::new(r"(?-u)class:(\w+)").unwrap(),
            Regex::new(r"(?-u)note:(.+)").unwrap(),
            Regex::new(r"(?-u)\S").unwrap(),
        ]
    })
}

/// Read uncoverable comments from `path`. Unreadable files have none.
pub fn read_file(path: &Path) -> Uncoverable {
    match fs::read(path) {
        Ok(bytes) => parse(&bytes),
        Err(_) => Uncoverable::new(),
    }
}

pub fn parse(source: &[u8]) -> Uncoverable {
    let [type_re, count_re, class_re, note_re, nonspace_re] = info_res();
    let mut out = Uncoverable::new();
    // (criterion, count index, mark) waiting for the next code line
    let mut waiting: Vec<(String, i64, Mark)> = Vec::new();

    for (idx, raw) in split_lines(source).enumerate() {
        let lineno = idx as i64 + 1;
        let caps = marker_re().captures(raw);
        if caps.is_none() && waiting.is_empty() {
            continue;
        }
        if let Some(c) = caps {
            let code = &c[1];
            let criterion = String::from_utf8_lossy(&c[2]).into_owned();
            let info = &c[3];

            let mut type_ = None;
            if criterion == "branch" || criterion == "condition" {
                if let Some(t) = type_re.captures(info) {
                    let t = &t[1];
                    type_ = Some(match (criterion.as_str(), t) {
                        ("branch", b"true") => 0,
                        ("branch", b"false") => 1,
                        ("condition", b"left") => 0,
                        ("condition", b"right") => 1,
                        ("condition", b"false") => 2,
                        _ => 999,
                    });
                }
            }
            let counts = match count_re.captures(info) {
                Some(m) => expand_counts(&String::from_utf8_lossy(&m[1])),
                None => vec![1],
            };
            let class = class_re
                .captures(info)
                .map(|m| String::from_utf8_lossy(&m[1]).into_owned())
                .unwrap_or_else(|| "default".to_string());
            let note = note_re
                .captures(info)
                .map(|m| String::from_utf8_lossy(&m[1]).into_owned())
                .unwrap_or_default();
            for n in counts {
                waiting.push((
                    criterion.clone(),
                    n - 1,
                    Mark {
                        type_,
                        class: class.clone(),
                        note: note.clone(),
                    },
                ));
            }
            if !nonspace_re.is_match(code) {
                continue;
            }
        }
        for (criterion, count, mark) in waiting.drain(..) {
            if count < 0 {
                continue; // `count:0`; Devel::Cover dies on this
            }
            let per_line = out.entry(criterion).or_default().entry(lineno).or_default();
            let count = count as usize;
            if per_line.len() <= count {
                per_line.resize(count + 1, Vec::new());
            }
            per_line[count].push(mark);
        }
    }
    out
}

/// Lines as Perl's `<$fh>` + `chomp` would produce them.
fn split_lines(source: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = source;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        match rest.iter().position(|&b| b == b'\n') {
            Some(i) => {
                let line = &rest[..i];
                rest = &rest[i + 1..];
                Some(line)
            }
            None => {
                let line = rest;
                rest = &[];
                Some(line)
            }
        }
    })
}

fn expand_counts(spec: &str) -> Vec<i64> {
    let mut out = Vec::new();
    for part in spec.split(',') {
        if let Some((a, b)) = part.split_once("..") {
            let (a, b): (i64, i64) = (a.parse().unwrap_or(0), b.parse().unwrap_or(0));
            out.extend(a..=b);
        } else {
            out.push(part.parse().unwrap_or(0));
        }
    }
    out
}

/// Statement/subroutine/pod: the class of the first mark for location
/// (line, n), i.e. `$uc->{$l}[$n][0][1]`.
pub fn simple_class(u: Option<&HashMap<i64, Vec<Vec<Mark>>>>, line: i64, n: usize) -> Option<&str> {
    u?.get(&line)?.get(n)?.first().map(|m| m.class.as_str())
}

/// Branch/condition: every mark for location (line, n), as
/// `(outcome index, class)`. A missing type is index 0, as Perl would treat
/// an undef array index.
pub fn outcome_marks(
    u: Option<&HashMap<i64, Vec<Vec<Mark>>>>,
    line: i64,
    n: usize,
) -> Vec<(usize, &str)> {
    let Some(marks) = u.and_then(|u| u.get(&line)).and_then(|v| v.get(n)) else {
        return Vec::new();
    };
    marks
        .iter()
        .map(|m| (m.type_.unwrap_or(0).max(0) as usize, m.class.as_str()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(t: Option<i64>, class: &str, note: &str) -> Mark {
        Mark {
            type_: t,
            class: class.into(),
            note: note.into(),
        }
    }

    /// Expected values were produced by Devel::Cover 1.51's
    /// uncoverable_comments on the same input.
    #[test]
    fn matches_devel_cover_on_tricky_input() {
        let src = b"foo(); # uncoverable statement
# uncoverable branch true
bar();
baz();
# uncoverable condition left
# just a comment
qux(); # uncoverable subroutine
x(); # uncoverable statement # uncoverable branch false
#uncoverable statement
y(); #   uncoverable   statement
z(); # uncoverable statement class:0
# uncoverable pod
# uncoverable time
# uncoverable total
w(); # uncoverable path
# uncoverable statement
";
        let u = parse(src);
        assert_eq!(u["statement"][&1], vec![vec![mark(None, "default", "")]]);
        assert_eq!(u["statement"][&11], vec![vec![mark(None, "0", "")]]);
        assert_eq!(u["statement"].len(), 2);
        assert_eq!(u["branch"][&3], vec![vec![mark(Some(0), "default", "")]]);
        assert_eq!(u["branch"][&8], vec![vec![mark(Some(1), "default", "")]]);
        assert_eq!(u["condition"][&6], vec![vec![mark(Some(0), "default", "")]]);
        assert_eq!(u["subroutine"][&7], vec![vec![mark(None, "default", "")]]);
        for c in ["pod", "time", "total", "path"] {
            assert_eq!(u[c][&15], vec![vec![mark(None, "default", "")]], "{c}");
        }
    }

    #[test]
    fn counts_classes_notes_and_unknown_types() {
        let src = b"# uncoverable branch false count:2
# uncoverable branch true count:1 class:ignore_covered_err note:defensive
my $r = $v ? 1 : 2;
# uncoverable statement count:1..2,4
my $a = 1; my $b = 2; my $c = 3; my $d = 4;
return 2 unless $x;        # uncoverable branch bogus count:9
";
        let u = parse(src);
        assert_eq!(
            u["branch"][&3],
            vec![
                vec![mark(Some(0), "ignore_covered_err", "defensive")],
                vec![mark(Some(1), "default", "")],
            ]
        );
        let s = &u["statement"][&5];
        assert_eq!(s.len(), 4);
        assert!(s[2].is_empty());
        assert_eq!(s[3], vec![mark(None, "default", "")]);
        let b = &u["branch"][&6];
        assert_eq!(b.len(), 9);
        assert_eq!(b[8], vec![mark(Some(999), "default", "")]);
    }
}
