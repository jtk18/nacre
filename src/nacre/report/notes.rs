//! What the tests left out, line by line and in plain words, for the HTML
//! report.

use std::collections::BTreeMap;

use super::text::{truthy, Outcome};
use crate::cover::model::{FileCover, Lines, Outcomes, Subroutine};
use crate::cover::summary::err_chk;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Status {
    /// nothing here to test
    #[default]
    None,
    Covered,
    /// it ran, but not in every way it can
    Partial,
    /// it never ran
    Missed,
}

/// A piece of a note: words, or code from the source.
#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Text(&'static str),
    Code(String),
}
use Part::{Code, Text};

pub type Note = Vec<Part>;

#[derive(Debug, Clone, Default)]
pub struct LineNotes {
    pub status: Status,
    /// how often the line ran; `None` if nothing on it is counted
    pub count: Option<u64>,
    /// microseconds
    pub time: Option<u64>,
    /// some of it is marked uncoverable
    pub exempt: bool,
    pub notes: Vec<Note>,
}

fn code(s: &str) -> Part {
    Code(s.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// The condition a branch tests, and whether its body runs when that is true.
fn branch_condition(text: &str) -> (&str, bool) {
    let t = text.trim();
    let t = t.strip_suffix("{ }").unwrap_or(t).trim_end();
    let t = t.strip_suffix("? :").unwrap_or(t).trim_end();
    for (word, sense) in [("if", true), ("elsif", true), ("unless", false)] {
        let Some(rest) = t.strip_prefix(word) else {
            continue;
        };
        if let Some(r) = rest.strip_prefix(" (").and_then(|r| r.strip_suffix(')')) {
            if balanced(r) {
                return (r, sense);
            }
        }
        if let Some(r) = rest.strip_prefix(' ') {
            return (r, sense);
        }
    }
    (t, true)
}

/// No `)` closes a bracket opened before `s`, so the pair around `s` match.
fn balanced(s: &str) -> bool {
    let mut depth = 0;
    s.chars().all(|c| {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        depth >= 0
    }) && depth == 0
}

const UNCOUNTED: &str = " was never counted as true or false";
const RAN_ANYWAY: &str = "Marked uncoverable, but the tests do cover it: ";

/// The outcomes to report: those never seen, and those seen although marked
/// uncoverable.
fn split_errors(o: &Outcome, ice: bool) -> (Vec<usize>, Vec<usize>) {
    (0..o.counts.len())
        .filter(|&i| err_chk(o.counts[i] != 0, o.unc(i), ice))
        .partition(|&i| o.counts[i] == 0)
}

fn branch(b: &Outcomes, ice: bool, line: &Conditions, notes: &mut Vec<Note>) {
    let o = Outcome::new(b, "branch");
    let (cond, sense) = branch_condition(b.text.as_deref().unwrap_or(""));
    let (missing, anyway) = split_errors(&o, ice);
    let mut add = |note: Note| {
        if !notes.contains(&note) {
            notes.push(note);
        }
    };
    let truth = |i: usize| (i == 0) == sense;
    // false if its parts may have settled it without Devel::Cover noticing
    let certain = line.settles(cond);
    if missing.len() == o.counts.len() && !(line.was(cond, true) || line.was(cond, false)) {
        add(vec![
            code(cond),
            Text(if certain {
                " was never evaluated"
            } else {
                UNCOUNTED
            }),
        ]);
        return;
    }
    for i in missing {
        // Without an `else`, Devel::Cover doesn't count `$a && $b` as false
        // when it was `$a` that was false. The notes on `$b` say what is
        // missing then.
        if line.was(cond, truth(i)) {
            continue;
        }
        let never = match (certain, truth(i)) {
            (true, true) => " was never true",
            (true, false) => " was never false",
            (false, true) => " was never counted as true",
            (false, false) => " was never counted as false",
        };
        add(vec![code(cond), Text(never)]);
    }
    for i in anyway {
        add(vec![
            Text(RAN_ANYWAY),
            code(cond),
            Text(if truth(i) { " true" } else { " false" }),
        ]);
    }
}

fn short_circuits(e: &str) -> bool {
    [" and ", " or ", " && ", " || ", " // "]
        .iter()
        .any(|op| e.contains(op))
}

/// What `not` applies to. (`not $a and $b` isn't one, but then the line has
/// that condition whole, and is asked about it first.)
fn negated(e: &str) -> Option<&str> {
    e.strip_prefix("not ").or_else(|| e.strip_prefix('!'))
}

/// The conditions on a line, and the expression each stands for.
struct Conditions<'a> {
    list: &'a [Outcomes],
    whole: Vec<String>,
}

impl<'a> Conditions<'a> {
    fn new(list: &'a [Outcomes]) -> Self {
        Conditions {
            list,
            whole: list.iter().map(expression).collect(),
        }
    }

    fn find(&self, e: &str) -> Option<&Outcomes> {
        let e = normal(e);
        self.whole
            .iter()
            .position(|w| *w == e)
            .map(|i| &self.list[i])
    }

    /// Would the counts show every value `e` has had? An operand that settles
    /// the result is only counted where Devel::Cover lists a condition with
    /// it, and it doesn't list all of them.
    fn settles(&self, e: &str) -> bool {
        let e = normal(e);
        if !short_circuits(&e) {
            return true;
        }
        match self.find(&e) {
            // an operand is part of the whole, so this ends
            Some(c) => [LEFT, RIGHT]
                .iter()
                .all(|s| normal(side(c, *s)) != e && self.settles(side(c, *s))),
            None => negated(&e).is_some_and(|r| self.find(r).is_some() && self.settles(r)),
        }
    }

    /// Whether the counts show `e` to have been true (or false) at least
    /// once. An operand that settles the result is only counted in the
    /// innermost condition, so look there too. The right one's value, when it
    /// has any, is that of the whole.
    fn was(&self, e: &str, truth: bool) -> bool {
        let Some(c) = self.find(e) else {
            return negated(&normal(e))
                .is_some_and(|r| self.find(r).is_some() && self.was(r, !truth));
        };
        let hit = |i: usize| c.counts.get(i).is_some_and(|n| *n > 0);
        // an operand is part of the whole, so this ends
        let of = |s, t| normal(side(c, s)) != normal(e) && self.was(side(c, s), t);
        let left = |t| of(LEFT, t);
        let three = c.type_.as_deref().is_some_and(|t| t.ends_with("_3"));
        if three && of(RIGHT, truth) {
            return true;
        }
        match (c.type_.as_deref().unwrap_or(""), truth) {
            ("and_2", true) => hit(1),
            ("and_2" | "and_3", false) => hit(0) || hit(1) && c.counts.len() > 2 || left(false),
            ("and_3", true) => hit(2),
            ("or_2" | "or_3", true) => hit(0) || hit(1) && c.counts.len() > 2 || left(true),
            ("or_2", false) => hit(1),
            ("or_3", false) => hit(2),
            ("xor_4", true) => hit(1) || hit(2),
            ("xor_4", false) => hit(0) || hit(3),
            _ => false,
        }
    }
}

/// Outcome `i` of a condition: which operand it turned on, and how.
/// Because Perl stops as soon as it knows the result, the right side is
/// evaluated only in the outcomes that depend on it. So "`$a` true and `$b`
/// false" never happened is just "`$b` was never false".
///
/// The order is the one Devel::Cover keeps them in; its text report labels
/// and_2's columns the wrong way round.
fn turned_on(c: &Outcomes, i: usize) -> Option<(bool, &'static str)> {
    let defined = c.op.as_deref().is_some_and(|o| o.starts_with("//"));
    let (yes, no) = if defined {
        (" defined", " undefined")
    } else {
        (" true", " false")
    };
    Some(match (c.type_.as_deref()?, i) {
        ("and_2" | "and_3", 0) => (LEFT, no),
        ("and_2", 1) => (LEFT, yes),
        ("and_3", 1) => (RIGHT, " false"),
        ("and_3", 2) => (RIGHT, " true"),
        ("or_2" | "or_3", 0) => (LEFT, yes),
        ("or_2", 1) => (LEFT, no),
        ("or_3", 1) => (RIGHT, " true"),
        ("or_3", 2) => (RIGHT, " false"),
        _ => return None,
    })
}
const LEFT: bool = false;
const RIGHT: bool = true;

fn never(is: &str, certain: bool) -> &'static str {
    match (is, certain) {
        (" defined", true) => " was never defined",
        (" undefined", true) => " was never undefined",
        (" true", true) => " was never true",
        (_, true) => " was never false",
        (" defined", false) => " was never counted as defined",
        (" undefined", false) => " was never counted as undefined",
        (" true", false) => " was never counted as true",
        (_, false) => " was never counted as false",
    }
}

/// An expression as compared with others: without the space and brackets
/// B::Deparse puts around it as an operand.
fn normal(s: &str) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut s = s.as_str();
    while let Some(inner) = s.strip_prefix('(').and_then(|r| r.strip_suffix(')')) {
        if !balanced(inner) {
            break;
        }
        s = inner.trim();
    }
    s.to_string()
}

fn side(c: &Outcomes, right: bool) -> &str {
    let s = if right { &c.right } else { &c.left };
    s.as_deref().unwrap_or("")
}

fn expression(c: &Outcomes) -> String {
    let op = c.op.as_deref().unwrap_or("");
    normal(&format!("{} {op} {}", side(c, LEFT), side(c, RIGHT)))
}

/// Notes on all of a line's conditions. One can be an operand of another,
/// and then its own notes say all there is to say about its value.
fn conditions(line: &Conditions, ice: bool, notes: &mut Vec<Note>) {
    let operands: Vec<String> = line
        .list
        .iter()
        .flat_map(|c| [normal(side(c, LEFT)), normal(side(c, RIGHT))])
        .collect();
    let compound = |e: &str| line.find(e).is_some();
    let reached = |e: &str| match line.settles(e) {
        true => " was never reached",
        false => UNCOUNTED,
    };
    let on_branch = notes.clone();
    let mut add = |note: Note| {
        if !notes.contains(&note) {
            notes.push(note);
        }
    };
    for (c, expr) in line.list.iter().zip(&line.whole) {
        let o = Outcome::new(c, "condition");
        let (missing, anyway) = split_errors(&o, ice);
        if o.counts.iter().all(|n| *n == 0) {
            let left = side(c, LEFT);
            if missing.is_empty() {
            } else if line.was(left, true) || line.was(left, false) || !line.settles(left) {
                // the left side settled it, and only that was counted
                add(vec![code(side(c, RIGHT)), Text(reached(side(c, RIGHT)))]);
            } else if !operands.contains(expr) {
                // (as an operand, the note on what it's part of covers it)
                add(vec![code(expr), Text(" was never evaluated")]);
            }
            continue;
        }
        // The note on the branch that tests all of this may have said it.
        let said = |truth| {
            on_branch
                .iter()
                .any(|n| matches!(&n[..], [Code(e), Text(t)] if *t == truth && normal(e) == *expr))
        };
        let last = match c.type_.as_deref() {
            Some("and_3") if said(" was never true") => Some(2),
            Some("or_3") if said(" was never false") => Some(2),
            _ => None,
        };
        if c.type_.as_deref() == Some("xor_4") {
            for i in missing {
                let [l, r] = [i < 2, i % 2 == 0].map(|t| if t { " true" } else { " false" });
                add(vec![
                    Text("Never tried with "),
                    code(side(c, LEFT)),
                    Text(l),
                    Text(" and "),
                    code(side(c, RIGHT)),
                    Text(r),
                ]);
            }
        } else {
            let unreached = c.type_.as_deref().is_some_and(|t| t.ends_with("_3"))
                && o.counts[1..].iter().all(|n| *n == 0)
                && missing.contains(&1)
                && missing.contains(&2);
            for i in missing {
                if i == 2 && o.counts.len() == 3 && !unreached {
                    // Runs disagreed on whether the right side is a constant,
                    // which can't turn out both ways.
                    let is = match c.type_.as_deref() {
                        Some("or_2") => Some(" false"),
                        Some("and_2") => Some(" true"),
                        _ => None,
                    };
                    if let Some(is) = is {
                        add(vec![
                            Text("Devel::Cover also expects "),
                            code(side(c, RIGHT)),
                            Text(is),
                            Text(", which may not be possible"),
                        ]);
                        continue;
                    }
                }
                let Some((which, is)) = turned_on(c, i) else {
                    add(vec![code(expr), Text(" wasn't tried every way")]);
                    break;
                };
                let e = side(c, which);
                if which == RIGHT && unreached {
                    add(vec![code(e), Text(reached(e))]);
                    break;
                }
                if last != Some(i) && !compound(e) {
                    // one that Devel::Cover doesn't list may have been
                    // settled by a part of it without being counted
                    add(vec![code(e), Text(never(is, line.settles(e)))]);
                }
            }
        }
        for i in anyway {
            let (e, is) = match turned_on(c, i) {
                Some((which, is)) => (code(side(c, which)), is),
                None => (code(expr), " in every way"),
            };
            add(vec![Text(RAN_ANYWAY), e, Text(is)]);
        }
    }
}

pub fn sub_name(s: &Subroutine) -> Option<&str> {
    s.name.as_deref().filter(|n| *n != "__ANON__")
}

/// Notes for every line of a file with anything recorded on it.
pub fn lines(fc: &FileCover, show: &[String], ice: bool) -> BTreeMap<i64, LineNotes> {
    let mut out: BTreeMap<i64, LineNotes> = BTreeMap::new();
    fn each<'a, T>(
        data: &'a Option<Lines<T>>,
        show: &[String],
        criterion: &str,
    ) -> impl Iterator<Item = (i64, &'a Vec<T>)> {
        data.as_ref()
            .filter(|_| show.iter().any(|s| s == criterion))
            .into_iter()
            .flatten()
            .map(|(l, v)| (*l, v))
    }
    // lines none of whose statements ran: what else is on them follows
    let mut dead: Vec<i64> = Vec::new();

    for (line, list) in each(&fc.statement, show, "statement") {
        let l = out.entry(line).or_default();
        l.count = list.iter().map(|s| s.count).max();
        l.status = Status::Covered;
        l.exempt |= list.iter().any(|s| truthy(s.uncoverable.as_deref()));
        let missed = |s: &&crate::cover::model::Statement| {
            s.count == 0 && err_chk(false, s.uncoverable.as_deref(), ice)
        };
        let missing = list.iter().filter(missed).count();
        if list.iter().all(|s| s.count == 0) {
            dead.push(line);
            if missing > 0 {
                l.status = Status::Missed;
            }
        } else if missing > 0 {
            l.status = Status::Partial;
            l.notes.push(vec![Text(if missing == 1 {
                "One statement on this line never ran"
            } else {
                "Some statements on this line never ran"
            })]);
        }
        let marked = |s: &crate::cover::model::Statement| {
            s.count > 0 && err_chk(true, s.uncoverable.as_deref(), ice)
        };
        if list.iter().any(marked) {
            l.status = l.status.max(Status::Partial);
            l.notes
                .push(vec![Text("Marked uncoverable, but the tests run it")]);
        }
    }
    for (line, list) in each(&fc.subroutine, show, "subroutine") {
        let l = out.entry(line).or_default();
        l.status = l.status.max(Status::Covered);
        for s in list {
            l.exempt |= truthy(s.uncoverable.as_deref());
            if !err_chk(s.count != 0, s.uncoverable.as_deref(), ice) {
                continue;
            }
            let mut note = match sub_name(s) {
                Some(n) => vec![Text("Sub "), code(n)],
                None => vec![Text("This anonymous sub")],
            };
            if s.count == 0 {
                l.status = Status::Missed;
                note.push(Text(" was never called"));
            } else {
                l.status = l.status.max(Status::Partial);
                note.push(Text(" is marked uncoverable, but the tests call it"));
            }
            l.notes.push(note);
        }
    }
    for (data, criterion) in [(&fc.branch, "branch"), (&fc.condition, "condition")] {
        for (line, list) in each(data, show, criterion) {
            let l = out.entry(line).or_default();
            l.status = l.status.max(Status::Covered);
            for o in list {
                l.exempt |= o.uncoverable.iter().any(|u| truthy(u.as_deref()));
                if Outcome::new(o, criterion).errors(ice) > 0 {
                    l.status = l.status.max(Status::Partial);
                }
            }
            if dead.contains(&line) {
                if l.status == Status::Partial && l.notes.is_empty() {
                    l.notes.push(vec![Text(
                        "The statement is marked uncoverable, but its branches and conditions aren't",
                    )]);
                }
                continue;
            }
            // branches need the conditions' counts, shown or not
            let there = fc.condition.as_ref().and_then(|c| c.get(&line));
            let on_line = Conditions::new(there.map_or(&[], Vec::as_slice));
            if criterion == "branch" {
                for o in list {
                    branch(o, ice, &on_line, &mut l.notes);
                }
            } else {
                conditions(&on_line, ice, &mut l.notes);
            }
        }
    }
    // Every gap says what it is, even one that only Devel::Cover sees.
    for l in out.values_mut() {
        if l.status == Status::Partial && l.notes.is_empty() {
            l.notes.push(vec![Text(
                "The tests seem to cover this line, but Devel::Cover didn't count every outcome",
            )]);
        }
    }
    for (line, list) in each(&fc.pod, show, "pod") {
        let l = out.entry(line).or_default();
        l.status = l.status.max(Status::Covered);
        for s in list {
            if s.count == 0 && err_chk(false, s.uncoverable.as_deref(), ice) {
                l.status = l.status.max(Status::Partial);
                l.notes.push(match sub_name(s) {
                    Some(n) => vec![Text("Sub "), code(n), Text(" has no documentation")],
                    None => vec![Text("This sub has no documentation")],
                });
            }
        }
    }
    for (line, list) in each(&fc.time, show, "time") {
        if let Some(l) = out.get_mut(&line) {
            l.time = Some(list.iter().sum());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cover::model::Statement;

    fn plain(n: &Note) -> String {
        n.iter()
            .map(|p| match p {
                Text(t) => t.to_string(),
                Code(c) => format!("`{c}`"),
            })
            .collect()
    }

    fn br(text: &str, counts: &[u64]) -> Outcomes {
        Outcomes {
            counts: counts.to_vec(),
            text: Some(text.into()),
            ..Default::default()
        }
    }

    fn cond(l: &str, op: &str, r: &str, t: &str, counts: &[u64]) -> Outcomes {
        Outcomes {
            counts: counts.to_vec(),
            left: Some(l.into()),
            op: Some(op.into()),
            right: Some(r.into()),
            type_: Some(t.into()),
            ..Default::default()
        }
    }

    fn notes(branches: Vec<Outcomes>, conditions: Vec<Outcomes>, ran: u64) -> LineNotes {
        let one = |v: Vec<Outcomes>| Some(Lines::from([(1, v)]));
        let fc = FileCover {
            statement: Some(Lines::from([(
                1,
                vec![Statement {
                    count: ran,
                    uncoverable: None,
                }],
            )])),
            branch: one(branches),
            condition: one(conditions),
            ..Default::default()
        };
        let show = ["statement", "branch", "condition"].map(String::from);
        lines(&fc, &show, false).remove(&1).unwrap()
    }

    fn texts(l: &LineNotes) -> Vec<String> {
        l.notes.iter().map(plain).collect()
    }

    #[test]
    fn branches_in_words() {
        for (text, counts, want) in [
            ("if $x", [1, 0], "`$x` was never false"),
            ("if ($x)", [0, 1], "`$x` was never true"),
            // an `unless` counts its body first, which runs when it's false
            ("unless ($x)", [0, 1], "`$x` was never false"),
            ("unless $x", [1, 0], "`$x` was never true"),
            ("elsif ($y) { }", [0, 0], "`$y` was never evaluated"),
            ("$x ? :", [1, 0], "`$x` was never false"),
            ("if ($a) + ($b)", [0, 1], "`($a) + ($b)` was never true"),
        ] {
            let l = notes(vec![br(text, &counts)], vec![], 1);
            assert_eq!(texts(&l), [want], "{text}");
            assert_eq!(l.status, Status::Partial);
        }
    }

    #[test]
    fn conditions_in_words() {
        let one = |c| texts(&notes(vec![], vec![c], 1)).join("; ");
        for (op, right, type_, counts, want) in [
            ("&&", "$b", "and_3", &[1, 0, 1][..], "`$b` was never false"),
            (
                "&&",
                "$b",
                "and_3",
                &[0, 1, 0],
                "`$a` was never false; `$b` was never true",
            ),
            ("&&", "$b", "and_3", &[1, 0, 0], "`$b` was never reached"),
            ("//", "$b", "or_3", &[1, 0, 1], "`$b` was never true"),
            ("//=", "$b", "or_3", &[0, 1, 1], "`$a` was never defined"),
            ("||=", "5", "or_2", &[1, 0], "`$a` was never false"),
            ("&&", "1", "and_2", &[1, 0], "`$a` was never true"),
            (
                "||",
                "$b",
                "or_3",
                &[0, 0, 0],
                "`$a || $b` was never evaluated",
            ),
            (
                "xor",
                "$b",
                "xor_4",
                &[1, 1, 0, 1],
                "Never tried with `$a` false and `$b` true",
            ),
            ("||", "$b", "or_3", &[1, 1, 1], ""),
        ] {
            assert_eq!(one(cond("$a", op, right, type_, counts)), want, "{op}");
        }
    }

    /// Counts as Devel::Cover 1.51 records them for these calls.
    #[test]
    fn branches_devel_cover_loses() {
        let of = |b, c| texts(&notes(b, c, 2));
        let and = |l, r, n: &[u64]| cond(l, "and", r, "and_3", n);
        // if ($a and $b) { } called with (0, 0): counted as neither
        assert_eq!(
            of(
                vec![br("if ($a and $b)", &[0, 0])],
                vec![and("$a", "$b", &[1, 0, 0])]
            ),
            ["`$a and $b` was never true", "`$b` was never reached"]
        );
        // with (0, 0) and (1, 1): it was false, whatever the branch says
        assert_eq!(
            of(
                vec![br("if ($a and $b)", &[1, 0])],
                vec![and("$a", "$b", &[1, 0, 1])]
            ),
            ["`$b` was never false"]
        );
        // three operands, (0, 0, 0) and (1, 1, 1)
        assert_eq!(
            of(
                vec![br("if ($a and $b and $c)", &[1, 0])],
                vec![
                    and("$a", "$b", &[1, 0, 1]),
                    and("$a and $b", "$c", &[0, 0, 1])
                ]
            ),
            ["`$b` was never false", "`$c` was never false"]
        );
        // my $x = $a && $b && $c with (0, 0, 0)
        assert_eq!(
            of(
                vec![],
                vec![
                    and("$a", "$b", &[1, 0, 0]),
                    and("$a and $b", "$c", &[0, 0, 0])
                ]
            ),
            ["`$b` was never reached", "`$c` was never reached"]
        );
        // no conditions to check against, so no claim about the value
        assert_eq!(
            of(vec![br("elsif ($a and $b) { }", &[1, 0])], vec![]),
            ["`$a and $b` was never counted as false"]
        );
    }

    #[test]
    fn nested_conditions_in_words() {
        let of = |list| texts(&notes(vec![], list, 1));
        // $a || $b && $c: $c never false; the outer one adds nothing
        assert_eq!(
            of(vec![
                cond("$a", "||", "($b && $c)", "or_3", &[1, 1, 0]),
                cond("$b", "&&", "$c", "and_3", &[0, 0, 1]),
            ]),
            ["`$b` was never false", "`$c` was never false"]
        );
        // never got as far as $b && $c
        assert_eq!(
            of(vec![
                cond("$b", "&&", "$c", "and_3", &[0, 0, 0]),
                cond("$a", "||", "$b && $c", "or_3", &[1, 0, 0]),
            ]),
            ["`$b && $c` was never reached"]
        );
    }

    #[test]
    fn says_a_thing_once() {
        let both = notes(
            vec![br("if ($a and $b)", &[0, 1])],
            vec![cond("$a", "and", "$b", "and_3", &[1, 0, 0])],
            1,
        );
        assert_eq!(
            texts(&both),
            ["`$a and $b` was never true", "`$b` was never reached"]
        );
        // a line that never ran needs no more said about it
        let dead = notes(vec![br("if $x", &[0, 0])], vec![], 0);
        assert_eq!(dead.status, Status::Missed);
        assert!(dead.notes.is_empty());
    }

    #[test]
    fn uncoverable_code() {
        let mut b = br("if $x", &[0, 3]);
        b.uncoverable = vec![Some("1".into())];
        let l = notes(vec![b.clone()], vec![], 1);
        assert_eq!((l.status, l.exempt), (Status::Covered, true));
        b.counts = vec![1, 3];
        let l = notes(vec![b], vec![], 1);
        assert_eq!(l.status, Status::Partial);
        assert_eq!(
            texts(&l),
            ["Marked uncoverable, but the tests do cover it: `$x` true"]
        );
    }

    #[test]
    fn claims_only_what_was_counted() {
        // `$owner && $active` is no condition of its own to Devel::Cover, so
        // the times `$owner` made it false aren't counted anywhere
        let own = "$owner && $active";
        let l = notes(
            vec![],
            vec![
                cond("$admin", "||", own, "or_3", &[2, 3, 0]),
                cond(
                    "$admin || $owner && $active",
                    "and",
                    "$enabled",
                    "and_3",
                    &[1, 2, 2],
                ),
            ],
            5,
        );
        assert_eq!(
            texts(&l),
            ["`$owner && $active` was never counted as false"]
        );
        // listed, they are
        let l = notes(
            vec![],
            vec![
                cond("$owner", "&&", "$active", "and_3", &[0, 1, 2]),
                cond("$admin", "||", own, "or_3", &[2, 2, 1]),
            ],
            5,
        );
        assert_eq!(texts(&l), ["`$owner` was never false"]);
    }
}
